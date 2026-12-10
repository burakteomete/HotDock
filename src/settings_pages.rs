//! The settings window's pages, built into the exe and served to its WebView from memory.

const INDEX: &str = include_str!("settings_ui/index.html");
const STYLE: &str = include_str!("settings_ui/app.css");
const SCRIPT: &str = include_str!("settings_ui/app.js");
static LOGO: &[u8] = include_bytes!("../assets/settings/logo.png");
static FLAME: &[u8] = include_bytes!("../assets/settings/flame.png");

/// Pictures of the widgets as the dock draws them (taken by the test program, at 125%), for
/// the Gallery and the Widgets page: each as it is, and widened where it widens.
static WIDGET_PICTURES: [(&str, &[u8]); 12] = [
    ("media", include_bytes!("../assets/settings/widgets/media.png")),
    ("media-wide", include_bytes!("../assets/settings/widgets/media-wide.png")),
    ("claude", include_bytes!("../assets/settings/widgets/claude.png")),
    ("claude-wide", include_bytes!("../assets/settings/widgets/claude-wide.png")),
    ("system", include_bytes!("../assets/settings/widgets/system.png")),
    ("system-wide", include_bytes!("../assets/settings/widgets/system-wide.png")),
    ("github", include_bytes!("../assets/settings/widgets/github.png")),
    ("github-wide", include_bytes!("../assets/settings/widgets/github-wide.png")),
    ("tray", include_bytes!("../assets/settings/widgets/tray.png")),
    ("status", include_bytes!("../assets/settings/widgets/status.png")),
    ("clock", include_bytes!("../assets/settings/widgets/clock.png")),
    ("battery", include_bytes!("../assets/settings/widgets/battery.png")),
];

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
        other => {
            let name = other.strip_prefix("widgets/")?.strip_suffix(".png")?;
            let (_, bytes) = WIDGET_PICTURES.iter().find(|(known, _)| *known == name)?;
            (*bytes, "image/png")
        }
    })
}
