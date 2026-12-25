#!/bin/bash
# Shows on a real senpai if one of the 15 gaps of the old code (6e77fad) is open.
# usage: proofs/gaps.sh path/to/senpai
# Exit 1 while at least one gap is open, 0 when all are closed.
set -u
SENPAI=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
REAL_GIT=$(command -v git)
PYTHON=$(command -v python3)
ROOT=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$ROOT"' EXIT
for name in $(compgen -e); do
  case "$name" in XDG_* | SENPAI_* | TASK_REVIEW_* | HTML_REVIEW_* | REX_* | TERN_* | GIT_* | RDG_*) unset "$name" ;; esac
done
export HOME="$ROOT/home" SENPAI_HOME="$ROOT/s" SENPAI_INBOX=0 SENPAI_CONFIG=/dev/null
export HTML_REVIEW_NO_BROWSER=1 SENPAI_TERMINAL_BROWSER=none SENPAI_TAILSCALE=none TASK_REVIEW_TIMEOUT=60
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null GIT_TERMINAL_PROMPT=0
export GIT_AUTHOR_NAME=Shop GIT_AUTHOR_EMAIL=shop@example.com GIT_COMMITTER_NAME=Shop GIT_COMMITTER_EMAIL=shop@example.com
export REAL_GIT SENPAI ROOT
mkdir -p "$HOME" "$ROOT/bin"

# This git stands for another program that writes at an exact moment. It runs
# $ROOT/before once before the first `git $WHEN` of senpai on the real index, and $ROOT/after once
# after it. senpai has a private index too, which it uses to see what a commit would hold.
cat > "$ROOT/bin/git" <<'WRAPPER'
#!/bin/bash
sub=${3:-}
# senpai gives its hooks to `git commit` by the environment, and another program does not have them.
other() { env -u GIT_CONFIG_COUNT -u SENPAI_COMMIT_PLAN WHEN= PATH="${PATH#*:}" bash "$1" >> "$ROOT/log" 2>&1; }
if [ -n "${WHEN:-}" ] && [ ! -e "$ROOT/fired" ]; then
  case "$WHEN" in
    page) ps -o args= -p $PPID | grep -q html-review && hit=1 ;;
    commit) [ "$sub" = commit ] || [ "$sub" = update-ref ] && hit=1 ;; # update-ref: the fix may not use git commit
    *) [ "$sub" = "$WHEN" ] && [ -z "${GIT_INDEX_FILE:-}" ] && hit=1 ;;
  esac
fi
if [ -n "${hit:-}" ]; then
  : > "$ROOT/fired"
  [ -e "$ROOT/before" ] && other "$ROOT/before"
fi
"$REAL_GIT" "$@"; code=$?
[ -n "${hit:-}" ] && [ -e "$ROOT/after" ] && other "$ROOT/after"
[ -n "${hit:-}" ] && [ -n "${FAIL:-}" ] && exit 1
exit $code
WRAPPER
chmod +x "$ROOT/bin/git"
export PATH="$ROOT/bin:$PATH"

git_() { "$REAL_GIT" -C "$SHOP" "$@"; }
gaps=0
report() { # name, 1 when the gap shows, evidence
  if [ "$2" = 1 ]; then gaps=$((gaps + 1)); echo "GAP     $1"; else echo "closed  $1"; fi
  echo "        $3"
}

new_shop() {
  export SHOP="$ROOT/shop"
  rm -rf "$SHOP" "$ROOT/fired" "$ROOT/before" "$ROOT/after" "$ROOT/url"
  mkdir "$SHOP" && git_ init -q && echo 'price 1' > "$SHOP/price" && git_ add price && git_ commit -qm start
  echo 'price 2' > "$SHOP/price"
}

# Opens a review, runs $1 while the page is open, then sends the decision $2.
review() {
  "$SENPAI" review --repo "$SHOP" --criterion price --recovery-dir "$ROOT/r$RANDOM$RANDOM" > "$ROOT/out" 2> "$ROOT/err" &
  local client=$! url=
  while [ -z "$url" ] && kill -0 $client 2>/dev/null; do url=$(sed -n 's/.*review page //p' "$ROOT/err"); sleep 0.05; done
  shown=$(curl -s "${url}api/review")
  eval "${1:-:}"
  curl -s -o /dev/null -X POST -H 'Content-Type: application/json' -d "{\"decision\":\"${2:-approve}\",\"annotations\":[]}" "${url}api/decision"
  wait $client
}
commit() { "$SENPAI" commit --repo "$SHOP" --message change > "$ROOT/out" 2> "$ROOT/err"; }
ledger() { echo "$SHOP/.git/task-review-approval.jsonl"; }

