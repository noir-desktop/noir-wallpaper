use noir_wallpaper::command::{Command, context_menu_event, error_event, parse_command};
use noir_wallpaper::fit::{Fit, Rgb};
use std::path::PathBuf;

#[test]
fn parses_set_with_all_fields() {
    let line =
        r##"{"cmd":"set","path":"/p/a.jpg","fit":"fit","background":"#0B0B0C","fade_ms":400}"##;
    assert_eq!(
        parse_command(line).unwrap(),
        Command::Set {
            path: PathBuf::from("/p/a.jpg"),
            fit: Fit::Fit,
            background: Rgb(0x0B, 0x0B, 0x0C),
            fade_ms: 400,
        }
    );
}

#[test]
fn set_defaults_fit_background_and_fade() {
    match parse_command(r#"{"cmd":"set","path":"/p/a.jpg"}"#).unwrap() {
        Command::Set { fit, fade_ms, .. } => {
            assert_eq!(fit, Fit::Fill);
            assert_eq!(fade_ms, 0);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn set_rejects_bad_fields() {
    assert!(parse_command(r#"{"cmd":"set"}"#).is_err());
    assert!(parse_command(r#"{"cmd":"set","path":"/a.jpg","fit":"zoom"}"#).is_err());
    assert!(parse_command(r#"{"cmd":"set","path":"/a.jpg","background":"red"}"#).is_err());
    assert!(parse_command(r#"{"cmd":"set","path":"/a.jpg","fade_ms":-1}"#).is_err());
}

#[test]
fn fade_is_capped() {
    match parse_command(r#"{"cmd":"set","path":"/a.jpg","fade_ms":999999}"#).unwrap() {
        Command::Set { fade_ms, .. } => assert_eq!(fade_ms, 5000),
        other => panic!("{other:?}"),
    }
}

#[test]
fn parses_simple_commands() {
    assert_eq!(parse_command(r#"{"cmd":"hide"}"#).unwrap(), Command::Hide);
    assert_eq!(parse_command(r#"{"cmd":"show"}"#).unwrap(), Command::Show);
    assert_eq!(parse_command(r#"{"cmd":"quit"}"#).unwrap(), Command::Quit);
}

#[test]
fn malformed_lines_are_errors() {
    assert!(parse_command("not json").is_err());
    assert!(parse_command("").is_err());
    assert!(parse_command(r#"{"cmd":"dance"}"#).is_err());
    assert!(parse_command(r#"{"nocmd":1}"#).is_err());
}

#[test]
fn events_are_json_lines() {
    let e: serde_json::Value = serde_json::from_str(&error_event("bad \"x\"")).unwrap();
    assert_eq!(e["event"], "error");
    assert_eq!(e["message"], "bad \"x\"");
    let m: serde_json::Value = serde_json::from_str(&context_menu_event("DP-1", 10, 20)).unwrap();
    assert_eq!(m["event"], "context_menu");
    assert_eq!(m["output"], "DP-1");
    assert_eq!((m["x"].as_i64(), m["y"].as_i64()), (Some(10), Some(20)));
}

#[test]
fn parses_color() {
    assert_eq!(
        parse_command(r##"{"cmd":"color","background":"#112233","fade_ms":200}"##).unwrap(),
        Command::Color {
            background: Rgb(0x11, 0x22, 0x33),
            fade_ms: 200
        }
    );
    assert!(parse_command(r#"{"cmd":"color"}"#).is_err());
    assert!(parse_command(r#"{"cmd":"color","background":"blue"}"#).is_err());
}
