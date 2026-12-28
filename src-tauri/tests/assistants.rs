//! Real models on real input. Set `REVATE_MODELS` to a folder holding them.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use ocrs::TextItem;
use revate_lib::ai::{reader, secrets, speech, voice, SPEECH_BALANCED, TEXT_FINDER, TEXT_READER};
use revate_lib::edit::{Edit, Overlay};
use revate_lib::media::FrameSource;
use revate_lib::render::image::Image;
use revate_lib::scroll::visible;

fn models() -> Option<PathBuf> {
    let folder = std::env::var_os("REVATE_MODELS").map(PathBuf::from);
    if folder.is_none() {
        eprintln!("skipped: REVATE_MODELS is not set");
    }
    folder
}

#[test]
fn speech_becomes_captions() {
    let Some(models) = models() else { return };
    let wav = std::env::temp_dir().join("revate-speech.wav");
    let ok = Command::new("espeak-ng")
        .args(["-s", "140", "-w"])
        .arg(&wav)
        .arg("Welcome to the demo. Click the button to add a new customer.")
        .status()
        .unwrap();
    assert!(ok.success());
    let cancel = Arc::new(AtomicBool::new(false));
    let cues =
        speech::transcribe(&models.join(SPEECH_BALANCED.file), &wav, None, false, cancel, |_| {}).unwrap();
    let text: String = cues.iter().map(|c| c.text.to_lowercase() + " ").collect();
    println!("{cues:?}");
    assert!(text.contains("button") && text.contains("customer"), "{text}");
    assert!(cues.windows(2).all(|w| w[0].end <= w[1].start + 0.01));
}

#[test]
fn a_key_on_screen_is_covered() {
    let Some(models) = models() else { return };
    let Some(project) = std::env::var_os("REVATE_DEMO") else { return };
    let covers = secrets::scan(
        &models.join(TEXT_FINDER.file),
        &models.join(TEXT_READER.file),
        &Path::new(&project).join("raw.mp4"),
        secrets::Wanted { emails: false, ..Default::default() },
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    println!("{covers:?}");
    // The demo page shows its key between 32% and 51% of the width, at 48% of the height.
    let covered = covers.iter().any(|c| {
        c.x < 0.32 && c.x + c.width > 0.512 && c.y < 0.47 && c.y + c.height > 0.5 && c.start == 0.0 && c.end > 9.9
    });
    assert!(covered);
}

#[test]
fn a_voiceover_says_what_was_typed() {
    let Some(models) = models() else { return };
    let dir = std::env::temp_dir().join(format!("revate-voiceover-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let texts = [
        ("Welcome to Revate. Click Save to keep your changes, then open the settings.", "heart"),
        ("It costs $4.99 a month, and over 2,500 teams used it in 2026.", "michael"),
        ("Upload the CSV file to GitHub, and the webhook starts a new Kubernetes job.", "puck"),
        ("I read the record, then I record the screen. Is it live? Yes, they live here.", "bella"),
        ("Zorblatt and Quindle met Mr. Okonkwo at 3:30 near the old lighthouse.", "sarah"),
        ("Drag the blurred screenshot into the dashboard and rename it.", "fenrir"),
    ];
    let requests: Vec<voice::Request> = texts
        .iter()
        .map(|(text, name)| voice::Request { text: text.to_string(), voice: name.to_string(), speed: 1.0 })
        .collect();
    let cancel = Arc::new(AtomicBool::new(false));
    let started = std::time::Instant::now();
    let spoken = voice::narrate(&dir, &models, requests.clone(), &cancel, |_| {}, |_| {}).unwrap();
    let seconds: f64 = spoken.iter().map(|s| s.length).sum();
    println!("{seconds:.1} s of speech in {:.1?}", started.elapsed());
    let heard: Vec<String> = spoken
        .iter()
        .map(|s| {
            let cues =
                speech::transcribe(&models.join(SPEECH_BALANCED.file), &dir.join(&s.file), None, false, cancel.clone(), |_| {})
                    .unwrap();
            cues.iter().map(|c| c.text.to_lowercase() + " ").collect()
        })
        .collect();
    for ((text, _), heard) in texts.iter().zip(&heard) {
        println!("said:  {text}\nheard: {heard}");
    }
    for (line, words) in [
        (0, vec!["welcome", "click save", "changes", "settings"]),
        (1, vec!["month", "2026"]),
        (2, vec!["upload", "github", "job"]),
        (3, vec!["screen", "live"]),
        (4, vec!["lighthouse"]),
        (5, vec!["screenshot", "dashboard", "rename"]),
    ] {
        for word in words {
            assert!(heard[line].contains(word), "{word}: {}", heard[line]);
        }
    }
    // Captions stop when asked to.
    let stopped = Arc::new(AtomicBool::new(true));
    let file = dir.join(&spoken[0].file);
    let result = speech::transcribe(&models.join(SPEECH_BALANCED.file), &file, None, false, stopped, |_| {});
    assert!(result.unwrap_err().to_string().contains("cancelled"));

    // Asking again gives the same files without speaking anew.
    let started = std::time::Instant::now();
    assert_eq!(voice::narrate(&dir, &models, requests, &cancel, |_| {}, |_| {}).unwrap(), spoken);
    assert!(started.elapsed().as_millis() < 200);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn text_in_a_picture_is_read_and_covered_parts_are_not() {
    let Some(models) = models() else { return };
    let Some(project) = std::env::var_os("REVATE_DEMO") else { return };
    let engine = reader::open(&models.join(TEXT_FINDER.file), &models.join(TEXT_READER.file)).unwrap();
    let mut frames = FrameSource::open(&Path::new(&project).join("raw.mp4"), None, 30.0).unwrap();
    let frame = frames.at(1.0).unwrap();
    let read = |edit: &Edit| {
        let lines = reader::lines(&engine, &visible(frame, edit, 1.0)).unwrap();
        lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n")
    };
    let text = read(&Edit::default());
    println!("{text}");
    assert!(text.contains("Customers") && text.contains("live_51"));
    let hide = Overlay { kind: "blur".into(), end: 9.0, y: 0.45, x: 0.2, width: 0.4, height: 0.08, ..Overlay::default() };
    let text = read(&Edit { overlays: vec![hide], ..Edit::default() });
    assert!(text.contains("Customers") && !text.contains("live_51"), "{text}");
}

/// Set `REVATE_PAGE` to a screenshot of a page of text to see it read.
#[test]
fn no_line_of_a_page_is_read_twice() {
    let (Some(models), Some(page)) = (models(), std::env::var_os("REVATE_PAGE")) else { return };
    let engine = reader::open(&models.join(TEXT_FINDER.file), &models.join(TEXT_READER.file)).unwrap();
    let page = image::open(page).unwrap().to_rgba8();
    let page = Image { width: page.width(), height: page.height(), data: page.into_raw() };
    let lines = reader::lines(&engine, &page).unwrap();
    let boxes: Vec<_> = lines.iter().map(|l| l.bounding_rect()).collect();
    for (i, line) in lines.iter().enumerate() {
        println!("{line}");
        for other in &boxes[..i] {
            let this = boxes[i];
            let across = this.right().min(other.right()) - this.left().max(other.left());
            let down = this.bottom().min(other.bottom()) - this.top().max(other.top());
            assert!(across < 4 || down * 2 < this.height().min(other.height()), "{line} is there twice");
        }
    }
}
