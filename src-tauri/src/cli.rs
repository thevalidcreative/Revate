//! Using recordings without a window, for scripts and assistants.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use anyhow::{bail, Context, Result};

use crate::commands::editor::display_name;
use crate::edit::Edit;
use crate::export::{export, screen_file, ExportSettings, Format, Quality};
use crate::utils::ffprobe::probe;

/// Must match `identifier` in tauri.conf.json, which names the data folder.
const IDENTIFIER: &str = "com.revate.desktop";

const HELP: &str = "\
Revate

  revate                         Open the app
  revate record                  Start recording, or stop and open the editor
  revate screenshot              Take a screenshot
  revate pause | mark | draw     Pause or resume, mark this moment, or draw
                                 These work with the app already open, so a
                                 desktop shortcut can run them
  revate list                    List recordings as JSON, newest first
  revate export <recording>      Save a video using the edit made in the app
      --output <file>            Default: <name>.<format> in this folder
      --format mp4|gif|webm|mov  Default: from --output, else mp4
      --size <pixels>|source     Shorter side. Default: 1080 (GIF: 540)
      --fps <number>             Default: 60 (GIF: 15)
      --quality small|balanced|best
      --aspect 16:9|9:16|1:1|4:5|4:3|21:9
                                 Reshape and follow the cursor
  revate guide <recording>       Save a step-by-step guide
      --output <folder>
  revate demo <recording>        Save a page people click through themselves
      --output <folder>
  revate translate <recording>   Make a copy in another language
      --to <language>            en, es, fr, de, pt, it, nl, sv, da, cs, ro, ru
                                 or id
      --from <language>          Default: found out from the text
      --voice woman1..5|man1..5|none
                                 Default: woman1. `none` only translates what is
                                 written
  revate import <file>           Make a recording from a video or picture
  revate mcp                     Let an AI assistant on this computer edit and
                                 export recordings (Model Context Protocol)

<recording> is an ID from `revate list`, `latest`, or a project folder.
Existing files are not replaced.";

/// Handle a command. `None` means there was none and the app should open.
pub fn run(args: Vec<String>) -> Option<i32> {
    let command = args.first()?.clone();
    if !["list", "export", "guide", "demo", "translate", "import", "mcp", "help", "--help", "-h", "--version"].contains(&command.as_str()) {
        // Systems pass arguments of their own when opening an app.
        return None;
    }
    attach_console();
    let result = match command.as_str() {
        "list" => list(),
        "export" => export_command(&args[1..]),
        "guide" => page_command(&args[1..], "guide", crate::guide::write),
        "demo" => page_command(&args[1..], "demo", crate::guide::write_demo),
        "translate" => translate_command(&args[1..]),
        "import" => import_command(&args[1..]),
        "mcp" => crate::mcp::serve(),
        "--version" => {
            println!("revate {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => {
            println!("{HELP}");
            Ok(())
        }
    };
    Some(match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("revate: {error:#}");
            1
        }
    })
}

/// Windows apps start without a console, so borrow the caller's.
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// Where Revate keeps everything.
pub fn folder() -> Result<PathBuf> {
    Ok(dirs::data_dir().context("no data folder on this system")?.join(IDENTIFIER))
}

fn root() -> Result<PathBuf> {
    Ok(folder()?.join("projects"))
}

/// Where downloaded models are kept, shared with the app.
pub fn models() -> Result<PathBuf> {
    Ok(folder()?.join("models"))
}

fn new_folder() -> Result<PathBuf> {
    let stamp = chrono::Utc::now().timestamp_millis();
    let dir = root()?.join(format!("rec-{}-{:03}", stamp / 1000, stamp % 1000));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Make a translated copy of a recording. Returns its ID.
pub fn translate(dir: &Path, wish: &crate::dub::Wish) -> Result<String> {
    let out = new_folder()?;
    if let Err(error) = crate::dub::translate(dir, &out, &models()?, wish, &AtomicBool::new(false), |_| {}, |_| {}) {
        std::fs::remove_dir_all(&out).ok();
        return Err(error);
    }
    Ok(id_of(&out))
}

fn translate_command(args: &[String]) -> Result<()> {
    let (name, option) = parse(args, &["--to", "--from", "--voice"])?;
    let wish = crate::dub::Wish {
        to: option("--to").context("which language? For example `--to es`")?.into(),
        from: option("--from").map(String::from),
        voice: Some(option("--voice").unwrap_or("woman1")).filter(|voice| *voice != "none").map(String::from),
    };
    println!("{}", translate(&find(name)?, &wish)?);
    Ok(())
}

/// Make a recording from a file. Returns its ID.
pub fn import(file: &Path) -> Result<String> {
    let dir = new_folder()?;
    if let Err(error) = crate::import::import(&dir, file, &AtomicBool::new(false), |_| {}) {
        std::fs::remove_dir_all(&dir).ok();
        return Err(error);
    }
    Ok(id_of(&dir))
}

fn import_command(args: &[String]) -> Result<()> {
    let [file] = args else { bail!("which file? `revate import <file>`") };
    println!("{}", import(Path::new(file))?);
    Ok(())
}

/// Finished recordings, newest first. IDs start with the time they were made.
fn projects() -> Result<Vec<PathBuf>> {
    let root = root()?;
    let mut found: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|dir| screen_file(dir).is_ok())
        .collect();
    found.sort();
    found.reverse();
    Ok(found)
}

