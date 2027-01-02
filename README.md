<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="art/logo-dark.svg">
    <img src="art/logo-light.svg" alt="Levalune" height="80">
  </picture>
</p>

A MIDI studio you share with your AI agent. Hum a tune, play a few notes or describe an idea, and Claude Code, Codex or any other agent writes the rest. You see and hear each change on the timeline, and you can move it, change it or undo it. Levalune has no chat and needs no API key: you talk to the agent you already use.

![Levalune with a seven-part song open on the timeline](art/screenshot.png)

> **Early preview.** Levalune runs on Windows 10 and 11 only. It works with notes, not recorded audio, and does not load VST plugins. Projects export as MIDI for Ableton and other studios, or as WAV.

## Install

Download the setup file from [Releases](https://github.com/rlsn/levalune/releases) and run it. It needs no administrator rights. If you would rather not install anything, take the zip and open `levalune-app.exe`.

Windows may say it "protected your PC", because the program is new and not signed yet. Choose **More info**, then **Run anyway**. `SHA256SUMS.txt` on the release page lets you check the download first.

## Connect an agent

Open Settings in Levalune and copy the line for your agent. It looks like this, with the path on your PC filled in:

```
claude mcp add --scope user levalune -- C:\Users\you\AppData\Local\Programs\Levalune\levalune.exe mcp
codex mcp add levalune -- C:\Users\you\AppData\Local\Programs\Levalune\levalune.exe mcp
```

Then ask for something: "back this piano with a bass line, repeat it three times and export a WAV".

An agent that can run commands does not need MCP. Tell it to run `levalune guide`. Every tool is also a command:

```
levalune import_midi path=piano.mid new_song=true
levalune add_track instrument=bass name=Bass eq.high_cut=900
levalune write_clip track=Bass start_bar=1 bars=2 repeat=3 notes="0 1.5 A1 95; 2 1.5 E2 85"
levalune export what=wav to=.
```

What agents get:

- **They see what you do.** They can read which bars or blocks you selected, what you recorded last and what you changed since they last looked. `wait_for_user` lets them wait while you play.
- **They work without the window.** If Levalune is closed, the first call starts it silently in the background. It opens its window when you run `levalune` or something has to be played or recorded, and quits after ten idle minutes if nobody opens it.
- **They cannot trample you.** One undo takes back a whole request, an agent can only undo its own work, locked tracks are off limits, and only you can turn on the microphone.

## Things to know

- **Delay:** Levalune takes sole control of the sound output to keep the delay between key and sound to a few milliseconds, so other apps go quiet while it is open. Settings can share the output instead, which adds about 35 ms. ASIO is not supported yet.
- **Playing:** MIDI keyboards connect by themselves. Without one, turn on Computer keys at the bottom of the window: `A` to `K` play notes, `Z` and `X` change octave.
- **Humming:** press Hum, wait for the count, and hum one note at a time with the click. Levalune writes the tune down as notes on the selected track and throws the sound away. The song stays quiet meanwhile, because the microphone would hear it too; with headphones you can turn it back on in Settings.
- **Selecting:** drag across empty timeline to mark bars on one or more tracks, or hold `Shift` to start the drag on a block. `Ctrl`-click picks several blocks. Then move, copy or delete them together, or ask your agent to change "this".
- **Projects:** press Projects to see everything you have made as a grid of cards. Click one to hear it, click again to stop, and press Open, or double-click, to work on it. Whatever was open is saved first. Right-click a card to delete the project; it goes to the Recycle Bin with its versions and undo steps.
- **Versions:** save the song under a name before you try something, and switch between versions while it plays. Undo also still works after you close Levalune.
- **Making sounds:** ask your agent for one, such as "a lo-fi electric piano stacked on a pad". It layers up to four sounds into one instrument you can play, with wobble, drive, a guitar amp, grit, hiss and chorus. It can also build sounds from nothing with the synth: bells, talking basses, wobbles, choirs, chip sounds, or a new kick for your drum kit. Adjust those yourself in the track's sound panel, and save the ones you like under My instruments.
- **Volume and pan:** every track and group has a volume and a left / right slider on its row, and Master in the top left corner has both for the whole song. Double-click a left / right slider to centre it.
- **Groups:** `Ctrl`-click or `Shift`-click track names, then press Group or `Ctrl+G`. The group gets its own volume, pan, EQ, compression, mute and solo, and folds away with the arrow. A track's sound panel moves it in or out.
- **Sounds:** besides the built-in synths, Levalune plays the recorded instruments that come with Windows, and any SoundFont (`.sf2`) you drop on the window. If you publish music, check the licence of the sounds you used.
- **Shortcuts:** `Space` plays, `Home` goes back to the beginning, `R` records, `H` hums, `Q` toggles the loop. Play starts at the cursor; from before the loop, it plays the intro once and then repeats the loop. `Ctrl+C`, `Ctrl+X` and `Ctrl+V` copy, cut and paste blocks, marked bars, or the selected notes in the note editor; paste lands where you last clicked. `Ctrl+D` duplicates.
- **WAV:** Export saves the mix as you hear it. Under *WAV with options* you can save the marked bars as a loop that repeats without a gap, with or without the intro before it; get a file for each track or group, all lined up; and choose the format and loudness. Agents can do all of this too.
- **Ableton:** Export, MIDI, all tracks. Drag the file in and each part gets its own track. Ableton calls middle C "C3" where Levalune says "C4"; the notes are the same.
- **Your projects** save themselves in `Documents\Levalune`, with exports, versions, sound packs and your saved instruments in folders beside them. Removing Levalune leaves them there.

## Build it yourself

You need [Rust](https://rustup.rs).

```
cargo build --release
target\release\levalune.exe
```

A copy built this way keeps its projects in `songs/`, which Git ignores. Agents opened in this folder are connected already, through `.mcp.json` and `.codex/config.toml`; Codex reads the second only in folders you trust.

`cargo test --release` runs the tests. `cargo run --release --bin latency` measures the delay on your PC, and `latency beep` plays through each output in turn to show which one you can hear. `levalune-app --headless` never opens a window and `--silent` never makes a sound. Pushing a tag such as `v0.1.0` builds the installer (`installer/levalune.iss`) and drafts a release.

## How it fits together

| File | Job |
| --- | --- |
| `src/song.rs` | The song and every command that can change it. The window and agents use the same ones |
| `src/engine.rs` | Sequencer, mixer and recorder on the audio thread |
| `src/synth.rs`, `src/bank.rs` | The built-in instruments, all synthesised, and playback of recorded ones |
| `src/export.rs` | WAV files: loops, separate parts, formats and loudness |
| `src/recipe.rs`, `src/recipes.json` | Layered instruments: what they are made of, the built-in ones and the saved ones |
| `src/fonts.rs` | Reads the Windows instruments and SoundFont files |
| `src/hum.rs` | Turns humming into notes |
| `src/history.rs` | Versions, and undo steps kept on disk |
| `src/change.rs` | Tempo changes, and settings that move during the song |
| `src/listen.rs` | Loudness, sharpness and covered parts, measured for agents |
| `src/fx.rs` | EQ, compressor, reverb, delay, limiter |
| `src/audio.rs` | Low-latency Windows sound output, and the microphone |
| `src/tools.rs`, `src/guide.md` | Everything an agent can do, and advice on doing it well |
| `src/mcp.rs`, `src/cli.rs`, `src/link.rs` | The two ways in: MCP and the `levalune` command |
| `src/agents.rs` | Which agent is which, and what each has not seen yet |
| `src/app.rs`, `src/server.rs` | Undo, saving, recording, and the local connection to the window |
| `ui/` | The window |

## Licence

[MIT](LICENSE). The licences of the packages it is built with come with every download, in `THIRD-PARTY.txt`.
