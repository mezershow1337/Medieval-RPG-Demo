"""Модели обстановки уровня (не предметы): assets/models/props/<ключ>.glb.

Запуск (Blender как модуль: pip install bpy; фото-фактуры ambientCG — в MRPG_AMBIENTCG_DIR):
    MRPG_AMBIENTCG_DIR=… python3 tools/models/build_props.py          # все
    MRPG_AMBIENTCG_DIR=… python3 tools/models/build_props.py bunk     # только эти
    … --preview каталог                                              # ещё и картинки с трёх сторон

Ставит модели в уровень `Builder::prop` (src/level.rs), рисует клиент (`level::spawn_level_props`).
Оси модели: X — вдоль (изголовье на +X), Y — поперёк, Z — вверх; низ на z = 0.
"""
import math
import os
import random
import sys
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import bpy  # noqa: E402,I001  (bpy — до bmesh: без него bmesh не грузится)
import bmesh  # noqa: E402

import itemkit as K  # noqa: E402
from itemkit import Vector  # noqa: E402

PROPS = {}


def prop(key):
    def wrap(fn):
        PROPS[key] = fn
        return fn

    return wrap


def _rng(key):
    return random.Random(zlib.crc32(key.encode()))


# =========================================================================== койка

# Солдатская койка (lectus) казарм цитадели и палаты ксенона: рама из толстых сосновых
# брусьев на шипах с деревянными нагелями, ложе — пеньковая верёвка, переплетённая между
# царгами (так делали ложа и в Египте, и в Риме: дёшево и пружинит). На верёвке — тюфяк:
# мешок из небелёного льна, набитый соломой, простёган завязками, чтобы солома не сбивалась.
# В ногах — сложенное солдатское шерстяное одеяло (sagum) бурой некрашеной шерсти,
# в изголовье — соломенный валик.

L, W = 1.90, 0.85  # габарит рамы (под прямоугольник ложа в kit, 0.85 × 1.9)
LEG = 0.075
POST_HEAD, POST_FOOT = 0.62, 0.46
RAIL_Z0, RAIL_Z1 = 0.31, 0.40
ROPE_Z = 0.372
# Тюфяк
MX, MY = 0.865, 0.392  # полудлина и полуширина
M_BOT, M_TOP = 0.375, 0.585  # низ и верх по середине
TUFTS = [(x, y) for x in (-0.6, -0.3, 0.0, 0.3, 0.6) for y in (-0.19, 0.19)]


def _bunk_mats():
    K.organic_mat("bunk_wood_x", (112, 80, 52), (60, 41, 26), rough=(0.55, 0.85), bump=0.3, grain="X", grain_scale=4.0, dirt=0.55, wear=0.35, wear_color=(138, 104, 72))
    K.organic_mat("bunk_wood_y", (112, 80, 52), (60, 41, 26), rough=(0.55, 0.85), bump=0.3, grain="Y", grain_scale=4.0, dirt=0.55, wear=0.35, wear_color=(138, 104, 72))
    K.organic_mat("bunk_wood_z", (112, 80, 52), (60, 41, 26), rough=(0.55, 0.85), bump=0.3, grain="Z", grain_scale=4.0, dirt=0.65, wear=0.4, wear_color=(138, 104, 72))
    K.organic_mat("bunk_peg", (84, 64, 45), (48, 36, 26), rough=(0.6, 0.8), bump=0.2, dirt=0.6)
    K.organic_mat("bunk_rope", (132, 110, 78), (78, 62, 42), rough=(0.8, 0.95), bump=0.5, grain="X", grain_scale=14.0, dirt=0.8)
    _linen("bunk_tick", (150, 136, 108), (104, 92, 70), stripes=True)
    _linen("bunk_bolster", (142, 128, 100), (98, 86, 64), stripes=False)
    _wool("bunk_blanket", (86, 66, 46), (48, 37, 26))


