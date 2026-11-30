// Session-local host preferences. No filesystem/resource lookup, and no authority-bearing state.
import {
  resolveTheme, terminalColors, themeCatalog, type PresetId, type ThemeAppearance, type ThemeRole, type TerminalColors,
} from "./theme-catalog.ts";

/** The Corral presets under their original names: saved preferences from before named palettes keep these. */
export type LegacyAppearance = "dark" | "light" | "contrast";
/**
 * The palette preference: `system` (the terminal's light or dark appearance, Corral's preset for it), a legacy
 * Corral slug, or a catalog preset ID. Persisted literally; an unknown value is never saved.
 */
export type Appearance = "system" | LegacyAppearance | PresetId;
export type Density = "comfortable" | "compact";
/** `still` replaces the spinner with a steady `●` and redraws once a second, so elapsed times still advance. */
export type Motion = "animate" | "still";
/** `on` rings the terminal bell once when the session starts needing the owner; off by default. */
export type Bell = "off" | "on";

const LEGACY: readonly LegacyAppearance[] = ["dark", "light", "contrast"];
export function isAppearance(value: unknown): value is Appearance {
  return typeof value === "string" && (value === "system" || (LEGACY as readonly string[]).includes(value)
    || Object.hasOwn(themeCatalog.presets, value));
}
/** One value per palette: Corral presets keep their legacy slugs, so `corral-dark` and `dark` are one choice. */
export function canonicalAppearance(appearance: Appearance): Appearance {
  const legacy = LEGACY.find(slug => themeCatalog.legacy_ids[slug] === appearance);
  return legacy ?? appearance;
}
/**
 * The palettes a menu offers: the Corral three in their original order, then every other preset in catalog order,
 * then System.
 */
export const APPEARANCE_CHOICES: readonly { readonly value: Appearance; readonly label: string; readonly note?: string }[] = [
  ...[...LEGACY.map(slug => themeCatalog.legacy_ids[slug]).filter(id => id !== undefined),
    ...(Object.keys(themeCatalog.presets) as PresetId[]).filter(id => !Object.values(themeCatalog.legacy_ids).includes(id))]
    .map(id => {
      const preset = themeCatalog.presets[id];
      return { value: canonicalAppearance(id), label: preset.label, ...(preset.contrast === "high" ? { note: "highest contrast" } : {}) };
    }),
  { value: "system", label: "System", note: "terminal light or dark; dark when unknown" },
];
export function appearanceLabel(appearance: Appearance): string {
  const value = canonicalAppearance(appearance);
  return APPEARANCE_CHOICES.find(choice => choice.value === value)?.label ?? value;
}

/**
 * What the terminal supports. `colors` is the catalog's policy for the detected color depth: `catalog` paints
 * packaged RGB; `terminal-default` keeps the terminal's own foreground and background and shows state with
 * reverse video, bold, underline, glyphs and labels instead. `appearance` decides the System palette.
 */
export interface TerminalSupport { readonly colors: TerminalColors; readonly appearance: ThemeAppearance }
export const DEFAULT_TERMINAL: TerminalSupport = { colors: "catalog", appearance: "dark" };

/** Pi's color mode (`truecolor`, `256color`) and the environment's `NO_COLOR`; unknown modes use the catalog default. */
export function terminalColorDepth(colorMode: string, env: NodeJS.ProcessEnv = process.env): string {
  if (env.NO_COLOR) return "mono";
  return colorMode === "256color" ? "256" : colorMode;
}
/**
 * The terminal's light/dark appearance from `COLORFGBG` (the background's palette index), as Pi classifies it.
 * Without it the terminal cannot be asked synchronously here, so System falls back to dark (documented).
 */
export function terminalAppearance(env: NodeJS.ProcessEnv = process.env): ThemeAppearance {
  const bg = env.COLORFGBG?.split(";").at(-1)?.trim();
  if (!bg || !/^\d{1,2}$/.test(bg) || Number(bg) > 15) return "dark";
  const index = Number(bg);
  return index <= 6 || index === 8 ? "dark" : "light";
}
export function detectTerminal(colorMode: string, env: NodeJS.ProcessEnv = process.env): TerminalSupport {
  return { colors: terminalColors(terminalColorDepth(colorMode, env)), appearance: terminalAppearance(env) };
}

