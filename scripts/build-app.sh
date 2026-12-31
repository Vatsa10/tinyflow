#!/bin/bash
# Builds dist/TinyFlow.app on a Mac: one self-contained app with the engine and its models inside.
#
#   scripts/build-app.sh                       English/Spanish/Italian/Portuguese, for this Mac's processor
#   PACKS="en-es-it-pt hi-mr-ur" scripts/build-app.sh
#   UNIVERSAL=1 scripts/build-app.sh           one binary for Apple silicon and Intel
#   DMG=1 scripts/build-app.sh                 also dist/TinyFlow.dmg
#   INSTALL=1 scripts/build-app.sh             also copy to /Applications
#   SIGN_IDENTITY="Developer ID Application: …" scripts/build-app.sh
#
# Needs Rust (https://rustup.rs) and the Xcode command line tools (xcode-select --install).
set -euo pipefail
cd "$(dirname "$0")/.."

[ "$(uname)" = Darwin ] || { echo "The app is built on macOS. (On Linux, cargo build -p tinyflow-cli gives the engine's command-line tool.)" >&2; exit 1; }
command -v cargo >/dev/null || { echo "Rust is not installed: see https://rustup.rs" >&2; exit 1; }
xcode-select -p >/dev/null 2>&1 || { echo "The Xcode command line tools are missing: run xcode-select --install" >&2; exit 1; }

PACKS="${PACKS:-en-es-it-pt}"
SIGN_IDENTITY="${SIGN_IDENTITY:--}"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"

# shellcheck disable=SC2086
scripts/fetch-models.sh $PACKS

if [ "${UNIVERSAL:-0}" = 1 ]; then
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  cargo build --release -p tinyflow --target aarch64-apple-darwin
  cargo build --release -p tinyflow --target x86_64-apple-darwin
  mkdir -p target/universal
  lipo -create -output target/universal/tinyflow target/aarch64-apple-darwin/release/tinyflow target/x86_64-apple-darwin/release/tinyflow
  BIN=target/universal/tinyflow
else
  cargo build --release -p tinyflow
  BIN=target/release/tinyflow
fi

APP=dist/TinyFlow.app
mkdir -p dist
# shellcheck disable=SC2086
scripts/bundle.sh "$BIN" "$APP" $PACKS

if [ "$SIGN_IDENTITY" = "-" ]; then
  # ad hoc: runs on this Mac; macOS asks for the permissions again after each rebuild
  codesign --force --sign - "$APP"
else
  codesign --force --options runtime --timestamp --entitlements assets/TinyFlow.entitlements --sign "$SIGN_IDENTITY" "$APP"
fi
codesign --verify --strict "$APP"
echo "built $APP ($(du -sh "$APP" | cut -f1))"

if [ "${DMG:-0}" = 1 ]; then
  rm -f dist/TinyFlow.dmg
  STAGE="$(mktemp -d)"
  cp -R "$APP" "$STAGE/"
  ln -s /Applications "$STAGE/Applications"
  hdiutil create -quiet -volname TinyFlow -srcfolder "$STAGE" -ov -format UDZO dist/TinyFlow.dmg
  rm -rf "$STAGE"
  echo "built dist/TinyFlow.dmg ($(du -sh dist/TinyFlow.dmg | cut -f1))"
fi

if [ "${INSTALL:-0}" = 1 ]; then
  rm -rf /Applications/TinyFlow.app
  cp -R "$APP" /Applications/
  echo "installed /Applications/TinyFlow.app"
fi
