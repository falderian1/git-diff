#!/bin/sh
# Headless CLI + --frame --keys side-effect smoke tests.
#
#   sh scripts/cli-smoke.sh [path-to-git-diff]
#
# Builds throwaway repositories under ${GIT_DIFF_TEST_TMP:-/tmp/opencode} and
# drives the real binary. Prints PASS/FAIL per check and exits non-zero on any
# failure. Only test directories are written.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
bin=${1:-"$here/target/debug/git-diff"}
if [ ! -x "$bin" ]; then
    echo "missing binary: $bin (run cargo build first)" >&2
    exit 2
fi
case "$bin" in
/*) ;;
*) bin=$(CDPATH= cd -- "$(dirname -- "$bin")" && pwd)/$(basename -- "$bin") ;;
esac

base=${GIT_DIFF_TEST_TMP:-/tmp/opencode}
mkdir -p "$base"
work=$(mktemp -d "$base/git-diff-cli.XXXXXX")

export LC_ALL=C
export GIT_CONFIG_GLOBAL=/dev/null
export GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=smoke GIT_AUTHOR_EMAIL=smoke@localhost
export GIT_COMMITTER_NAME=smoke GIT_COMMITTER_EMAIL=smoke@localhost
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

pass=0
fail=0
ok() { pass=$((pass + 1)); printf 'PASS %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }
check() { # label shell-test...
    label=$1
    shift
    if "$@"; then ok "$label"; else bad "$label"; fi
}

frame() { # repo keys out err -> exit code
    repo=$1 keys=$2 out=$3 err=$4
    shift 4
    set +e
    "$bin" --frame --no-config --color never --keys "$keys" "$@" "$repo" \
        >"$out" 2>"$err"
    rc=$?
    set -e
    return $rc
}

base_repo() { # dir
    dir=$1
    git init -q -b main "$dir"
    printf 'one\n' >"$dir/a.txt"
    printf 'b\n' >"$dir/b.txt"
    git -C "$dir" add -A
    git -C "$dir" commit -qm initial
}

# --- CLI edges --------------------------------------------------------------
mkdir -p "$work/notrepo"
set +e
(cd "$work/notrepo" && "$bin" --frame --no-config --color never . \
    >"$work/o" 2>"$work/e")
rc=$?
set -e
check "outside repo exits 1" test "$rc" -eq 1
check "outside repo diagnostic" grep -q 'not inside a git repository' "$work/e"

git init -q -b main "$work/empty"
printf 'new\n' >"$work/empty/a.txt"
"$bin" --frame --no-config --color never "$work/empty" >"$work/o" 2>"$work/e"
check "empty repo renders" grep -q 'no commits' "$work/o"
check "empty repo shows untracked" grep -q 'a.txt' "$work/o"

set +e
"$bin" --bogus >"$work/o" 2>"$work/e"; rc_bogus=$?
"$bin" --keys j "$work/empty" >"$work/o2" 2>"$work/e2"; rc_keys=$?
"$bin" --frame --layout grid "$work/empty" >"$work/o3" 2>"$work/e3"; rc_layout=$?
"$bin" --frame --color rainbow "$work/empty" >"$work/o4" 2>"$work/e4"; rc_color=$?
"$bin" --no-config "$work/empty" </dev/null >"$work/o5" 2>"$work/e5"; rc_tty=$?
set -e
check "unknown flag exits 2" test "$rc_bogus" -eq 2
check "--keys without --frame rejected" test "$rc_keys" -eq 2
check "invalid layout rejected" test "$rc_layout" -eq 2
check "invalid color rejected" test "$rc_color" -eq 2
check "non-tty without --frame exits 1" test "$rc_tty" -eq 1
check "non-tty diagnostic" grep -q 'needs an interactive terminal' "$work/e5"

printf 'layout = "tree"\nthis is not toml [[[\n' >"$work/bad.toml"
printf 'layout = "tree"\n' >"$work/good.toml"
GIT_DIFF_CONFIG="$work/bad.toml" "$bin" --frame --color never "$work/empty" \
    >"$work/o" 2>"$work/e"
check "--frame ignores settings (no warning)" sh -c '! grep -q "not valid settings" "$1"' sh "$work/o"
"$bin" --frame --no-config --color never "$work/empty" >"$work/o" 2>"$work/e"
check "--no-config hides config warning" sh -c '! grep -q "not valid settings" "$1"' sh "$work/o"

"$bin" --frame --no-config --color never --layout tree "$work/empty" \
    >"$work/o" 2>"$work/e"
check "--layout tree accepted" grep -q 'SOURCE CONTROL' "$work/o"
"$bin" --frame --no-config --color never --layout flat "$work/empty" \
    >"$work/o" 2>"$work/e"
check "--layout flat accepted" grep -q 'UNTRACKED' "$work/o"
check "--frame width is 120" sh -c '[ "$(wc -L < "$1")" -le 120 ]' sh "$work/o"

# --- --keys side effects ----------------------------------------------------
d=$work/stage; base_repo "$d"; printf 'two\n' >"$d/a.txt"
frame "$d" "space" "$work/o" "$work/e"
git -C "$d" status --porcelain | grep -q '^M  a.txt$' &&
    ok "space stages file" || bad "space stages file"
d=$work/unstage; base_repo "$d"; printf 'two\n' >"$d/a.txt"; git -C "$d" add a.txt
frame "$d" "space" "$work/o" "$work/e"
git -C "$d" status --porcelain | grep -q '^ M a.txt$' &&
    ok "space unstages staged file" || bad "space unstages staged file"

d=$work/discard; base_repo "$d"; printf 'two\n' >"$d/a.txt"
frame "$d" "x,y" "$work/o" "$work/e"
check "x y discards tracked change" test "$(cat "$d/a.txt")" = one
d=$work/undo-discard; base_repo "$d"; printf 'two\n' >"$d/a.txt"
frame "$d" "x,y,u" "$work/o" "$work/e"
check "u restores discarded change" grep -q two "$d/a.txt"
d=$work/undo-untracked; base_repo "$d"; printf 'scratch\n' >"$d/new.txt"
frame "$d" "x,y,u" "$work/o" "$work/e"
check "u restores discarded untracked file" grep -q scratch "$d/new.txt"

d=$work/commit; base_repo "$d"; printf 'two\n' >"$d/a.txt"; git -C "$d" add a.txt
frame "$d" "c,h,i,space,m,s,g,ctrl-enter" "$work/o" "$work/e"
check "commit composer creates commit" test "$(git -C "$d" log -1 --format=%s)" = "hi msg"
check "commit leaves clean tree" test -z "$(git -C "$d" status --porcelain)"
d=$work/amend; base_repo "$d"; printf 'two\n' >"$d/a.txt"; git -C "$d" add a.txt
frame "$d" "c,ctrl-a,h,i,ctrl-enter" "$work/o" "$work/e"
check "ctrl-a amends HEAD" sh -c '[ "$(git -C "$1" rev-list --count HEAD)" -eq 1 ] && [ "$(git -C "$1" log -1 --format=%s)" = hi ]' sh "$d"

d=$work/empty-stage; git init -q -b main "$d"; printf 'new\n' >"$d/a.txt"
frame "$d" "space,c,f,i,r,s,t,ctrl-enter" "$work/o" "$work/e"
check "commit on unborn branch works" sh -c '[ "$(git -C "$1" log -1 --format=%s)" = first ] && [ -z "$(git -C "$1" status --porcelain)" ]' sh "$d"

d=$work/branch; base_repo "$d"
frame "$d" "3,n,n,e,w,b,enter" "$work/o" "$work/e"
check "n prompt creates branch" sh -c 'git -C "$1" rev-parse --verify -q refs/heads/newb >/dev/null' sh "$d"

d=$work/branch-undo; base_repo "$d"; git -C "$d" branch newb
frame "$d" "3,/,n,e,w,b,enter,d,n,e,w,b,enter" "$work/o" "$work/e"
check "typed confirm deletes branch" sh -c '! git -C "$1" rev-parse --verify -q refs/heads/newb >/dev/null' sh "$d"
d=$work/branch-restore; base_repo "$d"; git -C "$d" branch newb
frame "$d" "3,/,n,e,w,b,enter,d,n,e,w,b,enter,u" "$work/o" "$work/e"
check "u restores deleted branch" sh -c 'git -C "$1" rev-parse --verify -q refs/heads/newb >/dev/null' sh "$d"

d=$work/stash-push; base_repo "$d"; printf 'two\n' >"$d/a.txt"
frame "$d" "4,s,enter" "$work/o" "$work/e"
check "stash scope menu creates stash" sh -c '[ "$(git -C "$1" stash list | wc -l)" -eq 1 ]' sh "$d"
d=$work/stash-drop; base_repo "$d"; printf 'two\n' >"$d/a.txt"; git -C "$d" stash push -qm saved
frame "$d" "4,d,s,t,a,s,h,@,{,0,},enter" "$work/o" "$work/e"
check "typed confirm drops stash" sh -c '[ "$(git -C "$1" stash list | wc -l)" -eq 0 ]' sh "$d"
d=$work/stash-undo; base_repo "$d"; printf 'two\n' >"$d/a.txt"; git -C "$d" stash push -qm saved
frame "$d" "4,d,s,t,a,s,h,@,{,0,},enter,u" "$work/o" "$work/e"
check "u restores dropped stash with message" sh -c 'git -C "$1" stash list | grep -q saved' sh "$d"

conflict_repo() {
    dir=$1
    git init -q -b main "$dir"
    printf 'base\n' >"$dir/c.txt"
    git -C "$dir" add -A
    git -C "$dir" commit -qm base
    git -C "$dir" checkout -qb topic
    printf 'theirs\n' >"$dir/c.txt"
    git -C "$dir" commit -qam theirs
    git -C "$dir" checkout -q main
    printf 'ours\n' >"$dir/c.txt"
    git -C "$dir" commit -qam ours
    git -C "$dir" merge topic >/dev/null 2>&1 || true
}

d=$work/merge; conflict_repo "$d"
frame "$d" "5,o,m,c" "$work/o" "$work/e"
check "resolver ours + continue resolves conflict" sh -c '[ ! -f "$1/.git/MERGE_HEAD" ] && grep -q ours "$1/c.txt" && git -C "$1" log -1 --format=%s | grep -qi merge' sh "$d"

d=$work/abort; conflict_repo "$d"
frame "$d" "5,a,y" "$work/o" "$work/e"
check "merge a y aborts merge" sh -c '[ ! -f "$1/.git/MERGE_HEAD" ] && [ -z "$(git -C "$1" status --porcelain)" ] && grep -q ours "$1/c.txt"' sh "$d"

d=$work/unknown; base_repo "$d"
frame "$d" "j,bogus,zz" "$work/o" "$work/e"
check "unknown key token warns, exits 0" sh -c 'grep -q "ignoring unknown --keys token" "$1"' sh "$work/e"

d=$work/qstop; base_repo "$d"; printf 'two\n' >"$d/a.txt"
frame "$d" "q,space" "$work/o" "$work/e"
check "q stops replay before later side effects" sh -c '[ "$(git -C "$1" status --porcelain)" = " M a.txt" ]' sh "$d"

printf '\ncli-smoke: %s passed, %s failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