/**
 * One resolved palette. `background` is the one surface of the whole screen; `raised` (cards' header rows,
 * popups, toasts), `key` (key caps), `dialog` (a docked dialog's header row), `bubble` (user messages) and
 * `selected` are the only other surfaces. `line` draws borders and rules, `rule` popup borders, `head`
 * headings in details and popups, `code` inline code, `onAccent` the text on an accent surface.
 *
 * Under `terminal-default` every colour is `""` (the terminal's own) and `selected` is {@link REVERSE}.
 */
export interface PanelPalette {
  readonly id: PresetId;
  readonly ink: TerminalColors;
  readonly appearance: ThemeAppearance;
  readonly background: string; readonly text: string; readonly muted: string; readonly accent: string;
  readonly rule: string; readonly success: string; readonly warning: string; readonly error: string;
  readonly selected: string; readonly line: string; readonly head: string; readonly code: string;
  readonly raised: string; readonly key: string; readonly dialog: string; readonly bubble: string; readonly onAccent: string;
  readonly searchBack: string; readonly searchText: string;
  readonly diffAddBack: string; readonly diffAdd: string; readonly diffDelBack: string; readonly diffDel: string;
  readonly diffContext: string;
  /** Agent name colours, each readable on `background` and on `selected`. */
  readonly hues: readonly string[];
}
/** A surface painted by reverse video rather than a colour: the terminal-default selection. */
export const REVERSE = "reverse";

/**
 * Eight name colours per Corral preset for telling agents apart. Each keeps at least 4.5:1 contrast on the
 * panel `background` and on the `selected` row, so a hued name stays readable on a selected row.
 */
export const AGENT_HUES: Readonly<Record<LegacyAppearance, readonly string[]>> = {
  dark: ["#8fa3c7", "#b9a0f5", "#7fd4e8", "#f08fc0", "#f2a97e", "#a9dcb4", "#e3bd7c", "#83a8ef"],
  light: ["#3d5280", "#6b3fc4", "#0b6577", "#a8286a", "#a3460f", "#256b3a", "#7a5300", "#1f55b8"],
  contrast: ["#a9bde6", "#cdb6ff", "#8fe6f7", "#ff9fd0", "#ffb98e", "#b5f0c0", "#ffd88a", "#9cc4ff"],
};
/** Other presets name agents with their own accent inks; the catalog checks each on body and selected surfaces. */
const HUE_ROLES: readonly ThemeRole[] = ["accent", "markdown_heading", "info", "markdown_bullet", "warning", "success",
  "markdown_quote", "review_next_step", "markdown_link", "error"];

/** The preset an appearance paints on a terminal: System follows the terminal's appearance, else a fixed preset. */
export function presetFor(appearance: Appearance, terminal: TerminalSupport = DEFAULT_TERMINAL): PresetId {
  return appearance === "system" ? themeCatalog.defaults[terminal.appearance] : resolveTheme(appearance, terminal.appearance).id;
}

