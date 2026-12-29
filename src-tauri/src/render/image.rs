//! Plain RGBA pictures and the few drawing operations the renderer needs.

use fast_image_resize as fir;
use rayon::prelude::*;

use crate::edit::Grade;
use crate::layout::Rect;

/// 8-bit RGBA, no padding. Video pictures are opaque, sprites premultiplied.
#[derive(Debug, Clone, Default, PartialEq)]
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

/// Change every pixel's colour.
pub fn grade(image: &mut Image, look: &Grade) {
    if *look == Grade::default() {
        return;
    }
    let gain = 2f64.powf(look.exposure * 1.2);
    let curve = |warmth: f64| -> Vec<f32> {
        (0..256)
            .map(|v| {
                let v = v as f64 / 255.0 * gain * (1.0 + warmth * look.warmth);
                let v = (v - 0.5) * (1.0 + look.contrast * 0.6) + 0.5;
                // Fading lifts the blacks and lowers the whites, like old film.
                let v = v.clamp(0.0, 1.0) * (1.0 - 0.22 * look.fade) + 0.14 * look.fade;
                (v * 255.0) as f32
            })
            .collect()
    };
    let (red, green, blue) = (curve(0.16), curve(0.02), curve(-0.18));
    let saturation = 1.0 + look.saturation as f32;
    let stride = image.stride().max(4);
    image.data.par_chunks_mut(stride).for_each(|row| {
        for p in row.chunks_exact_mut(4) {
            if p[3] == 0 {
                continue;
            }
            let (r, g, b) = (red[p[0] as usize], green[p[1] as usize], blue[p[2] as usize]);
            let grey = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let alpha = p[3] as f32;
            for (out, value) in p.iter_mut().zip([r, g, b]) {
                *out = (grey + (value - grey) * saturation).clamp(0.0, alpha) as u8;
            }
        }
    });
}

/// Opaque colour between pixels.
fn sample(image: &Image, x: f64, y: f64) -> [f64; 3] {
    let (x, y) = (x.clamp(0.0, image.width as f64 - 1.0), y.clamp(0.0, image.height as f64 - 1.0));
    let (x0, y0) = (x as u32, y as u32);
    let (x1, y1) = ((x0 + 1).min(image.width - 1), (y0 + 1).min(image.height - 1));
    let (fx, fy) = (x - x0 as f64, y - y0 as f64);
    let corners = [image.pixel(x0, y0), image.pixel(x1, y0), image.pixel(x0, y1), image.pixel(x1, y1)];
    std::array::from_fn(|c| {
        let [a, b, d, e] = corners.map(|p| p[c] as f64);
        (a + (b - a) * fx) * (1.0 - fy) + (d + (e - d) * fx) * fy
    })
}

/// A flat picture turned in space about its centre.
pub struct Turn {
    /// Canvas position to picture position, homogeneous.
    back: [[f64; 3]; 3],
}

impl Turn {
    /// Angles in radians; `size` is the picture, `grow` an extra scale.
    pub fn new(turn: f64, tilt: f64, size: (f64, f64), grow: f64) -> Self {
        let distance = 1.7 * size.0.max(size.1);
        let ((sa, ca), (sb, cb)) = (turn.sin_cos(), tilt.sin_cos());
        // Rotation about the vertical, then the horizontal axis, then a lens.
        let [a, b] = [grow * distance, grow];
        let m = [[a * ca, 0.0], [a * sb * sa, a * cb], [-b * cb * sa, b * sb]];
        let d = distance;
        // The inverse of [[m00, 0, 0], [m10, m11, 0], [m20, m21, d]], up to scale.
        let i00 = 1.0 / m[0][0];
        let i11 = 1.0 / m[1][1];
        let i10 = -m[1][0] * i00 * i11;
        let i20 = -(m[2][0] * i00 + m[2][1] * i10) / d;
        let i21 = -m[2][1] * i11 / d;
        let (cx, cy) = (size.0 / 2.0, size.1 / 2.0);
        // From canvas to centred coordinates and back again.
        let inverse = [[i00, 0.0, 0.0], [i10, i11, 0.0], [i20, i21, 1.0 / d]];
        let back = inverse.map(|[x, y, k]| [x, y, k - x * cx - y * cy]);
        let shift = |row: usize, c: f64| std::array::from_fn(|i| back[row][i] + c * back[2][i]);
        Self { back: [shift(0, cx), shift(1, cy), back[2]] }
    }

    /// The point of the flat picture seen at a canvas position.
    pub fn back(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let [u, v, w] = self.back.map(|[a, b, c]| a * x + b * y + c);
        (w > 1e-9).then(|| (u / w, v / w))
    }

