#!/usr/bin/env python3
"""Writes THIRD-PARTY-NOTICES.txt: every crate in Cargo.lock (but HotDock itself) with its
licence, the licence text it ships (the MIT one where there is a choice), and Inter's.

Run it from the repository's root after the dependencies change; it reads the crates'
sources where Cargo keeps them (~/.cargo/registry/src)."""
import glob, os, re, sys

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
lock = open(os.path.join(root, "Cargo.lock"), encoding="utf-8").read()
crates = re.findall(r'\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"', lock)
registry = glob.glob(os.path.expanduser("~/.cargo/registry/src/*/"))

out = ["Third-party notices for HotDock",
       "",
       "HotDock is MIT licensed (see LICENSE). It is built with the crates below; where a",
       "crate may be used under more than one licence, HotDock uses it under the MIT licence.",
       "Inter, the typeface built into the program, is under the SIL Open Font License 1.1.",
       ""]
texts = []
for name, version in sorted(crates):
    if name == "hotdock":
        continue
    folder = next((os.path.join(r, f"{name}-{version}") for r in registry if os.path.isdir(os.path.join(r, f"{name}-{version}"))), None)
    if folder is None:
        sys.exit(f"{name} {version}: its sources are not in Cargo's registry; run cargo fetch first")
    manifest = open(os.path.join(folder, "Cargo.toml"), encoding="utf-8").read()
    licence = re.search(r'^license = "([^"]+)"', manifest, re.M).group(1)
    out.append(f"- {name} {version}: {licence}")
    files = sorted(f for f in os.listdir(folder) if re.match(r"(?i)licen[cs]e[-_]?mit|copying", f))
    files += sorted(f for f in os.listdir(folder) if re.match(r"(?i)licen[cs]e[-_]unicode", f))
    for file in files:
        text = open(os.path.join(folder, file), encoding="utf-8").read().strip()
        if "COPYING" in file.upper() and "MIT" not in text:
            continue
        texts.append((f"{name} {version} ({file})", text))

out.append("")
for title, text in texts:
    out += ["=" * 78, title, "=" * 78, "", text, ""]
ofl = open(os.path.join(root, "assets", "fonts", "OFL.txt"), encoding="utf-8").read().strip()
out += ["=" * 78, "Inter (assets/fonts/OFL.txt)", "=" * 78, "", ofl, ""]
open(os.path.join(root, "THIRD-PARTY-NOTICES.txt"), "w", encoding="utf-8", newline="\r\n").write("\n".join(out))
print(f"{len(crates) - 1} crates, {len(texts)} licence texts")
