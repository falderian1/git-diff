//! Where the cursor was on the last visit, per repository.
//!
//! Settings describe *how* the app works; a session describes *where* the user
//! left off. It lives beside `config.toml`, is written once on quit, and is
//! ignored by `--frame` and `--no-config` so screenshots and tests cannot leave
//! a state file that changes the next run.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::app::{Group, Place};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// The worktree this state belongs to; a state from another repo is ignored.
    pub repo: String,
    pub place: Option<Place>,
    /// A path survives a refresh that renumbers the rows; an index does not.
    pub selected_path: Option<String>,
    /// The section the cursor was in; older sessions omit it.
    pub selected_group: Option<Group>,
    pub filter: String,
    pub open_diff: Option<String>,
    pub staged: bool,
    pub diff_row: usize,
}

fn path(explicit: Option<&Path>) -> Option<PathBuf> {
    crate::config::path(explicit).map(|config| config.with_file_name("session.toml"))
}

fn repo_key(repo: &str) -> String {
    // FNV-1a: short, stable across runs and platforms, no dependency needed.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in repo.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Per-repository session file, so opening a second repository does not
/// overwrite the first one's cursor and place.
fn path_for(explicit: Option<&Path>, repo: &str) -> Option<PathBuf> {
    crate::config::path(explicit)
        .map(|config| config.with_file_name(format!("session-{}.toml", repo_key(repo))))
}

fn read(path: &Path) -> Session {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text).unwrap_or_default(),
        Err(_) => Session::default(),
    }
}

fn write(path: &Path, session: &Session) -> Result<(), String> {
    let text = toml::to_string_pretty(session)
        .map_err(|err| format!("cannot render session state ({err})"))?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {} ({err})", parent.display()))?;
    }
    let temporary = path.with_extension(format!("toml.tmp.{}", std::process::id()));
    std::fs::write(&temporary, text)
        .map_err(|err| format!("cannot write {} ({err})", temporary.display()))?;
    std::fs::rename(&temporary, path)
        .map_err(|err| format!("cannot replace {} ({err})", path.display()))?;
    Ok(())
}

pub fn load(explicit: Option<&Path>) -> Session {
    let Some(path) = path(explicit) else {
        return Session::default();
    };
    read(&path)
}

pub fn save(explicit: Option<&Path>, session: &Session) -> Result<PathBuf, String> {
    let Some(path) = path(explicit) else {
        return Err("no config directory (set HOME or XDG_CONFIG_HOME)".to_owned());
    };
    write(&path, session)?;
    Ok(path)
}

/// Load this repository's session; fall back to the legacy single-slot file
/// when it belongs to the same repository.
pub fn load_for(explicit: Option<&Path>, repo: &str) -> Session {
    if let Some(path) = path_for(explicit, repo) {
        if path.exists() {
            return read(&path);
        }
        let legacy = load(explicit);
        if legacy.repo == repo {
            return legacy;
        }
    }
    Session::default()
}

/// Save this repository's session, updating the legacy file as well so older
/// builds and single-repo callers keep working.
pub fn save_for(explicit: Option<&Path>, repo: &str, session: &Session) -> Result<PathBuf, String> {
    let Some(path) = path_for(explicit, repo) else {
        return Err("no config directory (set HOME or XDG_CONFIG_HOME)".to_owned());
    };
    write(&path, session)?;
    let legacy = path.with_file_name("session.toml");
    // The per-repo file is the source of truth; the legacy mirror failing must
    // not make the save look broken.
    let _ = write(&legacy, session);
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_round_trips_through_toml() {
        let session = Session {
            repo: "/src/demo".to_owned(),
            place: Some(Place::History),
            selected_path: Some("src/main.rs".to_owned()),
            selected_group: Some(Group::Changes),
            filter: "main".to_owned(),
            open_diff: Some("src/main.rs".to_owned()),
            staged: false,
            diff_row: 12,
        };
        let text = toml::to_string_pretty(&session).expect("session serialises");
        assert_eq!(toml::from_str::<Session>(&text).expect("parses"), session);
    }
}
