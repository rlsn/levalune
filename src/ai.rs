//! The composer inside Luna: Claude, working through the tools in `tools.rs`.
use crate::app::App;
use crate::tools;
use anthropic::types::beta::messages::*;
use anthropic::{Client, ClientBuilder};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SYSTEM: &str = r#"You are the bandmate inside Luna, a MIDI studio for people who may know nothing about music production. They describe an idea or play something, and you turn it into music by using the tools. Everything you write appears on their timeline as notes they can hear, move and undo.

How to work
- Act on the request straight away with sensible choices. Ask only when you truly cannot tell what they want. They can always say "darker" or "simpler" afterwards.
- Do what was asked and stop. "Add a bass line" means one bass track, not a new song. When they ask for a whole song or arrangement, build all of it, with sections.
- Clips marked "by the user" are theirs. Build around them and never change or delete them unless they ask you to. Locked tracks cannot be changed.
- Each message includes the song as it stands now. They may have edited your parts since you wrote them; keep those edits.
- To let them play over something: write the backing, set the loop around it, add a track with the instrument they will play, then use transport to record on that track. To let them just listen, use transport to play.

Writing music that sounds good
- Set the tempo and key first in an empty song. Choose them to suit the style.
- Chords: voice them for the hand rather than stacking root position. Move each voice to the nearest note of the next chord. Use sevenths, ninths, suspensions or inversions where the style wants them. Keep chord notes roughly between E3 and C5, and leave the space below for the bass.
- Bass: lock its rhythm to the kick. Mostly roots, with approach notes and octave jumps into changes. Keep it between E1 and G3, one note at a time.
- Drums: give the groove a backbone, vary velocity with X, x and o, and add a small fill or change every four or eight bars instead of looping one bar throughout.
- Melodies: use short motifs that repeat and develop, leave rests to breathe, and land on chord notes on strong beats.
- Accompanying a melody: work out where its strong notes fall and pick chords that contain them. Stay out of its register, and be busy where it rests and calm where it moves.
- Arrangement: let sections differ in energy by adding and removing parts, changing register and density. Not everything plays all the time.
- Velocity is expression. Sustained parts sit around 60-80, leads and accents 90-115. Use a little humanize on played instruments, and none or almost none on machine-style drums.
- Mix as you go: vocals or lead on top, kick, bass and snare solid, pads and strings lower (about -14 to -10 dB). Spread supporting parts left and right, keep kick, bass and lead near the centre, and put more reverb on pads than on drums or bass.

You cannot hear. After writing pitched parts, run check_song and fix what is not intentional.

Replies
Finish with one to three short sentences in plain words: what you made and, when useful, one thing they could try next. Explain any music term you use. Do not list notes, ids or settings, and do not use headings or bullet points."#;

#[derive(Default)]
pub struct Ai { history: Mutex<Vec<BetaMessageParam>>, job: Mutex<Option<tokio::task::AbortHandle>>, turn: Mutex<u64> }

/// Whether there is a key, or a sign-in made with `ant auth login`.
fn connected() -> bool {
    let set = |k| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    let dir = |k, rest: &str| std::env::var_os(k).is_some_and(|d| std::path::Path::new(&d).join(rest).is_dir());
    set("ANTHROPIC_API_KEY") || set("ANTHROPIC_AUTH_TOKEN") || set("ANTHROPIC_PROFILE") || dir("USERPROFILE", ".config/anthropic") || dir("APPDATA", "Anthropic")
}
fn client() -> Result<Client, String> {
    if !connected() { return Err(CONNECT.into()); }
    ClientBuilder::from_env().build().map_err(|_| CONNECT.to_string())
}
const CONNECT: &str = "Connect Claude first: put a line ANTHROPIC_API_KEY=your-key in a file named .env in Luna's folder, then restart Luna. You can also skip this and ask Claude Code to work on the open song.";

impl Ai {
    pub fn status(&self) -> Value { json!({ "ready": client().is_ok(), "busy": self.busy() }) }
    fn busy(&self) -> bool { self.job.lock().unwrap().as_ref().is_some_and(|j| !j.is_finished()) }
    pub fn forget(&self) { self.cancel(); self.history.lock().unwrap().clear(); }
    pub fn cancel(&self) -> bool { self.job.lock().unwrap().take().is_some_and(|j| { let was = !j.is_finished(); j.abort(); was }) }

    pub fn ask(&self, app: &Arc<App>, text: String, context: String) -> Result<(), String> {
        if text.trim().is_empty() { return Err("Say what you'd like to hear.".into()); }
        let client = client()?;
        let mut job = self.job.lock().unwrap();
        if job.as_ref().is_some_and(|j| !j.is_finished()) { return Err("Still working on the last request.".into()); }
        let group = { let mut t = self.turn.lock().unwrap(); *t += 1; format!("ai-{t}") };
        let app = app.clone();
        *job = Some(tokio::spawn(async move {
            let end = match converse(&app, client, text, context, &group).await { Ok(()) => json!({ "t": "ai", "k": "done" }), Err(e) => json!({ "t": "ai", "k": "error", "text": e }) };
            app.tell(end);
        }).abort_handle());
        Ok(())
    }
}

