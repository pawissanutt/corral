import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { explicitSkillPaths, readSkillPolicy } from "./skill-policy.ts";

test("skill policy rejects malformed values and broad home roots without quoting the settings", () => {
  const home = join(tmpdir(), "corral-pi-home");
  expect(readSkillPolicy(undefined, home)).toEqual({ disabled: new Set(), userDirs: [], projectSkills: false });
  for (const [raw, error] of [
    ["secret", "skills must be a table"],
    [{ disabled: [false] }, "skills.disabled must be an array"],
    [{ user_dirs: [true] }, "skills.user_dirs must be an array"],
    [{ user_dirs: ["relative"] }, "must be absolute or start with ~/"],
    [{ user_dirs: ["~/"] }, "cannot include home"],
    [{ user_dirs: ["/"] }, "cannot include home"],
  ] as const) expect(() => readSkillPolicy(raw, home)).toThrow(error);
});

test("explicit user discovery skips symlinks and stops descending at a skill root", () => {
  const root = mkdtempSync(join(tmpdir(), "corral-pi-skill-paths-"));
  const inside = join(root, "inside");
  const external = join(root, "external");
  try {
    mkdirSync(join(inside, "group", "nested"), { recursive: true });
    mkdirSync(external);
    for (const path of [join(inside, "direct.md"), join(inside, "group/SKILL.md"),
      join(inside, "group/nested/SKILL.md"), join(external, "SKILL.md")]) writeFileSync(path, "");
    symlinkSync(external, join(inside, "external-link"));
    symlinkSync(join(external, "SKILL.md"), join(inside, "external.md"));
    expect(explicitSkillPaths([inside])).toEqual([join(inside, "direct.md"), join(inside, "group/SKILL.md")]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
