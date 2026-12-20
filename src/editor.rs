//! Opening a file in the user's editor.
//!
//! This app is meant to sit next to an editor, not replace it: the diff says
//! *what* changed, and `e` hands the file to the editor at the line the cursor
//! is on. Editors disagree about how a line number is passed, so the argument
//! shape is chosen from the program name — helix takes `file:line`, the vi
//! family takes `+line file`, and anything else gets the bare path rather than
//! an argument it would mistake for a file name.

use std::path::Path;

/// The editor to run: `$GIT_DIFF_EDITOR`, then `$EDITOR`, then `$VISUAL`, then
/// `hx`. A value with arguments (`nvim -u NONE`) is split on whitespace.
pub fn editor() -> Vec<String> {
    for key in ["GIT_DIFF_EDITOR", "EDITOR", "VISUAL"] {
        if let Some(value) = std::env::var_os(key) {
            let value = value.to_string_lossy();
            let parts: Vec<String> = value
                .split_whitespace()
                .filter(|part| !part.is_empty())
                .map(str::to_owned)
                .collect();
            if !parts.is_empty() {
                return parts;
            }
        }
    }
    vec!["hx".to_owned()]
}

/// Names whose argument shape is known. A launcher in front (`-e hx`) is
/// skipped over when looking for the editor, so `alacritty -e hx` gets the same
/// `file:line` as `hx`.
const KNOWN: &[&str] = &[
    "hx",
    "helix",
    "vim",
    "nvim",
    "vi",
    "nano",
    "emacs",
    "emacsclient",
    "code",
    "code-insiders",
    "codium",
];

/// The argv for opening `path` at `line` — program first, no shell involved.
pub fn argv(editor: &[String], path: &str, line: Option<u32>) -> Vec<String> {
    let mut argv = editor.to_vec();
    let Some(program) = argv.first() else {
        return argv;
    };
    let name = argv
        .iter()
        .rev()
        .find_map(|token| {
            let name = Path::new(token)
                .file_name()
                .map(|name| name.to_string_lossy().to_ascii_lowercase())?;
            KNOWN.contains(&name.as_str()).then_some(name)
        })
        .unwrap_or_else(|| {
            Path::new(program)
                .file_name()
                .map(|name| name.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default()
        });

    match line {
        Some(line) if line > 0 => match name.as_str() {
            // `hx file:12` and `hx file:12:3`.
            "hx" | "helix" => argv.push(format!("{path}:{line}")),
            // `vim +12 file`, `nano +12,1 file`, `emacs +12 file`.
            "vim" | "nvim" | "vi" | "nano" | "emacs" | "emacsclient" => {
                argv.push(format!("+{line}"));
                argv.push(path.to_owned());
            }
            // `code --goto file:12` puts the cursor on the line.
            "code" | "code-insiders" | "codium" => {
                argv.push("--goto".to_owned());
                argv.push(format!("{path}:{line}"));
            }
            _ => argv.push(path.to_owned()),
        },
        _ => argv.push(path.to_owned()),
    }

    argv
}

/// Whether to hand the terminal over and wait, instead of launching the editor
/// beside this one. Off by default: on a tiling window manager the editor gets
/// its own tile, this app keeps running, and the watcher picks the file up when
/// it is saved.
pub fn suspend_requested() -> bool {
    std::env::var_os("GIT_DIFF_EDITOR_SUSPEND")
        .map(|value| {
            let value = value.to_string_lossy().to_ascii_lowercase();
            !value.is_empty() && value != "0" && value != "false" && value != "no"
        })
        .unwrap_or(false)
}

/// Editors launched in the background. Kept so `reap` can collect them when
/// they exit instead of leaving zombies for the life of the app.
static SPAWNED: std::sync::Mutex<Vec<std::process::Child>> = std::sync::Mutex::new(Vec::new());

/// Start the editor without waiting for it. Its output is discarded: anything
/// it printed would land in the middle of the screen this app is drawing.
pub fn spawn(argv: &[String]) -> Result<(), String> {
    let Some(program) = argv.first() else {
        return Err("no editor is configured".to_owned());
    };
    let child = std::process::Command::new(program)
        .args(&argv[1..])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|err| format!("could not run {program}: {err}"))?;
    if let Ok(mut children) = SPAWNED.lock() {
        children.push(child);
    }
    Ok(())
}

/// Collect finished background editors. Called once per tick; cheap when none
/// are running.
pub fn reap() {
    if let Ok(mut children) = SPAWNED.lock() {
        children.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
    }
}

/// The program name alone, for messages ("opened in hx").
pub fn name(editor: &[String]) -> String {
    editor
        .first()
        .map(|program| {
            Path::new(program)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| program.clone())
        })
        .unwrap_or_else(|| "editor".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(program: &str) -> Vec<String> {
        vec![program.to_owned()]
    }

    #[test]
    fn helix_takes_the_line_after_a_colon() {
        assert_eq!(
            argv(&editor("hx"), "src/main.rs", Some(12)),
            vec!["hx", "src/main.rs:12"]
        );
    }

    #[test]
    fn the_vi_family_takes_the_line_as_a_plus_argument() {
        assert_eq!(
            argv(&editor("nvim"), "src/main.rs", Some(12)),
            vec!["nvim", "+12", "src/main.rs"]
        );
    }

    #[test]
    fn code_takes_goto() {
        assert_eq!(
            argv(&editor("code"), "src/main.rs", Some(3)),
            vec!["code", "--goto", "src/main.rs:3"]
        );
    }

    #[test]
    fn an_unknown_editor_gets_only_the_path() {
        assert_eq!(
            argv(&editor("kak"), "src/main.rs", Some(12)),
            vec!["kak", "src/main.rs"]
        );
    }

    #[test]
    fn no_line_means_no_argument() {
        assert_eq!(argv(&editor("hx"), "a.txt", None), vec!["hx", "a.txt"]);
        assert_eq!(argv(&editor("vim"), "a.txt", None), vec!["vim", "a.txt"]);
    }

    #[test]
    fn a_full_path_to_the_program_still_matches() {
        assert_eq!(
            argv(&editor("/usr/bin/hx"), "a", Some(2)),
            vec!["/usr/bin/hx", "a:2"]
        );
    }

    #[test]
    fn a_terminal_launcher_keeps_the_editor_argument_shape() {
        let editor = vec!["alacritty".to_owned(), "-e".to_owned(), "hx".to_owned()];
        assert_eq!(
            argv(&editor, "a.rs", Some(9)),
            vec!["alacritty", "-e", "hx", "a.rs:9"]
        );
        let kitty = vec!["kitty".to_owned(), "nvim".to_owned()];
        assert_eq!(
            argv(&kitty, "a.rs", Some(9)),
            vec!["kitty", "nvim", "+9", "a.rs"]
        );
    }

    #[test]
    fn arguments_typed_into_the_variable_are_kept() {
        let editor = vec!["nvim".to_owned(), "-u".to_owned(), "NONE".to_owned()];
        assert_eq!(
            argv(&editor, "a", Some(1)),
            vec!["nvim", "-u", "NONE", "+1", "a"]
        );
        assert_eq!(name(&editor), "nvim");
    }
}
