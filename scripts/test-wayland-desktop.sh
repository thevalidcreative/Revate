#!/usr/bin/env bash
# Run a command (default: the Wayland recording test) inside a virtual Wayland
# desktop: GNOME's compositor, with a stand-in for the desktop portal that shares
# the screen without anybody having to answer its dialog.
# POINTER=drawn makes the desktop draw the pointer into the picture.
# Needs: mutter pipewire wireplumber dbus-user-session python3-gi foot ffmpeg
set -euo pipefail
cd "$(dirname "$0")/../src-tauri"
if [ -z "${REVATE_INSIDE_BUS:-}" ]; then
  exec env REVATE_INSIDE_BUS=1 dbus-run-session -- "$PWD/../scripts/test-wayland-desktop.sh" "$@" 2>&1
fi

work=$(mktemp -d)
pids=()
cleanup() {
  for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
  if [ -d "$work/doc" ]; then umount -l "$work/doc" 2>/dev/null || fusermount3 -uz "$work/doc" 2>/dev/null || true; fi
  rm -rf "$work" || true
}
trap cleanup EXIT
start() { "$@" >>"$work/log" 2>&1 & pids+=($!); }
wait_for() { for _ in $(seq 100); do eval "$1" >/dev/null 2>&1 && return; sleep 0.1; done; echo "never ready: $1"; tail -30 "$work/log"; exit 1; }

export XDG_RUNTIME_DIR="$work" XDG_CONFIG_HOME="$work/config" XDG_SESSION_TYPE=wayland
unset DISPLAY WAYLAND_DISPLAY
start pipewire
wait_for '[ -S "$work/pipewire-0" ]'
# Only what connects streams: its device parts want systemd.
start wireplumber -c policy.conf

export XDG_CURRENT_DESKTOP=GNOME
start mutter --headless --wayland --no-x11 --virtual-monitor 1280x720
wait_for 'ls "$work"/wayland-?'
WAYLAND_DISPLAY=$(basename "$(ls -d "$work"/wayland-? | head -1)"); export WAYLAND_DISPLAY
start "${PYTHON3:-/usr/bin/python3}" ../scripts/mutter-portal.py
# Asking whether it is there must not make the bus start another one.
wait_for 'gdbus call --session -d org.freedesktop.DBus -o / -m org.freedesktop.DBus.NameHasOwner org.freedesktop.portal.Desktop | grep true'
wait_for 'gdbus introspect --session -d org.freedesktop.portal.Desktop -o /org/freedesktop/portal/desktop | grep ScreenCast'
# Something that moves.
start foot -W 90x25 sh -c 'while :; do date +%N; sleep 0.05; done'
sleep 1

export REVATE_WAYLAND_TEST=1
status=0
if [ $# -gt 0 ]; then "$@" || status=$?; else cargo test --test recording_wayland -- --nocapture || status=$?; fi
if [ "$status" != 0 ]; then tail -${REVATE_LOG_LINES:-40} "$work/log"; fi
exit "$status"
