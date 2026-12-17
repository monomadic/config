#!/usr/bin/env bash
. "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/git-source-install.sh"

install_bundle() {
  "$1/scripts/bundle.sh" --install
}

git_source_install trax "https://github.com/monomadic/trax.git" bundle "$HOME/Applications/Trax.app/Contents/MacOS/trax"
