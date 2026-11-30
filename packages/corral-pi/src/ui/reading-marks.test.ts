import { describe, expect, test } from "bun:test";
import { Markdown, type MarkdownTheme } from "@earendil-works/pi-tui";
import examples from "../../../../docs/contracts/reading-marks-v1/examples.json" with { type: "json" };
import { blockText, effectivePhrases, markBlock, markToken, tokenMarks, type MarkSettings } from "./reading-marks.ts";

const plain = (text: string) => text;
const BASE: MarkdownTheme = {
  heading: plain, link: plain, linkUrl: plain, code: plain, codeBlock: plain, codeBlockBorder: plain, quote: plain,
  quoteBorder: plain, hr: plain, listBullet: plain, bold: plain, italic: plain, strikethrough: plain, underline: plain,
};
/** Scalar offset of a UTF-16 offset in `text`. */
const scalarAt = (text: string, unit: number) => [...text.slice(0, unit)].length;

/** Render through Pi's Markdown and collect the top-level tokens it hands the marks hook. */
function render(source: string, settings: MarkSettings, streaming: boolean, style = (kind: string) => (t: string) => `«${kind}:${t}»`) {
  const blocks: { token: unknown; open: boolean }[] = [];
  const theme: MarkdownTheme = {
    ...BASE,
    inlineMarks: (token, context) => {
      blocks.push({ token, open: context.open });
      return tokenMarks(token, settings, context.open, style);
    },
  };
  const transform = Object.assign((text: string) => text, { markContext: () => ({ surface: "assistant", streaming }) });
  const markdown = new Markdown(source, 0, 0, theme, undefined, { transform });
  const lines = markdown.render(200).map(line => line.trimEnd());
  return { blocks, lines, markdown };
}

describe("reading marks v1 shared examples", () => {
  for (const example of examples.cases) {
    test(example.id, () => {
      const settings = { cues: example.cues, phrases: effectivePhrases(example.phrases) };
      if (example.kind !== "markdown") {
        // Commands, logs and diffs never reach the Markdown projection: they are tool rows, not prose.
        expect(example.blocks).toEqual([]);
        expect(example.marks).toEqual([]);
        return;
      }
      const { blocks } = render(example.source, settings, "openBlock" in example);
      const texts: string[] = [], marks: [number, number, number, string][] = [];
      for (const { token, open } of blocks) {
        const projected = markToken(token, settings, open);
        projected.blocks.forEach((block, index) => {
          const text = blockText(block), at = texts.length;
          texts.push(text);
          for (const mark of projected.marks[index] ?? []) marks.push([at, scalarAt(text, mark.start), scalarAt(text, mark.end), mark.kind]);
        });
      }
      expect(texts).toEqual(example.blocks);
      expect(marks).toEqual(example.marks as [number, number, number, string][]);
    });
  }
  test("Unicode 17 simple folding matches and deduplicates (U+1FD3 folds to U+0390)", () => {
    expect(effectivePhrases(["\u1fd3", "\u0390"])).toEqual(["\u1fd3"]);
    const block = { segments: [{ text: "Greek: \u1fd3", token: {} }], cue: true };
    expect(markBlock(block, { cues: true, phrases: ["\u0390"] })).toEqual([{ start: 7, end: 8, kind: "personal" }]);
  });
  for (const list of examples.phraseLists) {
    test(`phrase list: ${list.id}`, () => expect(effectivePhrases(list.input)).toEqual(list.effective));
  }
});

describe("reading marks in Pi's Markdown", () => {
  const settings = { cues: true, phrases: ["review"] };
  test("styles the marked text in place and leaves the text, wrapping and copy unchanged", () => {
    const source = "**Warning:** review the `review` fence.\n\n```sh\necho review\n```";
    const { lines: marked, markdown } = render(source, settings, false);
    expect(marked[0]).toBe("«warning:Warning:» «personal:review» the review fence.");
    expect(marked.join("\n")).toContain("echo review");
    const bare = render(source, { cues: false, phrases: [] }, false);
    expect(marked.map(line => line.replace(/«[a-z-]+:|»/g, ""))).toEqual(bare.lines);
    // Selection/copy reads the source rows, not the marked ones.
    const selectable = markdown as unknown as { selectionRows(width: number, y: number): readonly { text: string }[] | undefined };
    expect(selectable.selectionRows(200, 0)?.[0]?.text).toBe("Warning: review the review fence.");
  });
  test("a streaming tail stays unmarked until the stream ends, and earlier blocks are not re-rendered", () => {
    let streaming = true;
    const seen: unknown[] = [];
    const theme: MarkdownTheme = { ...BASE, inlineMarks: (token, context) => { seen.push(token); return tokenMarks(token, settings, context.open, kind => (t: string) => `«${kind}:${t}»`); } };
    const transform = Object.assign((text: string) => text, { markContext: () => ({ streaming }) });
    const markdown = new Markdown("Decision: review.\n\nWarning: review", 0, 0, theme, undefined, { transform });
    expect(markdown.render(80).map(line => line.trimEnd())).toEqual(["«decision:Decision:» «personal:review».", "", "Warning: review"]);
    seen.length = 0;
    markdown.setText("Decision: review.\n\nWarning: review now");
    markdown.render(80);
    expect(seen.length).toBe(1);
    streaming = false;
    markdown.setText("Decision: review.\n\nWarning: review now");
    expect(markdown.render(80).at(-1)?.trimEnd()).toBe("«warning:Warning:» «personal:review» now");
  });
  test("an empty link still divides words and precedes no cue", () => {
    expect(render("re[](#)view. [](#)Warning: x", settings, false).lines[0]?.replace(/\x1b\]8;;[^\x1b]*\x1b\\/g, "")).toBe("review. Warning: x");
  });
  test("a mark inside a decoded reference paints the whole reference; autolink labels stay literal", () => {
    expect(render("x &NotEqualTilde; y", { cues: false, phrases: ["\u0338"] }, false).lines[0]).toBe("x «personal:&NotEqualTilde;» y");
    const autolink = render("<https://example.com/?q=&alpha;>review", settings, false).lines[0] ?? "";
    expect(autolink.replace(/\x1b\]8;;[^\x1b]*\x1b\\/g, "")).toBe("https://example.com/?q=&alpha;«personal:review»");
  });
  test("a settled paragraph before a fence still streaming in the same quote is marked", () => {
    const { lines } = render("> Decision: review.\n>\n> ```ts\n> const x =", settings, true);
    expect(lines[0]).toContain("«decision:Decision:» «personal:review».");
  });
});
