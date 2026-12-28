//! One tall picture of a page that is scrolled through in a recording.
//!
//! Each frame is compared with the one before to see how far the page moved,
//! then its rows are laid down where they belong on the page. Whatever stays
//! put above and below, such as a toolbar, is kept once.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Result};

use crate::edit::Edit;
use crate::media::FrameSource;
use crate::render::image::Image;
use crate::timeline::Timeline;

const FPS: f64 = 15.0;
/// Columns are compared in groups this wide.
const CELL: usize = 8;
/// A difference in brightness that video compression does not cause.
const CHANGED: u8 = 14;
/// Tall enough for any page, small enough for picture viewers.
const TALLEST: usize = 30_000;
/// Rows compared to find how far the page moved.
const SAMPLES: usize = 220;
const WHOLE: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

/// Brightness, with columns averaged in groups.
struct Grid {
    width: usize,
    height: usize,
    cells: Vec<u8>,
}

impl Grid {
    fn new(image: &Image) -> Self {
        let width = image.width as usize / CELL;
        let mut cells = Vec::with_capacity(width * image.height as usize);
        for row in image.data.chunks_exact(image.stride()) {
            for cell in row.chunks_exact(CELL * 4).take(width) {
                let sum: u32 = cell.chunks_exact(4).map(|p| p[0] as u32 + 2 * p[1] as u32 + p[2] as u32).sum();
                cells.push((sum / (4 * CELL as u32)) as u8);
            }
        }
        Self { width, height: image.height as usize, cells }
    }

    fn row(&self, y: usize) -> &[u8] {
        &self.cells[y * self.width..(y + 1) * self.width]
    }

    fn differs(&self, other: &Grid) -> bool {
        let changed = self.cells.iter().zip(&other.cells).filter(|(a, b)| a.abs_diff(**b) > CHANGED).count();
        changed > self.cells.len() / 200
    }
}

/// The part of the picture that scrolls. Columns count cells.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    top: usize,
    bottom: usize,
    left: usize,
    right: usize,
}

/// Adds up where the picture changes.
struct Changes {
    times: usize,
    rows: Vec<usize>,
    columns: Vec<usize>,
}

impl Changes {
    fn add(&mut self, a: &Grid, b: &Grid) {
        let mut columns = vec![0; a.width];
        for y in 0..a.height {
            let mut any = false;
            for (x, (p, q)) in a.row(y).iter().zip(b.row(y)).enumerate() {
                if p.abs_diff(*q) > CHANGED {
                    columns[x] += 1;
                    any = true;
                }
            }
            self.rows[y] += usize::from(any);
        }
        for (total, count) in self.columns.iter_mut().zip(columns) {
            *total += usize::from(count > 2);
        }
        self.times += 1;
    }

    /// Whatever changes in a good part of all changes is what scrolls; a clock
    /// or a blinking cursor is not.
    fn area(&self, sample: &Grid) -> Option<Area> {
        let often = (self.times / 4).max(1);
        let range = |counts: &[usize]| {
            let first = counts.iter().position(|c| *c >= often)?;
            Some((first, counts.iter().rposition(|c| *c >= often)? + 1))
        };
        let ((top, bottom), (left, right)) = (range(&self.rows)?, range(&self.columns)?);
        if bottom - top < sample.height / 5 || right - left < 4 {
            return None;
        }
        // Empty margins belong to the page; a sidebar with something in it does not.
        let empty = |x: &usize| {
            let column = (top..bottom).map(|y| sample.row(y)[*x]);
            let (low, high) = column.fold((255, 0), |(low, high), v| (low.min(v), high.max(v)));
            high - low < CHANGED
        };
        // Another shade is another part of the window, even when nothing is on it.
        let shade = |x: usize| (top..bottom).map(|y| sample.row(y)[x] as i64).sum::<i64>() / (bottom - top) as i64;
        let margin = |columns: &mut dyn Iterator<Item = usize>| {
            let mut last = None;
            columns
                .take_while(empty)
                .take_while(|x| last.replace(shade(*x)).is_none_or(|before| before.abs_diff(shade(*x)) <= 3))
                .count()
        };
        let left = left - margin(&mut (0..left).rev());
        let right = right + margin(&mut (right..sample.width));
        Some(Area { top, bottom, left, right })
    }
}

