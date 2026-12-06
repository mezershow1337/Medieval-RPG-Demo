"""Атлас листвы винограда (1024×1024, RGBA, 2×2 ячейки по 512): три одиночных листа
Vitis vinifera разной формы и спелости и одна «ветка» — побег с пятью-шестью листьями
и усиком (её берут дальние карточки лозы). Рисуется процедурно, без фото.

    python3 tools/vegetation/build_vine_atlas.py assets/textures/vegetation/vine_atlas.png

Лист — пятилопастный, с глубокими вырезами и зубчатым краем, черешковая выемка внизу;
жилки — пять главных от черешка и боковые, пластинка вздута между жилками (затенение по
карте высот), край чуть светлее и суше. В ячейке листа черешок — внизу посередине, верхушка
листа — вверху: так лист и вешается на карточку (низ карточки — у побега).
"""
import math
import random
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw
from scipy import ndimage

CELL = 512
SS = 2  # суперсэмплинг
N = CELL * SS

# Цвета листа (sRGB): сверху — сочный, слегка желтоватый зелёный, у жилок светлее.
GREENS = [(78, 112, 46), (70, 104, 42), (88, 118, 50), (64, 96, 40)]
VEIN = (150, 168, 96)
EDGE = (120, 122, 60)
STEM = (96, 92, 52)
CANE = (112, 86, 56)


def fbm(shape, rnd, octaves=5, base=6):
    """Шум 0..1 заданного размера (сумма октав сглаженного белого шума)."""
    h, w = shape
    out = np.zeros(shape, np.float32)
    amp, tot = 1.0, 0.0
    for o in range(octaves):
        n = base * 2 ** o
        g = np.array([[rnd.random() for _ in range(n + 1)] for _ in range(n + 1)], np.float32)
        z = ndimage.zoom(g, (h / (n + 1), w / (n + 1)), order=3)[:h, :w]
        out += z * amp
        tot += amp
        amp *= 0.5
    out /= tot
    return (out - out.min()) / max(1e-6, out.max() - out.min())


def leaf_outline(rnd, lobes_deep):
    """Контур листа в полярных координатах от черешка: функция r(θ), θ=0 — к верхушке.

    Пять лопастей: верхняя (0), две боковые (±~52°) и две нижние (±~105°); между ними вырезы;
    внизу (±150..180°) — черешковая выемка.
    """
    tips = [(0.0, 1.0), (0.98, 0.93), (-0.98, 0.93), (1.95, 0.72), (-1.95, 0.72)]
    tips = [(a + rnd.uniform(-0.06, 0.06), r * rnd.uniform(0.94, 1.04)) for a, r in tips]
    # Вырезы между лопастями: верхние глубже нижних; у разных листьев — по-разному.
    sinus = [(0.5, 0.06 + 0.2 * lobes_deep), (-0.5, 0.06 + 0.2 * lobes_deep), (1.5, 0.04 + 0.14 * lobes_deep), (-1.5, 0.04 + 0.14 * lobes_deep)]
    sinus = [(a + rnd.uniform(-0.05, 0.05), d * rnd.uniform(0.8, 1.2)) for a, d in sinus]
    teeth = rnd.randint(44, 54)
    tooth = rnd.uniform(0.028, 0.038)
    phase = rnd.uniform(0, math.tau)

    def r(theta):
        # Лист почти круглый: лопасти — пологие выступы, между ними узкие вырезы.
        v = 0.0
        for a, rr in tips:
            d = math.atan2(math.sin(theta - a), math.cos(theta - a))
            v = max(v, rr * math.exp(-abs(d / 0.6) ** 1.25))
        v = 0.5 + 0.5 * v
        for a, depth in sinus:
            d = math.atan2(math.sin(theta - a), math.cos(theta - a))
            v *= 1.0 - depth * math.exp(-(d / 0.15) ** 2)
        # Черешковая выемка.
        back = abs(math.atan2(math.sin(theta - math.pi), math.cos(theta - math.pi)))
        if back < 0.5:
            v *= 0.3 + 0.7 * (back / 0.5) ** 1.4
        # Зубцы по краю (пилообразные, острием наружу).
        u = theta * teeth / math.tau + phase
        s = u % 1.0
        k = tooth * (0.55 + 0.45 * math.sin(math.floor(u) * 12.9898) ** 2)
        v *= 1.0 + k * (1.0 - s) ** 1.6 - k * 0.4
        return v

    return r, tips


