//! Output scale and pixel size math.

/// Scale in 120ths: the fractional-scale value when the compositor sent one,
/// otherwise the integer `wl_output` scale (at least 1).
pub fn scale_120(fractional: Option<u32>, integer: i32) -> u32 {
    match fractional {
        Some(f) if f > 0 => f,
        _ => (integer.max(1) as u32) * 120,
    }
}

/// Buffer size in pixels for a logical size and a scale in 120ths (rounded, at least 1x1).
pub fn pixel_size(logical_w: u32, logical_h: u32, scale_120: u32) -> (u32, u32) {
    let px = |v: u32| ((v as u64 * scale_120 as u64 + 60) / 120).max(1) as u32;
    (px(logical_w), px(logical_h))
}
