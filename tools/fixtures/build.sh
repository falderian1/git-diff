#!/bin/sh
# Reproduce the frame-test fixtures from tests/frames.rs as real git repos.
#
#   sh tools/fixtures/build.sh <fixture> [target-parent]
#
# <fixture> is one of: clean, busy, history, refs (the *_repo aliases also work).
# target-parent defaults to ${TMPDIR:-/tmp}/git-diff-fixture-<fixture> and must
# not already exist. The created repository is <target-parent>/repo; its path is
# printed on stdout so callers can feed it straight to `git-diff --frame`.
#
# Only target-parent is written. Git config, identity and every commit date are
# sanitized/pinned so repeated rebuilds produce the same repository state.
set -eu

fixture=${1:?usage: build.sh <clean|busy|history|refs> [target-parent]}
case "$fixture" in
    clean|clean_repo)     fixture=clean ;;
    busy|busy_repo)       fixture=busy ;;
    history|history_repo) fixture=history ;;
    refs|refs_repo)       fixture=refs ;;
    *)
        echo "unknown fixture: $fixture" >&2
        exit 2
        ;;
esac

target=${2:-"${TMPDIR:-/tmp}/git-diff-fixture-$fixture"}
if [ -e "$target" ]; then
    echo "refusing to touch $target — it already exists; remove it or pass another path" >&2
    exit 1
fi

# The fixture must not inherit the developer's git config: a global
# commit.gpgsign, core.hooksPath, core.autocrlf or init.defaultBranch would
# either break the fixture or make a golden frame depend on whose machine ran.
export LC_ALL=C
export GIT_CONFIG_GLOBAL=/dev/null
export GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME="git-diff tests"
export GIT_AUTHOR_EMAIL="tests@localhost"
export GIT_COMMITTER_NAME="git-diff tests"
export GIT_COMMITTER_EMAIL="tests@localhost"
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

# g <cwd> <git args...> — run git in cwd, swallowing routine stdout.
g() {
    cwd=$1
    shift
    git -C "$cwd" "$@" >/dev/null
}

# gd <cwd> <date> <git args...> — git with a pinned author/committer date.
gd() {
    cwd=$1
    date=$2
    shift 2
    GIT_AUTHOR_DATE=$date GIT_COMMITTER_DATE=$date git -C "$cwd" "$@" >/dev/null
}

mkdir -p "$target"
root=$target/repo
mkdir -p "$root"

case "$fixture" in
clean)
    # One commit, nothing else: the baseline worktree_clean golden.
    g "$root" init -q -b main
    g "$root" config user.name "git-diff tests"
    g "$root" config user.email "tests@localhost"
    printf 'one\n' >"$root/README.md"
    g "$root" add README.md
    g "$root" commit -qm initial
    ;;

busy)
    # One commit, then one path in each section: staged, staged+modified,
    # worktree-only (untracked) and renamed.
    g "$root" init -q -b main
    g "$root" config user.name "git-diff tests"
    g "$root" config user.email "tests@localhost"
    printf 'one\n' >"$root/README.md"
    # Long enough that the aligned view (whole file) and stacked view (three
    # context lines) cannot possibly look the same.
    cat >"$root/Cargo.toml" <<'EOF'
[package]
name = "demo"
edition = "2021"
license = "MIT"
description = "demo crate"

[dependencies]
serde = "1"
EOF
    mkdir -p "$root/src"
    printf 'pub fn one() {}\n' >"$root/src/lib.rs"
    printf 'scratch\n' >"$root/notes.txt"
    g "$root" add README.md Cargo.toml src/lib.rs
    g "$root" commit -qm initial

    # Staged.
    printf 'one\ntwo\n' >"$root/README.md"
    g "$root" add README.md

    # Staged, then modified again in the worktree ("MM").
    cat >"$root/Cargo.toml" <<'EOF'
[package]
name = "demo"
version = "0.1.0"
edition = "2021"
license = "MIT"
description = "demo crate"

[dependencies]
serde = "1"
EOF
    g "$root" add Cargo.toml
    cat >"$root/Cargo.toml" <<'EOF'
[package]
name = "demo"
version = "0.2.0"
edition = "2021"
license = "MIT"
description = "demo crate"

[dependencies]
serde = "1"
EOF

    # Staged rename.
    g "$root" mv src/lib.rs src/core.rs
    ;;

history)
    # Three commits on main, one branch and one tag behind HEAD, all pinned.
    g "$root" init -q -b main
    g "$root" config user.name "git-diff tests"
    g "$root" config user.email "tests@localhost"

    printf 'one\n' >"$root/README.md"
    g "$root" add README.md
    gd "$root" "2021-01-01T00:00:00+0000" commit -qm "initial skeleton"

    mkdir -p "$root/src"
    printf 'pub fn one() {}\n' >"$root/src/lib.rs"
    g "$root" add src/lib.rs
    gd "$root" "2021-02-01T00:00:00+0000" commit -qm "add the parser"
    g "$root" branch feature

    printf 'pub fn one() -> u8 { 1 }\n' >"$root/src/lib.rs"
    g "$root" add src/lib.rs
    gd "$root" "2021-03-01T00:00:00+0000" commit -qm "fix off-by-one"
    g "$root" tag v0.1.0 HEAD~2
    ;;

refs)
    # A local branch, a remote-tracking branch, a tag and two stashes.
    g "$root" init -q -b main
    g "$root" config user.name "git-diff tests"
    g "$root" config user.email "tests@localhost"

    printf 'one\n' >"$root/README.md"
    g "$root" add README.md
    gd "$root" "2021-01-01T00:00:00+0000" commit -qm "initial skeleton"

    # A real bare remote, so tracking counts are git's and not the fixture's.
    remote=$target/remote.git
    bare=file://$remote
    g "$target" init -q --bare -b main "$remote"
    g "$root" remote add origin "$bare"
    g "$root" push -q -u origin main
    g "$root" tag -a v0.1.0 -m "first release"

    g "$root" switch -q -c feature
    mkdir -p "$root/src"
    printf 'pub fn one() {}\n' >"$root/src/lib.rs"
    g "$root" add src/lib.rs
    gd "$root" "2021-02-01T00:00:00+0000" commit -qm "add the parser"
    # One commit ahead of the remote: the row must show the local commit.
    g "$root" push -q -u origin feature
    printf 'pub fn one() -> u8 { 1 }\n' >"$root/src/lib.rs"
    # Dated: the branches golden prints this sha, so an unpinned clock would
    # change the object id on every rebuild.
    gd "$root" "2021-03-01T00:00:00+0000" commit -qam "fix off-by-one"
    g "$root" switch -q main

    # Two stashes, newest first: one tracked change, one with an untracked file.
    printf 'one\ntwo\n' >"$root/README.md"
    g "$root" stash push -q -m "half-written readme"
    printf 'scratch\n' >"$root/notes.txt"
    g "$root" stash push -q -u -m "scratch notes"
    ;;
esac

printf '%s\n' "$root"
