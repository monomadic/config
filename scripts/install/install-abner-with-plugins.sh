#!/usr/bin/env bash
# Update the provider checkouts, link every Abner plugin we work on into
# ~/src/abner/plugins, build each one as a library into ~/.config/abner/plugins
# (`cargo install-plugins`), and install the plain Abner.app (install-abner.sh),
# which loads those libraries at launch.
. "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib/git-source-install.sh"
script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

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
  "skintone crates/abner-skintone skintone"
  "apple-compressor-rs crates/abner-apple-frc abner-apple-frc"
)
# Research adapters in topaz-kit come and go with the research: one that is
# missing is skipped with a warning. When one is promoted, move its line up.
# An optional fourth field names data inside the checkout that the plugin's
# build needs (it may live on an external drive): while it is missing the
# plugin is skipped with a warning and its installed library is kept.
research=(
  "topaz-kit probes/astra-abner-adapter astra-research"
  "topaz-kit probes/minimax-remover-abner-adapter minimax-remover-research"
  "topaz-kit probes/precise-abner-adapter precise26-research local/hyperion25-mlx-runtime"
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

# Abner first: the plugins are built against the processor API of the
# checkout the app is then built from.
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

# Sync each provider once, in the order it first appears.
providers=()
for spec in "${production[@]}" ${research[@]+"${research[@]}"}; do
  read -r repo _ _ <<< "$spec"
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
  if link_plugin "$repo_home/$repo/$path" "$name"; then
    linked+=("$name")
  else
    printf '  Update the %s checkout and retry.\n' "$repo" >&2
    failed=1
  fi
done
held=()
for spec in ${research[@]+"${research[@]}"}; do
  read -r repo path name needs <<< "$spec"
  if [[ -n ${needs:-} && ! -e "$repo_home/$repo/$needs" ]]; then
    _gsi_warn "skipping $name: $repo/$needs is missing; keeping its installed library"
    [[ -L "$plugins/$name" ]] && rm -- "$plugins/$name"
    held+=("$name")
    continue
  fi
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

# Build every linked plugin as a library into ~/.config/abner/plugins. Cargo
# is incremental, so an unchanged tree is quick. The helper removes the
# libraries of plugins a full run did not build, so while a plugin is held
# back the others are named one by one (--dylib) and nothing is pruned.
command -v cargo >/dev/null 2>&1 || _gsi_die "cargo not found on PATH"
grep -q '^install-plugins *=' "$abner/.cargo/config.toml" 2>/dev/null ||
  _gsi_die "$abner has no \`cargo install-plugins\`; update Abner and retry"
selection=()
if (( ${#held[@]} )); then
  for manifest in "$plugins"/*/Cargo.toml; do
    [[ -f "$manifest" ]] || continue
    name=${manifest%/Cargo.toml}; name=${name##*/}
    [[ $name == defaults ]] || selection+=(--dylib "$name")
  done
fi
printf 'Building plugin libraries from %s...\n' "$abner"
if ! (cd -- "$abner" && ABNER_PLUGINS="$plugins" cargo install-plugins ${selection[@]+"${selection[@]}"}); then
  _gsi_warn "some plugin libraries failed to build (listed above); installing the app anyway"
  failed=1
fi

# install-abner.sh sees no pull of its own here (Abner was synced above), and
# then only compares dates, which miss a commit made before the last install and
# pulled after it. The bundle records the commit it was built from: any other
# one checked out means a rebuild, also after a run that stopped halfway.
installed_commit=$(/usr/libexec/PlistBuddy -c 'Print :AbnerGitHash' /Applications/Abner.app/Contents/Info.plist 2>/dev/null || true)
checked_out=$(git -C "$abner" rev-parse --short HEAD)
if [[ -n "$installed_commit" && "$installed_commit" != "$checked_out" ]]; then
  printf '  Abner.app was built from %s; %s is checked out\n' "$installed_commit" "$checked_out"
  export FORCE=1
fi

# The plain app, built and installed the way `update abner` does it.
SRC_PATH="$repo_home" "$script_dir/install-abner.sh" || exit
exit "$failed"
