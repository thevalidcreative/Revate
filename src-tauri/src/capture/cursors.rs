//! Recognising the pointer images a Wayland desktop sends.
//!
//! Wayland gives the picture of the pointer but not its name. The pictures come
//! from cursor themes on this computer, so looking them up there gives the name
//! back. Only the outline is compared, which works for any pixel order.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use pipewire::spa::sys::{spa_meta_bitmap, spa_meta_cursor};

use crate::input::shape::from_x11_name;

type Key = (u32, u32, u64);

#[derive(Default)]
pub struct Shapes(Option<HashMap<Key, &'static str>>);

fn key(width: u32, height: u32, alpha: impl Iterator<Item = u8>) -> Key {
    let mut hasher = DefaultHasher::new();
    alpha.for_each(|a| a.hash(&mut hasher));
    (width, height, hasher.finish())
}

impl Shapes {
    /// The shape in `cursor`, if it carries a new picture.
    ///
    /// # Safety
    /// `cursor` must lie in a metadata block of `room` bytes.
    pub unsafe fn read(&mut self, cursor: &spa_meta_cursor, room: usize) -> Option<&'static str> {
        let start = cursor.bitmap_offset as usize;
        if start < size_of::<spa_meta_cursor>() || start + size_of::<spa_meta_bitmap>() > room {
            return None;
        }
        let bitmap = (cursor as *const spa_meta_cursor as *const u8).add(start) as *const spa_meta_bitmap;
        let (width, height) = ((*bitmap).size.width, (*bitmap).size.height);
        let stride = (*bitmap).stride.max(0) as usize;
        let pixels = start + (*bitmap).offset as usize;
        let (w, h) = (width as usize, height as usize);
        if (*bitmap).offset == 0 || w == 0 || h == 0 || stride < w * 4 || pixels + stride * h > room {
            return None;
        }
        let pixels = std::slice::from_raw_parts((cursor as *const spa_meta_cursor as *const u8).add(pixels), stride * h);
        let alpha = pixels.chunks_exact(stride).flat_map(|row| row[..w * 4].iter().skip(3).step_by(4).copied());
        let known = self.0.get_or_insert_with(installed);
        Some(known.get(&key(width, height, alpha)).copied().unwrap_or("arrow"))
    }
}

/// The outlines of the themes most likely in use.
fn installed() -> HashMap<Key, &'static str> {
    let mut themes: Vec<String> = std::env::var("XCURSOR_THEME").into_iter().collect();
    if let Ok(out) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "cursor-theme"])
        .output()
    {
        themes.push(String::from_utf8_lossy(&out.stdout).trim().trim_matches('\'').to_string());
    }
    themes.extend(["default", "Adwaita", "Yaru", "breeze_cursors", "Breeze"].map(String::from));
    let home = dirs::home_dir().unwrap_or_default();
    let places = [home.join(".local/share/icons"), home.join(".icons"), PathBuf::from("/usr/share/icons")];
    let mut out = HashMap::new();
    let mut seen = Vec::new();
    for theme in themes.iter().filter(|t| !t.is_empty() && !t.contains('/')) {
        let folders = places.iter().map(|p| p.join(theme).join("cursors"));
        let Some(folder) = folders.into_iter().find(|f| f.is_dir()) else { continue };
        if !seen.contains(&folder) {
            add_theme(&folder, &mut out);
            seen.push(folder);
        }
    }
    out
}

fn add_theme(folder: &Path, out: &mut HashMap<Key, &'static str>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let shape = from_x11_name(&entry.file_name().to_string_lossy());
        if shape == "arrow" {
            continue;
        }
        let Ok(file) = std::fs::read(entry.path()) else { continue };
        for (width, height, pixels) in images(&file) {
            let alpha = pixels.iter().skip(3).step_by(4).copied();
            out.entry(key(width, height, alpha)).or_insert(shape);
        }
    }
}

/// The images of an Xcursor file: width, height and pixels.
fn images(file: &[u8]) -> Vec<(u32, u32, &[u8])> {
    const IMAGE: u32 = 0xfffd_0002;
    let number = |at: usize| file.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut out = Vec::new();
    if !file.starts_with(b"Xcur") {
        return out;
    }
    let (Some(header), Some(count)) = (number(4), number(12)) else { return out };
    for i in 0..count.min(1000) as usize {
        let entry = header as usize + i * 12;
        let (Some(IMAGE), Some(at)) = (number(entry), number(entry + 8)) else { continue };
        let at = at as usize;
        let (Some(size), Some(w), Some(h)) = (number(at), number(at + 16), number(at + 20)) else { continue };
        if w == 0 || h == 0 || w > 1024 || h > 1024 {
            continue;
        }
        let from = at + size as usize;
        if let Some(pixels) = file.get(from..from + (w * h * 4) as usize) {
            out.push((w, h, pixels));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_file_gives_its_images() {
        let mut file = b"Xcur".to_vec();
        let mut add = |numbers: &[u32]| numbers.iter().for_each(|n| file.extend(n.to_le_bytes()));
        add(&[16, 0x10000, 1]);
        add(&[0xfffd_0002, 24, 28]);
        add(&[36, 0xfffd_0002, 24, 1, 2, 1, 0, 0, 0]);
        add(&[0xff00_0000, 0x8011_2233]);
        let found = images(&file);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].0, found[0].1, found[0].2[7]), (2, 1, 0x80));
        assert!(images(&file[..60]).is_empty());
        assert!(images(b"nothing").is_empty());
    }
}