/// What the interface shows while a tool runs.
fn doing(name: &str, a: &Value) -> Option<String> {
    let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
    Some(match name {
        "get_song" => return None,
        "check_song" => "Checking for wrong notes".into(),
        "set_song" => "Setting the tempo and key".into(),
        "add_track" => format!("Adding {}", if a["name"].is_string() { s("name") } else { s("instrument") }),
        "write_clip" => format!("Writing {}", if a["name"].is_string() { s("name") } else { "a part".into() }),
        "update_clip" | "duplicate_clip" => "Arranging clips".into(),
        "update_track" | "set_master" => "Mixing".into(),
        "delete_clip" | "delete_track" => "Clearing a part".into(),
        "set_sections" => "Marking sections".into(),
        "set_loop" => "Setting the loop".into(),
        "transport" => match a["action"].as_str() { Some("record") => "Getting ready to record you".into(), Some("play") => "Playing it".into(), _ => return None },
        _ => return None,
    })
}

async fn converse(app: &Arc<App>, client: Client, text: String, context: String, group: &str) -> Result<(), String> {
    let mut messages = app.ai.history.lock().unwrap().clone();
    let song = app.song().describe(None)?;
    messages.push(BetaMessageParam::user(format!("<song>\n{song}</song>\n<now>{context}</now>\n\n{}", text.trim())));
    let list: Vec<BetaTool> = tools::all().into_iter().map(|t| Ok(BetaTool::new(t.name, BetaToolInputSchema::try_from(t.schema).map_err(|e| e.to_string())?).description(t.about).eager_input_streaming(true))).collect::<Result<_, String>>()?;
    let model = app.settings().model;
    let mut retries = 0;
    for _ in 0..40 {
        app.tell(json!({ "t": "ai", "k": "thinking" }));
        let mut params = MessageCreateParams::new(model.as_str(), messages.clone(), 64000)
            .system(SYSTEM).cache_control(BetaCacheControl::ephemeral())
            .output_config(BetaOutputConfig::new().effort(BetaEffortLevel::Medium))
            .add_beta("server-side-fallback-2026-07-01").fallbacks(BetaFallbacksParam::Default);
        for t in &list { params = params.add_tool(t.clone()); }
        let mut stream = client.beta().messages().create_stream(params).accumulate().await.map_err(|e| e.to_string())?;
        let read = async {
            while let Some(event) = stream.try_next().await? { if let Some(d) = event.text_delta() { app.tell(json!({ "t": "ai", "k": "text", "text": d })); } }
            stream.final_message().await
        }.await;
        let mut reply = match read {
            Ok(m) => m,
            Err(anthropic::StreamError::Event(e)) => return Err(e.to_string()),
            Err(e) => { retries += 1; if retries > 2 { return Err(e.to_string()); } tokio::time::sleep(Duration::from_millis(800)).await; continue }
        };
        retries = 0;
        // If a fallback model took over, the first model's unfinished calls must not run or be sent back.
        if let Some(k) = reply.content.iter().rposition(|b| b.kind() == "fallback") {
            let mut n = 0;
            reply.content.retain(|b| { n += 1; n > k || !matches!(b.kind(), "thinking" | "redacted_thinking" | "tool_use") });
        }
        reply.content.retain(|b| !matches!(b, BetaContentBlock::Text(t) if t.text.is_empty()));
        match &reply.stop_reason {
            Some(BetaStopReason::ToolUse) => {
                let mut results = vec![];
                for call in reply.tool_uses() {
                    let input: Value = call.parse_input().unwrap_or(Value::Null);
                    if let Some(d) = doing(&call.name, &input) { app.tell(json!({ "t": "ai", "k": "tool", "text": d })); }
                    results.push(match tools::run(app, &call.name, &input, group) { Ok(t) => call.result(t), Err(e) => call.error_result(e) });
                }
                messages.push(reply.into());
                messages.push(BetaMessageParam::user(results));
                *app.ai.history.lock().unwrap() = messages.clone();
            }
            Some(BetaStopReason::PauseTurn) => messages.push(reply.into()),
            Some(BetaStopReason::EndTurn) => { if !reply.content.is_empty() { messages.push(reply.into()); } *app.ai.history.lock().unwrap() = messages; return Ok(()); }
            Some(BetaStopReason::Refusal) => return Err("Claude declined that request. Try wording it differently.".into()),
            Some(BetaStopReason::MaxTokens) => return Err("That was too much to write in one go. Try asking for one section at a time.".into()),
            other => return Err(format!("Claude stopped early ({other:?}). Try again.")),
        }
    }
    Err("That took too many steps, so I stopped. What's on the timeline is safe; ask me to continue.".into())
}
