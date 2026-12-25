# Writes THIRD-PARTY-NOTICES.txt from the crates built for Windows.
# Run after changing dependencies: python notices.py
import json, pathlib, subprocess
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-msvc"]))
used = {n["id"] for n in meta["resolve"]["nodes"]}
texts, crates = {}, []
def licence_files(folder, root):
    while True:
        found = sorted(p for p in folder.iterdir() if p.is_file()
                       and p.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")))
        # A crate from a git repository may keep its licence at the top of it.
        if found or root is None or folder == root:
            return found
        folder = folder.parent
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if p["id"] not in used or p["name"].startswith("wave-"):
        continue
    folder = pathlib.Path(p["manifest_path"]).parent
    root = None
    if (p["source"] or "").startswith("git+"):
        root = next((d for d in [folder, *folder.parents] if (d / ".git").exists()), None)
    crates.append(f'{p["name"]} {p["version"]}: {p["license"]}  {p["repository"] or ""}'.rstrip())
    for f in licence_files(folder, root):
        text = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
        texts.setdefault(text, []).append(f'{p["name"]} {p["version"]}')
out = ["Wave is AGPL-3.0-or-later (see LICENSE). It is built with the work below.",
       "The Nollie 8 driver follows the protocol in OpenRGB (GPL-2.0-or-later),",
       "https://gitlab.com/CalcProgrammer1/OpenRGB.", "", "Crates", "------", *crates]
for text, who in texts.items():
    out += ["", "=" * 72, "Used by: " + ", ".join(who), "=" * 72, text]
# The PawnIO modules frugalRGB carries are not crates.
out += ["", "=" * 72, "Used by: the PawnIO SMBus modules in frugalrgb-core,",
        "https://github.com/namazso/PawnIO.Modules", "=" * 72,
        pathlib.Path("licences/PawnIO-modules-LGPL-2.1.txt").read_text(encoding="utf-8").replace("\r\n", "\n").strip()]
pathlib.Path("THIRD-PARTY-NOTICES.txt").write_text("\n".join(out) + "\n", encoding="utf-8")
print(len(crates), "crates,", len(texts), "licence texts")
