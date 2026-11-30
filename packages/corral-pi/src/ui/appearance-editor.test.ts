import { expect, test } from "bun:test";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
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
