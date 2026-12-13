"""Index named Video weight revisions across mounted app, archive and runtime stores."""

import argparse
import hashlib
import json
import re
from pathlib import Path


REVISION = re.compile(r"([\w-]+)-v(\d+)(?:-|\.|$)", re.ASCII)
RUNTIME_SUFFIXES = {".mlmodel", ".mlpackage", ".onnx", ".safetensors"}


def inventory(roots):
    models = {}

    def record(path, kind, location):
        match = REVISION.match(path.name)
        if match:
            code = f"{match[1]}-{match[2]}"
            locations = models.setdefault(code, {}).setdefault(kind, {})
            locations.setdefault(location, []).append(str(path))

    for kind, location, directory in roots:
        root = Path(directory)
        if not root.is_dir():
            continue
        if kind == "weights":
            for path in root.glob("*.tz3"):
                if path.is_file():
                    record(path, kind, location)
        elif kind == "runtime":
            for pack in root.iterdir():
                if pack.is_dir():
                    for path in pack.iterdir():
                        if path.suffix.lower() in RUNTIME_SUFFIXES and path.exists():
                            record(path, kind, location)
    return models


def same_weights(locations):
    """Verify whole filename sets before reading potentially large weight files."""
    groups = {}
    for label, paths in locations.items():
        ordered = sorted(map(Path, paths), key=lambda path: path.name)
        key = tuple((path.name, path.stat().st_size) for path in ordered)
        groups.setdefault(key, []).append((label, ordered))
    for group in groups.values():
        if len(group) < 2:
            continue
        by_content = {}
        for label, paths in group:
            digests = []
            for path in paths:
                digest = hashlib.sha256()
                with path.open("rb") as source:
                    for block in iter(lambda: source.read(1024 * 1024), b""):
                        digest.update(block)
                digests.append(digest.digest())
            by_content.setdefault(tuple(digests), []).append(label)
        for labels in by_content.values():
            if len(labels) > 1:
                yield "Verified identical weight sets: " + ", ".join(labels)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["scan", "detail", "verify"])
    parser.add_argument("index", type=Path)
    parser.add_argument("code", nargs="?")
    parser.add_argument("--root", nargs=3, action="append", default=[])
    args = parser.parse_args()
    if args.action == "scan":
        models = inventory(args.root)
        args.index.write_text(json.dumps(models))
        for code, entry in sorted(models.items()):
            weights = ", ".join(entry.get("weights", {})) or "none seen"
            runtime = ", ".join(entry.get("runtime", {})) or "no filename match"
            print(f"{code}\tweights: {weights} · runtime: {runtime}")
        return
    models = inventory(args.root) if args.action == "verify" else json.loads(args.index.read_text())
    if args.code not in models:
        parser.exit(1, f"{args.code} is unavailable; rescan the inventory.\n")
    entry = models[args.code]
    for kind, locations in entry.items():
        for label, paths in locations.items():
            print(f"{kind} · {label}")
            for path in sorted(paths):
                print("  " + path)
    if args.action == "verify":
        matches = list(same_weights(entry.get("weights", {})))
        print("\n" + "\n".join(matches or ["No identical encrypted weight sets verified."]))


if __name__ == "__main__":
    main()
