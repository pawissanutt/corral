import { expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { stripTerminalSequences, visibleWidth } from "@earendil-works/pi-tui";
import { readPersonalPreferences, savePersonalPreference } from "../host/preferences.ts";
import { terminalSettings } from "../host/terminal-settings.ts";
import type { TerminalSupport } from "./appearance.ts";
import { SAMPLE_REVIEW, type Look } from "./appearance-editor.ts";
import { DEFAULT_READING } from "./reading-theme.ts";
import { SettingsPage, type PersonalSettings, type SettingsControl } from "./settings-view.ts";

const ENTER = "\r", ESC = "\x1b", DOWN = "\x1b[B", RIGHT = "\x1b[C", DELETE = "\x1b[3~";
const plain = (lines: readonly string[]) => lines.map(line => stripTerminalSequences(line)).join("\n");
const flush = () => new Promise<void>(resolve => setTimeout(resolve, 0));
const PERSONAL: PersonalSettings = { appearance: "dark", density: "comfortable", motion: "animate", bell: "off" };

/** A Settings page whose terminal look and saves are recorded; F2 made this session Corral Light, saved is Dark. */
function editor(terminal: TerminalSupport = { colors: "catalog", appearance: "dark" }) {
  const shown: Look[] = [], saves: { look: Look; saved: Look }[] = [];
  let now: Look = { appearance: "light", reading: { markdown: "quiet", reviewCues: false, phrases: ["flaky"] } };
  const before = now;
  const control: SettingsControl = {
    read: async () => ({ personal: PERSONAL, reading: DEFAULT_READING, workspace: { editable: false, reason: "none" } }),
    listStartupModels: async () => [], setStartupModel: async () => {}, setPersonal: async () => {},
    setLook: async (look, saved) => { saves.push({ look, saved }); },
  };
  const page = new SettingsPage({
    control, role: "assistant", session: () => PERSONAL, apply() {}, changed() {}, terminal: () => terminal,
    preview: (markdown, width) => markdown.split("\n").map(line => line.slice(0, width)),
    look: { current: () => now, show: look => { now = look; shown.push(look); } },
  });
  page.open(() => {});
  return { page, shown, saves, now: () => now, before };
}

test("arrows preview a palette and reading options live; Esc restores this terminal exactly and saves nothing", async () => {
  const { page, shown, saves, now, before } = editor();
  await flush();
  // Selection starts on Appearance & reading outside a workspace.
  page.handleInput(ENTER);
  let text = plain(page.render(120, 40, "Chat"));
  expect(text).toContain("PREVIEW · sample review");
  expect(text).toContain("Review: retry budget");
  page.handleInput(RIGHT);
  expect(now().appearance).not.toBe("light");
  page.handleInput(DOWN); page.handleInput(RIGHT);
  page.handleInput(DOWN); page.handleInput(ENTER);
  expect(now().reading).toEqual({ markdown: "colorful", reviewCues: true, phrases: ["flaky"] });
  page.handleInput(ESC);
  expect(shown.at(-1)).toEqual(before);
  expect(now()).toBe(before);
  expect(saves).toEqual([]);
  text = plain(page.render(120, 40, "Chat"));
  expect(text).toContain("Cancelled");
  expect(text).not.toContain("PREVIEW");
});

test("phrases add and remove by keyboard, rejecting duplicates and over-long entries whole; Apply saves the draft", async () => {
  const { page, saves, now } = editor();
  await flush();
  page.handleInput(ENTER);
  for (let i = 0; i < 3; i++) page.handleInput(DOWN); // Phrases
  page.handleInput(ENTER); page.handleInput(ENTER);
  for (const ch of "FLAKY") page.handleInput(ch);
  page.handleInput(ENTER);
  expect(plain(page.render(120, 40, "Chat"))).toContain("already in the list");
  for (let i = 0; i < 5; i++) page.handleInput("\x7f");
  for (const ch of "x".repeat(65)) page.handleInput(ch);
  page.handleInput(ENTER);
  expect(plain(page.render(120, 40, "Chat"))).toContain("at most 64 characters");
  expect(now().reading.phrases).toEqual(["flaky"]);
  for (let i = 0; i < 65; i++) page.handleInput("\x7f");
  for (const ch of "retry budget") page.handleInput(ch);
  page.handleInput(ENTER);
  expect(now().reading.phrases).toEqual(["flaky", "retry budget"]);
  // Back on the list: remove "flaky".
  page.handleInput("\x1b[A"); page.handleInput(DELETE);
  expect(now().reading.phrases).toEqual(["retry budget"]);
  page.handleInput(ESC);
  page.handleInput(DOWN); page.handleInput(DOWN); // Reset, Apply
  page.handleInput(ENTER);
  await flush();
  expect(saves).toHaveLength(1);
  expect(saves[0]!.look).toEqual({ appearance: "light", reading: { markdown: "quiet", reviewCues: false, phrases: ["retry budget"] } });
  expect(saves[0]!.saved).toEqual({ appearance: "dark", reading: DEFAULT_READING });
  const text = plain(page.render(120, 40, "Chat"));
  expect(text).toContain("Saved · Corral Light · Quiet · cues off · 1 phrase");
});

test("a narrow pane fits every row, keeps the preview, and says what a reduced-color terminal cannot show", async () => {
  const { page } = editor({ colors: "terminal-default", appearance: "light" });
  await flush();
  page.handleInput(ENTER);
  for (const [width, rows] of [[32, 0], [40, 24]] as const) {
    const lines = page.render(width, rows, "Chat");
    for (const line of lines) expect(visibleWidth(line)).toBeLessThanOrEqual(width);
    if (rows) expect(lines.length).toBeLessThanOrEqual(rows);
    const text = plain(lines);
    expect(text).toContain("No truecolor here");
    expect(text).toContain("PREVIEW");
  }
  // Reset shows the defaults; Esc puts this terminal back.
  for (let i = 0; i < 4; i++) page.handleInput(DOWN);
  page.handleInput(ENTER);
  expect(plain(page.render(60, 0, "Chat"))).toContain("Defaults shown");
});

test("the shared sample review carries every role the preview demonstrates", () => {
  for (const part of ["## ", "Decision:", "Warning:", "Blocker:", "Next step:", "](https://", "`crates/", "| --- |", "```rust"]) {
    expect(SAMPLE_REVIEW).toContain(part);
  }
});

test("Apply writes only the changed personal files; earlier preferences survive and no other file appears", async () => {
  const home = mkdtempSync(join(tmpdir(), "pi-look-"));
  const env = { HOME: home };
  try {
    savePersonalPreference("appearance", "contrast", env);
    savePersonalPreference("density", "compact", env);
    const control = terminalSettings("worker", undefined, "", { env });
    const snapshot = await control.read();
    const saved: Look = { appearance: snapshot.personal.appearance, reading: snapshot.reading };
    expect(saved).toEqual({ appearance: "contrast", reading: DEFAULT_READING });
    await control.setLook({ ...saved, reading: { ...saved.reading, reviewCues: false, phrases: ["retry budget"] } }, saved);
    const dir = join(home, ".local/share/corral/corral-pi/preferences");
    expect(readdirSync(dir).sort()).toEqual(["appearance.json", "density.json", "phrases.json", "reviewCues.json"]);
    expect(readPersonalPreferences(env)).toMatchObject({ appearance: "contrast", density: "compact", markdown: "colorful",
      reviewCues: "off", phrases: ["retry budget"] });
  } finally { rmSync(home, { recursive: true, force: true }); }
});

test("Tab shows the preview alone in a short pane; a pasted line break is refused whole", async () => {
  const { page, now } = editor();
  await flush();
  page.handleInput(ENTER);
  expect(plain(page.render(36, 12, "Chat"))).toContain("Tab shows the preview");
  page.handleInput("\t");
  let lines = page.render(36, 12, "Chat");
  expect(lines.length).toBeLessThanOrEqual(12);
  expect(plain(lines)).toContain("Review: retry budget");
  page.handleInput(DOWN);
  expect(now().reading.markdown).toBe("quiet");
  page.handleInput("\t");
  for (let i = 0; i < 3; i++) page.handleInput(DOWN);
  page.handleInput(ENTER); page.handleInput(ENTER);
  page.handleInput("\x1b[200~retry\nbudget\x1b[201~");
  expect(plain(page.render(60, 0, "Chat"))).toContain("one line of text");
  page.handleInput("\x1b[200~retry budget\x1b[201~");
  page.handleInput(ENTER);
  expect(now().reading.phrases).toEqual(["flaky", "retry budget"]);
  lines = page.render(36, 0, "Chat");
  for (const line of lines) expect(visibleWidth(line)).toBeLessThanOrEqual(36);
});

test("a failed Apply puts back each file exactly as stored, even a value this build reads as a fallback", async () => {
  const home = mkdtempSync(join(tmpdir(), "pi-look-"));
  const env = { HOME: home }, dir = join(home, ".local/share/corral/corral-pi/preferences");
  try {
    savePersonalPreference("density", "compact", env);
    // A newer client's palette: read here as System, and no markdown file at all.
    writeFileSync(join(dir, "appearance.json"), '"future-palette"\n');
    const before = readFileSync(join(dir, "appearance.json"));
    // Appearance and markdown really are written; the phrases write fails after them.
    const control = terminalSettings("worker", undefined, "", { env, save: (key, value, at) => {
      if (key === "phrases") throw new Error("disk full");
      savePersonalPreference(key, value, at);
    } });
    const snapshot = await control.read();
    const saved: Look = { appearance: snapshot.personal.appearance, reading: snapshot.reading };
    expect(saved.appearance).toBe("system");
    await expect(control.setLook({ appearance: "nord-dark", reading: { ...DEFAULT_READING, markdown: "quiet", phrases: ["flaky"] } }, saved))
      .rejects.toThrow("disk full");
    expect(readFileSync(join(dir, "appearance.json"))).toEqual(before);
    expect(existsSync(join(dir, "markdown.json"))).toBeFalse();
    expect(readdirSync(dir).sort()).toEqual(["appearance.json", "density.json"]);

    // A path whose state could not be put back is refused before anything is written.
    mkdirSync(join(dir, "phrases.json"));
    await expect(terminalSettings("worker", undefined, "", { env }).setLook({ appearance: "nord-dark",
      reading: { ...DEFAULT_READING, phrases: ["flaky"] } }, saved)).rejects.toThrow();
    expect(readFileSync(join(dir, "appearance.json"))).toEqual(before);
  } finally { rmSync(home, { recursive: true, force: true }); }
});

test("a short narrow pane reaches this terminal's limits and pages the preview with the keys it shows", async () => {
  const { page } = editor({ colors: "terminal-default", appearance: "dark" });
  await flush();
  page.handleInput(ENTER);
  page.handleInput("\x1b[D"); page.handleInput("\x1b[D"); // Corral Light → Corral Dark → System
  const controls = plain(page.render(36, 10, "Chat"));
  expect(controls).toContain("System");
  expect(controls).not.toContain("No truecolor here");
  expect(controls).toContain("Tab: preview and terminal limits");
  page.handleInput("\t");
  let lines = page.render(36, 10, "Chat");
  expect(lines.length).toBeLessThanOrEqual(10);
  expect(plain(lines)).toContain("No truecolor here");
  expect(plain(lines)).toContain("PgUp/PgDn");
  const first = plain(lines);
  page.handleInput("\x1b[6~"); // PgDn
  lines = page.render(36, 10, "Chat");
  expect(plain(lines)).not.toBe(first);
  // Page through to the System note and the sample itself.
  let seen = first + plain(lines);
  for (let i = 0; i < 20; i++) { page.handleInput("\x1b[6~"); seen += plain(page.render(36, 10, "Chat")); }
  expect(seen).toContain("Review: retry budget");
  expect(seen.replace(/\s+/g, " ")).toContain("System follows this terminal's dark background");
  page.handleInput("\x1b[5~");
  expect(plain(page.render(36, 10, "Chat"))).not.toBe(seen);
});

test("a very short pane keeps the selected Apply row in view", async () => {
  const { page } = editor({ colors: "terminal-default", appearance: "dark" });
  await flush();
  page.handleInput(ENTER);
  for (let i = 0; i < 5; i++) page.handleInput(DOWN);
  const lines = plain(page.render(32, 6, "Chat")).split("\n");
  expect(lines.length).toBeLessThanOrEqual(6);
  expect(lines.some(line => line.includes("▌") && line.includes("Apply"))).toBeTrue();
});
