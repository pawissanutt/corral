import { afterAll, beforeAll, expect, test } from "bun:test";
import * as sdk from "@earendil-works/pi-coding-agent";
import { stripTerminalSequences } from "@earendil-works/pi-tui";
// The theme global the SDK components read; the package does not export its setter.
import { setThemeInstance } from "../../node_modules/@earendil-works/pi-coding-agent/dist/modes/interactive/theme/theme.js";
// What the TUI writes for a rendered row (tabs drawn as three columns); the package does not export it.
import { normalizeTerminalOutput } from "../../node_modules/@earendil-works/pi-tui/dist/utils.js";
// Pi's deferred highlight.js grammars, which hold the languages Limn lacks.
import { loadAllHighlightLanguages } from "../../node_modules/@earendil-works/pi-coding-agent/dist/utils/syntax-highlight.js";
import { ansi, resolvePalette, type PanelPalette } from "./appearance.ts";
import { panelTheme } from "./panels-theme.ts";
import { canvasInk, DEFAULT_READING, highlightFence, installReadingHooks, setReading, setReadingPalette, type MarkdownStyle } from "./reading-theme.ts";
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
/** Rendered rows of a reply (the real SGR a terminal receives); `streaming` keeps the reply open. */
function reply(text: string, width = 80, streaming = false): readonly string[] {
  const message = { stopReason: "stop" as const, content: [{ type: "text" as const, text }] };
  const component = new sdk.AssistantMessageComponent(message, false, sdk.getMarkdownTheme(), "", 1, []);
  if (streaming) component.updateContent(message, true);
  return component.render(width);
}
/** Rendered rows of a finished reply, keyed by their visible text. */
function rowsOf(text: string): Map<string, string> {
  return new Map(reply(text).map(row => [stripTerminalSequences(row).trim(), row]));
}

test("Colorful paints Markdown and fence syntax roles, cue labels and personal phrases on a truecolor terminal", () => {
  paint(DARK, "colorful");
  const rows = rowsOf(REPLY);
  expect(rows.get("Plan")).toContain(ansi(roles.markdown_heading));
  const cue = rows.get("Warning: review the docs.")!;
  expect(cue).toContain(`${ansi(canvasInk("corral-dark", "review_warning"))}Warning:`);
  expect(cue).toContain(`${ansi(roles.personal_mark_background, true)}${ansi(roles.personal_mark_text)}review`);
  // The link label is opaque: no mark inside it, whatever the phrases.
  expect(rows.get("const name = \"corral\";")).toContain(ansi(canvasInk("corral-dark", "syntax_string")));
});

test("Colorful inline code whose ink fails the canvas check reads as its catalog pair; Quiet and the bubble keep theirs", () => {
  const latte = resolvePalette("catppuccin-latte", { colors: "catalog", appearance: "light" });
  const r = themeCatalog.presets["catppuccin-latte"].roles;
  const pair = `${ansi(r.markdown_inline_code_background, true)}${ansi(r.markdown_inline_code_text)}code`;
  paint(latte, "colorful");
  const row = rowsOf("Body `code` text").get("Body code text")!;
  expect(row).toContain(pair);
  expect(cells(row).find(cell => cell.char === "B")?.fill).toBeFalse();
  // Inside the user bubble the bubble's fill resumes after the code.
  const user = new sdk.UserMessageComponent("Body `code` text", sdk.getMarkdownTheme(), 1, []).render(60).join("\n");
  expect(user).toContain(`code\x1b[39m\x1b[49m${ansi(r.surface_user, true)}`);
  paint(latte, "quiet");
  expect(rowsOf("Body `code` text").get("Body code text")).not.toContain(ansi(r.markdown_inline_code_background, true));
  // Where the ink alone is readable, inline code stays ink only.
  paint(DARK, "colorful");
  expect(rowsOf("Body `code` text").get("Body code text")).not.toContain(ansi(roles.markdown_inline_code_background, true));
});

test("a quote's ink resumes after a mark inside it", () => {
  paint(DARK, "colorful");
  const quote = rowsOf("> Blocker: none, review done.").get("│ Blocker: none, review done.")!;
  const ink = ansi(canvasInk("corral-dark", "markdown_quote"));
  expect(quote).toContain(`Blocker:\x1b[39m${ink}`);
  expect(quote).toContain(`review\x1b[39;49m${ink}`);
});

