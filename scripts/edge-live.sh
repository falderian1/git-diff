#!/bin/sh
# Compact edge checks: headless repo states + tmux TERM=foot session.
# Full interactive edge coverage was exercised manually during the test
# session; this script keeps the repeatable subset fast and deterministic.
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
bin=${1:-"$here/target/debug/git-diff"}
base=${GIT_DIFF_TEST_TMP:-/tmp/opencode}
mkdir -p "$base"
work=$(mktemp -d "$base/git-diff-edge.XXXXXX")
export LC_ALL=C GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=edge GIT_AUTHOR_EMAIL=edge@localhost
export GIT_COMMITTER_NAME=edge GIT_COMMITTER_EMAIL=edge@localhost
export TMPDIR="$work"
sock=$work/tmux.sock
tmux() { /usr/sbin/tmux -S "$sock" "$@"; }
cleanup() { tmux kill-server 2>/dev/null || true; }
trap cleanup EXIT
pass=0
fail=0
ok() { pass=$((pass+1)); printf 'PASS %s\n' "$1"; }
bad() { fail=$((fail+1)); printf 'FAIL %s\n' "$1"; }
check() { label=$1; shift; if "$@"; then ok "$label"; else bad "$label"; fi; }

git init -q -b main "$work/clean"
printf 'one\n' >"$work/clean/a.txt"
git -C "$work/clean" add -A && git -C "$work/clean" commit -qm init
check "clean frame" sh -c "'$bin' --frame --no-config --color never '$work/clean' | grep -q 'Working tree clean'"

git init -q -b main "$work/unborn"
printf 'new\n' >"$work/unborn/x.txt"
check "unborn frame" sh -c "'$bin' --frame --no-config --color never '$work/unborn' | grep -q '(no commits)'"
check "unicode/space frame" sh -c "printf 'hi\n' >'$work/unborn/sp ace ü.txt'; '$bin' --frame --no-config --color never '$work/unborn' | grep -q 'sp ace ü.txt'"

git -C "$work/clean" checkout -q --detach HEAD
check "detached frame" sh -c "'$bin' --frame --no-config --color never '$work/clean' | grep -q 'detached '"

git init -q -b main "$work/md"
printf 'keep\n' >"$work/md/keep.txt"; printf 'base\n' >"$work/md/gone.txt"
git -C "$work/md" add -A && git -C "$work/md" commit -qm base
git -C "$work/md" checkout -qb topic && git -C "$work/md" rm -q gone.txt && git -C "$work/md" commit -qm del
git -C "$work/md" checkout -q main && printf 'modified\n' >"$work/md/gone.txt" && git -C "$work/md" commit -qam mod
git -C "$work/md" merge topic >/dev/null 2>&1 || true
check "modify/delete conflict listed" sh -c "'$bin' --frame --no-config --color never '$work/md' | grep -q 'MERGE CONFLICTS'"
"$bin" --frame --no-config --color never --keys '5,o,m,c' "$work/md" >/dev/null
check "modify/delete resolver completes" sh -c "[ ! -f '$work/md/.git/MERGE_HEAD' ] && grep -qx modified '$work/md/gone.txt'"

check "infocmp foot" infocmp foot
printf 'set -g default-terminal "foot"\n' >"$work/foot.tmux.conf"
"$bin" --frame --no-config --color never "$work/clean" >/dev/null
/usr/sbin/tmux -S "$sock" -f "$work/foot.tmux.conf" new-session -d -s gd -x 100 -y 30 \
    "TERM=foot '$bin' --no-config --color never '$work/clean'; echo EXIT=\$? > '$work/foot.exit'"
sleep 0.8
tmux send-keys -t gd:0.0 2
sleep 0.4
check "TERM=foot history" sh -c "tmux -S '$sock' capture-pane -p -t gd:0.0 | grep -q 'history  [0-9]'"
tmux send-keys -t gd:0.0 q
sleep 0.5
check "TERM=foot exits 0" sh -c "grep -qx 'EXIT=0' '$work/foot.exit'"
cleanup

printf '\nedge-live: %s passed, %s failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
