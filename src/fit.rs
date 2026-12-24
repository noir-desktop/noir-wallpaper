//! Decode an image file and fit it into an opaque BGRA buffer.
//!
//! The buffer byte order is `[b, g, r, a]`, which is `Xrgb8888` on little-endian
//! machines (the alpha byte is always 255).

use fast_image_resize::images::{Image as FirImage, ImageRef};
use fast_image_resize::{FilterType as FirFilter, PixelType, ResizeAlg, ResizeOptions, Resizer};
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
    // Guess the format from the file content: many downloaded wallpapers carry
    // the wrong extension (a PNG named .jpg).
    let fail = |e: &dyn std::fmt::Display| Error::Decode(format!("cannot decode image: {e}"));
    image::ImageReader::open(path)
        .map_err(|e| fail(&e))?
        .with_guessed_format()
        .map_err(|e| fail(&e))?
        .decode()
        .map_err(|e| fail(&e))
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
    let rgba = img.into_rgba8();
    fit_rgba(&rgba, fit, bg, width, height)
}

/// Same as [`fit_image`] for a decoded image that several outputs share, so the
/// source is decoded once and fitted to each output size in parallel.
pub fn fit_rgba(src: &RgbaImage, fit: Fit, bg: Rgb, width: u32, height: u32) -> Buffer {
    let (width, height) = (width.max(1), height.max(1));
    let mut canvas = solid(bg, width, height).data;
    let (sw, sh) = (src.width().max(1), src.height().max(1));

    match fit {
        Fit::Fill => {
            // Scale to cover the output, then keep the centered crop: resize only the
            // part of the source that stays visible.
            let scale = (width as f64 / sw as f64).max(height as f64 / sh as f64);
            let (cw, ch) = (width as f64 / scale, height as f64 / scale);
            let crop = ((sw as f64 - cw) / 2.0, (sh as f64 - ch) / 2.0, cw, ch);
            let out = resize(src, width, height, Some(crop));
            blit(&mut canvas, width, height, &out, 0, 0, bg);
        }
        Fit::Fit => {
            let scale = (width as f64 / sw as f64).min(height as f64 / sh as f64);
            let dw = ((sw as f64 * scale).round() as u32).clamp(1, width);
            let dh = ((sh as f64 * scale).round() as u32).clamp(1, height);
            let out = resize(src, dw, dh, None);
            let x = (width as i64 - dw as i64) / 2;
            let y = (height as i64 - dh as i64) / 2;
            blit(&mut canvas, width, height, &out, x, y, bg);
        }
        Fit::Center => {
            let x = (width as i64 - sw as i64) / 2;
            let y = (height as i64 - sh as i64) / 2;
            blit(&mut canvas, width, height, src, x, y, bg);
        }
        Fit::Tile => {
            let mut ty = 0;
            while ty < height as i64 {
                let mut tx = 0;
                while tx < width as i64 {
                    blit(&mut canvas, width, height, src, tx, ty, bg);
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

/// Resize `src` to `dw` x `dh`, optionally from a crop box `(left, top, width, height)`
/// in source pixels. Uses SIMD convolution; falls back to the slower `image` resize
/// if that fails, so a resize never aborts the daemon.
fn resize(src: &RgbaImage, dw: u32, dh: u32, crop: Option<(f64, f64, f64, f64)>) -> RgbaImage {
    let fast = || -> Option<RgbaImage> {
        let view = ImageRef::new(src.width(), src.height(), src.as_raw(), PixelType::U8x4).ok()?;
        let mut dst = FirImage::new(dw, dh, PixelType::U8x4);
        let mut opts =
            ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FirFilter::CatmullRom));
        if let Some((l, t, w, h)) = crop {
            opts = opts.crop(l, t, w, h);
        }
        Resizer::new().resize(&view, &mut dst, &opts).ok()?;
        RgbaImage::from_raw(dw, dh, dst.into_vec())
    };
    fast().unwrap_or_else(|| {
        let img = DynamicImage::ImageRgba8(src.clone());
        match crop {
            Some(_) => img.resize_to_fill(dw, dh, FILTER).into_rgba8(),
            None => img.resize_exact(dw, dh, FILTER).into_rgba8(),
        }
    })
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
