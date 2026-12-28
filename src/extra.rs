use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use crate::{manager, vault};

const DEEP_DIRS: [&str; 7] = ["debug", "session-env", "shell-snapshots", "todos", "statsig", "logs", "paste-cache"];
const DEEP_FILES: [&str; 5] =
    ["history.jsonl", "stats-cache.json", "daemon-auth-status.json", "daemon-auth-cooldown", "plugins/plugin-directory-cache-v2.json"];

fn file_name(path: &Path) -> String {
    path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn children(directory: &Path) -> Vec<PathBuf> {
    let mut items: Vec<PathBuf> = fs::read_dir(directory).map(|e| e.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    items.sort();
    items
}

fn is_old_copy(name: &str) -> bool {
    ["settings.json.bak.", ".claude.json.bak.", ".claude.json.backup."].iter().any(|start| name.starts_with(start))
}

pub fn deep_targets(profile: &Path) -> Vec<PathBuf> {
    let mut targets: Vec<PathBuf> = DEEP_DIRS.iter().flat_map(|name| children(&profile.join(name))).collect();
    targets.extend(DEEP_FILES.iter().map(|name| profile.join(name)).filter(|path| path.is_file()));
    let plugin_cache = profile.join("plugins").join("cache");
    let installed = fs::read_to_string(profile.join("plugins").join("installed_plugins.json")).unwrap_or_default();
    if plugin_cache.is_dir() && !installed.contains("cache") {
        targets.extend(children(&plugin_cache));
    }
    let mut places = vec![profile.to_path_buf()];
    if manager::is_default(profile) {
        places.push(manager::home());
    }
    for place in places {
        targets.extend(children(&place).into_iter().filter(|path| path.is_file() && is_old_copy(&file_name(path))));
    }
    targets
}

fn split_projects(data: &Value) -> (usize, usize) {
    let projects = data.get("projects").and_then(|v| v.as_object());
    let total = projects.map_or(0, |p| p.len());
    let kept = projects.map_or(0, |p| p.values().filter(|v| has_servers(v)).count());
    (total - kept, kept)
}

fn has_servers(project: &Value) -> bool {
    project.get("mcpServers").and_then(|v| v.as_object()).is_some_and(|m| !m.is_empty())
}

pub fn project_names(profile: &Path) -> Result<usize, String> {
    let path = manager::claude_json_path(profile);
    if !path.exists() {
        return Ok(0);
    }
    let data = manager::read_json(&path)?;
    Ok(split_projects(&data).0 + data.get("githubRepoPaths").and_then(|v| v.as_object()).map_or(0, |o| o.len()))
}

pub fn forget_projects(profile: &Path) -> Result<(), String> {
    if project_names(profile)? == 0 {
        return Ok(());
    }
    let path = manager::claude_json_path(profile);
    let mut data = manager::read_json(&path)?;
    if let Some(object) = data.as_object_mut() {
        object.shift_remove("githubRepoPaths");
        if let Some(projects) = object.get_mut("projects").and_then(|v| v.as_object_mut()) {
            projects.retain(|_, project| has_servers(project));
        }
    }
    manager::write_json(&path, &data)
}

fn copies_dir(name: &str) -> PathBuf {
    manager::home().join(".copias-claude").join(name)
}

fn copy_tree(source: &Path, target: &Path) -> Result<(), String> {
    for entry in walkdir::WalkDir::new(source) {
        let entry = entry.map_err(|e| e.to_string())?;
        if vault::is_link(entry.path())? {
            return Err(format!("há um atalho de pasta em {}", entry.path().display()));
        }
        let rest = entry.path().strip_prefix(source).map_err(|e| e.to_string())?;
        let destination = if rest.as_os_str().is_empty() { target.to_path_buf() } else { target.join(rest) };
        if entry.file_type().is_dir() {
            fs::create_dir_all(&destination).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            manager::clear_readonly(&destination);
            fs::copy(entry.path(), &destination).map_err(|e| format!("{}: {}", entry.path().display(), e))?;
        }
    }
    Ok(())
}

pub fn make_copy(profile: &Path, targets: &[PathBuf]) -> Result<(), String> {
    let name = file_name(profile);
    let folder = copies_dir(&name);
    let id = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let staging = folder.join(format!("{}.montando", id));
    let build = || -> Result<(), String> {
        fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        let mut sources: Vec<PathBuf> = targets.to_vec();
        let config = manager::claude_json_path(profile);
        if config.is_file() {
            sources.push(config);
        }
        for source in sources {
            let destination = match source.strip_prefix(profile) {
                Ok(rest) => staging.join("perfil").join(rest),
                Err(_) => staging.join("fora").join(file_name(&source)),
            };
            copy_tree(&source, &destination)?;
        }
        if vault::is_protected(&name) {
            vault::seal_folder(&name, &staging, &folder.join(format!("{}.copia", id)))?;
            manager::remove_item(&staging).map_err(|e| e.to_string())
        } else {
            fs::rename(&staging, folder.join(&id)).map_err(|e| e.to_string())
        }
    };
    build().map_err(|e| {
        let _ = manager::remove_item(&staging);
        format!("Não consegui fazer a cópia, então nada foi apagado: {}", e)
    })
}

pub fn list_copies(profile: &Path) -> Vec<Value> {
    let mut items: Vec<Value> = children(&copies_dir(&file_name(profile)))
        .into_iter()
        .filter(|path| !file_name(path).ends_with(".montando"))
        .map(|path| {
            let id = file_name(&path);
            let when = chrono::NaiveDateTime::parse_from_str(id.get(..15).unwrap_or_default(), "%Y%m%d-%H%M%S")
                .map(|t| t.format("%d/%m/%Y às %H:%M").to_string())
                .unwrap_or_else(|_| id.clone());
            json!({"id": id, "when": when, "encrypted": path.is_file(), "size": manager::size_mb(&path)})
        })
        .collect();
    items.reverse();
    items
}

fn find_copy(profile: &Path, id: &str) -> Result<PathBuf, String> {
    children(&copies_dir(&file_name(profile))).into_iter().find(|path| file_name(path) == id).ok_or("Cópia não encontrada.".to_string())
}

pub fn restore_copy(profile: &Path, id: &str, password: &str) -> Result<(), String> {
    manager::require_closed(profile)?;
    let path = find_copy(profile, id)?;
    let name = file_name(profile);
    let opened = copies_dir(&name).join("restaurando.montando");
    let source = if path.is_file() {
        let _ = manager::remove_item(&opened);
        if let Err(e) = vault::open_folder(&name, password, &path, &opened) {
            let _ = manager::remove_item(&opened);
            return Err(e);
        }
        opened.join("conta")
    } else {
        path
    };
    let result = [("perfil", profile.to_path_buf()), ("fora", manager::home())]
        .into_iter()
        .filter(|(folder, _)| source.join(folder).is_dir())
        .try_for_each(|(folder, target)| copy_tree(&source.join(folder), &target));
    let _ = manager::remove_item(&opened);
    result
}

pub fn delete_copy(profile: &Path, id: &str) -> Result<(), String> {
    manager::remove_item(&find_copy(profile, id)?).map_err(|e| e.to_string())
}

pub fn has_sealed_copies(name: &str) -> bool {
    children(&copies_dir(name)).iter().any(|path| path.is_file())
}

pub fn seal_copies(name: &str) -> Result<(), String> {
    let folder = copies_dir(name);
    for path in children(&folder) {
        if path.is_dir() && !file_name(&path).ends_with(".montando") {
            vault::seal_folder(name, &path, &folder.join(format!("{}.copia", file_name(&path))))?;
            manager::remove_item(&path).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub fn recover() {
    for folder in children(&manager::home().join(".copias-claude")) {
        for path in children(&folder) {
            let name = file_name(&path);
            if name.ends_with(".montando") || name.ends_with(".parcial") {
                let _ = manager::remove_item(&path);
            }
        }
    }
}

fn first_text(content: &Value) -> Option<String> {
    let text = match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().find_map(|p| p.get("text").and_then(|t| t.as_str()))?.to_string(),
        _ => return None,
    };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty() && !text.starts_with('<')).then_some(text)
}

fn chat_title(path: &Path) -> String {
    let mut title = None;
    if let Ok(file) = File::open(path) {
        let mut reader = BufReader::new(file.take(512 * 1024));
        let mut line = Vec::new();
        while matches!(reader.read_until(b'\n', &mut line), Ok(n) if n > 0) {
            if let Ok(item) = serde_json::from_slice::<Value>(&line) {
                if let Some(custom) = item.get("customTitle").and_then(|v| v.as_str()).filter(|t| !t.trim().is_empty()) {
                    title = Some(custom.to_string());
                    break;
                }
                if title.is_none() && item["type"] == json!("user") && item["isMeta"] != json!(true) {
                    title = first_text(&item["message"]["content"]);
                }
            }
            line.clear();
        }
    }
    let title = title.unwrap_or_else(|| "Sem título".to_string());
    if title.chars().count() > 90 {
        format!("{}...", title.chars().take(87).collect::<String>())
    } else {
        title
    }
}

pub fn conversations(profile: &Path) -> Vec<Value> {
    let mut chats: Vec<(std::time::SystemTime, PathBuf, f64)> = children(&profile.join("projects"))
        .iter()
        .filter(|path| path.is_dir())
        .flat_map(|folder| children(folder))
        .filter(|path| path.is_file() && path.extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|path| {
            let meta = fs::metadata(&path).ok()?;
            let size = meta.len() as f64 / (1024.0 * 1024.0) + manager::size_mb(&path.with_extension(""));
            Some((meta.modified().ok()?, path, size))
        })
        .collect();
    chats.sort_by(|a, b| b.0.cmp(&a.0));
    chats
        .into_iter()
        .map(|(time, path, size)| {
            json!({
                "id": path.file_stem().map(|s| s.to_string_lossy().into_owned()),
                "folder": path.parent().map(file_name),
                "title": chat_title(&path),
                "when": chrono::DateTime::<chrono::Local>::from(time).format("%d/%m/%Y às %H:%M").to_string(),
                "size": size,
            })
        })
        .collect()
}

pub fn delete_conversation(profile: &Path, folder: &str, id: &str) -> Result<(), String> {
    manager::require_closed(profile)?;
    let chat = children(&profile.join("projects"))
        .into_iter()
        .filter(|path| file_name(path) == folder)
        .flat_map(|path| children(&path))
        .find(|path| path.is_file() && file_name(path) == format!("{}.jsonl", id))
        .ok_or("Conversa não encontrada. Atualize a lista.")?;
    let mut targets = vec![chat.with_extension("")];
    targets.extend(["file-history", "session-env", "tasks", "debug"].iter().map(|name| profile.join(name).join(id)));
    targets.push(profile.join("debug").join(format!("{}.txt", id)));
    targets.extend(children(&profile.join("todos")).into_iter().filter(|path| file_name(path).starts_with(id)));
    targets.push(chat.clone());
    for target in targets {
        if target.exists() {
            manager::remove_item(&target).map_err(|e| format!("{}: {}", file_name(&target), e))?;
        }
    }
    if let Some(parent) = chat.parent() {
        let _ = fs::remove_dir(parent);
    }
    Ok(())
}

fn desktop_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Claude")).filter(|p| p.is_dir())
}

pub fn has_desktop() -> bool {
    desktop_dir().is_some()
}

pub fn clean_desktop() -> Result<Value, String> {
    let folder = desktop_dir().ok_or("Claude Desktop não encontrado neste usuário.")?;
    let probe = folder.with_file_name("Claude.conferindo");
    if fs::rename(&folder, &probe).is_err() {
        return Err("O Claude Desktop está aberto. Feche-o e tente de novo. Nada foi alterado.".to_string());
    }
    let mut returned = false;
    for _ in 0..50 {
        if fs::rename(&probe, &folder).is_ok() {
            returned = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !returned {
        return Err(format!("Não consegui devolver a pasta ao lugar. Os dados estão intactos em {}.", probe.display()));
    }
    let mut targets = children(&folder.join("logs"));
    targets.extend(children(&folder.join("sentry")));
    for name in ["plan-usage-history.json", "declarative_performance_observer.db", "declarative_performance_observer.db-journal"] {
        targets.push(folder.join(name));
    }
    targets.extend(
        walkdir::WalkDir::new(folder.join("Crashpad"))
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|x| x == "dmp"))
            .map(|e| e.into_path()),
    );
    targets.retain(|path| path.exists());
    let (removed, errors) = manager::remove_all(targets);
    let config = folder.join("config.json");
    let mut signed_out = false;
    if config.is_file() {
        let mut data = manager::read_json(&config)?;
        if let Some(object) = data.as_object_mut() {
            for key in ["oauth:tokenCache", "oauth:tokenCacheV2", "lastKnownAccountUuid"] {
                signed_out |= object.shift_remove(key).is_some();
            }
        }
        if signed_out {
            manager::write_json(&config, &data)?;
        }
    }
    Ok(json!({"removed": removed.len(), "errors": errors.len(), "signedOut": signed_out}))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn run(home: &Path) {
        manager::write_json(&manager::settings_path(), &json!({})).unwrap();
        let name = ".claude-extra";
        let profile = home.join(name);
        for file in ["debug/a.txt", "session-env/s1/x", "todos/s1-agent.json", "history.jsonl", "stats-cache.json", "daemon-auth-cooldown", "settings.json.bak.1", ".claude.json.bak.2", "plugins/cache/p/x", "cache/c"] {
            put(&profile.join(file), "dado");
        }
        for file in ["settings.json", "skills/s/SKILL.md", "plugins/store/p", ".credentials.json"] {
            put(&profile.join(file), "{}");
        }
        let config = json!({"machineID": "m", "projects": {"C:/segredo": {"allowedTools": []}, "C:/mcp": {"mcpServers": {"a": {}}}}, "githubRepoPaths": {"r": ["C:/segredo"]}, "z": 1});
        manager::write_json(&profile.join(".claude.json"), &config).unwrap();
        let targets = deep_targets(&profile);
        assert_eq!(targets.len(), 9);
        put(&profile.join("plugins/installed_plugins.json"), "{\"p\":\"plugins/cache/p\"}");
        assert_eq!(deep_targets(&profile).len(), 8);
        assert_eq!(project_names(&profile).unwrap(), 2);

        let mut all = manager::clean_targets(&profile, false);
        all.extend(targets.clone());
        make_copy(&profile, &all).unwrap();
        assert_eq!(manager::remove_all(all).0.len(), 10);
        forget_projects(&profile).unwrap();
        let after = manager::read_json(&profile.join(".claude.json")).unwrap();
        assert_eq!(after, json!({"machineID": "m", "projects": {"C:/mcp": {"mcpServers": {"a": {}}}}, "z": 1}));
        assert!(profile.join(".credentials.json").exists() && profile.join("skills/s/SKILL.md").exists() && profile.join("plugins/store/p").exists());
        assert!(deep_targets(&profile).is_empty());

        let copies = list_copies(&profile);
        assert_eq!(copies.len(), 1);
        restore_copy(&profile, copies[0]["id"].as_str().unwrap(), "").unwrap();
        assert_eq!(manager::read_json(&profile.join(".claude.json")).unwrap(), config);
        assert_eq!(fs::read_to_string(profile.join("history.jsonl")).unwrap(), "dado");
        assert!(restore_copy(&profile, "..", "").is_err());

        let password = "senha de teste 1";
        vault::protect(&profile, password, password).unwrap();
        make_copy(&profile, &[profile.join("history.jsonl")]).unwrap();
        vault::lock(&profile).unwrap();
        assert!(children(&copies_dir(name)).iter().all(|p| p.is_file()) && children(&copies_dir(name)).len() == 2);
        vault::unlock(name, password).unwrap();
        fs::remove_file(profile.join("history.jsonl")).unwrap();
        let id = list_copies(&profile)[0]["id"].as_str().unwrap().to_string();
        assert!(restore_copy(&profile, &id, "senha errada aqui").is_err());
        restore_copy(&profile, &id, password).unwrap();
        assert!(profile.join("history.jsonl").exists());
        assert!(vault::remove_password(name, password).is_err());
        for copy in list_copies(&profile) {
            delete_copy(&profile, copy["id"].as_str().unwrap()).unwrap();
        }
        vault::remove_password(name, password).unwrap();

        let user = |text: &str| json!({"type": "user", "message": {"content": text}}).to_string();
        put(&profile.join("projects/C--x/s1.jsonl"), &format!("lixo\n{}\n{}\n", user("<command>oi</command>"), user("primeira  pergunta")));
        put(&profile.join("projects/C--x/s1/sub/agente.jsonl"), "x");
        put(&profile.join("projects/C--x/s2.jsonl"), &format!("{}\n{}\n", user("nada"), json!({"type": "custom-title", "customTitle": "Meu título"})));
        put(&profile.join("file-history/s1/f"), "x");
        let chats = conversations(&profile);
        let mut titles: Vec<&str> = chats.iter().map(|c| c["title"].as_str().unwrap()).collect();
        titles.sort();
        assert_eq!(titles, ["Meu título", "primeira pergunta"]);
        assert!(delete_conversation(&profile, "..", "s1").is_err());
        assert!(delete_conversation(&profile, "C--x", "..\\s2").is_err());
        delete_conversation(&profile, "C--x", "s1").unwrap();
        for gone in ["projects/C--x/s1.jsonl", "projects/C--x/s1", "file-history/s1", "session-env/s1", "todos/s1-agent.json"] {
            assert!(!profile.join(gone).exists(), "{}", gone);
        }
        assert!(profile.join("projects/C--x/s2.jsonl").exists());

        std::env::set_var("APPDATA", home.join("roaming"));
        assert!(!has_desktop() && clean_desktop().is_err());
        let desktop = home.join("roaming").join("Claude");
        for file in ["logs/a.log", "sentry/q/b", "plan-usage-history.json", "Crashpad/reports/c.dmp", "ant-did"] {
            put(&desktop.join(file), "{}");
        }
        put(&desktop.join("config.json"), "{\"oauth:tokenCache\":\"t\",\"lastKnownAccountUuid\":\"u\",\"theme\":\"dark\",\"first_launch_at\":1}");
        let held = File::open(desktop.join("ant-did")).unwrap();
        assert!(clean_desktop().is_err());
        drop(held);
        let done = clean_desktop().unwrap();
        assert_eq!(done, json!({"removed": 4, "errors": 0, "signedOut": true}));
        assert_eq!(manager::read_json(&desktop.join("config.json")).unwrap(), json!({"theme": "dark", "first_launch_at": 1}));
        assert!(desktop.join("ant-did").exists());
    }
}
