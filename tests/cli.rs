//! CLI surface tests. The flags are a user-facing contract: scripts and the
//! `--frame` smoke check depend on them, so they are pinned here.

use clap::Parser;
use git_diff::cli::{Cli, ColorMode};

fn parse(args: &[&str]) -> Cli {
    Cli::try_parse_from(std::iter::once("git-diff").chain(args.iter().copied()))
        .unwrap_or_else(|err| panic!("args {args:?} should parse: {err}"))
}

#[test]
fn defaults_are_the_current_directory_and_auto_colour() {
    let cli = parse(&[]);
    assert_eq!(cli.path, std::path::PathBuf::from("."));
    assert_eq!(cli.color, None);
    assert!(!cli.frame);
    assert!(!cli.json);
    assert!(cli.keys.is_none());
}

#[test]
fn json_allows_key_replay_and_defaults_off() {
    let cli = parse(&["--json", "--keys", "2,j"]);
    assert!(cli.json);
    assert_eq!(cli.key_tokens(), vec!["2", "j"]);
}

#[test]
fn json_export_reports_repository_and_replays_keys() {
    use std::process::Command;

    let temp = tempfile::tempdir().expect("temp");
    let repo = temp.path().join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "git-diff tests"][..],
        &["config", "user.email", "tests@localhost"][..],
    ] {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(&repo)
                .status()
                .expect("git")
                .success()
        );
    }
    std::fs::write(repo.join("tracked.txt"), "one\n").expect("write");
    assert!(
        Command::new("git")
            .args(["add", "tracked.txt"])
            .current_dir(&repo)
            .status()
            .expect("git add")
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-q", "-m", "initial"])
            .current_dir(&repo)
            .status()
            .expect("git commit")
            .success()
    );
    std::fs::write(repo.join("tracked.txt"), "two\n").expect("write");
    std::fs::write(repo.join("scratch.txt"), "tmp\n").expect("write");

    let cli = Cli {
        path: repo.clone(),
        frame: false,
        json: true,
        keys: Some("2".to_owned()),
        color: Some(ColorMode::Never),
        no_syntax: true,
        config: None,
        no_config: true,
        repo: None,
        init: false,
        clone_url: None,
    };
    let exported = git_diff::render_json(&cli, git_diff::git::Repo::discover(&repo).unwrap())
        .expect("json export");
    let value: serde_json::Value = serde_json::from_str(&exported).expect("valid json");
    assert_eq!(value["repo"]["branch"], "main");
    assert_eq!(value["place"], "history");
    assert_eq!(value["counts"]["changes"], 1);
    assert_eq!(value["counts"]["untracked"], 1);
    assert_eq!(value["changes"][0]["path"], "tracked.txt");
    assert_eq!(value["history"]["commits"][0]["subject"], "initial");
    assert!(value["history"]["selected_commit"].is_string());
}

#[test]
fn path_and_frame_flags_parse() {
    let cli = parse(&[
        "/some/repo",
        "--frame",
        "--keys",
        "j,j,space",
        "--color",
        "never",
    ]);
    assert_eq!(cli.path, std::path::PathBuf::from("/some/repo"));
    assert!(cli.frame);
    assert_eq!(cli.key_tokens(), vec!["j", "j", "space"]);
    assert_eq!(cli.color, Some(ColorMode::Never));
}

#[test]
fn keys_require_frame() {
    // A key replay in interactive mode would have no meaning; reject it instead
    // of silently ignoring the flag.
    let err = Cli::try_parse_from(["git-diff", "--keys", "j"]).expect_err("must be rejected");
    assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
}

#[test]
fn removed_layout_flag_is_rejected() {
    let err = Cli::try_parse_from(["git-diff", "--layout", "tree"])
        .expect_err("the obsolete tree layout flag must not parse");
    assert_eq!(err.kind(), clap::error::ErrorKind::UnknownArgument);
}

#[test]
fn no_syntax_flag_is_accepted() {
    let cli = Cli::try_parse_from(["git-diff", "--no-syntax"]).expect("flag should parse");
    assert!(cli.no_syntax);
    let cli = Cli::try_parse_from(["git-diff"]).expect("defaults should parse");
    assert!(!cli.no_syntax);
}

