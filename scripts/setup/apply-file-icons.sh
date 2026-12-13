#!/usr/bin/env bash

set -euo pipefail

DOTFILES_DIR="$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)"
ICON_DIR="$DOTFILES_DIR/assets/icons"

SEARCH_DIRS=(
  "/Applications"
  "$HOME/Applications"
)

if [[ -t 1 ]]; then
  RED="$(tput setaf 1 2>/dev/null || true)"
  RESET="$(tput sgr0 2>/dev/null || true)"
else
  RED=""
  RESET=""
fi

warn() {
  printf '%s%s%s\n' "$RED" "$*" "$RESET"
}

if [[ "${OSTYPE:-}" != darwin* ]]; then
  exit 0
fi

if ! command -v fileicon >/dev/null 2>&1; then
  echo "Skipping app icon overrides: fileicon is not installed."
  exit 0
fi

if [[ ! -d "$ICON_DIR" ]]; then
  echo "Skipping app icon overrides: icon directory not found at $ICON_DIR."
  exit 0
fi

ICON_MAPPINGS=(
  "1Password.app|1password-black.icns"
  "Brave Browser.app|brave.icns"
  "Claude.app|claude.png"
  "DaVinci Resolve.app|davinci-resolve-01.icns"
  "Firefox.app|firefox1.icns"
  "ForkLift.app|folder-full-blue.icns"
  "Logic Pro.app|logic-pro-01.icns"
  "Helium.app|Applications/Helium.png"
  "kitty.app|Applications/Kitty.png"
  "Numi.app|numi.icns"
  "Spotify.app|spotify-02.icns"
  "Telegram Desktop.app|telegram.icns"
  "VirtualDJ.app|virtualdj-06.png"
)

# Apps installed by a root installer have root-owned bundles in /Applications;
# fileicon then needs sudo to write the icon resource into the bundle.
SUDO_READY=-1

sudo_available() {
  # Cache the result: prompt for a password at most once per run.
  if (( SUDO_READY >= 0 )); then
    return $SUDO_READY
  fi

  if ! command -v sudo >/dev/null 2>&1; then
    SUDO_READY=1
  elif sudo -n true 2>/dev/null; then
    SUDO_READY=0
  elif [[ -t 0 ]]; then
    echo "Some apps are root-owned; sudo is required to set their icons."
    if sudo -v; then
      SUDO_READY=0
    else
      SUDO_READY=1
    fi
  else
    SUDO_READY=1
  fi

  return $SUDO_READY
}

find_app_path() {
  local app_name="$1"
  local dir
  for dir in "${SEARCH_DIRS[@]}"; do
    if [[ -e "$dir/$app_name" ]]; then
      printf '%s\n' "$dir/$app_name"
      return 0
    fi
  done
  return 1
}

applied=0
attempted=0
failed=0
missing_apps=0
missing_icons=0
needs_root=0

for mapping in "${ICON_MAPPINGS[@]}"; do
  app_name="${mapping%%|*}"
  icon_name="${mapping##*|}"
  icon_path="$ICON_DIR/$icon_name"

  if [[ ! -f "$icon_path" ]]; then
    warn "Skipping $app_name: icon asset not found at $icon_path."
    missing_icons=$((missing_icons + 1))
    continue
  fi

  if ! app_path="$(find_app_path "$app_name")"; then
    warn "Skipping $app_name: app not found in expected locations."
    missing_apps=$((missing_apps + 1))
    continue
  fi

  runner=()
  if [[ ! -w "$app_path" ]]; then
    if sudo_available; then
      runner=(sudo)
    else
      warn "Skipping $app_name: $app_path needs root and sudo is unavailable."
      needs_root=$((needs_root + 1))
      continue
    fi
  fi

  echo "$app_name: apply $icon_name -> $app_path"
  attempted=$((attempted + 1))
  if ${runner[@]+"${runner[@]}"} fileicon set "$app_path" "$icon_path"; then
    applied=$((applied + 1))
  else
    warn "Warning: failed to apply icon for $app_name at $app_path; continuing."
    failed=$((failed + 1))
  fi
done

if (( attempted == 0 )); then
  warn "No matching macOS apps found for icon overrides."
elif (( applied == 0 )); then
  warn "No macOS app icons were applied."
fi

echo "Applied: $applied"
echo "Missing apps: $missing_apps"
echo "Missing icons: $missing_icons"

if (( needs_root > 0 )); then
  warn "Skipped (need root): $needs_root"
fi

if (( failed > 0 )); then
  warn "Failed: $failed"
fi
