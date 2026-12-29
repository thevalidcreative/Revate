//! Finding what a click was on, so zooms can frame a whole button, field or
//! panel rather than a point.
//!
//! This only looks at the picture, so it works for every app. A surface of one
//! colour with an edge around it is a button, a field or a panel; anything else
//! is judged by the text or picture under the pointer.

use std::path::Path;

use anyhow::Result;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::export::screen_file;
use crate::layout::Rect;
use crate::media::FrameSource;
use crate::render::image::Image;
use crate::trail::Trail;

const FILE: &str = "targets.json";
/// Raised whenever results would change, so old ones are made again.
const VERSION: u32 = 1;
/// Longer side of the pictures looked at. Hairline borders must survive.
const LOOK: u32 = 1440;
/// The largest thing worth zooming to, as a fraction of the picture.
pub const LARGEST: f64 = 0.64;
/// How far a colour may stray and still be the same surface.
const SAME: u8 = 6;
/// Side of the squares that text and changes are gathered in.
const CELL: usize = 4;

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    /// One for each click: `[x, y, width, height]` as fractions.
    targets: Vec<Option<[f64; 4]>>,
}

/// The saved results, if they belong to these clicks.
pub fn load(dir: &Path, clicks: usize) -> Option<Vec<Option<Rect>>> {
    let saved: Saved = serde_json::from_slice(&std::fs::read(dir.join(FILE)).ok()?).ok()?;
    let valid = saved.version == VERSION && saved.targets.len() == clicks;
    valid.then(|| saved.targets.iter().map(|t| t.map(|[x, y, w, h]| Rect { x, y, w, h })).collect())
}

/// Look at every click of a recording once and save the results. Returns
/// whether there was anything to do.
pub fn ensure(dir: &Path) -> Result<bool> {
    let clicks = Trail::load(dir).clicks;
    if clicks.is_empty() || load(dir, clicks.len()).is_some() {
        return Ok(false);
    }
    let video = screen_file(dir)?;
    let next = |i: usize| clicks.get(i + 1).map_or(f64::MAX, |c| c.t);
    let jobs: Vec<_> = clicks.iter().enumerate().map(|(i, c)| (*c, next(i))).collect();
    // A few decoders at once, each moving forward through its own part.
    let size = jobs.len().div_ceil(4);
    let parts: Vec<Vec<Option<[f64; 4]>>> = jobs
        .par_chunks(size)
        .map(|part| {
            let mut frames = FrameSource::open(&video, Some(LOOK), 30.0)?;
            part.iter()
                .map(|(click, next)| {
                    // Just before the press, while everything is still there.
                    let before = frames.at((click.t - 0.05).max(0.0))?.clone();
                    let mut found = find(&before, click.x, click.y);
                    let after = (click.up + 0.7).min(next - 0.05);
                    if after > click.up {
                        found = with_opened(found, opened(&before, frames.at(after)?));
                    }
                    Ok(found.map(|r| [r.x, r.y, r.w, r.h]))
                })
                .collect()
        })
        .collect::<Result<_>>()?;
    let saved = Saved { version: VERSION, targets: parts.concat() };
    let temp = dir.join(format!("{FILE}.{}.part", std::process::id()));
    std::fs::write(&temp, serde_json::to_vec(&saved)?)?;
    std::fs::rename(temp, dir.join(FILE))?;
    Ok(true)
}

/// Inclusive pixel bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounds {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl Bounds {
    fn point(x: usize, y: usize) -> Self {
        Self { x0: x, y0: y, x1: x, y1: y }
    }

    fn add(&mut self, x: usize, y: usize) {
        self.x0 = self.x0.min(x);
        self.y0 = self.y0.min(y);
        self.x1 = self.x1.max(x);
        self.y1 = self.y1.max(y);
    }

    fn area(&self) -> usize {
        (self.x1 - self.x0 + 1) * (self.y1 - self.y0 + 1)
    }

    /// As fractions of the picture.
    fn rect(&self, image: &Image) -> Rect {
        let (w, h) = (image.width as f64, image.height as f64);
        Rect {
            x: self.x0 as f64 / w,
            y: self.y0 as f64 / h,
            w: (self.x1 - self.x0 + 1) as f64 / w,
            h: (self.y1 - self.y0 + 1) as f64 / h,
        }
    }
}

fn fits(rect: &Rect) -> bool {
    rect.w <= LARGEST && rect.h <= LARGEST
}

