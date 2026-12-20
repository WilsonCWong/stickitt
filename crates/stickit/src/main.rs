#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod app;
mod audio;
mod capture;
mod chime;
mod config;
mod desktops;
mod displays;
mod dock;
mod editor;
mod export;
mod gfx;
mod icons;
mod image;
mod input;
mod instance;
#[cfg(target_os = "linux")]
mod linux;
mod markdown;
mod mcp;
mod motion;
mod note;
mod paths;
mod popover;
mod reminder;
mod store;
mod surface;
mod table;
mod theme;
mod toast;
mod tray;

use std::path::PathBuf;
use std::sync::Mutex;
use winit::event_loop::{EventLoop, EventLoopProxy};

/// Reports a startup failure (a message box on Windows) and exits.
fn cannot_start(why: &str) -> ! {
    eprintln!("stickit: {why}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND};
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (text, title) = (wide(why), wide("Stick-itt"));
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR | MB_SETFOREGROUND)
        };
    }
    std::process::exit(1);
}

fn send(proxy: &Mutex<EventLoopProxy<app::UserEvent>>, e: app::UserEvent) {
    if let Ok(p) = proxy.lock() {
        let _ = p.send_event(e);
    }
}

/// Forwards hotkeys, tray clicks and tray menu picks into the event loop.
#[cfg(not(target_os = "linux"))]
fn forward_events(event_loop: &EventLoop<app::UserEvent>) {
    use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
    use tray_icon::menu::MenuEvent;
    use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
    let proxy = Mutex::new(event_loop.create_proxy());
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state == HotKeyState::Pressed {
            send(&proxy, app::UserEvent::Hotkey(e.id));
        }
    }));
    let proxy = Mutex::new(event_loop.create_proxy());
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        send(&proxy, app::UserEvent::Menu(e.id.0))
    })));
    let proxy = Mutex::new(event_loop.create_proxy());
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            send(&proxy, app::UserEvent::TrayClick);
        }
    }));
}

