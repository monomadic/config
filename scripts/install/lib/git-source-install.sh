#!/usr/bin/env bash
# Shared driver for installers that build from an upstream git checkout rather
# than from this repo's own src/ tree.
#
# src/ holds source that lives *in* this repo. These tools don't — they are
# separate repositories that happen to be mine. So the checkout belongs in
# $SRC_PATH (default ~/src, exported by config/zsh/zshenv.zsh), and the
# installer's job is to keep that checkout current and the installed binary in
# step with it.
#
# Re-running an installer is the normal way to use it: the first run clones and
# builds, and every run after that fetches, fast-forwards if upstream has moved,
# and rebuilds only when something actually changed.
#
# Usage:
#   . "$(dirname "$0")/lib/git-source-install.sh"
#   git_source_install <name> <repo-url> <cargo|go> [binary-name]
# An empty URL requires an existing checkout. Sync it only if it has an origin.
#   git_source_install <name> <repo-url> app <AppName> [launcher]
#
#   git_source_install <name> <repo-url> bundle <installed-executable>
# The bundle installer defines install_bundle <checkout> for its own build system.
#
# The `app` kind prefers the checkout's cargo bundle alias and falls back to
# packaging/build-app.sh. The install is
# /Applications/<AppName>.app, and
# ~/.local/bin/<name> becomes a two-line shim into the bundle's launcher so the
# absolute paths in GUI-launched config keep working. Not a symlink — the
# launcher finds its real binary from its own path.

set -euo pipefail

SRC_PATH="${SRC_PATH:-$HOME/src}"
INSTALL_DIR="${INSTALL_DIR:-$HOME/.local/bin}"
# Shared with bin/update (bin/lib/install-staleness.zsh): <name>.commit holds
# the commit the installed build was made from.
GSI_STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/fzf-app-store"

_gsi_warn() { printf 'Warning: %s\n' "$*" >&2; }
_gsi_die() { printf 'Error: %s\n' "$*" >&2; exit 1; }

# Is the working tree dirty? Refuse to fast-forward over local edits.
_gsi_dirty() {
  local src="$1"
  ! git -C "$src" diff --quiet --ignore-submodules HEAD 2>/dev/null
}

# Any local change at all, untracked files included. Such a tree is always
# rebuilt: it is what gets built, and its version reads <commit>-unstaged.
_gsi_local_changes() {
  [ -n "$(git -C "$1" status --porcelain 2>/dev/null)" ]
}

_gsi_version() {
  local src="$1" v
  v="$(git -C "$src" rev-parse --short HEAD 2>/dev/null || echo unknown)"
  _gsi_local_changes "$src" && v="$v-unstaged"
  echo "$v"
}

# Sync the checkout to upstream. Echoes "1" when the tree moved, "0" otherwise.
# Never destructive: a dirty tree or a local commit upstream doesn't have means
# we leave it exactly as it is and say so.
_gsi_sync() {
  local src="$1" moved=0 branch upstream local_rev remote_rev

  if ! git -C "$src" fetch --quiet --prune origin 2>/dev/null; then
    _gsi_warn "could not fetch origin for ${src##*/}; using the checkout as-is"
    echo 0; return
  fi

  branch="$(git -C "$src" rev-parse --abbrev-ref HEAD 2>/dev/null || echo HEAD)"
  if [ "$branch" = "HEAD" ]; then
    _gsi_warn "${src##*/} is in detached HEAD; not updating"
    echo 0; return
  fi

  # Prefer the configured upstream; fall back to origin/<branch>.
  upstream="$(git -C "$src" rev-parse --abbrev-ref --symbolic-full-name '@{upstream}' 2>/dev/null \
              || echo "origin/$branch")"
  local_rev="$(git -C "$src" rev-parse HEAD)"
  # --verify: a plain rev-parse echoes a name it cannot resolve.
  remote_rev="$(git -C "$src" rev-parse --verify --quiet "$upstream^{commit}" 2>/dev/null || true)"

  if [ -z "$remote_rev" ]; then
    _gsi_warn "${src##*/} has no upstream branch ($upstream); not updating"
  elif [ "$local_rev" = "$remote_rev" ]; then
    printf '  %s is at %s (up to date)\n' "${src##*/}" "$(echo "$local_rev" | cut -c1-8)" >&2
  elif git -C "$src" merge-base --is-ancestor "$local_rev" "$remote_rev"; then
    # Upstream is strictly ahead — the case this whole script exists for.
    if _gsi_dirty "$src"; then
      _gsi_warn "${src##*/} has uncommitted changes; not fast-forwarding to $upstream"
    else
      printf '  %s: %s -> %s\n' "${src##*/}" \
        "$(echo "$local_rev" | cut -c1-8)" "$(echo "$remote_rev" | cut -c1-8)" >&2
      git -C "$src" merge --ff-only --quiet "$upstream"
      moved=1
    fi
  else
    # Local commits upstream doesn't have, or a diverged history. Not ours to
    # resolve; building what is checked out is still the right thing.
    _gsi_warn "${src##*/} is ahead of or diverged from $upstream; leaving the checkout alone"
  fi

  echo "$moved"
}

