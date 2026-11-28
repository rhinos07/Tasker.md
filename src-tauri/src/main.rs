// Verhindert unter Windows ein zusätzliches Konsolenfenster im Release-Build.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `tasker-md today` und Co. laufen ohne Fenster und unabhängig von einer laufenden App
    if let Some(code) = tasker_md_lib::cli::run(std::env::args().skip(1)) {
        std::process::exit(code);
    }
    tasker_md_lib::run()
}
