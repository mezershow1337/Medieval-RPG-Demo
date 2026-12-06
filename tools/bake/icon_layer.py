#!/usr/bin/env python3
"""Слой фотоматериала «icon» в 2048: синайская икона Христа Пантократора (VI век, общественное
достояние, Wikimedia Commons «Spas vsederzhitel sinay.jpg») — для запекания на серверах GitHub.

    python3 tools/bake/icon_layer.py <папка>

Прежний слой 1024 (assets/textures/surface/icon_albedo.jpg и icon_nrm.jpg) — эталон: в оригинале
ищется тот же кадр (обрезка по краю доски, сжатая в квадрат), и цвет приводится к прежнему. Нормали
и шероховатость — прежние, увеличенные вдвое, плюс мелкие мазки, которых в 1024 не было: связь
нормалей с перепадами яркости подбирается по прежнему слою (метод наименьших квадратов) и
переносится на полосу частот между 1024 и 2048. Не скачался оригинал — цвет тоже увеличивается
из прежнего (слой всё равно 2048, иначе массив фотоматериалов игры его не примет).

Пишет sinai_icon_Color.png, _NormalGL.png, _Roughness.png — их берёт
tools/textures/build_surface_textures.py (папка — его первый аргумент). Нужны numpy, scipy, Pillow.
"""

import io
import json
import os
import sys
import urllib.parse
import urllib.request

import numpy as np
from PIL import Image
from scipy import ndimage as nd
from scipy import optimize

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SURF = os.path.join(ROOT, "assets", "textures", "surface")
SIZE = int(os.environ.get("MRPG_SIZE") or 2048)
TITLE = "File:Spas vsederzhitel sinay.jpg"
UA = {"User-Agent": "mrpg-texture-builder/1.0 (game asset build; public-domain icon photo)"}
Image.MAX_IMAGE_PIXELS = None


def get(url):
    print("скачиваю", url, flush=True)
    return urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=180).read()


def original():
    q = urllib.parse.urlencode({"action": "query", "titles": TITLE, "prop": "imageinfo", "iiprop": "url|size", "format": "json"})
    pages = json.loads(get("https://commons.wikimedia.org/w/api.php?" + q))["query"]["pages"]
    info = next(iter(pages.values()))["imageinfo"][0]
    print("оригинал %d×%d" % (info["width"], info["height"]))
    return Image.open(io.BytesIO(get(info["url"]))).convert("RGB")


def lum(im):
    a = np.asarray(im, np.float32) / 255.0
    return a @ np.array([0.299, 0.587, 0.114], np.float32)


def crop(im, box, n, resample=Image.BILINEAR):
    """Кадр box = (x0, y0, x1, y1) в долях картинки, сжатый в квадрат n×n."""
    w, h = im.size
    x0, y0, x1, y1 = box
    return im.transform((n, n), Image.EXTENT, (x0 * w, y0 * h, x1 * w, y1 * h), resample)


def ncc(a, b):
    a = (a - a.mean()) / (a.std() + 1e-6)
    b = (b - b.mean()) / (b.std() + 1e-6)
    return float((a * b).mean())


def register(orig, ref):
    """Кадр оригинала, который после сжатия в квадрат совпадает с прежним слоем."""
    best = None
    for n, starts in ((96, None), (256, "best"), (640, "best")):
        target = lum(ref.resize((n, n), Image.BOX))
        small = orig.copy()
        small.thumbnail((n * 3, n * 3), Image.BOX)
        cost = lambda b: 1.0 - ncc(lum(crop(small, b, n)), target)
        if starts is None:
            starts = [(m, m, 1 - m, 1 - m) for m in (0.0, 0.03, 0.06, 0.1)] + [(0.02, 0.0, 0.98, 1.0), (0.0, 0.02, 1.0, 0.98)]
        else:
            starts = [best]
        for s in starts:
            r = optimize.minimize(cost, np.array(s), method="Nelder-Mead", options={"xatol": 2e-4, "fatol": 1e-6, "maxiter": 600, "initial_simplex": None})
            if best is None or r.fun < cost(best):
                best = tuple(r.x)
        print("кадр на %d px: %s, сходство %.4f" % (n, np.round(best, 4), 1 - cost(best)), flush=True)
    return best, 1 - cost(best)


