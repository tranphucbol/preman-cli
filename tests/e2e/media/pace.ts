/**
 * Driving the app at a pace a reader can follow, and showing what the hands are doing.
 *
 * A screencast sees the page and nothing else: no system cursor, no keyboard. So the suite draws
 * its own pointer, moves it to whatever it is about to click, and shows each shortcut as a badge
 * before pressing it. Without them a GIF is a window that changes by itself.
 *
 * The overlay is a string evaluated in the page, because the root program has no `lib.dom`.
 */
export const KEY_DELAY_MS = 55;
export const STEP_PAUSE_MS = 700;
export const END_PAUSE_MS = 1_500;
export const BADGE_MS = 900;
export const POINTER_MOVE_MS = 400;
/** The badge spells shortcuts the way the app's menus do, on every OS. */
export const KEY_GLYPHS: Record<string, string> = {
  Mod: "⌘",
  Shift: "⇧",
  Alt: "⌥",
  Enter: "↵",
  Escape: "Esc",
  ArrowUp: "↑",
  ArrowDown: "↓",
};

export const OVERLAY_SCRIPT = `(() => {
  if (document.getElementById("readme-pointer")) return;
  const pointer = document.createElement("div");
  pointer.id = "readme-pointer";
  pointer.style.cssText = [
    "position:fixed", "left:0", "top:0", "width:20px", "height:28px", "pointer-events:none",
    "z-index:2147483646", "transform:translate(-40px,-40px)",
    "transition:transform ${POINTER_MOVE_MS}ms cubic-bezier(0.23,1,0.32,1)",
    "filter:drop-shadow(0 1px 2px rgb(0 0 0 / 0.5))",
  ].join(";");
  pointer.innerHTML = '<svg width="20" height="28" viewBox="0 0 20 28"><path d="M1 1 L1 22 L6 17 L10 26 L13.5 24.5 L9.5 16 L17 16 Z" fill="#fff" stroke="#111" stroke-width="1.5" stroke-linejoin="round"/></svg>';
  const badge = document.createElement("div");
  badge.id = "readme-badge";
  badge.style.cssText = [
    "position:fixed", "right:24px", "bottom:44px", "padding:8px 16px", "border-radius:8px",
    "border:1px solid var(--color-line-strong)", "background:var(--color-control)",
    "color:var(--color-ink)", "font:600 22px var(--font-sans)", "letter-spacing:0.08em",
    "box-shadow:var(--shadow-float)", "pointer-events:none", "z-index:2147483646",
    "opacity:0", "transition:opacity 120ms ease-out",
  ].join(";");
  document.body.append(pointer, badge);
})()`;
