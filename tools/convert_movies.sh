#!/bin/sh
# One-time conversion of DS1's movies (movWW/*.wmv: WMV3 video, WMA Pro 5.1 / WMA 9.2 sound)
# into what openDS plays on every platform (macOS, Windows, Linux, ArkOS): Motion-JPEG video
# (concatenated baseline JPEGs, 29.97 fps as the originals) and stereo MP3 sound, in
# movWW/opends/. Needs ffmpeg (with libmp3lame) only here; openDS itself decodes both.
#   name.hd.mjpeg  1280x720 (the originals' size), for desktops
#   name.sd.mjpeg   640x360, for handhelds (`--low`, the R36S)
#   name.mp3        stereo (5.1 folded down), 48 kHz, 192 kbit/s
# Usage: tools/convert_movies.sh "<game folder>"   (copy movWW/opends along with the game)
set -e
GAME="${1:?usage: convert_movies.sh <game folder>}"
OUT="$GAME/movWW/opends"
mkdir -p "$OUT"
for f in "$GAME"/movWW/*.wmv; do
  n=$(basename "$f" .wmv)
  echo "== $n"
  ffmpeg -hide_banner -v error -y -i "$f" -an -c:v mjpeg -q:v 4 -pix_fmt yuvj420p -f mjpeg "$OUT/$n.hd.mjpeg"
  ffmpeg -hide_banner -v error -y -i "$f" -an -vf scale=640:360 -c:v mjpeg -q:v 5 -pix_fmt yuvj420p -f mjpeg "$OUT/$n.sd.mjpeg"
  ffmpeg -hide_banner -v error -y -i "$f" -vn -ac 2 -ar 48000 -c:a libmp3lame -b:a 192k "$OUT/$n.mp3"
done
ls -la "$OUT"
