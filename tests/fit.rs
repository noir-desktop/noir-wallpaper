use image::{DynamicImage, Rgba, RgbaImage};
use noir_wallpaper::fit::{Error, Fit, Rgb, decode, fit_image, parse_color};
use std::path::PathBuf;

const BG: Rgb = Rgb(0x0B, 0x0B, 0x0C);

fn split_image(w: u32, h: u32) -> DynamicImage {
    // Left half red, right half blue.
    DynamicImage::ImageRgba8(RgbaImage::from_fn(w, h, |x, _| {
        if x < w / 2 {
            Rgba([255, 0, 0, 255])
        } else {
            Rgba([0, 0, 255, 255])
        }
    }))
}

fn px(buf: &noir_wallpaper::fit::Buffer, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * buf.width + x) * 4) as usize;
    [
        buf.data[i],
        buf.data[i + 1],
        buf.data[i + 2],
        buf.data[i + 3],
    ]
}

// BGRA byte order: [b, g, r, a]
const RED: [u8; 4] = [0, 0, 255, 255];
const BLUE: [u8; 4] = [255, 0, 0, 255];
const BGCOL: [u8; 4] = [0x0C, 0x0B, 0x0B, 255];

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("noir-wp-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn fill_crops_the_center() {
    let buf = fit_image(split_image(200, 100), Fit::Fill, BG, 100, 100);
    assert_eq!((buf.width, buf.height), (100, 100));
    assert_eq!(buf.data.len(), 100 * 100 * 4);
    assert_eq!(px(&buf, 10, 50), RED);
    assert_eq!(px(&buf, 90, 50), BLUE);
}

#[test]
fn fit_letterboxes_with_background() {
    let buf = fit_image(split_image(200, 100), Fit::Fit, BG, 100, 100);
    assert_eq!(px(&buf, 50, 5), BGCOL);
    assert_eq!(px(&buf, 50, 95), BGCOL);
    assert_eq!(px(&buf, 10, 50), RED);
    assert_eq!(px(&buf, 90, 50), BLUE);
}

#[test]
fn center_keeps_size_and_pads() {
    let buf = fit_image(split_image(40, 40), Fit::Center, BG, 100, 100);
    assert_eq!(px(&buf, 5, 5), BGCOL);
    assert_eq!(px(&buf, 35, 50), RED);
    assert_eq!(px(&buf, 65, 50), BLUE);
}

#[test]
fn center_crops_larger_image() {
    let buf = fit_image(split_image(200, 100), Fit::Center, BG, 100, 100);
    assert_eq!(px(&buf, 10, 50), RED);
    assert_eq!(px(&buf, 90, 50), BLUE);
}

#[test]
fn tile_repeats_from_top_left() {
    let src = DynamicImage::ImageRgba8(RgbaImage::from_fn(2, 1, |x, _| {
        if x == 0 {
            Rgba([255, 0, 0, 255])
        } else {
            Rgba([0, 0, 255, 255])
        }
    }));
    let buf = fit_image(src, Fit::Tile, BG, 5, 3);
    assert_eq!(px(&buf, 0, 0), RED);
    assert_eq!(px(&buf, 1, 0), BLUE);
    assert_eq!(px(&buf, 4, 2), RED);
    assert_eq!(px(&buf, 3, 1), BLUE);
}

#[test]
fn alpha_flattens_over_background() {
    let src = DynamicImage::ImageRgba8(RgbaImage::from_pixel(10, 10, Rgba([255, 0, 0, 0])));
    let buf = fit_image(src, Fit::Fill, BG, 10, 10);
    assert_eq!(px(&buf, 5, 5), BGCOL);
}

#[test]
fn corrupt_file_is_an_error() {
    let p = tmp("corrupt.png");
    std::fs::write(&p, b"not an image").unwrap();
    assert!(matches!(decode(&p), Err(Error::Decode(_))));
}

#[test]
fn missing_file_is_an_error() {
    assert!(decode(&tmp("missing.jpg")).is_err());
}

#[test]
fn svg_is_unsupported() {
    match decode(&tmp("a.svg")) {
        Err(Error::Unsupported(m)) => assert!(m.contains("unsupported format")),
        other => panic!("expected unsupported, got {other:?}"),
    }
}

#[test]
fn decodes_a_png() {
    let p = tmp("ok.png");
    split_image(8, 4).save(&p).unwrap();
    let img = decode(&p).unwrap();
    assert_eq!((img.width(), img.height()), (8, 4));
}

#[test]
fn parses_colors() {
    assert_eq!(parse_color("#0B0B0C"), Some(BG));
    assert_eq!(parse_color("0b0b0c"), Some(BG));
    assert_eq!(parse_color("#12"), None);
    assert_eq!(parse_color("#GGGGGG"), None);
}

#[test]
fn solid_fills_every_pixel() {
    let buf = noir_wallpaper::fit::solid(BG, 3, 2);
    assert_eq!((buf.width, buf.height), (3, 2));
    assert_eq!(buf.data.len(), 3 * 2 * 4);
    assert!(buf.data.chunks_exact(4).all(|p| p == BGCOL));
}

#[test]
fn decodes_by_content_not_by_extension() {
    // A PNG saved as .jpg is common in downloaded wallpapers.
    let png = tmp("really-a-png.jpg");
    split_image(8, 4)
        .save_with_format(&png, image::ImageFormat::Png)
        .unwrap();
    let img = decode(&png).unwrap();
    assert_eq!((img.width(), img.height()), (8, 4));
}
