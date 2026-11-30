import { afterAll, beforeAll, expect, test } from "bun:test";
import * as sdk from "@earendil-works/pi-coding-agent";
import { stripTerminalSequences } from "@earendil-works/pi-tui";
// The theme global the SDK components read; the package does not export its setter.
import { setThemeInstance } from "../../node_modules/@earendil-works/pi-coding-agent/dist/modes/interactive/theme/theme.js";
import { ansi, resolvePalette, type PanelPalette } from "./appearance.ts";
import { panelTheme } from "./panels-theme.ts";
import { canvasInk, DEFAULT_READING, installReadingHooks, setReading, setReadingPalette, type MarkdownStyle } from "./reading-theme.ts";
import { themeCatalog } from "./theme-catalog.ts";

const DARK = resolvePalette("dark", { colors: "catalog", appearance: "dark" });
const REDUCED = resolvePalette("dark", { colors: "terminal-default", appearance: "dark" });
const roles = themeCatalog.presets["corral-dark"].roles;
const REPLY = "# Plan\n\nWarning: review the [docs](https://example.test).\n\n```ts\nconst name = \"corral\";\n```";

beforeAll(() => installReadingHooks());
afterAll(() => { setReading(DEFAULT_READING); setReadingPalette(DARK); sdk.initTheme("dark", false); });

function paint(palette: PanelPalette, markdown: MarkdownStyle): void {
  setReading({ markdown, reviewCues: true, phrases: ["review"] });
  setReadingPalette(palette);
  setThemeInstance(panelTheme(sdk.Theme, "truecolor", palette));
}
/** Rendered rows of a finished reply (the real SGR a terminal receives), keyed by their visible text. */
function reply(text: string): Map<string, string> {
  const rows = new sdk.AssistantMessageComponent({ stopReason: "stop", content: [{ type: "text", text }] },
    false, sdk.getMarkdownTheme(), "", 1, []).render(80);
  return new Map(rows.map(row => [stripTerminalSequences(row).trim(), row]));
}

test("Colorful paints Markdown and fence syntax roles, cue labels and personal phrases on a truecolor terminal", () => {
  paint(DARK, "colorful");
  const rows = reply(REPLY);
  expect(rows.get("Plan")).toContain(ansi(roles.markdown_heading));
  const cue = rows.get("Warning: review the docs.")!;
  expect(cue).toContain(`${ansi(canvasInk("corral-dark", "review_warning"))}Warning:`);
  expect(cue).toContain(`${ansi(roles.personal_mark_background, true)}${ansi(roles.personal_mark_text)}review`);
  // The link label is opaque: no mark inside it, whatever the phrases.
  expect(rows.get("const name = \"corral\";")).toContain(ansi(canvasInk("corral-dark", "syntax_string")));
});

test("a quote's ink resumes after a mark inside it", () => {
  paint(DARK, "colorful");
  const quote = reply("> Blocker: none, review done.").get("│ Blocker: none, review done.")!;
  const ink = ansi(canvasInk("corral-dark", "markdown_quote"));
  expect(quote).toContain(`Blocker:\x1b[39m${ink}`);
  expect(quote).toContain(`review\x1b[39;49m${ink}`);
});

test("a personal phrase wrapped across rows or table cells never leaves its fill on", () => {
  paint(DARK, "colorful");
  setReading({ markdown: "colorful", reviewCues: true, phrases: ["review review review review review review"] });
  const rows = new sdk.AssistantMessageComponent({ stopReason: "stop", content: [{ type: "text",
    text: "review review review review review review\n\n| A | B |\n|---|---|\n| review review review review review review | b |" }] },
  false, sdk.getMarkdownTheme(), "", 1, []).render(24);
  expect(rows.join("")).toContain(ansi(roles.personal_mark_background, true));
  for (const row of rows) if (row.includes("\x1b[48;2;")) expect(row.lastIndexOf("\x1b[48;2;") < row.lastIndexOf("\x1b[39;49m")).toBeTrue();
});

test("Quiet reads headings and code in body ink but keeps cues and personal marks", () => {
  paint(DARK, "quiet");
  const rows = reply(REPLY);
  expect(rows.get("Plan")).not.toContain(ansi(roles.markdown_heading));
  expect(rows.get("const name = \"corral\";")).not.toContain(ansi(canvasInk("corral-dark", "syntax_string")));
  expect(rows.get("Warning: review the docs.")).toContain(ansi(roles.personal_mark_background, true));
});

test("tool rows keep highlighted code plain: syntax inks paint Markdown fences only", () => {
  paint(DARK, "colorful");
  const tool = sdk.highlightCode("const name = \"corral\";", "ts").join("\n");
  expect(tool).not.toContain(ansi(canvasInk("corral-dark", "syntax_string")));
});

test("the owner's own message is never marked, and marks add no text", () => {
  paint(DARK, "colorful");
  const user = new sdk.UserMessageComponent("Warning: review this", sdk.getMarkdownTheme(), 1, []).render(80).join("\n");
  expect(user).not.toContain(ansi(roles.personal_mark_background, true));
  const marked = [...reply(REPLY).keys()];
  setReading({ ...DEFAULT_READING, reviewCues: false });
  setThemeInstance(panelTheme(sdk.Theme, "truecolor", DARK));
  expect([...reply(REPLY).keys()]).toEqual(marked);
});

test("terminal default colours underline marks instead of painting catalog colours", () => {
  paint(REDUCED, "colorful");
  const cue = reply(REPLY).get("Warning: review the docs.")!;
  expect(cue).toContain("\x1b[4mWarning:\x1b[24m");
  expect(cue).toContain("\x1b[4mreview\x1b[24m");
  expect(cue).not.toMatch(/\x1b\[(?:38|48);2;/);
});
