#!/usr/bin/env bash
# Check app dispatch without fetching or writing to /Applications.
. "$(dirname "$0")/../install/lib/git-source-install.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
src="$tmp/src"
dest="$tmp/Bonbon.app"
mkdir -p "$src/.cargo" "$src/packaging" "$dest/Contents/MacOS"
touch "$dest/Contents/MacOS/Bonbon"
chmod +x "$dest/Contents/MacOS/Bonbon"
cargo() {
  [[ "$PWD" == "$src" && "$*" == "bundle --install" ]] || return 2
  echo cargo
  return "${result:-0}"
}
printf '#!/bin/bash\n[[ $1 == --install ]] && echo legacy\n' > "$src/packaging/build-app.sh"
chmod +x "$src/packaging/build-app.sh"
build_app() { _gsi_build app "$src" "$dest" Bonbon; }
[[ $(build_app) == legacy ]]
printf '[alias]\nbundle = "run --"\n' > "$src/.cargo/config.toml"
[[ $(build_app) == cargo ]]
# A failed Cargo build must never retry through the legacy installer.
if result=1 build_app >/dev/null; then exit 1; fi
