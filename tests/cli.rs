//! CLI surface tests. The flags are a user-facing contract: scripts and the
//! `--frame` smoke check depend on them, so they are pinned here.

use clap::Parser;
use git_diff::cli::{Cli, ColorMode, Layout};

fn parse(args: &[&str]) -> Cli {
    Cli::try_parse_from(std::iter::once("git-diff").chain(args.iter().copied()))
        .unwrap_or_else(|err| panic!("args {args:?} should parse: {err}"))
}

#[test]
fn defaults_are_the_current_directory_flat_and_auto_colour() {
    let cli = parse(&[]);
    assert_eq!(cli.path, std::path::PathBuf::from("."));
    assert_eq!(cli.layout, Layout::Flat);
    assert_eq!(cli.color, ColorMode::Auto);
    assert!(!cli.frame);
    assert!(cli.keys.is_none());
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
    assert_eq!(cli.color, ColorMode::Never);
}

#[test]
fn tree_layout_is_accepted_now_even_though_it_renders_flat() {
    // Scripts written against the M1 plan must not fail today.
    assert_eq!(parse(&["--layout", "tree"]).layout, Layout::Tree);
}

#[test]
fn keys_require_frame() {
    // A key replay in interactive mode would have no meaning; reject it instead
    // of silently ignoring the flag.
    let err = Cli::try_parse_from(["git-diff", "--keys", "j"]).expect_err("must be rejected");
    assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
}

#[test]
fn unknown_layout_is_an_error() {
    let err = Cli::try_parse_from(["git-diff", "--layout", "grid"]).expect_err("must be rejected");
    assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
}

#[test]
fn no_syntax_flag_is_accepted() {
    let cli = Cli::try_parse_from(["git-diff", "--no-syntax"]).expect("flag should parse");
    assert!(cli.no_syntax);
    let cli = Cli::try_parse_from(["git-diff"]).expect("defaults should parse");
    assert!(!cli.no_syntax);
}