pub fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect { x, y, w: a.right().max(b.right()) - x, h: a.bottom().max(b.bottom()) - y }
}

/// What the click at `(x, y)` was on, as fractions: the largest panel around it
/// that a zoom can show, or else the thing itself.
pub fn find(image: &Image, x: f64, y: f64) -> Option<Rect> {
    let (width, height) = (image.width as usize, image.height as usize);
    if width < 64 || height < 64 {
        return None;
    }
    let px = ((x * width as f64) as usize).min(width - 1);
    let py = ((y * height as f64) as usize).min(height - 1);
    let around: Vec<_> = nearby(image, px, py, 8).collect();
    let (color, start) = common(image, &around, (px, py))?;

    let mut seen = vec![false; width * height];
    let (surface, count) = flood(image, color, &[start], &mut seen);
    let solid = count * 5 > surface.area() * 2;
    let mut found = if solid && surface.area() > 60 && fits(&surface.rect(image)) {
        surface
    } else {
        // The page itself: look at the word, icon or picture on it instead.
        ink(image, color, px, py).filter(|b| fits(&b.rect(image)))?
    };

    // Step outwards from panel to panel while the result can still be shown.
    let mut ring = found;
    for _ in 0..4 {
        let Some(outside) = border(image, &ring) else { break };
        let Some((color, _)) = common(image, &outside, outside[0]) else { break };
        let starts: Vec<_> = outside.into_iter().filter(|p| same(image, *p, color)).collect();
        seen.fill(false);
        let (panel, _) = flood(image, color, &starts, &mut seen);
        let grown = Bounds {
            x0: panel.x0.min(ring.x0),
            y0: panel.y0.min(ring.y0),
            x1: panel.x1.max(ring.x1),
            y1: panel.y1.max(ring.y1),
        };
        if !fits(&grown.rect(image)) {
            break;
        }
        if grown == ring {
            // Only a border was in the way; try a little further out.
            ring = Bounds {
                x0: ring.x0.saturating_sub(2),
                y0: ring.y0.saturating_sub(2),
                x1: (ring.x1 + 2).min(width - 1),
                y1: (ring.y1 + 2).min(height - 1),
            };
            continue;
        }
        (found, ring) = (grown, grown);
    }
    Some(found.rect(image))
}

fn color_at(image: &Image, (x, y): (usize, usize)) -> [u8; 3] {
    let i = (y * image.width as usize + x) * 4;
    [image.data[i], image.data[i + 1], image.data[i + 2]]
}

fn alike(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= SAME)
}

fn same(image: &Image, at: (usize, usize), color: [u8; 3]) -> bool {
    alike(color_at(image, at), color)
}

fn nearby(image: &Image, x: usize, y: usize, reach: usize) -> impl Iterator<Item = (usize, usize)> {
    let (right, bottom) = ((x + reach).min(image.width as usize - 1), (y + reach).min(image.height as usize - 1));
    (y.saturating_sub(reach)..=bottom).flat_map(move |v| (x.saturating_sub(reach)..=right).map(move |u| (u, v)))
}

/// The most common colour of some pixels, and the one of them nearest to
/// `centre` that has it.
fn common(image: &Image, pixels: &[(usize, usize)], centre: (usize, usize)) -> Option<([u8; 3], (usize, usize))> {
    let step = (pixels.len() / 300).max(1);
    let some: Vec<[u8; 3]> = pixels.iter().step_by(step).map(|p| color_at(image, *p)).collect();
    let votes = |color: &[u8; 3]| some.iter().filter(|c| alike(**c, *color)).count();
    let color = *some.iter().max_by_key(|c| votes(c))?;
    let distance = |p: &(usize, usize)| p.0.abs_diff(centre.0).pow(2) + p.1.abs_diff(centre.1).pow(2);
    let nearest = pixels.iter().filter(|p| same(image, **p, color)).min_by_key(|p| distance(p))?;
    Some((color, *nearest))
}

/// Spread over touching pixels of one colour. Returns the bounds and the count.
fn flood(image: &Image, color: [u8; 3], starts: &[(usize, usize)], seen: &mut [bool]) -> (Bounds, usize) {
    let (width, height) = (image.width as usize, image.height as usize);
    let mut bounds = Bounds::point(starts[0].0, starts[0].1);
    let mut count = 0;
    let mut queue = starts.to_vec();
    while let Some((x, y)) = queue.pop() {
        let slot = &mut seen[y * width + x];
        if *slot || !same(image, (x, y), color) {
            continue;
        }
        *slot = true;
        count += 1;
        bounds.add(x, y);
        if x > 0 {
            queue.push((x - 1, y));
        }
        if y > 0 {
            queue.push((x, y - 1));
        }
        if x + 1 < width {
            queue.push((x + 1, y));
        }
        if y + 1 < height {
            queue.push((x, y + 1));
        }
    }
    (bounds, count)
}

