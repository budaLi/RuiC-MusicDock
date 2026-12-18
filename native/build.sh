#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
export MACOSX_DEPLOYMENT_TARGET=14.0
# 去掉诊断信息中的本机用户目录。
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
cargo build --locked --release --bin musicdock
out=../dist/rust
mkdir -p "$out"
stage="$(mktemp -d "$out/.build.XXXXXXXX")"
trap 'rm -rf "$stage"' EXIT
app="$stage/MusicDock.app"
res="$app/Contents/Resources"
mkdir -p "$res/web" "$app/Contents/MacOS"
cp "${CARGO_TARGET_DIR:-target}/release/musicdock" "$app/Contents/MacOS/MusicDock"
cp Info.plist "$app/Contents/"
cp ../LICENSE "$res/"
cp ../web/*.{js,html,css,svg,lrc,mp3} "$res/web/"
# 沿用原图标的 16–512 像素资源，省去重复的 512 和 1024 像素副本。
iconutil -c iconset ../packaging/musicdock.icns -o "$stage/musicdock.iconset"
rm -f "$stage/musicdock.iconset"/icon_512x512*.png
iconutil -c icns "$stage/musicdock.iconset" -o "$res/musicdock.icns"
codesign -s - --force --timestamp=none "$app"
codesign --verify --deep --strict "$app"
if [[ -e "$out/MusicDock.app" ]]; then mv "$out/MusicDock.app" "$stage/previous.app"; fi
mv "$app" "$out/MusicDock.app"
du -sh "$out/MusicDock.app"
