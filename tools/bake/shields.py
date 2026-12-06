#!/usr/bin/env python3
"""Щиты в 2048 на серверах GitHub: шаги tools/models/blender_shields.py без Blender на ПК.

    python3 tools/bake/shields.py

Качает фото ambientCG (CC0, архивы 2K) в ~/.cache/mrpg-ambientcg, рисует маски рисунка, выполняет
шаги сборки по порядку (bpy как модуль, без снимков-превью) и кладёт assets/models/shields.glb с
картами рядом в assets/models/tex/shields_*.mtex.* (tools/models/externalize_textures.py).
Сетка та же, что и раньше: в журнал пишется число вершин каждой части до и после.
Нужны bpy, numpy, Pillow.
"""

import os
import shutil
import subprocess
import sys
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
MODELS = ROOT / "assets" / "models"
RES = os.environ.get("MRPG_PHOTO_RES") or "2K"
UA = {"User-Agent": "mrpg-texture-builder"}
# Фото, которые читают шаги blender_shields.py (step_02 распаковывает и Wood098).
PHOTOS = ["Leather037", "Planks021", "Wood060", "Metal053C", "Wood098"]


def vertex_counts(glb):
    sys.path.insert(0, str(ROOT / "tools" / "models"))
    import externalize_textures as ext

    js, _ = ext.read_glb(Path(glb))
    acc = js["accessors"]
    return {m["name"]: sum(acc[p["attributes"]["POSITION"]]["count"] for p in m["primitives"]) for m in js["meshes"]}


def main():
    tmp = Path(tempfile.mkdtemp(prefix="mrpg_shields_"))
    src, work = tmp / "zips", tmp / "work"
    src.mkdir()
    work.mkdir()
    cache = Path.home() / ".cache" / "mrpg-ambientcg"
    cache.mkdir(parents=True, exist_ok=True)
    for a in PHOTOS:
        name = f"{a}_{RES}-JPG.zip"
        c = cache / name
        if not c.exists() or c.stat().st_size == 0:
            url = f"https://ambientcg.com/get?file={name}"
            print("скачиваю", url, flush=True)
            c.write_bytes(urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=180).read())
        shutil.copy(c, src / name)
    # До импорта: пути и размеры blender_shields.py читает при загрузке модуля.
    os.environ.update(MRPG_SHIELD_SRC=str(src), MRPG_SHIELD_WORK=str(work), MRPG_PREVIEW="0")
    sys.path.insert(0, str(ROOT / "tools" / "models"))
    import bpy

    import blender_shields as S

    S.make_design_masks(str(work))
    bpy.ops.wm.read_factory_settings(use_empty=True)
    # Без окна сцена одна — она и есть сцена щитов (S.use_scene).
    bpy.context.scene.name = "mrpg_shields"
    for step in S.STEPS:
        print("шаг", step.__name__, "—", (step.__doc__ or "").strip(), flush=True)
        step()

    out = MODELS / "shields.glb"
    before = vertex_counts(out) if out.exists() else {}
    for f in (MODELS / "tex").glob("shields_*"):
        f.unlink()
    shutil.copy(work / "shields.glb", out)
    subprocess.run([sys.executable, str(ROOT / "tools" / "models" / "externalize_textures.py"), str(out)], check=True)
    after = vertex_counts(out)
    for k in sorted(set(before) | set(after)):
        print(f"{k}: вершин было {before.get(k)}, стало {after.get(k)}")


if __name__ == "__main__":
    main()
