//! Befehle für die Heute-Ansicht und die Zeitblöcke (SPEC 5.1).
//! Zeitblöcke liegen in `timeblocks.json` im App-Datenordner, nie im Vault.

use crate::{resolve_config, today};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tasker_core::config::TimelineConfig;
use tasker_core::today::{parse_hm, prune_blocks, today_view, CalendarEvent, TimeBlock, TodayView};
use tasker_core::{Index, Scope};
use tauri::Manager;

/// Schützt Lesen-Ändern-Schreiben der Block-Datei vor parallelen Befehlen der App.
/// Gegen andere Prozesse (Kommandozeile) schützt zusätzlich [`lock_file`].
#[derive(Default)]
pub struct BlockLock(Mutex<()>);

/// Sperrt die Block-Datei prozessübergreifend, bis der Rückgabewert verfällt. Gesperrt wird eine Datei
/// daneben: Die Block-Datei selbst wird beim Schreiben ersetzt, eine Sperre darauf ginge verloren.
fn lock_file(blocks: &Path) -> Result<std::fs::File, String> {
    let failed = |_| "Zeitblöcke gesperrt.".to_string();
    if let Some(dir) = blocks.parent() {
        std::fs::create_dir_all(dir).map_err(|_| "App-Datenordner nicht anlegbar.".to_string())?;
    }
    let path = blocks.with_extension("lock");
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).map_err(failed)?;
    match file.lock() {
        // manche Netzlaufwerke kennen keine Sperren; dann bleibt es beim Schutz innerhalb der App
        Err(e) if e.kind() != std::io::ErrorKind::Unsupported => Err(failed(e)),
        _ => Ok(file),
    }
}

const KEEP_DAYS: i64 = 7;

pub(crate) fn blocks_path(app: &tauri::AppHandle, demo: bool) -> Result<PathBuf, String> {
    let name = if demo { "timeblocks-demo.json" } else { "timeblocks.json" };
    app.path().app_data_dir().map(|d| d.join(name)).map_err(|_| "App-Datenordner unbekannt.".into())
}

pub(crate) fn read_blocks(path: &Path) -> Vec<TimeBlock> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn write_blocks(path: &Path, blocks: &[TimeBlock]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|_| "App-Datenordner nicht anlegbar.".to_string())?;
    }
    let text = serde_json::to_string_pretty(blocks).map_err(|_| "Zeitblöcke nicht schreibbar.".to_string())?;
    tasker_core::edit::write_atomic(path, &text).map_err(|_| "Zeitblöcke nicht schreibbar.".into())
}

/// Zeitblöcke wie gespeichert (für das Tagesbriefing).
pub(crate) fn current_blocks(app: &tauri::AppHandle, demo: bool) -> Vec<TimeBlock> {
    blocks_path(app, demo).map(|p| read_blocks(&p)).unwrap_or_default()
}

pub(crate) fn parse_scope(scope: Option<&str>) -> Option<Scope> {
    match scope {
        Some("work") => Some(Scope::Work),
        Some("private") => Some(Scope::Private),
        _ => None,
    }
}

