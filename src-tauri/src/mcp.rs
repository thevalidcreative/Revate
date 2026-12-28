//! A Model Context Protocol server over standard input and output, so an AI
//! assistant on this computer can edit and export recordings.
//!
//! It opens no network connection. What the assistant itself sends elsewhere is
//! up to the assistant, so nothing is offered until the user adds this server.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use anyhow::{bail, Context, Result};
use base64::Engine;
use serde_json::{json, Value};

use crate::ai::{polyglot, translate, voice};
use crate::cli;
use crate::commands::editor::display_name;
use crate::edit::{Edit, Line};
use crate::export::screen_file;
use crate::media::FrameSource;
use crate::render::{active_zooms, Renderer};
use crate::trail::Trail;

/// Used when the client does not say which version it speaks.
const PROTOCOL: &str = "2025-06-18";

const INSTRUCTIONS: &str = "Revate turns screen recordings into polished videos. Start with list_recordings, \
then read_edit, change it with change_edit, and look at the result with see_frame before export_video. \
Times in an edit are seconds in the original recording; positions are fractions from 0 to 1. \
Close the recording in the Revate app while editing it here, or the app may save over your changes.";

pub fn serve() -> Result<()> {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str(&line) {
            Ok(request) => answer(&request),
            Err(error) => Some(failure(Value::Null, -32700, &error.to_string())),
        };
        if let Some(reply) = reply {
            writeln!(out, "{reply}")?;
            out.flush()?;
        }
    }
    Ok(())
}

fn failure(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// The reply to one message. Notifications have none.
fn answer(request: &Value) -> Option<Value> {
    let id = request.get("id")?.clone();
    let params = &request["params"];
    let result = match request["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or(PROTOCOL),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "revate", "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS,
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => match call(params["name"].as_str().unwrap_or_default(), &params["arguments"]) {
            Ok(content) => json!({ "content": content }),
            // Told to the assistant, which can then correct itself.
            Err(error) => json!({ "content": [text(format!("{error:#}"))], "isError": true }),
        },
        other => return Some(failure(id, -32601, &format!("unknown method {other}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn text(text: String) -> Value {
    json!({ "type": "text", "text": text })
}

/// Every voice there is.
fn voices() -> Vec<&'static str> {
    voice::VOICES.iter().chain(&polyglot::VOICES).map(|(name, _)| *name).collect()
}

fn tools() -> Value {
    let into: Vec<_> = translate::LANGUAGES.iter().filter(|(.., into)| *into).map(|(code, ..)| *code).collect();
    let recording = json!({ "type": "string", "description": "ID from list_recordings, or `latest`" });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required },
        })
    };
    json!([
        tool("list_recordings", "List recordings on this computer, newest first.", json!({}), &[]),
        tool(
            "read_edit",
            "Read everything about how a recording is edited: clips, zooms, scenes, frame, cursor, webcam, sound, \
             captions and overlays, plus the clicks, planned zooms and finished length.",
            json!({ "recording": recording }),
            &["recording"],
        ),
        tool(
            "change_edit",
            "Change part of an edit. Pass only what changes, shaped like read_edit's `edit`; lists are replaced whole. \
             To edit zooms by hand, set zoom.auto to false and give zoom.items. \
             clips[].transition: cut, fade, black, white, push, wipe, zoom. \
             camera.background: none, blur, remove. scenes[].layout: normal, camera, split, screen, with turn and tilt from -1 to 1. \
             frame.window: none, mac, windows, browser. frame.aspect: source, 16:9, 9:16, 1:1, 4:5, 4:3, 21:9. \
             overlays[].kind: text, arrow, box, spotlight, blur, pixelate, hide; \
             style: box, outline, plain; animation: fade, pop, slide, type.",
            json!({ "recording": recording, "changes": { "type": "object" } }),
            &["recording", "changes"],
        ),
        tool(
            "see_frame",
            "See the finished video at a moment, to check the edit.",
            json!({
                "recording": recording,
                "seconds": { "type": "number", "description": "Time in the finished video" },
            }),
            &["recording", "seconds"],
        ),
        tool(
            "add_voiceover",
            "Speak lines of text over the video in a computer voice, made on this computer. Adds to the \
             lines already there; to change or remove lines use change_edit with `voiceover`. The first use \
             downloads the voice: 170 MB for English, 400 MB for `woman` and `man`, which also speak other languages. Returns when each line ends, so the next can start after it.",
            json!({
                "recording": recording,
                "lines": { "type": "array", "items": {
                    "type": "object",
                    "properties": {
                        "start": { "type": "number", "description": "Seconds in the recording" },
                        "text": { "type": "string" },
                        "voice": { "type": "string", "enum": voices() },
                        "language": { "type": "string", "enum": polyglot::LANGUAGES, "description": "Language of the text, default en. Others than English need a `woman` or `man` voice" },
                        "speed": { "type": "number", "description": "0.5 to 2, default 1" },
                    },
                    "required": ["start", "text"],
                } },
            }),
            &["recording", "lines"],
        ),
        tool(
            "translate_recording",
            "Make a copy of a recording in another language, on this computer: the voiceover or captioned speech is \
             translated and spoken by a computer voice, and captions and text on screen are translated. The original \
             stays as it is. Needs captions or a voiceover. The first use downloads up to 650 MB, and it takes about \
             half as long as the speech. Returns the ID of the copy.",
            json!({
                "recording": recording,
                "to": { "type": "string", "enum": into },
                "from": { "type": "string", "description": "Language it is in now; found out when missing" },
                "voice": { "type": "string", "description": "woman1 to woman5, man1 to man5, or none to only translate what is written" },
            }),
            &["recording", "to"],
        ),
        tool(
            "export_video",
            "Render the edited video to a new file. Can take as long as the video itself.",
            json!({
                "recording": recording,
                "output": { "type": "string", "description": "Full path ending in .mp4, .gif, .webm or .mov" },
                "size": { "type": "integer", "description": "Shorter side in pixels; default 1080" },
                "fps": { "type": "integer" },
            }),
            &["recording", "output"],
        ),
        tool(
            "write_guide",
            "Write a step-by-step guide with pictures from the clicks in a recording.",
            json!({ "recording": recording, "folder": { "type": "string", "description": "Full path of a new folder" } }),
            &["recording", "folder"],
        ),
        tool(
            "import_video",
            "Make a new recording from a video or picture file.",
            json!({ "file": { "type": "string" } }),
            &["file"],
        ),
    ])
}

