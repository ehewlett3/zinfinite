#!/usr/bin/env python3
"""Makes a release archive: pack.py TARGET PROGRAM OUT-DIR. It holds the program, the licences and the adventures."""
import hashlib, json, os, pathlib, shutil, subprocess, sys, tarfile, zipfile

target, program, out = sys.argv[1], pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
root = pathlib.Path(__file__).resolve().parent.parent
out.mkdir(parents=True, exist_ok=True)


def notices():
    """The licence texts of everything compiled in, as those licences ask."""
    cmd = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target]
    meta = json.loads(subprocess.run(cmd, cwd=root, check=True, stdout=subprocess.PIPE).stdout)
    parts = ["Zinfinite is made with the work of others. Their names and licences follow.\n"]
    assets = root / "crates/zinfinite/src/web/assets"
    for f in sorted(assets.glob("LICENSE*")):
        parts.append(f"==== {f.name.removeprefix('LICENSE.')} (in the browser page)\n\n{f.read_text(encoding='utf-8')}")
    zork = root / "adventures/worlds/LICENSE-ZORK.txt"
    parts.append(f"==== Zork I, II and III (the adventures, unofficial adaptations of the original source)\n\n{zork.read_text(encoding='utf-8')}")
    # Tools and test helpers aren't in the program: follow the ordinary dependencies only.
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    todo, seen = [p["id"] for p in meta["packages"] if p["name"] == "zinfinite"], set()
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    for p in sorted(meta["packages"], key=lambda p: p["name"]):
        if p["source"] is None or p["id"] not in seen:
            continue
        here = pathlib.Path(p["manifest_path"]).parent
        names = ("license", "licence", "copying", "notice", "unlicense")
        files = [f for f in sorted(here.iterdir()) if f.is_file() and f.name.lower().startswith(names)]
        text = "\n".join(f.read_text(encoding="utf-8", errors="replace") for f in files)
        parts.append(f"==== {p['name']} {p['version']}: {p['license']}\n{p['repository'] or ''}\n\n{text}")
    return "\n\n".join(parts)


stage = out / "stage" / "zinfinite"
shutil.rmtree(stage.parent, ignore_errors=True)
stage.mkdir(parents=True)
shutil.copy2(program, stage / program.name)
for f in ("LICENSE", "README.md"):
    shutil.copy2(root / f, stage / f)
shutil.copytree(root / "adventures", stage / "adventures")
shutil.copy2(root / "docs/ADVENTURES.md", stage / "adventures/HOW-TO-WRITE-ONE.md")
shutil.copy2(root / "docs/WORLDS.md", stage / "adventures/worlds/HOW-TO-WRITE-A-WORLD.md")
(stage / "THIRD-PARTY.txt").write_text(notices(), encoding="utf-8")

if "windows" in target:
    archive = out / f"zinfinite-{target}.zip"
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as z:
        for f in sorted(stage.rglob("*")):
            z.write(f, f.relative_to(stage.parent))
else:
    archive = out / f"zinfinite-{target}.tar.gz"

    def plain(t):
        t.uid = t.gid = 0
        t.uname = t.gname = ""
        t.mode = 0o755 if t.isdir() or t.name == "zinfinite/zinfinite" else 0o644
        return t

    with tarfile.open(archive, "w:gz") as t:
        t.add(stage, "zinfinite", filter=plain)
shutil.rmtree(stage.parent)
digest = hashlib.sha256(archive.read_bytes()).hexdigest()
(out / f"{archive.name}.sha256").write_bytes(f"{digest}  {archive.name}\n".encode())
print(archive, os.path.getsize(archive))