def match_colour(src, ref):
    """Поканальная кривая (по квантилям), приводящая цвет src к цвету прежнего слоя ref."""
    s = np.asarray(src, np.float32)
    r = np.asarray(ref.resize(src.size, Image.LANCZOS), np.float32)
    out = np.empty_like(s)
    qs = np.linspace(0, 100, 101)
    for c in range(3):
        xs, ys = np.percentile(s[..., c], qs), np.percentile(r[..., c], qs)
        xs = np.maximum.accumulate(xs + np.arange(101) * 1e-4)
        out[..., c] = np.interp(s[..., c], xs, ys)
    return out


def features(l, scale):
    """Перепады яркости на нескольких масштабах (в пикселях 1024 × scale)."""
    f = []
    for sg in (0.7, 1.5, 3.0, 6.0):
        b = nd.gaussian_filter(l, sg * scale, mode="wrap")
        # Перепад на пиксель 1024: у 2048 соседние пиксели вдвое ближе.
        f += [(np.roll(b, -1, 1) - np.roll(b, 1, 1)) / 2 * scale, (np.roll(b, -1, 0) - np.roll(b, 1, 0)) / 2 * scale]
    return f


def main(out):
    os.makedirs(out, exist_ok=True)
    ref_a = Image.open(os.path.join(SURF, "icon_albedo.jpg")).convert("RGB")
    ref_n = np.asarray(Image.open(os.path.join(SURF, "icon_nrm.jpg")).convert("RGB"), np.float32) / 255.0
    n0 = ref_a.size[0]
    scale = SIZE / n0
    colour = None
    try:
        orig = original()
        box, score = register(orig, ref_a)
        if score < 0.9:
            raise RuntimeError("кадр не нашёлся (сходство %.3f)" % score)
        big = crop(orig, box, SIZE, Image.BICUBIC)
        w, h = orig.size
        print("кадр в оригинале: %.0f×%.0f px" % ((box[2] - box[0]) * w, (box[3] - box[1]) * h))
        colour = match_colour(big, ref_a)
        check = Image.fromarray(np.clip(colour, 0, 255).astype(np.uint8)).resize(ref_a.size, Image.LANCZOS)
        err = np.abs(np.asarray(check, np.float32) - np.asarray(ref_a, np.float32)).mean()
        print("отличие от прежнего слоя после уменьшения: %.2f из 255" % err)
    except Exception as e:  # сеть, формат ответа, не совпал кадр — остаётся увеличенный прежний
        print("оригинал не взят:", e)
    if colour is None:
        colour = np.asarray(ref_a.resize((SIZE, SIZE), Image.LANCZOS), np.float32)
    Image.fromarray(np.clip(colour + 0.5, 0, 255).astype(np.uint8), "RGB").save(os.path.join(out, "sinai_icon_Color.png"))

    # Нормали: связь с перепадами яркости — по прежнему слою.
    l0 = lum(ref_a)
    X0 = np.stack([f.ravel() for f in features(l0, 1.0)], 1)
    coef = [np.linalg.lstsq(X0, ref_n[..., c].ravel() - 0.5, rcond=None)[0] for c in (0, 1)]
    l1 = lum(Image.fromarray(np.clip(colour, 0, 255).astype(np.uint8)))
    X1 = np.stack([f.ravel() for f in features(l1, scale)], 1)
    up = lambda ch: np.asarray(Image.fromarray(ch.astype(np.float32), "F").resize((SIZE, SIZE), Image.BICUBIC))
    nrm = []
    for c in (0, 1):
        pred = (X1 @ coef[c]).reshape(SIZE, SIZE)
        # Только полоса выше частоты Найквиста прежнего слоя: крупное — как было.
        low = np.asarray(Image.fromarray(pred.astype(np.float32), "F").resize((n0, n0), Image.BOX).resize((SIZE, SIZE), Image.BICUBIC))
        nrm.append(np.clip(up(ref_n[..., c]) + (pred - low), 0, 1))
    x, y = nrm[0] * 2 - 1, nrm[1] * 2 - 1
    z = np.sqrt(np.clip(1 - x * x - y * y, 0, 1))
    pack = np.stack([nrm[0], nrm[1], z * 0.5 + 0.5], -1)
    Image.fromarray((pack * 255 + 0.5).astype(np.uint8), "RGB").save(os.path.join(out, "sinai_icon_NormalGL.png"))
    rough = np.clip(up(ref_n[..., 2]), 0, 1)
    Image.fromarray((rough * 255 + 0.5).astype(np.uint8), "L").save(os.path.join(out, "sinai_icon_Roughness.png"))
    print("готово:", out)


if __name__ == "__main__":
    main(sys.argv[1])