def draw_leaf(rnd, size, tint, dry, maps=None):
    """Один лист в квадрате size×size (RGBA float, черешок внизу посередине)."""
    r_of, tips = leaf_outline(rnd, rnd.uniform(0.2, 0.9))
    yy, xx = np.mgrid[0:size, 0:size].astype(np.float32)
    # Начало жилок — чуть выше черешка.
    cx, cy = size * 0.5, size * 0.6
    R = size * 0.44
    dx, dy = (xx - cx) / R, (cy - yy) / R
    rad = np.hypot(dx, dy)
    theta = np.arctan2(dx, dy)  # 0 — вверх
    lut_t = np.linspace(-math.pi, math.pi, 2049)
    lut_r = np.array([r_of(t) for t in lut_t], np.float32)
    edge = np.interp(theta, lut_t, lut_r)
    inside = rad < edge
    # Жилки: главные — к кончикам лопастей, боковые — ёлочкой от главных.
    veins = np.full((size, size), 1e9, np.float32)

    def seg_dist(ax, ay, bx, by):
        px, py = xx - ax, yy - ay
        vx, vy = bx - ax, by - ay
        t = np.clip((px * vx + py * vy) / max(vx * vx + vy * vy, 1e-6), 0.0, 1.0)
        return np.hypot(px - vx * t, py - vy * t), t

    widths = np.full((size, size), 1.0, np.float32)
    for a, rr in tips:
        L = rr * 0.92
        bx, by = cx + math.sin(a) * L * R, cy - math.cos(a) * L * R
        d, t = seg_dist(cx, cy, bx, by)
        w = size * (0.006 * (1.0 - 0.7 * t) + 0.0015)
        m = d / w
        sel = m < veins
        veins = np.where(sel, m, veins)
        # Боковые жилки.
        n_side = 5
        for k in range(1, n_side + 1):
            q = k / (n_side + 1)
            px, py = cx + (bx - cx) * q, cy + (by - cy) * q
            for sgn in (-1, 1):
                a2 = a + sgn * rnd.uniform(0.6, 0.85)
                l2 = L * R * (1.0 - q) * rnd.uniform(0.45, 0.6)
                ex, ey = px + math.sin(a2) * l2, py - math.cos(a2) * l2
                d2, t2 = seg_dist(px, py, ex, ey)
                w2 = size * (0.003 * (1.0 - 0.8 * t2) + 0.001)
                veins = np.minimum(veins, d2 / w2)
    vein_line = np.clip(1.0 - veins, 0.0, 1.0)
    # Вздутие пластинки между жилками: высота растёт с расстоянием от жилки.
    vein_dist = ndimage.distance_transform_edt(veins > 1.0).astype(np.float32)
    bump = np.sqrt(np.clip(vein_dist / (size * 0.03), 0, 1))
    hgt = bump * 0.14 + fbm((size, size), rnd, 4, 8) * 0.2 - (rad / np.maximum(edge, 1e-3)) ** 2 * 0.45
    gy, gx = np.gradient(ndimage.gaussian_filter(hgt, size * 0.004))
    light = np.clip(0.9 - (gx * 0.8 + gy * 1.2) * size * 0.035, 0.62, 1.12)
    # Цвет.
    base = np.array(tint, np.float32) / 255.0
    noise = fbm((size, size), rnd, 5, 5)
    col = base[None, None, :] * (0.86 + 0.28 * noise[..., None])
    # К краю — суше и светлее, у засыхающих листьев — с бурой каймой.
    rim = np.clip((rad / np.maximum(edge, 1e-3) - 0.78) / 0.22, 0, 1)
    edge_c = np.array(EDGE, np.float32) / 255.0
    if dry > 0:
        edge_c = np.array((128, 96, 46), np.float32) / 255.0
    col = col * (1 - rim[..., None] * (0.25 + 0.5 * dry)) + edge_c * rim[..., None] * (0.25 + 0.5 * dry)
    # Редкие пятна (листовой клещ, ожог солнцем).
    spots = fbm((size, size), rnd, 3, 14)
    spot = np.clip((spots - 0.82) / 0.1, 0, 1) * (0.25 + 0.6 * dry)
    col = col * (1 - spot[..., None]) + np.array((122, 104, 52), np.float32) / 255.0 * spot[..., None]
    vein_c = np.array(VEIN, np.float32) / 255.0
    col = col * (1 - vein_line[..., None] * 0.5) + vein_c * vein_line[..., None] * 0.5
    if maps is None:
        col *= light[..., None]
    else:
        # Для Blender: свет даст рендер, отдаём чистый цвет и карту высот (вздутия, жилки).
        maps["height"] = np.clip((hgt - hgt.min()) / max(1e-6, hgt.max() - hgt.min()) - vein_line * 0.25, 0, 1)
    alpha = inside.astype(np.float32)
    # Черешок.
    out = np.dstack([np.clip(col, 0, 1), alpha])
    im = Image.fromarray((out * 255).astype(np.uint8), "RGBA")
    d = ImageDraw.Draw(im)
    stem_c = tuple(int(v * rnd.uniform(0.9, 1.1)) for v in STEM)
    d.line([(cx, cy), (cx + rnd.uniform(-0.02, 0.02) * size, size - 2)], fill=stem_c + (255,), width=max(3, int(size * 0.009)))
    return im


