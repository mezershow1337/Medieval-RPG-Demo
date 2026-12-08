#!/usr/bin/env python3
"""Кора деревьев в 2048 на серверах GitHub: Bark014 (ambientCG, CC0) 2K ->
assets/textures/vegetation/bark_albedo.jpg и bark_nrm.jpg.

    python3 tools/bake/bark.py

Прежние карты 1024 — эталон тона: цвет фото приводится к ним по квантилям каждого канала (если
прежняя кора — то же фото без правок, цвет почти не меняется; в журнал пишется отличие).
Нужны numpy и Pillow.
"""

import io
import os
import urllib.request
import zipfile
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent.parent
VEG = ROOT / "assets" / "textures" / "vegetation"
RES = os.environ.get("MRPG_PHOTO_RES") or "2K"
SIZE = int(os.environ.get("MRPG_SIZE") or 2048)
UA = {"User-Agent": "mrpg-texture-builder"}


def photo(asset):
    cache = Path.home() / ".cache" / "mrpg-ambientcg"
    cache.mkdir(parents=True, exist_ok=True)
    zp = cache / f"{asset}_{RES}-JPG.zip"
    if not zp.exists() or zp.stat().st_size == 0:
        url = f"https://ambientcg.com/get?file={zp.name}"
        print("скачиваю", url, flush=True)
        zp.write_bytes(urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=180).read())
    z = zipfile.ZipFile(zp)
    out = {}
    for n in z.namelist():
        for kind in ("Color", "NormalGL"):
            if n.endswith(f"_{kind}.jpg") or n.endswith(f"_{kind}.png"):
                out[kind] = Image.open(io.BytesIO(z.read(n))).convert("RGB")
    return out


def fit(im):
    return im if im.size == (SIZE, SIZE) else im.resize((SIZE, SIZE), Image.LANCZOS)


def match(src, ref):
    """Поканальная кривая по квантилям: тон src как у ref."""
    s = np.asarray(src, np.float32)
    r = np.asarray(ref, np.float32)
    out = np.empty_like(s)
    qs = np.linspace(0, 100, 101)
    for c in range(3):
        xs = np.maximum.accumulate(np.percentile(s[..., c], qs) + np.arange(101) * 1e-4)
        out[..., c] = np.interp(s[..., c], xs, np.percentile(r[..., c], qs))
    return out


def diff(a, ref):
    small = a.resize(ref.size, Image.LANCZOS)
    return float(np.abs(np.asarray(small, np.float32) - np.asarray(ref, np.float32)).mean())


def main():
    m = photo("Bark014")
    ref_a = Image.open(VEG / "bark_albedo.jpg").convert("RGB")
    ref_n = Image.open(VEG / "bark_nrm.jpg").convert("RGB")
    col, nrm = fit(m["Color"]), fit(m["NormalGL"])
    print("цвет: отличие фото от прежней коры %.2f из 255" % diff(col, ref_a))
    print("нормали: отличие фото от прежних %.2f из 255" % diff(nrm, ref_n))
    col = Image.fromarray(np.clip(match(col, ref_a) + 0.5, 0, 255).astype(np.uint8), "RGB")
    print("цвет после подгонки тона: отличие %.2f из 255" % diff(col, ref_a))
    col.save(VEG / "bark_albedo.jpg", quality=95, subsampling=0)
    nrm.save(VEG / "bark_nrm.jpg", quality=95, subsampling=0)
    print("готово:", SIZE)


if __name__ == "__main__":
    main()
