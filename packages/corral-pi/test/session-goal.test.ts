import { expect, test } from "bun:test";
import { codeHost } from "./support/code-host.ts";
import { within } from "./support/wait.ts";

// Production host, registry and Pi settlement path; only provider and engine I/O are faked.
test("an owner goal starts a second turn without user input and stops on repeated non-progress", async () => {
  const fixture = await codeHost("assistant");
  const { host, transport } = fixture;
  const second = Promise.withResolvers<void>();
  let turns = 0;
  const unsubscribe = host.session.subscribe(event => {
    if (event.type === "agent_settled" && ++turns === 2) second.resolve();
  });
  try {
    host.installRemoteParts();
    const goal = host.remoteRegistry.get("goal");
    if (!goal) throw new Error("assistant session has no /goal action");
    transport.script([{ text: "Still investigating." }, { text: "Still investigating." }]);
    await goal({ command: "Find where this regression started" });
    await within(second.promise, 5_000, "the goal continuation to settle");
    await host.drained();
    const status = await goal({ command: "" });
    const text = "text" in status ? String(status.text) : "";
    expect(text.toLowerCase()).toContain("paused");
    expect(text).toContain("Find where this regression started");
    expect(turns).toBe(2);
    expect(transport.prompts).toHaveLength(2);
    for (const prompt of transport.prompts) expect(prompt).toContain("Find where this regression started");
  } finally {
    unsubscribe();
    await fixture.close();
  }
}, 15_000);