pub fn id_of(dir: &Path) -> String {
    dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn find(name: &str) -> Result<PathBuf> {
    let folder = PathBuf::from(name);
    if folder.is_dir() && screen_file(&folder).is_ok() {
        return Ok(folder);
    }
    let all = projects()?;
    match name {
        "latest" => all.into_iter().next().context("there are no recordings yet"),
        id => all
            .into_iter()
            .find(|dir| id_of(dir) == id)
            .with_context(|| format!("there is no recording called {id}; try `revate list`")),
    }
}

fn list() -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&recordings()?)?);
    Ok(())
}

/// What there is to work with.
pub fn recordings() -> Result<Vec<serde_json::Value>> {
    Ok(projects()?
        .iter()
        .filter_map(|dir| {
            let info = probe(&screen_file(dir).ok()?).ok()?;
            let id = id_of(dir);
            Some(serde_json::json!({
                "id": id,
                "name": display_name(&Edit::load(dir), &id),
                "seconds": info.duration_ms as f64 / 1000.0,
                "width": info.width,
                "height": info.height,
            }))
        })
        .collect())
}

/// The recording and its `--name value` options.
fn parse<'a>(args: &'a [String], allowed: &[&str]) -> Result<(&'a str, impl Fn(&str) -> Option<&'a str>)> {
    let (name, rest) = args.split_first().context("which recording? Use an ID from `revate list`, or `latest`")?;
    for pair in rest.chunks(2) {
        if !allowed.contains(&pair[0].as_str()) {
            bail!("unknown option {}; see `revate help`", pair[0]);
        }
        if pair.len() < 2 {
            bail!("{} needs a value", pair[0]);
        }
    }
    let get = move |key: &str| rest.chunks(2).find(|pair| pair[0] == key).map(|pair| pair[1].as_str());
    Ok((name, get))
}

fn export_command(args: &[String]) -> Result<()> {
    println!("{}", export_file(args)?.display());
    Ok(())
}

/// `revate export`, returning where the video went.
pub fn export_file(args: &[String]) -> Result<PathBuf> {
    let (name, option) =
        parse(args, &["--output", "--format", "--size", "--fps", "--quality", "--aspect"])?;
    let dir = find(name)?;
    let mut edit = Edit::load(&dir);
    let output = option("--output").map(PathBuf::from);
    let extension = output.as_ref().and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_lowercase());
    let format = match option("--format").or(extension.as_deref()).unwrap_or("mp4") {
        "mp4" => Format::Mp4,
        "gif" => Format::Gif,
        "webm" => Format::Webm,
        "mov" => Format::Mov,
        other => bail!("{other} is not a format Revate can write"),
    };
    let gif = format == Format::Gif;
    let settings = ExportSettings {
        format,
        resolution: match option("--size") {
            None => Some(if gif { 540 } else { 1080 }),
            Some("source") => None,
            Some(size) => Some(size.parse().ok().filter(|s| (64..=4320).contains(s)).context("--size is a number of pixels from 64 to 4320, or `source`")?),
        },
        fps: match option("--fps") {
            None => if gif { 15 } else { 60 },
            Some(fps) => fps.parse().ok().filter(|f| (1..=120).contains(f)).context("--fps is a number from 1 to 120")?,
        },
        quality: match option("--quality").unwrap_or("balanced") {
            "small" => Quality::Small,
            "balanced" => Quality::Balanced,
            "best" => Quality::Best,
            other => bail!("{other} is not a quality; use small, balanced or best"),
        },
    };
    if let Some(aspect) = option("--aspect") {
        if !["16:9", "9:16", "1:1", "4:5", "4:3", "21:9"].contains(&aspect) {
            bail!("{aspect} is not a shape Revate knows; see `revate help`");
        }
        edit.frame.aspect = aspect.into();
        edit.frame.fill = true;
    }
    let output = output.unwrap_or_else(|| {
        let name = crate::commands::export::safe_name(&display_name(&edit, &id_of(&dir)));
        PathBuf::from(format!("{name}.{}", format.extension()))
    });
    if output.exists() {
        bail!("{} already exists", output.display());
    }
    let mut shown = 0;
    export(&dir, &edit, &settings, &output, &AtomicBool::new(false), |value| {
        let tenth = (value * 10.0) as u32;
        if tenth > shown {
            shown = tenth;
            eprintln!("{}%", tenth * 10);
        }
    })?;
    Ok(output)
}

type WritePage = fn(&Path, &Edit, &str, &Path) -> Result<PathBuf>;

fn page_command(args: &[String], kind: &str, write: WritePage) -> Result<()> {
    let (name, option) = parse(args, &["--output"])?;
    let dir = find(name)?;
    let edit = Edit::load(&dir);
    let title = display_name(&edit, &id_of(&dir));
    let folder = option("--output")
        .map(PathBuf::from)
        .unwrap_or_else(|| format!("{} {kind}", crate::commands::export::safe_name(&title)).into());
    if folder.exists() {
        bail!("{} already exists", folder.display());
    }
    println!("{}", write(&dir, &edit, &title, &folder)?.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(String::from).collect()
    }

    #[test]
    fn options_are_checked() {
        let args = words("latest --size 720 --format gif");
        let (name, option) = parse(&args, &["--size", "--format"]).unwrap();
        assert_eq!((name, option("--size"), option("--format"), option("--fps")), ("latest", Some("720"), Some("gif"), None));
        assert!(parse(&words("latest --speed 2"), &["--size"]).is_err());
        assert!(parse(&words("latest --size"), &["--size"]).is_err());
        assert!(parse(&[], &[]).is_err());
    }

    #[test]
    fn unknown_words_open_the_app() {
        assert_eq!(run(vec![]), None);
        assert_eq!(run(words("-psn_0_12345")), None);
    }

    #[test]
    fn the_data_folder_matches_the_app() {
        let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["identifier"], IDENTIFIER);
    }
}
