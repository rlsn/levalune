//! Listens to every MIDI keyboard, including ones plugged in later.
use crate::app::App;
use crate::engine::Msg;
use midir::{Ignore, MidiInput, MidiInputConnection};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn handle(app: &App, m: &[u8], at: Instant) {
    match m {
        [s, p, v, ..] if s & 0xf0 == 0x90 => app.key(true, *p, *v, at),
        [s, p, ..] if s & 0xf0 == 0x80 => app.key(false, *p, 0, at),
        [s, 64, v, ..] if s & 0xf0 == 0xb0 => app.shared.send(Msg::Pedal { on: *v >= 64, at }),
        _ => {}
    }
}

pub fn watch(app: Arc<App>) {
    std::thread::spawn(move || {
        let mut open: HashMap<String, MidiInputConnection<()>> = HashMap::new();
        loop {
            if let Ok(scan) = MidiInput::new("Levalune") {
                let ports: Vec<_> = scan.ports().into_iter().filter_map(|p| Some((scan.port_name(&p).ok()?, p))).collect();
                let before = open.len();
                open.retain(|n, _| ports.iter().any(|p| p.0 == *n));
                let mut changed = open.len() != before;
                for (name, port) in ports {
                    if open.contains_key(&name) { continue; }
                    let Ok(mut input) = MidiInput::new("Levalune") else { continue };
                    input.ignore(Ignore::All);
                    let a = app.clone();
                    if let Ok(c) = input.connect(&port, "levalune", move |_, m, _| handle(&a, m, Instant::now()), ()) { open.insert(name, c); changed = true; }
                }
                if changed {
                    let names: Vec<String> = open.keys().cloned().collect();
                    app.tell(json!({ "t": "inputs", "inputs": names }));
                    *app.inputs.lock().unwrap() = names;
                }
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}
