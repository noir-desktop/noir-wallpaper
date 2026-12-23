//! JSON-line commands read from stdin and events written to stdout.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::fit::{Fit, Rgb, parse_color};

const MAX_FADE_MS: u64 = 5000;
const DEFAULT_BACKGROUND: Rgb = Rgb(0x0B, 0x0B, 0x0C);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Set {
        path: PathBuf,
        fit: Fit,
        background: Rgb,
        fade_ms: u64,
    },
    Hide,
    Show,
    Quit,
}

pub fn parse_command(line: &str) -> Result<Command, String> {
    let v: Value = serde_json::from_str(line.trim()).map_err(|e| format!("invalid json: {e}"))?;
    let cmd = v
        .get("cmd")
        .and_then(Value::as_str)
        .ok_or("missing \"cmd\"")?;
    match cmd {
        "hide" => Ok(Command::Hide),
        "show" => Ok(Command::Show),
        "quit" => Ok(Command::Quit),
        "set" => {
            let path = v
                .get("path")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .ok_or("set needs \"path\"")?;
            let fit = match v.get("fit") {
                None => Fit::Fill,
                Some(f) => f
                    .as_str()
                    .and_then(Fit::parse)
                    .ok_or("\"fit\" must be fill, fit, center or tile")?,
            };
            let background = match v.get("background") {
                None => DEFAULT_BACKGROUND,
                Some(b) => b
                    .as_str()
                    .and_then(parse_color)
                    .ok_or("\"background\" must be #RRGGBB")?,
            };
            let fade_ms = match v.get("fade_ms") {
                None => 0,
                Some(f) => f
                    .as_u64()
                    .ok_or("\"fade_ms\" must be a non-negative integer")?
                    .min(MAX_FADE_MS),
            };
            Ok(Command::Set {
                path: PathBuf::from(path),
                fit,
                background,
                fade_ms,
            })
        }
        other => Err(format!("unknown command: {other}")),
    }
}

pub fn error_event(message: &str) -> String {
    json!({"event": "error", "message": message}).to_string()
}

pub fn context_menu_event(output: &str, x: i32, y: i32) -> String {
    json!({"event": "context_menu", "output": output, "x": x, "y": y}).to_string()
}
