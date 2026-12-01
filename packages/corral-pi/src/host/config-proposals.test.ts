import { expect, test } from "bun:test";

import { reportedProposals } from "./config-proposals.ts";

const ID = "0123456789abcdef0123456789abcdef";

test("only a proposal command's reported status names a proposal", () => {
  expect(reportedProposals("corral-next config propose --file p.json", `${ID}: pending (awaiting owner review)\n  expires: x`))
    .toEqual([{ id: ID, state: "pending" }]);
  expect(reportedProposals("corral-next config status x --json", JSON.stringify({ id: ID, state: "saved" })))
    .toEqual([{ id: ID, state: "saved" }]);
  expect(reportedProposals(`"$CORRAL" --json config propose --file /tmp/scout.json`, JSON.stringify({ id: ID, state: "pending" })))
    .toEqual([{ id: ID, state: "pending" }]);
  expect(reportedProposals("corral-next --root /w config status x", `${ID}: saved`)).toEqual([{ id: ID, state: "saved" }]);
  expect(reportedProposals("git log", `${ID}: pending`)).toEqual([]);
  expect(reportedProposals("git log --grep='config status'", `${ID}: pending`)).toEqual([]);
  expect(reportedProposals("corral-next config status x", `${ID}: pendingish`)).toEqual([]);
  expect(reportedProposals("corral-next config propose --file p.json", `invalid: ${ID} is not a field`)).toEqual([]);
});