/// Appends every panic (message and source location) to `path`, besides the usual stderr report.
fn log_panics(path: PathBuf) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            use std::io::Write;
            let _ = writeln!(f, "{} {info}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
        }
    }));
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut bench = None;
    let mut big = false;
    let mut db_path: Option<PathBuf> = None;
    let mut config_path: Option<PathBuf> = None;
    let mut shots: Option<PathBuf> = None;
    let mut mcp = false;
    #[cfg(target_os = "linux")]
    let mut action = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            // Serve the notes to an AI agent over MCP (stdin/stdout), instead of running the app.
            "mcp" => mcp = true,
            "--bench" => bench = args.next().and_then(|n| n.parse().ok()),
            // With --bench: long, richly formatted notes in larger windows.
            "--big" => big = true,
            "--db" => db_path = args.next().map(PathBuf::from),
            "--config" => config_path = args.next().map(PathBuf::from),
            // Render the README's pictures into a folder (demo notes, light and dark), then quit.
            "--shots" => shots = args.next().map(PathBuf::from),
            // `stickit new_note`: a global shortcut's action, for desktops whose own settings are
            // the place to bind keys. Runs in the copy that is already open.
            #[cfg(target_os = "linux")]
            other if config::GlobalAction::ALL.iter().any(|a| a.key() == other) => {
                action = config::GlobalAction::ALL.iter().copied().find(|a| a.key() == other);
            }
            other => eprintln!("stickit: ignoring unknown argument {other}"),
        }
    }

    if shots.is_some() {
        bench = Some(0);
    }
    let data_dir = paths::data_dir();
    // A crash leaves its message in the data folder: a bundled app has no terminal to show it.
    log_panics(data_dir.join("stickit.log"));
    let db_path = db_path.unwrap_or_else(|| data_dir.join("stickit.db"));
    if bench.is_none() {
        if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            if let Err(e) = std::fs::create_dir_all(parent) {
                cannot_start(&format!("Stick-itt can't create {}: {e}", parent.display()));
            }
        }
    }
    // Both the GUI and MCP must address the same socket, including through path aliases.
    let instance_key = std::fs::canonicalize(&db_path).unwrap_or_else(|_| {
        db_path
            .parent()
            .and_then(|p| std::fs::canonicalize(p).ok())
            .and_then(|p| db_path.file_name().map(|name| p.join(name)))
            .unwrap_or_else(|| std::path::absolute(&db_path).unwrap_or_else(|_| db_path.clone()))
    });
    if mcp {
        // The settings are read, never rewritten, from here.
        let ini = config_path.unwrap_or_else(|| data_dir.join("stickit.ini"));
        let config = config::Config::parse(&std::fs::read_to_string(ini).unwrap_or_default());
        std::process::exit(mcp::serve(&db_path, &instance_key, &config));
    }
    #[cfg(target_os = "linux")]
    if let Some(action) = action {
        instance::request(action);
    }
    // One copy per database; launching again just brings up the running one.
    let instance = if bench.is_some() {
        None
    } else {
        match instance::acquire(&instance_key) {
            Some(i) => Some(i),
            None => return,
        }
    };
    let store = if bench.is_some() { store::Store::in_memory() } else { store::Store::open(&db_path) };
    let store = match store {
        Ok(s) => s,
        Err(e) => cannot_start(&format!("Stick-itt can't open its notes: {e}")),
    };
    let config_path =
        if bench.is_some() { config_path } else { Some(config_path.unwrap_or_else(|| data_dir.join("stickit.ini"))) };
    let config = config::Config::load(config_path);

    let mut builder = EventLoop::<app::UserEvent>::with_user_event();
    #[cfg(target_os = "linux")]
    {
        use winit::platform::x11::EventLoopBuilderExtX11;
        // XWayland on Wayland desktops: see linux.rs.
        builder.with_x11();
        if linux::x11().is_none() {
            cannot_start("Stick-itt needs an X11 display. On Wayland, install XWayland and turn it on.");
        }
    }
    let event_loop = builder.build().expect("event loop");
    // Hotkeys, the tray, display changes and relaunches arrive outside the window system.
    #[cfg(not(target_os = "linux"))]
    forward_events(&event_loop);
    // Images finish decoding on worker threads; wake the loop to lay them out.
    let proxy = Mutex::new(event_loop.create_proxy());
    image::set_wake(move || send(&proxy, app::UserEvent::Images));
    // Audio fetches and playback changes happen off-thread; wake the loop to repaint.
    let proxy = Mutex::new(event_loop.create_proxy());
    audio::set_wake(move || send(&proxy, app::UserEvent::Audio));
    let proxy = Mutex::new(event_loop.create_proxy());
    displays::on_change(move || send(&proxy, app::UserEvent::DisplaysChanged));
    if let Some(instance) = instance {
        let proxy = Mutex::new(event_loop.create_proxy());
        let agent = Mutex::new(event_loop.create_proxy());
        instance
            .listen(move || send(&proxy, app::UserEvent::Relaunched), move || send(&agent, app::UserEvent::AgentEdits));
    }
    let bench = bench.map(|notes| app::Bench { notes, big });
    #[cfg(target_os = "linux")]
    {
        let proxy = Mutex::new(event_loop.create_proxy());
        instance::on_action(move |action| send(&proxy, app::UserEvent::Global(action)));
        if bench.is_none() {
            linux::start(event_loop.create_proxy());
        }
        if let Some(action) = action {
            let _ = event_loop.create_proxy().send_event(app::UserEvent::Global(action));
        }
    }
    // Keep only the newest `history` versions of each note (the setting may have been lowered).
    let _ = store.prune_history(config.general.history);
    let mut app = app::App::new(store, bench, shots.map(app::Shots::new), config);
    let ran = event_loop.run_app(&mut app);
    #[cfg(target_os = "linux")]
    linux::stop();
    if let Err(e) = ran {
        eprintln!("stickit: {e}");
        std::process::exit(1);
    }
}
