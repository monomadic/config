#!/usr/bin/env bash
# Build and install Switchblade.app, the fullscreen media browser.
#
# Upstream repo, not src/ — the checkout lives in $SRC_PATH (default ~/src) and
# this script keeps it current. Re-run it to pick up new commits.
#
# The install is the bundle, built by cargo bundle --install into
# /Applications. GUI-launched config (motherfucker, yazi, mpv's open-panel,
# karabiner) calls ~/.local/bin/switchblade, which is a shim into the bundle.

. "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/git-source-install.sh"

git_source_install switchblade "https://github.com/monomadic/switchblade.git" app Switchblade
