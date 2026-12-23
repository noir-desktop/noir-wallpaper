use noir_wallpaper::geometry::{pixel_size, scale_120};

#[test]
fn fractional_scale_wins_over_integer() {
    assert_eq!(scale_120(Some(150), 1), 150);
    assert_eq!(scale_120(None, 2), 240);
    assert_eq!(scale_120(None, 0), 120);
    assert_eq!(scale_120(Some(0), 2), 240);
}

#[test]
fn pixel_size_is_logical_times_scale() {
    assert_eq!(pixel_size(1920, 1080, 120), (1920, 1080));
    assert_eq!(pixel_size(1920, 1080, 240), (3840, 2160));
    assert_eq!(pixel_size(1707, 960, 150), (2134, 1200));
    assert_eq!(pixel_size(0, 0, 120), (1, 1));
}
