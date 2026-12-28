#!/usr/bin/env bash
# Build a demo project folder (screen, webcam, voice, pointer trail) to try the
# renderer without recording anything: make-demo-project.sh <folder>
set -euo pipefail
dir=$1; mkdir -p "$dir"
page=$(mktemp --suffix=.png); trap 'rm -f "$page"' EXIT
convert -size 1920x1080 xc:'#f6f7fb' \
  -fill '#ffffff' -draw 'roundrectangle 0,0 1920,64 0,0' \
  -fill '#1c1d29' -draw 'roundrectangle 0,64 320,1080 0,0' \
  -fill '#ff5f57' -draw 'circle 32,32 32,40' -fill '#febc2e' -draw 'circle 60,32 60,40' -fill '#28c840' -draw 'circle 88,32 88,40' \
  -fill '#9aa0b5' -pointsize 22 -draw "text 60,150 'Dashboard'" -draw "text 60,210 'Customers'" -draw "text 60,270 'Invoices'" \
  -fill '#1c1d29' -pointsize 44 -draw "text 400,160 'Customers'" \
  -fill '#7c5cff' -draw 'roundrectangle 1560,110 1860,176 14,14' -fill white -pointsize 24 -draw "text 1630,151 'Add customer'" \
  -fill white -stroke '#e3e5ee' -draw 'roundrectangle 400,220 1860,1000 18,18' \
  -stroke none -fill '#3b3f54' -pointsize 24 \
  -draw "text 440,290 'Ada Lovelace        ada@example.com            Active'" \
  -draw "text 440,370 'Alan Turing         alan@example.com           Active'" \
  -draw "text 440,450 'Grace Hopper        grace@example.com          Trial'" \
  -draw "text 440,530 'API key             sk_live_51HxTq9ZbC3vJ8mKpLw2'" "$page"
enc=(-c:v libx264 -preset veryfast -crf 14 -pix_fmt yuv420p)
ffmpeg -hide_banner -loglevel error -y -loop 1 -framerate 60 -t 10 -i "$page" "${enc[@]}" "$dir/raw.mp4"
ffmpeg -hide_banner -loglevel error -y -f lavfi -i "gradients=s=640x480:r=30:d=10:c0=#ffb36b:c1=#7c5cff:x0=0:y0=0:x1=640:y1=480" "${enc[@]}" "$dir/camera.mp4"
ffmpeg -hide_banner -loglevel error -y -f lavfi -i "sine=frequency=220:duration=10" -ac 1 "$dir/mic.wav"
python3 - "$dir" <<'PY'
import json, math, sys
d = sys.argv[1]
json.dump({"display": {"x": 0, "y": 0, "width": 1920, "height": 1080}, "primary_scale_factor": 1.0,
           "region": None, "fps": 60, "cursor_baked_in": False}, open(f"{d}/capture.json", "w"))
stops = [(0, 960, 700), (1.0, 960, 700), (2.0, 1710, 145), (4.0, 1710, 145), (5.2, 520, 450), (7, 520, 450), (8, 900, 800)]
out = []
for i in range(600):
    t = i / 60
    for (a, ax, ay), (b, bx, by) in zip(stops, stops[1:]):
        if a <= t < b:
            k = (t - a) / (b - a); k = k * k * (3 - 2 * k)
            out.append((t, "cursor_move", {"x": ax + (bx - ax) * k + math.sin(i) * 1.5, "y": ay + (by - ay) * k}))
for t, x, y in [(2.2, 1710, 145), (5.4, 520, 450)]:
    out += [(t, "mouse_down", {"x": x, "y": y, "button": "left"}), (t + .12, "mouse_up", {"x": x, "y": y, "button": "left"})]
out += [(1.6, "cursor_shape", {"shape": "hand"}), (3.9, "cursor_shape", {"shape": "arrow"}), (5.1, "cursor_shape", {"shape": "text"}),
        (5.8, "key_down", {"key": "named:ControlLeft"}), (5.9, "key_down", {"key": "char:C"}), (6.0, "key_up", {"key": "named:ControlLeft"})]
with open(f"{d}/events.revents", "w") as f:
    for t, kind, data in sorted(out, key=lambda e: e[0]):
        f.write(json.dumps({"t": t * 1000, "type": kind, "data": data}) + "\n")
PY
