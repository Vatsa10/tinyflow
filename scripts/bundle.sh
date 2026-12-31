#!/bin/bash
# Assembles TinyFlow.app from a built binary: the executable, Info.plist, the icon, and the models.
#
#   scripts/bundle.sh <binary> <output.app> [pack ...]
#
# With no packs named, every .tzf in ./models goes in. Signing is done by build-app.sh.
set -euo pipefail
cd "$(dirname "$0")/.."

BIN="$1"; APP="$2"; shift 2
MODELS="${MODELS_DIR:-models}"
VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
[ -f "$BIN" ] || { echo "no binary at $BIN" >&2; exit 1; }
for f in silero_vad.onnx tinylid.bin tinypar.tpar; do
  [ -s "$MODELS/$f" ] || { echo "missing $MODELS/$f: run scripts/fetch-models.sh" >&2; exit 1; }
done

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/models"
cp "$BIN" "$APP/Contents/MacOS/tinyflow"
chmod 755 "$APP/Contents/MacOS/tinyflow"
cp assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
cp LICENSE NOTICE.md "$APP/Contents/Resources/"
cp "$MODELS"/silero_vad.onnx "$MODELS"/tinylid.bin "$MODELS"/tinypar.tpar "$APP/Contents/Resources/models/"
if [ "$#" -eq 0 ]; then
  cp "$MODELS"/*.tzf "$APP/Contents/Resources/models/"
else
  for pack in "$@"; do cp "$MODELS/$pack.tzf" "$APP/Contents/Resources/models/"; done
fi
sed "s/@VERSION@/$VERSION/g" assets/Info.plist > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
echo "bundled $APP (version $VERSION)"
