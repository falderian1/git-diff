# Maintainer: git-diff contributors
# Prebuilt package: installs the Codeberg release archive built by Woodpecker.
# Source build recipe lives in PKGBUILD.source:
#
#   makepkg -si -p PKGBUILD.source

pkgname=git-diff
pkgver=0.1.0
pkgrel=7
pkgdesc='Git SCM in the terminal: diffs, staging, graph, conflict resolver (prebuilt)'
arch=('x86_64')
url='https://codeberg.org/falderian/git-diff'
license=('MIT')
depends=('git')
provides=('git-diff')
conflicts=('git-diff-bin')
options=('!strip' '!debug')

_asset="git-diff-$pkgver-x86_64.tar.gz"
_url="https://codeberg.org/falderian/git-diff/releases/download/v$pkgver"
source=("$_url/$_asset" "$_url/$_asset.sha256")
sha256sums=('SKIP' 'SKIP')

prepare() {
  cd "$srcdir"
  sha256sum -c "$_asset.sha256"
}

package() {
  cp -a "$srcdir/${_asset%.tar.gz}/." "$pkgdir/"
}