def tendril(d, rnd, x, y, a, length, w):
    """Усик: спираль, закручивающаяся к концу."""
    pts = [(x, y)]
    turn = 0.0
    for i in range(60):
        t = i / 60
        turn += 0.02 + 0.25 * t ** 2
        a += turn * 0.4 * (1 if i % 2 == 0 else 0.9)
        x += math.cos(a) * length / 60
        y += math.sin(a) * length / 60
        pts.append((x, y))
    d.line(pts, fill=(130, 140, 70, 255), width=w)


def leaf_cell(rnd, tint, dry):
    im = draw_leaf(rnd, N, tint, dry)
    return im


def sprig_cell(rnd):
    """Побег с листьями: кусок лозы снизу вверх, листья поочерёдно, усик."""
    im = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    x, y = N * 0.5, N - 4
    a = -math.pi / 2
    pts = [(x, y)]
    for i in range(20):
        a += rnd.gauss(0, 0.06)
        x += math.cos(a) * N * 0.036
        y += math.sin(a) * N * 0.036
        pts.append((x, y))
    nodes = [3, 7, 10, 13, 16, 19]
    leaves = []
    for k, ni in enumerate(nodes):
        px, py = pts[ni]
        side = 1 if k % 2 == 0 else -1
        size = int(N * (0.42 - 0.03 * k) * rnd.uniform(0.9, 1.05))
        lf = draw_leaf(rnd, size, rnd.choice(GREENS), 0.0 if rnd.random() < 0.8 else 0.4)
        ang = side * rnd.uniform(25, 55) + rnd.uniform(-8, 8)
        # Сжатие по высоте — лист повёрнут к нам под углом.
        squash = rnd.uniform(0.7, 1.0)
        lf = lf.resize((size, max(8, int(size * squash))), Image.LANCZOS).rotate(-ang, resample=Image.BICUBIC, expand=True)
        # Задние листья темнее.
        if k % 3 == 1:
            arr = np.asarray(lf, np.float32)
            arr[..., :3] *= 0.78
            lf = Image.fromarray(arr.astype(np.uint8), "RGBA")
        # Черешок: от узла вбок к основанию листа.
        bx = px + side * size * 0.22
        by = py - size * 0.12
        leaves.append((k, lf, bx, by, px, py))
    # Сначала дальние (тёмные), потом ближние.
    for k, lf, bx, by, px, py in sorted(leaves, key=lambda v: v[0] % 3 != 1):
        d.line([(px, py), (bx, by)], fill=STEM + (255,), width=max(3, int(N * 0.01)))
        im.alpha_composite(lf, (int(bx - lf.width / 2), int(by - lf.height * 0.78)))
    d.line(pts, fill=CANE + (255,), width=int(N * 0.022))
    tx, ty = pts[12]
    tendril(d, rnd, tx, ty, -math.pi / 2 + 0.6, N * 0.3, max(2, int(N * 0.006)))
    return im