/// Erfundene Termine für den Demo-Vault.
pub(crate) fn demo_events() -> Vec<CalendarEvent> {
    let ev = |title: &str, start: &str, end: &str| CalendarEvent {
        title: title.into(),
        start: Some(start.into()),
        end: Some(end.into()),
        all_day: false,
    };
    vec![
        CalendarEvent { title: "Müllabfuhr".into(), start: None, end: None, all_day: true },
        ev("Daily", "09:00", "09:15"),
        ev("Release-Abstimmung", "11:00", "12:00"),
        ev("Mittagessen", "12:30", "13:15"),
        ev("Zahnarzt", "16:30", "17:15"),
    ]
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayData {
    source: &'static str,
    timeline: TimelineConfig,
    /// Termine des Tages; `calendarConnected = false` heißt: noch keine Kalenderanbindung
    events: Vec<CalendarEvent>,
    calendar_connected: bool,
    #[serde(flatten)]
    view: TodayView,
}

fn load(app: &tauri::AppHandle, demo: bool) -> Result<(tasker_core::Config, &'static str, std::sync::Arc<Index>), String> {
    let (cfg, source) = resolve_config(app, demo)?;
    let index = crate::index_cache::get(&cfg, today())?;
    Ok((cfg, source, index))
}

#[tauri::command]
pub fn get_today(app: tauri::AppHandle, scope: Option<String>, demo: Option<bool>) -> Result<TodayData, String> {
    let (cfg, source, index) = load(&app, demo.unwrap_or(false))?;
    let blocks = read_blocks(&blocks_path(&app, source == "demo")?);
    let view = today_view(&index, &cfg, parse_scope(scope.as_deref()), today(), &blocks);
    let (events, calendar_connected) = if source == "demo" {
        (demo_events(), true)
    } else {
        (crate::calendar::events_on(&app, today()), crate::google::has_refresh_token() || !cfg.calendar.ics.is_empty())
    };
    Ok(TodayData { source, timeline: cfg.timeline.clone(), events, calendar_connected, view })
}

pub(crate) const MAX_BLOCK_MINUTES: u32 = 12 * 60;

pub(crate) fn valid_block(start: &str, minutes: u32) -> bool {
    parse_hm(start).is_some() && (5..=MAX_BLOCK_MINUTES).contains(&minutes)
}

/// Legt einen Zeitblock an oder ersetzt ihn (gleiche `id`, sonst gleiche Aufgabe am gleichen Tag).
/// `index` muss die Aufgabe schon enthalten, sonst räumt das Aufräumen den Block gleich wieder weg.
pub(crate) fn put_block(
    path: &Path,
    lock: &BlockLock,
    index: &Index,
    mut block: TimeBlock,
) -> Result<TimeBlock, String> {
    if !valid_block(&block.start, block.minutes) {
        return Err("Ungültige Uhrzeit oder Dauer.".into());
    }
    let _g = lock.0.lock().map_err(|_| "Zeitblöcke gesperrt.".to_string())?;
    let _f = lock_file(path)?;
    let mut blocks = prune_blocks(&read_blocks(path), index, today(), KEEP_DAYS);
    if block.id.is_empty() {
        block.id = format!("b{}", chrono::Local::now().timestamp_nanos_opt().unwrap_or_default());
    }
    // pro Aufgabe und Tag höchstens ein Block
    blocks.retain(|b| b.id != block.id && !(b.date == block.date && b.path == block.path && b.description == block.description));
    blocks.push(block.clone());
    write_blocks(path, &blocks)?;
    Ok(block)
}

/// Entfernt einen Block per `id`; fehlt er, ist nichts zu tun.
pub(crate) fn delete_block(path: &Path, lock: &BlockLock, id: &str) -> Result<(), String> {
    let _g = lock.0.lock().map_err(|_| "Zeitblöcke gesperrt.".to_string())?;
    let _f = lock_file(path)?;
    let mut blocks = read_blocks(path);
    let before = blocks.len();
    blocks.retain(|b| b.id != id);
    if blocks.len() == before {
        return Ok(());
    }
    write_blocks(path, &blocks)
}

/// Legt einen Zeitblock an oder ändert ihn (gleiche `id`). Leere `id` = neu.
#[tauri::command]
pub fn save_block(
    app: tauri::AppHandle,
    lock: tauri::State<'_, BlockLock>,
    block: TimeBlock,
    demo: Option<bool>,
) -> Result<TimeBlock, String> {
    if !valid_block(&block.start, block.minutes) {
        return Err("Ungültige Uhrzeit oder Dauer.".into());
    }
    let (_, source, index) = load(&app, demo.unwrap_or(false))?;
    put_block(&blocks_path(&app, source == "demo")?, &lock, &index, block)
}

#[tauri::command]
pub fn remove_block(app: tauri::AppHandle, lock: tauri::State<'_, BlockLock>, id: String, demo: Option<bool>) -> Result<(), String> {
    let (_, source) = resolve_config(&app, demo.unwrap_or(false))?;
    delete_block(&blocks_path(&app, source == "demo")?, &lock, &id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Jeder Schreiber hat eine eigene `BlockLock`, wie App und Kommandozeile. Es schützt nur die Dateisperre.
    #[test]
    fn parallel_writers_lose_no_block() {
        let dir = std::env::temp_dir().join(format!("tasker-blocklock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("timeblocks.json");
        let cfg = tasker_core::Config::for_vault(".");
        let text: String = (0..8).map(|i| format!("- [ ] Aufgabe {i}\n")).collect();
        let note = tasker_core::vault::parse_note("10 Projekte/P/P.md", &text, &cfg, &tasker_core::jira::KeyFilter::default());
        let index = Index::build(&[note], &cfg, today());
        std::thread::scope(|s| {
            for i in 0..8 {
                let (path, index) = (&path, &index);
                s.spawn(move || {
                    let block = TimeBlock {
                        id: format!("b{i}"),
                        date: today(),
                        start: "09:00".into(),
                        minutes: 30,
                        path: "10 Projekte/P/P.md".into(),
                        description: format!("Aufgabe {i}"),
                    };
                    put_block(path, &BlockLock::default(), index, block).unwrap();
                });
            }
        });
        assert_eq!(read_blocks(&path).len(), 8);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn blocks_file_roundtrip() {
        let p = std::env::temp_dir().join(format!("tasker-blocks-{}.json", std::process::id()));
        let b = TimeBlock {
            id: "b1".into(),
            date: chrono::NaiveDate::from_ymd_opt(2026, 11, 11).unwrap(),
            start: "09:30".into(),
            minutes: 30,
            path: "10 Projekte/P/P.md".into(),
            description: "Tun".into(),
        };
        write_blocks(&p, std::slice::from_ref(&b)).unwrap();
        assert_eq!(read_blocks(&p), vec![b]);
        std::fs::remove_file(&p).unwrap();
        assert!(read_blocks(&p).is_empty());
    }
}