def _linen(name, c1, c2, stripes):
    """Небелёный лён тюфяка: полотно (фото Fabric019), пятна от пота и соломенной трухи,
    редкие тёмные полосы тканого узора; грязнее по краям и вдоль швов."""
    m, nb, bsdf = K.new_material(name)
    a, b = K.lin(c1), K.lin(c2)
    vec = nb.coord((1, 1, 1))
    n_big = nb.noise(3.0, 5, 0.6, vec)
    stains = nb.ramp(nb.noise(1.6, 4, 0.55, vec), [(0.5, 0.0), (0.68, 1.0)])
    tone = nb.mix(n_big, b, a)
    tone = nb.mix(nb.math("MULTIPLY", stains, 0.45), tone, tuple(v * 0.7 for v in b))
    if stripes:
        # Две узкие бурые полосы вдоль тюфяка (как на льняных мешках и тюфяках эпохи).
        band = nb.wave(1.0, nb.coord((0, 6.0, 0)), "BANDS", "Y", distortion=0.3, detail=1)
        band = nb.ramp(band, [(0.9, 0.0), (0.97, 1.0)])
        tone = nb.mix(nb.math("MULTIPLY", band, 0.55), tone, (0.16, 0.1, 0.06))
    pd = nb.photo("Fabric019", 0.22, contrast=1.2)
    tone = nb.mix(1.0, tone, nb.mix(0.0, pd, pd), "MULTIPLY")
    d = nb.math("MULTIPLY", nb.math("SUBTRACT", 1.0, nb.ao(0.05)), 0.9, clamp=True)
    tone = nb.mix(d, tone, tuple(v * 0.45 for v in b))
    nb.val(bsdf.inputs["Base Color"], tone)
    nb.val(bsdf.inputs["Roughness"], 0.92)
    bsdf.inputs["Sheen Weight"].default_value = 0.3
    nb.val(bsdf.inputs["Normal"], nb.bump(nb.math("ADD", nb.math("MULTIPLY", pd, 0.6), nb.math("MULTIPLY", nb.noise(60.0, 4, 0.6, vec), 0.4)), 0.35, 0.002))
    return m


def _wool(name, c1, c2):
    """Грубая валяная шерсть одеяла: фото Fabric030, ворс, катышки, потёртые сгибы."""
    m, nb, bsdf = K.new_material(name)
    a, b = K.lin(c1), K.lin(c2)
    vec = nb.coord((1, 1, 1))
    tone = nb.mix(nb.noise(4.0, 6, 0.6, vec), b, a)
    pd = nb.photo("Fabric030", 0.3, contrast=1.3)
    tone = nb.mix(1.0, tone, nb.mix(0.0, pd, pd), "MULTIPLY")
    wear = nb.ramp(nb.math("ADD", nb.pointiness(), nb.math("MULTIPLY", nb.noise(25.0, 4, 0.6, vec), 0.12)), [(0.53, 0.0), (0.62, 1.0)])
    tone = nb.mix(nb.math("MULTIPLY", wear, 0.5), tone, tuple(min(1.0, v * 1.5) for v in a))
    d = nb.math("MULTIPLY", nb.math("SUBTRACT", 1.0, nb.ao(0.04)), 1.1, clamp=True)
    tone = nb.mix(d, tone, tuple(v * 0.4 for v in b))
    nb.val(bsdf.inputs["Base Color"], tone)
    nb.val(bsdf.inputs["Roughness"], 0.97)
    bsdf.inputs["Sheen Weight"].default_value = 0.6
    nb.val(bsdf.inputs["Normal"], nb.bump(nb.math("ADD", nb.math("MULTIPLY", pd, 0.7), nb.math("MULTIPLY", nb.noise(90.0, 5, 0.65, vec), 0.3)), 0.45, 0.003))
    return m


