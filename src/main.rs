#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod extra;
mod manager;
mod ui;
mod vault;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, WAIT_TIMEOUT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, LoadImageW, SendMessageW, SetForegroundWindow, ShowWindow, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED,
    SW_RESTORE, WM_SETICON,
};

pub fn set_window_icon(raw: *mut core::ffi::c_void) {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        for (kind, size) in [(ICON_SMALL, 16), (ICON_BIG, 32)] {
            if let Ok(icon) = LoadImageW(Some(module.into()), PCWSTR(1 as *const u16), IMAGE_ICON, size, size, LR_SHARED) {
                SendMessageW(HWND(raw), WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
    }
}

fn show_existing() -> bool {
    unsafe {
        if let Ok(window) = FindWindowW(w!("WinUIDesktopWin32WindowClass"), w!("Claude Manager")) {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
            return true;
        }
    }
    false
}

fn main() {
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("claude.tools.manager"));
        let instance = CreateMutexW(None, true, w!("Local\\ClaudeManagerRust"));
        let running = GetLastError() == ERROR_ALREADY_EXISTS;
        if let (Ok(instance), true) = (instance, running) {
            if show_existing() || WaitForSingleObject(instance, 60000) == WAIT_TIMEOUT {
                return;
            }
        }
    }
    vault::recover();
    extra::recover();
    let result = windows_reactor::App::run_component::<ui::Ui>(());
    let _ = api::respond(ui::api_state(), "login_cancel", &serde_json::json!([]));
    let _ = vault::lock_many(true);
    vault::wait_idle();
    if result.is_err() {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::api::{dispatch, ApiState};
    use super::manager;
    use serde_json::{json, Value};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    fn mkprofile(home: &PathBuf, name: &str) {
        let p = home.join(name);
        fs::create_dir_all(p.join("cache")).unwrap();
        fs::write(p.join("cache").join("x"), "x").unwrap();
        fs::create_dir_all(p.join("projects")).unwrap();
        fs::write(p.join("projects").join("c"), "c").unwrap();
        fs::write(p.join(".claude.json"), json!({"machineID": "m", "userID": "u", "mcpServers": {"k": 1}}).to_string()).unwrap();
    }

    fn call(state: &Arc<Mutex<ApiState>>, method: &str, args: Value) -> Value {
        dispatch(state, method, &args).unwrap()
    }

    #[test]
    fn porta_fiel() {
        let home = std::env::temp_dir().join(format!("ctr-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(home.join(".t3").join("userdata")).unwrap();
        fs::write(home.join(".t3").join("userdata").join("settings.json"), "{}").unwrap();
        std::env::set_var("USERPROFILE", &home);
        mkprofile(&home, ".claude-a");
        mkprofile(&home, ".claude-b");

        let state = Arc::new(Mutex::new(ApiState::new()));

        let loaded = call(&state, "load", json!([]));
        assert!(loaded["machineId"].is_string());
        assert_eq!(loaded["profiles"].as_array().unwrap().len(), 2);

        let hard = call(&state, "harden_all", json!([]));
        assert!(hard.as_array().unwrap().iter().all(|r| r["changed"] == json!(true)));
        let loaded = call(&state, "load", json!([]));
        assert!(loaded["profiles"].as_array().unwrap().iter().all(|p| p["privacy"] == json!(true)));

        let path_a = home.join(".claude-a").to_string_lossy().into_owned();
        let raw = fs::read(home.join(".claude-a").join(".claude.json")).unwrap();
        let sim = call(&state, "simulate", json!([path_a, false]));
        assert_eq!(sim.as_array().unwrap().len(), 1);
        let res = call(&state, "clean", json!([path_a, false, false]));
        assert_eq!(res["removed"], json!(1));
        assert!(res["errors"].as_array().unwrap().is_empty());
        assert!(!home.join(".claude-a").join("cache").join("x").exists());
        assert!(home.join(".claude-a").join("projects").join("c").exists());
        assert_eq!(fs::read(home.join(".claude-a").join(".claude.json")).unwrap(), raw);

        let before = fs::read(home.join(".claude-a").join(".claude.json")).unwrap();
        let res = call(&state, "clean", json!([path_a, false, true]));
        assert!(res["errors"].as_array().unwrap().is_empty());
        let after: Value = serde_json::from_slice(&fs::read(home.join(".claude-a").join(".claude.json")).unwrap()).unwrap();
        assert_ne!(after["machineID"], json!("m"));
        assert_eq!(after["mcpServers"], json!({"k": 1}));
        assert!(!after.as_object().unwrap().contains_key("chromeExtension"));
        let baks: Vec<_> = fs::read_dir(home.join(".claude-a")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".claude.json.bak.")).collect();
        assert_eq!(baks.len(), 1);
        assert_eq!(fs::read(baks[0].path()).unwrap(), before);

        let path_b = home.join(".claude-b").to_string_lossy().into_owned();
        call(&state, "set_auto_clean", json!([path_b, true]));
        let summary = call(&state, "auto_clean", json!([]));
        assert_eq!(summary["removed"], json!(1));
        assert!(!home.join(".claude-b").join("cache").join("x").exists());

        call(&state, "mark", json!([path_b]));
        let cmp = call(&state, "compare", json!([path_b]));
        assert!(cmp["before"]["ids"]["machineID"] == json!("m"));

        let setup = call(&state, "setup", json!([]));
        assert_eq!(setup["name"], json!(".claude-conta1"));
        assert!(home.join(".claude-conta1").join("settings.json").exists());
        assert_eq!(setup["env"]["DO_NOT_TRACK"], json!("1"));

        let bad = dispatch(&state, "clean", &json!(["C:/nao/existe", false, false]));
        assert!(bad.is_err());

        let settings = home.join(".claude-b").join("settings.json");
        let invalid = b"{\"nome\":\"caf\xe9\"}";
        fs::write(&settings, invalid).unwrap();
        let hard = call(&state, "harden_all", json!([]));
        assert!(hard.as_array().unwrap().iter().any(|r| r["name"] == json!(".claude-b") && r["error"].is_string()));
        assert_eq!(fs::read(&settings).unwrap(), invalid);

        let t3 = home.join(".t3").join("userdata").join("settings.json");
        fs::write(&t3, "{quebrado").unwrap();
        assert!(dispatch(&state, "load", &json!([])).is_err());
        assert!(dispatch(&state, "setup", &json!([])).is_err());
        fs::write(&t3, "{}").unwrap();

        let number = home.join("numero.json");
        fs::write(&number, "{\"n\":0.30000000000000004,\"m\":2.2250738585072014e-308}").unwrap();
        let data = manager::read_json(&number).unwrap();
        assert_eq!(data["n"].as_f64(), Some(0.30000000000000004));

        use std::os::windows::ffi::OsStringExt;
        std::env::set_var("CTR_INVALIDA", std::ffi::OsString::from_wide(&[0xD800]));
        let env = manager::isolated_env(&home.join(".claude-a"));
        assert!(env.iter().any(|(k, _)| k == "CLAUDE_CONFIG_DIR"));
        assert!(manager::is_default(&PathBuf::from(home.join(".CLAUDE"))));
        assert!(manager::open_url("calc.exe").is_err());

        let bin = home.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("claude"), "#!/bin/sh\n").unwrap();
        fs::write(bin.join("claude.cmd"), "@echo off\r\necho https://example.invalid/auth?a=1^&b=2\r\nping -n 30 127.0.0.1\r\n").unwrap();
        let mut paths = vec![bin.clone()];
        paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        std::env::set_var("PATH", std::env::join_paths(paths).unwrap());
        assert!(manager::find_cli().unwrap().to_lowercase().ends_with("claude.cmd"));
        call(&state, "login_start", json!([]));
        let mut login = Value::Null;
        for _ in 0..50 {
            login = call(&state, "login_state", json!([]));
            if login["url"].is_string() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(login["url"], json!("https://example.invalid/auth?a=1&b=2"));
        let started = std::time::Instant::now();
        call(&state, "login_cancel", json!([]));
        assert!(started.elapsed().as_secs() < 5);
        assert_eq!(call(&state, "login_state", json!([]))["stage"], json!("cancelled"));
        assert!(!home.join(".claude-conta2").exists());

        super::vault::tests::run(&home);
        super::extra::tests::run(&home);
        fs::remove_dir_all(&home).ok();
    }
}
