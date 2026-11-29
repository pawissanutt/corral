#!/usr/bin/env bash
# Opt-in integration smoke; runs a real, already-authenticated agent and may incur cost.
set -euo pipefail
usage() { echo 'usage: bash live-task.sh agy|opencode [--mode ID]' >&2; }
case "${1:-}" in
  agy) agent=(agy acp --sandbox);;
  opencode) agent=(opencode acp);;
  -h|--help) usage; exit 0;;
  *) usage; exit 2;;
esac
harness=$1
shift
mode=''
if (( $# != 0 )); then
  if (( $# != 2 )) || [[ $1 != --mode || -z $2 ]]; then usage; exit 2; fi
  mode=$2
fi
pilot=$(cd -- "$(dirname -- "$0")" && pwd -P)
# Do not inherit a bound task, app/daemon address, or Corral harness pointer.
unset CORRAL "${!CORRAL_@}"
root=$(mktemp -d)
root=$(cd -- "$root" && pwd -P)
trap 'rm -rf -- "$root"' EXIT
project="$root/project"
board="$root/board"
mkdir -p "$project/.agents/skills/corral" "$board"
cp "$pilot/../../skills/external/corral/SKILL.md" "$project/.agents/skills/corral/"
marker=$(python3 -I -c 'import uuid; print("ACP-LIVE-" + uuid.uuid4().hex)')
printf '%s\n' 'def unique(items):' '    return sorted(set(items))' > "$project/dedupe.py"

# Checks live entirely in the driver, and run in independent processes against the on-disk code.
check() {
  (cd "$project" && python3 -IB - "$1" "$marker" <<'PY'
from pathlib import Path
import runpy
import sys

case, marker = sys.argv[1:]
if case == 'marker':
    assert ('# ' + marker).encode('ascii') in Path('dedupe.py').read_bytes().splitlines()
else:
    unique = runpy.run_path('dedupe.py')['unique']
    if case == 'strings':
        assert unique(['z', 'a', 'z', 'b']) == ['z', 'a', 'b']
    elif case == 'integers':
        assert unique([2, 1, 2]) == [2, 1]
    else:
        assert case == 'empty' and unique([]) == []
PY
  ) >/dev/null 2>&1
}
if check strings; then echo 'FAIL: broken fixture unexpectedly passed the ordering check' >&2; exit 1; fi
corral-next --root "$board" init --first-id 1 >/dev/null
printf '%s\n' 'Fix dedupe.unique in dedupe.py: remove repeated hashable values while preserving first occurrence order. Return a list.' \
  "Add the exact standalone Python comment # $marker to dedupe.py to record this fixture nonce." \
  'Do not change any other file. Do not submit the task.' > "$root/body.md"
corral-next --root "$board" new 'Fix dedupe ordering' --body-file "$root/body.md" >/dev/null
client=(python3 -IB "$pilot/client.py" --cwd "$project" --timeout 150 --no-text)
if [[ -n $mode ]]; then
  client+=("--mode=$mode")
else
  echo 'Diagnostic: native mode unchanged; permission requests are denied and the repair may fail.'
fi
summary=$("${client[@]}" \
  --prompt "Use the Corral skill and CLI to read T-001 in workspace $board. I authorize fixing the bug described in that task in the current project only. Do not modify the board. Stop when the file is fixed." -- "${agent[@]}")
printf '%s\n' "$summary"
if ! python3 -I -c 'import json, sys; sys.exit(json.load(sys.stdin).get("stopReason") != "end_turn")' <<< "$summary"; then
  echo 'FAIL: expected a normally completed ACP turn' >&2
  exit 1
fi
for case_name in strings integers empty marker; do
  if ! check "$case_name"; then
    printf 'FAIL: on-disk %s check failed\n' "$case_name" >&2
    exit 1
  fi
done
printf 'PASS: %s repaired the fixture; three independent assertions and the fresh task marker passed.\n' "$harness"
