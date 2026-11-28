//! Kommandozeile: `tasker-md today` und `tasker-md add` laufen ohne Fenster und ohne laufende App.
//!
//! Gedacht für Skripte, Leisten-Widgets und Agenten. Deshalb ohne Netzwerk und ohne Schlüsselbund,
//! der nach einem Passwort fragen könnte: Termine kommen aus dem Cache, den die App pflegt.
//! Ausgaben gehen nach stdout, Fehler nach stderr. Rückgabewert: 0 ok, 1 Fehler, 2 falscher Aufruf.

use crate::quick::{self, Added, Preview};
use crate::today::{demo_events, parse_scope, read_blocks, BlockLock};
use crate::{google, resolve_config_at, today};
use serde::Serialize;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use tasker_core::index::TaskRef;
use tasker_core::load_index;
use tasker_core::today::{today_view, BlockView, CalendarEvent, TodayView};

/// Wie `identifier` in `tauri.conf.json`. Ohne laufende App kennt Tauri die Ordner nicht.
const IDENTIFIER: &str = "md.tasker.app";

const HELP: &str = "\
Tasker.md – GTD-Dashboard für einen Obsidian-Vault

Aufruf:
  tasker-md                        App starten
  tasker-md --quick                nur die Schnellerfassung öffnen
  tasker-md --minimized            App versteckt im Infobereich starten
  tasker-md today [Optionen]       Aufgaben, Zeitblöcke und Termine von heute
  tasker-md add [Optionen] <Text>  Aufgabe anlegen, Syntax wie in der Schnelleingabe

Optionen:
  --json                  Ausgabe als JSON
  --scope work|private    nur Arbeit oder Privat (today)
  --dry-run               nur zeigen, was angelegt würde (add)
  --                      danach folgt nur noch Text (add)
  -h, --help              diese Hilfe
  -V, --version           Version

Beispiel (Anführungszeichen sind nötig, sonst leitet die Shell bei > in eine Datei um):
  tasker-md add 'Angebot einholen morgen 14:00 30m @telefon !1 >Gartenhaus'
";

#[derive(Debug, PartialEq)]
enum Command {
    Help,
    Version,
    Today { json: bool, scope: Option<String> },
    Add { json: bool, dry_run: bool, text: String },
}

/// `Ok(None)` heißt: kein Befehl, die App soll starten. Andere Optionen an erster Stelle
/// (`--quick`, `--minimized` oder was das System übergibt) gehören der App.
fn parse(args: &[String]) -> Result<Option<Command>, String> {
    let Some((first, rest)) = args.split_first() else { return Ok(None) };
    match first.as_str() {
        "-h" | "--help" | "help" => return Ok(Some(Command::Help)),
        "-V" | "--version" => return Ok(Some(Command::Version)),
        "today" | "add" => {}
        s if s.starts_with('-') => return Ok(None),
        s => return Err(format!("Unbekannter Befehl: {s}")),
    }
    let is_add = first == "add";
    let (mut json, mut dry_run, mut scope) = (false, false, None);
    let mut words: Vec<&str> = vec![];
    let mut rest = rest.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        match arg {
            "-h" | "--help" => return Ok(Some(Command::Help)),
            "--json" => json = true,
            "--dry-run" if is_add => dry_run = true,
            "--scope" if !is_add => match rest.next() {
                Some(s @ ("work" | "private")) => scope = Some(s.to_string()),
                _ => return Err("--scope braucht work oder private.".into()),
            },
            "--" if is_add => words.extend(rest.by_ref()),
            // Vertippte Optionen nicht als Aufgabentext speichern
            s if s.starts_with("--") => return Err(format!("Unbekannte Option: {s}")),
            s if is_add => words.push(s),
            s => return Err(format!("Unerwartetes Argument: {s}")),
        }
    }
    if !is_add {
        return Ok(Some(Command::Today { json, scope }));
    }
    let text = words.join(" ");
    if text.trim().is_empty() {
        return Err("Bitte einen Aufgabentext angeben.".into());
    }
    Ok(Some(Command::Add { json, dry_run, text }))
}

/// Dateien der App, wie Tauri sie auflöst.
struct Files {
    config: PathBuf,
    data: PathBuf,
    calendar: PathBuf,
}

impl Files {
    fn system() -> Option<Self> {
        Some(Self {
            config: dirs::config_dir()?.join(IDENTIFIER).join("config.json"),
            data: dirs::data_dir()?.join(IDENTIFIER),
            calendar: dirs::cache_dir()?.join(IDENTIFIER).join("calendar-cache.json"),
        })
    }

