//! The settings window's pages, built into the exe and served to its WebView from memory.

const INDEX: &str = include_str!("settings_ui/index.html");
const STYLE: &str = include_str!("settings_ui/app.css");
const SCRIPT: &str = include_str!("settings_ui/app.js");
static LOGO: &[u8] = include_bytes!("../assets/settings/logo.png");
static FLAME: &[u8] = include_bytes!("../assets/settings/flame.png");

/// The file at `path` (relative to the pages' address) and its type.
pub fn find(path: &str) -> Option<(&'static [u8], &'static str)> {
    let path = path.split(['#', '?']).next().unwrap_or("");
    Some(match path {
        "" | "index.html" => (INDEX.as_bytes(), "text/html; charset=utf-8"),
        "app.css" => (STYLE.as_bytes(), "text/css; charset=utf-8"),
        "app.js" => (SCRIPT.as_bytes(), "text/javascript; charset=utf-8"),
        "logo.png" => (LOGO, "image/png"),
        "flame.png" => (FLAME, "image/png"),
        "Inter.ttf" => (crate::gfx::INTER, "font/ttf"),
        _ => return None,
    })
}
