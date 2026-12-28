use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub const PRIVACY: [(&str, &str); 4] = [
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    ("DISABLE_TELEMETRY", "1"),
    ("DISABLE_ERROR_REPORTING", "1"),
    ("DO_NOT_TRACK", "1"),
];

pub const CLEAN_DIRS: [&str; 6] = ["sessions", "cache", "telemetry", "backups", "file-history", "downloads"];
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn home() -> PathBuf {
    if let Ok(p) = std::env::var("USERPROFILE") {
        return PathBuf::from(p);
    }
    let drive = std::env::var("HOMEDRIVE").unwrap_or_default();
    let path = std::env::var("HOMEPATH").unwrap_or_default();
    PathBuf::from(format!("{}{}", drive, path))
}

pub fn settings_path() -> PathBuf {
    home().join(".t3").join("userdata").join("settings.json")
}

pub fn privacy_env_value() -> Value {
    let mut map = Map::new();
    for (k, v) in PRIVACY {
        map.insert(k.to_string(), json!(v));
    }
    Value::Object(map)
}

pub fn read_json(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    let slice = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) { &bytes[3..] } else { &bytes[..] };
    let text = std::str::from_utf8(slice).map_err(|e| format!("{}: {}", path.display(), e))?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let data: Value = serde_json::from_str(trimmed).map_err(|e| format!("{}: {}", path.display(), e))?;
    if !data.is_object() {
        return Err(format!("{} não contém um objeto JSON", path.display()));
    }
    Ok(data)
}