def _beam(x0, x1, y0, y1, z0, z1, mat, bevel=0.006, sag=0.0, axis="X", rng=None):
    """Тёсаный брус: фаска, лёгкая неровность граней (тёсано теслом, не строгано)."""
    bm = K.box(x0, x1, y0, y1, z0, z1)
    n = {"X": (10, 1, 1), "Y": (1, 6, 1), "Z": (1, 1, 6)}[axis]
    bmesh.ops.subdivide_edges(bm, edges=[e for e in bm.edges if _edge_axis(e) == axis], cuts=n[{"X": 0, "Y": 1, "Z": 2}[axis]], use_grid_fill=True)
    r = rng or random.Random(1)
    ph = [r.uniform(0, 6.3) for _ in range(4)]
    c = Vector(((x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2))
    span = {"X": (x0, x1), "Y": (y0, y1), "Z": (z0, z1)}[axis]

    def f(v):
        t = (getattr(v, axis.lower()) - span[0]) / max(span[1] - span[0], 1e-6)
        w = 0.0015 * math.sin(t * 9.0 + ph[0]) + 0.001 * math.sin(t * 23.0 + ph[1])
        d = v - c
        for k in "xyz":
            if k != axis.lower():
                setattr(v, k, getattr(v, k) + math.copysign(w, getattr(d, k)))
        if sag and axis != "Z":
            v.z -= sag * math.sin(math.pi * t)
        return v

    K.deform(bm, f)
    return K.mesh_obj("beam", bm, mat, bevel=bevel, smooth_angle=35)


def _edge_axis(e):
    d = e.verts[1].co - e.verts[0].co
    a = max(range(3), key=lambda i: abs(d[i]))
    return "XYZ"[a]


def _frame(rng):
    hx, hy = L / 2, W / 2
    px, py = hx - LEG / 2, hy - LEG / 2
    # Стойки: в изголовье выше (за них держится подголовник), верх скруглён и затёрт руками.
    for sx in (-1, 1):
        for sy in (-1, 1):
            top = POST_HEAD if sx > 0 else POST_FOOT
            cx, cy = sx * px, sy * py
            bm = K.box(cx - LEG / 2, cx + LEG / 2, cy - LEG / 2, cy + LEG / 2, 0.0, top)
            bmesh.ops.subdivide_edges(bm, edges=[e for e in bm.edges if _edge_axis(e) == "Z"], cuts=8, use_grid_fill=True)

            def f(v, cx=cx, cy=cy, top=top):
                t = v.z / top
                # Чуть сужается книзу, верх — пологая «шапочка».
                k = 1.0 - 0.06 * (1 - t) - (0.18 * ((t - 0.93) / 0.07) ** 2 if t > 0.93 else 0.0)
                v.x = cx + (v.x - cx) * k
                v.y = cy + (v.y - cy) * k
                return v

            K.deform(bm, f)
            K.mesh_obj("post", bm, "bunk_wood_z", bevel=0.008, smooth_angle=35)
    # Царги на шипах: длинные — сквозь стойки (торцы шипов видны снаружи), торцевые — между.
    rw = 0.055
    ry = hy - 0.035
    for sy in (-1, 1):
        y0, y1 = sy * ry - rw / 2, sy * ry + rw / 2
        _beam(-hx - 0.012, hx + 0.012, min(y0, y1), max(y0, y1), RAIL_Z0, RAIL_Z1, "bunk_wood_x", sag=0.004, rng=rng)
        # Нижняя проножка.
        _beam(-px, px, sy * ry - 0.018, sy * ry + 0.018, 0.075, 0.115, "bunk_wood_x", bevel=0.004, rng=rng)
    ex = px
    for sx in (-1, 1):
        _beam(sx * ex - 0.024, sx * ex + 0.024, -hy - 0.012, hy + 0.012, RAIL_Z0 + 0.006, RAIL_Z1 - 0.006, "bunk_wood_y", axis="Y", rng=rng)
    # Нагели в стойках над шипами (по два на угол, с двух сторон).
    for sx in (-1, 1):
        for sy in (-1, 1):
            cx, cy = sx * px, sy * py
            for z in (RAIL_Z0 + 0.03, RAIL_Z1 - 0.03):
                # Нагель длинной царги — поперёк стойки по X, торцевой — по Y.
                peg = K.lathe([(-LEG / 2 - 0.006, 0.0095), (LEG / 2 + 0.006, 0.0095)], 10, axis="X")
                K.move(peg, cx, cy + sy * 0.0, z)
                K.mesh_obj("peg", peg, "bunk_peg", smooth_angle=60)
    return ry, rw


def _ropes(ry, rw, rng):
    """Ложе из пеньковой верёвки: поперечные пряди через отверстия в царгах и три продольные,
    переплетены сверху-снизу; под тюфяком провисают."""
    hx = L / 2
    inner_y = ry - rw / 2 + 0.012
    xs = [-0.8 + 0.16 * i for i in range(11)]
    ys = [-0.24, 0.0, 0.24]
    for i, x in enumerate(xs):
        pts = []
        n = 14
        for j in range(n + 1):
            t = j / n
            y = -inner_y + 2 * inner_y * t
            z = ROPE_Z - 0.012 * math.sin(math.pi * t)
            # Через продольные пряди — то сверху, то снизу.
            for k, yy in enumerate(ys):
                if abs(y - yy) < 0.05:
                    z += (0.006 if (i + k) % 2 else -0.006) * (1 - abs(y - yy) / 0.05)
            pts.append((x + rng.uniform(-0.003, 0.003), y, z))
        K.mesh_obj("rope", K.loft(pts, [0.0068] * len(pts), 7), "bunk_rope", smooth_angle=70)
    for k, y in enumerate(ys):
        pts = []
        x0, x1 = -(hx - LEG) + 0.01, hx - LEG - 0.01
        n = 40
        for j in range(n + 1):
            t = j / n
            x = x0 + (x1 - x0) * t
            z = ROPE_Z - 0.01 * math.sin(math.pi * t) * (1 - abs(y) * 1.5)
            for i, xx in enumerate(xs):
                if abs(x - xx) < 0.05:
                    z += (-0.006 if (i + k) % 2 else 0.006) * (1 - abs(x - xx) / 0.05)
            pts.append((x, y, z))
        K.mesh_obj("rope", K.loft(pts, [0.0068] * len(pts), 7), "bunk_rope", smooth_angle=70)


def mattress_top(x, y):
    """Высота верха тюфяка в точке (без мелких комков): горб по середине, ямки завязок."""
    u, v = x / MX, y / MY
    h = M_TOP - 0.018 * (u ** 4) - 0.025 * (abs(v) ** 5)
    # Изголовье примято головой меньше, середина — телом.
    h -= 0.012 * math.exp(-((x + 0.05) / 0.35) ** 2)
    for tx, ty in TUFTS:
        h -= 0.017 * math.exp(-((x - tx) ** 2 + (y - ty) ** 2) / 0.0022)
    return h


def _mattress(rng):
    """Тюфяк: сечение — скруглённый прямоугольник, бока выпирают, верх в ямках завязок,
    концы закруглены (так ложится набитый соломой мешок)."""
    ph = [rng.uniform(0, 6.3) for _ in range(8)]
    rows = []
    nx, ns = 64, 40
    for i in range(nx + 1):
        s = -1 + 2 * i / nx
        # Концы скругляются по четверти окружности на последних 6 см.
        x = s * MX
        end = max(0.0, (abs(x) - (MX - 0.06)) / 0.06)
        shrink = math.sqrt(max(0.0, 1 - end * end)) if end > 0 else 1.0
        shrink = max(shrink, 0.02)
        row = []
        for j in range(ns):
            a = 2 * math.pi * j / ns
            ca, sa = math.cos(a), math.sin(a)
            p = 5.0
            yy = math.copysign(abs(ca) ** (2 / p), ca)
            zz = math.copysign(abs(sa) ** (2 / p), sa)
            half_h = 0.5 * (M_TOP - M_BOT)
            y = yy * MY * (1 + 0.035 * (1 - zz * zz)) * (0.35 + 0.65 * shrink)
            top = mattress_top(x, max(-MY, min(MY, y)))
            bot = M_BOT - 0.014 * (1 - (x / MX) ** 2) * (1 - (y / MY) ** 2)
            mid = 0.5 * (top + bot)
            z = mid + zz * 0.5 * (top - bot) * (0.25 + 0.75 * shrink)
            # Комки соломы.
            lump = 0.004 * math.sin(x * 23 + ph[0]) * math.sin(y * 31 + ph[1]) + 0.003 * math.sin(x * 57 + y * 13 + ph[2])
            if zz > 0:
                z += lump * zz
            else:
                y += lump * abs(yy) * 0.6
            _ = half_h
            row.append((x, y, z))
        rows.append(row)
    bm = K.grid_surface(rows, closed_u=True)
    # Торцы — по маленькому эллипсу, закрываем веером.
    for edge_row in (rows[0], rows[-1]):
        c = Vector((sum(p[0] for p in edge_row) / ns, sum(p[1] for p in edge_row) / ns, sum(p[2] for p in edge_row) / ns))
        cv = bm.verts.new(c)
        vs = [min(bm.verts, key=lambda v, p=p: (v.co - Vector(p)).length_squared) for p in edge_row]
        for j in range(ns):
            try:
                bm.faces.new((vs[j], vs[(j + 1) % ns], cv))
            except ValueError:
                pass
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces[:])
    K.mesh_obj("tick", bm, "bunk_tick", smooth_angle=80)
    # Завязки: короткие льняные хвостики в ямках.
    for tx, ty in TUFTS:
        z = mattress_top(tx, ty)
        knot = K.lathe([(z - 0.004, 0.0001), (z + 0.002, 0.011, 0.009), (z + 0.008, 0.007), (z + 0.01, 0.0001)], 10)
        K.move(knot, tx, ty, 0.0)
        K.mesh_obj("tuft", knot, "bunk_bolster", smooth_angle=70)
        for k in range(2):
            a = rng.uniform(0, 6.3)
            tail = [(tx, ty, z + 0.006), (tx + 0.018 * math.cos(a), ty + 0.018 * math.sin(a), z + 0.004), (tx + 0.034 * math.cos(a + 0.4), ty + 0.034 * math.sin(a + 0.4), z - 0.001)]
            K.mesh_obj("tie", K.loft(tail, [0.0026, 0.0024, 0.002], 6), "bunk_bolster", smooth_angle=70)


