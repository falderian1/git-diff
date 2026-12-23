# Packaging

Three recipes. The root `PKGBUILD` installs the checkout you are standing in —
that is the one that works before anything is tagged or pushed; the two AUR
recipes under `packaging/` are for publishing.

Two *published* Arch packages, deliberately: most people should never install a
Rust toolchain to run a TUI.

| Package | What it installs | Toolchain needed by the user |
|---|---|---|
| `git-diff-bin` (AUR) | the static musl binary from the GitHub release | no |
| `git-diff` (AUR) | the same binary, compiled on the user's machine | `rust` as `makedepends`, removable afterwards |

The source package recipes also build `git-diff-gui` and install its
`git-diff-gui.desktop` launcher plus icon, so `makepkg -sif` from the repository
root puts both the terminal app and the desktop entry in place.

### Install what is in front of you

```sh
cd /path/to/git-diff
makepkg -si          # -i needs sudo; without it you only get the .pkg.tar.zst
# or with yay:
yay -Bi /path/to/git-diff
```

Tests are not run by `makepkg` (they compile every test binary in release
mode and made local installs take minutes); run `cargo test` yourself or let
CI do it. The result is linked statically (`-C target-feature=+crt-static` against the
host libc, no musl toolchain needed), so `ldd` reports "statically linked" and
the installed binary does not care which glibc the machine has. Two things in
`makepkg.conf` break that link and are handled in the recipe:

- `RUSTFLAGS` from `makepkg.conf` would discard `+crt-static`, so the recipe sets
  its own.
- `-flto=auto` is added to `CFLAGS` **and** `LDFLAGS`; oniguruma is C code linked
  into a static binary, and with LTO on both halves its symbols vanish at link
  time (`undefined symbol: onig_new`). Hence `options=('!lto')`.
- A plain build and a static build must not share a target directory: cargo keys
  build-script output by its inputs, not by `RUSTFLAGS`, so the second build
  reuses the first one's link flags and fails the same way. The recipe builds
  into `target/pkg-static`.

### One naming detail

Our man page installs as `man1/git-diff-tui.1`, not `man1/git-diff.1`. The `git`
package owns `/usr/share/man/man1/git-diff.1.gz` (git's own `git diff` manual),
and pacman refuses to install over a file another package owns — that is exactly
what stopped the first `makepkg -si`. The binary is still `git-diff`; only the
page is named `git-diff-tui`, so `man git-diff-tui` reads ours and `man git-diff`
keeps meaning git's.

### The published recipes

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