pub fn write_json(path: &Path, data: &Value) -> Result<(), String> {
    let tmp = path.with_file_name(format!("{}.tmp", file_name(path)));
    let body = serde_json::to_string_pretty(data).map_err(|e| e.to_string())? + "\n";
    fs::write(&tmp, body).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn backup_file(path: &Path, tag: &str) -> Result<PathBuf, String> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%6f").to_string();
    let target = path.with_file_name(format!("{}.{}.{}", file_name(path), tag, stamp));
    fs::copy(path, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

fn pathext() -> Vec<String> {
    std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
        .split(';')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

pub fn which(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let names: Vec<String> = if Path::new(name).extension().is_some() {
        vec![name.to_string()]
    } else {
        pathext().iter().map(|ext| format!("{}{}", name, ext)).collect()
    };
    for dir in std::env::split_paths(&path).filter(|d| !d.as_os_str().is_empty()) {
        for name in &names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    None
}

pub fn find_cli() -> Option<String> {
    if let Some(found) = which("claude") {
        return Some(found);
    }
    let candidates = [
        home().join(".local/bin/claude.exe"),
        home().join("AppData/Roaming/npm/node_modules/@anthropic-ai/claude-code/bin/claude.exe"),
    ];
    for candidate in candidates {
        if candidate.exists() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

pub fn get_machine_id() -> String {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
    use winreg::RegKey;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    match hklm.open_subkey_with_flags(r"SOFTWARE\Microsoft\Cryptography", KEY_READ | KEY_WOW64_64KEY) {
        Ok(key) => key.get_value::<String, _>("MachineGuid").unwrap_or_else(|_| "indisponível".to_string()),
        Err(_) => "indisponível".to_string(),
    }
}

pub fn is_default(profile: &Path) -> bool {
    normalize(profile) == normalize(&home().join(".claude"))
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    normalize(a) == normalize(b)
}

fn normalize(path: &Path) -> String {
    path.to_string_lossy().to_lowercase().replace('/', "\\").trim_end_matches('\\').to_string()
}

fn expand(raw: &str) -> PathBuf {
    let mut text = raw.to_string();
    while let Some(start) = text.find('%') {
        if let Some(rel_end) = text[start + 1..].find('%') {
            let end = start + 1 + rel_end;
            let name = &text[start + 1..end];
            let value = std::env::var(name).unwrap_or_else(|_| format!("%{}%", name));
            text = format!("{}{}{}", &text[..start], value, &text[end + 1..]);
        } else {
            break;
        }
    }
    if let Some(rest) = text.strip_prefix('~') {
        return home().join(rest.trim_start_matches(['/', '\\']));
    }
    PathBuf::from(text)
}

pub fn t3_instances() -> Result<Map<String, Value>, String> {
    let path = settings_path();
    if !path.exists() {
        return Ok(Map::new());
    }
    let data = read_json(&path)?;
    match data.get("providerInstances") {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(instances)) => Ok(instances.clone()),
        Some(_) => Err(format!("campo \"providerInstances\" inválido em {}", path.display())),
    }
}

pub fn t3_home(entry: &Value) -> PathBuf {
    let home_path = entry.get("config").and_then(|c| c.get("homePath")).and_then(|h| h.as_str());
    match home_path {
        Some(value) => expand(value),
        None => home().join(".claude"),
    }
}

pub fn t3_names(profile: &Path) -> Result<Vec<String>, String> {
    let target = normalize(profile);
    Ok(t3_instances()?
        .iter()
        .filter(|(_, entry)| {
            entry.get("driver").and_then(|d| d.as_str()) == Some("claudeAgent")
                && normalize(&t3_home(entry)) == target
        })
        .map(|(key, _)| key.clone())
        .collect())
}

pub fn discover_profiles() -> Result<Vec<PathBuf>, String> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let add = |path: PathBuf, found: &mut Vec<PathBuf>, seen: &mut HashSet<String>| {
        let key = normalize(&path);
        if seen.insert(key) {
            found.push(path);
        }
    };
    if let Ok(entries) = fs::read_dir(home()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = file_name(&path);
            if (name == ".claude" || name.starts_with(".claude-")) && name != ".claude-session-sync" {
                add(path, &mut found, &mut seen);
            }
        }
    }
    for entry in t3_instances()?.values() {
        if entry.get("driver").and_then(|d| d.as_str()) == Some("claudeAgent") {
            let candidate = t3_home(entry);
            if candidate.is_dir() {
                add(candidate, &mut found, &mut seen);
            }
        }
    }
    found.retain(|p| !(same_path(p, &home().join(file_name(p))) && crate::vault::is_locked(&file_name(p))));
    found.sort_by(|a, b| normalize(a).cmp(&normalize(b)));
    Ok(found)
}

pub fn isolated_env(profile: &Path) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(k, _)| {
            let key = k.to_string_lossy().to_uppercase();
            !key.starts_with("OTEL_") && key != "CLAUDE_CONFIG_DIR" && !PRIVACY.iter().any(|(name, _)| *name == key)
        })
        .collect();
    if !is_default(profile) {
        env.push(("CLAUDE_CONFIG_DIR".into(), profile.as_os_str().to_os_string()));
    }
    for (k, v) in PRIVACY {
        env.push((k.into(), v.into()));
    }
    env
}

pub fn claude_json_path(profile: &Path) -> PathBuf {
    if is_default(profile) {
        home().join(".claude.json")
    } else {
        profile.join(".claude.json")
    }
}

pub fn account_ids(profile: &Path) -> Result<Value, String> {
    let path = claude_json_path(profile);
    let mut result = Map::new();
    for key in ["email", "accountUuid", "userID", "machineID"] {
        result.insert(key.to_string(), Value::Null);
    }
    if !path.exists() {
        return Ok(Value::Object(result));
    }
    let data = read_json(&path)?;
    let empty = Value::Object(Map::new());
    let account = data.get("oauthAccount").filter(|v| v.is_object()).unwrap_or(&empty);
    result.insert("email".to_string(), account.get("emailAddress").cloned().unwrap_or(Value::Null));
    result.insert("accountUuid".to_string(), account.get("accountUuid").cloned().unwrap_or(Value::Null));
    result.insert("userID".to_string(), data.get("userID").cloned().unwrap_or(Value::Null));
    result.insert("machineID".to_string(), data.get("machineID").cloned().unwrap_or(Value::Null));
    Ok(Value::Object(result))
}

pub fn generate_account_id(name: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{}_{}", name, uuid::Uuid::new_v4()).as_bytes());
    hex(&hasher.finalize())[..16].to_uppercase()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

pub fn privacy_ok(profile: &Path) -> Result<bool, String> {
    let path = profile.join("settings.json");
    if !path.exists() {
        return Ok(false);
    }
    let env = read_json(&path)?;
    let env = env.get("env");
    match env.and_then(|v| v.as_object()) {
        Some(obj) => Ok(PRIVACY.iter().all(|(k, v)| obj.get(*k).and_then(|x| x.as_str()) == Some(*v))),
        None => Ok(false),
    }
}

pub fn apply_privacy(profile: &Path) -> Result<bool, String> {
    let path = profile.join("settings.json");
    let exists = path.exists();
    let mut data = Value::Object(Map::new());
    if exists {
        let bytes = fs::read(&path).map_err(|e| e.to_string())?;
        let has_bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        data = read_json(&path)?;
        if privacy_ok(profile)? && !has_bom {
            return Ok(false);
        }
    }
    let obj = data.as_object_mut().ok_or_else(|| format!("campo \"env\" inválido em {}", path.display()))?;
    if !obj.contains_key("env") {
        obj.insert("env".to_string(), Value::Object(Map::new()));
    }
    if !obj.get("env").map(|v| v.is_object()).unwrap_or(false) {
        return Err(format!("campo \"env\" inválido em {}", path.display()));
    }
    if exists {
        backup_file(&path, "bak")?;
    }
    let env = obj.get_mut("env").unwrap().as_object_mut().unwrap();
    for (k, v) in PRIVACY {
        env.insert(k.to_string(), json!(v));
    }
    write_json(&path, &data)?;
    Ok(true)
}

fn files_in(directory: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(directory)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .collect()
}

pub fn size_mb(directory: &Path) -> f64 {
    let mut total: u64 = 0;
    for path in files_in(directory) {
        if let Ok(meta) = fs::metadata(&path) {
            total += meta.len();
        }
    }
    total as f64 / (1024.0 * 1024.0)
}

pub fn tree_hash(directory: &Path) -> String {
    if !directory.is_dir() {
        return "ausente".to_string();
    }
    let mut files = files_in(directory);
    files.sort_by(|a, b| a.to_string_lossy().to_lowercase().cmp(&b.to_string_lossy().to_lowercase()));
    let mut hasher = Sha256::new();
    for path in files {
        let rel = path.strip_prefix(directory).unwrap_or(&path);
        hasher.update(rel.to_string_lossy().as_bytes());
        match fs::read(&path) {
            Ok(bytes) => hasher.update(&bytes),
            Err(_) => hasher.update(b"ilegivel"),
        }
    }
    hex(&hasher.finalize())[..16].to_string()
}

pub fn count_items(directory: &Path) -> usize {
    match fs::read_dir(directory) {
        Ok(entries) => entries.flatten().count(),
        Err(_) => 0,
    }
}

pub fn random_sha256() -> String {
    let mut hasher = Sha256::new();
    hasher.update(uuid::Uuid::new_v4().to_string().as_bytes());
    hex(&hasher.finalize())
}

pub fn rotate_machine_ids(profile: &Path) -> Result<Vec<String>, String> {
    let path = claude_json_path(profile);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let mut data = read_json(&path)?;
    let obj = data.as_object_mut().ok_or_else(|| "estrutura inválida".to_string())?;
    let mut changed = Vec::new();
    for name in ["machineID", "userID"] {
        obj.insert(name.to_string(), json!(random_sha256()));
        changed.push(name.to_string());
    }
    if obj.contains_key("anonymousId") {
        obj.insert("anonymousId".to_string(), json!(format!("claudecode_{}", &random_sha256()[..32])));
        changed.push("anonymousId".to_string());
    }
    if let Some(chrome) = obj.get_mut("chromeExtension").and_then(|v| v.as_object_mut()) {
        for name in ["deviceId", "pairedDeviceId"] {
            if chrome.contains_key(name) {
                chrome.insert(name.to_string(), json!(random_sha256()[..16].to_string()));
                changed.push(name.to_string());
            }
        }
    }
    for name in ["lastHeartbeatTime", "oauthAccount"] {
        let truthy = match obj.get(name) {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(Value::String(s)) => !s.is_empty(),
            Some(Value::Array(a)) => !a.is_empty(),
            Some(Value::Object(o)) => !o.is_empty(),
            Some(Value::Number(n)) => n.as_f64().map(|x| x != 0.0).unwrap_or(true),
        };
        if truthy {
            obj.insert(name.to_string(), Value::Null);
            changed.push(name.to_string());
        }
    }
    backup_file(&path, "bak")?;
    write_json(&path, &data)?;
    Ok(changed)
}

pub fn running_claude_pids() -> HashSet<String> {
    let output = Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq claude.exe", "/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let mut pids = HashSet::new();
    if let Ok(output) = output {
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let row = parse_csv(line);
            if row.len() > 1 {
                pids.insert(row[1].clone());
            }
        }
    }
    pids
}

fn parse_csv(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if in_quotes && chars.peek() == Some(&'"') => {
                current.push('"');
                chars.next();
            }
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                fields.push(std::mem::take(&mut current));
            }
            _ => current.push(c),
        }
    }
    fields.push(current);
    fields
}

