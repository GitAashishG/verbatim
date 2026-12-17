#!/usr/bin/env zsh
set -euo pipefail

volume=${0:A:h}
source_app="$volume/Verbatim.app"
target_app="/Applications/Verbatim.app"

if [[ ! -d "$source_app" ]]; then
  print -u2 "Verbatim.app is missing from this disk image."
  exit 1
fi

if [[ -e "$target_app" ]]; then
  rm -rf "$target_app"
fi
cp -R "$source_app" "$target_app"
xattr -dr com.apple.quarantine "$target_app"
open "$target_app"
print "Installed $target_app"