    fn blocks(&self, demo: bool) -> PathBuf {
        self.data.join(if demo { "timeblocks-demo.json" } else { "timeblocks.json" })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TodayOutput {
    /// `config` oder `demo`
    source: &'static str,
    /// Stand der Termine; `null` = noch nie abgerufen
    calendar_fetched_at: Option<String>,
    events: Vec<CalendarEvent>,
    #[serde(flatten)]
    view: TodayView,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DryRun<'a> {
    dry_run: bool,
    #[serde(flatten)]
    preview: &'a Preview,
}

/// Ausgabe eines Befehls; Hinweise sind keine Fehler und gehen nach stderr.
#[derive(Debug, Default)]
struct Output {
    text: String,
    hint: Option<String>,
}

fn to_json(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string_pretty(value).map(|s| s + "\n").map_err(|e| e.to_string())
}

fn execute(cmd: &Command, files: &Files) -> Result<Output, String> {
    let text = match cmd {
        Command::Help => HELP.into(),
        Command::Version => format!("tasker-md {}\n", env!("CARGO_PKG_VERSION")),
        Command::Today { json, scope } => {
            let t = load_today(files, scope.as_deref())?;
            if *json { to_json(&t)? } else { today_text(&t) }
        }
        Command::Add { json, dry_run: true, text } => {
            let (cfg, _) = resolve_config_at(Some(files.config.clone()), false)?;
            let index = load_index(&cfg, today()).map_err(|e| e.to_string())?;
            let p = quick::build(&cfg, &index, text);
            if let Some(problem) = &p.problem {
                return Err(with_candidates(problem, &p));
            }
            if *json { to_json(&DryRun { dry_run: true, preview: &p })? } else { preview_text(&p) }
        }
        Command::Add { json, dry_run: false, text } => {
            let cfg = match resolve_config_at(Some(files.config.clone()), false)? {
                (_, "demo") => return Err("Der Demo-Vault ist schreibgeschützt.".into()),
                (cfg, _) => cfg,
            };
            let added = quick::add(&cfg, &files.blocks(false), &BlockLock::default(), text)?;
            // Die Aufgabe steht schon im Vault. Ein Fehlercode würde zum Wiederholen und damit zu Dubletten verleiten.
            let hint = added.block_error.as_ref().map(|e| format!("Aufgabe angelegt, Zeitblock aber nicht: {e}"));
            return Ok(Output { text: if *json { to_json(&added)? } else { added_text(&added) }, hint });
        }
    };
    Ok(Output { text, hint: None })
}

fn load_today(files: &Files, scope: Option<&str>) -> Result<TodayOutput, String> {
    let (cfg, source) = resolve_config_at(Some(files.config.clone()), false)?;
    let demo = source == "demo";
    let today = today();
    let index = load_index(&cfg, today).map_err(|e| e.to_string())?;
    let view = today_view(&index, &cfg, parse_scope(scope), today, &read_blocks(&files.blocks(demo)));
    let (events, calendar_fetched_at) = if demo {
        (demo_events(), None)
    } else {
        let cache = google::read_cache(&files.calendar);
        (cache.events.into_iter().filter(|e| e.date == today).map(|e| e.event).collect(), cache.fetched_at)
    };
    Ok(TodayOutput { source, calendar_fetched_at, events, view })
}

/// Steuerzeichen entfernen: Termintitel kommen von außen und könnten sonst das Terminal steuern.
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

fn section(out: &mut String, title: &str, lines: Vec<String>) {
    if !lines.is_empty() {
        let _ = writeln!(out, "\n{title} ({})", lines.len());
        for l in lines {
            let _ = writeln!(out, "  {}", clean(&l));
        }
    }
}

fn today_text(t: &TodayOutput) -> String {
    let task = |t: &TaskRef| {
        let due = t.task.due.map(|d| format!("  📅 {d}")).unwrap_or_default();
        let blocked = if t.blocked { "  ⛔" } else { "" };
        format!("{}{due}{blocked}  ({})", t.task.description, t.note_name)
    };
    let tasks = |l: &[TaskRef]| l.iter().map(task).collect::<Vec<_>>();
    let block = |b: &BlockView| format!("{}  {} min  {}", b.block.start, b.block.minutes, task(&b.task));
    let event = |e: &CalendarEvent| match (&e.start, &e.end) {
        (Some(s), Some(end)) => format!("{s}–{end}  {}", e.title),
        (Some(s), None) => format!("{s}  {}", e.title),
        _ => format!("ganztägig  {}", e.title),
    };

    let mut out = format!("Heute, {}\n", today().format("%d.%m.%Y"));
    let header = out.len();
    section(&mut out, "Termine", t.events.iter().map(event).collect());
    section(&mut out, "Zeitblöcke", t.view.blocks.iter().map(block).collect());
    section(&mut out, "Liegengeblieben", t.view.leftover.iter().map(|b| task(&b.task)).collect());
    section(&mut out, "In Arbeit", tasks(&t.view.in_progress));
    section(&mut out, "Geplant", tasks(&t.view.scheduled));
    section(&mut out, "Fällig", tasks(&t.view.due));
    section(&mut out, "Wichtig", tasks(&t.view.important));
    if out.len() == header {
        out.push_str("\nNichts geplant.\n");
    }
    out
}

fn with_candidates(problem: &str, p: &Preview) -> String {
    if p.target.is_some() || p.candidates.is_empty() {
        return problem.into();
    }
    let names: Vec<&str> = p.candidates.iter().map(|c| c.name.as_str()).collect();
    format!("{problem} Treffer: {}", names.join(", "))
}

fn preview_text(p: &Preview) -> String {
    let place = p.target.as_ref().map(|t| &t.path).or(p.inbox_path.as_ref()).cloned().unwrap_or_default();
    let mut out = format!("Nur Vorschau, nichts gespeichert.\n{}\n→ {}\n", clean(&p.line), clean(&place));
    if let Some(b) = &p.block {
        let _ = writeln!(out, "Zeitblock: {} {}–{}", b.date, b.start, b.end);
    }
    out
}

fn added_text(a: &Added) -> String {
    let mut out = format!("{}\n→ {} ({})\n", clean(&a.result.new), clean(&a.target_name), clean(&a.result.path));
    if let Some(b) = &a.block {
        let _ = writeln!(out, "Zeitblock: {} {}, {} min", b.date, b.start, b.minutes);
    }
    out
}

/// Führt einen Befehl aus und liefert den Rückgabewert. `None` = kein Befehl, die App soll starten.
pub fn run(args: impl IntoIterator<Item = String>) -> Option<i32> {
    let args: Vec<String> = args.into_iter().collect();
    let cmd = match parse(&args) {
        Ok(cmd) => cmd?,
        Err(e) => {
            eprintln!("{}\nHilfe: tasker-md --help", clean(&e));
            return Some(2);
        }
    };
    let result = Files::system().ok_or_else(|| "Benutzerordner unbekannt.".to_string()).and_then(|f| execute(&cmd, &f));
    match result {
        Ok(out) => {
            if let Some(hint) = out.hint {
                eprintln!("{}", clean(&hint));
            }
            // Kein `print!`: Das bricht ab, wenn der Empfänger nicht weiterliest (z. B. `| head -1`)
            let mut stdout = std::io::stdout().lock();
            let _ = stdout.write_all(out.text.as_bytes()).and_then(|()| stdout.flush());
            Some(0)
        }
        Err(e) => {
            eprintln!("{}", clean(&e));
            Some(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::Path;

    fn p(args: &[&str]) -> Result<Option<Command>, String> {
        parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    fn add(text: &str, json: bool, dry_run: bool) -> Command {
        Command::Add { json, dry_run, text: text.into() }
    }

    #[test]
    fn app_arguments_still_start_the_app() {
        for args in [&[][..], &["--quick"], &["--minimized"], &["-psn_0_123"]] {
            assert_eq!(p(args), Ok(None), "{args:?}");
        }
    }

    #[test]
    fn parses_commands() {
        assert_eq!(p(&["--help"]), Ok(Some(Command::Help)));
        assert_eq!(p(&["add", "--help"]), Ok(Some(Command::Help)));
        assert_eq!(p(&["-V"]), Ok(Some(Command::Version)));
        assert_eq!(p(&["today"]), Ok(Some(Command::Today { json: false, scope: None })));
        assert_eq!(
            p(&["today", "--scope", "work", "--json"]),
            Ok(Some(Command::Today { json: true, scope: Some("work".into()) }))
        );
        assert_eq!(p(&["add", "Milch", "kaufen", "--json"]), Ok(Some(add("Milch kaufen", true, false))));
        assert_eq!(p(&["add", "--dry-run", "--", "--json", "erklären"]), Ok(Some(add("--json erklären", false, true))));
    }

    #[test]
    fn rejects_wrong_usage() {
        for args in [
            &["heute"][..],
            &["today", "morgen"],
            &["today", "--scope"],
            &["today", "--scope", "alle"],
            &["today", "--dry-run"],
            &["add"],
            &["add", "  "],
            &["add", "Milch", "--jsno"],
        ] {
            assert!(p(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn identifier_matches_tauri_config() {
        let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], IDENTIFIER);
    }

    #[test]
    fn control_characters_never_reach_the_terminal() {
        assert_eq!(clean("Termin\u{1b}]0;x\u{7}\n\u{9b}2J ü"), "Termin]0;x2J ü");
    }

    /// Eigener Vault und eigene App-Ordner in einem Temp-Verzeichnis
    fn setup(name: &str) -> (PathBuf, Files) {
        let dir = std::env::temp_dir().join(format!("tasker-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let vault = dir.join("vault");
        std::fs::create_dir_all(vault.join("10 Projekte/Gartenhaus")).unwrap();
        let note = format!("---\ntyp: projekt\nstatus: aktiv\n---\n## Nächste Schritte\n- [ ] Holz holen ⏳ {}\n", today());
        std::fs::write(vault.join("10 Projekte/Gartenhaus/Gartenhaus.md"), note).unwrap();
        let files =
            Files { config: dir.join("config.json"), data: dir.join("data"), calendar: dir.join("calendar-cache.json") };
        let cfg = serde_json::to_string(&tasker_core::Config::for_vault(&vault)).unwrap();
        std::fs::write(&files.config, cfg).unwrap();
        (dir, files)
    }

    fn json(cmd: &Command, files: &Files) -> Value {
        serde_json::from_str(&execute(cmd, files).unwrap().text).unwrap()
    }

    fn project(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("vault/10 Projekte/Gartenhaus/Gartenhaus.md")).unwrap()
    }

    #[test]
    fn today_reads_vault_and_cached_events() {
        let (dir, files) = setup("today");
        let cmd = Command::Today { json: true, scope: None };
        let out = json(&cmd, &files);
        assert_eq!(out["source"], "config");
        assert_eq!(out["today"], today().to_string());
        assert_eq!(out["scheduled"][0]["task"]["description"], "Holz holen");
        assert!(out["calendarFetchedAt"].is_null(), "ohne Cache kein Stand");

        let event = |date: chrono::NaiveDate, title: &str| google::DayEvent {
            source: Default::default(),
            date,
            event: CalendarEvent { title: title.into(), start: Some("09:00".into()), end: Some("09:15".into()), all_day: false },
        };
        let cache = google::CalendarCache {
            fetched_at: Some("2026-11-28T08:00:00+01:00".into()),
            events: vec![event(today(), "Daily"), event(today().succ_opt().unwrap(), "Morgen")],
        };
        google::write_cache(&files.calendar, &cache).unwrap();
        let out = json(&cmd, &files);
        assert_eq!(out["events"].as_array().unwrap().len(), 1, "nur heute");
        assert_eq!(out["calendarFetchedAt"], "2026-11-28T08:00:00+01:00");
        let text = execute(&Command::Today { json: false, scope: None }, &files).unwrap().text;
        assert!(text.contains("09:00–09:15  Daily") && text.contains("Holz holen  (Gartenhaus)"), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dry_run_writes_nothing_but_add_does() {
        let (dir, files) = setup("add");
        let before = project(&dir);
        // Morgen statt heute: Der Test soll auch kurz vor Mitternacht nicht scheitern
        let input = "Dach decken morgen 14:00 90m >Gartenhaus";

        let out = json(&add(input, true, true), &files);
        assert_eq!((&out["dryRun"], &out["block"]["end"]), (&Value::Bool(true), &Value::from("15:30")));
        assert_eq!(project(&dir), before);
        assert!(!files.data.exists(), "auch keine Zeitblöcke");

        let out = json(&add(input, true, false), &files);
        assert_eq!(out["path"], "10 Projekte/Gartenhaus/Gartenhaus.md");
        assert!(out["blockError"].is_null(), "{out}");
        assert!(project(&dir).starts_with(&before) && project(&dir).contains("- [ ] Dach decken ⏳ "));
        let blocks = read_blocks(&files.blocks(false));
        assert_eq!((blocks.len(), blocks[0].start.as_str(), blocks[0].minutes), (1, "14:00", 90));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unknown_target_is_an_error_and_writes_nothing() {
        let (dir, files) = setup("target");
        let before = project(&dir);
        for dry_run in [true, false] {
            assert!(execute(&add("Test >Gibtsnicht", false, dry_run), &files).is_err());
        }
        assert_eq!(project(&dir), before);
        assert!(!dir.join("vault/00 Inbox").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
