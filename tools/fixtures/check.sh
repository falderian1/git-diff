#!/bin/sh
# Verify that tools/fixtures/build.sh rebuilds every frame fixture cleanly.
#
#   sh tools/fixtures/check.sh
#
# Uses its own fresh temporary directories under ${TMPDIR:-/tmp}; nothing in
# the repository is modified. Prints one line per fixture on success.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
build=$here/build.sh
# Unique per run so repeated checks never collide; left behind on purpose (the
# script never deletes anything).
work=${TMPDIR:-/tmp}/git-diff-fixture-check-$$
mkdir -p "$work"

# The repo name must stay "repo": the header golden shows it verbatim.
for fixture in clean busy history refs; do
    root=$(sh "$build" "$fixture" "$work/$fixture")
    test "$(basename "$root")" = repo

    # Branch and at least one commit exist in every fixture.
    test "$(git -C "$root" branch --show-current)" = main
    git -C "$root" rev-parse --verify -q HEAD >/dev/null

    case "$fixture" in
    clean)
        # --branch contributes headers; a clean tree has no file records.
        ! git -C "$root" status --porcelain=v2 | grep -q '^1 '
        ! git -C "$root" status --porcelain=v2 | grep -q '^? '
        ;;
    busy)
        # Staged, MM and rename records plus an untracked file.
        git -C "$root" status --porcelain=v2 | grep -q '^1 MM .* Cargo.toml$'
        git -C "$root" status --porcelain=v2 | grep -q '^2 R\. '
        git -C "$root" status --porcelain=v2 | grep -q '^? notes.txt$'
        ;;
    history)
        test "$(git -C "$root" rev-list --count HEAD)" = 3
        git -C "$root" rev-parse --verify -q feature >/dev/null
        git -C "$root" rev-parse --verify -q v0.1.0 >/dev/null
        test "$(git -C "$root" log -1 --format=%ad --date=format:%Y-%m-%d)" = \
            '2021-03-01'
        ;;
    refs)
        git -C "$root" rev-parse --verify -q refs/remotes/origin/main >/dev/null
        git -C "$root" rev-parse --verify -q refs/remotes/origin/feature >/dev/null
        git -C "$root" rev-parse --verify -q refs/tags/v0.1.0 >/dev/null
        test "$(git -C "$root" stash list | wc -l | tr -d ' ')" = 2
        git -C "$root" stash list | grep -q 'scratch notes'
        git -C "$root" stash list | grep -q 'half-written readme'
        ;;
    esac

    echo "ok: $fixture -> $root"
done