# The installed binary is stale if it was built from another commit than the
# one checked out. Catches the checkout being moved by hand — forwards, or to
# a branch whose tip is *older* than the install, which no timestamp shows.
# With no record of the built commit (an install from before the record
# existed), fall back to dates: stale if it predates the checked-out commit.
# For an app, $dest is the bundle, whose mtime changes on install.
_gsi_binary_is_stale() {
  local src="$1" dest="$2" name="$3" commit_epoch binary_epoch built

  [ -x "$dest" ] || return 0

  if [ -s "$GSI_STATE_DIR/$name.commit" ]; then
    built="$(cat "$GSI_STATE_DIR/$name.commit")"
    [ "$built" != "$(git -C "$src" rev-parse HEAD 2>/dev/null)" ]
    return
  fi

  commit_epoch="$(git -C "$src" log -1 --format=%ct 2>/dev/null || echo 0)"
  binary_epoch="$(stat -f %m "$dest" 2>/dev/null || stat -c %Y "$dest" 2>/dev/null || echo 0)"

  [ "$commit_epoch" -gt "$binary_epoch" ]
}

_gsi_build() {
  local kind="$1" src="$2" dest="$3" binname="$4"

  case "$kind" in
    cargo)
      command -v cargo >/dev/null 2>&1 || _gsi_die "cargo not found on PATH"
      ( cd "$src" && cargo build --release )
      install -m 755 "$src/target/release/$binname" "$dest"
      ;;
    go)
      command -v go >/dev/null 2>&1 || _gsi_die "go toolchain not found on PATH"
      ( cd "$src" && go build -ldflags='-s -w' -o "$dest" . )
      ;;
    bundle)
      install_bundle "$src"
      [ -x "$dest" ] || _gsi_die "missing bundle executable: $dest"
      ;;
    app)
      command -v cargo >/dev/null 2>&1 || _gsi_die "cargo not found on PATH"
      # Check after syncing. A global cargo-bundle may lack --install.
      if [ -f "$src/.cargo/config.toml" ] && awk '
        /^[[:space:]]*\[/ { aliases = ($1 == "[alias]") }
        aliases && /^[[:space:]]*bundle[[:space:]]*=/ { found = 1 }
        END { exit !found }
      ' "$src/.cargo/config.toml"; then
        ( cd "$src" && cargo bundle --install ) || return 1
      elif [ -x "$src/packaging/build-app.sh" ]; then
        "$src/packaging/build-app.sh" --install || return 1
      else
        _gsi_die "$src has no bundle alias or packaging/build-app.sh"
      fi
      [ -x "$dest/Contents/MacOS/$binname" ] || _gsi_die "missing app launcher: $binname"
      ;;
    *)
      _gsi_die "unknown build kind: $kind"
      ;;
  esac
}

# ~/.local/bin/<name> for an app: exec the bundle's launcher.
_gsi_app_shim() {
  local shim="$1" launcher="$2"
  printf '#!/bin/sh\nexec "%s" "$@"\n' "$launcher" >"$shim.tmp"
  chmod 755 "$shim.tmp"
  mv -f "$shim.tmp" "$shim"
}

git_source_install() {
  local name="$1" url="$2" kind="$3" binname="${4:-$1}"
  local src="$SRC_PATH/$name"
  local dest="$INSTALL_DIR/$binname"
  local rebuild=0

  if [ "$kind" = app ]; then
    [ -n "${4:-}" ] || _gsi_die "app installs need the bundle name: git_source_install $name <url> app <AppName> [launcher]"
    dest="/Applications/$4.app"
    binname="${5:-$name}"
  elif [ "$kind" = bundle ]; then
    dest="${4:?bundle installs need the installed executable path}"
    binname="${dest##*/}"
  fi

  mkdir -p "$SRC_PATH" "$INSTALL_DIR"

  if [ ! -e "$src" ]; then
    [ -n "$url" ] || _gsi_die "Missing local checkout at $src. No clone URL configured."
    echo "Cloning $url -> $src"
    git clone --quiet "$url" "$src"
    rebuild=1
  elif [ ! -d "$src/.git" ]; then
    _gsi_die "$src exists but is not a git checkout; move it aside and re-run"
  elif [ -n "$url" ] || git -C "$src" remote get-url origin >/dev/null 2>&1; then
    [ "$(_gsi_sync "$src")" = "1" ] && rebuild=1
  fi

  # Every rebuild says why — "up to date" followed by a silent compile reads
  # like a bug.
  if [ ! -e "$dest" ]; then
    echo "  $binname is not installed at $dest"
    rebuild=1
  elif [ ! -x "$dest" ]; then
    echo "  $dest exists but is not executable"
    rebuild=1
  elif _gsi_local_changes "$src"; then
    echo "  $name has local changes; building the working tree as $(_gsi_version "$src")"
    rebuild=1
  elif _gsi_binary_is_stale "$src" "$dest" "$name"; then
    echo "  $binname was not built from the checked-out commit"
    rebuild=1
  fi

  if [ "${FORCE:-0}" = "1" ] && [ "$rebuild" = "0" ]; then
    echo "  FORCE=1; rebuilding regardless"
    rebuild=1
  fi

  if [ "$rebuild" = "1" ]; then
    echo "Building $name from $src..."
    _gsi_build "$kind" "$src" "$dest" "$binname"
    # A build of a tree with local changes is no commit's build: the suffix
    # matches no HEAD, so it is rebuilt once the tree is clean.
    mkdir -p "$GSI_STATE_DIR"
    if _gsi_local_changes "$src"; then
      echo "$(git -C "$src" rev-parse HEAD)-unstaged" >"$GSI_STATE_DIR/$name.commit"
    else
      git -C "$src" rev-parse HEAD >"$GSI_STATE_DIR/$name.commit"
    fi
    echo "installed: $dest ($(_gsi_version "$src"))"
  else
    echo "$binname is current: $dest"
  fi

  # Rewritten every run: cheap, and it repairs a shim deleted by hand.
  if [ "$kind" = app ]; then
    _gsi_app_shim "$INSTALL_DIR/$name" "$dest/Contents/MacOS/$binname"
    echo "  cli shim: $INSTALL_DIR/$name"
  fi
}
