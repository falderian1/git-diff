#!/bin/sh
# Live signal-restoration tests: kill a running git-diff with SIGTERM, SIGHUP,
# SIGINT and SIGQUIT inside a real tmux pty, and once in a real foot window,
# then verify the wrapper's `stty -g` before/after is unchanged and the exit
# status follows 128+signal.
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
work=$(mktemp -d "$base/git-diff-signal.XXXXXX")
repo=$work/repo
marker=$work/marker
sock=$work/tmux.sock

export LC_ALL=C
export GIT_CONFIG_GLOBAL=/dev/null
export GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=sig-test GIT_AUTHOR_EMAIL=sig@localhost
export GIT_COMMITTER_NAME=sig-test GIT_COMMITTER_EMAIL=sig@localhost

git init -q -b main "$repo"
printf 'one\n' >"$repo/a.txt"
git -C "$repo" add -A
git -C "$repo" commit -qm initial
printf 'two\n' >"$repo/a.txt"

pass=0
fail=0
ok() { pass=$((pass + 1)); printf 'PASS %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }
check() { label=$1; shift; if "$@"; then ok "$label"; else bad "$label"; fi; }

cleanup() {
    "$tmux_bin" -S "$sock" kill-server 2>/dev/null || true
    if [ -n "${foot_pid:-}" ]; then kill "$foot_pid" 2>/dev/null || true; fi
}
trap cleanup EXIT

cat >"$work/run.sh" <<EOF
#!/bin/bash
before=\$(stty -g)
"$bin" --no-config --color never "$repo"
rc=\$?
after=\$(stty -g)
if [ "\$before" = "\$after" ]; then s=restored; else s=broken; fi
printf 'RC=%s\nSTTY=%s\n' "\$rc" "\$s" >"$marker"
sleep 0.3
EOF
chmod +x "$work/run.sh"

# Drive one signal in a fresh tmux pty.
tmux_signal() { # signal expected_rc
    sig=$1
    expected=$2
    rm -f "$marker" "$sock"
    "$tmux_bin" -S "$sock" -f /dev/null new-session -d -s gd -x 100 -y 30 \
        "TERM=xterm-256color bash $work/run.sh"
    n=0
    while [ "$n" -lt 80 ]; do
        if "$tmux_bin" -S "$sock" capture-pane -p -t gd:0.0 2>/dev/null | grep -q 'SOURCE CONTROL'; then break; fi
        sleep 0.05
        n=$((n + 1))
    done
    pane=$("$tmux_bin" -S "$sock" display-message -p -t gd:0.0 '#{pane_pid}')
    app=$(pgrep -P "$pane" | head -1)
    if [ -z "$app" ]; then
        bad "SIG$sig app process found"
        "$tmux_bin" -S "$sock" kill-server 2>/dev/null || true
        return
    fi
    kill -"$sig" "$app"
    n=0
    while [ "$n" -lt 80 ]; do
        if [ -s "$marker" ] && grep -q '^STTY=' "$marker"; then break; fi
        sleep 0.05
        n=$((n + 1))
    done
    check "SIG$sig restores terminal" sh -c "grep -qx 'STTY=restored' '$marker'"
    check "SIG$sig exit status 128+$sig" sh -c "grep -qx 'RC=$expected' '$marker'"
    "$tmux_bin" -S "$sock" kill-server 2>/dev/null || true
}

tmux_signal TERM 143
tmux_signal HUP 129
tmux_signal INT 130
tmux_signal QUIT 131

# Same SIGTERM check inside a real foot window on the Wayland display.
cat >"$work/tmux.conf" <<'EOF'
set -g default-terminal "foot"
set -g status off
EOF
rm -f "$marker" "$sock"
"$foot_bin" --term=foot -T git-diff-signal-live -W 120x40 -d warning \
    -e "$tmux_bin" -S "$sock" -f "$work/tmux.conf" \
    new-session -s gd "bash $work/run.sh" >"$work/foot.log" 2>&1 &
foot_pid=$!
n=0
while [ "$n" -lt 80 ]; do
    if "$tmux_bin" -S "$sock" capture-pane -p -t gd:0.0 2>/dev/null | grep -q 'SOURCE CONTROL'; then break; fi
    if ! kill -0 "$foot_pid" 2>/dev/null; then break; fi
    sleep 0.05
    n=$((n + 1))
done
pane=$("$tmux_bin" -S "$sock" display-message -p -t gd:0.0 '#{pane_pid}' 2>/dev/null || true)
app=$(pgrep -P "$pane" 2>/dev/null | head -1 || true)
if [ -n "$app" ]; then
    kill -TERM "$app"
    n=0
    while [ "$n" -lt 80 ]; do
        if [ -s "$marker" ] && grep -q '^STTY=' "$marker"; then break; fi
        sleep 0.05
        n=$((n + 1))
    done
    check "foot SIGTERM restores terminal" sh -c "grep -qx 'STTY=restored' '$marker'"
    check "foot SIGTERM exit status 143" sh -c "grep -qx 'RC=143' '$marker'"
    n=0
    while [ "$n" -lt 60 ] && kill -0 "$foot_pid" 2>/dev/null; do sleep 0.05; n=$((n + 1)); done
    check "foot closes after signal" sh -c "! kill -0 '$foot_pid' 2>/dev/null"
    check "foot logged no errors" sh -c "! grep -qiE 'error|fatal|panic' '$work/foot.log'"
else
    bad "foot SIGTERM app process found"
    cat "$work/foot.log" 2>/dev/null || true
fi

printf 'signal-live: %d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
