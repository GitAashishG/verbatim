#!/usr/bin/env zsh
set -euo pipefail

root="${0:A:h:h}"
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$root/Cargo.toml" | head -1)
output="$root/build/Verbatim-$version-arm64.dmg"
stage="$root/build/dmg-stage-$version"

cd "$root"
make app PRODUCT=verbatim

rm -rf "$stage"
mkdir -p "$stage"
cp -R "$root/build/Verbatim.app" "$stage/Verbatim.app"
cp "$root/packaging/Install Verbatim.command" "$stage/Install Verbatim.command"
chmod +x "$stage/Install Verbatim.command"

rm -f "$output"
hdiutil create \
  -volname "Verbatim $version" \
  -srcfolder "$stage" \
  -ov \
  -format UDZO \
  "$output" >/dev/null

printf '%s\n' "$output"