def _blanket(rng):
    """Сложенное одеяло в ногах: лист в две складки лежит на тюфяке, свисает по бокам и в ногах
    мягкими складками; подогнутый край со стороны изголовья — толстым валиком."""
    x_fold = -0.2
    hx_top = MX - 0.02
    hy_top = MY - 0.02
    drop = 0.15
    ph = [rng.uniform(0, 6.3) for _ in range(6)]
    nu, nv = 44, 48
    foot_drop = 0.06
    rows = []

    def side_drop(qx):
        # У ножных стоек одеяло свисает короче: край ложится над стойкой, а не сквозь неё.
        t = min(1.0, max(0.0, (qx + hx_top) / 0.16))
        return foot_drop + (drop - foot_drop) * t * t * (3 - 2 * t)

    for i in range(nu + 1):
        qx = x_fold - (i / nu) * ((x_fold + hx_top) + foot_drop)
        sd = side_drop(qx)
        row = []
        for j in range(nv + 1):
            qy = -(hy_top + sd) + 2 * (hy_top + sd) * j / nv
            cx = max(-hx_top, qx)
            cy = max(-hy_top, min(hy_top, qy))
            dx, dy = qx - cx, qy - cy
            d = math.hypot(dx, dy)
            top = mattress_top(cx, cy) + 0.012
            if d < 1e-6:
                z = top + 0.004 * math.sin(qx * 19 + ph[0]) * math.sin(qy * 13 + ph[1])
                row.append((qx, qy, z))
                continue
            nxv, nyv = dx / d, dy / d
            # Через ребро тюфяка: скругление r=4 см, дальше отвесно со складками.
            r = 0.04
            if d < r * math.pi / 2:
                ang = d / r
                out = r * math.sin(ang)
                down = r * (1 - math.cos(ang))
            else:
                out = r
                down = r + (d - r * math.pi / 2)
            along = qy if abs(nxv) > abs(nyv) else qx
            fold = math.sin(along * 21 + ph[2]) * 0.6 + math.sin(along * 47 + ph[3]) * 0.4
            k = min(1.0, max(0.0, (d - 0.03) / drop))  # складки растут книзу
            out += 0.016 * k * fold + 0.012 * k
            down += 0.012 * k * math.sin(along * 9 + ph[4])
            row.append((cx + nxv * out, cy + nyv * out, top - down))
        rows.append(row)
    bm = K.grid_surface(rows)
    K.mesh_obj("blanket", bm, "bunk_blanket", solidify=0.014, smooth_angle=80)
    # Подогнутый край со стороны изголовья: валик поперёк.
    pts = []
    for j in range(nv + 1):
        qy = -(hy_top + drop) + 2 * (hy_top + drop) * j / nv
        cy = max(-hy_top, min(hy_top, qy))
        d = abs(qy - cy)
        top = mattress_top(x_fold, cy) + 0.024
        if d > 0:
            r = 0.04
            ang = min(d / r, math.pi / 2)
            out = r * math.sin(ang) + max(0.0, d - r * math.pi / 2) * 0.05
            down = r * (1 - math.cos(ang)) + max(0.0, d - r * math.pi / 2)
            pts.append((x_fold + 0.006, cy + math.copysign(out, qy), top - down))
        else:
            pts.append((x_fold + 0.006 + 0.004 * math.sin(qy * 17 + ph[5]), qy, top))
    K.mesh_obj("blanket_fold", K.loft(pts, [(0.016, 0.02)] * len(pts), 10, up=(1, 0, 0)), "bunk_blanket", smooth_angle=80)


