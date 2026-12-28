//! A written step-by-step guide made from the clicks in a recording.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use crate::edit::Edit;
use crate::export::screen_file;
use crate::media::FrameSource;
use crate::render::Renderer;
use crate::trail::Trail;

/// Write `<folder>/index.html`, `guide.md` and one picture per click. Pictures
/// come from the finished video, so hidden regions stay hidden.
pub fn write(dir: &Path, edit: &Edit, title: &str, folder: &Path) -> Result<PathBuf> {
    let mut screen = FrameSource::open(&screen_file(dir)?, None, 60.0)?;
    let trail = Trail::load(dir);
    let mut edit = edit.clone();
    // Stills read best plain: the whole window, no webcam, no moving captions.
    edit.camera.visible = false;
    edit.captions.visible = false;
    edit.cursor.hide_idle = false;
    edit.cursor.motion_blur = 0.0;
    edit.zoom.motion_blur = 0.0;
    let size = (screen.info.width, screen.info.height);
    let duration = screen.duration();
    let mut renderer = Renderer::new(dir, edit.clone(), trail.clone(), size, duration, Some(900), 60.0);

    let mut steps: Vec<(f64, String)> = Vec::new();
    for click in &trail.clicks {
        let Some(t) = renderer.timeline.to_output(click.t) else { continue };
        // A double click is one step, and the last click stops the recording.
        if steps.last().is_some_and(|(at, _)| t - at < 0.6) || click.t > duration - 0.7 {
            continue;
        }
        let spoken = edit.captions.cues.iter().find(|c| click.t >= c.start - 0.5 && click.t < c.end + 0.5);
        let window = trail.focus.iter().rev().find(|(at, _, _)| *at <= click.t);
        let text = match (spoken, window) {
            (Some(cue), _) => cue.text.clone(),
            (None, Some((_, app, _))) if !app.is_empty() => format!("Click here in {app}"),
            _ => "Click here".to_string(),
        };
        steps.push((t, text));
    }
    if steps.is_empty() {
        bail!("there are no clicks in this recording to make steps from");
    }

    std::fs::create_dir_all(folder)?;
    let mut html = String::new();
    let mut markdown = format!("# {title}\n\n");
    for (i, (t, text)) in steps.iter().enumerate() {
        // Just after the press, so the click ring marks the spot.
        let at = (t + 0.12).min(renderer.duration());
        let source = renderer.timeline.to_source(at);
        let frame = renderer.render(at, screen.at(source)?, None);
        let name = format!("step-{:02}.png", i + 1);
        image::save_buffer(folder.join(&name), &frame.data, frame.width, frame.height, image::ColorType::Rgba8)?;
        let safe = escape(text);
        html.push_str(&format!(
            "<section><h2><span>{}</span>{safe}</h2><img src=\"{name}\" alt=\"{safe}\"></section>\n",
            i + 1
        ));
        markdown.push_str(&format!("## {}. {text}\n\n![Step {}]({name})\n\n", i + 1, i + 1));
    }
    let title = escape(title);
    let page = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\">\
         <title>{title}</title><style>body{{font:17px/1.5 system-ui,sans-serif;max-width:900px;margin:48px auto;padding:0 20px;color:#1c1d29}}\
         h2{{font-size:20px;display:flex;gap:12px;align-items:center;margin-top:48px}}\
         span{{flex:none;width:32px;height:32px;border-radius:50%;background:#6d4aff;color:#fff;display:grid;place-items:center;font-size:15px}}\
         img{{width:100%;border-radius:12px}}</style><h1>{title}</h1>\n{html}</html>\n"
    );
    let index = folder.join("index.html");
    std::fs::write(&index, page)?;
    std::fs::write(folder.join("guide.md"), markdown)?;
    Ok(index)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
