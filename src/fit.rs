//! Decode an image file and fit it into an opaque BGRA buffer.
//!
//! The buffer byte order is `[b, g, r, a]`, which is `Xrgb8888` on little-endian
//! machines (the alpha byte is always 255).

use image::{DynamicImage, RgbaImage, imageops::FilterType};
use std::path::Path;

const FILTER: FilterType = FilterType::CatmullRom;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Fill,
    Fit,
    Center,
    Tile,
}

#[derive(Debug)]
pub enum Error {
    Unsupported(String),
    Decode(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unsupported(m) | Error::Decode(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

/// Output pixels in BGRA order, `width * height * 4` bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Buffer {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Fit {
    pub fn parse(s: &str) -> Option<Fit> {
        match s {
            "fill" => Some(Fit::Fill),
            "fit" => Some(Fit::Fit),
            "center" => Some(Fit::Center),
            "tile" => Some(Fit::Tile),
            _ => None,
        }
    }
}

/// Parse `#RRGGBB` or `RRGGBB`.
pub fn parse_color(s: &str) -> Option<Rgb> {
    let h = s.strip_prefix('#').unwrap_or(s);
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

pub fn decode(path: &Path) -> Result<DynamicImage, Error> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if ext == "svg" || ext == "svgz" {
        return Err(Error::Unsupported("unsupported format: svg".into()));
    }
    image::open(path).map_err(|e| Error::Decode(format!("cannot decode image: {e}")))
}

/// A buffer of one color.
pub fn solid(bg: Rgb, width: u32, height: u32) -> Buffer {
    let (width, height) = (width.max(1), height.max(1));
    let mut data = vec![0u8; (width * height * 4) as usize];
    for px in data.chunks_exact_mut(4) {
        px.copy_from_slice(&[bg.2, bg.1, bg.0, 255]);
    }
    Buffer {
        width,
        height,
        data,
    }
}

/// Fit `img` into a `width` x `height` buffer. Takes the image by value so the
/// decoded source is dropped before this function returns.
pub fn fit_image(img: DynamicImage, fit: Fit, bg: Rgb, width: u32, height: u32) -> Buffer {
    let (width, height) = (width.max(1), height.max(1));
    let mut canvas = vec![0u8; (width * height * 4) as usize];
    for px in canvas.chunks_exact_mut(4) {
        px.copy_from_slice(&[bg.2, bg.1, bg.0, 255]);
    }

    match fit {
        Fit::Fill => {
            let src = img.resize_to_fill(width, height, FILTER).into_rgba8();
            drop(img);
            blit(&mut canvas, width, height, &src, 0, 0, bg);
        }
        Fit::Fit => {
            let src = img.resize(width, height, FILTER).into_rgba8();
            drop(img);
            let x = (width as i64 - src.width() as i64) / 2;
            let y = (height as i64 - src.height() as i64) / 2;
            blit(&mut canvas, width, height, &src, x, y, bg);
        }
        Fit::Center => {
            let src = img.into_rgba8();
            let x = (width as i64 - src.width() as i64) / 2;
            let y = (height as i64 - src.height() as i64) / 2;
            blit(&mut canvas, width, height, &src, x, y, bg);
        }
        Fit::Tile => {
            let src = img.into_rgba8();
            let (sw, sh) = (src.width().max(1), src.height().max(1));
            let mut ty = 0;
            while ty < height as i64 {
                let mut tx = 0;
                while tx < width as i64 {
                    blit(&mut canvas, width, height, &src, tx, ty, bg);
                    tx += sw as i64;
                }
                ty += sh as i64;
            }
        }
    }

    Buffer {
        width,
        height,
        data: canvas,
    }
}

/// Copy `src` into `canvas` at offset `(ox, oy)`, clipping and flattening alpha over `bg`.
fn blit(canvas: &mut [u8], cw: u32, ch: u32, src: &RgbaImage, ox: i64, oy: i64, bg: Rgb) {
    let (sw, sh) = (src.width() as i64, src.height() as i64);
    let x0 = ox.max(0);
    let x1 = (ox + sw).min(cw as i64);
    let y0 = oy.max(0);
    let y1 = (oy + sh).min(ch as i64);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let raw = src.as_raw();
    for y in y0..y1 {
        let srow = ((y - oy) * sw) as usize * 4;
        let drow = (y * cw as i64) as usize * 4;
        for x in x0..x1 {
            let s = srow + ((x - ox) as usize) * 4;
            let d = drow + (x as usize) * 4;
            let a = raw[s + 3] as u32;
            let blend = |c: u8, b: u8| ((c as u32 * a + b as u32 * (255 - a) + 127) / 255) as u8;
            canvas[d] = blend(raw[s + 2], bg.2);
            canvas[d + 1] = blend(raw[s + 1], bg.1);
            canvas[d + 2] = blend(raw[s], bg.0);
            canvas[d + 3] = 255;
        }
    }
}
