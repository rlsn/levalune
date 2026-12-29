# Luna

A MIDI studio you share with your AI agent. Play an idea or describe one, and Claude Code, Codex or any other agent writes the rest. You see and hear each change on the timeline, and you can move it, change it or undo it. Luna has no chat and needs no API key: you talk to the agent you already use.

## Run it

You need Windows 10 or 11 and [Rust](https://rustup.rs).

```
cargo build --release
target\release\luna.exe
```

## Connect an agent

Run one of these once, with the full path to this folder. Luna shows the exact commands in Settings.

```
claude mcp add --scope user luna -- D:\path\to\luna\target\release\luna.exe mcp
codex mcp add luna -- D:\path\to\luna\target\release\luna.exe mcp
```

Agents opened in this folder are connected already, through `.mcp.json` and `.codex/config.toml`. Codex reads the second only in folders you trust.

An agent that can run commands does not need MCP. Tell it to run `luna.exe guide`. Every tool is also a command:

```
luna import_midi path=piano.mid new_song=true
luna add_track instrument=bass name=Bass eq.high_cut=900
luna write_clip track=Bass start_bar=1 bars=2 repeat=3 notes="0 1.5 A1 95; 2 1.5 E2 85"
luna export what=wav to=.
```

What agents get:

- **They see what you do.** They can read what you selected, what you recorded last and what you changed since they last looked. `wait_for_user` lets them wait while you play.
- **They work without the window.** If Luna is closed, the first call starts it silently in the background. It opens its window when you run `luna` or something has to be played or recorded, and quits after ten idle minutes if nobody opens it.
- **They cannot trample you.** One undo takes back a whole request, an agent can only undo its own work, and locked tracks are off limits.

## Things to know

- **Delay:** Luna takes sole control of the sound output to keep the delay between key and sound to a few milliseconds, so other apps go quiet while it is open. Settings can share the output instead, which adds about 35 ms. Run `cargo run --release --bin latency` to measure your PC. ASIO is not supported yet.
- **Playing:** MIDI keyboards connect by themselves. Without one, turn on Computer keys at the bottom of the window: `A` to `K` play notes, `Z` and `X` change octave.
- **Shortcuts:** `Space` plays, `R` records, `Q` toggles the loop. `Ctrl+C`, `Ctrl+X` and `Ctrl+V` copy, cut and paste a block, or the selected notes in the note editor; paste lands where you last clicked. `Ctrl+D` duplicates.
- **Ableton:** Export, MIDI, all tracks. Drag the file in and each part gets its own track. Ableton calls middle C "C3" where Luna says "C4"; the notes are the same.
- **Your songs** save themselves in `songs/`, and exports go to `songs/exports/`. Git ignores both.

## How it fits together

| File | Job |
| --- | --- |
| `src/song.rs` | The song and every command that can change it. The window and agents use the same ones |
| `src/engine.rs` | Sequencer, mixer and recorder on the audio thread |
| `src/synth.rs`, `src/bank.rs` | The instruments, all synthesised, no sample files |
| `src/change.rs` | Tempo changes, and settings that move during the song |
| `src/listen.rs` | Loudness, sharpness and covered parts, measured for agents |
| `src/fx.rs` | EQ, compressor, reverb, delay, limiter |
| `src/audio.rs` | Low-latency Windows sound output |
| `src/tools.rs`, `src/guide.md` | Everything an agent can do, and advice on doing it well |
| `src/mcp.rs`, `src/cli.rs`, `src/link.rs` | The two ways in: MCP and the `luna` command |
| `src/agents.rs` | Which agent is which, and what each has not seen yet |
| `src/app.rs`, `src/server.rs` | Undo, saving, recording, and the local connection to the window |
| `ui/` | The window |

`cargo test --release` runs the tests. `luna-app --headless` never opens a window and `--silent` never makes a sound.
