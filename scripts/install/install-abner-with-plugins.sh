#!/usr/bin/env bash
# Update the provider checkouts, link every Abner plugin we work on, and
# install a composed Abner.app.
. "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/git-source-install.sh"

if [[ ${1:-} == -h || ${1:-} == --help ]]; then
  printf 'Usage: %s [repo-home]\nDefaults to SRC_PATH or ~/src. FORCE=1 rebuilds the app.\nNO_RESEARCH=1 leaves out the topaz-kit research adapters.\n' "${0##*/}"
  exit 0
fi
if (( $# > 1 )); then
  printf 'Usage: %s [repo-home]\n' "${0##*/}" >&2
  exit 2
fi

repo_home=${1:-"$SRC_PATH"}
mkdir -p -- "$repo_home"
repo_home=$(cd -- "$repo_home" && pwd -P)
abner="$repo_home/abner"
plugins="$abner/plugins"
app=/Applications/Abner.app
launcher="$app/Contents/MacOS/abner"
installed_binary="$launcher-bin"
stamp="$plugins/.launcher/config-install-state"

# "<checkout> <path inside it> <link name in abner/plugins>". Production
# plugins must be present; a missing one stops the install.
production=(
  "rife-metal-rs abner-plugins/rife-metal rife-metal"
  "topaz-rs abner-plugins/proteus proteus"
  "topaz-rs abner-plugins/proteus-natural proteus-natural"
  "topaz-rs abner-plugins/nyx nyx"
  "topaz-rs abner-plugins/topaz-generative topaz-generative"
  "topaz-rs abner-plugins/superfocus superfocus"
  "topaz-rs abner-plugins/adjust-lighting adjust-lighting"
  "inpaint-video abner-plugins/inpaint-video inpaint-video"
  "resolve-rs abner-plugins/standard-faster resolve-standard-faster"
  "interpolate-resolve abner-plugins/vt-interpolate vt-interpolate"
)
# Research adapters in topaz-kit come and go with the research: one that is
# missing is skipped with a warning. When one is promoted, move its line up.
research=(
  "topaz-kit probes/astra-abner-adapter astra-research"
  "topaz-kit probes/minimax-remover-abner-adapter minimax-remover-research"
  "topaz-kit probes/precise-abner-adapter precise26-research"
  "topaz-kit probes/remove-v2-abner-adapter remove-v2-research"
  "topaz-kit probes/spot-healing-abner-adapter spot-healing-research"
  "topaz-kit probes/seedvr2-abner-adapter seedvr2-research"
  "topaz-kit probes/wonder35-abner-adapter wonder35-research"
)
if [[ ${NO_RESEARCH:-0} == 1 ]]; then
  research=()
fi
# Checkouts whose GitHub repository has another name.
repo_url() {
  case $1 in
    interpolate-resolve) echo "https://github.com/monomadic/interpolate-resolve-private.git" ;;
    *) echo "https://github.com/monomadic/$1.git" ;;
  esac
}

checkout() {
  local name=$1 repo="$repo_home/$1" prefix
  if [[ -e "$repo" || -L "$repo" ]]; then
    if prefix=$(git -C "$repo" rev-parse --show-prefix 2>/dev/null) && [[ -z "$prefix" ]]; then
      printf 'Using existing checkout: %s\n' "$repo"
    else
      printf 'Expected a Git checkout at %s. Left it untouched.\n' "$repo" >&2
      return 1
    fi
  else
    git clone -- "$(repo_url "$name")" "$repo"
  fi
}

# Link one plugin. A symlink that points elsewhere (or at nothing) is
# replaced; a real directory or file is left alone.
link_plugin() {
  local source=$1 name=$2
  local destination="$plugins/$name"
  if [[ ! -f "$source/Cargo.toml" ]]; then
    printf 'Missing %s/Cargo.toml.\n' "$source" >&2
    return 1
  fi
  if ! git -C "$abner" check-ignore -q -- "plugins/$name"; then
    printf 'Abner does not ignore %s. Update Abner and retry.\n' "$destination" >&2
    return 1
  fi
  if [[ -L "$destination" && "$destination" -ef "$source" ]]; then
    printf 'Already linked: %s\n' "$destination"
  elif [[ -L "$destination" ]]; then
    ln -sfh -- "$source" "$destination" || return
    printf 'Relinked %s -> %s\n' "$destination" "$source"
  elif [[ -e "$destination" ]]; then
    printf 'Existing entry at %s. Left it untouched.\n' "$destination" >&2
    return 1
  else
    ln -sh -- "$source" "$destination" || return
    printf 'Linked %s -> %s\n' "$destination" "$source"
  fi
}

checkout abner
if [[ -L "$plugins" || -e "$plugins/.git" || -L "$plugins/.git" ]]; then
  backup=$(mktemp -d "$repo_home/abner-plugins-backup.XXXXXX")
  mv -- "$plugins" "$backup/plugins"
  printf 'Moved the old plugins checkout or link to %s.\n' "$backup/plugins"
  # Recreate tracked defaults in the vacated path. checkout-index refuses overwrites.
  git -C "$abner" ls-files -z -- plugins/defaults |
    git -C "$abner" checkout-index -z --stdin
fi
_gsi_sync "$abner" >/dev/null
mkdir -p -- "$plugins"

