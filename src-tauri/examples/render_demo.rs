//! Render a project folder from the command line:
//! `cargo run --release --example render_demo -- <project> <output> [resolution] [fps]`
//! An output ending in `.png` with a time in place of the resolution saves one frame.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use revate_lib::edit::Edit;
use revate_lib::export::{export, screen_file, ExportSettings, Format, Quality};
use revate_lib::media::FrameSource;
use revate_lib::render::Renderer;
use revate_lib::trail::Trail;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, output) = (Path::new(&args[0]), Path::new(&args[1]));
    let edit = Edit::load(dir);
    let started = Instant::now();
    if output.extension().is_some_and(|e| e == "png") {
        let t: f64 = args[2].parse()?;
        let mut screen = FrameSource::open(&screen_file(dir)?, None, 60.0)?;
        let camera = dir.join("camera.mp4");
        let mut camera = camera.exists().then(|| FrameSource::open(&camera, None, 30.0)).transpose()?;
        let size = (screen.info.width, screen.info.height);
        let length = screen.duration();
        let mut renderer = Renderer::new(dir, edit, Trail::load(dir), size, length, Some(1080), 60.0);
        let at = renderer.timeline.to_source(t);
        let camera = camera.as_mut().map(|c| c.at(at)).transpose()?;
        let frame = renderer.render(t, screen.at(at)?, camera);
        image::save_buffer(output, &frame.data, frame.width, frame.height, image::ColorType::Rgba8)?;
    } else {
        let settings = ExportSettings {
            format: if output.extension().is_some_and(|e| e == "gif") { Format::Gif } else { Format::Mp4 },
            resolution: args.get(2).and_then(|r| r.parse().ok()),
            fps: args.get(3).and_then(|f| f.parse().ok()).unwrap_or(60),
            quality: Quality::Balanced,
        };
        export(dir, &edit, &settings, output, &AtomicBool::new(false), |_| {})?;
    }
    println!("{:.2} s", started.elapsed().as_secs_f64());
    Ok(())
}