def _bolster(rng):
    """Соломенный валик в изголовье, концы перехвачены бечёвкой."""
    x = MX - 0.17
    half = 0.3
    rings = []
    n = 24
    for i in range(n + 1):
        t = -1 + 2 * i / n
        y = t * half
        end = max(0.0, (abs(t) - 0.88) / 0.12)
        r = 0.072 * (1 - 0.06 * t * t) * (1 - 0.65 * end) + 0.002 * math.sin(i * 1.7)
        rings.append((y, r, r * 0.7))
    rings[0] = (rings[0][0], 0.0001)
    rings[-1] = (rings[-1][0], 0.0001)
    bm = K.lathe(rings, 24, axis="Y")
    z = mattress_top(x, 0.0) + 0.072 * 0.7 - 0.016

    def f(v):
        v.x += x
        v.z += z - 0.006 * math.exp(-(v.y / 0.12) ** 2)
        return v

    K.deform(bm, f)
    K.mesh_obj("bolster", bm, "bunk_bolster", smooth_angle=80)
    for s in (-1, 1):
        y = s * half * 0.9
        cord = K.lathe([(y - 0.008, 0.032, 0.024), (y + 0.008, 0.032, 0.024)], 14, axis="Y")
        K.move(cord, x, 0.0, z)
        K.mesh_obj("cord", cord, "bunk_rope", smooth_angle=70)


