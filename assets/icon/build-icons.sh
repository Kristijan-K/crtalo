#!/usr/bin/env bash
# Regenerates the Crtalo icon files from crtalo.svg:
#   crtalo-256.png, crtalo-512.png  (Linux and the README)
#   crtalo.ico                        (embedded in the Windows .exe by build.rs)
#   crtalo.icns                       (the macOS app bundle)
# Needs rsvg-convert (librsvg), ImageMagick (magick) and python3. Run it from any folder.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

for size in 16 24 32 48 64 128 256 512 1024; do
  rsvg-convert -w "$size" -h "$size" crtalo.svg -o "$tmp/icon-$size.png"
done

cp "$tmp/icon-256.png" crtalo-256.png
cp "$tmp/icon-512.png" crtalo-512.png

magick "$tmp/icon-16.png" "$tmp/icon-24.png" "$tmp/icon-32.png" "$tmp/icon-48.png" \
  "$tmp/icon-64.png" "$tmp/icon-128.png" "$tmp/icon-256.png" crtalo.ico

python3 -I make_icns.py crtalo.icns \
  "ic07=$tmp/icon-128.png" "ic08=$tmp/icon-256.png" \
  "ic09=$tmp/icon-512.png" "ic10=$tmp/icon-1024.png"

echo "wrote $here/crtalo-256.png, crtalo-512.png, crtalo.ico, crtalo.icns"
