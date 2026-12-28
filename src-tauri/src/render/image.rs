//! Plain RGBA pictures and the few drawing operations the renderer needs.

use fast_image_resize as fir;
use rayon::prelude::*;

use crate::layout::Rect;

/// 8-bit RGBA, no padding. Video pictures are opaque, sprites premultiplied.
#[derive(Debug, Clone, Default)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Image {
    pub fn new(width: u32, height: u32) -> Self {
        Self::filled(width, height, [0, 0, 0, 0])
    }

    pub fn filled(width: u32, height: u32, color: [u8; 4]) -> Self {
        let count = width as usize * height as usize;
        Self { width, height, data: color.repeat(count) }
    }

    pub fn stride(&self) -> usize {
        self.width as usize * 4
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = y as usize * self.stride() + x as usize * 4;
        [self.data[i], self.data[i + 1], self.data[i + 2], self.data[i + 3]]
    }

    /// High-quality resample of `crop` (in pixels, may be fractional).
    pub fn resample(&self, crop: Rect, width: u32, height: u32) -> Image {
        let mut out = Image::new(width, height);
        let (sw, sh) = (self.width as f64, self.height as f64);
        let x = crop.x.clamp(0.0, sw - 1.0);
        let y = crop.y.clamp(0.0, sh - 1.0);
        let w = crop.w.clamp(1.0, sw - x);
        let h = crop.h.clamp(1.0, sh - y);
        let source = fir::images::ImageRef::new(self.width, self.height, &self.data, fir::PixelType::U8x4);
        let target =
            fir::images::Image::from_slice_u8(width, height, &mut out.data, fir::PixelType::U8x4);
        if let (Ok(source), Ok(mut target)) = (source, target) {
            let options = fir::ResizeOptions::new()
                .crop(x, y, w, h)
                .use_alpha(false)
                .resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::CatmullRom));
            thread_local!(static RESIZER: std::cell::RefCell<fir::Resizer> = Default::default());
            // Taken out while in use: the resizer runs on the thread pool, which
            // may start another resample on this very thread in the meantime.
            let mut resizer = RESIZER.take();
            let _ = resizer.resize(&source, &mut target, &options);
            RESIZER.set(resizer);
        }
        out
    }

    /// Three box passes, close to a Gaussian. Works on rows, then columns.
    pub fn blur(&self, radius: usize) -> Image {
        if radius == 0 || self.data.is_empty() {
            return self.clone();
        }
        let turned = blur_rows(self, radius);
        blur_rows(&turned, radius)
    }
}

/// Blur each row and transpose, so running it twice blurs both ways.
fn blur_rows(image: &Image, radius: usize) -> Image {
    let (w, h) = (image.width as usize, image.height as usize);
    let rows: Vec<Vec<u8>> = image
        .data
        .par_chunks(w * 4)
        .map(|row| {
            let mut line = row.to_vec();
            let mut next = vec![0u8; line.len()];
            for _ in 0..3 {
                let size = (2 * radius + 1) as u32;
                for c in 0..4 {
                    let at = |i: isize| line[i.clamp(0, w as isize - 1) as usize * 4 + c] as u32;
                    let r = radius as isize;
                    let mut sum: u32 = (-r..=r).map(at).sum();
                    for x in 0..w as isize {
                        next[x as usize * 4 + c] = (sum / size) as u8;
                        sum = sum + at(x + r + 1) - at(x - r);
                    }
                }
                std::mem::swap(&mut line, &mut next);
            }
            line
        })
        .collect();
    let mut out = Image::new(image.height, image.width);
    out.data.par_chunks_mut(h * 4).enumerate().for_each(|(x, column)| {
        for (y, row) in rows.iter().enumerate() {
            column[y * 4..y * 4 + 4].copy_from_slice(&row[x * 4..x * 4 + 4]);
        }
    });
    out
}