new_shop
echo 'echo "price 9" > "$SHOP/price"' > "$ROOT/before"
WHEN=page review 'echo "price 2" > "$SHOP/price"'
code=$?; commit; done_=$?
[ $code$done_ = 00 ] && [[ "$shown" == *"price 9"* ]] && [ "$(git_ show HEAD:price)" = "price 2" ] && hit=1 || hit=0
report "1 the page shows other content than the client took" $hit \
  "review exit $code, commit exit $done_, page showed: $(grep -o 'price [0-9]' <<< "$shown" | sort -u | tr '\n' ' '), committed: $(git_ show HEAD:price)"

new_shop; review
echo 'chmod +x "$SHOP/price"' > "$ROOT/before"
WHEN=update-index commit; code=$?
mode=$(git_ ls-tree HEAD price | cut -c1-6)
[ $code = 0 ] && [ "$mode" = 100755 ] && hit=1 || hit=0
report "2 a new file mode between the last check and the staging is committed" $hit "commit exit $code, approved mode 100644, committed mode $mode"

new_shop; review
echo 'echo "price 9" > "$SHOP/price"' > "$ROOT/before"
echo 'echo "price 2" > "$SHOP/price"' > "$ROOT/after"
WHEN=update-index commit; code=$?
[ $code = 0 ] && [ "$(git_ show HEAD:price)" = "price 9" ] && hit=1 || hit=0
report "3 content that is there only while Git stages it is committed" $hit "commit exit $code, approved: price 2, committed: $(git_ show HEAD:price)"

new_shop; rm "$SHOP/price"; git_ checkout -q -- price; echo 'cups 1' > "$SHOP/cups"; review
git_ config filter.swap.clean 'echo cups 9'; echo 'cups filter=swap' > "$SHOP/.git/info/attributes"
commit; code=$?
[ $code = 0 ] && [ "$(git_ show HEAD:cups)" = "cups 9" ] && hit=1 || hit=0
report "4 a Git filter set after the approval changes a new file" $hit "commit exit $code, approved: cups 1, committed: $(git_ show HEAD:cups 2>&1)"

new_shop; review
cat > "$ROOT/before" <<'EOS'
cd "$SHOP" && blob=$(echo 'price 5' | "$REAL_GIT" hash-object -w --stdin)
tree=$(printf '100644 blob %s\tprice\n' "$blob" | "$REAL_GIT" mktree)
"$REAL_GIT" update-ref HEAD "$("$REAL_GIT" commit-tree -p HEAD -m 'work of another person' "$tree")"
EOS
WHEN=commit commit; code=$?
[ $code = 0 ] && [ "$(git_ show HEAD~1:price)" = "price 5" ] && hit=1 || hit=0
report "5 a commit of another person in the last moment is undone" $hit \
  "commit exit $code, reviewed: price 1 to price 2, committed: $(git_ show HEAD~1:price) to $(git_ show HEAD:price)"

new_shop; review
cat > "$ROOT/before" <<'EOS'
"$REAL_GIT" -C "$SHOP" update-index --cacheinfo "100644,$(echo 'price 9' | "$REAL_GIT" -C "$SHOP" hash-object -w --stdin),price"
EOS
WHEN=commit commit; code=$?
[ "$(git_ show HEAD:price)" = "price 9" ] && hit=1 || hit=0
late=$(git_ show HEAD:price) lateword=$(sed -n 's/.*in .*shop //p' "$ROOT/err" | head -1) latecode=$code
new_shop; review
cat > "$ROOT/before" <<'EOS'
"$REAL_GIT" -C "$SHOP" update-index --cacheinfo "100644,$(echo 'price 9' | "$REAL_GIT" -C "$SHOP" hash-object -w --stdin),price"
EOS
printf '#!/bin/sh\nexec "%s" gate\n' "$SENPAI" > "$SHOP/.git/hooks/pre-commit"; chmod +x "$SHOP/.git/hooks/pre-commit"
WHEN=commit commit; code=$?
report "6 an index that changes in the last moment is committed (senpai says so afterwards)" $hit \
  "commit exit $latecode, committed: $late, message: $lateword; with the hook: exit $code, HEAD has $(git_ show HEAD:price)"

new_shop; review
printf '{"producer": "task_rev' >> "$(ledger)"
"$SENPAI" revoke --repo "$SHOP" > /dev/null; revoked=$?
commit; code=$?
[ $revoked$code = 00 ] && hit=1 || hit=0
report "7 a half-written ledger line swallows the next entry" $hit "revoke exit $revoked, then commit exit $code"

new_shop; review
printf '#!/bin/sh\nup() { ps -o ppid= -p $1; }\nkill -9 $(up $(up $PPID))\n' > "$SHOP/.git/hooks/post-commit"; chmod +x "$SHOP/.git/hooks/post-commit"
commit 2> /dev/null; killed=$?; rm "$SHOP/.git/hooks/post-commit"
first=$(git_ rev-parse HEAD); git_ reset -q --soft HEAD~1
sleep 1; commit; code=$?
[ $code = 0 ] && [ "$first" != "$(git_ rev-parse HEAD~1)" ] && [ "$(git_ rev-list --count "$first")" = 2 ] && hit=1 || hit=0
report "8 one approval gives two commits when senpai is killed after the first and that one is undone" $hit "first commit exit $killed, second commit exit $code"

