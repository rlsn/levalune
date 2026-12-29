#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use luna::{app::App, mcp, midi_in, server};
use std::path::{Path, PathBuf};
use tao::{dpi::LogicalSize, event::{Event, WindowEvent}, event_loop::{ControlFlow, EventLoop}, window::WindowBuilder};

/// Songs live beside the source while developing, otherwise in Documents.
fn songs() -> PathBuf {
    if let Some(d) = std::env::var_os("LUNA_SONGS") { return d.into(); }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR"));
    if dev.join("Cargo.toml").exists() { return dev.join("songs"); }
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Documents").join("Luna")
}
fn load_key(dir: &Path) {
    for f in [dir.parent().map(|p| p.join(".env")), Some(".env".into())].into_iter().flatten() {
        for line in std::fs::read_to_string(f).unwrap_or_default().lines() {
            if let Some(v) = line.trim().strip_prefix("ANTHROPIC_API_KEY=") && std::env::var_os("ANTHROPIC_API_KEY").is_none() {
                // Safe: nothing else is running yet.
                unsafe { std::env::set_var("ANTHROPIC_API_KEY", v.trim().trim_matches('"')) }
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "mcp") { return mcp::run(); }
    let (headless, silent) = (args.iter().any(|a| a == "--headless"), args.iter().any(|a| a == "--silent"));
    let port = std::env::var("LUNA_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(server::PORT);
    let dir = songs();
    load_key(&dir);
    let app = App::new(dir);
    let url = format!("http://127.0.0.1:{port}/");
    let (tx, rx) = std::sync::mpsc::channel();
    let a = app.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().expect("runtime");
        let up = tx.clone();
        if let Err(e) = rt.block_on(server::serve(a, port, move || { let _ = up.send(Ok(())); })) { let _ = tx.send(Err(e)); }
    });
    if let Ok(Err(e)) = rx.recv() { eprintln!("Luna could not start on port {port}: {e}. Is it already running?"); std::process::exit(1); }
    app.run(!silent);
    midi_in::watch(app.clone());
    println!("Luna is ready at {url}");
    if headless { loop { std::thread::park(); } }

    let events = EventLoop::new();
    let window = WindowBuilder::new().with_title("Luna").with_inner_size(LogicalSize::new(1360.0, 860.0)).with_min_inner_size(LogicalSize::new(900.0, 600.0)).build(&events).expect("window");
    let mut web = wry::WebContext::new(Some(std::env::temp_dir().join("luna-webview")));
    let view = wry::WebViewBuilder::new_with_web_context(&mut web).with_url(&url).with_devtools(cfg!(debug_assertions)).build(&window).expect("webview");
    let _ = view.focus();
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event { app.stop(); app.save(); *flow = ControlFlow::Exit; }
        let _ = (&view, &window);
    });
}
