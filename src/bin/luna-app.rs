//! Luna itself: the sound engine, the local server and the window.
//! `--background` starts it unseen for an agent; the window opens when somebody asks for it.
//! `--headless` never has a window and `--silent` never makes a sound; both are for tests.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use luna::{app::App, link, midi_in, server};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tao::{dpi::LogicalSize, event::{Event, WindowEvent}, event_loop::{ControlFlow, EventLoopBuilder}, window::WindowBuilder};

/// Songs live beside the source while developing, otherwise in Documents.
fn songs() -> PathBuf {
    if let Some(d) = std::env::var_os("LUNA_SONGS") { return d.into(); }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR"));
    if dev.join("Cargo.toml").exists() { return dev.join("songs"); }
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Documents").join("Luna")
}

fn main() {
    let flag = |f: &str| std::env::args().any(|a| a == f);
    let (background, headless, silent) = (flag("--background"), flag("--headless"), flag("--silent"));
    let port = link::port();
    // Already open: bring that one forward instead of starting a second.
    if link::running() { if !background { let _ = link::post("/api/show", &serde_json::json!({})); } return; }
    let app = App::new(songs());
    let url = format!("http://127.0.0.1:{port}/");
    let events = EventLoopBuilder::<()>::with_user_event().build();
    if !headless {
        let (a, proxy) = (app.clone(), std::sync::Mutex::new(events.create_proxy()));
        let _ = app.window.set(Box::new(move || { let _ = proxy.lock().unwrap().send_event(()); if !silent { a.wake(); } }));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let a = app.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().expect("runtime");
        let up = tx.clone();
        if let Err(e) = rt.block_on(server::serve(a, port, move || { let _ = up.send(Ok(())); })) { let _ = tx.send(Err(e)); }
    });
    if let Ok(Err(e)) = rx.recv() { eprintln!("Luna could not start on port {port}: {e}"); std::process::exit(1); }
    app.run(!silent && !background);
    midi_in::watch(app.clone());
    println!("Luna is ready at {url}");
    if headless { loop { std::thread::park(); } }

    let mut web = wry::WebContext::new(Some(std::env::temp_dir().join("luna-webview")));
    let mut open = None;
    if background {
        // Nobody would think to close a Luna they cannot see.
        let a = app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(20));
            if a.clients.load(std::sync::atomic::Ordering::Relaxed) == 0 && a.agents.lock().unwrap().quiet(Duration::from_secs(600)) && a.closed() { a.save(); std::process::exit(0); }
        });
    }
    let mut first = !background;
    events.run(move |event, target, flow| {
        *flow = ControlFlow::Wait;
        if std::mem::take(&mut first) || matches!(event, Event::UserEvent(())) {
            if let Some((window, _)) = &open { let w: &tao::window::Window = window; w.set_minimized(false); w.set_focus(); }
            else {
                let window = WindowBuilder::new().with_title("Luna").with_inner_size(LogicalSize::new(1360.0, 860.0)).with_min_inner_size(LogicalSize::new(900.0, 600.0)).build(target).expect("window");
                let view = wry::WebViewBuilder::new_with_web_context(&mut web).with_url(&url).with_devtools(cfg!(debug_assertions)).build(&window).expect("webview");
                let _ = view.focus();
                app.opened();
                open = Some((window, view));
            }
        }
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event { app.stop(); app.save(); *flow = ControlFlow::Exit; }
    });
}
