//! Debug builds only: lets a test drive the real window without touching the mouse or keyboard.
//! `echo 'return document.title' | nc -U $COBLE_HOME/app-probe.sock` prints the result.

use crate::engine::Engine;
use std::{
    collections::HashMap,
    ffi::{CStr, c_char, c_void},
    io::{Read, Write},
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
    sync::Mutex,
};
use tauri::{AppHandle, Manager, WebviewWindow, menu::MenuItemKind};

/// With COBLE_QUIET the window stays behind what the person at this Mac is doing.
pub fn quiet() -> bool {
    std::env::var_os("COBLE_QUIET").is_some()
}

/// WebKit stops drawing a covered window, but screenshots of it should still be current.
pub fn keep_drawing(window: &WebviewWindow) {
    #[link(name = "objc")]
    unsafe extern "C" {
        fn sel_registerName(name: *const c_char) -> *const c_void;
        fn objc_msgSend();
    }
    let _ = window.with_webview(|view| unsafe {
        let send: unsafe extern "C" fn(*mut c_void, *const c_void, bool) =
            std::mem::transmute(objc_msgSend as *const ());
        let call = |name: &CStr, on| send(view.inner(), sel_registerName(name.as_ptr()), on);
        call(c"_setWindowOcclusionDetectionEnabled:", false);
        // Makes it look again whether it can be seen.
        call(c"setHidden:", true);
        call(c"setHidden:", false);
    });
}

static WAITING: Mutex<Option<HashMap<u32, UnixStream>>> = Mutex::new(None);

pub fn listen(app: AppHandle) {
    let path = app.state::<Engine>().home.join("app-probe.sock");
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(path).expect("probe socket");
    std::thread::spawn(move || {
        for (id, stream) in listener.incoming().flatten().enumerate() {
            let (mut stream, id) = (stream, id as u32);
            let mut script = String::new();
            let _ = stream.read_to_string(&mut script);
            if let Some(menu) = script.trim().strip_prefix("menu ") {
                let (app, menu) = (app.clone(), menu.to_string());
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || crate::shell::on_menu(&handle, &menu));
                continue;
            }
            if script.trim() == "close" {
                let closed = app.get_webview_window("main").map(|w| w.close());
                let _ = writeln!(stream, "{closed:?}");
                continue;
            }
            if let Some(frame) = script.trim().strip_prefix("frame ") {
                let n: Vec<f64> = frame.split(' ').flat_map(str::parse).collect();
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.set_size(tauri::LogicalSize::new(n[2], n[3]));
                    let _ = w.set_position(tauri::LogicalPosition::new(n[0], n[1]));
                }
                continue;
            }
            let Some(window) = app.get_webview_window("main") else {
                let _ = stream.write_all(b"no window\n");
                continue;
            };
            WAITING
                .lock()
                .unwrap()
                .get_or_insert_default()
                .insert(id, stream);
            let _ = window.eval(format!(
                "(async()=>{{let r;try{{r=await(async()=>{{{script}\n}})()}}catch(e){{r='THROWN '+(e?.stack??e)}}\
                 window.__TAURI_INTERNALS__.invoke('probe_result',{{id:{id},text:typeof r==='string'?r:JSON.stringify(r)??'undefined'}})}})()"
            ));
        }
    });
}

#[tauri::command]
pub fn probe_result(id: u32, text: String) {
    if let Some(mut stream) = WAITING.lock().unwrap().as_mut().and_then(|w| w.remove(&id)) {
        let _ = writeln!(stream, "{text}");
        let _ = stream.shutdown(Shutdown::Both);
    }
}

/// Writes a menu to the log: the one in the menu bar cannot be read without opening it.
pub fn log_menu(items: Vec<MenuItemKind<tauri::Wry>>, depth: usize) {
    for item in items {
        let text = match &item {
            MenuItemKind::MenuItem(i) => i.text(),
            MenuItemKind::Submenu(m) => m.text(),
            _ => Ok("-".into()),
        };
        eprintln!("tray: {}{}", "  ".repeat(depth), text.unwrap_or_default());
        if let MenuItemKind::Submenu(m) = item {
            log_menu(m.items().unwrap_or_default(), depth + 1);
        }
    }
}
