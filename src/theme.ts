// Omarchy-Theme: übernimmt Farben und Eckenradius aus dem Backend (src-tauri/src/theme.rs) als CSS-Variablen.
// Ohne Omarchy liefert das Backend nichts, dann gelten die Werte aus styles.css.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface Theme {
  scheme: "dark" | "light";
  vars: Record<string, string>;
}

function apply(theme: Theme) {
  const { style } = document.documentElement;
  for (const [name, value] of Object.entries(theme.vars)) style.setProperty(`--${name}`, value);
  style.setProperty("--scheme", theme.scheme);
  style.colorScheme = theme.scheme;
}

/** Lädt das Theme und folgt jedem Wechsel. Fehler sind unkritisch, dann bleibt das Standardaussehen. */
export async function followTheme() {
  try {
    // erst zuhören, dann laden: So geht kein Wechsel dazwischen verloren
    let changed = false;
    await listen<Theme>("theme-changed", ({ payload }) => {
      changed = true;
      apply(payload);
    });
    const theme = await invoke<Theme | null>("get_theme");
    if (theme && !changed) apply(theme);
  } catch (e) {
    console.warn("Theme nicht verfügbar", e);
  }
}
