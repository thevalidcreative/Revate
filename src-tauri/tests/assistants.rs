//! Real models on real input. Set `REVATE_MODELS` to a folder holding them.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use revate_lib::ai::{secrets, speech, SPEECH_BALANCED, TEXT_FINDER, TEXT_READER};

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
