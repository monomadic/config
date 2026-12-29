#!/usr/bin/env bash
# Build and install codebar.app, the menu bar monitor for Claude and Codex sessions.
#
# Upstream repo, not src/ — the checkout lives in $SRC_PATH/codebar-rs (default
# ~/src) and this script keeps it current. Re-run it to pick up new commits.
#
# The install is the bundle, built by cargo bundle --install into /Applications.
# That quits a running codebar, so it is reopened if it was running.
# ~/.local/bin/codebar is a shim into the bundle (codebar --toggle).

. "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/git-source-install.sh"

launcher="/Applications/codebar.app/Contents/MacOS/codebar"

install_bundle() {
  local args=(--install)
  command -v cargo >/dev/null 2>&1 || _gsi_die "cargo not found on PATH"
  if pgrep -x codebar >/dev/null; then args+=(--open); fi
  ( cd "$1" && cargo bundle "${args[@]}" )
}

git_source_install codebar-rs "https://github.com/monomadic/codebar-rs.git" bundle "$launcher"

_gsi_app_shim "$INSTALL_DIR/codebar" "$launcher"
echo "  cli shim: $INSTALL_DIR/codebar"
