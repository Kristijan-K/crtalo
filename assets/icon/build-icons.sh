#!/usr/bin/env bash
# Regenerates the OpenDraw icon files from opendraw.svg:
#   opendraw-256.png, opendraw-512.png  (Linux and the README)
#   opendraw.ico                        (embedded in the Windows .exe by build.rs)
#   opendraw.icns                       (the macOS app bundle)
# Needs rsvg-convert (librsvg), ImageMagick (magick) and python3. Run it from any folder.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

for size in 16 24 32 48 64 128 256 512 1024; do
  rsvg-convert -w "$size" -h "$size" opendraw.svg -o "$tmp/icon-$size.png"
done

cp "$tmp/icon-256.png" opendraw-256.png
cp "$tmp/icon-512.png" opendraw-512.png

magick "$tmp/icon-16.png" "$tmp/icon-24.png" "$tmp/icon-32.png" "$tmp/icon-48.png" \
  "$tmp/icon-64.png" "$tmp/icon-128.png" "$tmp/icon-256.png" opendraw.ico

python3 -I make_icns.py opendraw.icns \
  "ic07=$tmp/icon-128.png" "ic08=$tmp/icon-256.png" \
  "ic09=$tmp/icon-512.png" "ic10=$tmp/icon-1024.png"

echo "wrote $here/opendraw-256.png, opendraw-512.png, opendraw.ico, opendraw.icns"
