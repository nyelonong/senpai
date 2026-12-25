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

ALL_FIXES="fixPage fixTree fixReportParent fixExactCommit fixNewLine fixConsumeFirst fixReviewId"
TODAY="$ALL_FIXES gateHook"
SAFE="onlyApproved onlyOnce noFalseApproval endedStaysEnded neverSilent"
WRONG="removePhone damage timeout serviceStops error kill"
WORLD="edit index otherCommit undo revoke"
ANY="$WORLD $WRONG filter mixUp halfLine"
bad=0

set_of() { local out= word; for word in $1; do out="$out${out:+, }\"$word\""; done; echo "Set($out)"; }

# run EXPECTED NAME PROPERTIES OFF HAPPENS QUIET CHANGES FILES REVIEWS COMMANDS
run() {
  local expected=$1 name=$2 folder="$WORK/run" kind=--invariant found counts steps
  [[ "$name" == *"$only"* ]] || return 0
  rm -rf "$folder"; mkdir "$folder"; cp "$HERE/approval.qnt" "$folder/"; cd "$folder" || exit 2
  echo "{\"workers\": $WORKERS}" > tlc.json
  cat > main.qnt <<MODULE
module main {
  import approval(
    OFF = $(set_of "$4"), HAPPENS = $(set_of "$5"), QUIET = $6, CHANGES = $7,
    FILES = $(set_of "$8"), REVIEWS = Set($9), COMMANDS = Set(${10})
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
  run fails "today, anything happens: $property" $property "$TODAY" "$ANY" false 2 "A B" 1 11
done
run fails "today, anything happens: onlyOnce" onlyOnce "$TODAY" "$ANY" false 1 "A" 1 11,12
run fails "today, anything happens: noFalseApproval" noFalseApproval "$TODAY" "$ANY" false 1 "A" 1,2 11
run holds "today, under the assumption" "$SAFE" "$TODAY" "$WORLD $WRONG" true 1 "A B" 1,2 11,12
run holds "today, under the assumption, more changes" "$SAFE" "$TODAY" "$WORLD $WRONG" true 3 "A B A+x" 1 11
run holds "today, nothing fails: a commit follows" commitFollows "$TODAY" "" false 0 "A" 1 11

echo "== The code with the fixes"
run holds "fixed, anything happens" "$SAFE" "" "$ANY" false 1 "A B" 1,2 11,12
run holds "fixed, anything happens, more changes" "$SAFE" "" "$ANY" false 3 "A B A+x" 1 11
run holds "fixed, nothing fails: a commit follows" commitFollows "" "" false 0 "A" 1 11
run holds "fixed, with git commit: never silent" "onlyOnce noFalseApproval endedStaysEnded neverSilent" "fixExactCommit" "$ANY" false 2 "A B A+x" 1 11

echo "== Remove one fix from the fixed code"
run fails "gap 1, without fixPage" onlyApproved "fixPage" "edit" false 2 "A B" 1 11
run fails "gap 2, without fixTree, a new mode" onlyApproved "fixTree" "edit" false 1 "A A+x" 1 11
run fails "gap 3, without fixTree, content that comes back" onlyApproved "fixTree" "edit" false 2 "A B" 1 11
run fails "gap 4, without fixTree, a filter" onlyApproved "fixTree" "filter" false 0 "A B" 1 11
run fails "gap 5, without fixExactCommit" onlyApproved "fixExactCommit" "otherCommit" false 1 "A B" 1 11
run fails "gap 5, without fixReportParent too" neverSilent "fixExactCommit fixReportParent" "otherCommit" false 1 "A B" 1 11
run fails "gap 6, without fixExactCommit and gateHook (C6)" onlyApproved "fixExactCommit gateHook" "index" false 1 "A B" 1 11
run holds "gap 6, without fixExactCommit, with the hook" onlyApproved "fixExactCommit" "index" false 2 "A B" 1 11
run fails "gap 7, without fixNewLine" endedStaysEnded "fixNewLine" "kill halfLine revoke" false 1 "A" 1 11
run fails "gap 8, without fixConsumeFirst, a kill" onlyOnce "fixConsumeFirst" "kill killInWindow undo" true 1 "A" 1 11,12
run fails "gap 9, without fixConsumeFirst, two commands" onlyOnce "fixConsumeFirst" "undo" false 1 "A" 1 11,12
run fails "gap 10, without fixConsumeFirst, a revoke" endedStaysEnded "fixConsumeFirst" "revoke" false 1 "A" 1 11
run fails "gap 12, without fixReviewId" noFalseApproval "fixReviewId" "mixUp" false 0 "A" 1,2 11

echo "== Remove one guard that exists today"
run fails "R1 endOldApproval" endedStaysEnded "endOldApproval" "" false 0 "A" 1,2 11
run fails "R4 token" noFalseApproval "token" "serviceStops" false 0 "A" 1,2 11
run fails "R5 phoneAccess" noFalseApproval "phoneAccess" "removePhone" false 1 "A" 1 11
run fails "R6 firstWins" noFalseApproval "firstWins" "" false 0 "A" 1 11
run fails "R8 strictResult" noFalseApproval "strictResult" "damage" false 0 "A" 1 11
run holds "R9 compareAgain: C2 compares too" "$SAFE" "$TODAY compareAgain" "$WORLD $WRONG" true 2 "A B" 1 11
run fails "C2 mustBeApproved" onlyApproved "mustBeApproved" "" false 0 "A" 1 11
run fails "C2 fingerprint" onlyApproved "$TODAY fingerprint" "edit" true 1 "A B" 1 11
run fails "C3 checkAgain, a new HEAD" onlyApproved "$TODAY checkAgain" "otherCommit" true 1 "A B" 1 11
run fails "C3 checkAgain, a revoke" endedStaysEnded "$TODAY checkAgain" "revoke" true 1 "A" 1 11
run holds "C4 with hashAgain, one change" onlyApproved "$TODAY" "edit" false 1 "A B" 1 11
run fails "C4 hashAgain" onlyApproved "$TODAY hashAgain" "edit" false 1 "A B" 1 11
run fails "C5 noExtraFile" onlyApproved "noExtraFile" "index" false 1 "A" 1 11
run fails "C7 compareCommit" neverSilent "$TODAY compareCommit" "index" false 1 "A B" 1 11
run fails "C8 consume" onlyOnce "$TODAY consume" "undo" true 1 "A" 1 11,12

if [ -n "$long" ]; then
  echo "== Long runs"
  run holds "today, under the assumption, long" "$SAFE" "$TODAY" "$WORLD $WRONG" true 2 "A B" 1,2 11,12
  run holds "fixed, anything happens, long" "$SAFE" "" "$ANY" false 2 "A B" 1,2 11,12
fi

echo; echo "$bad unexpected"
[ $bad = 0 ]
