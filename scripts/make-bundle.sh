#!/usr/bin/env bash
# Builds both interfaces in release mode on Linux and packs two archives into ./dist/:
#   umbriel-settings-<version>-x86_64-linux.tar.gz   ready-to-run programs and the trial guide
#   umbriel-settings-<version>-src.tar.gz            the sources, to change and build
set -euo pipefail
cd "$(dirname "$0")/.."
dist="${DIST:-$PWD/dist}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/umbriel-settings-target}"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/app/Cargo.toml | head -1)
name="umbriel-settings-$version"
stage="$(mktemp -d)"
mkdir -p "$dist"

cargo build --release --locked -p umbriel-settings -p umbriel-settings-tui

programs="$stage/$name-x86_64-linux"
mkdir -p "$programs"
cp "$CARGO_TARGET_DIR/release/umbriel-settings" "$CARGO_TARGET_DIR/release/umbriel-settings-tui" "$programs/"
cp docs/试用说明.md "$programs/"
tar -C "$stage" -czf "$dist/$name-x86_64-linux.tar.gz" "$name-x86_64-linux"

# Everything needed to build, test and change it; no research notes, test results or build output.
sources="$stage/$name"
mkdir -p "$sources/scripts"
cp -r Cargo.toml Cargo.lock README.md .gitignore crates data docs po testdata "$sources/"
cp scripts/wsl-test.sh scripts/make-bundle.sh "$sources/scripts/"
tar -C "$stage" -czf "$dist/$name-src.tar.gz" "$name"

ls -l "$dist/$name-x86_64-linux.tar.gz" "$dist/$name-src.tar.gz"
