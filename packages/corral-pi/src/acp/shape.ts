// Pi-shaped transcript bodies for ACP tool calls. Every shape is size-bounded so one
// journal line stays under the entry limit.
import type { AcpToolUpdate } from "./session.ts";

/** The latest known facts of one tool call, merged across its updates. */
export type AcpToolFacts = Omit<AcpToolUpdate, "kind" | "toolCallId" | "status">;
type Text = { type: "text"; text: string };
export interface AcpToolResultBody {
  content: Text[];
  details: Record<string, unknown>;
}

const CONTEXT = 3;
const PATCH_BYTES = 32 * 1024;
const TRUNCATED = "\\ patch truncated\n";
const encoded = (value: unknown) => Buffer.byteLength(JSON.stringify(value));

/** Cut to at most `max` UTF-8 bytes at a character boundary. */
export function cutBytes(text: string, max: number): string {
  if (Buffer.byteLength(text) <= max) return text;
  let out = "";
  let used = 0;
  for (const char of text) {
    const size = Buffer.byteLength(char);
    if (used + size > max) break;
    out += char;
    used += size;
  }
  return out;
}

/** Keep whole patch lines within `max` bytes, marking a cut. */
function capPatch(patch: string, max: number): string {
  if (Buffer.byteLength(patch) <= max) return patch;
  const head = cutBytes(patch, Math.max(0, max - TRUNCATED.length));
  const end = head.lastIndexOf("\n");
  return (end < 0 ? "" : head.slice(0, end + 1)) + TRUNCATED;
}

/** Lines with their newline, so a missing final newline is itself a difference. */
function lines(text: string): string[] {
  return text.match(/[^\n]*\n|[^\n]+$/g) ?? [];
}

/** One patch line; a line without its newline is marked as unified diffs do. */
const patchLine = (mark: string, line: string) =>
  line.endsWith("\n") ? `${mark}${line}` : `${mark}${line}\n\\ No newline at end of file\n`;

/** One-hunk unified patch of the changed region with three context lines; "" when equal. */
export function unifiedPatch(path: string, oldText: string, newText: string): string {
  const a = lines(oldText);
  const b = lines(newText);
  let prefix = 0;
  while (prefix < a.length && prefix < b.length && a[prefix] === b[prefix]) prefix++;
  let suffix = 0;
  while (suffix < a.length - prefix && suffix < b.length - prefix && a[a.length - 1 - suffix] === b[b.length - 1 - suffix]) suffix++;
  const removed = a.slice(prefix, a.length - suffix);
  const added = b.slice(prefix, b.length - suffix);
  if (!removed.length && !added.length) return "";
  const start = Math.max(0, prefix - CONTEXT);
  const after = Math.min(CONTEXT, suffix);
  const oldCount = a.length - suffix + after - start;
  const newCount = b.length - suffix + after - start;
  const head = (count: number) => `${count ? start + 1 : start},${count}`;
  const body = [
    ...a.slice(start, prefix).map(line => patchLine(" ", line)),
    ...removed.map(line => patchLine("-", line)),
    ...added.map(line => patchLine("+", line)),
    ...a.slice(a.length - suffix, a.length - suffix + after).map(line => patchLine(" ", line)),
  ];
  const patch = `--- a/${path}\n+++ b/${path}\n@@ -${head(oldCount)} +${head(newCount)} @@\n${body.join("")}`;
  return capPatch(patch, PATCH_BYTES);
}

/** The `arguments` of an ACP tool call entry, within `max` encoded bytes. */
export function toolArguments(facts: AcpToolFacts, kind: string, max = 48 * 1024): Record<string, unknown> {
  const { title, locations, rawInput } = facts;
  const args: Record<string, unknown> = {
    kind, ...(title ? { title } : {}), ...(locations?.length ? { locations } : {}),
    ...(rawInput !== undefined ? { input: rawInput } : {}),
  };
  if (encoded(args) > max) delete args.input;
  if (encoded(args) > max) delete args.locations;
  return args;
}

/** The content and details of an ACP tool result. */
export function toolResultBody(facts: AcpToolFacts, kind: string): AcpToolResultBody {
  const { title, locations, rawInput, rawOutput, content = [] } = facts;
  const texts = content.flatMap(item => item.text === undefined ? [] : [item.text]);
  const diffs = content.flatMap(item => {
    const diff = item.diff;
    if (!diff) return [];
    return [diff.omitted ? { path: diff.path, patch: "", omitted: true } :
      { path: diff.path, patch: unifiedPatch(diff.path, diff.oldText ?? "", diff.newText) }];
  });
  return {
    content: texts.length ? [{ type: "text", text: texts.join("\n") }] : [],
    details: {
      kind,
      ...(title ? { title } : {}),
      ...(locations?.length ? { locations } : {}),
      ...(rawInput !== undefined ? { input: rawInput } : {}),
      ...(rawOutput !== undefined ? { output: rawOutput } : {}),
      ...(diffs.length ? { diffs } : {}),
      ...(content.some(item => item.terminal) ? { terminal: true } : {}),
    },
  };
}

/** Drop the least useful parts of a result body until it fits `maxBytes` encoded. */
export function boundResult(body: AcpToolResultBody, maxBytes: number): AcpToolResultBody {
  const fits = () => encoded(body) <= maxBytes;
  if (fits()) return body;
  body = { content: [...body.content], details: { ...body.details } };
  const steps: (() => void)[] = [
    () => { delete body.details.output; },
    () => { delete body.details.input; },
    () => { body.content = body.content.map(part => ({ type: "text", text: cutBytes(part.text, 8 * 1024) })); },
    () => {
      const diffs = body.details.diffs;
      if (Array.isArray(diffs)) {
        body.details.diffs = diffs.map((diff: { patch: string }) => ({ ...diff, patch: capPatch(diff.patch, 4 * 1024) }));
      }
    },
    () => {
      const { kind, title } = body.details;
      body.details = { kind, ...(title ? { title } : {}), omitted: "too_large" };
    },
    () => { body.content = []; },
  ];
  for (const step of steps) {
    step();
    if (fits()) break;
  }
  return body;
}
