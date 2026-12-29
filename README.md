# Luna

A MIDI studio where you play an idea, or describe one, and an AI bandmate writes the rest. Everything it writes is notes on a timeline that you can hear, move, change and undo.

## Run it

You need Windows 10 or 11 and [Rust](https://rustup.rs).

```
cargo run --release
```

## Connect the AI

Use either or both:

- **Inside Luna:** create a file named `.env` in this folder with one line, `ANTHROPIC_API_KEY=your-key`, and restart Luna. The chat uses Claude Opus 5.6 unless you change it in Settings.
- **From Claude Code:** open this folder in Claude Code while Luna is running. `.mcp.json` connects it to the song that is open, so you can ask for music there and watch it appear. Build with `cargo build --release` first.

## Things to know

- **Delay:** Luna takes sole control of the sound output to keep the delay between key and sound to a few milliseconds, so other apps go quiet while it is open. Settings can share the output instead, which adds about 35 ms. Run `cargo run --release --bin latency` to measure your PC. ASIO is not supported yet.
- **Keyboard:** `A` to `K` play notes, `Z` and `X` change octave, `Space` plays, `R` records, `Q` toggles the loop. MIDI keyboards connect by themselves.
- **Ableton:** Export, MIDI, all tracks. Drag the file in and each part gets its own track. Ableton calls middle C "C3" where Luna says "C4"; the notes are the same.
- **Your songs** save themselves in `songs/`, and exports go to `songs/exports/`. Git ignores both.

## How it fits together

| File | Job |
| --- | --- |
| `src/song.rs` | The song and every command that can change it. The window and the AI use the same ones |
| `src/engine.rs` | Sequencer, mixer and recorder on the audio thread |
| `src/synth.rs`, `src/bank.rs` | The instruments, all synthesised, no sample files |
| `src/fx.rs` | EQ, compressor, reverb, delay, limiter |
| `src/audio.rs` | Low-latency Windows sound output |
| `src/ai.rs`, `src/tools.rs`, `src/mcp.rs` | The composer, what it can do, and the Claude Code link |
| `src/app.rs`, `src/server.rs` | Undo, saving, recording, and the local connection to the window |
| `ui/` | The window |

`cargo test --release` runs the tests. `--headless` runs without a window, and `--silent` without sound.
