//! Reading the text in a picture.

use std::path::Path;

use anyhow::Result;
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextLine};

use rten_imageproc::{RectF, RotatedRect};
use rten_tensor::prelude::*;

use crate::render::image::Image;

/// How sure the finder has to be that a pixel is text. An empty background
/// scores 0.2, which is also where `OcrEngine::detect_words` draws the line, so
/// that finds hundreds of words on a blank page.
const TEXT: f32 = 0.5;
/// Fewer pixels than this are dirt.
const SMALLEST: usize = 30;

pub fn open(finder: &Path, reader: &Path) -> Result<OcrEngine> {
    Ok(OcrEngine::new(OcrEngineParams {
        detection_model: Some(rten::Model::load_file(finder)?),
        recognition_model: Some(rten::Model::load_file(reader)?),
        ..Default::default()
    })?)
}

/// Every line of text, from top to bottom.
pub fn lines(engine: &OcrEngine, image: &Image) -> Result<Vec<TextLine>> {
    let rgb: Vec<u8> = image.data.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let input = engine.prepare_input(ImageSource::from_bytes(&rgb, (image.width, image.height))?)?;
    let map = engine.detect_text_pixels(&input)?;
    let words = boxes(&map.to_vec(), map.size(1), map.size(0));
    let lines = engine.find_text_lines(&input, &words);
    Ok(engine.recognize_text(&input, &lines)?.into_iter().flatten().collect())
}

/// A box around each patch of text in a map of `width` × `height`.
fn boxes(map: &[f32], width: usize, height: usize) -> Vec<RotatedRect> {
    let mut seen = vec![false; map.len()];
    let mut found: Vec<[f32; 4]> = Vec::new();
    let mut open = Vec::new();
    for start in 0..map.len() {
        if seen[start] || map[start] <= TEXT {
            continue;
        }
        seen[start] = true;
        open.push(start);
        let (mut left, mut top, mut right, mut bottom, mut count) = (width, height, 0, 0, 0);
        while let Some(at) = open.pop() {
            let (x, y) = (at % width, at / width);
            (left, right) = (left.min(x), right.max(x + 1));
            (top, bottom) = (top.min(y), bottom.max(y + 1));
            count += 1;
            let near = [
                (x > 0).then(|| at - 1),
                (x + 1 < width).then_some(at + 1),
                (y > 0).then(|| at - width),
                (y + 1 < height).then_some(at + width),
            ];
            for next in near.into_iter().flatten() {
                if !seen[next] && map[next] > TEXT {
                    seen[next] = true;
                    open.push(next);
                }
            }
        }
        if count < SMALLEST {
            continue;
        }
        // The finder marks the heart of a word; the letters reach a little further.
        let tall = (bottom - top) as f32;
        let (up, out_by) = (3.0 + 0.2 * tall, 3.0 + 0.4 * tall);
        found.push([
            (left as f32 - out_by).max(0.0),
            (top as f32 - up).max(0.0),
            (right as f32 + out_by).min(width as f32),
            (bottom as f32 + up).min(height as f32),
        ]);
    }
    // Words of one line that touch become one, or the line would be read twice.
    found.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut merged: Vec<[f32; 4]> = Vec::new();
    for next in found {
        let same_line = |a: &[f32; 4]| {
            let shared = a[3].min(next[3]) - a[1].max(next[1]);
            next[0] <= a[2] && shared > 0.6 * (a[3] - a[1]).min(next[3] - next[1])
        };
        match merged.iter_mut().find(|a| same_line(a)) {
            Some(a) => *a = [a[0], a[1].min(next[1]), a[2].max(next[2]), a[3].max(next[3])],
            None => merged.push(next),
        }
    }
    merged.into_iter().map(|[l, t, r, b]| RotatedRect::from_rect(RectF::from_tlbr(t, l, b, r))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rten_imageproc::BoundingRect;

    #[test]
    fn words_are_boxed_and_the_background_is_not() {
        let (width, height) = (60, 30);
        let map: Vec<f32> = (0..width * height)
            .map(|i| match (i % width, i / width) {
                (10..26, 10..15) | (40..46, 10..15) | (50..58, 10..15) => 0.9,
                (55, 25) => 0.9,
                _ => 0.21,
            })
            .collect();
        let found = boxes(&map, width, height);
        assert_eq!(found.len(), 2);
        let first = found[0].bounding_rect();
        assert_eq!((first.left(), first.top(), first.right(), first.bottom()), (5.0, 6.0, 31.0, 19.0));
    }
}
