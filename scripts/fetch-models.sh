#!/bin/bash
# Downloads speech models into ./models, unpacked and ready to bundle.
#
#   scripts/fetch-models.sh                 the default pack (English, Spanish, Italian, Portuguese)
#   scripts/fetch-models.sh hi-mr-ur fr-de  the packs named (see the README for the list)
#
# Every install also gets the three small shared models: voice activity detection, language identification and
# paragraphing. Files come from the tinyasr repository at the commit the vendored library was taken from, because
# model files and library are versioned together. Files already present are kept.
set -euo pipefail
cd "$(dirname "$0")/.."

REV="$(sed -n 's/^pub const TINYASR_REV: &str = "\(.*\)";/\1/p' crates/core/src/catalog.rs)"
[ -n "$REV" ] || { echo "could not read the tinyasr revision from crates/core/src/catalog.rs" >&2; exit 1; }
BASE="https://raw.githubusercontent.com/dkaraush/tinyasr/$REV/models"
DEST="${MODELS_DIR:-models}"
mkdir -p "$DEST"

fetch() { # <file name without .gz>
  local name="$1"
  if [ -s "$DEST/$name" ]; then
    echo "have   $name"
    return
  fi
  echo "fetch  $name"
  local tmp="$DEST/.$name.gz.part"
  curl --fail --location --silent --show-error --retry 3 --output "$tmp" "$BASE/$name.gz"
  gunzip -c "$tmp" > "$DEST/.$name.part"
  rm -f "$tmp"
  mv "$DEST/.$name.part" "$DEST/$name"
}

fetch silero_vad.onnx
fetch tinylid.bin
fetch tinypar.tpar
if [ "$#" -eq 0 ]; then set -- en-es-it-pt; fi
for pack in "$@"; do
  fetch "$pack.tzf"
done
du -sh "$DEST" | awk '{print "models: " $1}'