/// How many rows the page moved up between two frames, if they show the same
/// page at all.
fn moved(before: &Grid, after: &Grid, area: Area) -> Option<i64> {
    let part = |grid: &'_ Grid, y: usize| -> Vec<u8> { grid.row(y)[area.left..area.right].to_vec() };
    let height = area.bottom - area.top;
    // Rows with something on them; empty ones match anywhere.
    let busy: Vec<usize> = (area.top + 1..area.bottom)
        .filter(|y| {
            let (row, above) = (part(after, *y), part(after, y - 1));
            let (low, high) = row.iter().fold((255, 0), |(l, h), v| (v.min(&l).to_owned(), v.max(&h).to_owned()));
            high - low > CHANGED || row.iter().zip(&above).any(|(a, b)| a.abs_diff(*b) > CHANGED)
        })
        .collect();
    let step = (busy.len() / SAMPLES).max(1);
    let rows: Vec<(usize, Vec<u8>)> = busy.iter().step_by(step).map(|y| (*y, part(after, *y))).collect();
    let same = |a: &[u8], b: &[u8]| {
        let off = a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > CHANGED).count();
        off * 12 <= a.len()
    };
    // Enough lines that they cannot be alike by chance.
    let least = (rows.len() as i64 / 10).max(14);
    let limit = height as i64 - 8;
    let mut best: Option<(i64, i64)> = None;
    for distance in 0..limit {
        for shift in if distance == 0 { vec![0] } else { vec![distance, -distance] } {
            let (mut hits, mut misses) = (0i64, 0i64);
            for (y, row) in &rows {
                let from = *y as i64 + shift;
                if from < area.top as i64 || from >= area.bottom as i64 {
                    continue;
                }
                if same(row, &before.row(from as usize)[area.left..area.right]) {
                    hits += 1;
                } else {
                    misses += 1;
                    if misses > rows.len() as i64 / 3 {
                        break;
                    }
                }
            }
            let score = hits - 2 * misses;
            if hits >= least && hits >= 3 * misses && best.is_none_or(|(most, _)| score > most) {
                best = Some((score, shift));
            }
        }
    }
    best.map(|(_, shift)| shift)
}

fn crop(image: &Image, crop: [f64; 4]) -> Image {
    let (w, h) = (image.width as f64, image.height as f64);
    let (x, y) = ((crop[0] * w) as usize, (crop[1] * h) as usize);
    let width = ((crop[2] * w) as usize).clamp(1, image.width as usize - x);
    let height = ((crop[3] * h) as usize).clamp(1, image.height as usize - y);
    let rows = image.data.chunks_exact(image.stride()).skip(y).take(height);
    let data = rows.flat_map(|row| &row[x * 4..(x + width) * 4]).copied().collect();
    Image { width: width as u32, height: height as u32, data }
}

/// The recorded picture as the edit crops it at `t`. What the edit hides stays
/// hidden, painted over completely.
pub fn visible(image: &Image, edit: &Edit, t: f64) -> Image {
    let mut image = image.clone();
    cover(&mut image, edit, t);
    crop(&image, edit.frame.crop.unwrap_or(WHOLE))
}

fn cover(image: &mut Image, edit: &Edit, t: f64) {
    let (w, h) = (image.width as f64, image.height as f64);
    let hiding = |kind: &str| matches!(kind, "hide" | "blur" | "pixelate");
    for o in edit.overlays.iter().filter(|o| hiding(&o.kind) && t >= o.start && t <= o.end) {
        let span = |at: f64, size: f64, all: f64| {
            let (a, b) = (at.min(at + size) * all, at.max(at + size) * all);
            (a.floor().clamp(0.0, all) as usize, b.ceil().clamp(0.0, all) as usize)
        };
        let ((x0, x1), (y0, y1)) = (span(o.x, o.width, w), span(o.y, o.height, h));
        let stride = image.stride();
        for y in y0..y1 {
            for pixel in image.data[y * stride + x0 * 4..y * stride + x1 * 4].chunks_exact_mut(4) {
                pixel.copy_from_slice(&[24, 24, 27, 255]);
            }
        }
    }
}

