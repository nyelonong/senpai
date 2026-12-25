#!/bin/bash
# Proves the harnesses behind `cfg(kani)` in src/ about the real Rust code.
# usage: proofs/kani.sh [WORD]    only the harnesses with this word in the path
# Exit 0 when each harness holds and each case that it must reach is reached.
set -u
cd "$(dirname "$0")/.." || exit 2
MEGABYTES=4096
SECONDS_EACH=300
LONGEST_TEXT=15  # one more than the longest text that a harness compares; too small a number fails the proof
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-3}"
LOG=$(mktemp)
trap 'rm -f "$LOG"' EXIT
failed=0 count=0

for harness in $(python3 - "${1:-}" <<'PY'
import pathlib, re, sys
for path in sorted(pathlib.Path("src").glob("*.rs")):
    for name in re.findall(r"#\[kani::proof\][^{]*?\bfn (\w+)", path.read_text()):
        harness = f"{path.stem}::proofs::{name}"
        if sys.argv[1] in harness:
            print(harness)
PY
); do
  count=$((count + 1))
  start=$SECONDS
  python3 proofs/limit.py $MEGABYTES cargo kani -Z unstable-options -Z stubbing --harness-timeout ${SECONDS_EACH}s \
    --exact --harness "$harness" --cbmc-args --unwindset memcmp.0:$LONGEST_TEXT > "$LOG" 2>&1
  code=$?
  # Kani calls a proof successful when a case that it must reach is never reached.
  missed=$(grep -cE 'Status: (UNSATISFIABLE|UNREACHABLE)$' <(grep -A1 '\.cover\.' "$LOG"))
  if [ $code = 0 ] && [ "$missed" = 0 ] && grep -q '^VERIFICATION:- SUCCESSFUL' "$LOG"; then
    word=holds
  else
    word=FAILS failed=1
  fi
  printf '%-7s %-68s %4ss  %s\n' "$word" "$harness" $((SECONDS - start)) "$(sed -n 's/^limit.py: //p' "$LOG" | tail -1)"
  if [ "$word" = FAILS ]; then
    grep -E '^error|^Failed Checks|timed out' "$LOG" | sort -u | head -20
    [ "$missed" = 0 ] || echo "cases that must be reached and are not: $missed"
  fi
done
[ $count -gt 0 ] || { echo "no harness with this name"; exit 2; }
exit $failed
