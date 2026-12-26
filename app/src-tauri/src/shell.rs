//! The native parts: window, app menu and menu-bar icon.
//!
//! Closing the window destroys the web view. What stays behind is only the menu-bar icon.

use crate::{
    engine::{Engine, Running, State},
    host,
};
use objc2::{msg_send, runtime::AnyObject, sel};
use objc2_app_kit::NSWindow;
use objc2_foundation::ns_string;
use std::{
    ffi::c_void,
    sync::{
        Mutex,
        atomic::{AtomicI32, Ordering::SeqCst},
    },
    time::Duration,
};
use tauri::{
    ActivationPolicy, AppHandle, Emitter, LogicalPosition, Manager, TitleBarStyle, WebviewUrl,
    WebviewWindowBuilder,
    image::Image,
    include_image,
    menu::{Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder},
    tray::TrayIconBuilder,
    utils::config::WindowEffectsConfig,
    window::{Effect, EffectsBuilder},
};

const AWAKE: Image<'_> = include_image!("icons/tray.png");
const ASLEEP: Image<'_> = include_image!("icons/tray-asleep.png");

/// What the page should do first, when a menu item had to open the window.
#[derive(Default)]
pub struct Pending(pub Mutex<Option<String>>);

/// Opens the window or brings it to the front, and passes on what a menu item asked for.
pub fn open(app: &AppHandle, action: Option<String>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(e) = bring(&handle, action) {
            eprintln!("coble-app: opening the window: {e}");
        }
    });
}

fn bring(app: &AppHandle, action: Option<String>) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window("main") {
        window.unminimize()?;
        window.show()?;
        if let Some(action) = action {
            app.emit("menu", action)?;
        }
    } else {
        *app.state::<Pending>().0.lock().unwrap() = action;
        create(app)?;
    }
    #[cfg(debug_assertions)]
    if crate::probe::quiet() {
        return Ok(());
    }
    app.get_webview_window("main")
        .map_or(Ok(()), |w| w.set_focus())
}

/// Only on the main thread. Does not take the focus: macOS gives it to an app that was opened, and
/// not to one that was opened in the background.
pub fn create(app: &AppHandle) -> tauri::Result<()> {
    app.set_activation_policy(ActivationPolicy::Regular)?;
    let effects: WindowEffectsConfig = EffectsBuilder::new().effect(Effect::Sidebar).build();
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Coble")
        .inner_size(1240.0, 800.0)
        .min_inner_size(900.0, 520.0)
        .title_bar_style(TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(LogicalPosition::new(20.0, 27.0))
        .transparent(true)
        .effects(effects)
        // The page never leaves itself: links go through `open_port`.
        .on_navigation(|url| url.scheme() == "tauri")
        .disable_drag_drop_handler()
        // A temporary store: with a lasting one WebKit's network process outlives the window.
        .incognito(true)
        .visible(false)
        .build()?;
    // SAFETY: the pointer is a live NSWindow, and this is the main thread.
    unsafe {
        let native: &NSWindow = &*window.ns_window()?.cast();
        native.setFrameUsingName(ns_string!("main"));
        native.setFrameAutosaveName(ns_string!("main"));
    }
    window.show()?;
    #[cfg(debug_assertions)]
    crate::probe::keep_drawing(&window);
    Ok(())
}

/// WebKit's drawing process, which it keeps for as long as the app lives.
static HELPER: AtomicI32 = AtomicI32::new(0);

pub fn closing(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let _ = window.with_webview(|view| {
        let view = view.inner().cast::<AnyObject>();
        // SAFETY: a live WKWebView, on the main thread. Apple does not document the second method,
        // so it may be gone one day. Then the process just stays.
        let id: i32 = unsafe {
            if msg_send![view, respondsToSelector: sel!(_gpuProcessIdentifier)] {
                msg_send![view, _gpuProcessIdentifier]
            } else {
                0
            }
        };
        HELPER.store(id, SeqCst);
    });
}

/// Gives back what only a window needs: 15 MB in the drawing process and what is free in this one.
/// WebKit starts a new one for the next window.
pub fn closed(app: &AppHandle) {
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3)); // it may be opened again at once
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if handle.get_webview_window("main").is_some() {
                return;
            }
            let id = HELPER.swap(0, SeqCst);
            let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
            // SAFETY: the buffer is as long as stated. No zone and no goal mean all of it.
            unsafe {
                let n = libc::proc_pidpath(id, path.as_mut_ptr().cast(), path.len() as u32);
                if id > 0 && path[..n.max(0) as usize].ends_with(b"/com.apple.WebKit.GPU") {
                    libc::kill(id, libc::SIGTERM);
                }
                malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
            }
        });
    });
}