/// The pixels just outside some bounds.
fn border(image: &Image, b: &Bounds) -> Option<Vec<(usize, usize)>> {
    const GAP: usize = 2;
    let (width, height) = (image.width as usize, image.height as usize);
    if b.x0 < GAP || b.y0 < GAP || b.x1 + GAP >= width || b.y1 + GAP >= height {
        return None;
    }
    let (x0, y0, x1, y1) = (b.x0 - GAP, b.y0 - GAP, b.x1 + GAP, b.y1 + GAP);
    let across = (x0..=x1).flat_map(|x| [(x, y0), (x, y1)]);
    let down = (y0..=y1).flat_map(|y| [(x0, y), (x1, y)]);
    Some(across.chain(down).collect())
}

/// Join marked cells that nearly touch into groups.
fn groups(marked: &mut [bool], columns: usize, from: impl Iterator<Item = usize>) -> Vec<(Bounds, usize)> {
    let rows = marked.len() / columns;
    let mut out = Vec::new();
    for first in from {
        if !std::mem::take(&mut marked[first]) {
            continue;
        }
        let mut bounds = Bounds::point(first % columns, first / columns);
        let mut count = 0;
        let mut queue = vec![first];
        while let Some(cell) = queue.pop() {
            let (x, y) = (cell % columns, cell / columns);
            bounds.add(x, y);
            count += 1;
            // Words are further apart than lines are allowed to be.
            for v in y.saturating_sub(1)..=(y + 1).min(rows - 1) {
                for u in x.saturating_sub(2)..=(x + 2).min(columns - 1) {
                    if std::mem::take(&mut marked[v * columns + u]) {
                        queue.push(v * columns + u);
                    }
                }
            }
        }
        out.push((bounds, count));
    }
    out
}

fn cells_to_pixels(b: Bounds, image: &Image) -> Bounds {
    Bounds {
        x0: b.x0 * CELL,
        y0: b.y0 * CELL,
        x1: (b.x1 * CELL + CELL - 1).min(image.width as usize - 1),
        y1: (b.y1 * CELL + CELL - 1).min(image.height as usize - 1),
    }
}

/// Mark the cells with a pixel for which `wanted` holds.
fn mark(image: &Image, wanted: impl Fn(usize) -> bool + Sync) -> (Vec<bool>, usize) {
    let (width, height) = (image.width as usize, image.height as usize);
    let (columns, rows) = (width / CELL, height / CELL);
    let marked = (0..columns * rows)
        .into_par_iter()
        .map(|cell| {
            let (x, y) = (cell % columns * CELL, cell / columns * CELL);
            (0..CELL * CELL).any(|i| wanted((y + i / CELL) * width + x + i % CELL))
        })
        .collect();
    (marked, columns)
}

/// The text, icon or picture at a point of a plain surface.
fn ink(image: &Image, surface: [u8; 3], x: usize, y: usize) -> Option<Bounds> {
    let (width, height) = (image.width as usize, image.height as usize);
    let (mut marked, columns) = mark(image, |i| !same(image, (i % width, i / width), surface));
    let rows = height / CELL;
    let (cx, cy) = ((x / CELL).min(columns - 1), (y / CELL).min(rows - 1));
    let mut near: Vec<(usize, usize)> = Vec::new();
    for v in cy.saturating_sub(3)..=(cy + 3).min(rows - 1) {
        for u in cx.saturating_sub(3)..=(cx + 3).min(columns - 1) {
            near.push((u.abs_diff(cx).pow(2) + v.abs_diff(cy).pow(2), v * columns + u));
        }
    }
    near.sort();
    let from = near.into_iter().map(|(_, cell)| cell);
    groups(&mut marked, columns, from).first().map(|(bounds, _)| cells_to_pixels(*bounds, image))
}

