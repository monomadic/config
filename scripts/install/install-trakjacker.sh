#!/usr/bin/env bash
. "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/git-source-install.sh"

install_bundle() {
  make -C "$1" install INSTALL_DIR=/Applications
}

git_source_install trakjack "https://github.com/monomadic/trakjak.git" bundle "/Applications/trakjakk.app/Contents/MacOS/trakjak"
