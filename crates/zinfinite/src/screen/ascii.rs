//! A picture as coloured characters, for terminals. Each cell of the screen is sampled at twelve points and gets the
//! printable ASCII character whose ink lies most like that: shape as well as brightness, so edges stay edges. Behind it goes a
//! darker shade of the same colour: characters alone cover too little to make a picture out.

use anyhow::{Context, Result};
use std::path::Path;

/// Samples across and down each cell.
const GX: usize = 3;
const GY: usize = 4;

pub struct Art {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 3]>,
}

#[derive(Clone, Copy)]
pub struct Cell {
    pub c: char,
    pub ink: [u8; 3],
    pub paper: [u8; 3],
    /// How light this part of the picture is, 0 to 1, for a screen of one colour.
    pub light: f32,
}

/// The picture's cells, row by row.
#[derive(Default)]
pub struct Drawing {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
}

impl Art {
    pub fn load(path: &Path) -> Result<Art> {
        // By content, not by name: a picture service may send another format than the name says.
        let image = image::ImageReader::open(path)
            .and_then(|r| r.with_guessed_format())
            .with_context(|| format!("opening {}", path.display()))?
            .decode()
            .with_context(|| format!("reading {}", path.display()))?;
        // Far finer than any terminal, and quick to draw from.
        let image = if image.width().max(image.height()) > 1024 { image.thumbnail(1024, 1024) } else { image };
        let image = image.to_rgb8();
        let pixels = image.pixels().map(|p| p.0.map(|v| v as f32 / 255.0)).collect();
        Ok(Art { width: image.width() as usize, height: image.height() as usize, pixels })
    }

    /// As large as fits in the given cells, which are taken to be twice as high as they are wide.
    pub fn draw(&self, cols: usize, rows: usize) -> Drawing {
        if cols == 0 || rows == 0 || self.width == 0 || self.height == 0 {
            return Drawing::default();
        }
        let shape = self.width as f32 / self.height as f32;
        let wide = (rows as f32 * 2.0 * shape).round() as usize;
        let (cols, rows) = if wide <= cols {
            (wide.max(1), rows)
        } else {
            (cols, ((cols as f32 / 2.0 / shape).round() as usize).clamp(1, rows))
        };
        let (w, h) = (cols * GX, rows * GY);
        let samples: Vec<[f32; 3]> = (0..w * h).map(|i| self.mean(i % w, i / w, w, h)).collect();
        let light = sharpen(&stretch(samples.iter().map(|c| luminance(*c)).collect()), w, h);
        let cells = (0..cols * rows).map(|i| {
            let (x, y) = (i % cols * GX, i / cols * GY);
            let at: [usize; GX * GY] = std::array::from_fn(|k| (y + k / GX) * w + x + k % GX);
            let ink = at.map(|p| light[p]);
            let mut colour = [0.0f32; 3];
            for p in at {
                for (c, s) in colour.iter_mut().zip(samples[p]) {
                    *c += s / at.len() as f32;
                }
            }
            let light = ink.iter().sum::<f32>() / ink.len() as f32;
            Cell { c: character(ink), ink: over(colour), paper: under(colour), light }
        });
        Drawing { cols, rows, cells: cells.collect() }
    }

    /// The mean colour of one box of a `w` by `h` grid laid over the picture.
    fn mean(&self, x: usize, y: usize, w: usize, h: usize) -> [f32; 3] {
        let span = |i: usize, n: usize, size: usize| {
            let from = (i * size / n).min(size - 1);
            from..((i + 1) * size / n).clamp(from + 1, size)
        };
        let (xs, ys) = (span(x, w, self.width), span(y, h, self.height));
        let n = (xs.len() * ys.len()) as f32;
        let mut sum = [0.0; 3];
        for y in ys {
            for p in &self.pixels[y * self.width + xs.start..y * self.width + xs.end] {
                for (s, v) in sum.iter_mut().zip(p) {
                    *s += v / n;
                }
            }
        }
        sum
    }
}