/** Each visible cell of a rendered row and whether a background fill is open over it. */
function cells(row: string): { char: string; fill: boolean }[] {
  const out: { char: string; fill: boolean }[] = [];
  let fill = false;
  for (let i = 0; i < row.length;) {
    const rest = row.slice(i), osc = /^\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/.exec(rest), sgr = /^\x1b\[([0-9;:]*)m/.exec(rest);
    if (osc) { i += osc[0].length; continue; }
    if (sgr) {
      const params = (sgr[1] ?? "").split(";");
      for (let k = 0; k < params.length; k++) {
        const code = Number(params[k] || 0);
        if (code === 38 || code === 48) { fill ||= code === 48; k += params[k + 1] === "2" ? 4 : 2; }
        else if (code === 0 || code === 49) fill = false;
      }
      i += sgr[0].length;
      continue;
    }
    out.push({ char: row[i] ?? "", fill });
    i++;
  }
  return out;
}
/** No fill over a row's trailing padding or a table border. */
function fillStaysOnText(rows: readonly string[]): void {
  for (const row of rows) {
    const drawn = cells(row), last = drawn.findLastIndex(cell => cell.char !== " ");
    expect(drawn.filter((cell, index) => cell.fill && (index > last || "│┼├┤".includes(cell.char)))).toEqual([]);
  }
}

test("a personal phrase wrapped across rows or table cells keeps its fill on its text only", () => {
  paint(DARK, "colorful");
  const long = "review review review review review review review review";
  setReading({ markdown: "colorful", reviewCues: true, phrases: ["abcdefghijklmnopqrstuvwxyz", long] });
  const word = reply("abcdefghijklmnopqrstuvwxyz next", 15);
  expect(word.join("")).toContain(ansi(roles.personal_mark_background, true));
  fillStaysOnText(word);
  // The fill resumes on the continuation row.
  expect(cells(word.find(row => row.includes("nopq")) ?? "").find(cell => cell.char === "n")?.fill).toBeTrue();
  const table = reply(`| A | B |\n|---|---|\n| ${long} | b |`, 60);
  // The phrase wraps inside its cell and keeps its fill on both rows.
  expect(table.filter(row => cells(row).some(cell => cell.fill)).length).toBe(2);
  fillStaysOnText(table);
});

test("a streaming reply marks a paragraph once a blank line or a hidden block ends it, not at a soft newline", () => {
  paint(DARK, "colorful");
  const cue = ansi(canvasInk("corral-dark", "review_decision"));
  for (const source of ["Decision: review\n\n", "Decision: review\n\n<!-- hidden -->"]) {
    expect(reply(source, 60, true).join("\n")).toContain(`${cue}Decision:`);
  }
  expect(reply("Decision: review\n", 60, true).join("\n")).not.toContain(cue);
});

test("tab-indented code is not prose, and an encoded cue colon still marks the label as drawn", () => {
  paint(DARK, "colorful");
  expect(reply("Intro\n\n\tDecision: review").join("\n")).not.toContain(ansi(canvasInk("corral-dark", "review_decision")));
  const encoded = reply("Warning&#58; review").join("\n");
  expect(encoded).toContain(`${ansi(canvasInk("corral-dark", "review_warning"))}Warning&#58;\x1b[39m`);
  expect(encoded).toContain(`${ansi(roles.personal_mark_text)}review`);
});

test("Quiet reads headings and code in body ink but keeps cues and personal marks", () => {
  paint(DARK, "quiet");
  const rows = rowsOf(REPLY);
  expect(rows.get("Plan")).not.toContain(ansi(roles.markdown_heading));
  expect(rows.get("const name = \"corral\";")).not.toContain(ansi(canvasInk("corral-dark", "syntax_string")));
  expect(rows.get("Warning: review the docs.")).toContain(ansi(roles.personal_mark_background, true));
});

test("a fence's multiline comment closes its ink on every row; Pi paints a language Limn lacks; unknown stays plain", async () => {
  await loadAllHighlightLanguages();
  paint(DARK, "colorful");
  const comment = ansi(canvasInk("corral-dark", "syntax_comment")), string = ansi(canvasInk("corral-dark", "syntax_string"));
  const rows = rowsOf("```ts\n/* one\ntwo */ const a = 1;\n```\n\nafter");
  for (const key of ["/* one", "two */ const a = 1;"]) expect(rows.get(key)).toContain(comment);
  // The hook's own rows: one per source line, the same text, and every ink closed on the row that opens it.
  const source = "/* one\n\ttwo */ `a\n\nb` ;\n";
  const lines = highlightFence(source, "ts");
  expect(lines.map(line => stripTerminalSequences(line))).toEqual(source.split("\n"));
  for (const line of lines) expect(line.replace(/\x1b\[38;2;[\d;]+m[^\x1b]*\x1b\[39m/g, "")).not.toContain("\x1b");
  expect(rows.get("after")).not.toContain(comment);
  expect(rowsOf("```coffeescript\nx = \"corral\"\n```").get("x = \"corral\"")).toContain(string);
  expect(rowsOf("```nolang\nx = \"corral\"\n```").get("x = \"corral\"")).not.toContain(string);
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
  const marked = [...rowsOf(REPLY).keys()];
  setReading({ ...DEFAULT_READING, reviewCues: false });
  setThemeInstance(panelTheme(sdk.Theme, "truecolor", DARK));
  expect([...rowsOf(REPLY).keys()]).toEqual(marked);
});

test("terminal default colours underline marks instead of painting catalog colours", () => {
  paint(REDUCED, "colorful");
  const cue = rowsOf(REPLY).get("Warning: review the docs.")!;
  expect(cue).toContain("\x1b[4mWarning:\x1b[24m");
  expect(cue).toContain("\x1b[4mreview\x1b[24m");
  expect(cue).not.toMatch(/\x1b\[(?:38|48);2;/);
});

test("streamed boundaries follow CommonMark: CR line ends, a completed heading, a hidden block in a quote", () => {
  paint(DARK, "colorful");
  const cue = ansi(canvasInk("corral-dark", "review_decision")), fill = ansi(roles.personal_mark_background, true);
  expect(reply("Decision: review\r\ncontinued", 60, true).join("\n")).not.toContain(cue);
  expect(reply("Decision: review\r\r", 60, true).join("\n")).toContain(cue);
  expect(reply("> Decision: review\n>\n> <!-- hidden -->", 60, true).join("\n")).toContain(cue);
  expect(reply("# review\n", 60, true).join("\n")).toContain(fill);
  expect(reply("# review", 60, true).join("\n")).not.toContain(fill);
});

test("indentation keeps its block meaning: a reply opening with tab-indented code, a tab after a list marker", () => {
  paint(DARK, "colorful");
  const cue = ansi(canvasInk("corral-dark", "review_decision"));
  expect(reply("\tDecision: review").join("\n")).not.toContain(cue);
  expect(reply("-  \tDecision: review").join("\n")).toContain(`${cue}Decision:`);
});

test("a blank quote line settles the quoted paragraph while streaming; a soft line end in the quote does not", () => {
  paint(DARK, "colorful");
  const cue = ansi(canvasInk("corral-dark", "review_decision"));
  expect(reply("> Decision: review\n>\n", 60, true).join("\n")).toContain(`${cue}Decision:`);
  expect(reply("> - Decision: review\n>\n", 60, true).join("\n")).toContain(`${cue}Decision:`);
  expect(reply("> Decision: review\n", 60, true).join("\n")).not.toContain(cue);
  // One reply streamed token by token: an unfinished `>` line may still continue the paragraph.
  const message = (text: string) => ({ stopReason: "stop" as const, content: [{ type: "text" as const, text }] });
  const component = new sdk.AssistantMessageComponent(message(""), false, sdk.getMarkdownTheme(), "", 1, []);
  const marked = (text: string) => { component.updateContent(message(text), true); return component.render(60).join("\n").includes(cue); };
  expect(["> Decision: review\n", "> Decision: review\n>", "> Decision: review\n> more", "> Decision: review\n> more\n>\n"]
    .map(marked)).toEqual([false, false, false, true]);
});

test("tabs mean indentation only in a line's block structure: CR line ends count, an inline tab stays a tab", () => {
  paint(DARK, "colorful");
  const decision = ansi(canvasInk("corral-dark", "review_decision")), next = ansi(canvasInk("corral-dark", "review_next_step"));
  expect(reply("Intro\r\r\tDecision: review").join("\n")).not.toContain(decision);
  expect(reply("Intro\n\n\tDecision: review").join("\n")).not.toContain(decision);
  const tabbed = reply("   Next\tstep: review").join("\n");
  expect(tabbed).not.toContain(`${next}Next`);
  expect(stripTerminalSequences(normalizeTerminalOutput(tabbed))).toContain("Next   step: review");
  expect(tabbed).toContain(`${ansi(roles.personal_mark_text)}review`);
  expect(reply("   Next step: review").join("\n")).toContain(`${next}Next step:`);
});
