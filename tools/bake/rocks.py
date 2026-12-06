#!/usr/bin/env python3
"""Камни-фотосканы в 2048 на серверах GitHub: glTF 2k с Poly Haven (CC0) ->
tools/vegetation/blender_rocks.py -> карты рядом с glb (externalize_textures.py) -> тон под
местный известняк (tools/vegetation/tone_rocks.py).

    python3 tools/bake/rocks.py

Сетки сканов у Poly Haven одни на все размеры карт, поэтому LOD выходят те же, что из 1k;
в журнал пишется число вершин до и после. Нужны bpy, numpy, Pillow.
"""

import json
import shutil
import subprocess
import sys
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
ROCKS_DIR = ROOT / "assets" / "models" / "rocks"
UA = {"User-Agent": "mrpg-texture-builder"}
sys.path.insert(0, str(ROOT / "tools" / "models"))
sys.path.insert(0, str(ROOT / "tools" / "vegetation"))
import externalize_textures as ext  # noqa: E402
from tone_rocks import ROCKS  # noqa: E402


def get(url):
    print("скачиваю", url, flush=True)
    return urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=300).read()


def vertex_counts(glb):
    js, _ = ext.read_glb(Path(glb))
    acc = js["accessors"]
    return {m["name"]: sum(acc[p["attributes"]["POSITION"]]["count"] for p in m["primitives"]) for m in js["meshes"]}


def main():
    tmp = Path(tempfile.mkdtemp(prefix="mrpg_rocks_"))
    src, out = tmp / "src", tmp / "out"
    for rid in ROCKS:
        g = json.loads(get(f"https://api.polyhaven.com/files/{rid}"))["gltf"]["2k"]["gltf"]
        d = src / rid
        d.mkdir(parents=True)
        (d / f"{rid}.gltf").write_bytes(get(g["url"]))
        for rel, info in g.get("include", {}).items():
            p = (d / rel).resolve()
            if d.resolve() not in p.parents:
                raise SystemExit(f"{rid}: чужой путь {rel}")
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(get(info["url"]))
    subprocess.run([sys.executable, str(ROOT / "tools" / "vegetation" / "blender_rocks.py"), str(src), str(out)], check=True, cwd=ROOT)
    before = {rid: vertex_counts(ROCKS_DIR / f"{rid}.glb") for rid in ROCKS if (ROCKS_DIR / f"{rid}.glb").exists()}
    for rid in ROCKS:
        for f in (ROCKS_DIR / "tex").glob(f"{rid}_*"):
            f.unlink()
        shutil.copy(out / f"{rid}.glb", ROCKS_DIR / f"{rid}.glb")
    subprocess.run([sys.executable, str(ROOT / "tools" / "models" / "externalize_textures.py"), *[str(ROCKS_DIR / f"{rid}.glb") for rid in ROCKS]], check=True)
    subprocess.run([sys.executable, str(ROOT / "tools" / "vegetation" / "tone_rocks.py"), str(ROCKS_DIR)], check=True)
    for rid in ROCKS:
        print(rid, "вершин было", before.get(rid), "стало", vertex_counts(ROCKS_DIR / f"{rid}.glb"))


if __name__ == "__main__":
    main()
