//! CLI surface tests. The flags are a user-facing contract: scripts and the
//! `--frame` smoke check depend on them, so they are pinned here.

use clap::Parser;
use git_diff::cli::{Chrome, Cli, ColorMode, FrameStyle, Layout, WorktreeStructure};

fn parse(args: &[&str]) -> Cli {
    Cli::try_parse_from(std::iter::once("git-diff").chain(args.iter().copied()))
        .unwrap_or_else(|err| panic!("args {args:?} should parse: {err}"))
}

#[test]
fn defaults_are_the_current_directory_flat_and_auto_colour() {
    let cli = parse(&[]);
    assert_eq!(cli.path, std::path::PathBuf::from("."));
    assert_eq!(cli.layout, None);
    assert_eq!(cli.structure, None);
    assert_eq!(cli.chrome, None);
    assert_eq!(cli.frame_style, None);
    assert_eq!(cli.color, None);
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
    assert_eq!(cli.color, Some(ColorMode::Never));
}

#[test]
fn tree_layout_is_accepted_now_even_though_it_renders_flat() {
    // Scripts written against the M1 plan must not fail today.
    assert_eq!(parse(&["--layout", "tree"]).layout, Some(Layout::Tree));
}

#[test]
fn structure_is_accepted_as_a_one_off_override() {
    let cli = parse(&["--structure", "stacked-workbench"]);
    assert_eq!(cli.structure, Some(WorktreeStructure::StackedWorkbench));
    for (flag, value) in [
        ("classic", WorktreeStructure::Classic),
        ("section-rail", WorktreeStructure::SectionRail),
        ("horizontal-band", WorktreeStructure::HorizontalBand),
    ] {
        assert_eq!(parse(&["--structure", flag]).structure, Some(value));
    }
    assert_eq!(parse(&[]).structure, None);
}

#[test]
fn chrome_is_accepted_as_a_one_off_override() {
    assert_eq!(parse(&["--chrome", "ledger"]).chrome, Some(Chrome::Ledger));
    assert_eq!(
        parse(&["--chrome", "breadcrumb"]).chrome,
        Some(Chrome::Breadcrumb)
    );
    assert_eq!(
        parse(&["--chrome", "signal-deck"]).chrome,
        Some(Chrome::SignalDeck)
    );
    assert_eq!(parse(&[]).chrome, None);
}

#[test]
fn an_unknown_chrome_is_an_error() {
    let err =
        Cli::try_parse_from(["git-diff", "--chrome", "sideways"]).expect_err("must be rejected");
    assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
}

#[test]
fn frame_style_is_accepted_as_a_one_off_override() {
    assert_eq!(
        parse(&["--frame-style", "tight"]).frame_style,
        Some(FrameStyle::Tight)
    );
    assert_eq!(
        parse(&["--frame-style", "line"]).frame_style,
        Some(FrameStyle::Hairline)
    );
    assert_eq!(
        parse(&["--frame-style", "air"]).frame_style,
        Some(FrameStyle::Spaced)
    );
    assert_eq!(
        parse(&["--frame-style", "heavy"]).frame_style,
        Some(FrameStyle::Heavy)
    );
    assert_eq!(parse(&[]).frame_style, None);
}

#[test]
fn an_unknown_frame_style_is_an_error() {
    let err = Cli::try_parse_from(["git-diff", "--frame-style", "sideways"])
        .expect_err("must be rejected");
    assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
}

#[test]
fn an_unknown_structure_is_an_error() {
    let err =
        Cli::try_parse_from(["git-diff", "--structure", "sideways"]).expect_err("must be rejected");
    assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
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
