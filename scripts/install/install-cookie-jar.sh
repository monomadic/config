#!/usr/bin/env bash
# Register bin/cookie-jar-host as the native-messaging host of the Cookie Jar
# extension (config/cookie-jar/extension). Deploy first: the browser runs the
# deployed ~/.local/bin/cookie-jar-host symlink.
#
# The host manifest needs an absolute path and does no ~ expansion, so it is
# generated here instead of being checked in.

set -euo pipefail

HOST_NAME="local.cookie_jar"
# Fixed by the "key" in the extension's manifest.json.
EXTENSION_ID="jojiaafjmbkjbblfnbpkgabadndoeccn"
# ~/src/yt-download/extension copies cookies through this host before it queues
# a page. Its ID is pinned the same way.
YT_DOWNLOAD_EXTENSION_ID="acokhkbfnonnllampaadpbnjceafjmfd"
INSTALL_DIR="${INSTALL_DIR:-$HOME/.local/bin}"
HOST_PATH="$INSTALL_DIR/cookie-jar-host"
APP_SUPPORT="${APP_SUPPORT:-$HOME/Library/Application Support}"

if [[ ! -x "$HOST_PATH" ]]; then
  echo "error: $HOST_PATH not found; run scripts/setup/deploy.sh first" >&2
  exit 1
fi

# The jar holds login sessions in plain text: keep it to this user. Creating
# the file here also stops yt-dlp from creating it world-readable.
JAR_DIR="${JAR_DIR:-$HOME/.cookies}"
mkdir -p "$JAR_DIR"
chmod 700 "$JAR_DIR"
if [[ ! -e "$JAR_DIR/cookies.txt" ]]; then
  (umask 077 && printf '# Netscape HTTP Cookie File\n' >"$JAR_DIR/cookies.txt")
fi

installed=0
for browser_dir in "BraveSoftware/Brave-Browser" "Google/Chrome" "Chromium"; do
  [[ -d "$APP_SUPPORT/$browser_dir" ]] || continue
  dir="$APP_SUPPORT/$browser_dir/NativeMessagingHosts"
  mkdir -p "$dir"
  cat >"$dir/$HOST_NAME.json" <<EOF
{
  "name": "$HOST_NAME",
  "description": "Writes the Cookie Jar extension's cookies to ~/.cookies/cookies.txt",
  "path": "$HOST_PATH",
  "type": "stdio",
  "allowed_origins": ["chrome-extension://$EXTENSION_ID/", "chrome-extension://$YT_DOWNLOAD_EXTENSION_ID/"]
}
EOF
  echo "registered: $dir/$HOST_NAME.json"
  installed=1
done

if (( ! installed )); then
  echo "error: no Brave, Chrome or Chromium profile directory found" >&2
  exit 1
fi

cat <<EOF

Load the extension once per browser: brave://extensions -> Developer mode ->
Load unpacked -> $HOME/.config/cookie-jar/extension
Then pin "Cookie Jar" and click it on a logged-in site.
EOF