pub fn in_use(profile: &Path, pids: Option<&HashSet<String>>) -> bool {
    let sessions = profile.join("sessions");
    if !sessions.is_dir() {
        return false;
    }
    let owned;
    let pids = match pids {
        Some(p) => p,
        None => {
            owned = running_claude_pids();
            &owned
        }
    };
    if let Ok(entries) = fs::read_dir(&sessions) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    if pids.contains(stem) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

pub fn require_closed(profile: &Path) -> Result<(), String> {
    if in_use(profile, None) {
        return Err(format!("O Claude está aberto em {}. Feche-o antes de limpar. Nada foi alterado.", file_name(profile)));
    }
    Ok(())
}

pub fn clean_targets(profile: &Path, projects: bool) -> Vec<PathBuf> {
    let mut names: Vec<&str> = CLEAN_DIRS.to_vec();
    if projects {
        names.push("projects");
    }
    let mut targets = Vec::new();
    for name in names {
        let dir = profile.join(name);
        if dir.is_dir() {
            if let Ok(entries) = fs::read_dir(&dir) {
                let mut items: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
                items.sort_by(|a, b| a.to_string_lossy().to_lowercase().cmp(&b.to_string_lossy().to_lowercase()));
                targets.extend(items);
            }
        }
    }
    targets
}

pub fn clear_readonly(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

pub fn remove_item(path: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        for entry in walkdir::WalkDir::new(path).contents_first(true) {
            if let Ok(entry) = entry {
                clear_readonly(entry.path());
            }
        }
        fs::remove_dir_all(path)
    } else {
        if !meta.file_type().is_symlink() {
            clear_readonly(path);
        }
        fs::remove_file(path)
    }
}

pub fn clean_native(profile: &Path, projects: bool) -> (Vec<PathBuf>, Vec<(Option<PathBuf>, String)>) {
    remove_all(clean_targets(profile, projects))
}

pub fn remove_all(targets: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<(Option<PathBuf>, String)>) {
    let mut removed = Vec::new();
    let mut errors = Vec::new();
    for item in targets {
        match remove_item(&item) {
            Ok(()) => removed.push(item),
            Err(e) => errors.push((Some(item), e.to_string())),
        }
    }
    (removed, errors)
}

pub fn snapshot(profile: &Path) -> Result<Value, String> {
    let mut items = Map::new();
    for name in CLEAN_DIRS.iter().chain(["projects"].iter()) {
        items.insert(name.to_string(), json!(count_items(&profile.join(name))));
    }
    let mut hashes = Map::new();
    for name in ["cache", "projects"] {
        hashes.insert(name.to_string(), json!(tree_hash(&profile.join(name))));
    }
    Ok(json!({
        "size": size_mb(profile),
        "items": Value::Object(items),
        "hashes": Value::Object(hashes),
        "ids": account_ids(profile)?,
    }))
}

pub fn next_number() -> Result<i64, String> {
    let mut used = vec![0i64];
    if let Ok(entries) = fs::read_dir(home()) {
        for entry in entries.flatten() {
            let name = file_name(&entry.path());
            if let Some(rest) = name.strip_prefix(".claude-conta") {
                if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(n) = rest.parse::<i64>() {
                        used.push(n);
                    }
                }
            }
        }
    }
    for name in crate::vault::locked_names() {
        if let Some(n) = name.strip_prefix(".claude-conta").and_then(|rest| rest.parse::<i64>().ok()) {
            used.push(n);
        }
    }
    for key in t3_instances()?.keys() {
        if let Some(rest) = key.strip_prefix("claude-conta-") {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(n) = rest.parse::<i64>() {
                    used.push(n);
                }
            }
        }
    }
    Ok(used.into_iter().max().unwrap_or(0) + 1)
}