def dilate(rgba):
    solid = rgba[..., 3] > 24
    _, (iy, ix) = ndimage.distance_transform_edt(~solid, return_indices=True)
    out = rgba.copy()
    out[..., :3] = rgba[iy, ix, :3]
    return out


def down(im):
    """Уменьшение с премультипликацией альфы (края без тёмной каймы)."""
    a = np.asarray(im, np.float32) / 255.0
    a[..., :3] *= a[..., 3:4]
    pm = Image.fromarray((a * 255).astype(np.uint8), "RGBA").resize((CELL, CELL), Image.LANCZOS)
    b = np.asarray(pm, np.float32) / 255.0
    al = np.clip(b[..., 3:4], 1e-4, 1.0)
    b[..., :3] = np.clip(b[..., :3] / al, 0, 1)
    return (b * 255 + 0.5).astype(np.uint8)


def main(out):
    rnd = random.Random(510)
    cells = [
        leaf_cell(rnd, GREENS[0], 0.0),
        leaf_cell(rnd, GREENS[1], 0.15),
        leaf_cell(rnd, GREENS[2], 0.45),
        sprig_cell(rnd),
    ]
    atlas = np.zeros((CELL * 2, CELL * 2, 4), np.uint8)
    for k, im in enumerate(cells):
        y, x = divmod(k, 2)
        atlas[y * CELL:(y + 1) * CELL, x * CELL:(x + 1) * CELL] = down(im)
    atlas = dilate(atlas)
    Path(out).parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(atlas).save(out, optimize=True)
    print("покрытие", [(atlas[y * CELL:(y + 1) * CELL, x * CELL:(x + 1) * CELL, 3] > 110).mean().round(3) for y in range(2) for x in range(2)])


def export_maps(out_dir, size=2048):
    """Карты листьев для рендера в Blender (tools/vegetation/blender_vine_leaves.py):
    leaf_<k>_albedo.png (RGBA, черешок внизу) и leaf_<k>_height.png, size×size — вдвое крупнее
    ячейки атласа (2048 для атласа 2048; прежний атлас 1024 рендерился из карт 1024)."""
    out = Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    rnd = random.Random(510)
    for k, (tint, dry) in enumerate([(GREENS[0], 0.0), (GREENS[1], 0.15), (GREENS[2], 0.45), (GREENS[3], 0.05)]):
        maps = {}
        im = draw_leaf(rnd, size, tint, dry, maps)
        im.save(out / f"leaf_{k}_albedo.png")
        Image.fromarray((maps["height"] * 255).astype(np.uint8), "L").save(out / f"leaf_{k}_height.png")
        print("лист", k)


if __name__ == "__main__":
    if len(sys.argv) > 2 and sys.argv[1] == "--maps":
        export_maps(sys.argv[2], int(sys.argv[3]) if len(sys.argv) > 3 else 2048)
    else:
        main(sys.argv[1] if len(sys.argv) > 1 else "assets/textures/vegetation/vine_atlas.png")
