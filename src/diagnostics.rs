//! Shared wording for failures and empty states.
//!
//! Every notice names the action, keeps the underlying git/IO error, and ends
//! with one next step so TUI and GUI tell the same story.

pub const REFRESH_HINT: &str = "r retries; run the git command in a terminal if it persists";
pub const WRITE_HINT: &str = "check the repository and retry; run the git command in a terminal if it persists";

/// Format an action failure with a concrete next step.
pub fn failure(action: &str, error: impl std::fmt::Display, hint: &str) -> String {
    format!("{action} failed: {error} — {hint}")
}

/// Format an action failure without a custom hint.
pub fn action_failed(action: &str, error: impl std::fmt::Display) -> String {
    failure(action, error, WRITE_HINT)
}

/// Empty working-tree message, with an action when a filter is hiding files.
pub fn empty_worktree(filtered: bool) -> &'static str {
    if filtered {
        "No files match this filter — Esc clears it"
    } else {
        "Working tree clean — nothing to review; r refreshes"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_keep_action_error_and_next_step() {
        let got = failure("refresh", "permission denied", REFRESH_HINT);
        assert_eq!(
            got,
            "refresh failed: permission denied — r retries; run the git command in a terminal if it persists"
        );
        assert_eq!(
            action_failed("blame", "not a git repository"),
            "blame failed: not a git repository — check the repository and retry; run the git command in a terminal if it persists"
        );
    }

    #[test]
    fn empty_states_name_the_way_out() {
        assert!(empty_worktree(false).contains("r refreshes"));
        assert!(empty_worktree(true).contains("Esc clears"));
    }
}
