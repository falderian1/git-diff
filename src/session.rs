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
    /// Commit selected in History/Graph, by oid so a refresh can find it again.
    pub selected_commit: Option<String>,
    pub zoomed: bool,
    /// Scroll offsets across restart for the places that keep one.
    pub diff_offset: usize,
    pub list_offset: usize,
    pub history_offset: usize,
    pub branches_offset: usize,
    pub stash_offset: usize,
    /// Unfinished commit message, restored across switches and restarts.
    pub draft_subject: Option<String>,
    pub draft_body: Option<String>,
    pub draft_coauthors: Option<String>,
    pub draft_signoff: bool,
    pub draft_amend: bool,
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

/// Repositories opened across sessions, most recent first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentRepos {
    pub repos: Vec<String>,
}

fn recent_path(explicit: Option<&Path>) -> Option<PathBuf> {
    crate::config::path(explicit).map(|config| config.with_file_name("repos.toml"))
}

pub fn load_recent(explicit: Option<&Path>) -> Vec<PathBuf> {
    let Some(path) = recent_path(explicit) else {
        return Vec::new();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| toml::from_str::<RecentRepos>(&text).ok())
        .map(|recent| recent.repos.into_iter().map(PathBuf::from).collect())
        .unwrap_or_default()
}

pub fn save_recent(explicit: Option<&Path>, repos: &[PathBuf]) -> Result<(), String> {
    let Some(path) = recent_path(explicit) else {
        return Ok(());
    };
    let recent = RecentRepos {
        repos: repos
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
    };
    let text = toml::to_string_pretty(&recent)
        .map_err(|err| format!("cannot render recent repositories ({err})"))?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {} ({err})", parent.display()))?;
    }
    std::fs::write(&path, text)
        .map_err(|err| format!("cannot write {} ({err})", path.display()))?;
    Ok(())
}

/// Move `path` to the front of the recent list (keeping at most 12 entries).
pub fn remember_recent(repos: &mut Vec<PathBuf>, path: PathBuf) {
    let canonical = std::fs::canonicalize(&path).unwrap_or(path);
    repos.retain(|existing| {
        let existing_canonical =
            std::fs::canonicalize(existing).unwrap_or_else(|_| existing.clone());
        existing_canonical != canonical
    });
    repos.insert(0, canonical);
    repos.truncate(12);
}

/// Open workspace tabs, in sidebar order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceTabs {
    pub tabs: Vec<String>,
}

fn workspace_path(explicit: Option<&Path>) -> Option<PathBuf> {
    crate::config::path(explicit).map(|config| config.with_file_name("workspace.toml"))
}

pub fn load_workspace(explicit: Option<&Path>) -> Vec<PathBuf> {
    let Some(path) = workspace_path(explicit) else {
        return Vec::new();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| toml::from_str::<WorkspaceTabs>(&text).ok())
        .map(|workspace| {
            workspace
                .tabs
                .into_iter()
                .map(|path| {
                    let path = PathBuf::from(path);
                    std::fs::canonicalize(&path).unwrap_or(path)
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn save_workspace(explicit: Option<&Path>, tabs: &[PathBuf]) -> Result<(), String> {
    let Some(path) = workspace_path(explicit) else {
        return Ok(());
    };
    let workspace = WorkspaceTabs {
        tabs: tabs
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
    };
    let text = toml::to_string_pretty(&workspace)
        .map_err(|err| format!("cannot render workspace tabs ({err})"))?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {} ({err})", parent.display()))?;
    }
    std::fs::write(&path, text)
        .map_err(|err| format!("cannot write {} ({err})", path.display()))?;
    Ok(())
}

/// Add `path` to the workspace tabs without duplicating or reordering it.
pub fn remember_workspace(tabs: &mut Vec<PathBuf>, path: PathBuf) {
    let canonical = std::fs::canonicalize(&path).unwrap_or(path);
    if tabs.iter().any(|existing| {
        let existing_canonical =
            std::fs::canonicalize(existing).unwrap_or_else(|_| existing.clone());
        existing_canonical == canonical
    }) {
        return;
    }
    tabs.push(canonical);
    tabs.truncate(12);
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
            ..Session::default()
        };
        let text = toml::to_string_pretty(&session).expect("session serialises");
        assert_eq!(toml::from_str::<Session>(&text).expect("parses"), session);
    }

    #[test]
    fn recent_repositories_round_trip_and_deduplicate() {
        let dir = std::env::temp_dir().join(format!("git-diff-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let config = dir.join("config.toml");
        let mut repos = vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")];
        remember_recent(&mut repos, PathBuf::from("/tmp/a"));
        assert_eq!(repos[0], PathBuf::from("/tmp/a"));
        assert_eq!(repos.len(), 2);
        save_recent(Some(&config), &repos).expect("save");
        assert_eq!(load_recent(Some(&config)), repos);
    }

    #[test]
    fn workspace_tabs_round_trip_and_deduplicate() {
        let dir = std::env::temp_dir().join(format!("git-diff-workspace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let config = dir.join("config.toml");
        let mut tabs = vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")];
        remember_workspace(&mut tabs, PathBuf::from("/tmp/b"));
        remember_workspace(&mut tabs, PathBuf::from("/tmp/c"));
        assert_eq!(
            tabs,
            vec![
                PathBuf::from("/tmp/a"),
                PathBuf::from("/tmp/b"),
                PathBuf::from("/tmp/c")
            ]
        );
        save_workspace(Some(&config), &tabs).expect("save");
        assert_eq!(load_workspace(Some(&config)), tabs);
    }
}
