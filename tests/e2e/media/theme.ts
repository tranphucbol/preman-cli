// The theme the README's scenes are painted in (record 119). The media config seeds each scene's
// profile with it; `scene()` refuses to record until the page shows its canvas, because an unknown
// or unread theme falls back to the default without a word.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

/** `cargo xtask media --theme <id>` sets it. */
export const THEME_ENV = "PREMAN_MEDIA_THEME";
export const DEFAULT_THEME = "catppuccin-dark";
/** Handed to the scene's worker: the canvas colour the seeded theme paints. */
export const CANVAS_ENV = "PREMAN_MEDIA_CANVAS";

const HERE = dirname(fileURLToPath(import.meta.url));
// Frozen against the generator by `crates/preman-appearance/tests/parity.rs`, so it lists every
// theme the app has, with the colours it paints.
const THEMES_FILE = resolve(HERE, "..", "..", "..", "crates", "preman-appearance", "tests", "golden", "themes.json");
const CANVAS_FIELD = "colors.canvas";
const STATE_FILE = "state.json";
// `apps/desktop/src/store.rs` drops a state file of any other version.
const STATE_VERSION = 1;

export interface MediaTheme {
  id: string;
  canvas: string;
}

/** The theme `THEME_ENV` names, or the default; an id the app does not have lists the ones it has. */
export function mediaTheme(): MediaTheme {
  const id = process.env[THEME_ENV] || DEFAULT_THEME;
  const themes = JSON.parse(readFileSync(THEMES_FILE, "utf8")) as { id: string; fields: Record<string, string> }[];
  const found = themes.find((theme) => theme.id === id);
  if (!found) throw new Error(`No theme "${id}". Themes: ${themes.map((theme) => theme.id).join(", ")}.`);
  const canvas = found.fields[CANVAS_FIELD];
  if (!canvas) throw new Error(`Theme "${id}" has no ${CANVAS_FIELD} in ${THEMES_FILE}.`);
  return { id, canvas };
}

/** What the app reads at start: the theme as the user's saved preference. */
export function seedTheme(profile: string, theme: MediaTheme): void {
  writeFileSync(
    join(profile, STATE_FILE),
    JSON.stringify({ version: STATE_VERSION, preferences: { themeId: theme.id } }),
  );
}
