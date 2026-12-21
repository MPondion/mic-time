"""Writes the licences of every library in the released programs.

Usage, from the repository: python scripts/notices.py OUTPUT.txt
Needs cargo, and `npm ci` done in apps/desktop.
"""
import json, pathlib, re, subprocess, sys

root = pathlib.Path(__file__).resolve().parent.parent
LICENCE = re.compile(r"^(licen[cs]e|copying|notice|copyright|ofl|unlicense)", re.I)


def texts(folder):
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and LICENCE.match(f.name)]
    return [f.read_text("utf-8", "replace").strip() for f in files]


def crates():
    """Libraries linked into the PC program and the phone engine, not build or test tools."""
    for target, package in [("x86_64-pc-windows-msvc", "mic-desktop"), ("aarch64-linux-android", "mic-android")]:
        meta = json.loads(subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
            cwd=root, capture_output=True, check=True, encoding="utf-8").stdout)
        packages = {p["id"]: p for p in meta["packages"]}
        nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
        todo = [i for i, p in packages.items() if p["name"] == package]
        seen = set()
        while todo:
            i = todo.pop()
            if i in seen:
                continue
            seen.add(i)
            todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
        for i in seen:
            p = packages[i]
            if p["source"]:
                yield p["name"], p["version"], p["license"], p["repository"], pathlib.Path(p["manifest_path"]).parent


def npm():
    lock = json.loads((root / "apps/desktop/package-lock.json").read_text("utf-8"))
    for path, p in lock["packages"].items():
        if path and not p.get("dev") and not p.get("optional"):
            yield path.split("node_modules/")[-1], p["version"], p.get("license"), None, root / "apps/desktop" / path


ANDROID = """Phone app, besides the Rust libraries above:
AndroidX, Jetpack Compose and Material 3 (Apache-2.0), Kotlin and kotlinx.coroutines (Apache-2.0),
Java Native Access 5.19.1 (Apache-2.0 or LGPL-2.1, used under Apache-2.0)."""

found = {(n, v): (l, r, f) for n, v, l, r, f in [*crates(), *npm()]}
groups, missing = {}, []
for (name, version), (licence, repo, folder) in sorted(found.items()):
    line = f"{name} {version} ({licence}){' ' + repo if repo else ''}"
    body = texts(folder)
    if not body:
        missing.append(line)
    for text in body:
        groups.setdefault(text, []).append(line)
font = root / "apps/android/licenses/HankenGrotesk-OFL.txt"
groups.setdefault(font.read_text("utf-8").strip(), []).append("Hanken Grotesk, the typeface")
rule = "\n\n" + "=" * 78 + "\n\n"
parts = ["Mic Time is built with the work of others. Thank you.\nLicences of the libraries it contains follow.", ANDROID]
parts += ["\n".join(sorted(set(names))) + "\n\n" + text for text, names in groups.items()]
if missing:
    parts.append("Published without a licence file; the licence is the one named:\n\n" + "\n".join(missing))
apache = (root / "LICENSE-APACHE").read_text("utf-8").strip()
if apache not in groups:
    parts.append("Apache License 2.0, for the libraries above under it\n\n" + apache)
pathlib.Path(sys.argv[1]).write_text(rule.join(parts) + "\n", "utf-8", newline="\n")
print(len(found), "libraries,", len(groups), "texts,", len(missing), "without a licence file")
