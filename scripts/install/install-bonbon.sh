#!/usr/bin/env bash
. "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/git-source-install.sh"

git_source_install bonbon "https://github.com/monomadic/bonbon.git" app Bonbon Bonbon
