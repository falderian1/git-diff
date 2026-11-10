# Packaging

Two Arch packages, deliberately: most people should never install a Rust
toolchain to run a TUI.

| Package | What it installs | Toolchain needed by the user |
|---|---|---|
| `git-diff-bin` (AUR) | the static musl binary from the GitHub release | no |
| `git-diff` (AUR) | the same binary, compiled on the user's machine | `rust` as `makedepends`, removable afterwards |

`packaging/arch/PKGBUILD` is the source recipe, `packaging/aur/git-diff-bin/PKGBUILD`
the prebuilt one. The two directories differ only in `source=`: one points at the
tag tarball, the other at release assets plus their `.sha256` files.

## Releasing

1. Bump `version` in `Cargo.toml`, `pkgver` in both PKGBUILDs, and the header of
   `docs/git-diff.1`.
2. `cargo test --locked && cargo test --locked --no-default-features`.
3. Commit, then tag: `git tag -a v0.1.0 -m "v0.1.0"` and push the tag. The
   `release` workflow builds both musl targets, asserts each binary is static
   (`ldd` must say "not a dynamic executable") and under 9 MB, and attaches
   `git-diff-<version>-<target>.tar.gz` (binary, man page, LICENSE) plus its
   sha256 to the release.
4. Fill the two `sha256sums` in each PKGBUILD from those files, run
   `makepkg --printsrcinfo > .SRCINFO` in each directory, and push to the AUR.

`sha256sums=('SKIP')` in the checked-in files is a placeholder: a package that
verifies nothing would let a tampered download through, so it must be replaced
before publishing.

If a musl build ever fails on the aarch64 leg, the cause is almost always the
cross linker: the workflow sets `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER`
to `aarch64-linux-gnu-gcc` and needs `gcc-aarch64-linux-gnu` for it.