# Only skip an absent volume. A missing checkout on a mounted disk
# should still report an error. Keep the links for the next connected run.
offline=()
for repo in topaz-rs topaz-kit; do
  [[ -L "$repo_home/$repo" ]] || continue
  target=$(readlink "$repo_home/$repo")
  [[ $target == /Volumes/*/* ]] || continue
  volume=${target#/Volumes/}
  volume=/Volumes/${volume%%/*}
  if [[ ! -d "$volume" ]]; then
    _gsi_warn "Skipping $repo plugins because $volume is not mounted"
    offline+=("$repo")
  fi
done
is_offline() {
  [[ " ${offline[*]-} " == *" $1 "* ]]
}

# Sync each provider once, in the order it first appears.
providers=()
for spec in "${production[@]}" ${research[@]+"${research[@]}"}; do
  read -r repo _ _ <<< "$spec"
  is_offline "$repo" && continue
  [[ " ${providers[*]-} " == *" $repo "* ]] || providers+=("$repo")
done
failed=0
for repo in "${providers[@]}"; do
  if checkout "$repo"; then
    _gsi_sync "$repo_home/$repo" >/dev/null
  else
    failed=1
  fi
done

linked=()
for spec in "${production[@]}"; do
  read -r repo path name <<< "$spec"
  is_offline "$repo" && continue
  if link_plugin "$repo_home/$repo/$path" "$name"; then
    linked+=("$name")
  else
    printf '  Update the %s checkout and retry.\n' "$repo" >&2
    failed=1
  fi
done
for spec in ${research[@]+"${research[@]}"}; do
  read -r repo path name <<< "$spec"
  is_offline "$repo" && continue
  if [[ -f "$repo_home/$repo/$path/Cargo.toml" ]] && link_plugin "$repo_home/$repo/$path" "$name"; then
    linked+=("$name")
  else
    _gsi_warn "research plugin $name not linked ($repo/$path)"
  fi
done
if (( failed )); then
  exit 1
fi

# A link whose target is gone would be skipped by the build without a word
# (an adapter promoted or removed upstream). Remove those.
for entry in "$plugins"/*; do
  if [[ -L "$entry" && ! -e "$entry" ]]; then
    target=$(readlink "$entry")
    for repo in ${offline[@]+"${offline[@]}"}; do
      [[ $target == */"$repo"/* ]] && continue 2
    done
    rm -- "$entry"
    printf 'Removed dangling link %s\n' "$entry"
  fi
done

# Anything else in plugins/ (added by hand) is built too; name it once.
for manifest in "$plugins"/*/Cargo.toml; do
  [[ -f "$manifest" ]] || continue
  name=${manifest%/Cargo.toml}; name=${name##*/}
  [[ $name == defaults || " ${linked[*]} " == *" $name "* ]] ||
    printf '  Also building local plugin: %s\n' "$name"
done

# What the installed app was built from: the plugins present, where each link
# points, every checkout's revision, and the content of any local changes.
# The same state twice means nothing to rebuild.
tree_state() {
  local repo=$1
  git -C "$repo" rev-parse HEAD
  if _gsi_local_changes "$repo"; then
    git -C "$repo" diff HEAD
    git -C "$repo" ls-files -oz --exclude-standard |
      (cd "$repo" && xargs -0 stat -f '%N %z %m' 2>/dev/null) || true
  fi
}
dylib_names=${ABNER_DYLIBS-rife-metal}
build_state=$(
  printf 'dylibs: %s\n' "$dylib_names"
  for entry in "$plugins"/*; do
    [[ -f "$entry/Cargo.toml" ]] && printf '%s -> %s\n' "${entry##*/}" "$(readlink "$entry" || echo .)"
  done
  for repo in "$abner" "${providers[@]/#/$repo_home/}"; do
    printf '%s\n' "${repo##*/}"
    tree_state "$repo"
  done | shasum -a 256
)
build_state=$(printf '%s' "$build_state" | shasum -a 256 | cut -d' ' -f1)
for repo in "$abner" "${providers[@]/#/$repo_home/}"; do
  _gsi_local_changes "$repo" && printf '  %s has local changes; they are part of the build.\n' "${repo##*/}"
done

rebuild=0
if [[ ${FORCE:-0} == 1 || ! -x "$launcher" || ! -x "$installed_binary" || ! -f "$stamp" ]]; then
  rebuild=1
else
  installed_hash=$(shasum -a 256 < "$installed_binary")
  if [[ $(cat "$stamp") != "$build_state $installed_hash" ]]; then
    rebuild=1
  fi
fi

if (( rebuild )); then
  command -v cargo >/dev/null 2>&1 || _gsi_die "cargo not found on PATH"
  [[ -x "$abner/packaging/build-app.sh" ]] || _gsi_die "$abner/packaging/build-app.sh not found"
  printf 'Building Abner with plugins from %s...\n' "$abner"
  ABNER_PLUGINS="$plugins" ABNER_DYLIBS="$dylib_names" "$abner/packaging/build-app.sh" --with-plugins --install
  installed_hash=$(shasum -a 256 < "$installed_binary")
  mkdir -p -- "${stamp%/*}"
  stamp_tmp=$(mktemp "$stamp.XXXXXX")
  printf '%s %s\n' "$build_state" "$installed_hash" > "$stamp_tmp"
  mv -f -- "$stamp_tmp" "$stamp"
  printf 'Installed Abner with plugins: %s (%s)\n' "$app" "$(_gsi_version "$abner")"
else
  printf 'Abner with plugins is current: %s\n' "$app"
fi

mkdir -p -- "$INSTALL_DIR"
_gsi_app_shim "$INSTALL_DIR/abner" "$launcher"
printf '  cli shim: %s/abner\n' "$INSTALL_DIR"
