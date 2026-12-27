#!/usr/bin/env bash
# Exercise the plain installer without syncing repos or replacing the app.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/home" INSTALL_DIR="$tmp/bin" SRC_PATH="$tmp/src"
export PATH="$INSTALL_DIR:$PATH"
mkdir -p "$tmp/lib" "$INSTALL_DIR" "$SRC_PATH/abner" "$HOME/.config/abner/plugins"
cp "$root/install/install-abner.sh" "$tmp/"
cat > "$tmp/lib/git-source-install.sh" <<'LIB'
set -euo pipefail
git_source_install() { :; }
_gsi_die() { echo "$*" >&2; exit 1; }
_gsi_warn() { echo "$*" >&2; }
LIB
cat > "$INSTALL_DIR/abner" <<'HOST'
#!/bin/bash
[[ $1 == --list-processors ]] || exit 2
for name in good old_one old_two; do
  file="$ABNER_PLUGIN_PATH/libabner_plugin_$name.dylib"
  if [[ $name == good || -f $file ]]; then
    echo "abner: loaded plugin library $file (example)" >&2
  else
    echo "abner: plugin library $file not loaded: built for another host (compiler differs)" >&2
  fi
done
HOST
cat > "$INSTALL_DIR/cargo" <<'BUILD'
#!/bin/bash
set -eu
echo "$*" >> "$HOME/builds"
[[ $PWD == "$SRC_PATH/abner" && $1 == install-plugins ]] || exit 2
shift
while (( $# )); do
  [[ $1 == --dylib ]] || exit 2
  [[ $2 != "${OFFLINE:-}" ]] || { echo "--dylib $2: no such plugin" >&2; exit 1; }
  touch "$ABNER_PLUGIN_PATH/libabner_plugin_$2.dylib"
  shift 2
done
BUILD
chmod +x "$INSTALL_DIR/abner" "$INSTALL_DIR/cargo"
bash "$tmp/install-abner.sh"
bash "$tmp/install-abner.sh"
[[ $(cat "$HOME/builds") == 'install-plugins --dylib old_one --dylib old_two' ]]
plugins="$HOME/.config/abner/plugins"
rm "$plugins"/libabner_plugin_old_*.dylib
if OFFLINE=old_one bash "$tmp/install-abner.sh" 2>"$tmp/error"; then exit 1; fi
grep -q 'could not load old_one' "$tmp/error"
[[ -f "$plugins/libabner_plugin_old_two.dylib" ]]
