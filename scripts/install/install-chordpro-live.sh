#!/usr/bin/env bash
# Build and install ChordProLive.app, the ChordPro viewer for live performance.
#
# Upstream repo, not src/ — the checkout lives in $SRC_PATH (default ~/src) and
# this script keeps it current. Re-run it to pick up new commits.
#
# The install is the bundle, built by the repo's packaging/build-app.sh into
# /Applications. ~/.local/bin/chordpro-live is a shim into the bundle for the
# shell.

. "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/git-source-install.sh"

git_source_install chordpro-live "https://github.com/monomadic/chordpro-live.git" app ChordProLive
