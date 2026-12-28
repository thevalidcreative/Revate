#!/usr/bin/env bash
# Run a command (default: the real-recording test) inside a virtual X11 desktop
# with its own PulseAudio server.
# Needs: xvfb openbox xdotool xterm pulseaudio ffmpeg
set -euo pipefail
cd "$(dirname "$0")/../src-tauri"

work=$(mktemp -d)
pids=()
cleanup() {
  for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
  # The desktop portal leaves a mount behind.
  if [ -d "$work/doc" ]; then umount -l "$work/doc" 2>/dev/null || fusermount3 -uz "$work/doc" 2>/dev/null || true; fi
  rm -rf "$work" || true
}
trap cleanup EXIT

export XDG_RUNTIME_DIR="$work" PULSE_SERVER="unix:$work/pulse.sock" XDG_SESSION_TYPE=x11
unset WAYLAND_DISPLAY
Xvfb -displayfd 3 -screen 0 1280x720x24 -nolisten tcp 3>"$work/display" 2>/dev/null & pids+=($!)
for _ in $(seq 50); do [ -s "$work/display" ] && break; sleep 0.1; done
DISPLAY=":$(cat "$work/display")"; export DISPLAY
openbox >/dev/null 2>&1 & pids+=($!)
pulseaudio --daemonize=no --exit-idle-time=-1 --use-pid-file=no -n \
  -L "module-native-protocol-unix socket=$work/pulse.sock auth-anonymous=1" \
  -L "module-null-sink sink_name=speakers" >"$work/pulse.log" 2>&1 & pids+=($!)
for _ in $(seq 50); do pactl info >/dev/null 2>&1 && break; sleep 0.1; done
xterm -geometry 100x30+100+100 & pids+=($!)
sleep 1

export REVATE_SCREEN_TEST=1
if [ $# -gt 0 ]; then "$@"; else cargo test --test recording_linux --test recording_any -- --nocapture; fi