/// The menu, dialog or panel that appeared between two pictures.
fn opened(before: &Image, after: &Image) -> Option<Rect> {
    if before.data.len() != after.data.len() {
        return None;
    }
    let (mut marked, columns) = mark(before, |i| {
        let i = i * 4;
        (0..3).any(|c| before.data[i + c].abs_diff(after.data[i + c]) > 20)
    });
    let total = marked.len();
    let found = groups(&mut marked, columns, 0..total);
    let changed: usize = found.iter().map(|(_, count)| count).sum();
    // A white menu on a white page only changes along its edge, so go by what
    // is enclosed.
    let (bounds, count) = found.into_iter().max_by_key(|(bounds, _)| bounds.area())?;
    // Small changes are the button lighting up or a blinking caret; changes all
    // over are another page.
    (bounds.area() * 60 > total && count * 5 > changed * 3)
        .then(|| cells_to_pixels(bounds, before).rect(before))
        .filter(fits)
}

/// Show the clicked thing together with what it opened, when both fit.
fn with_opened(clicked: Option<Rect>, opened: Option<Rect>) -> Option<Rect> {
    match (clicked, opened) {
        (Some(a), Some(b)) => Some(union(a, b)).filter(fits).or(Some(a)),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::image::paint;

    fn page() -> Image {
        Image::filled(960, 600, [246, 247, 252, 255])
    }

    fn block(image: &mut Image, x: f64, y: f64, w: f64, h: f64, color: [u8; 3]) {
        paint(image, Rect { x, y, w, h }, color, |_, _| 1.0);
    }

    fn close(found: Rect, x: f64, y: f64, w: f64, h: f64) {
        let found = [found.x * 960.0, found.y * 600.0, found.w * 960.0, found.h * 600.0];
        assert!(found.iter().zip([x, y, w, h]).all(|(a, b)| (a - b).abs() <= 8.0), "{found:?}");
    }

    /// Strokes roughly like text.
    fn words(image: &mut Image, x: f64, y: f64, color: [u8; 3]) {
        for i in 0..12 {
            block(image, x + i as f64 * 6.0, y, 2.0, 10.0, color);
        }
    }

    #[test]
    fn a_button_is_found_through_its_label() {
        let mut image = page();
        block(&mut image, 700.0, 100.0, 140.0, 36.0, [124, 92, 255]);
        words(&mut image, 734.0, 113.0, [255, 255, 255]);
        close(find(&image, 760.0 / 960.0, 118.0 / 600.0).unwrap(), 700.0, 100.0, 140.0, 36.0);
    }

    #[test]
    fn a_field_brings_its_whole_dialog() {
        let mut image = page();
        block(&mut image, 300.0, 150.0, 360.0, 280.0, [200, 200, 210]);
        block(&mut image, 301.0, 151.0, 358.0, 278.0, [255, 255, 255]);
        block(&mut image, 330.0, 220.0, 300.0, 34.0, [190, 190, 200]);
        block(&mut image, 331.0, 221.0, 298.0, 32.0, [250, 250, 250]);
        close(find(&image, 0.4, 235.0 / 600.0).unwrap(), 300.0, 150.0, 360.0, 280.0);
    }

    #[test]
    fn a_link_on_the_page_is_its_words() {
        let mut image = page();
        words(&mut image, 200.0, 300.0, [40, 60, 200]);
        words(&mut image, 600.0, 300.0, [40, 60, 200]);
        close(find(&image, 230.0 / 960.0, 305.0 / 600.0).unwrap(), 200.0, 300.0, 68.0, 10.0);
    }

    #[test]
    fn an_empty_page_has_nothing_to_frame() {
        assert_eq!(find(&page(), 0.5, 0.5), None);
    }

    #[test]
    fn a_menu_that_opens_is_shown_too() {
        let before = page();
        let mut after = page();
        block(&mut after, 100.0, 80.0, 200.0, 260.0, [40, 40, 50]);
        let menu = opened(&before, &after).unwrap();
        close(menu, 100.0, 80.0, 200.0, 260.0);
        let button = Rect { x: 100.0 / 960.0, y: 40.0 / 600.0, w: 0.08, h: 0.05 };
        close(with_opened(Some(button), Some(menu)).unwrap(), 100.0, 40.0, 200.0, 300.0);
        assert_eq!(opened(&before, &before), None);

        // Only an outline, and then changes all over the page.
        block(&mut after, 101.0, 81.0, 198.0, 258.0, [250, 250, 252]);
        close(opened(&before, &after).unwrap(), 100.0, 80.0, 200.0, 260.0);
        for i in 0..4 {
            block(&mut after, 400.0 + 130.0 * i as f64, 80.0, 90.0, 300.0, [90, 90, 90]);
        }
        assert_eq!(opened(&before, &after), None);
    }
}