    /// Draw the part of `flat` inside a rounded rectangle, turned, onto `canvas`.
    /// `shade` darkens what is behind it.
    pub fn draw(
        &self,
        canvas: &mut Image,
        flat: &Image,
        shape: Rect,
        radius: f64,
        shade: impl Fn(f64, f64) -> f64 + Sync,
    ) {
        let stride = canvas.stride();
        canvas.data.par_chunks_mut(stride).enumerate().for_each(|(y, row)| {
            for (x, p) in row.chunks_exact_mut(4).enumerate() {
                let Some((u, v)) = self.back(x as f64 + 0.5, y as f64 + 0.5) else { continue };
                let cover = (0.5 - rounded_distance(u, v, shape, radius)).clamp(0.0, 1.0);
                if cover < 1.0 {
                    mix(p, [0, 0, 0], shade(u, v));
                }
                if cover > 0.0 {
                    let color = sample(flat, u - 0.5, v - 0.5);
                    for c in 0..3 {
                        p[c] = (p[c] as f64 * (1.0 - cover) + color[c] * cover).round() as u8;
                    }
                }
            }
        });
    }
}

/// Go from one finished picture to the next.
pub fn transition(from: &Image, to: &Image, kind: &str, progress: f64) -> Image {
    let k = crate::motion::smoothstep(progress);
    let (w, h) = (to.width as f64, to.height as f64);
    let blend = |a: &Image, b: &Image, k: f64| {
        let mut out = a.clone();
        let k = (k.clamp(0.0, 1.0) * 256.0) as u32;
        let stride = out.stride();
        out.data.par_chunks_mut(stride).zip(b.data.par_chunks(stride)).for_each(|(out, b)| {
            for (x, y) in out.iter_mut().zip(b) {
                *x = ((*x as u32 * (256 - k) + *y as u32 * k) >> 8) as u8;
            }
        });
        out
    };
    let closer = |image: &Image, scale: f64| {
        let (cw, ch) = (w / scale, h / scale);
        image.resample(Rect { x: (w - cw) / 2.0, y: (h - ch) / 2.0, w: cw, h: ch }, to.width, to.height)
    };
    match kind {
        "black" | "white" => {
            let level = if kind == "black" { 0 } else { 255 };
            let flat = Image::filled(to.width, to.height, [level, level, level, 255]);
            if progress < 0.5 {
                blend(from, &flat, progress * 2.0)
            } else {
                blend(&flat, to, progress * 2.0 - 1.0)
            }
        }
        "push" | "wipe" => {
            let edge = ((1.0 - k) * w).round() as usize * 4;
            let mut out = to.clone();
            let stride = out.stride();
            out.data.par_chunks_mut(stride).enumerate().for_each(|(y, row)| {
                let a = &from.data[y * stride..(y + 1) * stride];
                let b = &to.data[y * stride..(y + 1) * stride];
                if kind == "push" {
                    row[..edge].copy_from_slice(&a[stride - edge..]);
                    row[edge..].copy_from_slice(&b[..stride - edge]);
                } else {
                    row[..edge].copy_from_slice(&a[..edge]);
                }
            });
            out
        }
        "zoom" => blend(&closer(from, 1.0 + k * 0.5), &closer(to, 1.5 - k * 0.5), k),
        _ => blend(from, to, k),
    }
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

    #[test]
    fn turning_by_nothing_changes_nothing_and_turning_narrows_the_far_side() {
        let still = Turn::new(0.0, 0.0, (200.0, 100.0), 1.0);
        let (x, y) = still.back(30.0, 70.0).unwrap();
        assert!((x - 30.0).abs() < 1e-6 && (y - 70.0).abs() < 1e-6);

        let turned = Turn::new(0.4, 0.0, (200.0, 100.0), 1.0);
        let (x, y) = turned.back(100.0, 50.0).unwrap();
        assert!((x - 100.0).abs() < 1e-6 && (y - 50.0).abs() < 1e-6, "the centre stays: {x} {y}");
        // The same height on screen covers more of the picture where it is further away.
        let height = |x| turned.back(x, 80.0).unwrap().1 - turned.back(x, 20.0).unwrap().1;
        assert!((height(20.0) - height(180.0)).abs() > 5.0);
    }

    #[test]
    fn transitions_begin_and_end_on_the_real_pictures() {
        let mut a = Image::filled(40, 20, [200, 0, 0, 255]);
        a.data[0] = 90;
        let mut b = Image::filled(40, 20, [0, 0, 200, 255]);
        b.data[2] = 90;
        for kind in ["fade", "black", "white", "push", "wipe", "zoom"] {
            let near = |x: &Image, y: &Image| x.data.iter().zip(&y.data).all(|(x, y)| x.abs_diff(*y) < 3);
            assert!(near(&transition(&a, &b, kind, 0.0), &a) || kind == "zoom", "{kind} start");
            assert!(near(&transition(&a, &b, kind, 1.0), &b), "{kind} end");
        }
    }

    #[test]
    fn colours_are_corrected() {
        let grey = || Image::filled(4, 4, [120, 120, 120, 255]);
        let mut same = grey();
        grade(&mut same, &Grade::default());
        assert_eq!(same.data, grey().data);
        let mut warm = grey();
        grade(&mut warm, &Grade { warmth: 1.0, ..Grade::default() });
        assert!(warm.pixel(0, 0)[0] > warm.pixel(0, 0)[2] + 20);
        let mut flat = Image::filled(4, 4, [200, 40, 40, 255]);
        grade(&mut flat, &Grade { saturation: -1.0, ..Grade::default() });
        let p = flat.pixel(1, 1);
        assert!(p[0].abs_diff(p[2]) < 2);
    }
}
