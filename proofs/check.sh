#!/bin/bash
# Checks the model of the approval rule. Nothing is installed: Java comes from
# Nix, and quint and its engines go to ~/.npm and ~/.quint.
# One checker runs at a time, and limit.py stops it above 4 GB of memory.
# usage: proofs/check.sh [--long] [WORD]
#   --long  also the second checker for all properties, 17 minutes more
#   WORD    only the runs with this word in the name
# Exit 0 when each run ends as the table says.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
QUINT="npx -y @informalsystems/quint@0.35.1"
WORKERS=4
MEGABYTES=4096  # for a checker with all its children; limit.py stops it above that
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
long= only=
for word in "$@"; do if [ "$word" = --long ]; then long=1; else only=$word; fi; done
if ! java -version > /dev/null 2>&1; then
  for path in $(nix build --no-link --print-out-paths nixpkgs#jdk); do [ -x "$path/bin/java" ] && PATH="$path/bin:$PATH"; done
fi

# quint gives TLC 8 GB. This java stands before the real one and gives 3.
REAL_JAVA=$(command -v java) || { echo "no java"; exit 2; }
mkdir "$WORK/bin"
cat > "$WORK/bin/java" <<JAVA
#!/bin/bash
args=()
for arg in "\$@"; do case "\$arg" in -Xmx*) ;; *) args+=("\$arg") ;; esac; done
exec "$REAL_JAVA" -Xmx3g "\${args[@]}"
JAVA
chmod +x "$WORK/bin/java"
PATH="$WORK/bin:$PATH"

$QUINT typecheck "$HERE/unbounded.qnt" || exit 2

ALL="page tree reportParent exactCommit newLine consumeFirst reviewId"
SAFE="onlyApproved onlyOnce noFalseApproval endedStaysEnded neverSilent"
WORLD="edit index otherCommit undo revoke removePhone damage timeout serviceStops error kill"
ANY="$WORLD filter hook merge mixUp halfLine"
bad=0

set_of() { local out= word; for word in $1; do out="$out${out:+, }\"$word\""; done; echo "Set($out)"; }

without() { local out= word; for word in $ALL; do [[ " $1 " == *" $word "* ]] || out="$out $word"; done; echo "$out"; }

# With APALACHE=1, run asks Apalache and stops after 18 steps, while TLC
# has no limit on steps. A whole review and commit without
# project checks are 18 steps.
# run EXPECTED NAME PROPERTIES FIXES REMOVED HAPPENS QUIET CHANGES FILES REVIEWS COMMANDS
run() {
  local expected=$1 name=$2 folder="$WORK/run" kind=--invariant found counts steps memory
  [[ "$name" == *"$only"* ]] || return 0
  rm -rf "$folder"; mkdir "$folder"; cp "$HERE/approval.qnt" "$folder/"; cd "$folder" || exit 2
  echo "{\"workers\": $WORKERS}" > tlc.json
  cat > main.qnt <<MODULE
module main {
  import approval(
    FIXES = $(set_of "$4"), REMOVED = $(set_of "$5"), HAPPENS = $(set_of "$6"), QUIET = $7, CHANGES = $8,
    FILES = $(set_of "$9"), REVIEWS = Set(${10}), COMMANDS = Set(${11})
  ).* from "./approval"
}
MODULE
  [ "$3" = commitFollows ] && kind=--temporal
  local engine="--backend tlc --tlc-config tlc.json"
  [ -n "${APALACHE:-}" ] && engine="--backend apalache --max-steps 18"
  JVM_ARGS=-Xmx3g "$HERE/limit.py" $MEGABYTES $QUINT verify main.qnt $engine $kind "$(tr ' ' , <<< "$3")" > out 2>&1
  if grep -q "^\[ok\]" out; then found=holds
  elif grep -q "^\[violation\]" out; then found=fails
  else found=broken; fi
  memory=$(sed -n 's/^limit.py: at most \(.*\) MB$/\1/p' out)
  counts=$(sed -nE 's/^[0-9,]+ states generated, ([0-9,]+) distinct states found, 0 states left.*/\1/p' out | tail -1)
  printf '%-6s %-52s %-6s %10s states %5s MB\n' "$([ $found = "$expected" ] && echo ok || echo WRONG)" "$name" "$found" "${counts:-?}" "${memory:-?}"
  [ $found = "$expected" ] || { bad=$((bad + 1)); tail -5 out; }
  if [ $found = fails ]; then
    steps=$(sed -nE 's/^State [0-9]+: <main_approval_([A-Za-z0-9_]+(\([^)]*\))?).*/\1/p' out | tr '\n' ' ')
    echo "         $steps"
  fi
  cd "$HERE" || exit 2
}

