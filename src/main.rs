#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod manager;

use std::sync::{Arc, Mutex};
use std::thread;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{json, Value};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Icon, Window, WindowBuilder};
use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use wry::{WebContext, WebViewBuilder};

use api::{respond, ApiState};

const INDEX_HTML: &str = include_str!("../assets/index.html");
const ICON_BYTES: &[u8] = include_bytes!("../assets/icon.ico");
const INIT: &str = "window.pywebview={_id:0,_cb:{},api:new Proxy({},{get:function(t,m){if(typeof m!=='string')return undefined;return function(){var a=Array.prototype.slice.call(arguments);return new Promise(function(res){var id=++window.pywebview._id;window.pywebview._cb[id]=res;window.ipc.postMessage(JSON.stringify({id:id,method:m,args:a}));});};}})};window.__ipcResolve=function(id,payload){var cb=window.pywebview._cb[id];if(cb){delete window.pywebview._cb[id];cb(payload);}};window.dispatchEvent(new Event('pywebviewready'));";

enum UserEvent {
    Eval(String),
}

fn load_icon() -> Option<Icon> {
    let img = image::load_from_memory_with_format(ICON_BYTES, image::ImageFormat::Ico).ok()?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Icon::from_rgba(rgba.into_raw(), width, height).ok()
}

fn webview_data_dir() -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Claude Manager")
        .join("WebView2")
}

fn style_window(window: &Window) {
    let raw = match window.window_handle() {
        Ok(handle) => handle.as_raw(),
        Err(_) => return,
    };
    let hwnd = match raw {
        RawWindowHandle::Win32(h) => h.hwnd.get(),
        _ => return,
    };
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let attributes: [(i32, i32); 3] = [(20, 1), (35, 0x0012_1314), (36, 0x00E6_ECF1)];
    for (attribute, value) in attributes {
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(attribute),
                &value as *const i32 as *const core::ffi::c_void,
                4,
            );
        }
    }
}

fn main() {
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("claude.tools.manager"));
    }

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title("Claude Manager")
        .with_inner_size(LogicalSize::new(1180.0, 780.0))
        .with_min_inner_size(LogicalSize::new(900.0, 620.0))
        .with_window_icon(load_icon())
        .build(&event_loop)
        .expect("janela");

    style_window(&window);

    let state = Arc::new(Mutex::new(ApiState::new()));
    let handler_state = state.clone();

    let mut context = WebContext::new(Some(webview_data_dir()));
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_background_color((0x14, 0x13, 0x12, 0xff))
        .with_html(INDEX_HTML)
        .with_initialization_script(INIT)
        .with_ipc_handler(move |request: wry::http::Request<String>| {
            let body = request.body().clone();
            let state = handler_state.clone();
            let proxy = proxy.clone();
            thread::spawn(move || {
                let parsed: Value = match serde_json::from_str(&body) {
                    Ok(v) => v,
                    Err(_) => return,
                };
                let id = parsed.get("id").cloned().unwrap_or(Value::Null);
                let method = parsed.get("method").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let args = parsed.get("args").cloned().unwrap_or_else(|| json!([]));
                let payload = respond(&state, &method, &args);
                let js = format!(
                    "window.__ipcResolve({},{});",
                    id,
                    serde_json::to_string(&payload).unwrap_or_else(|_| "null".to_string())
                );
                let _ = proxy.send_event(UserEvent::Eval(js));
            });
        })
        .build(&window)
        .expect("webview");

    let close_state = state.clone();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let _ = &window;
        match event {
            Event::UserEvent(UserEvent::Eval(js)) => {
                let _ = webview.evaluate_script(&js);
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                let _ = respond(&close_state, "login_cancel", &json!([]));
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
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

        fs::remove_dir_all(&home).ok();
    }
}
