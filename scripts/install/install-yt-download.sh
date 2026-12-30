#!/usr/bin/env bash
# Build and install yt-download.app, the download queue and its window.
#
# Upstream repo, not src/ — the checkout lives in $SRC_PATH (default ~/src) and
# this script keeps it current. Re-run it to pick up new commits. Its figleaf
# and frontload dependencies are sibling checkouts: cloned when missing, never
# updated here.
#
# Quit the app first: its bundler refuses to replace a running copy. After an
# upgrade, click Browser in the app and reload the extension, which use their
# own copy of the helper. Needs rsvg-convert (brew install librsvg).

. "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/git-source-install.sh"

command -v rsvg-convert >/dev/null 2>&1 || _gsi_die "rsvg-convert not found on PATH (brew install librsvg)"

mkdir -p "$SRC_PATH"
for dep in figleaf frontload; do
  [ -e "$SRC_PATH/$dep" ] || git clone --quiet "https://github.com/monomadic/$dep.git" "$SRC_PATH/$dep"
done

git_source_install yt-download "https://github.com/monomadic/yt-download.git" app yt-download yt-download-ui
