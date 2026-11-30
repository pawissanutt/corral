// Session-local host preferences. No filesystem/resource lookup, and no authority-bearing state.
import { resolveTheme } from "./theme-catalog.ts";

export type Appearance = "dark" | "light" | "contrast";
export type Density = "comfortable" | "compact";
/** `still` replaces the spinner with a steady `●` and redraws once a second, so elapsed times still advance. */
export type Motion = "animate" | "still";
/** `on` rings the terminal bell once when the session starts needing the owner; off by default. */
export type Bell = "off" | "on";
/**
 * The packaged palettes. `background` is the one surface of the whole screen; `raised` (cards' header rows,
 * popups, toasts), `key` (key caps), `dialog` (a docked dialog's header row), `bubble` (user messages) and
 * `selected` are the only other surfaces. `line` draws borders and rules, `rule` popup borders, `head`
 * headings in details and popups, `code` inline code, `onAccent` the text on an accent surface.
 */
function panelPalette(appearance: Appearance) {
  const r = resolveTheme(appearance).preset.roles;
  return { background: r.background, text: r.text, muted: r.secondary_text, accent: r.accent,
    rule: r.border_strong, success: r.success, warning: r.warning, error: r.error,
    selected: r.selection_background, line: r.border, head: r.markdown_heading, code: r.markdown_inline_code_text,
    raised: r.surface_raised, key: r.surface_key, dialog: r.surface_dialog, bubble: r.surface_user, onAccent: r.on_accent };
}

export const PACKAGED = { dark: panelPalette("dark"), light: panelPalette("light"), contrast: panelPalette("contrast") } as const;
/**
 * Eight name colours per appearance for telling agents apart. Each keeps at least 4.5:1 contrast on the
 * panel `background` and on the `selected` row, so a hued name stays readable on a selected row.
 */
export const AGENT_HUES: Readonly<Record<Appearance, readonly string[]>> = {
  dark: ["#8fa3c7", "#b9a0f5", "#7fd4e8", "#f08fc0", "#f2a97e", "#a9dcb4", "#e3bd7c", "#83a8ef"],
  light: ["#3d5280", "#6b3fc4", "#0b6577", "#a8286a", "#a3460f", "#256b3a", "#7a5300", "#1f55b8"],
  contrast: ["#a9bde6", "#cdb6ff", "#8fe6f7", "#ff9fd0", "#ffb98e", "#b5f0c0", "#ffd88a", "#9cc4ff"],
};
/** `amount` of `over` mixed into `base`: derived tints stay on the packaged palette in every appearance. */
export function tint(base: string, over: string, amount: number): string {
  return "#" + [1, 3, 5].map(i => {
    const a = Number.parseInt(base.slice(i, i + 2), 16), b = Number.parseInt(over.slice(i, i + 2), 16);
    return Math.round(a + (b - a) * amount).toString(16).padStart(2, "0");
  }).join("");
}
export function ansi(hex: string, background = false): string {
  return `\x1b[${background ? 48 : 38};2;${[1, 3, 5].map(i => Number.parseInt(hex.slice(i, i + 2), 16)).join(";")}m`;
}
