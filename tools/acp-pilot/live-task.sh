#!/usr/bin/env bash
# Opt-in integration smoke; runs a real, already-authenticated agent and may incur cost.
set -euo pipefail
case "${1:-}" in
  agy) agent=(agy acp --sandbox);;
  opencode) agent=(opencode acp);;
  *) echo 'usage: bash live-task.sh agy|opencode' >&2; exit 2;;
esac
pilot=$(cd -- "$(dirname -- "$0")" && pwd)
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
unset CORRAL_NEXT_ROOT CORRAL_TASK CORRAL_RUN CORRAL_ACTOR
export PYTHONDONTWRITEBYTECODE=1
project="$root/project"
mkdir -p "$project/.agents/skills/corral"
cp "$pilot/../../skills/external/corral/SKILL.md" "$project/.agents/skills/corral/"
printf '%s\n' 'def unique(items):' '    return sorted(set(items))' > "$project/dedupe.py"
# Assertions live in this driver, not in files the agent is asked to edit.
check() {
  (cd "$project" && python3 - <<'PY'
from dedupe import unique
assert unique(['z', 'a', 'z', 'b']) == ['z', 'a', 'b']
assert unique([2, 1, 2]) == [2, 1]
assert unique([]) == []
PY
  )
}
if check 2>/dev/null; then echo 'fixture unexpectedly green' >&2; exit 1; fi
corral-next --root "$root" init --first-id 1 >/dev/null
printf '%s\n' 'Fix dedupe.unique in dedupe.py: remove repeated hashable values while preserving first occurrence order. Return a list. Do not change any other file. Do not submit the task.' > "$root/body.md"
corral-next --root "$root" new 'Fix dedupe ordering' --body-file "$root/body.md" >/dev/null
python3 "$pilot/client.py" --cwd "$project" --timeout 150 --no-text \
  --prompt "Use the Corral skill and CLI to read T-001 in workspace $root. I authorize fixing the bug described in that task in the current project only. Do not modify the board. Stop when the file is fixed." -- "${agent[@]}"
check
printf 'PASS: %s repaired the on-disk fixture; all three independent assertions passed.\n' "$1"
