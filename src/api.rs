use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{json, Map, Value};

use crate::{extra, manager, vault};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn guarded<F: FnOnce() -> Result<Value, String>>(work: F) -> Value {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok(Ok(data)) => json!({"ok": true, "data": data}),
        Ok(Err(error)) => json!({"ok": false, "error": error}),
        Err(_) => json!({"ok": false, "error": "Erro interno do programa. Tente de novo."}),
    }
}

pub fn respond(state: &Arc<Mutex<ApiState>>, method: &str, args: &Value) -> Value {
    guarded(|| dispatch(state, method, args))
}

fn ansi_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)").unwrap())
}

fn url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"https://[^\s\x00-\x1f"'<>]+"#).unwrap())
}

fn config_path() -> PathBuf {
    manager::home().join(".claude-manager.json")
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn rel(profile: &Path, item: &Path) -> String {
    item.strip_prefix(profile).unwrap_or(item).to_string_lossy().into_owned()
}

struct JobInner {
    cancelled: bool,
    output: String,
    url: Option<String>,
    stage: String,
    error: Option<String>,
    result: Option<Value>,
    profile: PathBuf,
}

pub struct LoginJob {
    inner: Arc<Mutex<JobInner>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    _child: Arc<Mutex<Child>>,
    pid: u32,
    handle: Mutex<Option<JoinHandle<()>>>,
}

pub struct ApiState {
    job: Option<Arc<LoginJob>>,
    marks: HashMap<String, Value>,
}

impl ApiState {
    pub fn new() -> Self {
        ApiState { job: None, marks: HashMap::new() }
    }
}

fn discard(profile: &Path) {
    for _ in 0..10 {
        let _ = std::fs::remove_dir_all(profile);
        if !profile.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(200));
    }
}

fn read_stream<R: Read>(mut reader: R, inner: Arc<Mutex<JobInner>>) {
    let mut buf = [0u8; 4096];
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let chunk = String::from_utf8_lossy(&buf[..n]);
                let mut guard = lock(&inner);
                guard.output.push_str(&chunk);
                let stripped = ansi_re().replace_all(&guard.output, "").into_owned();
                if let Some(m) = url_re().find(&stripped) {
                    guard.url = Some(m.as_str().to_string());
                }
            }
        }
    }
}

fn finish(inner: &Arc<Mutex<JobInner>>, profile: &Path, number: i64, info: Value) {
    if let Err(e) = manager::apply_privacy(profile) {
        let mut guard = lock(&inner);
        guard.error = Some(e);
        guard.stage = "failed".to_string();
        return;
    }
    let ids = match manager::account_ids(profile) {
        Ok(v) => v,
        Err(e) => {
            let mut guard = lock(&inner);
            guard.error = Some(e);
            guard.stage = "failed".to_string();
            return;
        }
    };
    let email = ids
        .get("email")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or_else(|| info.get("email").cloned().unwrap_or(Value::Null));
    let result = json!({
        "name": file_name(profile),
        "email": email,
        "plan": info.get("subscriptionType").cloned().unwrap_or(Value::Null),
    });
    match manager::register_t3(number, profile) {
        Ok(key) => {
            let mut guard = lock(&inner);
            let mut r = result;
            r["t3"] = json!(key);
            guard.result = Some(r);
            guard.stage = "done".to_string();
        }
        Err(e) => {
            let mut guard = lock(&inner);
            guard.result = Some(result);
            guard.error = Some(format!("O login funcionou, mas o cadastro no T3 Code falhou: {}", e));
            guard.stage = "partial".to_string();
        }
    }
}

