import bundled from "../../assets/themes/catalog.json" with { type: "json" };

export type ThemeAppearance = "light" | "dark";
export type PresetId = keyof typeof bundled.presets;
export type ThemeRole = keyof typeof bundled.presets["corral-dark"]["roles"];
export type TerminalColors = "catalog" | "terminal-default";

type Preset = Readonly<{
  family: string;
  label: string;
  appearance: ThemeAppearance;
  contrast: "normal" | "high";
  roles: Readonly<Record<ThemeRole, string>>;
}>;

type Catalog = Readonly<{
  version: number;
  defaults: Readonly<Record<ThemeAppearance, PresetId>>;
  legacy_ids: Readonly<Partial<Record<string, PresetId>>>;
  terminal_colors: Readonly<Partial<Record<string, TerminalColors>> & { unknown: TerminalColors }>;
  presets: Readonly<Record<PresetId, Preset>>;
}>;

export type ResolvedPreset = Readonly<{ id: PresetId; preset: Preset }>;

if (bundled.version !== 1) throw new Error("Unsupported theme catalog version");
// The imported JSON is checked by scripts/check_theme_catalog.py, including the literal fields
// widened to `string` by TypeScript. A static import also embeds the file in Bun's compiled host.
export const themeCatalog = bundled as Catalog;

/** For a fixed preset: a known ID or legacy alias wins, even on a different system appearance. */
export function resolveTheme(id: string | null | undefined, appearance: ThemeAppearance = "dark"): ResolvedPreset {
  const named = id != null && Object.hasOwn(themeCatalog.legacy_ids, id) ? themeCatalog.legacy_ids[id] : id;
  const selected = named != null && Object.hasOwn(themeCatalog.presets, named) ? named as PresetId : themeCatalog.defaults[appearance];
  return { id: selected, preset: themeCatalog.presets[selected] };
}

/** For a System slot: the selected preset must match the slot's appearance. */
export function resolveThemeSlot(id: string | null | undefined, appearance: ThemeAppearance): ResolvedPreset {
  const resolved = resolveTheme(id, appearance);
  return resolved.preset.appearance === appearance ? resolved : resolveTheme(undefined, appearance);
}

/** Pass the detected mode (`truecolor`, `256`, `16`, `mono`), or an unknown mode. */
export function terminalColors(mode: string): TerminalColors {
  const policies = themeCatalog.terminal_colors;
  return (Object.hasOwn(policies, mode) ? policies[mode] : undefined) ?? policies.unknown;
}
