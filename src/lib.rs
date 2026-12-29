/// The engine keeps this many channel strips ready.
pub const MAX_TRACKS: usize = 48;

pub mod ai;
pub mod app;
pub mod audio;
pub mod bank;
pub mod engine;
pub mod fx;
pub mod instruments;
pub mod mcp;
pub mod midi;
pub mod midi_in;
pub mod server;
pub mod song;
pub mod synth;
pub mod theory;
pub mod tools;
