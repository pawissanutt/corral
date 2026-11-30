// Agent name colours. One native host per process, so the active appearance is module state, set next to
// `setPanelAppearance`. A hue is an index; it cycles through the appearance's eight colours.
import { activePalette, ansi, PACKAGED, type Appearance, type PanelPalette } from "./appearance.ts";

let hues: readonly string[] = PACKAGED.dark.hues.map(hex => ansi(hex));

export function setAgentHueAppearance(appearance: Appearance | PanelPalette): void {
  hues = (typeof appearance === "string" ? activePalette(appearance) : appearance).hues.map(hex => ansi(hex));
}
/** ANSI foreground for hue `hue`; any integer is valid and wraps around the palette. */
export function agentColor(hue: number): string {
  const size = hues.length, index = ((Math.trunc(hue) % size) + size) % size;
  return hues[index] ?? "";
}

let hueOf: (id: string) => number | undefined = () => undefined;
/** Where an agent id's hue comes from; the host sets it once, before the transcript draws. */
export function setAgentHueSource(source: (id: string) => number | undefined): void { hueOf = source; }
/** ANSI foreground for agent `id`, or undefined when it is not a child this session knows. */
export function agentIdColor(id: string): string | undefined {
  const hue = hueOf(id);
  return hue === undefined ? undefined : agentColor(hue);
}