/// The page as one picture. `progress` receives 0–1.
pub fn stitch(video: &Path, edit: &Edit, cancel: &AtomicBool, mut progress: impl FnMut(f64)) -> Result<Image> {
    let mut frames = FrameSource::open(video, None, FPS)?;
    let edit = edit.clone().sanitized(frames.duration());
    let timeline = Timeline::new(&edit.clips);
    let times: Vec<f64> =
        (0..(timeline.duration() * FPS).ceil() as usize).map(|i| timeline.to_source(i as f64 / FPS)).collect();
    let part = edit.frame.crop.unwrap_or(WHOLE);
    let mut each = |from: f64, work: &mut dyn FnMut(f64, &Image, Grid) -> bool| -> Result<()> {
        for (i, t) in times.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let image = frames.at(*t)?;
            // Compared without covers, which stay in place while the page moves.
            let grid = Grid::new(&crop(image, part));
            if !work(*t, image, grid) {
                break;
            }
            progress(from + 0.5 * (i + 1) as f64 / times.len() as f64);
        }
        Ok(())
    };

    let mut last: Option<Grid> = None;
    let mut changes: Option<Changes> = None;
    each(0.0, &mut |_, _, grid| {
        let changes = changes.get_or_insert_with(|| Changes {
            times: 0,
            rows: vec![0; grid.height],
            columns: vec![0; grid.width],
        });
        match &last {
            Some(before) if !before.differs(&grid) => {}
            Some(before) => {
                changes.add(before, &grid);
                last = Some(grid);
            }
            None => last = Some(grid),
        }
        true
    })?;
    const NOTHING: &str = "no scrolling was found; scroll slowly through one page while recording";
    let area = changes.zip(last.as_ref()).and_then(|(changes, last)| changes.area(last));
    let Some(area) = area else { bail!(NOTHING) };

    // Each row of the page: how far from the middle it was when copied, and its pixels.
    let mut page: BTreeMap<i64, (usize, Vec<u8>)> = BTreeMap::new();
    let mut last: Option<Grid> = None;
    let mut at = 0i64;
    let mut above: Vec<u8> = Vec::new();
    let mut below: Vec<u8> = Vec::new();
    let mut wide = 0;
    each(0.5, &mut |t, whole, grid| {
        if let Some(before) = &last {
            if !before.differs(&grid) {
                return true;
            }
            // Something else on screen for a moment, or a blur: wait for the page.
            let Some(shift) = moved(before, &grid, area) else { return true };
            at += shift;
        }
        let image = visible(whole, &edit, t);
        // The last cell may leave a few columns over.
        let end = if area.right == grid.width { image.width as usize } else { area.right * CELL };
        wide = end - area.left * CELL;
        let row = |y: usize| &image.data[y * image.stride() + area.left * CELL * 4..y * image.stride() + end * 4];
        if last.is_none() {
            above = (0..area.top).flat_map(row).copied().collect();
        }
        below = (area.bottom..image.height as usize).flat_map(row).copied().collect();
        let middle = (area.top + area.bottom) / 2;
        for y in area.top..area.bottom {
            // The middle of the screen is free of floating buttons, and by the
            // time a row gets there its pictures have loaded.
            let off = y.abs_diff(middle);
            let slot = page.entry(at + (y - area.top) as i64).or_insert((usize::MAX, Vec::new()));
            if off.saturating_add(middle / 12) < slot.0 {
                *slot = (off, row(y).to_vec());
            }
        }
        last = Some(grid);
        page.len() < TALLEST
    })?;
    if page.len() < area.bottom - area.top + 24 {
        bail!(NOTHING);
    }
    let mut data = above;
    page.into_values().for_each(|(_, row)| data.extend(row));
    data.extend(below);
    Ok(Image { width: wide as u32, height: (data.len() / 4 / wide) as u32, data })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Overlay;
    use crate::utils::ffmpeg::ffmpeg;
    use std::io::Write;
    use std::process::Stdio;

    const W: usize = 640;
    const H: usize = 400;
    const HEADER: usize = 48;
    const SIDEBAR: usize = 120;

    /// Lines of made-up words, each different, on a page with margins.
    fn page_pixel(x: usize, y: usize) -> u8 {
        let (line, inside) = (y / 22, y % 22);
        let word = ((x / 9 + 1) * (line + 7) * 7919 ^ (line * line * 31)) % 97;
        let end = 420 + line * 37 % 60;
        if (5..15).contains(&inside) && x > 20 && x < end && word > 30 { 40 + (word % 50) as u8 } else { 250 }
    }

    /// A page scrolled to `at(frame)`, under a toolbar and beside a sidebar.
    fn film(path: &Path, frames: usize, at: impl Fn(usize) -> usize) {
        let mut child = ffmpeg()
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "gray"])
            .args(["-s", &format!("{W}x{H}"), "-r", "30", "-i", "pipe:0", "-c:v", "libx264", "-crf", "20"])
            .args(["-preset", "ultrafast", "-pix_fmt", "yuv420p"])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        for i in 0..frames {
            let top = at(i);
            let frame: Vec<u8> = (0..W * H)
                .map(|p| (p % W, p / W))
                .map(|(x, y)| match (x, y) {
                    (_, 0..HEADER) => if (10..30).contains(&y) && x % 50 < 30 { 90 } else { 210 },
                    (0..SIDEBAR, _) => if y % 40 < 12 && x > 10 && x < 90 { 60 } else { 230 },
                    _ => page_pixel(x - SIDEBAR, y - HEADER + top),
                })
                .collect();
            pipe.write_all(&frame).unwrap();
        }
        drop(pipe);
        assert!(child.wait().unwrap().success());
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("revate-scroll-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run(video: &Path, edit: &Edit) -> Result<Image> {
        stitch(video, edit, &AtomicBool::new(false), |_| {})
    }

    #[test]
    fn a_scrolled_page_becomes_one_picture() {
        let dir = folder("page");
        let video = dir.join("raw.mp4");
        // Down in uneven jumps, with a rest, and back up a little.
        let stops = [0usize, 0, 60, 173, 330, 330, 560, 790, 900, 1100, 1100, 960, 700];
        film(&video, stops.len() * 6, |i| stops[i / 6]);
        let secret = Overlay { kind: "hide".into(), end: 0.3, x: 0.5, y: 0.5, width: 0.1, height: 0.05, ..Overlay::default() };
        let edit = Edit { overlays: vec![secret], ..Edit::default() };
        let picture = run(&video, &edit).unwrap();
        let (w, h) = (picture.width as usize, picture.height as usize);
        assert!(h.abs_diff(H + 1100) <= 2, "{w}x{h}");
        assert!(w.abs_diff(W - SIDEBAR) <= 8, "the sidebar is left out: {w}x{h}");
        let extra = w - (W - SIDEBAR);
        let wrong = (0..h - HEADER)
            .step_by(3)
            .flat_map(|y| (extra..w - 8).step_by(5).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let got = picture.pixel(x as u32, (y + HEADER) as u32)[1];
                got.abs_diff(page_pixel(x - extra, y)) > 70
            })
            .count();
        let hidden = (0..h).filter(|y| picture.pixel((335 - SIDEBAR + extra) as u32, *y as u32)[1] == 24).count();
        assert!((15..=30).contains(&hidden), "the covered part stays covered: {hidden}");
        assert!(wrong < 700, "{wrong} of {} points are wrong", h / 3 * w / 5);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_still_or_unrelated_recording_is_refused() {
        let dir = folder("still");
        let video = dir.join("raw.mp4");
        film(&video, 20, |_| 0);
        assert!(run(&video, &Edit::default()).unwrap_err().to_string().contains("no scrolling"));
        // Every frame another page.
        film(&video, 40, |i| i / 8 * 50_000);
        assert!(run(&video, &Edit::default()).is_err());
        std::fs::remove_dir_all(dir).ok();
    }
}
