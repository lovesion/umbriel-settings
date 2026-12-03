#!/usr/bin/env bash
# Builds both interfaces of umbriel-settings (GTK and terminal) on Linux (WSL or a real desktop),
# renders every page in English and Chinese, runs each interaction self-test on a scratch copy of
# the demo configuration, and puts everything in ./wsl-test-results/ next to this project.
# The two interfaces are built and tested separately: a failure in one does not stop the other.
set -uo pipefail
cd "$(dirname "$0")/.."
out="${RESULTS:-$PWD/wsl-test-results}"
mkdir -p "$out"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/umbriel-settings-target}"
work="$(mktemp -d)"

{
    uname -a
    cat /etc/os-release 2>/dev/null | head -2
    rustc --version
    pkg-config --modversion gtk4 libadwaita-1
    fc-match "sans:lang=zh-cn"
    echo "WAYLAND_DISPLAY=${WAYLAND_DISPLAY-} DISPLAY=${DISPLAY-}"
    command -v umbriel && umbriel --version
} > "$out/env.txt" 2>&1

echo "== building the terminal version"
if cargo build --release -p umbriel-settings-tui > "$out/build-tui.log" 2>&1; then
    tui="$CARGO_TARGET_DIR/release/umbriel-settings-tui"
    for lang in en zh_CN; do
        echo "== terminal pages ($lang)"
        "$tui" -c testdata/demo/config.toml --lang "$lang" --dump "$out/tui-$lang" > "$out/tui-$lang.log" 2>&1
    done
    echo "== self-test (terminal)"
    cp -r testdata/demo "$work/tui-demo"
    "$tui" -c "$work/tui-demo/config.toml" --lang zh_CN --self-test 2>&1 | tee "$out/tui-self-test.log"
    diff -ru testdata/demo "$work/tui-demo" > "$out/tui-self-test.diff"
else
    tail -30 "$out/build-tui.log"
    echo "terminal version: build failed; see $out/build-tui.log"
fi

echo "== building the GTK version (the first build takes a few minutes)"
if cargo build --release -p umbriel-settings > "$out/build-gtk.log" 2>&1; then
    bin="$CARGO_TARGET_DIR/release/umbriel-settings"
    for lang in en zh_CN; do
        echo "== screenshots ($lang)"
        "$bin" -c testdata/demo/config.toml --lang "$lang" --screenshot "$out/shots-$lang" > "$out/shots-$lang.log" 2>&1
    done
    echo "== self-test (GTK)"
    cp -r testdata/demo "$work/demo"
    "$bin" -c "$work/demo/config.toml" --lang zh_CN --self-test 2>&1 | tee "$out/self-test.log"
    diff -ru testdata/demo "$work/demo" > "$out/self-test.diff"
else
    tail -30 "$out/build-gtk.log"
    echo "GTK version: build failed; see $out/build-gtk.log"
fi

echo "== done: results are in $out"
