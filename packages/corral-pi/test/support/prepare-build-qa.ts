// Stage the production CLI and shipped roles, overlaying only the offline provider.
import { appendFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { delegatingProfile } from "./fake-engine.ts";
import { buildFixtureInstall } from "./fixture-install.ts";

const work = process.argv[2];
if (!work) throw new Error("private Build QA directory required");
const { dir } = buildFixtureInstall({ parent: work, omit: ["role"] });
// Delegation is opt-in: pass a resolved profile through the real --profile-file flag.
writeFileSync(join(work, "profile.json"), JSON.stringify(delegatingProfile()), { mode: 0o600 });
// The provider alone knows about the scenario. In particular, the child role,
// delegation tool, ownership tracking and every screen are shipped code.
appendFileSync(join(dir, "src/auth/index.ts"), `
{
  const fs = await import("node:fs");
  const root = ${JSON.stringify(work)};
  const steps = JSON.parse(fs.readFileSync(root + "/steps.json", "utf8"));
  fixtureTransport().script(steps.map(({ hold, ...step }) => ({ ...step,
    ...(hold ? { afterFirstChunk: () => new Promise(resolve => {
      const gate = root + "/release-children";
      const release = () => {
        if (!fs.existsSync(gate)) return;
        watch.close();
        resolve();
      };
      const watch = fs.watch(root, release);
      fs.appendFileSync(root + "/held.log", hold + "\\n");
      release();
    }) } : {}),
  })));
}
`);
process.stdout.write(dir + "\n");