/// Signed distance to a rounded rectangle; negative inside.
pub fn rounded_distance(px: f64, py: f64, r: Rect, radius: f64) -> f64 {
    let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
    let qx = (px - r.x - r.w / 2.0).abs() - r.w / 2.0 + radius;
    let qy = (py - r.y - r.h / 2.0).abs() - r.h / 2.0 + radius;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

/// Blend a flat colour with 0–1 coverage.
fn mix(dst: &mut [u8], color: [u8; 3], alpha: f64) {
    let a = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
    if a == 0 {
        return;
    }
    for c in 0..3 {
        dst[c] = ((dst[c] as u32 * (256 - a) + color[c] as u32 * a) >> 8) as u8;
    }
}

/// Paint `color` where `coverage(x, y)` says, inside `bounds`.
pub fn paint(
    canvas: &mut Image,
    bounds: Rect,
    color: [u8; 3],
    coverage: impl Fn(f64, f64) -> f64 + Sync,
) {
    let Some((x0, y0, x1, y1)) = clip(canvas, bounds) else { return };
    let stride = canvas.stride();
    canvas.data[y0 * stride..y1 * stride].par_chunks_mut(stride).enumerate().for_each(|(i, row)| {
        let y = (y0 + i) as f64 + 0.5;
        for x in x0..x1 {
            mix(&mut row[x * 4..x * 4 + 4], color, coverage(x as f64 + 0.5, y));
        }
    });
}

fn clip(canvas: &Image, bounds: Rect) -> Option<(usize, usize, usize, usize)> {
    let x0 = bounds.x.floor().max(0.0) as usize;
    let y0 = bounds.y.floor().max(0.0) as usize;
    let x1 = bounds.right().ceil().clamp(0.0, canvas.width as f64) as usize;
    let y1 = bounds.bottom().ceil().clamp(0.0, canvas.height as f64) as usize;
    (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
}

/// Draw an opaque picture whose top-left pixel is `(left, top)`, cut to a
/// rounded rectangle with smooth edges.
pub fn place_rounded(canvas: &mut Image, picture: &Image, left: i64, top: i64, shape: Rect, radius: f64) {
    let bounds = Rect { x: left as f64, y: top as f64, w: picture.width as f64, h: picture.height as f64 };
    let Some((x0, y0, x1, y1)) = clip(canvas, bounds) else { return };
    let stride = canvas.stride();
    canvas.data[y0 * stride..y1 * stride].par_chunks_mut(stride).enumerate().for_each(|(i, row)| {
        let y = y0 + i;
        let from = &picture.data[(y as i64 - top) as usize * picture.stride()..];
        let sx = |x: usize| (x as i64 - left) as usize * 4;
        let py = y as f64 + 0.5;
        // Between these columns the shape covers every pixel completely.
        let depth = (py - shape.y).min(shape.bottom() - py);
        let inset = if depth < radius + 1.0 { radius + 1.0 } else { 1.0 };
        let solid = depth >= 1.0;
        let a = ((shape.x + inset).ceil().max(x0 as f64) as usize).min(x1);
        let b = ((shape.right() - inset).floor().max(a as f64) as usize).min(x1);
        let (a, b) = if solid { (a, b) } else { (x1, x1) };
        row[a * 4..b * 4].copy_from_slice(&from[sx(a)..sx(a) + (b - a) * 4]);
        for x in (x0..a).chain(b..x1) {
            let cover = 0.5 - rounded_distance(x as f64 + 0.5, py, shape, radius);
            let p = &from[sx(x)..sx(x) + 3];
            mix(&mut row[x * 4..x * 4 + 4], [p[0], p[1], p[2]], cover);
        }
    });
}

/// Draw a premultiplied sprite with its top-left corner at a fractional position.
pub fn draw_sprite(canvas: &mut Image, sprite: &Image, x: f64, y: f64, opacity: f64) {
    let (left, top) = (x.floor(), y.floor());
    let (fx, fy) = (((x - left) * 256.0) as u32, ((y - top) * 256.0) as u32);
    let bounds = Rect { x: left, y: top, w: sprite.width as f64 + 1.0, h: sprite.height as f64 + 1.0 };
    let Some((x0, y0, x1, y1)) = clip(canvas, bounds) else { return };
    let strength = (opacity.clamp(0.0, 1.0) * 256.0) as u32;
    if strength == 0 {
        return;
    }
    let stride = canvas.stride();
    let texel = |sx: i64, sy: i64| -> [u32; 4] {
        if sx < 0 || sy < 0 || sx >= sprite.width as i64 || sy >= sprite.height as i64 {
            return [0; 4];
        }
        sprite.pixel(sx as u32, sy as u32).map(u32::from)
    };
    for cy in y0..y1 {
        let sy = cy as i64 - top as i64;
        for cx in x0..x1 {
            let sx = cx as i64 - left as i64;
            let (a, b) = (texel(sx - 1, sy - 1), texel(sx, sy - 1));
            let (c, d) = (texel(sx - 1, sy), texel(sx, sy));
            let blend = |i: usize| {
                let upper = a[i] * fx + b[i] * (256 - fx);
                let lower = c[i] * fx + d[i] * (256 - fx);
                ((upper * fy + lower * (256 - fy)) >> 16) * strength >> 8
            };
            let alpha = blend(3);
            if alpha == 0 {
                continue;
            }
            let i = cy * stride + cx * 4;
            for k in 0..3 {
                let under = canvas.data[i + k] as u32 * (255 - alpha) / 255;
                canvas.data[i + k] = (under + blend(k)).min(255) as u8;
            }
        }
    }
}

/// The average of a sprite drawn at several places, as one larger sprite.
/// Returns it with its top-left corner.
pub fn smear(sprite: &Image, places: &[(f64, f64)]) -> (Image, f64, f64) {
    let min = |f: fn(&(f64, f64)) -> f64| places.iter().map(f).fold(f64::MAX, f64::min);
    let max = |f: fn(&(f64, f64)) -> f64| places.iter().map(f).fold(f64::MIN, f64::max);
    let (left, top) = (min(|p| p.0).floor(), min(|p| p.1).floor());
    let width = (max(|p| p.0) - left).ceil() as usize + sprite.width as usize + 1;
    let height = (max(|p| p.1) - top).ceil() as usize + sprite.height as usize + 1;
    let mut sums = vec![0u32; width * height * 4];
    for (x, y) in places {
        let (dx, dy) = ((x - left).round() as usize, (y - top).round() as usize);
        for (row, line) in sprite.data.chunks_exact(sprite.stride()).enumerate() {
            let at = ((dy + row) * width + dx) * 4;
            for (sum, value) in sums[at..at + line.len()].iter_mut().zip(line) {
                *sum += *value as u32;
            }
        }
    }
    let count = places.len().max(1) as u32;
    let data = sums.into_iter().map(|sum| (sum / count) as u8).collect();
    (Image { width: width as u32, height: height as u32, data }, left, top)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_corners_are_cut_and_the_middle_is_copied() {
        let mut canvas = Image::filled(100, 60, [0, 0, 0, 255]);
        let picture = Image::filled(80, 40, [200, 100, 50, 255]);
        let shape = Rect { x: 10.0, y: 10.0, w: 80.0, h: 40.0 };
        place_rounded(&mut canvas, &picture, 10, 10, shape, 12.0);
        assert_eq!(canvas.pixel(50, 30), [200, 100, 50, 255]);
        assert_eq!(canvas.pixel(10, 10), [0, 0, 0, 255]);
        assert_eq!(canvas.pixel(50, 10), [200, 100, 50, 255]);
        assert_eq!(canvas.pixel(5, 30), [0, 0, 0, 255]);
    }

    #[test]
    fn sprites_clip_at_every_edge() {
        let mut canvas = Image::filled(20, 20, [0, 0, 0, 255]);
        let sprite = Image::filled(10, 10, [255, 255, 255, 255]);
        for (x, y) in [(-5.5, -5.5), (15.5, 15.5), (-50.0, 3.0), (3.0, 99.0)] {
            draw_sprite(&mut canvas, &sprite, x, y, 1.0);
        }
        assert_eq!(canvas.pixel(1, 1)[0], 255);
        assert_eq!(canvas.pixel(18, 18)[0], 255);
        assert_eq!(canvas.pixel(10, 10)[0], 0);
    }

    #[test]
    fn blur_keeps_flat_areas_and_softens_edges() {
        let mut image = Image::filled(40, 10, [0, 0, 0, 255]);
        for y in 0..10 {
            for x in 20..40 {
                image.data[(y * 40 + x) * 4] = 255;
            }
        }
        let soft = image.blur(3);
        assert_eq!((soft.width, soft.height), (40, 10));
        assert_eq!(soft.pixel(2, 5)[0], 0);
        assert!((90..165).contains(&soft.pixel(20, 5)[0]));
    }

    #[test]
    fn a_smear_spreads_the_same_amount_of_ink() {
        let sprite = Image::filled(4, 4, [100, 100, 100, 200]);
        let (wide, left, _) = smear(&sprite, &[(0.0, 0.0), (10.0, 0.0)]);
        assert_eq!(left, 0.0);
        assert_eq!(wide.pixel(1, 1)[3], 100);
        assert_eq!(wide.pixel(11, 1)[3], 100);
        assert_eq!(wide.pixel(7, 1)[3], 0);
    }
}
