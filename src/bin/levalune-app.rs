//! Levalune itself: the sound engine, the local server and the window.
//! `--background` starts it unseen for an agent; the window opens when somebody asks for it.
//! `--headless` never has a window and `--silent` never makes a sound; both are for tests.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use levalune::{app::App, link, midi_in, server};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tao::{dpi::LogicalSize, event::{Event, WindowEvent}, event_loop::{ControlFlow, EventLoopBuilder}, window::WindowBuilder};

/// Songs live beside the source when it was built and run there, otherwise in Documents.
fn songs() -> PathBuf {
    if let Some(d) = std::env::var_os("LEVALUNE_SONGS") { return d.into(); }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR"));
    if let (Ok(exe), Ok(dev)) = (std::env::current_exe().and_then(|e| e.canonicalize()), dev.canonicalize()) && exe.starts_with(&dev) && dev.join("Cargo.toml").exists() { return dev.join("songs"); }
    documents().unwrap_or_else(|| std::env::var_os("USERPROFILE").or(std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default().join("Documents")).join("Levalune")
}
/// OneDrive and some companies move Documents somewhere else, so ask Windows where it is.
#[cfg(windows)]
fn documents() -> Option<PathBuf> {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath}};
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}
#[cfg(not(windows))]
fn documents() -> Option<PathBuf> { None }

#[cfg(windows)]
fn recycle(all: &[PathBuf]) -> Result<(), String> {
    use windows::{Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW}, core::PCWSTR};
    use std::os::windows::ffi::OsStrExt;
    // Windows wants whole paths, each ending in a zero, and one more zero at the end. It does not take the long form, \\?\D:\, that Rust makes.
    let mut names = vec![];
    for p in all {
        let p = std::path::absolute(p).map_err(|e| e.to_string())?;
        let plain = p.to_str().and_then(|s| s.strip_prefix(r"\\?\UNC\").map(|s| PathBuf::from(format!(r"\\{s}"))).or_else(|| s.strip_prefix(r"\\?\").map(PathBuf::from))).unwrap_or(p);
        names.extend(plain.as_os_str().encode_wide()); names.push(0);
    }
    names.push(0);
    let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: PCWSTR(names.as_ptr()), fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT).0 as u16, ..Default::default() };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted.as_bool() { return Err(format!("Windows could not move the project to the Recycle Bin (error {code}). Is one of its files open somewhere?")); }
    Ok(())
}

/// Says what went wrong before giving up: this program has no console to print to.
fn fail(headless: bool, why: String) -> ! {
    eprintln!("{why}");
    #[cfg(windows)]
    if !headless {
        use windows::{Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW}, core::{HSTRING, w}};
        unsafe { MessageBoxW(None, &HSTRING::from(why), w!("Levalune"), MB_ICONERROR); }
    }
    std::process::exit(1)
}

#[cfg(windows)]
fn icon() -> Option<tao::window::Icon> { use tao::platform::windows::IconExtWindows; tao::window::Icon::from_resource(1, None).ok() }
#[cfg(not(windows))]
fn icon() -> Option<tao::window::Icon> { None }

fn main() {
    let flag = |f: &str| std::env::args().any(|a| a == f);
    let (background, headless, silent) = (flag("--background"), flag("--headless"), flag("--silent"));
    let port = link::port();
    // The installer asks this before it replaces the files.
    if flag("--quit") {
        if link::running() { let _ = link::post("/api/quit", &serde_json::json!({})); }
        for _ in 0..100 { if !link::running() { break; } std::thread::sleep(Duration::from_millis(100)); }
        return;
    }
    // Already open: bring that one forward instead of starting a second.
    if link::running() { if !background { let _ = link::post("/api/show", &serde_json::json!({})); } return; }
    let app = App::new(songs());
    #[cfg(windows)]
    let _ = app.bin.set(recycle);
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
    if let Ok(Err(e)) = rx.recv() { fail(headless || background, format!("Levalune could not start, because port {port} on this PC is not free: {e}")); }
    app.run(!silent && !background);
    midi_in::watch(app.clone());
    println!("Levalune is ready at {url}");
    if headless { loop { std::thread::park(); } }

    let mut web = wry::WebContext::new(Some(std::env::temp_dir().join("levalune-webview")));
    let mut open = None;
    if background {
        // Nobody would think to close a Levalune they cannot see.
        let a = app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(20));
            if a.clients.load(std::sync::atomic::Ordering::Relaxed) == 0 && a.agents.lock().unwrap().quiet(Duration::from_secs(600)) && a.closed() { a.close(); std::process::exit(0); }
        });
    }
    let mut first = !background;
    events.run(move |event, target, flow| {
        *flow = ControlFlow::Wait;
        if std::mem::take(&mut first) || matches!(event, Event::UserEvent(())) {
            if let Some((window, _)) = &open { let w: &tao::window::Window = window; w.set_minimized(false); w.set_focus(); }
            else {
                let window = WindowBuilder::new().with_title("Levalune").with_inner_size(LogicalSize::new(1360.0, 860.0)).with_min_inner_size(LogicalSize::new(900.0, 600.0)).with_window_icon(icon()).build(target).expect("window");
                let view = wry::WebViewBuilder::new_with_web_context(&mut web).with_url(&url).with_devtools(cfg!(debug_assertions)).build(&window).unwrap_or_else(|e| { app.close(); fail(false, format!("Levalune could not open its window. It needs Microsoft WebView2, a free part of Windows: https://developer.microsoft.com/microsoft-edge/webview2\n\n{e}")) });
                let _ = view.focus();
                app.opened();
                open = Some((window, view));
            }
        }
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event { app.close(); *flow = ControlFlow::Exit; }
    });
}
