#!/bin/zsh -f
# Add Glimmer as an opt-in Codex desktop provider. Requires the same GGUF
# files, bundled Metal runtime and model catalog used by bin/glimmer.
set -eu
umask 077
label=com.nom.glimmer
domain=gui/$(id -u)
dir="$HOME/.local/share/glimmer/desktop"
server="$HOME/.local/share/glimmer/llama-b13792/llama-server"
catalog="$HOME/.local/bin/lib/glimmer-models.json"
plist="$HOME/Library/LaunchAgents/$label.plist"
config="$HOME/.codex/config.toml"
cli=/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex
root=${GLIMMER_DIR:-/Volumes/DiscPro2TB/Models/muse-glimmer-1.5-30b}
model="$root/Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf"
vision="$root/mmproj-Muse-Glimmer-1.5-30B-INT4.gguf"
port=19474
for file in "$model" "$vision" "$cli" "$catalog" "$server" "$config"; do
  [[ -s "$file" && ! -e "$file.aria2" ]] || { print -u2 "Missing or incomplete: $file"; exit 1; }
done
mkdir -p "$dir/public" "$dir/empty" "$HOME/Library/LaunchAgents"
if [[ ! -s "$dir/token" ]]; then uuidgen > "$dir/token"; fi
cp "$catalog" "$dir/public/catalog.json"
cat > "$dir/glimmer.ini" <<INI
[muse-glimmer-1.5]
model = $model
mmproj = $vision
ctx-size = 65536
parallel = 1
cache-ram = 0
cache-type-k = q8_0
cache-type-v = q8_0
gpu-layers = 99
flash-attn = on
image-max-tokens = 4096
temp = 1.0
top-p = 0.95
top-k = 64
reasoning-effort = high
sleep-idle-seconds = 300
INI

# The static directory contains only the model description, never the key.
python3 - "$plist" "$label" "$server" "$port" "$dir" <<'PY'
from pathlib import Path
import plistlib, sys
plist, label, server, port, root = sys.argv[1:]
args = [server, '--host', '127.0.0.1', '--port', port, '--offline',
        '--no-slots', '--cors-origins', 'localhost', '--api-key-file', root+'/token',
        '--models-dir', root+'/empty', '--models-preset', root+'/glimmer.ini',
        '--models-max', '1', '--path', root+'/public']
path = Path(plist)
if path.exists() and plistlib.loads(path.read_bytes())['ProgramArguments'][0] != server:
    sys.exit('A different service already owns this label')
path.write_bytes(plistlib.dumps(dict(Label=label, ProgramArguments=args,
    RunAtLoad=True, KeepAlive={'SuccessfulExit':False}, ThrottleInterval=30,
    StandardErrorPath=root+'/service.log')))
PY
plutil -lint "$plist"
if launchctl print "$domain/$label" >/dev/null 2>&1; then
  launchctl bootout "$domain/$label"
fi
launchctl bootstrap "$domain" "$plist"
for attempt in {1..30}; do
  if curl -qfs --noproxy '*' --max-time 2 -H "Authorization: Bearer $(cat "$dir/token")" \
    "http://127.0.0.1:$port/catalog.json" | cmp -s "$catalog" -; then
    break
  fi
  if (( attempt == 30 )); then print -u2 "See $dir/service.log"; exit 1; fi
  sleep 1
done

# Validate the addition before appending. Do not change the default provider.
python3 - "$config" "$port" "$dir" "$cli" <<'PY'
import json, os, subprocess, sys, tempfile, tomllib
from pathlib import Path
path, port, root, cli = sys.argv[1:]
path = Path(path)
before = path.read_bytes()
base = f'http://127.0.0.1:{port}'
section = f'''
[model_providers.glimmer]
name = "Glimmer"
base_url = "{base}/v1"
wire_api = "responses"
model_catalog_url = "{base}/catalog.json"

[model_providers.glimmer.auth]
command = "/bin/cat"
args = [{json.dumps(root+'/token')}]
'''
old = tomllib.loads(before.decode()).get('model_providers', {}).get('glimmer')
if old is not None:
    if old != tomllib.loads(section)['model_providers']['glimmer']:
        sys.exit('Existing Glimmer provider differs. Left it unchanged.')
    sys.exit(0)
with tempfile.TemporaryDirectory() as tmp:
    (Path(tmp)/'config.toml').write_bytes(before + section.encode())
    subprocess.run([cli, 'app-server', '--print-startup-config'], check=True,
                   stdout=subprocess.DEVNULL, env=dict(os.environ, CODEX_HOME=tmp))
if path.read_bytes() != before:
    sys.exit('Codex configuration changed during setup. Run again.')
with path.open('ab') as handle:
    handle.write(section.encode())
PY