pub fn menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let item = |id: &str, text: &str, keys: &str| {
        let item = MenuItemBuilder::with_id(id, text);
        if keys.is_empty() {
            item
        } else {
            item.accelerator(keys)
        }
        .build(app)
    };
    let about = tauri::menu::AboutMetadataBuilder::new()
        .comments(Some("Linux containers in one small process"))
        .icon(app.default_window_icon().cloned())
        .build();
    let coble = SubmenuBuilder::new(app, "Coble")
        .about(Some(about))
        .separator()
        .item(&item("page:settings", "Settings…", "Cmd+,")?)
        .separator()
        .items(&[
            &item("engine:start", "Start Engine", "")?,
            &item("engine:stop", "Stop Engine…", "")?,
        ])
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;
    let file = SubmenuBuilder::new(app, "File")
        .items(&[
            &item("new:containers", "New Container…", "Cmd+N")?,
            &item("new:images", "Pull Image…", "Cmd+Shift+N")?,
            &item("new:volumes", "New Volume…", "")?,
            &item("new:networks", "New Network…", "")?,
            &item("new:machines", "New Machine…", "")?,
        ])
        .separator()
        .close_window()
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .separator()
        .items(&[
            &item("find", "Find", "Cmd+F")?,
            &item("search", "Search Everything", "Cmd+K")?,
        ])
        .build()?;
    let mut view = SubmenuBuilder::new(app, "View");
    for (id, title, key) in [
        ("overview", "Overview", "1"),
        ("containers", "Containers", "2"),
        ("volumes", "Volumes", "3"),
        ("images", "Images", "4"),
        ("builds", "Builds", "5"),
        ("networks", "Networks", "6"),
        ("pods", "Pods", "7"),
        ("services", "Services", "8"),
        ("machines", "Machines", "9"),
        ("commands", "Commands", "0"),
        ("devices", "Devices", ""),
    ] {
        let keys = if key.is_empty() {
            String::new()
        } else {
            format!("Cmd+{key}")
        };
        view = view.item(&item(&format!("page:{id}"), title, &keys)?);
    }
    let view = view
        .separator()
        .items(&[
            &item("sidebar", "Toggle Sidebar", "Ctrl+Cmd+S")?,
            &item("refresh", "Refresh", "Cmd+R")?,
        ])
        .fullscreen()
        .build()?;
    let window = SubmenuBuilder::new(app, "Window")
        .minimize()
        .maximize()
        .separator()
        .bring_all_to_front()
        .build()?;
    let help = SubmenuBuilder::new(app, "Help")
        .items(&[
            &item("page:commands", "Commands and Shortcuts", "")?,
            &item("log", "Show Engine Log", "")?,
        ])
        .build()?;
    let menu = MenuBuilder::new(app)
        .items(&[&coble, &file, &edit, &view, &window, &help])
        .build()?;
    window.set_as_windows_menu_for_nsapp()?;
    help.set_as_help_menu_for_nsapp()?;
    Ok(menu)
}

pub fn tray(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id("main")
        .icon_templated(ASLEEP)
        .tooltip("Coble")
        .show_menu_on_left_click(true)
        .build(app)?;
    show_tray(app, State::Asleep, &[]);
    Ok(())
}

pub fn show_tray(app: &AppHandle, state: State, running: &[Running]) {
    let result = (|| -> tauri::Result<()> {
        let Some(tray) = app.tray_by_id("main") else {
            return Ok(());
        };
        let status = match (state, running.len()) {
            (State::Asleep, _) => "Asleep, using no memory".to_string(),
            (State::Starting, _) => "Starting…".into(),
            (State::Stopping, _) => "Stopping…".into(),
            (State::Running, 0) => "Running, no containers".into(),
            (State::Running, 1) => "Running, 1 container".into(),
            (State::Running, n) => format!("Running, {n} containers"),
        };
        let status = MenuItemBuilder::new(status).enabled(false).build(app)?;
        let mut menu = MenuBuilder::new(app).item(&status);
        if !running.is_empty() {
            menu = menu.separator();
        }
        for c in running.iter().take(20) {
            let mut sub = SubmenuBuilder::new(app, &c.name);
            for port in &c.ports {
                sub = sub.text(
                    format!("tray:port:{port}"),
                    format!("Open localhost:{port}"),
                );
            }
            if !c.ports.is_empty() {
                sub = sub.separator();
            }
            let sub = sub
                .text(format!("tray:show:{}:{}", c.page, c.id), "Show in Coble")
                .text(format!("tray:restart:{}", c.id), "Restart")
                .text(format!("tray:stop:{}", c.id), "Stop")
                .build()?;
            menu = menu.item(&sub);
        }
        let (id, text) = match state {
            State::Asleep => ("engine:start", "Start Engine"),
            _ => ("engine:stop", "Stop Engine…"),
        };
        let menu = menu
            .separator()
            .text("open", "Open Coble")
            .text(id, text)
            .separator()
            .text("quit", "Quit Coble")
            .build()?;
        #[cfg(debug_assertions)]
        crate::probe::log_menu(menu.items()?, 0);
        tray.set_menu(Some(menu))?;
        let icon = if state == State::Asleep {
            ASLEEP
        } else {
            AWAKE
        };
        tray.set_icon_templated(Some(icon))
    })();
    if let Err(e) = result {
        eprintln!("coble-app: menu bar: {e}");
    }
}

pub fn on_menu(app: &AppHandle, id: &str) {
    if let Some(rest) = id.strip_prefix("tray:") {
        match rest.split_once(':') {
            Some(("port", port)) => {
                if let Ok(port) = port.parse() {
                    let _ = host::open_port(app.state::<Engine>(), port, false);
                }
            }
            Some(("show", what)) => open(app, Some(format!("show:{what}"))),
            Some((verb @ ("stop" | "restart"), id)) => {
                let (app, path) = (app.clone(), format!("/containers/{id}/{verb}"));
                tauri::async_runtime::spawn(async move {
                    let engine = app.state::<Engine>();
                    let done = match engine.call(&app, true, "POST", &path, None).await {
                        Ok(reply) => reply.text().await.map(drop),
                        Err(e) => Err(e),
                    };
                    if let Err(e) = done {
                        open(&app, Some(format!("trouble:{e}")));
                    }
                });
            }
            _ => {}
        }
        return;
    }
    match id {
        "open" => open(app, None),
        "quit" => app.exit(0),
        "log" => {
            if let Err(e) = host::open_log(&app.state::<Engine>()) {
                open(app, Some(format!("trouble:{e}")));
            }
        }
        "engine:start" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = app.state::<Engine>().power(&app, true).await {
                    open(&app, Some(format!("trouble:{e}")));
                }
            });
        }
        // Everything else belongs to the page, which also asks before stopping containers.
        page => open(app, Some(page.into())),
    }
}
