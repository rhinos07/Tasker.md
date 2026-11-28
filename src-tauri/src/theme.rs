//! Omarchy-Theme: übernimmt Farben und Eckenradius des Desktops und folgt jedem Wechsel (SPEC 6).
//!
//! Die Farben kommen aus `~/.local/state/omarchy/current/theme/colors.toml`, der Radius von Hyprland.
//! Ohne Omarchy (Windows, macOS, andere Linux-Desktops) bleibt es bei den Farben aus `styles.css`.
//!
//! Aus dem Theme kommen nur die Grundfarben. Flächen, Linien und Nebentext werden daraus gemischt,
//! weil z. B. `muted` in vielen Themes als Schriftfarbe zu blass ist.

use notify_debouncer_mini::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_mini::{new_debouncer, DebounceEventResult, Debouncer};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// Name des Ereignisses, auf das die Oberfläche hört. Nutzlast: [`Theme`].
pub const EVENT: &str = "theme-changed";
const DEBOUNCE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Theme {
    /// `dark` oder `light`, für Bedienelemente der WebView (Datumsfeld, Scrollbalken)
    scheme: &'static str,
    /// CSS-Variablen ohne `--`
    vars: BTreeMap<&'static str, String>,
}

#[derive(Default)]
pub struct ThemeState {
    current: Mutex<Option<Theme>>,
    watcher: Mutex<Option<Debouncer<RecommendedWatcher>>>,
}

#[tauri::command]
pub fn get_theme(state: tauri::State<'_, ThemeState>) -> Option<Theme> {
    state.current.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Lädt das Theme und beobachtet es. Ohne Omarchy passiert nichts.
pub fn start(app: &AppHandle) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let Ok(home) = app.path().home_dir() else { return };
    let dir = home.join(".local/state/omarchy/current");
    if !dir.is_dir() {
        return;
    }
    // erst beobachten, dann laden: So geht kein Wechsel dazwischen verloren
    let (handle, watched) = (app.clone(), dir.clone());
    match watch(&dir, move || refresh(&handle, &watched)) {
        Ok(w) => *app.state::<ThemeState>().watcher.lock().unwrap_or_else(|p| p.into_inner()) = Some(w),
        Err(e) => eprintln!("Omarchy-Theme wird nicht beobachtet: {e}"),
    }
    #[cfg(target_os = "linux")]
    {
        let (handle, dir) = (app.clone(), dir.clone());
        std::thread::spawn(move || hyprland::on_config_reload(|| refresh(&handle, &dir)));
    }
    refresh(app, &dir);
}

/// Liest das Theme neu und meldet es, wenn sich etwas geändert hat.
/// Fehlt die Datei (mitten im Wechsel) oder ist sie unbrauchbar, bleibt das bisherige Theme.
fn refresh(app: &AppHandle, dir: &Path) {
    let state = app.state::<ThemeState>();
    // Die Sperre gilt auch beim Lesen, damit kein älterer Stand einen neueren überschreibt
    let mut current = state.current.lock().unwrap_or_else(|p| p.into_inner());
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let Some(mut theme) = load(dir) else { return };
    #[cfg(target_os = "linux")]
    if let Some(r) = hyprland::rounding() {
        theme.set_radius(r);
    }
    if current.as_ref() != Some(&theme) {
        *current = Some(theme.clone());
        let _ = app.emit(EVENT, theme);
    }
}

/// Beobachtet `current` selbst, nicht `current/theme`: Ein Wechsel löscht den Ordner `theme`
/// und benennt einen neuen dorthin um. Ein Watcher darin ginge dabei verloren.
fn watch(dir: &Path, on_change: impl Fn() + Send + 'static) -> Result<Debouncer<RecommendedWatcher>, String> {
    let mut debouncer = new_debouncer(DEBOUNCE, move |res: DebounceEventResult| {
        if res.is_ok() {
            on_change();
        }
    })
    .map_err(|e| e.to_string())?;
    debouncer.watcher().watch(dir, RecursiveMode::NonRecursive).map_err(|e| e.to_string())?;
    Ok(debouncer)
}

