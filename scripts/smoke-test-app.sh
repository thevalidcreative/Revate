#!/usr/bin/env bash
# Start the debug build, check it stays up, and save screenshot.png.
set -euo pipefail
cd "$(dirname "$0")/.."
app=${CARGO_TARGET_DIR:-src-tauri/target}/debug/revate
"$app" & pid=$!
sleep 20
case "$(uname -s)" in
  Linux) import -window root screenshot.png ;;
  Darwin) screencapture -x screenshot.png ;;
  *) "${REVATE_FFMPEG_DIR:?}/ffmpeg.exe" -hide_banner -loglevel error -y -f gdigrab -i desktop -frames:v 1 screenshot.png ;;
esac || echo "no screenshot"
kill -0 "$pid" || { echo "the app closed by itself"; exit 1; }
kill "$pid"
echo "the app started and stayed open"
