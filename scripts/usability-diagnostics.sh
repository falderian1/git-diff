#!/usr/bin/env bash
# Telemetry-free diagnostics for a usability report. Prints local facts only:
# nothing is uploaded, and the user decides what to paste into an issue.
set -euo pipefail

repo="${1:-.}"
binary="${GIT_DIFF_BIN:-git-diff}"

section() { printf '\n== %s ==\n' "$1"; }

section "git-diff"
"$binary" --version 2>&1 || echo "git-diff not found on PATH"

section "git"
git --version

section "system"
uname -srm
printf 'TERM=%s\n' "${TERM:-unknown}"
printf 'COLORFGBG=%s\n' "${COLORFGBG:-unset}"
if [ -t 0 ] && [ -t 1 ]; then
  printf 'terminal=%s\n' "$(stty size 2>/dev/null || echo 'unknown')"
else
  echo "terminal=not a tty (headless)"
fi

section "repository"
git -C "$repo" rev-parse --is-inside-work-tree 2>/dev/null || echo "not a git repository"
git -C "$repo" status --short 2>/dev/null | head -5 || true

section "headless smoke"
"$binary" --frame --size 80x24 --no-config "$repo" >/dev/null 2>&1 \
  && echo "frame: ok (80x24)" || echo "frame: failed"

section "config"
config_dir="${XDG_CONFIG_HOME:-$HOME/.config}/git-diff"
if [ -f "$config_dir/config.toml" ]; then
  # Only non-secret presentation keys.
  grep -E '^(diff_layout|color|theme|mode|syntax|watch|focus|minimap|colorblind|sidebar_width)[[:space:]]*=' \
    "$config_dir/config.toml" || true
else
  echo "no settings file at $config_dir/config.toml"
fi
