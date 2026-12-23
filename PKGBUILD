# Maintainer: git-diff contributors
# Local package: builds the checkout you are standing in, so `makepkg -si` works
# from the repository root before any tag, remote or release exists. The AUR
# recipes under packaging/ are the published ones.
#
#   makepkg -si
#
# The binary is linked statically (-C target-feature=+crt-static against the
# host's own libc), so the installed program does not depend on a glibc version:
# `ldd` reports "statically linked". That is the property the release workflow
# gates musl builds on, reached here without a musl toolchain.

pkgname=git-diff
pkgver=0.1.0
pkgrel=6
pkgdesc='Git SCM in the terminal and light desktop GUI: diffs, staging, graph, conflict resolver'
arch=('x86_64' 'aarch64')
url='https://github.com/ranxianglei/git-diff'
license=('MIT')
depends=('git' 'libglvnd' 'libx11' 'libxcursor' 'libxi' 'libxrandr' 'libxkbcommon' 'wayland')
makedepends=('rust')
provides=('git-diff')
conflicts=('git-diff-bin')
# Arch's makepkg.conf adds -flto=auto to CFLAGS *and* LDFLAGS. oniguruma is C
# compiled and linked straight into the static binary, and with LTO in both
# halves the archive's symbols disappear at link time ("undefined symbol:
# onig_new"). Turning LTO off is the fix; rustc still LTOs our own code via
# `lto = "fat"` in Cargo.toml.
options=('!debug' '!lto')

# makepkg defaults SOURCE_DATE_EPOCH to "now", which makes the cc-rs build
# script for onig_sys rerun and rebuild syntect on every package build. Pin it
# to the checkout's last commit time so cargo's cache stays valid.
if git -C "$startdir" rev-parse >/dev/null 2>&1; then
  SOURCE_DATE_EPOCH=$(git -C "$startdir" log -1 --format=%ct 2>/dev/null || echo 0)
fi

source=()

# The checkout is the repository root, where this PKGBUILD lives.
_root="$startdir"

# Keep makepkg's build/src/pkg directories under target/ instead of the repo
# root: the root already holds the Rust src/ tree and cargo outputs.
if [[ -z ${BUILDDIR:-} || $BUILDDIR == "$startdir" ]]; then
  BUILDDIR="$startdir/target/makepkg"
fi

build() {
  cd "$_root"

  # Two separate target directories, on purpose. Cargo keys a build script's
  # output by its inputs, not by RUSTFLAGS, so a plain build and a static build
  # sharing one directory reuse the wrong `cargo:rustc-link-*` flags — the
  # symptom is `ld: undefined symbol: onig_new` at link time. A directory that
  # only ever sees static builds has no such history.
  # `--target` is also required: without it RUSTFLAGS would apply to the
  # proc-macro and build-script units, which cannot be static PIE.
  CARGO_TARGET_DIR="target/pkg-static" \
    RUSTFLAGS="-C target-feature=+crt-static" \
    cargo build --release --locked --target "$(rustc -vV | sed -n 's/^host: //p')" --bin git-diff

  # The desktop GUI links against the user's windowing/GL stack, so keep it
  # dynamic in its own target directory rather than statically glibc-linked.
  CARGO_TARGET_DIR="target/pkg-gui" \
    CARGO_PROFILE_RELEASE_LTO="thin" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
    cargo build --release --locked --features gui --bin git-diff-gui
}

package() {
  local host
  host="$(rustc -vV | sed -n 's/^host: //p')"
  cd "$_root"
  install -Dm755 "target/pkg-static/$host/release/git-diff" "$pkgdir/usr/bin/git-diff"
  install -Dm755 "target/pkg-gui/release/git-diff-gui" "$pkgdir/usr/bin/git-diff-gui"
  install -Dm644 packaging/git-diff-gui.desktop "$pkgdir/usr/share/applications/git-diff-gui.desktop"
  install -Dm644 packaging/git-diff-gui.svg "$pkgdir/usr/share/icons/hicolor/scalable/apps/git-diff-gui.svg"
  # `man git-diff` belongs to git itself (the `git` package owns that page),
  # so ours installs as git-diff-tui.1.
  install -Dm644 docs/git-diff.1 "$pkgdir/usr/share/man/man1/git-diff-tui.1"
  install -Dm644 LICENSE "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
  install -Dm644 completions/git-diff.bash "$pkgdir/usr/share/bash-completion/completions/git-diff"
  install -Dm644 completions/_git-diff "$pkgdir/usr/share/zsh/site-functions/_git-diff"
  install -Dm644 completions/git-diff.fish "$pkgdir/usr/share/fish/vendor_completions.d/git-diff.fish"
}