fn load(dir: &Path) -> Option<Theme> {
    let file: PathBuf = dir.join("theme/colors.toml");
    Theme::from_colors(&std::fs::read_to_string(file).ok()?)
}

impl Theme {
    fn from_colors(text: &str) -> Option<Self> {
        let values = parse(text);
        let color = |key: &str| values.get(key).and_then(|v| Rgb::parse(v));
        let (bg, fg, accent) = (color("background")?, color("foreground")?, color("accent")?);
        let dark = match values.get("mode").copied() {
            Some("dark") => true,
            Some("light") => false,
            _ => bg.luminance() < fg.luminance(),
        };

        let panel = bg.mix(fg, 0.04);
        let tag = panel.mix(accent, 0.14);
        let muted = bg.mix(fg, 0.65).readable(&[bg, panel], fg, 4.5);
        // Der Akzent bleibt möglichst original: Er prägt das Theme und steht meist fett oder als Fläche
        let accent = accent.readable(&[bg, panel, tag], fg, 3.0);
        let signal = |key, fallback| color(key).unwrap_or(fallback).readable(&[bg, panel], fg, 4.5);
        let warn = signal("yellow", Rgb(0xb7, 0x79, 0x1f));
        let ok = signal("green", Rgb(0x2f, 0x9e, 0x57));
        let alert = color("red").unwrap_or(Rgb(0xc5, 0x30, 0x30));
        let alert_bg = panel.mix(alert, 0.12);
        let alert = alert.readable(&[bg, panel, alert_bg], fg, 4.5);

        let vars = BTreeMap::from([
            ("bg", bg.css()),
            ("panel", panel.css()),
            ("text", fg.css()),
            ("muted", muted.css()),
            ("border", bg.mix(fg, 0.16).css()),
            ("accent", accent.css()),
            ("on-accent", accent.text_on(bg).css()),
            ("warn", warn.css()),
            ("alert", alert.css()),
            ("alert-bg", alert_bg.css()),
            ("ok", ok.css()),
            ("ok-line", ok.alpha(0.45)),
            ("ok-bg", ok.alpha(0.06)),
            ("tag", tag.css()),
        ]);
        Some(Self { scheme: if dark { "dark" } else { "light" }, vars })
    }

    /// Ecken wie die Fenster. Kleine Elemente (Tags, Tasten) höchstens 4 px, sonst werden sie zu Pillen.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn set_radius(&mut self, radius: u32) {
        self.vars.insert("radius-xs", format!("{}px", radius.min(4)));
        for name in ["radius-s", "radius-m", "radius-l", "radius-xl"] {
            self.vars.insert(name, format!("{radius}px"));
        }
    }
}