#[test]
fn outside_a_repo_opens_the_last_remembered_repository() {
    use std::process::Command;

    let temp = tempfile::tempdir().expect("temp");
    let repo = temp.path().join("remembered");
    let outside = temp.path().join("outside");
    std::fs::create_dir_all(&repo).expect("repo dir");
    std::fs::create_dir_all(&outside).expect("outside dir");
    let ok = Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(&repo)
        .status()
        .expect("git init")
        .success();
    assert!(ok, "git init should succeed");

    let config = temp.path().join("config.toml");
    let canonical = std::fs::canonicalize(&repo).unwrap();
    git_diff::session::save_recent(Some(&config), std::slice::from_ref(&canonical))
        .expect("save recent");

    let cli = Cli {
        path: outside,
        frame: false,
        json: false,
        keys: None,
        color: None,
        no_syntax: false,
        config: Some(config.clone()),
        no_config: false,
        repo: None,
        init: false,
        clone_url: None,
    };
    let found = git_diff::resolve_repo(&cli).expect("fallback to last repo");
    assert_eq!(std::fs::canonicalize(found.workdir()).unwrap(), canonical);

    // From inside a repository, the current one always wins over the list.
    let cli_inside = Cli { path: repo, ..cli };
    let current = git_diff::resolve_repo(&cli_inside).expect("current repo");
    assert_eq!(std::fs::canonicalize(current.workdir()).unwrap(), canonical);
}

#[test]
fn lifecycle_flags_parse_and_reject_conflicts() {
    let cli = parse(&["--repo", "/tmp/example", "--init"]);
    assert_eq!(cli.repo, Some(std::path::PathBuf::from("/tmp/example")));
    assert!(cli.init);
    assert!(cli.clone_url.is_none());

    let cli = parse(&["--clone", "https://example.test/repo.git", "target"]);
    assert_eq!(
        cli.clone_url.as_deref(),
        Some("https://example.test/repo.git")
    );
    assert_eq!(cli.path, std::path::PathBuf::from("target"));

    let err = Cli::try_parse_from(["git-diff", "--init", "--clone", "url"])
        .expect_err("init and clone conflict");
    assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
}

#[test]
fn init_and_clone_prepare_a_repository() {
    let temp = tempfile::tempdir().expect("temp");
    let init_target = temp.path().join("new-repo");
    let cli = Cli {
        path: init_target.clone(),
        frame: true,
        json: false,
        keys: None,
        color: Some(ColorMode::Never),
        no_syntax: true,
        config: None,
        no_config: true,
        repo: None,
        init: true,
        clone_url: None,
    };
    let repo = git_diff::resolve_repo(&cli).expect("init should create a repo");
    assert_eq!(repo.workdir().file_name().unwrap(), "new-repo");

    let source = temp.path().join("source");
    std::fs::create_dir_all(&source).expect("source dir");
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "git-diff tests"][..],
        &["config", "user.email", "tests@localhost"][..],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&source)
                .status()
                .expect("git")
                .success()
        );
    }
    std::fs::write(source.join("tracked.txt"), "clone me\n").expect("write");
    assert!(
        std::process::Command::new("git")
            .args(["add", "."])
            .current_dir(&source)
            .status()
            .expect("git add")
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args(["commit", "-q", "-m", "initial"])
            .current_dir(&source)
            .status()
            .expect("git commit")
            .success()
    );
    let target = temp.path().join("cloned");
    let cli = Cli {
        path: temp.path().join("does-not-exist"),
        frame: true,
        json: false,
        keys: None,
        color: Some(ColorMode::Never),
        no_syntax: true,
        config: None,
        no_config: true,
        repo: Some(source.clone()),
        init: false,
        clone_url: None,
    };
    let overridden = git_diff::resolve_repo(&cli).expect("--repo should override PATH");
    assert_eq!(
        std::fs::canonicalize(overridden.workdir()).unwrap(),
        std::fs::canonicalize(&source).unwrap()
    );
    let cli = Cli {
        path: target.clone(),
        frame: true,
        json: false,
        keys: None,
        color: Some(ColorMode::Never),
        no_syntax: true,
        config: None,
        no_config: true,
        repo: None,
        init: false,
        clone_url: Some(source.to_string_lossy().into_owned()),
    };
    let repo = git_diff::resolve_repo(&cli).expect("clone should create a repo");
    assert_eq!(
        std::fs::canonicalize(repo.workdir()).unwrap(),
        std::fs::canonicalize(&target).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(target.join("tracked.txt")).expect("cloned file"),
        "clone me\n"
    );
}
