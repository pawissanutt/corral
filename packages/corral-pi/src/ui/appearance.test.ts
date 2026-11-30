import { afterEach, expect, test } from "bun:test";
import * as sdk from "@earendil-works/pi-coding-agent";
import { stripTerminalSequences } from "@earendil-works/pi-tui";
// The theme global the SDK components read; the package does not export its setter.
import { setThemeInstance } from "../../node_modules/@earendil-works/pi-coding-agent/dist/modes/interactive/theme/theme.js";
import { AgentMessageCard, classifyAgentNote } from "./agent-message.ts";
import { agentIdColor, setAgentHueAppearance, setAgentHueSource } from "./agent-hues.ts";
import { listRow } from "./panel-parts.ts";
import {
  AGENT_HUES, ansi, contrastRatio, DEFAULT_TERMINAL, detectTerminal, isAppearance, presetFor, resolvePalette, setTerminalSupport,
} from "./appearance.ts";
import { panelTheme } from "./panels-theme.ts";
import { box, PANEL_BG, PANEL_SELECTED, setPanelAppearance } from "./panels-view.ts";
import { PanelCanvas, setCanvasAppearance } from "./panel-canvas.ts";
import { themeCatalog } from "./theme-catalog.ts";

afterEach(() => {
  setTerminalSupport(DEFAULT_TERMINAL); setPanelAppearance("dark"); setCanvasAppearance("dark"); setAgentHueAppearance("dark");
  setAgentHueSource(() => undefined); sdk.initTheme("dark", false);
});
const RGB = /\x1b\[[0-9;]*[34]8;2;/;

test("saved palettes: legacy slugs, System and catalog IDs are valid; labels and families are not", () => {
  for (const value of ["dark", "light", "contrast", "system", "nord-dark", "catppuccin-latte"]) expect(isAppearance(value)).toBeTrue();
  for (const value of ["dracula", "Nord Dark", "dracula-light", "", 1, null]) expect(isAppearance(value)).toBeFalse();
});

test("the terminal decides depth and System appearance, with a dark fallback when it says nothing", () => {
  expect(detectTerminal("truecolor", {})).toEqual({ colors: "catalog", appearance: "dark" });
  expect(detectTerminal("256color", {}).colors).toBe("terminal-default");
  expect(detectTerminal("truecolor", { NO_COLOR: "1" }).colors).toBe("terminal-default");
  expect(detectTerminal("truecolor", { COLORFGBG: "0;15" }).appearance).toBe("light");
  expect(detectTerminal("truecolor", { COLORFGBG: "15;0" }).appearance).toBe("dark");
  expect(presetFor("system", { colors: "catalog", appearance: "light" })).toBe("corral-light");
  // A fixed choice stays itself on a terminal of the other appearance.
  expect(presetFor("dracula-dark", { colors: "catalog", appearance: "light" })).toBe("dracula-dark");
  expect(presetFor("contrast")).toBe("corral-contrast");
});

test("a named palette paints the panels, the canvas and Pi's theme on truecolor", () => {
  const nord = themeCatalog.presets["nord-dark"].roles;
  setPanelAppearance("nord-dark"); setCanvasAppearance("nord-dark");
  expect(box("Files", ["one"], 20, 3).join("")).toContain(ansi(nord.background, true));
  expect(new PanelCanvas().write("\x1b[?1049h\x1b[0m").data).toContain(ansi(nord.background, true));
  const theme = panelTheme(sdk.Theme, "truecolor", "nord-dark");
  expect(theme.getBgAnsi("userMessageBg")).toBe(ansi(nord.surface_user, true));
  expect(theme.getFgAnsi("searchMatchText")).toBe(ansi(nord.search_text));
});

test("reduced colors keep the terminal's own colors; selection reads by reverse video", () => {
  setTerminalSupport(detectTerminal("256color", {}));
  const palette = resolvePalette("dracula-dark", detectTerminal("256color", {}));
  expect(palette.id).toBe("dracula-dark");
  setPanelAppearance("dracula-dark"); setCanvasAppearance("dracula-dark");
  expect(PANEL_SELECTED).toBe("\x1b[7m");
  expect(PANEL_BG).toBe("\x1b[27m");
  const rows = box("Files", ["one"], 20, 3, true).join("\n");
  expect(rows).not.toMatch(RGB);
  expect(stripTerminalSequences(rows)).toContain("Files");
  const passthrough = "\x1b[?1049h\x1b[0mtext\x1b[49m";
  expect(new PanelCanvas().write(passthrough).data).toBe(passthrough);
  setThemeInstance(panelTheme(sdk.Theme, "256color", "dracula-dark"));
  const message = new sdk.AssistantMessageComponent({ stopReason: "stop", content: [{ type: "text", text: "# Title\n\nSee `code` and [a link](https://example.com)." }] },
    false, sdk.getMarkdownTheme(), "", 1, []);
  const rendered = message.render(60).join("\n");
  expect(rendered).not.toMatch(RGB);
  expect(rendered).not.toMatch(/\x1b\[[0-9;]*[34]8;5;/);
  expect(stripTerminalSequences(rendered)).toContain("See code and a link");
  // Without colour, a heading still reads bold and a link underlined.
  expect(rendered).toMatch(/\x1b\[1m(?:\x1b\[[0-9;]*m)*Title/);
  expect(rendered).toMatch(/\x1b\[4m(?:\x1b\[[0-9;]*m)*a link/);
});

test("an existing transcript message repaints in the newly chosen palette", () => {
  const latte = themeCatalog.presets["catppuccin-latte"].roles, mocha = themeCatalog.presets["catppuccin-mocha"].roles;
  setThemeInstance(panelTheme(sdk.Theme, "truecolor", "catppuccin-latte"));
  const message = new sdk.AssistantMessageComponent({ stopReason: "stop", content: [{ type: "text", text: "# Heading" }] },
    false, sdk.getMarkdownTheme(), "", 1, []);
  expect(message.render(40).join("")).toContain(ansi(latte.markdown_heading));
  setThemeInstance(panelTheme(sdk.Theme, "truecolor", "catppuccin-mocha"));
  message.invalidate();
  const after = message.render(40).join("");
  expect(after).toContain(ansi(mocha.markdown_heading));
  expect(after).not.toContain(ansi(latte.markdown_heading));
});

test("a selected list row ends its reverse video under reduced colors", () => {
  setTerminalSupport(detectTerminal("256color", {}));
  setPanelAppearance("dark");
  const row = listRow("chosen", "", true, 20) + "after";
  expect(row.startsWith("\x1b[7m")).toBeTrue();
  expect(row.endsWith("\x1b[27;49mafter")).toBeTrue();
});

test("an agent's card already in the transcript takes the new palette's hue", () => {
  setAgentHueSource(() => 0);
  setAgentHueAppearance("dark");
  const card = new AgentMessageCard(classifyAgentNote("## api: done\nFiles edited:\n- none\nUsage: 1 turn\n\nReport.")!, () => agentIdColor("api"));
  expect(card.render(60)[0]).toContain(ansi(AGENT_HUES.dark[0]!));
  setAgentHueAppearance("light");
  expect(card.render(60)[0]).toContain(ansi(AGENT_HUES.light[0]!));
});

test("a canvas whose defaults became the terminal's own resets the painted ones before an erase", () => {
  const canvas = new PanelCanvas();
  canvas.write("\x1b[?1049h");
  setTerminalSupport(detectTerminal("256color", {}));
  setCanvasAppearance("dark");
  expect(canvas.write("\x1b[2J").data).toBe("\x1b[39;49m\x1b[2J");
});

test("inline code stays readable on the canvas and in the user bubble for every preset", () => {
  for (const id of Object.keys(themeCatalog.presets) as (keyof typeof themeCatalog.presets)[]) {
    const p = resolvePalette(id);
    expect(contrastRatio(p.code, p.background)).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio(p.code, p.bubble)).toBeGreaterThanOrEqual(4.5);
  }
});
