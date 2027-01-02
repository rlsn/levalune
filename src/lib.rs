/// The engine keeps this many channel strips ready.
pub const MAX_TRACKS: usize = 48;

pub mod agents;
pub mod app;
pub mod audio;
pub mod bank;
pub mod change;
pub mod cli;
pub mod engine;
pub mod export;
pub mod fonts;
pub mod fx;
pub mod history;
pub mod hum;
pub mod instruments;
pub mod link;
pub mod listen;
pub mod mcp;
pub mod midi;
pub mod midi_in;
pub mod recipe;
pub mod server;
pub mod song;
pub mod synth;
pub mod theory;
pub mod tools;
