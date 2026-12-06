#!/usr/bin/env python3
"""Свои слои фотоматериалов (Blender) для запекания на серверах GitHub: готовит фото-источники
и запускает генератор слоя. Карты слоя (<Имя>_Color/NormalGL/Roughness/AmbientOcclusion.png)
ложатся в папку вывода, оттуда их забирает tools/textures/build_surface_textures.py.

    python3 tools/bake/surface_layer.py roof0|roof1|roof2|thatch|gate|hallfloor|velum <папка>

Фото: ambientCG и Poly Haven (CC0) — качаются во временную папку, в репозиторий не попадают.
Нужны bpy, numpy, Pillow.
"""

import io
import json
import os
import subprocess
import sys
import tempfile
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
TEX = ROOT / "tools" / "textures"
RES = os.environ.get("MRPG_PHOTO_RES") or "2K"
UA = {"User-Agent": "mrpg-texture-builder"}


def get(url):
    print("скачиваю", url, flush=True)
    return urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=180).read()


def ambientcg(asset, out):
    """Архив ambientCG <asset>_<RES>-JPG.zip, распакованный в out."""
    z = zipfile.ZipFile(io.BytesIO(get(f"https://ambientcg.com/get?file={asset}_{RES}-JPG.zip")))
    for name in z.namelist():
        if name.lower().endswith((".jpg", ".png")):
            (out / Path(name).name).write_bytes(z.read(name))


def polyhaven(asset, out, kinds):
    """Карты 2K фотоскана Poly Haven: <asset>_<Kind>.<ext>."""
    files = json.loads(get("https://api.polyhaven.com/files/" + asset))
    key = {"Color": "Diffuse", "AmbientOcclusion": "AO", "NormalGL": "nor_gl", "Roughness": "Rough", "Displacement": "Displacement"}
    for kind in kinds:
        d = files[key[kind]]["2k"]
        fmt = "jpg" if "jpg" in d else "png"
        (out / f"{asset}_{kind}.{fmt}").write_bytes(get(d[fmt]["url"]))


def run(script, *args, env=None):
    subprocess.run([sys.executable, str(TEX / script), "--", *map(str, args)], check=True, cwd=ROOT, env={**os.environ, **(env or {})})


def main(layer, out):
    out = Path(out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    tmp = Path(tempfile.mkdtemp(prefix="mrpg_src_"))
    if layer.startswith("roof"):
        # Глина черепицы: tools/textures/quilt_clay.py сшивает её из фотоскана старой черепицы.
        maps = tmp / "ph" / "maps"
        maps.mkdir(parents=True)
        polyhaven("clay_roof_tiles_02", maps, ["Color", "AmbientOcclusion", "NormalGL"])
        src = {k: next(maps.glob(f"clay_roof_tiles_02_{k}.*")) for k in ("Color", "AmbientOcclusion", "NormalGL")}
        subprocess.run([sys.executable, str(TEX / "quilt_clay.py"), str(src["Color"]), str(src["AmbientOcclusion"]), str(src["NormalGL"]), str(maps / "mrpg_clay_surface.jpg")], check=True, cwd=ROOT)
        run("blender_byz_roof.py", out, env={"MRPG_SEED": layer[4:] or "0", "MRPG_PHOTO": str(maps)})
    elif layer == "thatch":
        run("blender_thatch.py", out)
    elif layer == "gate":
        wood = tmp / "wood"
        wood.mkdir()
        ambientcg("Wood060", wood)
        run("blender_gate_oak.py", out, wood)
    elif layer == "hallfloor":
        run("blender_hall_floor.py", out)
    elif layer == "velum":
        run("blender_velum.py", out)
    else:
        raise SystemExit(f"нет слоя {layer}")
    print("готово:", sorted(p.name for p in out.iterdir()))


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
