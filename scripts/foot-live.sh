#!/bin/sh
# Real foot terminal session: opens a foot window on the available Wayland
# display, runs git-diff inside tmux (with TERM=foot) so keys and pty resizes
# can be driven, and checks rendering content, resize, quit and terminal
# restoration. Scratch files live under ${GIT_DIFF_TEST_TMP:-/tmp/opencode}.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
bin=${1:-"$here/target/release/git-diff"}
case "$bin" in
/*) ;;
*) bin=$(CDPATH= cd -- "$(dirname -- "$bin")" && pwd)/$(basename -- "$bin") ;;
esac
tmux_bin=/usr/sbin/tmux
foot_bin=/usr/sbin/foot
base=${GIT_DIFF_TEST_TMP:-/tmp/opencode}
mkdir -p "$base"
work=$(mktemp -d "$base/git-diff-foot.XXXXXX")
repo=$work/repo
sock=$work/tmux.sock
marker=$work/marker
foot_log=$work/foot.log

export LC_ALL=C
export GIT_CONFIG_GLOBAL=/dev/null
export GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=foot-test GIT_AUTHOR_EMAIL=foot@localhost
export GIT_COMMITTER_NAME=foot-test GIT_COMMITTER_EMAIL=foot@localhost
export TMPDIR="$work"

sh "$here/scripts/demo-repo.sh" "$repo" >/dev/null 2>&1

pass=0
fail=0
ok() { pass=$((pass + 1)); printf 'PASS %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }
check() { label=$1; shift; if "$@"; then ok "$label"; else bad "$label"; fi; }

tmux() { "$tmux_bin" -S "$sock" "$@"; }
session="foot-gd-$$"
cleanup() {
    tmux kill-server 2>/dev/null || true
    if [ -n "${foot_pid:-}" ]; then kill "$foot_pid" 2>/dev/null || true; fi
}
trap cleanup EXIT

cat >"$work/tmux.conf" <<'EOF'
set -g default-terminal "foot"
set -g status off
set -g history-limit 100
EOF

cat >"$work/run.sh" <<EOF
#!/bin/bash
before=\$(stty -g)
printf 'TERM=%s\n' "\$TERM" >"$marker"
"$bin" --no-config --color always "$repo"
rc=\$?
after=\$(stty -g)
printf 'TERM=%s\nRC=%s\n' "\$TERM" "\$rc" >"$marker"
if [ "\$before" = "\$after" ]; then echo STTY=restored >>"$marker"; else echo STTY=broken >>"$marker"; fi
EOF
chmod +x "$work/run.sh"

send_key() { tmux send-keys -t gd:0.0 "$1"; }
cap() { tmux capture-pane -p -t gd:0.0 2>/dev/null || true; }
wait_for() {
    n=0
    while [ "$n" -lt 80 ]; do
        if cap | grep -qE "$1"; then return 0; fi
        sleep 0.05
        n=$((n + 1))
    done
    return 1
}
screen_test() { cap | grep -qE "$1"; }

# Launch foot on the real Wayland display; it runs tmux which runs git-diff.
"$foot_bin" --term=foot -T git-diff-foot-live -W 120x40 -d warning \
    -e "$tmux_bin" -S "$sock" -f "$work/tmux.conf" \
    new-session -s gd "bash $work/run.sh" >"$foot_log" 2>&1 &
foot_pid=$!

started=0
n=0
while [ "$n" -lt 80 ]; do
    if wait_for 'SOURCE CONTROL'; then started=1; break; fi
    if ! kill -0 "$foot_pid" 2>/dev/null; then break; fi
    n=$((n + 1))
done
check "foot session starts git-diff" test "$started" = 1
if [ "$started" != 1 ]; then
    echo "foot log:"; cat "$foot_log" 2>/dev/null || true
    echo "capture:"; cap | head -10
    printf 'foot-live: %d passed, %d failed\n' "$pass" "$fail"
    exit 1
fi

check "app TERM is foot" sh -c "grep -q '^TERM=foot$' '$marker'"
check "worktree sections render" screen_test 'STAGED CHANGES'
check "changes section renders" screen_test 'CHANGES'
check "untracked row renders" screen_test 'Untracked.txt'

before_move=$(cap | md5sum)
send_key j
sleep 0.25
after_move=$(cap | md5sum)
check "j changes the list and preview" test "$before_move" != "$after_move"
send_key Enter
sleep 0.3
check "Enter opens patch pane" screen_test 'tab list'
send_key Tab
sleep 0.2
check "Tab returns keys to list" screen_test 'resolve, stage|space stage'
send_key Tab
sleep 0.2
check "Tab moves keys back to patch" screen_test 'tab list'

# Resize the pty inside tmux (foot session stays live) and verify redraw.
tmux set-option -g window-size manual
tmux resize-window -t 0 -x 90 -y 25
sleep 0.4
dims=$(tmux display-message -p -t gd:0.0 '#{pane_width}x#{pane_height}')
check "resize changes pty to 90x25" test "$dims" = "90x25"
check "screen still shows app chrome after resize" screen_test 'SOURCE CONTROL|Cargo.toml|main-demo'
tmux resize-window -t 0 -x 120 -y 40
sleep 0.3
dims=$(tmux display-message -p -t gd:0.0 '#{pane_width}x#{pane_height}')
check "resize back to 120x40" test "$dims" = "120x40"

send_key Escape
sleep 0.2
send_key 5
sleep 0.3
check "5 opens merge resolver" screen_test 'resolve conflict.txt'
send_key Escape
sleep 0.2
check "Esc leaves resolver for changes" screen_test 'SOURCE CONTROL'

send_key q
n=0
while [ "$n" -lt 80 ]; do
    if [ -f "$marker" ] && grep -q '^STTY=' "$marker"; then break; fi
    sleep 0.05
    n=$((n + 1))
done
check "app exits with code 0" sh -c "grep -q '^RC=0$' '$marker'"
check "terminal stty restored" sh -c "grep -q '^STTY=restored$' '$marker'"
# foot closes once its tmux client exits.
n=0
while [ "$n" -lt 60 ] && kill -0 "$foot_pid" 2>/dev/null; do sleep 0.05; n=$((n + 1)); done
check "foot window closes after quit" sh -c "! kill -0 '$foot_pid' 2>/dev/null"
check "foot logged no errors" sh -c "! grep -qiE 'error|fatal|panic' '$foot_log'"

printf 'foot-live: %d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