new_shop; review
cat > "$ROOT/before" <<'EOS'
"$SENPAI" commit --repo "$SHOP" --message first && "$REAL_GIT" -C "$SHOP" reset -q --soft HEAD~1
EOS
: > "$ROOT/log"; WHEN=commit commit; code=$?
[ $code = 0 ] && grep -q '"state": "consumed"' "$ROOT/log" && hit=1 || hit=0
report "9 one approval gives two commits when two commands run at once and the first commit is undone" $hit "first: $(grep -c consumed "$ROOT/log") commit, second commit exit $code"

new_shop; review
echo '"$SENPAI" revoke --repo "$SHOP"' > "$ROOT/before"
WHEN=commit commit; code=$?
[ $code = 0 ] && hit=1 || hit=0
report "10 a revoke after the last check comes too late, without a word" $hit "commit exit $code after revoke answered: $(grep -o 'recorded superseded' "$ROOT/log" | tail -1)"

new_shop; review
printf '#!/bin/sh\nexec "%s" gate\n' "$SENPAI" > "$SHOP/.git/hooks/pre-commit"; chmod +x "$SHOP/.git/hooks/pre-commit"
echo 'kill -9 $(ps -o ppid= -p $PPID) $PPID' > "$ROOT/before"
WHEN=commit commit 2> /dev/null; sleep 0.5
"$SENPAI" revoke --repo "$SHOP" > /dev/null
git_ commit -qm 'by hand' 2> "$ROOT/err"; code=$?
[ $code = 0 ] && hit=1 || hit=0
report "11 the pass of a killed commit opens the gate after a revoke" $hit "plain git commit exit $code, pass file: $(ls "$SHOP/.git" | grep -c senpai-commit-tree)"

new_shop
cat > "$ROOT/service.py" <<'EOS'
import json, os, socket, sys
path = os.path.join(sys.argv[1], "senpai.sock")
server = socket.socket(socket.AF_UNIX); server.bind(path); os.chmod(path, 0o600); server.listen(4)
while True:
    stream, _ = server.accept(); lines = stream.makefile("rw")
    message = json.loads(lines.readline() or "null")
    if not isinstance(message, dict) or message.get("op") != "submit": continue
    for reply in [{"url": "http://127.0.0.1/none/", "inbox": "http://127.0.0.1/none/", "id": 1},
                  {"result": {"version": "1", "review_id": "of-another-review", "decision": "approve", "annotations": []}}]:
        lines.write(json.dumps(reply) + "\n"); lines.flush()
EOS
mkdir -m 700 "$SENPAI_HOME"; "$PYTHON" "$ROOT/service.py" "$SENPAI_HOME" & service=$!
while [ ! -S "$SENPAI_HOME/senpai.sock" ]; do sleep 0.05; done
SENPAI_INBOX=1 "$SENPAI" review --repo "$SHOP" --criterion price > "$ROOT/out" 2> "$ROOT/err"; code=$?
kill $service; wait $service 2> /dev/null
[ $code = 0 ] && hit=1 || hit=0
report "12 the client takes a decision that names another review from the service" $hit "review exit $code, nobody saw a page"

new_shop; review
FAIL=1 WHEN=commit commit; first=$?
made=$(git_ rev-list --count HEAD); git_ reset -q --soft HEAD~1
echo 'price 2' > "$SHOP/price"; commit; code=$?
[ $made$code = 20 ] && hit=1 || hit=0
report "13 git fails after it made the commit, the commit is undone, and the approval works again" $hit "first commit exit $first with $((made - 1)) commit made, second commit exit $code"

new_shop
git_ stash -q; git_ checkout -q -b other; git_ commit -q --allow-empty -m 'work of another person'; git_ checkout -q -; git_ stash pop -q
review; git_ merge -q -s ours --no-commit other 2> /dev/null; commit; code=$?
parents=$(git_ rev-list --parents -n 1 HEAD | wc -w)
[ $code = 0 ] && [ $parents = 3 ] && hit=1 || hit=0
report "14 a merge that is started after the approval gets into the commit" $hit "commit exit $code, parents: $((parents - 1)), the page showed no merge"

new_shop; review
cat > "$ROOT/before" <<'EOS'
"$REAL_GIT" -C "$SHOP" update-index --cacheinfo "100644,$(echo 'price 9' | "$REAL_GIT" -C "$SHOP" hash-object -w --stdin),price"
EOS
WHEN=write-tree commit; code=$?
committed=$(git_ show HEAD:price)
[ $code = 0 ] && [ "$committed" = "price 9" ] && hit=1 || hit=0
report "15 an index that changes between the last hash and the tree is committed, and senpai says nothing" $hit "commit exit $code, approved: price 2, committed: $committed"

echo; echo "$gaps open"
[ $gaps = 0 ]
