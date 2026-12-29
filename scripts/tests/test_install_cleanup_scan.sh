#!/usr/bin/env bash
# Exercise local-only builds without touching the live cleanup command.
set -euo pipefail
export DOTFILES_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp" SRC_PATH="$tmp/src" XDG_STATE_HOME="$tmp/state"
export INSTALL_DIR="$tmp/.local/bin" PATH="$tmp/bin:$PATH" FORCE=0
update="$DOTFILES_DIR/bin/update"
installer="$DOTFILES_DIR/scripts/install/install-cleanup-scan.sh"
repo="$SRC_PATH/cleanup"
mkdir -p "$tmp/bin" "$INSTALL_DIR"
ln -s "$DOTFILES_DIR/bin/cleanup" "$INSTALL_DIR/cleanup"
cat >"$tmp/bin/cargo" <<'EOF'
#!/bin/bash
set -eu
[[ "$*" == "build --release" ]]
mkdir -p target/release
git rev-parse HEAD >target/release/cleanup-scan
echo built >>"$HOME/builds"
EOF
chmod +x "$tmp/bin/cargo"

[[ "$("$update" -n cleanup cleanup-scan)" == cleanup-scan ]]
if "$installer" >"$tmp/log" 2>&1; then exit 1; fi
grep -q 'Missing local checkout' "$tmp/log"
git init -q "$repo"
echo /target/ >"$repo/.gitignore"
git -C "$repo" add .gitignore
commit() { git -C "$repo" -c user.name=test -c user.email=test@example.org commit -qm fixture --allow-empty; }
commit
"$update" cleanup
[[ -x "$INSTALL_DIR/cleanup-scan" ]]
[[ "$("$update" --preview "$installer")" == *'up to date with HEAD'* ]]
"$update" cleanup-scan
[[ $(wc -l <"$tmp/builds") -eq 1 ]]
commit
[[ "$("$update" --preview "$installer")" == *'another commit'* ]]
"$update" cleanup-scan
[[ $(wc -l <"$tmp/builds") -eq 2 ]]
[[ "$(cat "$INSTALL_DIR/cleanup-scan")" == "$(git -C "$repo" rev-parse HEAD)" ]]
[[ "$(readlink "$INSTALL_DIR/cleanup")" == "$DOTFILES_DIR/bin/cleanup" ]]
