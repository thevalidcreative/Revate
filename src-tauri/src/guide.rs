//! Pages made from the clicks in a recording: a written guide, and a demo the
//! viewer clicks through.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use crate::edit::Edit;
use crate::export::screen_file;
use crate::media::FrameSource;
use crate::render::Renderer;
use crate::trail::Trail;

/// A step of either page: when it happens, in seconds of finished video.
struct Step {
    t: f64,
    text: String,
    /// Where the click was, as fractions of the recorded frame.
    at: (f64, f64),
}

fn steps(edit: &Edit, trail: &Trail, renderer: &Renderer, duration: f64) -> Result<Vec<Step>> {
    let mut steps: Vec<Step> = Vec::new();
    for click in &trail.clicks {
        let Some(t) = renderer.timeline.to_output(click.t) else { continue };
        // A double click is one step, and the last click stops the recording.
        if steps.last().is_some_and(|last| t - last.t < 0.6) || click.t > duration - 0.7 {
            continue;
        }
        let spoken = edit.captions.cues.iter().find(|c| click.t >= c.start - 0.5 && click.t < c.end + 0.5);
        let window = trail.focus.iter().rev().find(|(at, _, _)| *at <= click.t);
        let text = match (spoken, window) {
            (Some(cue), _) => cue.text.clone(),
            (None, Some((_, app, _))) if !app.is_empty() => format!("Click here in {app}"),
            _ => "Click here".to_string(),
        };
        steps.push(Step { t, text, at: (click.x, click.y) });
    }
    if steps.is_empty() {
        bail!("there are no clicks in this recording to make steps from");
    }
    Ok(steps)
}

/// Stills read best plain: no webcam, no moving captions, no blur.
fn plain(edit: &Edit) -> Edit {
    let mut edit = edit.clone();
    edit.camera.visible = false;
    edit.scenes.clear();
    for clip in &mut edit.clips {
        clip.transition = "cut".into();
    }
    edit.captions.visible = false;
    edit.cursor.hide_idle = false;
    edit.cursor.motion_blur = 0.0;
    edit.zoom.motion_blur = 0.0;
    edit
}

/// Write `<folder>/index.html`, `guide.md` and one picture per click. Pictures
/// come from the finished video, so hidden regions stay hidden.
pub fn write(dir: &Path, edit: &Edit, title: &str, folder: &Path) -> Result<PathBuf> {
    let mut screen = FrameSource::open(&screen_file(dir)?, None, 60.0)?;
    let trail = Trail::load(dir);
    let edit = plain(edit);
    let size = (screen.info.width, screen.info.height);
    let duration = screen.duration();
    let mut renderer = Renderer::new(dir, edit.clone(), trail.clone(), size, duration, Some(900), 60.0);

    let steps = steps(&edit, &trail, &renderer, duration)?;
    std::fs::create_dir_all(folder)?;
    let mut html = String::new();
    let mut markdown = format!("# {title}\n\n");
    for (i, Step { t, text, .. }) in steps.iter().enumerate() {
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

/// Write `<folder>/index.html`: the screen before each click, with the spot to
/// click marked. The viewer moves on by clicking it.
pub fn write_demo(dir: &Path, edit: &Edit, title: &str, folder: &Path) -> Result<PathBuf> {
    let mut screen = FrameSource::open(&screen_file(dir)?, None, 60.0)?;
    let trail = Trail::load(dir);
    let mut edit = plain(edit);
    // The viewer's own pointer takes over, on a picture that stays put.
    edit.zoom.enabled = false;
    edit.cursor.visible = false;
    edit.cursor.click_effect = "none".into();
    edit.show_keys = false;
    let size = (screen.info.width, screen.info.height);
    let duration = screen.duration();
    let mut renderer = Renderer::new(dir, edit.clone(), trail.clone(), size, duration, Some(1080), 60.0);
    let steps = steps(&edit, &trail, &renderer, duration)?;

    std::fs::create_dir_all(folder)?;
    let mut shown = Vec::new();
    let end = renderer.duration();
    let moments = steps.iter().map(|s| (s.t - 0.05).max(0.0)).chain([end]);
    for (i, at) in moments.enumerate() {
        let source = renderer.timeline.to_source(at);
        let frame = renderer.render(at, screen.at(source)?, None);
        let name = format!("screen-{:02}.png", i + 1);
        image::save_buffer(folder.join(&name), &frame.data, frame.width, frame.height, image::ColorType::Rgba8)?;
        let mut item = serde_json::json!({ "image": name });
        if let Some(step) = steps.get(i) {
            let (x, y) = renderer.layout.place(step.at.0, step.at.1);
            item["text"] = step.text.clone().into();
            item["x"] = (x / frame.width as f64).into();
            item["y"] = (y / frame.height as f64).into();
        }
        shown.push(item);
    }
    // `<` would let a caption close the script element.
    let data = serde_json::to_string(&shown)?.replace('<', "\\u003c");
    let page = include_str!("../assets/demo.html").replace("{{title}}", &escape(title)).replace("{{screens}}", &data);
    let index = folder.join("index.html");
    std::fs::write(&index, page)?;
    Ok(index)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