impl LoginJob {
    fn new(cli: &str) -> Result<LoginJob, String> {
        let (number, profile) = manager::create_profile()?;
        let env = manager::isolated_env(&profile);
        let spawned = Command::new(cli)
            .args(["auth", "login", "--claudeai"])
            .env_clear()
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                discard(&profile);
                return Err(e.to_string());
            }
        };
        let pid = child.id();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let stdin = child.stdin.take();
        let inner = Arc::new(Mutex::new(JobInner {
            cancelled: false,
            output: String::new(),
            url: None,
            stage: "waiting".to_string(),
            error: None,
            result: None,
            profile: profile.clone(),
        }));
        let child = Arc::new(Mutex::new(child));
        {
            let inner = inner.clone();
            thread::spawn(move || read_stream(stderr, inner));
        }
        let handle = {
            let inner = inner.clone();
            let child = child.clone();
            let cli = cli.to_string();
            let profile = profile.clone();
            thread::spawn(move || {
                read_stream(stdout, inner.clone());
                {
                    let _ = lock(&child).wait();
                }
                let cancelled = {
                    let mut guard = lock(&inner);
                    if !guard.cancelled {
                        guard.stage = "finishing".to_string();
                    }
                    guard.cancelled
                };
                let info = if cancelled { None } else { manager::auth_info(&cli, &profile) };
                match info {
                    None => {
                        discard(&profile);
                        let mut guard = lock(&inner);
                        guard.error = Some("O login não foi concluído. Nada foi criado nem cadastrado.".to_string());
                        guard.stage = if guard.cancelled { "cancelled".to_string() } else { "failed".to_string() };
                    }
                    Some(info) => finish(&inner, &profile, number, info),
                }
            })
        };
        Ok(LoginJob {
            inner,
            stdin: Arc::new(Mutex::new(stdin)),
            _child: child,
            pid,
            handle: Mutex::new(Some(handle)),
        })
    }

    fn stage(&self) -> String {
        lock(&self.inner).stage.clone()
    }

    fn send_code(&self, code: &str) -> Result<(), String> {
        let mut guard = lock(&self.stdin);
        let stdin = guard.as_mut().ok_or("sem entrada disponível")?;
        stdin.write_all(format!("{}\n", code).as_bytes()).map_err(|e| e.to_string())?;
        stdin.flush().map_err(|e| e.to_string())?;
        Ok(())
    }

    fn cancel(&self) {
        {
            let mut guard = lock(&self.inner);
            if guard.stage != "waiting" {
                return;
            }
            guard.cancelled = true;
        }
        manager::kill_tree(self.pid);
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if lock(&self.handle).as_ref().map(|h| h.is_finished()).unwrap_or(true) {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn state(&self) -> Value {
        let guard = lock(&self.inner);
        let text = ansi_re().replace_all(&guard.output, "").into_owned();
        let no_url = url_re().replace_all(&text, "").into_owned();
        let lines: Vec<&str> = no_url.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
        let message = match lines.last() {
            Some(last) => {
                let chars: Vec<char> = last.chars().collect();
                let start = chars.len().saturating_sub(200);
                chars[start..].iter().collect::<String>()
            }
            None => String::new(),
        };
        json!({
            "stage": guard.stage,
            "url": guard.url,
            "error": guard.error,
            "result": guard.result,
            "message": message,
            "profile": guard.profile.to_string_lossy(),
        })
    }
}

fn config_auto_clean() -> Result<Vec<String>, String> {
    let path = config_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    Ok(manager::read_json(&path)?
        .get("autoClean")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default())
}

fn current_job(state: &Arc<Mutex<ApiState>>) -> Option<Arc<LoginJob>> {
    lock(state).job.clone()
}

fn find_profile(name: &str) -> Result<PathBuf, String> {
    for profile in manager::discover_profiles()? {
        if profile.to_string_lossy() == name {
            return Ok(profile);
        }
    }
    Err("Perfil não encontrado. Atualize a lista.".to_string())
}

fn describe(profile: &Path, pids: &std::collections::HashSet<String>, auto: &[String]) -> Result<Value, String> {
    let mut folders: Map<String, Value> = Map::new();
    let mut loose = 0.0f64;
    if let Ok(entries) = std::fs::read_dir(profile) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.insert(file_name(&path), json!(manager::size_mb(&path)));
            } else if let Ok(meta) = entry.metadata() {
                loose += meta.len() as f64 / (1024.0 * 1024.0);
            }
        }
    }
    let mut cleanable = 0.0f64;
    for name in manager::CLEAN_DIRS {
        if let Some(v) = folders.remove(name) {
            cleanable += v.as_f64().unwrap_or(0.0);
        }
    }
    let projects = folders.remove("projects").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let plugins = folders.remove("plugins").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let other: f64 = folders.values().filter_map(|v| v.as_f64()).sum::<f64>() + loose;

    let mut error = Value::Null;
    let mut ids = json!({"email": null, "accountUuid": null, "userID": null, "machineID": null});
    let mut privacy = false;
    match (manager::account_ids(profile), manager::privacy_ok(profile)) {
        (Ok(i), Ok(p)) => {
            ids = i;
            privacy = p;
        }
        (Err(e), _) | (_, Err(e)) => error = json!(e),
    }

    let mut counts = Map::new();
    for name in ["projects", "sessions", "telemetry"] {
        counts.insert(name.to_string(), json!(manager::count_items(&profile.join(name))));
    }

    Ok(json!({
        "path": profile.to_string_lossy(),
        "name": file_name(profile),
        "accountId": manager::generate_account_id(&file_name(profile)),
        "ids": ids,
        "privacy": privacy,
        "t3": manager::t3_names(profile)?,
        "inUse": manager::in_use(profile, Some(pids)),
        "protected": vault::is_protected(&file_name(profile)),
        "lockOnClose": vault::lock_on_close(&file_name(profile)),
        "autoClean": auto.iter().any(|p| p == &profile.to_string_lossy()),
        "error": error,
        "size": cleanable + projects + plugins + other,
        "parts": {"projects": projects, "plugins": plugins, "cleanable": cleanable, "other": other},
        "counts": Value::Object(counts),
    }))
}

