//! Serves the interface and carries messages between it and the app. Only this computer can connect.
use crate::app::App;
use crate::song::By;
use crate::{engine::Msg, tools};
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

pub const PORT: u16 = 4848;
type A = State<Arc<App>>;

macro_rules! asset { ($file:literal, $kind:literal) => { get(|| async {
    // While developing, read the file from disk so a reload shows the change.
    #[cfg(debug_assertions)] let body = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/", $file)).unwrap_or_default();
    #[cfg(not(debug_assertions))] let body: &'static [u8] = include_bytes!(concat!("../ui/", $file));
    ([(header::CONTENT_TYPE, $kind), (header::CACHE_CONTROL, "no-store")], body)
}) } }

/// Web pages elsewhere must not be able to reach Luna through the browser.
async fn local_only(headers: HeaderMap, req: Request, next: Next) -> Response {
    let local = |h: &str| matches!(h.rsplit_once(':').map_or(h, |x| x.0), "127.0.0.1" | "localhost");
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).is_some_and(local);
    let origin = headers.get(header::ORIGIN).is_none_or(|o| o.to_str().ok().and_then(|o| o.strip_prefix("http://")).is_some_and(|o| headers.get(header::HOST).is_some_and(|h| h.as_bytes() == o.as_bytes())));
    if host && origin { next.run(req).await } else { StatusCode::FORBIDDEN.into_response() }
}

fn reply(r: Result<Value, String>) -> Response { match r { Ok(v) => Json(v).into_response(), Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response() } }
async fn blocking(f: impl FnOnce() -> Result<Value, String> + Send + 'static) -> Response { reply(tokio::task::spawn_blocking(f).await.unwrap_or_else(|_| Err("Something went wrong inside Luna.".into()))) }

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/", asset!("index.html", "text/html; charset=utf-8")).route("/app.js", asset!("app.js", "text/javascript; charset=utf-8")).route("/style.css", asset!("style.css", "text/css; charset=utf-8"))
        .route("/ws", get(|State(app): A, up: WebSocketUpgrade| async move { up.on_upgrade(move |s| socket(app, s)) }))
        .route("/api/state", get(|State(app): A| async move { Json(app.state()) }))
        .route("/api/songs", get(|State(app): A| async move { blocking(move || Ok(app.list())).await }))
        .route("/api/devices", get(|| async { blocking(|| Ok(crate::audio::devices().iter().map(|d| json!({ "id": d.id, "name": d.name, "default": d.default })).collect())).await }))
        .route("/api/cmd", post(|State(app): A, Json(b): Json<Value>| async move {
            blocking(move || app.command(b["name"].as_str().unwrap_or(""), b.get("args").unwrap_or(&json!({})), By::User, b["group"].as_str()).map(|d| json!(d))).await
        }))
        .route("/api/tool", post(|State(app): A, Json(b): Json<Value>| async move {
            let s = |k: &str| b[k].as_str().unwrap_or("").to_string();
            let (key, agent, name) = (s("key"), s("agent"), s("name"));
            if key.is_empty() || key.contains('#') { return reply(Err("Say which agent is calling.".into())); }
            blocking(move || tools::run(&app, &key, &agent, &name, b.get("args").unwrap_or(&json!({}))).map(|t| json!({ "text": t }))).await
        }))
        .route("/api/hello", post(|State(app): A, Json(b): Json<Value>| async move {
            if let Some(k) = b["key"].as_str() {
                let now = app.news_count();
                let news = app.agents.lock().unwrap().alive(k, b["agent"].as_str().unwrap_or(""), b["gone"] != true, now);
                if news { app.tell_agents(); }
            }
            Json(json!({ "window": app.clients.load(Relaxed) > 0 }))
        }))
        .route("/api/show", post(|State(app): A| async move { if let Some(w) = app.window.get() { w(); } Json(json!({})) }))
        .route("/api/import", post(|State(app): A, b: Bytes| async move { blocking(move || app.import(&b, By::User, None).map(|d| json!(d))).await }))
        .route("/api/export", post(|State(app): A, Json(b): Json<Value>| async move {
            blocking(move || {
                let path = app.export(b["what"].as_str().unwrap_or(""), b["track"].as_str(), None)?;
                #[cfg(windows)]
                if b["reveal"] == true { use std::os::windows::process::CommandExt; let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn(); }
                Ok(json!({ "path": path.display().to_string(), "name": path.file_name().map(|n| n.to_string_lossy()) }))
            }).await
        }))
        .layer(DefaultBodyLimit::max(20 << 20)).layer(axum::middleware::from_fn(local_only)).with_state(app)
}

async fn socket(app: Arc<App>, mut ws: WebSocket) {
    let mut rx = app.tx.subscribe();
    app.clients.fetch_add(1, Relaxed);
    let mut down: Vec<u8> = vec![];
    if ws.send(Message::text(app.state().to_string())).await.is_ok() {
        loop {
            tokio::select! {
                m = rx.recv() => match m {
                    Ok(m) => if ws.send(Message::text(m)).await.is_err() { break },
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => if ws.send(Message::text(app.state().to_string())).await.is_err() { break },
                    Err(_) => break,
                },
                m = ws.recv() => match m {
                    Some(Ok(Message::Text(t))) => {
                        let at = Instant::now();
                        let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                        let p = v["p"].as_u64().unwrap_or(60).min(127) as u8;
                        let vel = v["v"].as_u64().unwrap_or(90).min(127) as u8;
                        match v["t"].as_str() {
                            Some("on") => { down.push(p); app.key(true, p, vel, at); }
                            Some("off") => { down.retain(|x| *x != p); app.key(false, p, 0, at); }
                            Some("pedal") => app.shared.send(Msg::Pedal { on: v["on"] == true, at }),
                            Some("select") => app.select(v["track"].as_str(), v["clip"].as_str()),
                            Some("preview") => app.preview(v["track"].as_str().unwrap_or(""), p, vel),
                            _ => {}
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                },
            }
        }
    }
    for p in down { app.key(false, p, 0, Instant::now()); } // never leave a note hanging
    app.clients.fetch_sub(1, Relaxed);
}

pub async fn serve(app: Arc<App>, port: u16, ready: impl FnOnce()) -> std::io::Result<()> {
    let l = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    ready();
    axum::serve(l, router(app)).await
}
