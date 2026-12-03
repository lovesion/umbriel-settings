# Maintainer: lovesion <lovesion@mismiaow.icu>
pkgbase=umbriel-settings
pkgname=('umbriel-settings' 'umbriel-settings-tui')
pkgver=0.1.0
pkgrel=2
pkgdesc="Settings editor for the Umbriel Wayland compositor (GTK4 GUI and terminal UI)"
arch=('x86_64')
url="https://github.com/lovesion/umbriel-settings"
license=('MIT')
makedepends=('cargo' 'rust' 'pkgconf')
source=("$url/archive/v$pkgver/$pkgbase-$pkgver.tar.gz")
sha256sums=('9342b0be85eb6181fb8442eb51e522556f29e2ec8a38d6129f26f835345d078e')

build() {
  cd "$pkgbase-$pkgver"
  export CARGO_TARGET_DIR="$srcdir/target"
  cargo build --release --locked
}

check() {
  cd "$pkgbase-$pkgver"
  export CARGO_TARGET_DIR="$srcdir/target"
  cargo test --locked --workspace
}

package_umbriel-settings() {
  pkgdesc="Settings editor for the Umbriel Wayland compositor (GTK4 GUI)"
  depends=('gtk4' 'libadwaita' 'glibc')

  cd "$pkgbase-$pkgver"
  install -Dm755 "$srcdir/target/release/umbriel-settings" "$pkgdir/usr/bin/umbriel-settings"
  install -Dm644 data/umbriel-settings.desktop "$pkgdir/usr/share/applications/umbriel-settings.desktop"
  install -Dm644 data/umbriel-settings.svg "$pkgdir/usr/share/icons/hicolor/scalable/apps/umbriel-settings.svg"
  install -Dm644 LICENSE "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
  install -Dm644 docs/试用说明.md "$pkgdir/usr/share/doc/$pkgname/README.zh_CN.md"
}

package_umbriel-settings-tui() {
  pkgdesc="Settings editor for the Umbriel Wayland compositor (terminal UI)"
  depends=('glibc')

  cd "$pkgbase-$pkgver"
  install -Dm755 "$srcdir/target/release/umbriel-settings-tui" "$pkgdir/usr/bin/umbriel-settings-tui"
  install -Dm644 LICENSE "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
  install -Dm644 docs/试用说明.md "$pkgdir/usr/share/doc/$pkgname/README.zh_CN.md"
}
