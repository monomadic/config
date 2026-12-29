#!/usr/bin/env bash
# Build the Rust disk browser from the local cleanup checkout.
# Installs cleanup-scan alongside the existing cleanup menu.

. "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/git-source-install.sh"

git_source_install cleanup "" cargo cleanup-scan