@prop("bunk")
def bunk():
    rng = _rng("bunk")
    _bunk_mats()
    ry, rw = _frame(rng)
    _ropes(ry, rw, rng)
    _mattress(rng)
    _blanket(rng)
    _bolster(rng)


# =========================================================================== сборка


def preview(key, out_dir):
    """Картинки модели с трёх сторон и снизу (до запекания, Cycles)."""
    os.makedirs(out_dir, exist_ok=True)
    K.setup_studio()
    scene = bpy.context.scene
    scene.render.resolution_x, scene.render.resolution_y = 1200, 800
    scene.cycles.samples = 48
    scene.render.film_transparent = False
    world = bpy.data.worlds.new("w") if scene.world is None else scene.world
    scene.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs[0].default_value = (0.32, 0.31, 0.3, 1)
    world.node_tree.nodes["Background"].inputs[1].default_value = 0.8
    cam_data = bpy.data.cameras.new("pc")
    cam = bpy.data.objects.new("pc", cam_data)
    scene.collection.objects.link(cam)
    scene.camera = cam
    sun_d = bpy.data.lights.new("ps", "SUN")
    sun_d.energy = 3.0
    sun = bpy.data.objects.new("ps", sun_d)
    sun.rotation_euler = (math.radians(50), 0, math.radians(30))
    scene.collection.objects.link(sun)
    views = {"front": (2.2, -1.6, 1.2), "side": (-0.3, -2.4, 0.9), "head": (2.6, 0.5, 0.9), "below": (1.2, -1.4, 0.06), "top": (0.3, -0.6, 2.4)}
    for name, at in views.items():
        cam.location = at
        target = Vector((0.0, 0.0, 0.32))
        d = (target - Vector(at)).normalized()
        cam.rotation_euler = d.to_track_quat("-Z", "Y").to_euler()
        cam_data.lens = 30
        scene.render.filepath = os.path.join(out_dir, f"{key}_{name}.png")
        bpy.ops.render.render(write_still=True)
    for o in (cam, sun):
        bpy.data.objects.remove(o)


def build(key, preview_dir=None):
    K.reset_scene()
    K.PARTS.clear()
    PROPS[key]()
    if preview_dir:
        preview(key, preview_dir)
    K.setup_studio()
    K.OUT_MODELS = os.path.join(K.ROOT, "assets", "models", "props")
    K.bake_and_export(key, "upright")  # размер запекания — K.BAKE_SIZE (2048)
    print(f"[props] {key}: готово")


def main():
    argv = sys.argv[1:]
    pdir = None
    if "--preview" in argv:
        i = argv.index("--preview")
        pdir = argv[i + 1]
        del argv[i : i + 2]
    keys = [a for a in argv if not a.startswith("-")] or list(PROPS)
    for k in keys:
        if k not in PROPS:
            raise SystemExit(f"нет модели {k}; есть: {', '.join(PROPS)}")
        build(k, pdir)


if __name__ == "__main__":
    main()
