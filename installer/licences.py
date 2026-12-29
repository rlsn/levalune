"""Collects the licences of everything built into Levalune: python installer/licences.py target/dist/THIRD-PARTY.txt"""
import json, pathlib, subprocess, sys

meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-pc-windows-msvc"], encoding="utf-8"))
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
used, todo = set(), [meta["resolve"]["root"]]
while todo:  # follow normal dependencies only: build tools are not shipped
    i = todo.pop()
    if i in used: continue
    used.add(i)
    todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
texts, bare = {}, []
for p in sorted((p for p in meta["packages"] if p["id"] in used and p["name"] != "levalune"), key=lambda p: p["name"]):
    name = f'{p["name"]} {p["version"]} ({p["license"] or "see its own licence"}) {p["repository"] or ""}'.strip()
    folder = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.lower().startswith(("license", "licence", "copying", "notice", "copyright"))]
    if not files: bare.append(name)
    for f in files: texts.setdefault(f.read_text(encoding="utf-8", errors="replace").strip(), []).append(name)
out = pathlib.Path(sys.argv[1]); out.parent.mkdir(parents=True, exist_ok=True)
parts = ["Levalune is built with the open-source packages below. Thank you to their authors."]
parts += ["\n".join(dict.fromkeys(names)) + "\n\n" + text for text, names in texts.items()]
if bare: parts.append("These packages name their licence but do not include its text:\n\n" + "\n".join(bare))
out.write_text(("\n\n" + "=" * 80 + "\n\n").join(parts) + "\n", encoding="utf-8")
print(f"{len(used) - 1} packages, {len(texts)} licence texts, {len(bare)} without a text: {out}")
