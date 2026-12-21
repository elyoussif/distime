use std::path::Path;

pub mod build;
pub mod commands;
pub mod intents;
pub mod params;
pub mod parsers;
pub mod project;
pub mod resolve;
pub mod spec;
pub mod types;
pub mod views;

/// Conservative ceilings. Discord's real limit varies by guild tier; this is
/// the floor every server accepts, checked at LOAD time so an oversized asset
/// is a boot error instead of a failed message at 2am.
pub const MAX_ASSET_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_MESSAGE_BYTES: u64 = 8 * 1024 * 1024;

pub fn json_f64(value: &serde_json::Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_i64().map(|i| i as f64))
}

pub fn mime_for(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "json" => "application/json",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
    .to_string()
}

/// Extend a JSON path. Every walker uses this so spans stay exact.
pub fn sub(path: &[String], seg: impl Into<String>) -> Vec<String> {
    let mut p = path.to_vec();
    p.push(seg.into());
    p
}
