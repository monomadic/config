#!/usr/bin/env bash
# Build and install Abner.app, the A/B comparison player for videos.
#
# Upstream repo, not src/ — the checkout lives in $SRC_PATH (default ~/src) and
# this script keeps it current. Re-run it to pick up new commits.
#
# The install is the bundle, built by the repo's packaging/build-app.sh into
# /Applications; yazi and switchblade launch it with `open -a Abner`.
# ~/.local/bin/abner is a shim into the bundle for the shell.

. "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/git-source-install.sh"

git_source_install abner "https://github.com/monomadic/abner.git" app Abner

# Ask the actual host, even on a no-op install. This catches changes in the
# compiler and type layouts as well as edits to the processor API.
host="$INSTALL_DIR/abner"
plugin_dir="$HOME/.config/abner/plugins"
[[ -d "$plugin_dir" ]] || exit 0

check_plugins() {
  local line
  local mismatch='^abner: plugin library .*/libabner_plugin_([[:alnum:]_]+)\.dylib not loaded: built for another host'
  stale=()
  if ! report=$(ABNER_PLUGIN_PATH="$plugin_dir" "$host" --list-processors 2>&1 >/dev/null); then
    printf '%s\n' "$report" >&2
    _gsi_die "could not check Abner plugin compatibility"
  fi
  while IFS= read -r line; do
    if [[ $line =~ $mismatch ]]; then
      stale+=("${BASH_REMATCH[1]}")
    fi
  done <<< "$report"
}

check_plugins
(( ${#stale[@]} )) || exit 0
printf 'Abner plugin ABI mismatch. Rebuilding %s plugin(s)...\n' "${#stale[@]}"

# Named builds never prune libraries. An unavailable source makes Cargo
# reject the entire selection before compiling, so retry separately then.
rebuild_plugins() (
  cd -- "$SRC_PATH/abner" || return 1
  export ABNER_PLUGIN_PATH="$plugin_dir" ABNER_PLUGINS="$PWD/plugins" ABNER_DYLIBS=
  cargo install-plugins "$@"
)
requested=("${stale[@]}")
selection=()
for name in "${stale[@]}"; do
  selection+=(--dylib "$name")
done
build_log=$(mktemp)
trap 'rm -f "$build_log"' EXIT
if ! rebuild_plugins "${selection[@]}" 2>&1 | tee "$build_log"; then
  if (( ${#stale[@]} > 1 )) && grep -q ': no such plugin' "$build_log"; then
    for name in "${stale[@]}"; do
      rebuild_plugins --dylib "$name" || _gsi_warn "could not rebuild $name"
    done
  fi
fi
check_plugins
for name in "${requested[@]}"; do
  if [[ $report != *"abner: loaded plugin library $plugin_dir/libabner_plugin_$name.dylib ("* ]]; then
    _gsi_die "Abner could not load $name after rebuilding. Check its source and build output."
  fi
done