/** WCAG contrast ratio of two `#rrggbb` colours. */
export function contrastRatio(a: string, b: string): number {
  const luminance = (hex: string) => {
    const [red = 0, green = 0, blue = 0] = [1, 3, 5].map(i => Number.parseInt(hex.slice(i, i + 2), 16) / 255)
      .map(c => c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
    return 0.2126 * red + 0.7152 * green + 0.0722 * blue;
  };
  const [high, low] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return ((high ?? 0) + 0.05) / ((low ?? 0) + 0.05);
}

function catalogPalette(id: PresetId): PanelPalette {
  const preset = themeCatalog.presets[id], r = preset.roles;
  // Inline code is drawn on the canvas and in the user bubble; where its catalog ink is not checked readable on
  // both, it reads as body text (still set apart by its Markdown shape).
  const code = [r.background, r.surface_user].every(bg => contrastRatio(r.markdown_inline_code_text, bg) >= 4.5)
    ? r.markdown_inline_code_text : r.text;
  const legacy = LEGACY.find(slug => themeCatalog.legacy_ids[slug] === id);
  return { id, ink: "catalog", appearance: preset.appearance,
    background: r.background, text: r.text, muted: r.secondary_text, accent: r.accent,
    rule: r.border_strong, success: r.success, warning: r.warning, error: r.error,
    selected: r.selection_background, line: r.border, head: r.markdown_heading, code,
    raised: r.surface_raised, key: r.surface_key, dialog: r.surface_dialog, bubble: r.surface_user, onAccent: r.on_accent,
    searchBack: r.search_background, searchText: r.search_text,
    diffAddBack: r.diff_added_background, diffAdd: r.diff_added_text, diffDelBack: r.diff_removed_background,
    diffDel: r.diff_removed_text, diffContext: r.diff_context,
    hues: legacy ? AGENT_HUES[legacy] : [...new Set(HUE_ROLES.map(role => r[role]))].slice(0, 8) };
}
function terminalDefaultPalette(id: PresetId): PanelPalette {
  const none = "";
  return { id, ink: "terminal-default", appearance: themeCatalog.presets[id].appearance,
    background: none, text: none, muted: none, accent: none, rule: none, success: none, warning: none, error: none,
    selected: REVERSE, line: none, head: none, code: none, raised: none, key: none, dialog: none, bubble: none, onAccent: none,
    searchBack: none, searchText: none, diffAddBack: none, diffAdd: none, diffDelBack: none, diffDel: none, diffContext: none,
    hues: [none] };
}
/** The palette `appearance` paints on `terminal`; the selected preset is kept even when the terminal cannot show it. */
export function resolvePalette(appearance: Appearance, terminal: TerminalSupport = DEFAULT_TERMINAL): PanelPalette {
  const id = presetFor(appearance, terminal);
  return terminal.colors === "catalog" ? catalogPalette(id) : terminalDefaultPalette(id);
}

/** The Corral presets on a truecolor terminal, under their legacy names. */
export const PACKAGED = {
  dark: catalogPalette("corral-dark"), light: catalogPalette("corral-light"), contrast: catalogPalette("corral-contrast"),
} as const;

/**
 * The terminal this native host paints on (one per process). Panels set it once the TUI reports its color mode;
 * every palette setter resolves against it, so a terminal without truecolor never receives catalog RGB.
 */
let terminal: TerminalSupport = DEFAULT_TERMINAL;
export function setTerminalSupport(support: TerminalSupport): void { terminal = support; }
export function terminalSupport(): TerminalSupport { return terminal; }
/** The palette `appearance` paints on this process's terminal. */
export function activePalette(appearance: Appearance): PanelPalette { return resolvePalette(appearance, terminal); }

/** `amount` of `over` mixed into `base`: derived tints stay on the packaged palette. Terminal defaults stay default. */
export function tint(base: string, over: string, amount: number): string {
  if (!base.startsWith("#") || !over.startsWith("#")) return "";
  return "#" + [1, 3, 5].map(i => {
    const a = Number.parseInt(base.slice(i, i + 2), 16), b = Number.parseInt(over.slice(i, i + 2), 16);
    return Math.round(a + (b - a) * amount).toString(16).padStart(2, "0");
  }).join("");
}
/**
 * The SGR for a palette colour. A truecolor `#rrggbb` paints it. The terminal default `""` paints nothing as a
 * foreground, and as a background ends reverse video (every surface returns to the canvas through it);
 * {@link REVERSE} starts reverse video.
 */
export function ansi(hex: string, background = false): string {
  if (hex === REVERSE) return "\x1b[7m";
  if (!hex.startsWith("#")) return background ? "\x1b[27m" : "";
  return `\x1b[${background ? 48 : 38};2;${[1, 3, 5].map(i => Number.parseInt(hex.slice(i, i + 2), 16)).join(";")}m`;
}
