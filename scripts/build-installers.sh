#!/usr/bin/env bash
# Builds the app and its installers. Takes the arguments of `tauri build`.
#
# On a Mac, making the disk image fails now and then on a busy computer, and
# Tauri hides the reason. So the app is compiled once, and only the packing is
# repeated, with its messages shown.
set -euo pipefail

if [[ "$(uname)" != Darwin ]]; then
  exec pnpm tauri build "$@"
fi

compile=()
bundles=()
while (( $# )); do
  case "$1" in
    --bundles) bundles=(--bundles "$2"); shift 2 ;;
    *) compile+=("$1"); shift ;;
  esac
done

pnpm tauri build --no-bundle ${compile[@]+"${compile[@]}"}
for attempt in 1 2 3; do
  if pnpm tauri bundle --verbose ${compile[@]+"${compile[@]}"} ${bundles[@]+"${bundles[@]}"}; then
    exit 0
  fi
  echo "Packing failed (attempt $attempt of 3)"
  hdiutil info || true
  sleep $(( attempt * 10 ))
done
exit 1
