#!/bin/bash
# Checks the model of the approval rule. Nothing is installed: Java comes from
# Nix, and quint and its engines go to ~/.npm and ~/.quint.
# usage: proofs/check.sh [--long] [WORD]
#   --long  also the runs that take longer than 5 minutes
#   WORD    only the runs with this word in the name
# Exit 0 when each run ends as the table says.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
QUINT="npx -y @informalsystems/quint@0.35.1"
WORKERS=4
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
long= only=
for word in "$@"; do if [ "$word" = --long ]; then long=1; else only=$word; fi; done
if ! java -version > /dev/null 2>&1; then
  for path in $(nix build --no-link --print-out-paths nixpkgs#jdk); do [ -x "$path/bin/java" ] && PATH="$path/bin:$PATH"; done
fi

$QUINT typecheck "$HERE/approval.qnt" || exit 2

ALL="page tree reportParent exactCommit newLine consumeFirst reviewId"
SAFE="onlyApproved onlyOnce noFalseApproval endedStaysEnded neverSilent"
WORLD="edit index otherCommit undo revoke removePhone damage timeout serviceStops error kill"
ANY="$WORLD filter hook merge mixUp halfLine"
bad=0

set_of() { local out= word; for word in $1; do out="$out${out:+, }\"$word\""; done; echo "Set($out)"; }

without() { local out= word; for word in $ALL; do [[ " $1 " == *" $word "* ]] || out="$out $word"; done; echo "$out"; }

# run EXPECTED NAME PROPERTIES FIXES REMOVED GATE HAPPENS QUIET CHANGES FILES REVIEWS COMMANDS
run() {
  local expected=$1 name=$2 folder="$WORK/run" kind=--invariant found counts steps
  [[ "$name" == *"$only"* ]] || return 0
  rm -rf "$folder"; mkdir "$folder"; cp "$HERE/approval.qnt" "$folder/"; cd "$folder" || exit 2
  echo "{\"workers\": $WORKERS}" > tlc.json
  cat > main.qnt <<MODULE
module main {
  import approval(
    FIXES = $(set_of "$4"), REMOVED = $(set_of "$5"), GATE = $6, HAPPENS = $(set_of "$7"), QUIET = $8, CHANGES = $9,
    FILES = $(set_of "${10}"), REVIEWS = Set(${11}), COMMANDS = Set(${12})
  ).* from "./approval"
}
MODULE
  [ "$3" = commitFollows ] && kind=--temporal
  $QUINT verify main.qnt --backend tlc --tlc-config tlc.json $kind "$(tr ' ' , <<< "$3")" > out 2>&1
  if grep -q "^\[ok\]" out; then found=holds
  elif grep -q "^\[violation\]" out; then found=fails
  else found=broken; fi
  counts=$(sed -nE 's/^[0-9,]+ states generated, ([0-9,]+) distinct states found, 0 states left.*/\1/p' out | tail -1)
  printf '%-6s %-52s %-6s %12s states\n' "$([ $found = "$expected" ] && echo ok || echo WRONG)" "$name" "$found" "${counts:-?}"
  [ $found = "$expected" ] || { bad=$((bad + 1)); tail -5 out; }
  if [ $found = fails ]; then
    steps=$(sed -nE 's/^State [0-9]+: <main_approval_([A-Za-z0-9_]+(\([^)]*\))?).*/\1/p' out | tr '\n' ' ')
    echo "         $steps"
  fi
  cd "$HERE" || exit 2
}

echo "== The code of today"
for property in onlyApproved endedStaysEnded neverSilent; do
  run fails "today, anything happens: $property" $property "" "" false "$ANY" false 2 "A B" 1 11
done
run fails "today, anything happens: onlyOnce" onlyOnce "" "" false "$ANY" false 1 "A" 1 11,12
run fails "today, anything happens: noFalseApproval" noFalseApproval "" "" false "$ANY" false 1 "A" 1,2 11
run holds "today, under the assumption" "$SAFE" "" "" false "$WORLD" true 1 "A B" 1,2 11,12
run holds "today, under the assumption, more changes" "$SAFE" "" "" false "$WORLD" true 3 "A B A+x" 1 11
run holds "today, nothing fails: a commit follows" commitFollows "" "" false "" false 0 "A" 1 11

echo "== The code with the fixes"
run holds "fixed, anything happens" "$SAFE" "$ALL" "" false "$ANY" false 1 "A B" 1,2 11,12
run holds "fixed, anything happens, more changes" "$SAFE" "$ALL" "" false "$ANY" false 3 "A B A+x" 1 11
run holds "fixed, nothing fails: a commit follows" commitFollows "$ALL" "" false "" false 0 "A" 1 11
run holds "fixed, but with git commit: never silent" "onlyOnce noFalseApproval endedStaysEnded neverSilent" "$(without exactCommit)" "" true "$ANY" false 2 "A B" 1 11

echo "== Remove one fix from the fixed code"
run fails "gap 1, without page" onlyApproved "$(without page)" "" false "edit" false 2 "A B" 1 11
run fails "gap 2, without tree, a new mode" onlyApproved "$(without tree)" "" false "edit" false 1 "A A+x" 1 11
run fails "gap 3, without tree, content that comes back" onlyApproved "$(without tree)" "" false "edit" false 2 "A B" 1 11
run fails "gap 4, without tree, a filter" onlyApproved "$(without tree)" "" false "filter" false 0 "A B" 1 11
run fails "gap 5, without exactCommit, another commit" onlyApproved "$(without exactCommit)" "" false "otherCommit" false 1 "A B" 1 11
run fails "gap 5, without reportParent too" neverSilent "$(without "exactCommit reportParent")" "" false "otherCommit" false 1 "A B" 1 11
run fails "gap 6, without exactCommit, the index" onlyApproved "$(without exactCommit)" "" false "index" false 1 "A B" 1 11
run fails "gap 6, the same with the gate" onlyApproved "$(without exactCommit)" "" true "index" false 1 "A B" 1 11
run fails "gap 7, without newLine" endedStaysEnded "$(without newLine)" "" false "kill halfLine revoke" false 1 "A" 1 11
run fails "gaps 8 9 13, without consumeFirst, an undo" onlyOnce "$(without consumeFirst)" "" false "kill error undo" false 1 "A" 1 11,12
run fails "gap 10, without consumeFirst, a revoke" endedStaysEnded "$(without consumeFirst)" "" false "revoke" false 1 "A" 1 11
run fails "gap 12, without reviewId" noFalseApproval "$(without reviewId)" "" false "mixUp" false 0 "A" 1,2 11
run fails "gap 14, without exactCommit, an open merge" onlyApproved "$(without exactCommit)" "" true "merge" false 1 "A" 1 11
run fails "a hook that changes the index" onlyApproved "$(without exactCommit)" "" true "hook" false 0 "A B" 1 11

echo "== Remove one guard that exists today"
run fails "R1 endOldApproval" endedStaysEnded "$ALL" "endOldApproval" false "" false 0 "A" 1,2 11
run fails "R4 token" noFalseApproval "$ALL" "token" false "serviceStops" false 0 "A" 1,2 11
run fails "R5 phoneAccess" noFalseApproval "$ALL" "phoneAccess" false "removePhone" false 1 "A" 1 11
run fails "R6 firstWins" noFalseApproval "$ALL" "firstWins" false "" false 0 "A" 1 11
run fails "R8 strictResult" noFalseApproval "$ALL" "strictResult" false "damage" false 0 "A" 1 11
run holds "R9 compareAgain: C2 compares too" "$SAFE" "" "compareAgain" false "$WORLD" true 2 "A B" 1 11
run fails "C2 mustBeApproved" onlyApproved "$ALL" "mustBeApproved" false "" false 0 "A" 1 11
run fails "C2 fingerprint" onlyApproved "" "fingerprint" false "edit" true 1 "A B" 1 11
run fails "C3 checkAgain, a new HEAD" onlyApproved "" "checkAgain" false "otherCommit" true 1 "A B" 1 11
run fails "C3 checkAgain, a revoke" endedStaysEnded "" "checkAgain" false "revoke" true 1 "A" 1 11
run holds "C4 with hashAgain, one change" onlyApproved "" "" false "edit" false 1 "A B" 1 11
run fails "C4 hashAgain" onlyApproved "" "hashAgain" false "edit" false 1 "A B" 1 11
run fails "C5 noExtraFile" onlyApproved "$ALL" "noExtraFile" false "index" false 1 "A" 1 11
run holds "C6 with the gate, index before the hook only" neverSilent "" "" true "index" false 1 "A B" 1 11
run fails "C7 compareCommit" neverSilent "" "compareCommit" false "index" false 1 "A B" 1 11
run fails "C8 consume" onlyOnce "" "consume" false "undo" true 1 "A" 1 11,12

if [ -n "$long" ]; then
  echo "== Long runs"
  run holds "today, under the assumption, long" "$SAFE" "" "" false "$WORLD" true 2 "A B" 1,2 11,12
  run holds "fixed, anything happens, long" "$SAFE" "$ALL" "" false "$ANY" false 2 "A B" 1,2 11,12
fi

echo; echo "$bad unexpected"
[ $bad = 0 ]
