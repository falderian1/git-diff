# Usability study

git-diff has no telemetry, analytics or automatic crash uploads. Usability
findings come from short, scripted sessions and invited feedback only.

## Session format (25 minutes)

Facilitator reads the task; participant thinks aloud; nobody hints unless the
participant is stuck for 60 seconds. Record whether the task succeeded, the
time taken, and the exact moment of confusion.

| # | Scenario | Success signal |
| --- | --- | --- |
| 1 | Review the working tree and open one changed file's diff | Diff opens with hunk navigation visible |
| 2 | Stage one hunk and discard another safely | Discard asks for confirmation; staging updates |
| 3 | Write and commit a change | Commit composer opens and commit completes |
| 4 | Find a past commit and copy its id | History or graph finds it; copy confirms in notice |
| 5 | Resolve one merge conflict and continue | Conflict side choice saves; blocker count reaches zero |

Run at least one session per release with a keyboard-only participant and one
mouse-only participant. Also test at `80x24` with `git-diff --frame --size
80x24 --no-config` and with the screen reader enabled in the GUI.

## Capturing a report

Run `scripts/usability-diagnostics.sh /path/to/repo`. It prints local version,
terminal and config facts only; inspect it before pasting. Include:

1. The scenario number and what you expected to happen.
2. What actually happened (screen text or a `--frame` capture).
3. Diagnostics output with any private paths removed.
4. Optional short recording, never recorded without consent.

File it with the "Usability feedback" issue template. No automated tracking is
sent by the application.