pub fn register_t3(number: i64, profile: &Path) -> Result<String, String> {
    let path = settings_path();
    if !path.exists() {
        return Err(format!("configuração do T3 Code não encontrada em {}", path.display()));
    }
    let mut data = read_json(&path)?;
    let obj = data.as_object_mut().ok_or_else(|| "settings inválido".to_string())?;
    if !obj.contains_key("providerInstances") {
        obj.insert("providerInstances".to_string(), Value::Object(Map::new()));
    }
    let key = format!("claude-conta-{}", number);
    let instances = obj.get_mut("providerInstances").unwrap().as_object_mut().ok_or_else(|| "providerInstances inválido".to_string())?;
    if instances.contains_key(&key) {
        return Err(format!("{} já existe no T3 Code", key));
    }
    let environment: Vec<Value> = PRIVACY
        .iter()
        .map(|(k, v)| json!({"name": k, "value": v, "sensitive": false}))
        .collect();
    instances.insert(
        key.clone(),
        json!({
            "driver": "claudeAgent",
            "displayName": format!("Claude - Conta {}", number),
            "enabled": true,
            "environment": environment,
            "config": {"homePath": profile.to_string_lossy()},
        }),
    );
    backup_file(&path, "backup")?;
    write_json(&path, &data)?;
    Ok(key)
}