fn arg_str(args: &Value, i: usize) -> Result<String, String> {
    args.get(i).and_then(|v| v.as_str()).map(|s| s.to_string()).ok_or_else(|| "argumento ausente".to_string())
}

fn arg_bool(args: &Value, i: usize) -> bool {
    args.get(i).and_then(|v| v.as_bool()).unwrap_or(false)
}

fn clean_list(profile: &Path, projects: bool, deep: bool) -> Vec<PathBuf> {
    let mut targets = manager::clean_targets(profile, projects);
    if deep {
        targets.extend(extra::deep_targets(profile));
    }
    targets
}

pub fn dispatch(state: &Arc<Mutex<ApiState>>, method: &str, args: &Value) -> Result<Value, String> {
    match method {
        "load" => {
            let pids = manager::running_claude_pids();
            let auto = config_auto_clean()?;
            let mut profiles: Vec<Value> =
                manager::discover_profiles()?.iter().map(|p| describe(p, &pids, &auto)).collect::<Result<_, _>>()?;
            for name in vault::locked_names() {
                profiles.push(json!({"path": manager::home().join(&name).to_string_lossy(), "name": name, "locked": true}));
            }
            profiles.sort_by_key(|p| p["name"].as_str().unwrap_or_default().to_lowercase());
            Ok(json!({"machineId": manager::get_machine_id(), "profiles": profiles, "desktop": extra::has_desktop()}))
        }
        "copies" => Ok(json!(extra::list_copies(&find_profile(&arg_str(args, 0)?)?))),
        "restore_copy" => extra::restore_copy(&find_profile(&arg_str(args, 0)?)?, &arg_str(args, 1)?, &arg_str(args, 2)?).map(|_| Value::Null),
        "delete_copy" => extra::delete_copy(&find_profile(&arg_str(args, 0)?)?, &arg_str(args, 1)?).map(|_| Value::Null),
        "conversations" => Ok(json!(extra::conversations(&find_profile(&arg_str(args, 0)?)?))),
        "delete_conversation" => {
            extra::delete_conversation(&find_profile(&arg_str(args, 0)?)?, &arg_str(args, 1)?, &arg_str(args, 2)?).map(|_| Value::Null)
        }
        "clean_desktop" => extra::clean_desktop(),
        "password_new" => Ok(json!(vault::generate_password())),
        "copy_secret" => manager::copy_secret(&arg_str(args, 0)?).map(|_| Value::Null),
        "protect" => vault::protect(&find_profile(&arg_str(args, 0)?)?, &arg_str(args, 1)?, &arg_str(args, 2)?).map(|_| Value::Null),
        "lock" => vault::lock(&find_profile(&arg_str(args, 0)?)?).map(|w| json!(w)),
        "unlock" => vault::unlock(&arg_str(args, 0)?, &arg_str(args, 1)?).map(|w| json!(w)),
        "change_password" => {
            vault::change_password(&arg_str(args, 0)?, &arg_str(args, 1)?, &arg_str(args, 2)?, &arg_str(args, 3)?).map(|_| Value::Null)
        }
        "remove_password" => vault::remove_password(&arg_str(args, 0)?, &arg_str(args, 1)?).map(|_| Value::Null),
        "set_lock_on_close" => vault::set_lock_on_close(&arg_str(args, 0)?, arg_bool(args, 1)).map(|_| Value::Null),
        "lock_all" => {
            let results = vault::lock_many(false);
            let locked = results.values().filter(|r| r.is_ok()).count();
            let mut problems: Vec<String> = results
                .into_iter()
                .filter_map(|(name, result)| match result {
                    Ok(None) => None,
                    Ok(Some(text)) | Err(text) => Some(format!("{}: {}", name, text)),
                })
                .collect();
            problems.sort();
            Ok(json!({"locked": locked, "problems": problems}))
        }
        "harden_all" => {
            let mut results = Vec::new();
            for profile in manager::discover_profiles()? {
                match manager::apply_privacy(&profile) {
                    Ok(changed) => results.push(json!({"name": file_name(&profile), "changed": changed, "error": null})),
                    Err(e) => results.push(json!({"name": file_name(&profile), "changed": false, "error": e})),
                }
            }
            Ok(json!(results))
        }
        "simulate" => {
            let profile = find_profile(&arg_str(args, 0)?)?;
            let projects = arg_bool(args, 1);
            let mut items = Vec::new();
            for item in clean_list(&profile, projects, arg_bool(args, 2)) {
                let size = if item.is_dir() {
                    manager::size_mb(&item)
                } else {
                    std::fs::metadata(&item).map(|m| m.len() as f64 / (1024.0 * 1024.0)).unwrap_or(0.0)
                };
                items.push(json!({"path": rel(&profile, &item), "size": size}));
            }
            if arg_bool(args, 2) {
                let names = extra::project_names(&profile)?;
                if names > 0 {
                    items.push(json!({"path": format!(".claude.json: {} nomes de projetos", names), "size": 0.0}));
                }
            }
            Ok(json!(items))
        }
        "clean" => {
            let profile = find_profile(&arg_str(args, 0)?)?;
            let projects = arg_bool(args, 1);
            let rotate_ids = arg_bool(args, 2);
            manager::require_closed(&profile)?;
            let before = manager::snapshot(&profile)?;
            let deep = arg_bool(args, 3);
            let targets = clean_list(&profile, projects, deep);
            if arg_bool(args, 4) {
                extra::make_copy(&profile, &targets)?;
            }
            let (removed, mut errors) = manager::remove_all(targets);
            if deep {
                if let Err(e) = extra::forget_projects(&profile) {
                    errors.push((None, format!("nomes de projetos, {}", e)));
                }
            }
            if rotate_ids {
                if let Err(e) = manager::rotate_machine_ids(&profile) {
                    errors.push((None, e));
                }
            }
            let error_lines: Vec<String> = errors
                .iter()
                .map(|(item, exc)| match item {
                    Some(p) => format!("{}: {}", rel(&profile, p), exc),
                    None => format!(".claude.json: {}", exc),
                })
                .collect();
            Ok(json!({
                "removed": removed.len(),
                "errors": error_lines,
                "before": before,
                "after": manager::snapshot(&profile)?,
            }))
        }
        "set_auto_clean" => {
            let profile = find_profile(&arg_str(args, 0)?)?;
            let enabled = arg_bool(args, 1);
            let path = profile.to_string_lossy().into_owned();
            let mut paths: Vec<String> = config_auto_clean()?.into_iter().filter(|p| p != &path).collect();
            if enabled {
                paths.push(path);
            }
            let config_file = config_path();
            let mut config = if config_file.exists() { manager::read_json(&config_file)? } else { Value::Object(Map::new()) };
            config.as_object_mut().ok_or("config inválida")?.insert("autoClean".to_string(), json!(paths));
            manager::write_json(&config_file, &config)?;
            Ok(Value::Null)
        }
        "auto_clean" => {
            let marked = config_auto_clean()?;
            let mut removed_total = 0usize;
            let mut errors_total = 0usize;
            let mut skipped: Vec<String> = Vec::new();
            if marked.is_empty() {
                return Ok(json!({"removed": 0, "errors": 0, "skipped": skipped}));
            }
            let pids = manager::running_claude_pids();
            for profile in manager::discover_profiles()? {
                if !marked.iter().any(|p| p == &profile.to_string_lossy()) {
                    continue;
                }
                if manager::in_use(&profile, Some(&pids)) {
                    skipped.push(file_name(&profile));
                    continue;
                }
                let (removed, errors) = manager::clean_native(&profile, false);
                removed_total += removed.len();
                errors_total += errors.len();
            }
            Ok(json!({"removed": removed_total, "errors": errors_total, "skipped": skipped}))
        }
        "mark" => {
            let name = arg_str(args, 0)?;
            let profile = find_profile(&name)?;
            let snap = manager::snapshot(&profile)?;
            lock(&state).marks.insert(name, snap);
            Ok(Value::Null)
        }
        "compare" => {
            let name = arg_str(args, 0)?;
            let before = lock(&state).marks.get(&name).cloned().ok_or("Marque o estado atual antes de comparar.")?;
            let profile = find_profile(&name)?;
            Ok(json!({"before": before, "after": manager::snapshot(&profile)?}))
        }
        "setup" => {
            let (_, profile) = manager::create_profile()?;
            Ok(json!({"path": profile.to_string_lossy(), "name": file_name(&profile), "env": manager::privacy_env_value()}))
        }
        "open_cleaner" => {
            let profile = find_profile(&arg_str(args, 0)?)?;
            let apply = arg_bool(args, 1);
            manager::open_cleaner(&profile, apply)?;
            Ok(Value::Null)
        }
        "open_folder" => {
            let profile = find_profile(&arg_str(args, 0)?)?;
            manager::open_folder(&profile);
            Ok(Value::Null)
        }
        "copy" => {
            manager::copy_text(&arg_str(args, 0)?)?;
            Ok(Value::Null)
        }
        "login_start" => {
            let mut guard = lock(&state);
            if let Some(job) = &guard.job {
                let stage = job.stage();
                if stage == "waiting" || stage == "finishing" {
                    return Err("Já existe um login em andamento.".to_string());
                }
            }
            let cli = manager::find_cli().ok_or("Claude Code não encontrado neste PC.")?;
            guard.job = Some(Arc::new(LoginJob::new(&cli)?));
            Ok(Value::Null)
        }
        "login_state" => Ok(current_job(state).ok_or("Nenhum login em andamento.")?.state()),
        "login_open" => {
            if let Some(job) = current_job(state) {
                let url = lock(&job.inner).url.clone();
                if let Some(url) = url {
                    manager::open_url(&url)?;
                }
            }
            Ok(Value::Null)
        }
        "login_code" => {
            let code = arg_str(args, 0)?;
            let code = code.trim();
            if code.is_empty() || code.contains('\n') {
                return Err("Cole o código mostrado na página.".to_string());
            }
            current_job(state).ok_or("Nenhum login em andamento.")?.send_code(code)?;
            Ok(Value::Null)
        }
        "login_cancel" => {
            if let Some(job) = current_job(state) {
                job.cancel();
            }
            Ok(Value::Null)
        }
        _ => Err(format!("método desconhecido: {}", method)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panico_vira_erro() {
        let reply = guarded(|| panic!("teste"));
        assert_eq!(reply["ok"], json!(false));
        assert!(reply["error"].is_string());
    }
}
