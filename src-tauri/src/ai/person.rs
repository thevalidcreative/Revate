//! Finding the person in a webcam picture, to blur or remove what is behind.
//!
//! The model is half a megabyte and part of the app, so this needs no download.

use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result};
use rayon::prelude::*;
use rten::{Dimension, Model};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};

use crate::layout::Rect;
use crate::render::image::Image;

/// The model looks at a square picture this wide.
const SIDE: usize = 256;

fn model() -> Result<&'static Model> {
    static MODEL: OnceLock<Option<Model>> = OnceLock::new();
    MODEL
        .get_or_init(|| {
            Model::load_static_slice(include_bytes!("../../assets/person.onnx"))
                .map_err(|error| eprintln!("[person] the model could not be loaded: {error}"))
                .ok()
        })
        .as_ref()
        .context("the person finder is not available")
}

/// Follows one person through a video.
#[derive(Default)]
pub struct PersonFinder {
    mask: Vec<f32>,
    /// The last picture asked about, and the answer. Videos often run at twice
    /// the webcam's rate, so every other question is a repeat.
    done: Option<(Image, bool, Arc<Image>)>,
}

impl PersonFinder {
    /// How much of each cell of a `SIDE` × `SIDE` grid is person, 0–1.
    fn find(&mut self, picture: &Image) -> Result<()> {
        let model = model()?;
        let input = *model.input_ids().first().context("the model has no input")?;
        let shape = model.node_info(input).and_then(|node| node.shape()).unwrap_or_default();
        // Colours come before positions in some versions, after in others.
        let planar = !matches!(shape.last(), Some(Dimension::Fixed(3)));
        let whole = Rect { x: 0.0, y: 0.0, w: picture.width as f64, h: picture.height as f64 };
        let small = picture.resample(whole, SIDE as u32, SIDE as u32);
        let value = |y: usize, x: usize, c: usize| small.data[(y * SIDE + x) * 4 + c] as f32 / 255.0;
        let tensor = if planar {
            NdTensor::from_fn([1, 3, SIDE, SIDE], |[_, c, y, x]| value(y, x, c))
        } else {
            NdTensor::from_fn([1, SIDE, SIDE, 3], |[_, y, x, c]| value(y, x, c))
        };
        let found: Tensor<f32> = model.run_one(tensor.into(), None)?.try_into()?;
        let found = found.to_vec();
        anyhow::ensure!(found.len() == SIDE * SIDE, "the model answered with {} values", found.len());
        if self.mask.len() == found.len() {
            // Small changes are flicker and get smoothed; large ones are movement.
            for (old, new) in self.mask.iter_mut().zip(found) {
                *old += (new - *old) * (0.35 + (new - *old).abs() * 2.0).min(1.0);
            }
        } else {
            self.mask = found;
        }
        Ok(())
    }

    /// The picture with its background blurred or, with `remove`, see-through.
    pub fn apply(&mut self, picture: &Image, remove: bool) -> Result<Arc<Image>> {
        if let Some((_, _, answer)) = self.done.as_ref().filter(|(asked, how, _)| *how == remove && asked == picture) {
            return Ok(answer.clone());
        }
        self.find(picture)?;
        let answer = Arc::new(self.draw(picture, remove));
        self.done = Some((picture.clone(), remove, answer.clone()));
        Ok(answer)
    }

    fn draw(&self, picture: &Image, remove: bool) -> Image {
        let mask = &self.mask;
        let (width, height) = (picture.width as usize, picture.height as usize);
        let cover = |x: usize, y: usize| {
            let at = |v: usize, size: usize| {
                let v = ((v as f32 + 0.5) / size as f32 * SIDE as f32 - 0.5).clamp(0.0, SIDE as f32 - 1.001);
                (v as usize, v.fract())
            };
            let ((mx, fx), (my, fy)) = (at(x, width), at(y, height));
            let row = |y: usize| {
                let i = y.min(SIDE - 1) * SIDE + mx;
                mask[i] + (mask[i + 1] - mask[i]) * fx
            };
            let v = row(my) + (row(my + 1) - row(my)) * fy;
            // Firm up the soft edge, leaning inwards to leave no halo.
            let k = ((v - 0.35) / 0.4).clamp(0.0, 1.0);
            k * k * (3.0 - 2.0 * k)
        };
        let stride = picture.stride();
        let mut out = picture.clone();
        if remove {
            out.data.par_chunks_mut(stride).enumerate().for_each(|(y, row)| {
                for (x, p) in row.chunks_exact_mut(4).enumerate() {
                    let k = cover(x, y);
                    p[3] = 255;
                    p.iter_mut().for_each(|v| *v = (*v as f32 * k).round() as u8);
                }
            });
            return out;
        }
        // Blur only the background, or the person would glow around the edges.
        let mut behind = picture.clone();
        behind.data.par_chunks_mut(stride).enumerate().for_each(|(y, row)| {
            for (x, p) in row.chunks_exact_mut(4).enumerate() {
                let k = 1.0 - cover(x, y);
                p[3] = 255;
                p.iter_mut().for_each(|v| *v = (*v as f32 * k).round() as u8);
            }
        });
        // Nobody can tell that it was blurred at a quarter of the size.
        let whole = |image: &Image| Rect { x: 0.0, y: 0.0, w: image.width as f64, h: image.height as f64 };
        let small = |size: usize| (size as u32 / 4).max(1);
        let behind = behind.resample(whole(&behind), small(width), small(height)).blur((height / 112).max(1));
        let behind = behind.resample(whole(&behind), picture.width, picture.height);
        out.data.par_chunks_mut(stride).zip(behind.data.par_chunks(stride)).enumerate().for_each(
            |(y, (row, blurred))| {
                for (x, (p, b)) in row.chunks_exact_mut(4).zip(blurred.chunks_exact(4)).enumerate() {
                    if b[3] == 0 {
                        continue;
                    }
                    let k = cover(x, y);
                    for c in 0..3 {
                        let soft = (b[c] as f32 * 255.0 / b[3] as f32).min(255.0);
                        p[c] = (soft + (p[c] as f32 - soft) * k).round() as u8;
                    }
                }
            },
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn portrait() -> Image {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/person.jpg");
        crate::render::load_picture(&path).unwrap()
    }

    #[test]
    fn the_person_stays_and_the_background_goes() {
        let picture = portrait();
        let out = PersonFinder::default().apply(&picture, true).unwrap();
        if let Ok(folder) = std::env::var("REVATE_SAVE") {
            let flat = PersonFinder::default().apply(&picture, false).unwrap();
            for (name, image) in [("cut", &*out), ("blur", &*flat)] {
                let path = std::path::Path::new(&folder).join(format!("{name}.png"));
                ::image::save_buffer(path, &image.data, image.width, image.height, ::image::ColorType::Rgba8).unwrap();
            }
        }
        // Face and chest, then the corners behind.
        assert!(out.pixel(112, 60)[3] > 240 && out.pixel(110, 200)[3] > 240);
        assert!(out.pixel(8, 100)[3] < 20, "{:?}", out.pixel(8, 100));
        let blurred = PersonFinder::default().apply(&picture, false).unwrap();
        assert_eq!(blurred.pixel(112, 60)[..3], picture.pixel(112, 60)[..3]);
    }

    #[test]
    fn an_empty_room_has_nobody() {
        let out = PersonFinder::default().apply(&Image::filled(160, 120, [90, 110, 100, 255]), true).unwrap();
        assert!(out.data.chunks_exact(4).all(|p| p[3] < 60));
    }
}