pub fn auth_info(cli: &str, profile: &Path) -> Option<Value> {
    let output = Command::new(cli)
        .args(["auth", "status"])
        .env_clear()
        .envs(isolated_env(profile))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let info: Value = serde_json::from_str(text.trim()).ok()?;
    if info.get("loggedIn").and_then(|v| v.as_bool()).unwrap_or(false) {
        Some(info)
    } else {
        None
    }
}

pub fn create_profile() -> Result<(i64, PathBuf), String> {
    let number = next_number()?;
    let profile = home().join(format!(".claude-conta{}", number));
    fs::create_dir(&profile).map_err(|e| e.to_string())?;
    apply_privacy(&profile)?;
    Ok((number, profile))
}

pub fn open_url(url: &str) -> Result<(), String> {
    use windows::core::{w, HSTRING};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    if !url.starts_with("https://") {
        return Err("Link de login inválido.".to_string());
    }
    let target = HSTRING::from(url);
    let result = unsafe { ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL) };
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err("Não consegui abrir o navegador. Use Copiar link.".to_string())
    }
}

pub fn kill_tree(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

pub fn copy_text(text: &str) -> Result<(), String> {
    let mut child = Command::new("clip")
        .stdin(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    child.stdin.as_mut().ok_or("sem stdin")?.write_all(&bytes).map_err(|e| e.to_string())?;
    child.wait().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn copy_secret(text: &str) -> Result<(), String> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    unsafe fn put(format: u32, bytes: &[u8]) -> windows::core::Result<()> {
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            let target = GlobalLock(memory) as *mut u8;
            if target.is_null() {
                let _ = GlobalFree(Some(memory));
                return Err(windows::core::Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
            let _ = GlobalUnlock(memory);
            if let Err(e) = SetClipboardData(format, Some(HANDLE(memory.0))) {
                let _ = GlobalFree(Some(memory));
                return Err(e);
            }
            Ok(())
        }
    }

    let private: [PCWSTR; 3] = [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("CanIncludeInClipboardHistory"),
        w!("CanUploadToCloudClipboard"),
    ];
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|unit| unit.to_le_bytes()).collect();
    unsafe {
        OpenClipboard(None).map_err(|e| e.to_string())?;
        let result = (|| {
            EmptyClipboard()?;
            for name in private {
                put(RegisterClipboardFormatW(name), &[0u8; 4])?;
            }
            put(13, &bytes)
        })();
        if result.is_err() {
            let _ = EmptyClipboard();
        }
        let _ = CloseClipboard();
        result.map_err(|e| e.to_string())
    }
}

pub fn open_folder(profile: &Path) {
    let _ = Command::new("explorer.exe").arg(profile).spawn();
}

pub fn open_cleaner(profile: &Path, apply: bool) -> Result<(), String> {
    let npx = which("npx.cmd").or_else(|| which("npx")).ok_or("npx não encontrado. Instale o Node.js.")?;
    let mut args = vec!["--yes".to_string(), "claude-cleaner".to_string(), "--claude-dir".to_string(), profile.to_string_lossy().into_owned()];
    if !apply {
        args.push("--dry-run".to_string());
    }
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    Command::new(npx)
        .args(args)
        .env_clear()
        .envs(isolated_env(profile))
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
