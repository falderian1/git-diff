#!/bin/sh
# Live tmux tests: real keystrokes, screen assertions, mutation side effects,
# resize, color modes and terminal restoration.
#
#   sh scripts/live-smoke.sh [path-to-git-diff]
#
# Uses scratch directories under ${GIT_DIFF_TEST_TMP:-/tmp/opencode}.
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
tmux_bin=/usr/sbin/tmux
if [ ! -x "$tmux_bin" ]; then
    echo "missing tmux at $tmux_bin" >&2
    exit 2
fi

base=${GIT_DIFF_TEST_TMP:-/tmp/opencode}
mkdir -p "$base"
work=$(mktemp -d "$base/git-diff-live.XXXXXX")
repo=$work/repo
sock=$work/tmux.sock

export LC_ALL=C
export GIT_CONFIG_GLOBAL=/dev/null
export GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=smoke GIT_AUTHOR_EMAIL=smoke@localhost
export GIT_COMMITTER_NAME=smoke GIT_COMMITTER_EMAIL=smoke@localhost
export TMPDIR="$work"

sh "$here/scripts/demo-repo.sh" "$repo" >/dev/null 2>&1

pass=0
fail=0
ok() { pass=$((pass + 1)); printf 'PASS %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }
check() {
    label=$1
    shift
    if "$@"; then ok "$label"; else bad "$label"; fi
}

tmux() { "$tmux_bin" -S "$sock" "$@"; }
cleanup() { tmux kill-server 2>/dev/null || true; }
trap cleanup EXIT

cat >"$work/run.sh" <<EOF
#!/bin/bash
term=\$1 color=\$2 marker=\$3
before=\$(stty -g)
TERM="\$term" "$bin" --no-config --color "\$color" "$repo"
rc=\$?
after=\$(stty -g)
{
    echo "RC=\$rc"
    if [ "\$before" = "\$after" ]; then echo "STTY=restored"; else echo "STTY=broken"; fi
} > "\$marker"
EOF
chmod +x "$work/run.sh"

start() { # term color marker
    cleanup
    rm -f "$sock"
    tmux -f /dev/null new-session -d -s gd -x 120 -y 40 \
        "bash $work/run.sh $1 $2 $3"
    sleep 0.5
}

send_key() { tmux send-keys -t gd:0.0 "$1"; }
send_text() { tmux send-keys -t gd:0.0 -l "$1"; }
cap() { tmux capture-pane -p -t gd:0.0 2>/dev/null || true; }

wait_for() { # pattern-ere [attempts]
    n=0
    limit=${2:-80}
    while [ "$n" -lt "$limit" ]; do
        if cap | grep -Eq -- "$1"; then return 0; fi
        sleep 0.05
        n=$((n + 1))
    done
    return 1
}
wait_absent() { # pattern-ere [attempts]
    n=0
    limit=${2:-80}
    while [ "$n" -lt "$limit" ]; do
        if ! cap | grep -Eq -- "$1"; then return 0; fi
        sleep 0.05
        n=$((n + 1))
    done
    return 1
}
wait_file() { # path [attempts]
    n=0
    limit=${2:-80}
    while [ "$n" -lt "$limit" ]; do
        [ -s "$1" ] && return 0
        sleep 0.05
        n=$((n + 1))
    done
    return 1
}
wait_status() { # shell-test...
    n=0
    while [ "$n" -lt 80 ]; do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.05
        n=$((n + 1))
    done
    return 1
}
assert_screen() { # label pattern
    if wait_for "$2"; then ok "$1"; else bad "$1 (missing: $2)"; fi
}
send_and_wait() { # label key pattern
    send_key "$2"
    assert_screen "$1" "$3"
}
send_text_and_wait() { # label text pattern
    send_text "$2"
    assert_screen "$1" "$3"
}

# --- full live pass on xterm-256color --------------------------------------
m1=$work/status-xterm
start xterm-256color never "$m1"
assert_screen "xterm starts on worktree" "SOURCE CONTROL"
screen=$(cap)
check "xterm shows staged/changes/conflicts/untracked" sh -c \
    'printf "%s" "$1" | grep -q "STAGED CHANGES" && printf "%s" "$1" | grep -q "CHANGES" && printf "%s" "$1" | grep -q "MERGE CONFLICTS" && printf "%s" "$1" | grep -q "Untracked.txt"' sh "$screen"

# `r` loads the selected diff if startup left the preview blank, so this
# check measures j/k navigation, not startup preview population.
send_key r
sleep 0.3
h0=$(cap | md5sum)
send_key j
sleep 0.2
h1=$(cap | md5sum)
check "j changes the screen" test "$h0" != "$h1"
send_key k
sleep 0.2
h2=$(cap | md5sum)
check "k moves back" test "$h0" = "$h2"

send_and_wait "Enter opens the patch" Enter "q quit  tab list"
send_and_wait "Tab returns focus to list" Tab "resolve, stage|space stage"
send_and_wait "Tab moves focus into patch" Tab "q quit  tab list"
send_and_wait "3 shows branches" 3 "local:"
send_and_wait "4 shows stash" 4 "stash  1 entry"
send_and_wait "5 opens merge resolver" 5 "resolve conflict.txt"
send_and_wait "1 returns to changes" 1 "SOURCE CONTROL"
send_and_wait "2 shows history" 2 "history  [0-9]+ commits"

send_and_wait "F1 opens settings" F1 "settings  ·"
check "F1 overlay visible" wait_for "file list"
send_key Escape
sleep 0.2
check "Esc closes settings" wait_absent "settings  ·"
send_and_wait "F2 opens key help" F2 "┌ keys"
send_key Escape
sleep 0.2
check "Esc closes help" wait_absent "┌ keys"
send_and_wait "F3 opens job log" F3 "Job log"
send_key Escape
sleep 0.2
check "Esc closes job log" wait_absent "Job log"
send_key 1
assert_screen "back on changes before F4" "SOURCE CONTROL"
send_and_wait "F4 opens hidden list" F4 "Hidden from status"
send_key Escape
sleep 0.2
check "Esc closes hidden list" wait_absent "Hidden from status"

send_key /
send_text README
send_and_wait "path filter narrows list" Enter "/README"
send_key Escape
check "Esc clears path filter" wait_absent "/README"

send_and_wait "c opens composer" c "› Message"
send_text "smoke"
assert_screen "typed commit subject appears" "smoke"
send_key Escape
check "Esc cancels composer" wait_absent "› Message"

tmux resize-window -t gd -x 80 -y 24
sleep 0.3
lines=$(cap | wc -l)
size=$(tmux list-panes -t gd -F '#{pane_width}x#{pane_height}')
check "80x24 capture has 24 lines" test "$lines" -eq 24
check "tmux reports 80x24" test "$size" = 80x24
tmux resize-window -t gd -x 140 -y 45
sleep 0.3
lines=$(cap | wc -l)
size=$(tmux list-panes -t gd -F '#{pane_width}x#{pane_height}')
check "140x45 capture has 45 lines" test "$lines" -eq 45
check "tmux reports 140x45" test "$size" = 140x45
check "no panic after resize" sh -c 'printf "%s\n" "$1" | grep -Eqi "panicked|thread .* panicked" && exit 1; exit 0' sh "$(cap)"

send_key q
check "q exits xterm session" wait_file "$m1"
check "xterm exit code 0" grep -qx RC=0 "$m1"
check "xterm restores terminal" grep -qx STTY=restored "$m1"

# --- mutations driven by real keys -----------------------------------------
m2=$work/status-mut
start xterm-256color never "$m2"
assert_screen "mutation session starts" "SOURCE CONTROL"

send_and_wait "3 branches before create" 3 "local:"
send_key n
assert_screen "n opens new branch prompt" "new branch"
send_text livebranch
send_key Enter
check "typed branch name creates branch" wait_status \
    git -C "$repo" rev-parse --verify -q refs/heads/livebranch
send_key /
send_text livebranch
send_and_wait "branch filter selects new branch" Enter "/livebranch"
send_key d
assert_screen "branch delete asks the name" "type livebranch then enter"
send_text livebranch
send_key Enter
check "typed confirm deletes branch" wait_status \
    sh -c "! git -C '$repo' rev-parse --verify -q refs/heads/livebranch"
assert_screen "branch delete notice appears" "deleted branch livebranch"
send_key u
check "u restores the deleted branch" wait_status \
    git -C "$repo" rev-parse --verify -q refs/heads/livebranch
assert_screen "branch undo notice appears" "restored the branch livebranch"

send_and_wait "4 stash before drop" 4 "stash  1 entry"
send_key d
assert_screen "stash drop asks the stash name" "type stash@\{0\} then enter"
send_text 'stash@{0}'
send_key Enter
check "typed confirm drops stash" wait_status \
    sh -c "[ \"\$(git -C '$repo' stash list | wc -l)\" -eq 0 ]"
assert_screen "stash drop list refreshes" "the stash is empty"
send_key u
check "u restores dropped stash" wait_status \
    sh -c "git -C '$repo' stash list | grep -q 'wip: readme notes'"
assert_screen "stash undo list refreshes" "stash  1 entry"

send_and_wait "1 back to changes for discard" 1 "SOURCE CONTROL"
send_key /
send_text README
send_and_wait "filter selects README" Enter "/README"
cp "$repo/README.md" "$work/readme-before"
send_key x
assert_screen "discard asks y/n" "discard README.md\? y yes"
send_key y
check "y discards README change" wait_status \
    sh -c "git -C '$repo' diff --quiet -- README.md"
send_key u
check "u restores discarded README" wait_status \
    sh -c "cmp -s '$work/readme-before' '$repo/README.md'"
sleep 0.4
send_key Escape
send_key q
check "mutation session exits 0" wait_file "$m2"
check "mutation session restores terminal" grep -qx STTY=restored "$m2"

# --- tmux-256color + color modes -------------------------------------------
m3=$work/status-tmuxterm
start tmux-256color never "$m3"
assert_screen "tmux-256color starts" "SOURCE CONTROL"
send_and_wait "tmux-256color switches place" 2 "history  [0-9]+ commits"
send_key 1
assert_screen "tmux-256color returns to changes" "SOURCE CONTROL"
send_and_wait "tmux-256color F1 settings" F1 "settings  ·"
send_key Escape
tmux resize-window -t gd -x 90 -y 30
sleep 0.3
check "tmux-256color resizes" test "$(tmux list-panes -t gd -F '#{pane_width}x#{pane_height}')" = 90x30
send_key q
check "tmux-256color exits 0" wait_file "$m3"
check "tmux-256color restores terminal" grep -qx STTY=restored "$m3"

color_probe() { # label color env
    marker=$work/status-$1
    cleanup
    rm -f "$sock"
    tmux -f /dev/null new-session -d -s gd -x 120 -y 40 \
        "bash $work/run.sh xterm-256color $2 $marker"
    sleep 0.5
    tmux capture-pane -p -e -t gd:0.0 > "$work/cap-$1.esc" 2>/dev/null || true
    send_key q
    wait_file "$marker"
}
color_probe always always
color_probe never never
python3 - "$work/cap-always.esc" "$work/cap-never.esc" <<'PY' && ok "always emits colour, never emits none" || bad "always emits colour, never emits none"
import re, sys
def sgr(path):
    data = open(path, 'rb').read()
    return [s.decode('latin1') for s in re.findall(rb'\x1b\[[0-9;]*m', data)]
always, never = sgr(sys.argv[1]), sgr(sys.argv[2])
has_colour = lambda seqs: any(re.search(r'(?<![0-9])(3[0-8]|4[0-8]|9[0-7])(?![0-9])', s) for s in seqs)
sys.exit(0 if has_colour(always) and not has_colour(never) else 1)
PY

printf '\nlive-smoke: %s passed, %s failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