fn luminance([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Uses the whole range from dark to light, leaving out the few most extreme samples.
fn stretch(light: Vec<f32>) -> Vec<f32> {
    let mut sorted = light.clone();
    sorted.sort_by(f32::total_cmp);
    let (lo, hi) = (sorted[sorted.len() / 50], sorted[sorted.len() - 1 - sorted.len() / 50]);
    if hi - lo < 0.02 {
        return light;
    }
    light.into_iter().map(|v| ((v - lo) / (hi - lo)).clamp(0.0, 1.0)).collect()
}

/// Pushes every sample away from the mean of its neighbourhood, so that outlines survive so few characters.
fn sharpen(light: &[f32], w: usize, h: usize) -> Vec<f32> {
    const REACH: usize = 3;
    const STRENGTH: f32 = 0.5;
    let around = |i: usize, n: usize| i.saturating_sub(REACH)..(i + REACH + 1).min(n);
    let mean = |values: &mut dyn Iterator<Item = f32>, n: usize| values.sum::<f32>() / n as f32;
    let across: Vec<f32> = (0..w * h)
        .map(|i| {
            let xs = around(i % w, w);
            mean(&mut xs.clone().map(|x| light[i / w * w + x]), xs.len())
        })
        .collect();
    (0..w * h)
        .map(|i| {
            let ys = around(i / w, h);
            let blurred = mean(&mut ys.clone().map(|y| across[y * w + i % w]), ys.len());
            (light[i] + STRENGTH * (light[i] - blurred)).clamp(0.0, 1.0)
        })
        .collect()
}

/// The character whose ink is nearest to what is wanted at each of the twelve points.
fn character(ink: [f32; GX * GY]) -> char {
    // About as much ink as the fullest characters have.
    const FULL: f32 = 125.0;
    let want = ink.map(|v| v.powf(1.3) * FULL);
    let mean = want.iter().sum::<f32>();
    let miss = |shape: &[u8; GX * GY]| {
        let mut points = 0.0;
        let mut sum = 0.0;
        for (w, s) in want.iter().zip(shape) {
            points += (w - *s as f32).powi(2);
            sum += *s as f32;
        }
        points + 0.06 * (mean - sum).powi(2)
    };
    let best = SHAPES.iter().enumerate().min_by(|a, b| miss(a.1).total_cmp(&miss(b.1)));
    (b' ' + best.map_or(0, |(i, _)| i as u8)) as char
}

/// The colours to print in and to print on, which together come to about the picture's own.
pub fn over(colour: [f32; 3]) -> [u8; 3] {
    colour.map(|c| ((c * 1.25 + 0.07) * 255.0).clamp(0.0, 255.0) as u8)
}
pub fn under(colour: [f32; 3]) -> [u8; 3] {
    colour.map(|c| (c * 0.6 * 255.0).clamp(0.0, 255.0) as u8)
}

/// How much ink each character from space to `~` has at the twelve points, 0 to 255: the mean of DejaVu Sans Mono and
/// Liberation Mono.
#[rustfmt::skip]
const SHAPES: [[u8; GX * GY]; 95] = [
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 33, 0, 0, 110, 0, 0, 59, 0, 0, 6, 0],
    [29, 45, 17, 32, 59, 16, 0, 0, 0, 0, 0, 0],
    [0, 18, 19, 66, 112, 89, 98, 105, 31, 4, 5, 0],
    [16, 50, 12, 83, 122, 43, 50, 121, 90, 2, 27, 0],
    [35, 12, 14, 91, 118, 41, 43, 89, 89, 0, 3, 5],
    [16, 62, 4, 98, 73, 27, 106, 108, 100, 3, 12, 6],
    [0, 46, 0, 0, 53, 0, 0, 0, 0, 0, 0, 0],
    [0, 48, 1, 15, 96, 0, 12, 101, 0, 0, 50, 1],
    [5, 44, 0, 0, 107, 4, 0, 110, 2, 5, 47, 0],
    [10, 45, 7, 30, 107, 22, 0, 5, 0, 0, 0, 0],
    [0, 3, 0, 24, 102, 20, 23, 86, 20, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 11, 61, 0, 13, 35, 0],
    [0, 0, 0, 5, 25, 2, 7, 40, 2, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 60, 0, 0, 7, 0],
    [0, 6, 37, 0, 96, 14, 55, 45, 0, 23, 0, 0],
    [20, 65, 12, 115, 52, 112, 93, 66, 82, 1, 13, 0],
    [9, 50, 0, 24, 121, 0, 26, 129, 30, 4, 12, 7],
    [31, 65, 15, 19, 48, 79, 71, 102, 26, 8, 12, 6],
    [32, 65, 15, 18, 81, 81, 48, 60, 90, 7, 14, 0],
    [0, 33, 14, 40, 118, 49, 64, 104, 72, 0, 3, 2],
    [35, 58, 18, 98, 73, 36, 45, 58, 86, 8, 13, 0],
    [13, 65, 20, 124, 69, 50, 93, 55, 91, 1, 14, 0],
    [38, 58, 35, 3, 81, 35, 3, 100, 0, 2, 4, 0],
    [24, 63, 17, 101, 77, 87, 103, 55, 94, 2, 15, 1],
    [25, 66, 11, 118, 34, 119, 44, 96, 72, 5, 12, 0],
    [0, 0, 0, 0, 67, 0, 0, 60, 0, 0, 7, 0],
    [0, 0, 0, 0, 67, 0, 0, 72, 0, 5, 43, 0],
    [0, 0, 2, 56, 72, 41, 30, 59, 43, 0, 0, 0],
    [0, 0, 0, 48, 63, 41, 48, 63, 41, 0, 0, 0],
    [2, 0, 0, 48, 74, 46, 51, 57, 25, 0, 0, 0],
    [28, 66, 17, 21, 62, 66, 0, 73, 0, 0, 6, 0],
    [17, 30, 20, 107, 99, 116, 108, 91, 83, 25, 52, 14],
    [0, 49, 0, 57, 131, 35, 111, 58, 102, 6, 0, 6],
    [42, 60, 15, 127, 78, 99, 112, 56, 101, 8, 11, 1],
    [15, 66, 26, 121, 5, 18, 91, 58, 42, 0, 13, 4],
    [44, 56, 6, 118, 17, 113, 114, 65, 78, 8, 7, 0],
    [40, 60, 32, 125, 68, 30, 111, 52, 32, 7, 12, 7],
    [35, 60, 35, 118, 72, 33, 101, 3, 0, 6, 0, 0],
    [18, 67, 24, 123, 27, 49, 95, 61, 102, 0, 14, 3],
    [33, 0, 33, 130, 66, 122, 104, 0, 104, 6, 0, 6],
    [32, 65, 25, 2, 119, 2, 27, 132, 21, 6, 12, 5],
    [3, 58, 20, 0, 50, 70, 50, 91, 43, 6, 12, 0],
    [33, 3, 35, 131, 128, 14, 107, 51, 71, 6, 0, 7],
    [33, 0, 0, 117, 0, 0, 104, 52, 32, 6, 12, 8],
    [48, 3, 44, 133, 128, 117, 92, 20, 93, 5, 0, 5],
    [45, 2, 30, 124, 84, 110, 97, 68, 108, 6, 1, 7],
    [22, 68, 14, 123, 5, 120, 100, 59, 89, 1, 14, 0],
    [40, 60, 18, 123, 53, 114, 105, 20, 3, 6, 0, 0],
    [21, 68, 14, 123, 5, 120, 99, 71, 89, 1, 43, 33],
    [44, 59, 16, 127, 75, 92, 106, 40, 79, 6, 0, 6],
    [26, 65, 23, 97, 67, 36, 53, 62, 96, 5, 15, 1],
    [52, 65, 44, 4, 119, 3, 0, 104, 0, 0, 6, 0],
    [33, 0, 33, 117, 0, 117, 100, 55, 91, 1, 14, 0],
    [34, 0, 34, 108, 28, 94, 21, 149, 7, 0, 8, 0],
    [32, 0, 32, 107, 99, 106, 114, 94, 92, 6, 1, 5],
    [35, 0, 34, 38, 147, 28, 80, 65, 68, 6, 0, 6],
    [35, 0, 35, 56, 120, 41, 0, 104, 0, 0, 6, 0],
    [38, 60, 44, 4, 87, 41, 90, 85, 37, 8, 12, 9],
    [3, 77, 9, 5, 104, 0, 5, 104, 0, 2, 82, 9],
    [42, 1, 0, 36, 74, 0, 0, 68, 32, 0, 3, 19],
    [15, 73, 0, 0, 109, 0, 0, 109, 0, 15, 77, 0],
    [0, 47, 0, 60, 58, 46, 4, 0, 4, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 4, 4, 4, 44, 44, 39],
    [6, 41, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 49, 93, 61, 103, 81, 102, 4, 11, 5],
    [49, 0, 0, 120, 62, 77, 107, 48, 89, 5, 12, 1],
    [0, 0, 0, 73, 64, 36, 87, 51, 33, 0, 13, 4],
    [0, 0, 49, 86, 61, 110, 99, 51, 98, 2, 11, 5],
    [0, 0, 0, 87, 89, 75, 100, 75, 47, 0, 15, 5],
    [1, 64, 31, 41, 136, 29, 6, 90, 0, 0, 5, 0],
    [0, 0, 0, 86, 61, 89, 97, 53, 111, 32, 73, 39],
    [49, 0, 0, 118, 61, 76, 96, 0, 97, 5, 0, 5],
    [0, 36, 0, 24, 106, 0, 29, 122, 27, 7, 12, 7],
    [0, 36, 0, 22, 116, 0, 0, 109, 0, 38, 77, 0],
    [49, 0, 0, 111, 73, 32, 99, 74, 49, 5, 0, 6],
    [29, 59, 0, 0, 109, 0, 0, 107, 24, 0, 6, 5],
    [0, 0, 0, 99, 114, 90, 88, 88, 88, 5, 5, 5],
    [0, 0, 0, 95, 61, 76, 96, 0, 97, 5, 0, 5],
    [0, 0, 0, 83, 63, 74, 95, 49, 86, 1, 14, 0],
    [0, 0, 0, 99, 62, 77, 121, 48, 89, 66, 12, 1],
    [0, 0, 0, 84, 61, 91, 98, 50, 113, 1, 11, 66],
    [0, 0, 0, 53, 91, 40, 50, 46, 0, 2, 3, 0],
    [0, 0, 0, 71, 89, 25, 40, 90, 69, 5, 14, 0],
    [3, 21, 0, 52, 126, 20, 12, 112, 18, 0, 7, 5],
    [0, 0, 0, 87, 0, 87, 95, 48, 99, 2, 11, 5],
    [0, 0, 0, 89, 15, 80, 29, 142, 13, 0, 7, 0],
    [0, 0, 0, 84, 44, 84, 105, 102, 89, 5, 2, 3],
    [0, 0, 0, 53, 84, 40, 54, 100, 42, 6, 0, 6],
    [0, 0, 0, 85, 14, 79, 20, 153, 13, 36, 53, 0],
    [0, 0, 0, 29, 107, 45, 63, 96, 21, 6, 12, 5],
    [0, 56, 24, 12, 106, 0, 20, 110, 0, 0, 66, 24],
    [0, 45, 0, 0, 101, 0, 0, 101, 0, 0, 66, 0],
    [31, 49, 0, 0, 109, 8, 0, 115, 14, 31, 59, 0],
    [0, 0, 0, 29, 35, 19, 19, 29, 21, 0, 0, 0],
];

#[cfg(test)]
mod tests {
    use super::*;

    fn art(width: usize, height: usize, f: impl Fn(usize, usize) -> [f32; 3]) -> Art {
        Art { width, height, pixels: (0..width * height).map(|i| f(i % width, i / width)).collect() }
    }

    #[test]
    fn fills_the_space_and_keeps_its_proportions() {
        let a = art(512, 384, |_, _| [0.5; 3]);
        let size = |c, r| {
            let d = a.draw(c, r);
            assert_eq!(d.cells.len(), d.cols * d.rows);
            (d.cols, d.rows)
        };
        assert_eq!(size(80, 23), (61, 23));
        assert_eq!(size(40, 60), (40, 15));
        assert_eq!(size(1, 1), (1, 1));
        assert_eq!(size(0, 9), (0, 0));
    }

    #[test]
    fn dark_is_empty_light_is_full_and_colour_is_kept() {
        let d = art(80, 40, |x, _| if x < 40 { [0.0; 3] } else { [0.9, 0.3, 0.1] }).draw(40, 10);
        let (dark, light) = (d.cells[2], d.cells[d.cols - 3]);
        let (full, [r, g, b]) = (light.c, light.ink);
        assert_eq!((dark.c, dark.paper), (' ', [0; 3]));
        assert!(full.is_ascii_graphic() && !".,'`:".contains(full), "{full}");
        assert!(r > 200 && r > g && g > b);
    }

    #[test]
    fn characters_follow_shapes() {
        let (o, i) = (0.0, 0.8);
        assert!("_.,".contains(character([o, o, o, o, o, o, o, o, o, i, i, i])), "low");
        assert!("\"'^*`~".contains(character([i, i, i, o, o, o, o, o, o, o, o, o])), "high");
    }
}
