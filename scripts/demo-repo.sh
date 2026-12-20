#!/bin/sh
# Build a throwaway repository containing every worktree state the SCM view can
# show — staged, partially staged, modified, renamed, deleted, untracked and a
# live merge conflict — so the UI can be exercised without touching real repos.
#
#   sh scripts/demo-repo.sh [target]
#
# Default target: ${TMPDIR:-/tmp}/git-diff-demo. Nothing outside that directory
# is written. The script refuses to overwrite an existing path.
set -eu

target=${1:-"${TMPDIR:-/tmp}/git-diff-demo"}
if [ -e "$target" ]; then
    echo "refusing to touch $target — it already exists; remove it or pass another path" >&2
    exit 1
fi

# Keep the fixture independent of the invoking user's git config.
export GIT_CONFIG_GLOBAL=/dev/null
export GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME="demo" GIT_AUTHOR_EMAIL="demo@example.com"
export GIT_COMMITTER_NAME="demo" GIT_COMMITTER_EMAIL="demo@example.com"

git init -q -b main "$target"
cd "$target"

mkdir -p src
printf 'fn main() {\n    println!("hello");\n}\n' >src/main.rs
printf 'pub fn greet() {}\n' >src/lib.rs
printf 'base\n' >conflict.txt
printf '[package]\nname = "demo"\n' >Cargo.toml
printf '# demo\n\nA throwaway repo.\n' >README.md
git add -A
git commit -qm "initial commit"

# A second commit, so the graph has something to draw later.
printf 'pub fn greet() {\n    println!("hi");\n}\n' >src/lib.rs
git commit -qam "greet: say hi"

# One stash entry, so the stash place is not empty.
printf '# demo\n\nWork in progress.\n' >README.md
git stash push -qm "wip: readme notes"

# A conflicted merge on its own file, so the worktree states below survive.
git checkout -q -b topic
printf 'theirs\n' >conflict.txt
git commit -qam "topic: change conflict"
git checkout -q main
printf 'ours\n' >conflict.txt
git commit -qam "main: change conflict"
git merge topic >/dev/null 2>&1 || true

# Staged: a new file, ready to commit.
printf 'fn helper() {}\n' >src/helper.rs
git add src/helper.rs

# Staged and then modified again: the classic "MM" row.
printf '[package]\nname = "demo"\nversion = "0.1.0"\n' >Cargo.toml
git add Cargo.toml
printf '[package]\nname = "demo"\nversion = "0.2.0"\n' >Cargo.toml

# Unstaged modification.
printf '# demo\n\nA throwaway repo used to exercise git-diff.\n' >README.md

# Deleted, unstaged.
rm -f src/main.rs

# Renamed, staged.
git mv src/lib.rs src/core.rs

# Untracked: a directory and a loose file, so both shapes appear.
mkdir -p notes
printf 'todo\n' >notes/todo.md
printf 'scratch\n' >Untracked.txt

printf '\n%s\n' "$target" >&2
printf 'run:  git-diff %s\n' "$target" >&2
