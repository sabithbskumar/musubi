#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.txt: the license texts of every crate built into the binary, and of
the bundled fonts, to ship next to release binaries (MIT and Apache-2.0 both ask for their notices
to come with copies of the code).

Usage: scripts/third-party-licenses.py [target-triple] > THIRD-PARTY-LICENSES.txt
The target defaults to the host's. Needs the dependencies downloaded (any cargo build does it).
"""
import json
import os
import re
import subprocess
import sys

LICENSE_FILE = re.compile(r"^(licen[cs]e|copying|notice|copyright)([-_.].*)?$", re.I)
# Font license files that don't match the pattern above, by crate.
EXTRA = {"epaint_default_fonts": ["fonts/OFL.txt", "fonts/UFL.txt", "fonts/Hack-Regular.txt", "fonts/emoji-icon-font-mit-license.txt"]}


def host_target():
    out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    return next(l.split(": ", 1)[1] for l in out.splitlines() if l.startswith("host: "))


def main():
    root_dir = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    target = sys.argv[1] if len(sys.argv) > 1 else host_target()
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--filter-platform", target],
        cwd=root_dir, capture_output=True, text=True, check=True).stdout)
    pkgs = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = meta["resolve"]["root"]
    # Walk normal (not dev or build-only) dependencies from the root: what ends up in the binary.
    seen, todo = set(), [root]
    while todo:
        n = nodes[todo.pop()]
        for d in n["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]) and d["pkg"] not in seen:
                seen.add(d["pkg"])
                todo.append(d["pkg"])
    out = [
        "Third-party software in Musubi",
        "===================================",
        "",
        f"Musubi includes the following crates (for {target}) and fonts. Their licenses follow.",
        "",
    ]
    # Fonts bundled by Musubi itself.
    with open(os.path.join(root_dir, "assets/fonts/OFL.txt"), encoding="utf-8") as f:
        out += ["-" * 78, "Noto Sans, Noto Sans Mono (assets/fonts): SIL Open Font License 1.1", "-" * 78, "", f.read().strip(), ""]
    out += ["-" * 78, "Phosphor Icons (in egui-phosphor): MIT License, https://github.com/phosphor-icons/homepage", "-" * 78, ""]
    missing = []
    printed = {}
    for pid in sorted(seen, key=lambda i: (pkgs[i]["name"], pkgs[i]["version"])):
        p = pkgs[pid]
        d = os.path.dirname(p["manifest_path"])
        files = sorted(f for f in os.listdir(d) if LICENSE_FILE.match(f) and os.path.isfile(os.path.join(d, f)))
        files += [f for f in EXTRA.get(p["name"], []) if os.path.isfile(os.path.join(d, f))]
        out += ["-" * 78, f"{p['name']} {p['version']}: {p.get('license') or 'see below'}"]
        if p.get("repository"):
            out.append(p["repository"])
        out += ["-" * 78, ""]
        if not files:
            missing.append(f"{p['name']} {p['version']}")
            out += [f"(No license file in the published crate. Licensed under {p.get('license')}.)", ""]
        for f in files:
            with open(os.path.join(d, f), encoding="utf-8", errors="replace") as fh:
                text = fh.read().strip()
            # Many crates carry the very same text (Apache-2.0 above all): print it once.
            key = " ".join(text.split())
            if key in printed:
                out += [f"[{f}] Same text as {printed[key]} above.", ""]
            else:
                printed[key] = f"{p['name']} {p['version']} [{f}]"
                out += [f"[{f}]", "", text, ""]
    sys.stdout.write("\n".join(out) + "\n")
    print(f"{len(seen)} crates; without a license file: {', '.join(missing) or 'none'}", file=sys.stderr)


if __name__ == "__main__":
    main()