/// Lay `changes` over `target`. Lists and plain values are replaced.
fn merge(target: &mut Value, changes: &Value, path: &str) -> Result<()> {
    let (Value::Object(target), Value::Object(changes)) = (&mut *target, changes) else {
        *target = changes.clone();
        return Ok(());
    };
    for (key, value) in changes {
        let path = format!("{path}{key}");
        let slot = target.get_mut(key).with_context(|| format!("an edit has nothing called {path}"))?;
        merge(slot, value, &format!("{path}."))?;
    }
    Ok(())
}

fn new_place(path: &str) -> Result<PathBuf> {
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        bail!("use a full path");
    }
    if path.exists() {
        bail!("{} already exists; choose a new name", path.display());
    }
    Ok(path)
}

fn call(name: &str, args: &Value) -> Result<Vec<Value>> {
    let word = |key: &str| args[key].as_str().with_context(|| format!("`{key}` is missing"));
    match name {
        "list_recordings" => return Ok(vec![text(serde_json::to_string_pretty(&cli::recordings()?)?)]),
        "import_video" => return Ok(vec![text(cli::import(&PathBuf::from(word("file")?))?)]),
        _ => {}
    }
    let recording = word("recording")?;
    let dir = cli::find(recording)?;
    let video = screen_file(&dir)?;
    match name {
        "read_edit" => {
            let info = crate::utils::ffprobe::probe(&video)?;
            let duration = info.duration_ms as f64 / 1000.0;
            let edit = Edit::load(&dir).sanitized(duration);
            let trail = Trail::complete(&dir);
            let about = json!({
                "recordingSeconds": duration,
                "finishedSeconds": crate::timeline::Timeline::new(&edit.clips).duration(),
                "width": info.width,
                "height": info.height,
                "clicks": trail.clicks.iter().map(|c| c.t).collect::<Vec<_>>(),
                "zoomsInUse": active_zooms(&edit, &trail, duration),
                "edit": edit,
            });
            Ok(vec![text(serde_json::to_string_pretty(&about)?)])
        }
        "change_edit" => {
            let duration = crate::utils::ffprobe::probe(&video)?.duration_ms as f64 / 1000.0;
            let mut value = serde_json::to_value(Edit::load(&dir).sanitized(duration))?;
            let changes = &args["changes"];
            if !changes.is_object() {
                bail!("`changes` must be an object");
            }
            merge(&mut value, changes, "")?;
            let edit: Edit = serde_json::from_value(value).context("that is not a valid edit")?;
            edit.sanitized(duration).save(&dir)?;
            Ok(vec![text("Saved.".into())])
        }
        "see_frame" => {
            let mut screen = FrameSource::open(&video, Some(1920), 30.0)?;
            let camera = dir.join(crate::capture::session::CAMERA_FILE);
            let mut camera = camera.exists().then(|| FrameSource::open(&camera, Some(640), 30.0)).transpose()?;
            let size = (screen.info.width, screen.info.height);
            let duration = screen.duration();
            let edit = Edit::load(&dir).sanitized(duration);
            let mut renderer = Renderer::new(&dir, edit, Trail::complete(&dir), size, duration, Some(540), 30.0);
            let seconds = args["seconds"].as_f64().context("`seconds` is missing")?;
            let time = seconds.clamp(0.0, (renderer.duration() - 0.001).max(0.0));
            let frame = renderer.frame(time, &mut screen, camera.as_mut())?;
            let mut png = std::io::Cursor::new(Vec::new());
            image::write_buffer_with_format(
                &mut png,
                &frame.data,
                frame.width,
                frame.height,
                image::ColorType::Rgba8,
                image::ImageFormat::Png,
            )?;
            let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
            Ok(vec![json!({ "type": "image", "data": data, "mimeType": "image/png" })])
        }
        "add_voiceover" => {
            let duration = crate::utils::ffprobe::probe(&video)?.duration_ms as f64 / 1000.0;
            let requests: Vec<voice::Request> = serde_json::from_value(args["lines"].clone())?;
            let starts = args["lines"].as_array().into_iter().flatten().map(|line| line["start"].as_f64());
            let starts: Vec<f64> = starts.collect::<Option<_>>().context("every line needs a `start`")?;
            let spoken =
                voice::narrate(&dir, &cli::models()?, requests.clone(), &AtomicBool::new(false), |_| {}, |_| {})?;
            let mut edit = Edit::load(&dir);
            let mut said = Vec::new();
            for ((request, start), spoken) in requests.into_iter().zip(starts).zip(spoken) {
                said.push(json!({ "start": start, "seconds": spoken.length }));
                edit.voiceover.push(Line {
                    start,
                    text: request.text,
                    voice: request.voice,
                    speed: request.speed,
                    language: request.language,
                    file: Some(spoken.file),
                    length: spoken.length,
                });
            }
            edit.sanitized(duration).save(&dir)?;
            Ok(vec![text(serde_json::to_string(&said)?)])
        }
        "translate_recording" => {
            let wish = serde_json::from_value(json!({
                "to": args["to"], "from": args["from"], "voice": args["voice"].as_str().unwrap_or("woman1"),
            }));
            let mut wish: crate::dub::Wish = wish.context("`to` must be a language such as es")?;
            wish.voice = wish.voice.filter(|voice| voice != "none");
            Ok(vec![text(format!("Made {}", cli::translate(&dir, &wish)?))])
        }
        "export_video" => {
            let output = new_place(word("output")?)?;
            let mut command = vec![recording.to_string(), "--output".into(), output.to_string_lossy().into_owned()];
            for key in ["size", "fps"] {
                if let Some(value) = args[key].as_u64() {
                    command.extend([format!("--{key}"), value.to_string()]);
                }
            }
            Ok(vec![text(format!("Saved {}", cli::export_file(&command)?.display()))])
        }
        "write_guide" => {
            let folder = new_place(word("folder")?)?;
            let edit = Edit::load(&dir);
            let title = display_name(&edit, &cli::id_of(&dir));
            Ok(vec![text(format!("Saved {}", crate::guide::write(&dir, &edit, &title, &folder)?.display()))])
        }
        other => bail!("there is no tool called {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_speaks_the_protocol() {
        let hello = answer(&json!({ "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } }));
        assert_eq!(hello.unwrap()["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(answer(&json!({ "method": "notifications/initialized" })), None);
        let tools = answer(&json!({ "id": 2, "method": "tools/list" })).unwrap();
        assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 9);
        assert_eq!(answer(&json!({ "id": 3, "method": "nope" })).unwrap()["error"]["code"], -32601);
        let bad = answer(&json!({ "id": 4, "method": "tools/call", "params": { "name": "see_frame" } })).unwrap();
        assert_eq!(bad["result"]["isError"], true);
    }

    #[test]
    fn changes_are_merged_and_typos_are_caught() {
        let mut edit = serde_json::to_value(Edit::default()).unwrap();
        merge(&mut edit, &json!({ "frame": { "window": "mac" }, "scenes": [{ "end": 2.0 }] }), "").unwrap();
        let edit_back: Edit = serde_json::from_value(edit.clone()).unwrap();
        assert_eq!((edit_back.frame.window.as_str(), edit_back.scenes[0].end), ("mac", 2.0));
        assert_eq!(edit_back.frame.padding, Edit::default().frame.padding);
        let error = merge(&mut edit, &json!({ "frame": { "colour": "#fff" } }), "").unwrap_err();
        assert!(error.to_string().contains("frame.colour"));
    }
}