# prove EXPECTED NAME START STEPS PROPERTY WITHOUT, in unbounded.qnt with Apalache.
# WITHOUT is a fix that is taken out, or empty.
prove() {
  local expected=$1 name=$2 folder="$WORK/run" found memory
  [[ "$name" == *"$only"* ]] || return 0
  rm -rf "$folder"; mkdir "$folder"; cp "$HERE"/*.qnt "$folder/"; cd "$folder" || exit 2
  if [ -n "$6" ]; then
    sed "/FIXES = Set/{s/\"$6\", //;s/, \"$6\")/)/;}" "$HERE/unbounded.qnt" > unbounded.qnt
    cmp -s "$HERE/unbounded.qnt" unbounded.qnt && { echo "cannot take out $6"; exit 2; }
  fi
  JVM_ARGS=-Xmx3g "$HERE/limit.py" $MEGABYTES $QUINT verify unbounded.qnt --backend apalache \
    --init "$3" --step oneStep --max-steps "$4" --invariant "$5" > out 2>&1
  if grep -q "^\[ok\]" out; then found=holds
  elif grep -q "^\[violation\]" out; then found=fails
  else found=broken; fi
  memory=$(sed -n 's/^limit.py: at most \(.*\) MB$/\1/p' out)
  printf '%-6s %-52s %-6s %10s        %5s MB\n' "$([ $found = "$expected" ] && echo ok || echo WRONG)" "$name" "$found" "any" "${memory:-?}"
  [ $found = "$expected" ] || { bad=$((bad + 1)); tail -5 out; }
  cd "$HERE" || exit 2
}

echo "== The old code"
for property in onlyApproved endedStaysEnded neverSilent; do
  run fails "old code, anything happens: $property" $property "" "" "$ANY" false 2 "A B" 1 11
done
run fails "old code, anything happens: onlyOnce" onlyOnce "" "" "$ANY" false 1 "A" 1 11,12
run fails "old code, anything happens: noFalseApproval" noFalseApproval "" "" "$ANY" false 1 "A" 1,2 11
run holds "old code, under the assumption" "$SAFE" "" "" "$WORLD" true 1 "A B" 1,2 11,12
run holds "old code, under the assumption, more changes" "$SAFE" "" "" "$WORLD" true 3 "A B A+x" 1 11
run holds "old code, nothing fails: a commit follows" commitFollows "" "" "" false 0 "A" 1 11

echo "== The code with the fixes"
run holds "fixed, anything happens" "$SAFE" "$ALL" "" "$ANY" false 1 "A B" 1,2 11,12
run holds "fixed, anything happens, more changes" "$SAFE" "$ALL" "" "$ANY" false 3 "A B A+x" 1 11
run holds "fixed, nothing fails: a commit follows" commitFollows "$ALL" "" "" false 0 "A" 1 11
run holds "fixed, but with git commit: never silent" "onlyOnce noFalseApproval endedStaysEnded neverSilent" "$(without exactCommit)" "" "$ANY" false 1 "A B" 1,2 11,12

echo "== The code with the fixes, any number of steps: A and C"
prove holds "proof, the start" start 0 staysTrue ""
prove holds "proof, one step from any state" anyState 2 staysTrue ""
prove fails "proof, a commit is among the steps" anyState 2 nothingIsCommitted ""
for fix in page tree exactCommit reviewId; do prove fails "proof, without $fix" anyState 2 staysTrue $fix; done

echo "== Remove one fix from the fixed code"
run fails "gap 1, without page" onlyApproved "$(without page)" "" "edit" false 2 "A B" 1 11
run fails "gap 2, without tree, a new mode" onlyApproved "$(without tree)" "" "edit" false 1 "A A+x" 1 11
run fails "gap 3, without tree, content that comes back" onlyApproved "$(without tree)" "" "edit" false 2 "A B" 1 11
run fails "gap 4, without tree, a filter" onlyApproved "$(without tree)" "" "filter" false 0 "A B" 1 11
run fails "gap 5, without exactCommit, another commit" onlyApproved "$(without exactCommit)" "" "otherCommit" false 1 "A B" 1 11
run fails "gap 5, without reportParent too" neverSilent "$(without "exactCommit reportParent")" "" "otherCommit" false 1 "A B" 1 11
run fails "gap 6, without exactCommit, the index" onlyApproved "$(without exactCommit)" "" "index" false 1 "A B" 1 11
run fails "gap 7, without newLine" endedStaysEnded "$(without newLine)" "" "kill halfLine revoke" false 1 "A" 1 11
run fails "gaps 8 9 13, without consumeFirst, an undo" onlyOnce "$(without consumeFirst)" "" "kill error undo" false 1 "A" 1 11,12
run fails "gap 10, without consumeFirst, a revoke" endedStaysEnded "$(without consumeFirst)" "" "revoke" false 1 "A" 1 11
run fails "gap 12, without reviewId" noFalseApproval "$(without reviewId)" "" "mixUp" false 0 "A" 1,2 11
run fails "gap 14, without exactCommit, an open merge" onlyApproved "$(without exactCommit)" "" "merge" false 1 "A" 1 11
run fails "gap 15, without tree, the index" onlyApproved "$(without tree)" "" "index" false 1 "A B" 1 11
run fails "a hook that changes the index" onlyApproved "$(without exactCommit)" "" "hook" false 0 "A B" 1 11

echo "== Remove one guard of the old code"
run fails "R1 endOldApproval" endedStaysEnded "$ALL" "endOldApproval" "" false 0 "A" 1,2 11
run fails "R4 token" noFalseApproval "$ALL" "token" "serviceStops" false 0 "A" 1,2 11
run fails "R5 phoneAccess" noFalseApproval "$ALL" "phoneAccess" "removePhone" false 1 "A" 1 11
run fails "R6 firstWins" noFalseApproval "$ALL" "firstWins" "" false 0 "A" 1 11
run fails "R8 strictResult" noFalseApproval "$ALL" "strictResult" "damage" false 0 "A" 1 11
run holds "R9 compareAgain: C2 compares too" "$SAFE" "" "compareAgain" "$WORLD" true 2 "A B" 1 11
run fails "C2 mustBeApproved" onlyApproved "$ALL" "mustBeApproved" "" false 0 "A" 1 11
run fails "C2 fingerprint" onlyApproved "" "fingerprint" "edit" true 1 "A B" 1 11
run fails "C3 checkAgain, a new HEAD" onlyApproved "" "checkAgain" "otherCommit" true 1 "A B" 1 11
run fails "C3 checkAgain, a revoke" endedStaysEnded "" "checkAgain" "revoke" true 1 "A" 1 11
run holds "C4 with hashAgain, one change" onlyApproved "" "" "edit" false 1 "A B" 1 11
run fails "C4 hashAgain" onlyApproved "" "hashAgain" "edit" false 1 "A B" 1 11
run fails "C5 noExtraFile" onlyApproved "$ALL" "noExtraFile" "index" false 1 "A" 1 11
run fails "C7 compareCommit" neverSilent "$(without exactCommit)" "compareCommit" "index" false 1 "A B" 1 11
run fails "C8 consume" onlyOnce "" "consume" "undo" true 1 "A" 1 11,12

if [ -n "$long" ]; then
  echo "== The second checker"
  APALACHE=1 run holds "second engine, old code, under the assumption" "$SAFE" "" "" "$WORLD" true 1 "A B" 1 11
  APALACHE=1 run holds "second engine, fixed, anything happens" "$SAFE" "$ALL" "" "$ANY" false 1 "A B" 1 11
fi

echo; echo "$bad unexpected"
[ $bad = 0 ]
