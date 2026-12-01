// The assistant works with file and shell tools, can attach artifacts, and keeps a host-local request todo.
import { closeSync, openSync, readSync } from "node:fs";
import { assetPath, assetRoot, readAsset, renderContract } from "../common/assets.ts";
import { requestContract, sessionTodoTool } from "../common/todo.ts";
import { artifactTool } from "../common/tools.ts";
import { askUserContract } from "../common/ask-user.ts";
import { childProfilesContract, delegationFacts } from "../common/delegation.ts";
import { calibrationReader } from "../common/family.ts";
import { planPrompts } from "../common/plan-mode.ts";
import type { RoleModule, UpstreamTool } from "../types.ts";
import { assistantShellRefusal } from "./guard.ts";
export const CONTRACT_ASSET = "assets/assistant-contract.md";
const SKILL_ASSET = "src/roles/assistant/skills/corral-config/SKILL.md";
export const UPSTREAM: readonly UpstreamTool[] = ["read", "edit", "write", "grep", "find", "ls", "bash"];

export function assistantRole(root: string): RoleModule {
  return {
    role: "assistant",
    upstreamTools: UPSTREAM,
    tools: (context) => context.todo === true ? [artifactTool, sessionTodoTool] : [artifactTool],
    contract: (context) => {
      let contract = `${renderContract(readAsset(root, CONTRACT_ASSET), context.identity)}\n\n`
        + requestContract(root, context.todo) + "\n\n" + askUserContract(context);
      const children = context.childDelegation;
      if (children?.allowedKinds.length) contract = [contract, "", ...childProfilesContract(children, children.allowedKinds),
        "", ...delegationFacts(children, children.allowedKinds)].join("\n");
      if (!context.promptFile) return contract;
      // A task brief is read-only context, not a worker prompt. Bound its system-prompt size.
      const fd = openSync(context.promptFile, "r");
      try {
        const bytes = Buffer.alloc(24 * 1024 + 1);
        const n = readSync(fd, bytes);
        if (n > 24 * 1024) throw new Error("task brief exceeds 24 KiB");
        return `${contract}\n\n${bytes.subarray(0, n).toString("utf8")}`;
      } finally {
        closeSync(fd);
      }
    },
    extend(pi) {
      const skill = assetPath(root, SKILL_ASSET);
      pi.on("resources_discover", () => ({ skillPaths: [skill] }));
    },
    calibration: calibrationReader(root, "assistant"),
    shellRefusal: assistantShellRefusal,
    planMode: planPrompts(root),
  };
}

export default assistantRole(assetRoot(import.meta.url));