/// `colors.toml` ist flach (`name = "wert"`), dafür genügt ein Zeilenparser.
fn parse(text: &str) -> HashMap<&str, &str> {
    text.lines()
        .filter_map(|line| {
            let (key, rest) = line.split_once('=')?;
            let rest = rest.trim_start();
            let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (value, _) = rest[1..].split_once(quote)?;
            Some((key.trim(), value))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Rgb(u8, u8, u8);

impl Rgb {
    /// Nur `#rrggbb`: Der Wert landet als CSS in der Oberfläche.
    fn parse(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Self(part(0)?, part(2)?, part(4)?))
    }

    fn css(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }

    fn alpha(self, a: f64) -> String {
        format!("rgba({}, {}, {}, {a})", self.0, self.1, self.2)
    }

    /// Anteil `t` von `other` (0 = nur `self`, 1 = nur `other`)
    fn mix(self, other: Self, t: f64) -> Self {
        let m = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8;
        Self(m(self.0, other.0), m(self.1, other.1), m(self.2, other.2))
    }

    /// Relative Helligkeit nach WCAG
    fn luminance(self) -> f64 {
        let c = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * c(self.0) + 0.7152 * c(self.1) + 0.0722 * c(self.2)
    }

    /// Kontrastverhältnis nach WCAG (1 bis 21)
    fn contrast(self, other: Self) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Mischt so wenig `text` wie nötig dazu, bis der Kontrast auf allen Flächen reicht.
    /// Schafft das auch `text` nicht, ist das die Grenze des Themes.
    fn readable(self, surfaces: &[Self], text: Self, min: f64) -> Self {
        (0..=20)
            .map(|i| self.mix(text, f64::from(i) / 20.0))
            .find(|c| surfaces.iter().all(|s| c.contrast(*s) >= min))
            .unwrap_or(text)
    }

    /// Schriftfarbe auf dieser Fläche: der Hintergrund des Themes, sonst Schwarz oder Weiß
    fn text_on(self, preferred: Self) -> Self {
        let (black, white) = (Self(0, 0, 0), Self(255, 255, 255));
        if self.contrast(preferred) >= 4.5 {
            preferred
        } else if self.contrast(black) >= self.contrast(white) {
            black
        } else {
            white
        }
    }
}

/// Hyprland über seine Sockets, ohne `hyprctl` zu starten.
#[cfg(target_os = "linux")]
mod hyprland {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::time::Duration;

    fn socket(name: &str) -> Option<PathBuf> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
        let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
        Some(PathBuf::from(runtime).join("hypr").join(instance).join(name))
    }

    /// Wirksamer Eckenradius der Fenster, egal ob aus dem Theme oder eigenen Einstellungen
    pub fn rounding() -> Option<u32> {
        let mut s = UnixStream::connect(socket(".socket.sock")?).ok()?;
        let timeout = Some(Duration::from_millis(500));
        s.set_read_timeout(timeout).ok()?;
        s.set_write_timeout(timeout).ok()?;
        s.write_all(b"j/getoption decoration:rounding").ok()?;
        let mut answer = String::new();
        s.read_to_string(&mut answer).ok()?;
        parse_rounding(&answer)
    }

    pub(super) fn parse_rounding(answer: &str) -> Option<u32> {
        let v: serde_json::Value = serde_json::from_str(answer).ok()?;
        v.get("int")?.as_u64()?.try_into().ok()
    }

    /// Blockiert und ruft `on_reload` nach jedem Neuladen der Konfiguration auf, bis Hyprland endet.
    pub fn on_config_reload(on_reload: impl Fn()) {
        let Some(stream) = socket(".socket2.sock").and_then(|p| UnixStream::connect(p).ok()) else { return };
        // zeilenweise als Bytes: Fenstertitel in anderen Ereignissen sind nicht immer gültiges UTF-8
        for line in BufReader::new(stream).split(b'\n') {
            match line {
                Ok(l) if l.starts_with(b"configreloaded>>") => on_reload(),
                Ok(_) => {}
                Err(_) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const TOKYO_NIGHT: &str = r##"
mode = "dark"

accent = "#7aa2f7"  # Kommentar
muted = "#414868"
background = "#1a1b26"
foreground = '#a9b1d6'
red = "#f7768e"
yellow = "#e0af68"
green = "#9ece6a"
"##;

    fn var(t: &Theme, name: &str) -> Rgb {
        Rgb::parse(&t.vars[name]).unwrap()
    }

    /// Alle Paare aus Schrift und Fläche, die `styles.css` benutzt
    fn assert_readable(name: &str, t: &Theme) {
        for (text, surface, min) in [
            ("muted", "bg", 4.5),
            ("muted", "panel", 4.5),
            ("warn", "panel", 4.5),
            ("ok", "panel", 4.5),
            ("alert", "panel", 4.5),
            ("alert", "alert-bg", 4.5),
            ("accent", "bg", 3.0),
            ("accent", "panel", 3.0),
            ("accent", "tag", 3.0),
            ("text", "border", 3.0),
            ("on-accent", "accent", 4.5),
        ] {
            let c = var(t, text).contrast(var(t, surface));
            assert!(c >= min, "{name}: {text} auf {surface} hat nur Kontrast {c:.2}");
        }
    }

    #[test]
    fn takes_base_colors_from_theme() {
        let t = Theme::from_colors(TOKYO_NIGHT).unwrap();
        assert_eq!(t.scheme, "dark");
        assert_eq!(t.vars["bg"], "#1a1b26");
        assert_eq!(t.vars["text"], "#a9b1d6");
        assert_eq!(t.vars["accent"], "#7aa2f7");
        assert!(!t.vars.contains_key("radius-m"), "ohne Hyprland gilt der Radius aus styles.css");
        assert_readable("tokyo-night", &t);
    }

    #[test]
    fn light_theme_with_pale_colors_stays_readable() {
        // wie rose-pine: Akzent und Gelb sind auf hellem Grund blass; Modus fehlt und wird erkannt
        let t = Theme::from_colors(
            "accent = \"#56949f\"\nbackground = \"#faf4ed\"\nforeground = \"#575279\"\nyellow = \"#ea9d34\"",
        )
        .unwrap();
        assert_eq!(t.scheme, "light");
        assert_readable("hell", &t);
    }

    #[test]
    fn rejects_incomplete_or_unsafe_values() {
        assert!(Theme::from_colors("").is_none());
        assert!(Theme::from_colors("accent = \"#7aa2f7\"\nbackground = \"#1a1b26\"").is_none());
        for bad in ["red", "#fff", "#12345g", "#1234567", "#ääää", "#fff;}x{"] {
            assert_eq!(Rgb::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn radius_follows_windows_but_small_elements_are_capped() {
        let mut t = Theme::from_colors(TOKYO_NIGHT).unwrap();
        t.set_radius(0);
        assert_eq!((t.vars["radius-xs"].as_str(), t.vars["radius-xl"].as_str()), ("0px", "0px"));
        t.set_radius(14);
        assert_eq!((t.vars["radius-xs"].as_str(), t.vars["radius-xl"].as_str()), ("4px", "14px"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_rounding_answer() {
        let answer = r#"{"option": "decoration:rounding", "int": 8, "set": true }"#;
        assert_eq!(hyprland::parse_rounding(answer), Some(8));
        assert_eq!(hyprland::parse_rounding(r#"{"int": -1}"#), None);
        assert_eq!(hyprland::parse_rounding("no such option"), None);
    }

    /// Alle mitgelieferten Themes, falls Omarchy installiert ist (in der CI nicht)
    #[test]
    fn installed_omarchy_themes_are_readable() {
        let Ok(themes) = std::fs::read_dir("/usr/share/omarchy/themes") else { return };
        for dir in themes.flatten().map(|e| e.path()) {
            let Ok(text) = std::fs::read_to_string(dir.join("colors.toml")) else { continue };
            let name = dir.display().to_string();
            assert_readable(&name, &Theme::from_colors(&text).unwrap_or_else(|| panic!("{name} nicht lesbar")));
        }
    }

    /// Wie `omarchy-theme-set`: Ordner löschen, neuen dorthin umbenennen. Und das mehrmals.
    #[test]
    fn notices_every_theme_switch() {
        let dir = std::env::temp_dir().join(format!("tasker-theme-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("theme")).unwrap();
        std::fs::write(dir.join("theme/colors.toml"), TOKYO_NIGHT).unwrap();

        let (tx, rx) = mpsc::channel();
        let watched = dir.clone();
        let _w = watch(&dir, move || {
            let _ = tx.send(load(&watched).map(|t| t.vars["accent"].clone()));
        })
        .unwrap();

        for accent in ["#ff9f0a", "#82fb9c"] {
            let next = dir.join("next-theme");
            std::fs::create_dir_all(&next).unwrap();
            std::fs::write(next.join("colors.toml"), TOKYO_NIGHT.replace("#7aa2f7", accent)).unwrap();
            std::fs::remove_dir_all(dir.join("theme")).unwrap();
            std::fs::rename(&next, dir.join("theme")).unwrap();
            let seen = std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(3)).ok())
                .any(|a| a.as_deref() == Some(accent));
            assert!(seen, "Wechsel zu {accent} nicht bemerkt");
        }
        drop(_w);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
