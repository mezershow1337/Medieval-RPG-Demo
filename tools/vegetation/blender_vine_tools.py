"""Инструмент и утварь работников клера (виноградника) для игры: Blender, один .glb.

Что внутри (`assets/models/vineyard/vine_tools.glb`), у каждой вещи — свои меши по материалу,
имя меша `<вещь>.<материал>`:

* `basket` — виноградная корзина (fiscina): плетёнка из лозы на стойках, косица по краю
  и у дна, дужка из трёх скрученных прутьев; хват — верх дужки.
* `knife` — виноградарский нож-серпик (falx vinitoria): точёная рукоять с головкой, железная
  обойма, клинок книзу с загнутым вперёд «клювом», лезвие по вогнутой стороне.
* `hoe` — двузубая мотыга (бидент, дикелла): длинная рукоять, железная втулка с клином,
  два зуба вперёд и чуть вниз.
* `spade` — заступ (pala): деревянная лопасть с железной оковкой по краю, плечики под ногу.
* `adze` — тесло (ascia) с молотком на обухе: тесать колья.
* `pole` — шест мешать сусло, низ в пятнах сусла (цвет вершин).
* `cup` — глиняная кружка с ручкой и вином.
* `bast` — пучок лыка, перегнутый в руке и перехваченный.
* `bundle` — вязанка обрезков лозы (зигзаг междоузлий), две перевязки лыком.
* `stone0..3` — рваные известняковые камни для ограды.

Материалы (их текстуры задаёт игра — `vineyard_client.rs`; здесь только развёртка в метрах
тайла): wood (`beam`, мельче — 0,55 м), iron (1,2 м), wicker (0,45 м), bark (кора лоз,
`vegetation/bark_albedo.jpg`, 1 м), clay (`ceramic`, 0,9 м), stone (`rock`, 1,2 м),
bast (`beam`, 0,55 м, светлый оттенок), wine (без текстуры).

Координаты — как в игре (Y вверх, вперёд −Z): хват в начале координат, рукоять вдоль Y.
Цвет вершин — затенение в щелях, износ и пятна.

Запуск: `python3 tools/vegetation/blender_vine_tools.py <папка>` (модуль bpy из pip) или
exec в Blender и `build_all(OUT_DIR)`. Сцену хозяина не трогает: строит в своей сцене и
удаляет за собой все свои меши.
"""
import math
import os
import random
import sys

import bpy
import bmesh  # noqa: F401  (с bpy из pip модуль появляется только после него)
from mathutils import Vector, noise

TILE = {"wood": 0.55, "iron": 1.2, "wicker": 0.45, "bark": 1.0, "clay": 0.9, "stone": 1.2, "bast": 0.55, "wine": 1.0}


class Part:
    """Меш одного материала: вершины в координатах игры, грани с UV по углам, цвет вершин."""

    def __init__(self):
        self.v = []
        self.c = []
        self.f = []  # (индексы, uv)
        self.sharp = []

    def vert(self, p, col=1.0):
        self.v.append(Vector(p))
        self.c.append(col if isinstance(col, tuple) else (col, col, col))
        return len(self.v) - 1

    def face(self, idx, uvs):
        self.f.append((list(idx), [tuple(u) for u in uvs]))


class Kit:
    def __init__(self):
        self.parts = {}

    def part(self, name):
        return self.parts.setdefault(name, Part())


def frame_of(d, hint):
    d = d.normalized()
    s = hint - d * hint.dot(d)
    if s.length < 1e-6:
        s = d.orthogonal()
    s.normalize()
    return s, d.cross(s).normalized()


def sweep(part, mat, pts, section, hint=Vector((1, 0, 0)), caps=(True, True), col=lambda t, a: 1.0, closed=True, u_reps=None, swap=None):
    """Протяжка сечения вдоль ломаной. `section(t)` — список (a, b) в осях (side, bin)
    поперёк касательной; `hint` — куда смотрит side. UV: u — по обводу, v — по длине (в тайлах)."""
    tile = TILE[mat]
    n = len(pts)
    acc = [0.0]
    for i in range(1, n):
        acc.append(acc[-1] + (pts[i] - pts[i - 1]).length)
    total = max(acc[-1], 1e-6)
    rings = []
    for i, p in enumerate(pts):
        d = (pts[min(i + 1, n - 1)] - pts[max(i - 1, 0)])
        s, b = frame_of(d, hint)
        t = acc[i] / total
        sec = section(t)
        ring = []
        per = [0.0]
        for k in range(1, len(sec) + (1 if closed else 0)):
            a0, b0 = sec[k - 1]
            a1, b1 = sec[k % len(sec)]
            per.append(per[-1] + math.hypot(a1 - a0, b1 - b0))
        for k, (a, bb) in enumerate(sec):
            q = p + s * a + b * bb
            ang = math.atan2(bb, a)
            ring.append(part.vert(q, col(t, ang)))
        rings.append((ring, per, sec))
    m = len(rings[0][0])
    # u — по обводу: у замкнутого целое число тайлов (шов не виден).
    for i in range(n - 1):
        r0, p0, _ = rings[i]
        r1, p1, _ = rings[i + 1]
        v0, v1 = acc[i] / tile, acc[i + 1] / tile
        cnt = m if closed else m - 1
        for k in range(cnt):
            k1 = (k + 1) % m

            def u(per, kk):
                if u_reps is not None:
                    return per[kk] / max(per[-1], 1e-6) * u_reps
                return per[kk] / tile
            ua, ub = u(p0, k), u(p0, k + 1)
            uc, ud = u(p1, k + 1), u(p1, k)
            uvs = [(ua, v0), (ub, v0), (uc, v1), (ud, v1)]
            if swap if swap is not None else mat in ("wood", "bast"):
                # Волокна на фото дерева идут вдоль u — вдоль рукояти.
                uvs = [(b_, a_) for a_, b_ in uvs]
            part.face([r0[k], r0[k1], r1[k1], r1[k]], uvs)
    if closed:
        for end, flip in ((0, True), (n - 1, False)):
            if not caps[0 if end == 0 else 1]:
                continue
            ring, _, sec = rings[end]
            idx = list(ring)
            uvs = [(0.5 + a / tile, 0.5 + b / tile) for a, b in sec]
            if flip:
                idx.reverse()
                uvs.reverse()
            part.face(idx, uvs)
    return rings


def circle(r, k, squash=1.0):
    return [(r * math.cos(i / k * math.tau), r * squash * math.sin(i / k * math.tau)) for i in range(k)]


def rope(part, mat, path, strands, r_strand, r_lay, twist, sides=6, col=1.0):
    """Скрученные пряди вдоль `path` (каждые `twist` метров — оборот)."""
    n = len(path)
    acc = [0.0]
    for i in range(1, n):
        acc.append(acc[-1] + (path[i] - path[i - 1]).length)
    for j in range(strands):
        pts = []
        for i, p in enumerate(path):
            d = path[min(i + 1, n - 1)] - path[max(i - 1, 0)]
            s, b = frame_of(d, Vector((0, 1, 0)) if abs(d.normalized().y) < 0.9 else Vector((1, 0, 0)))
            a = acc[i] / twist * math.tau + j / strands * math.tau
            pts.append(p + (s * math.cos(a) + b * math.sin(a)) * r_lay)
        sweep(part, mat, pts, lambda t: circle(r_strand, sides), caps=(True, True), col=lambda t, a: col)


def lathe(part, mat, prof, sides, col=lambda r, y: 1.0, reps=None, close_top=False, close_bottom=False):
    swap = mat in ("wood", "bast")
    """Тело вращения вокруг Y: `prof` — [(r, y)] снизу вверх (нормали наружу)."""
    tile = TILE[mat]
    rmax = max(r for r, _ in prof)
    reps = reps or max(1, round(math.tau * rmax / tile))
    acc = [0.0]
    for i in range(1, len(prof)):
        acc.append(acc[-1] + math.hypot(prof[i][0] - prof[i - 1][0], prof[i][1] - prof[i - 1][1]))
    rings = []
    for r, y in prof:
        ring = []
        for k in range(sides):
            a = k / sides * math.tau
            ring.append(part.vert((r * math.cos(a), y, r * math.sin(a)), col(r, y)))
        rings.append(ring)
    for i in range(len(prof) - 1):
        for k in range(sides):
            k1 = (k + 1) % sides
            u0, u1 = k / sides * reps, (k + 1) / sides * reps
            v0, v1 = acc[i] / tile, acc[i + 1] / tile
            # Порядок обхода — нормаль наружу (от оси).
            uvs = [(u0, v0), (u0, v1), (u1, v1), (u1, v0)]
            if swap:
                uvs = [(b_, a_) for a_, b_ in uvs]
            part.face([rings[i][k], rings[i + 1][k], rings[i + 1][k1], rings[i][k1]], uvs)
    for flag, i, up in ((close_bottom, 0, False), (close_top, len(prof) - 1, True)):
        if not flag:
            continue
        r, y = prof[i]
        idx = list(rings[i])
        uvs = [(0.5 + r * math.cos(k / sides * math.tau) / tile, 0.5 + r * math.sin(k / sides * math.tau) / tile) for k in range(sides)]
        if up:
            idx.reverse()
            uvs.reverse()
        part.face(idx, uvs)
    return rings


def box_uv(p, nrm, tile):
    a = max(range(3), key=lambda i: abs(nrm[i]))
    ax = [i for i in range(3) if i != a]
    return (p[ax[0]] / tile, p[ax[1]] / tile)


def blob(part, mat, center, half, seed, rough=0.28, sub=3, col_fn=None):
    """Рваный камень: икосфера, сплюснутая до `half`, с изломами шума; UV — по кубу."""
    rnd = random.Random(seed)
    off = Vector((rnd.uniform(-50, 50), rnd.uniform(-50, 50), rnd.uniform(-50, 50)))
    bm = bmesh.new()
    bmesh.ops.create_icosphere(bm, subdivisions=sub, radius=1.0)
    base = len(part.v)
    for v in bm.verts:
        d = v.co.normalized()
        # Скол граней: срез по нескольким плоскостям — камень колотый, не обкатанный.
        k = 1.0
        for pl in range(5):
            r2 = random.Random(seed * 31 + pl)
            nn = Vector((r2.uniform(-1, 1), r2.uniform(-1, 1), r2.uniform(-1, 1))).normalized()
            k = min(k, 0.78 / max(d.dot(nn), 0.05)) if d.dot(nn) > 0.6 else k
        ns = noise.fractal(d * 2.2 + off, 0.6, 2.0, 4)
        k *= 1.0 + rough * ns
        q = Vector((d.x * half[0], d.y * half[1], d.z * half[2])) * k
        cv = 0.82 + 0.25 * noise.noise(d * 3.0 + off * 0.5) - 0.18 * max(0.0, -ns)
        part.vert(center + q, col_fn(q) if col_fn else (cv, cv * 0.98, cv * 0.95))
    bm.verts.ensure_lookup_table()
    for f in bm.faces:
        idx = [base + v.index for v in f.verts]
        ps = [part.v[i] for i in idx]
        nrm = (ps[1] - ps[0]).cross(ps[2] - ps[0])
        # icosphere в bmesh — нормали наружу в Z-вверх Blender; в координатах игры тот же обход.
        part.face(idx, [box_uv(p, nrm, TILE[mat]) for p in ps])
    bm.free()


# ---------------------------------------------------------------------------------------------
# Вещи


def basket(kit):
    """Корзина: край на y = −0,16, дно на −0,50, хват (верх дужки) — в начале координат."""
    w = kit.part("basket.wicker")
    top, bot = -0.16, -0.50
    out = [(0.163, bot + 0.004), (0.172, bot + 0.02), (0.19, bot + 0.09), (0.207, bot + 0.17), (0.222, bot + 0.25), (0.236, top - 0.012), (0.24, top)]
    inn = [(r - 0.013, y) for r, y in out]
    inn[0] = (0.148, bot + 0.016)
    shade = lambda r, y: 0.78 + 0.22 * (y - bot) / (top - bot)
    lathe(w, "wicker", out, 28, col=lambda r, y: 0.9 + 0.1 * (y - bot) / (top - bot), reps=3)
    # Внутри — темнее книзу.
    rings = lathe(w, "wicker", inn, 28, col=lambda r, y: 0.5 * shade(r, y), reps=3)
    for f in w.f[-28 * (len(inn) - 1):]:
        f[0].reverse()
        f[1].reverse()
    del rings
    # Дно снаружи и внутри.
    for y, r, up, c in ((bot, 0.163, False, 0.55), (bot + 0.016, 0.148, True, 0.4)):
        ring = [w.vert((r * math.cos(k / 28 * math.tau), y, r * math.sin(k / 28 * math.tau)), c) for k in range(28)]
        uvs = [(0.5 + r * math.cos(k / 28 * math.tau) / 0.45, 0.5 + r * math.sin(k / 28 * math.tau) / 0.45) for k in range(28)]
        if up:
            ring.reverse()
            uvs.reverse()
        w.face(ring, uvs)
    # Косица по краю и у дна (закрывает срез стенки).
    ring_path = lambda R, y, k=170: [Vector((R * math.cos(i / k * math.tau), y, R * math.sin(i / k * math.tau))) for i in range(k + 1)]
    rope(w, "wicker", ring_path(0.2335, top + 0.004), 3, 0.0085, 0.009, 0.06, sides=5, col=0.95)
    rope(w, "wicker", ring_path(0.168, bot + 0.012, 120), 3, 0.0075, 0.008, 0.06, sides=5, col=0.75)
    # Стойки каркаса, выступающие на дне (ножки), — шесть коротких прутьев.
    b = kit.part("basket.bark")
    for k in range(6):
        a = (k + 0.5) / 6 * math.tau
        p0 = Vector((0.12 * math.cos(a), bot - 0.006, 0.12 * math.sin(a)))
        p1 = Vector((0.165 * math.cos(a), bot + 0.006, 0.165 * math.sin(a)))
        sweep(b, "bark", [p0, p1], lambda t: circle(0.006, 6), col=lambda t, a: 0.7)
    # Дужка: три скрученных прута, концы уходят в плетёнку у края.
    arc = []
    for i in range(81):
        t = i / 80
        a = math.pi * t
        arc.append(Vector((-0.232 * math.cos(a), top - 0.05 + 0.21 * math.sin(a), 0.0)))
    rope(b, "bark", arc, 3, 0.0065, 0.0065, 0.09, sides=5, col=0.9)


def knife(kit):
    wd = kit.part("knife.wood")
    lathe(wd, "wood", [(0.0, -0.066), (0.0145, -0.066), (0.0165, -0.04), (0.0185, 0.0), (0.017, 0.045), (0.015, 0.06), (0.02, 0.066), (0.021, 0.074), (0.014, 0.082), (0.0, 0.084)], 12,
          col=lambda r, y: 0.75 + 0.25 * (1 - abs(y) / 0.09))
    fe = kit.part("knife.iron")
    lathe(fe, "iron", [(0.0, -0.084), (0.012, -0.084), (0.0165, -0.078), (0.0172, -0.068), (0.0158, -0.062), (0.0, -0.062)], 12, col=lambda r, y: 0.7)
    # Клинок: вниз от обоймы, потом «клюв» вперёд и вверх (вогнутая сторона — лезвие).
    pts = []
    for i in range(26):
        t = i / 25
        if t < 0.55:
            s = t / 0.55
            pts.append(Vector((0.0, -0.08 - 0.1 * s, -0.004 * s)))
        else:
            s = (t - 0.55) / 0.45
            a = s * 2.1
            r = 0.05 * (1 - 0.25 * s)
            pts.append(Vector((0.0, -0.18 - r * math.sin(a), -0.004 - 0.05 + r * math.cos(a) * 1.0 - 0.0)))
    # Подправим стык: на t=0.55 дуга начинается из той же точки.
    off = pts[14] - Vector((0.0, -0.18, -0.004))
    for i in range(14, 26):
        pts[i] = pts[i] - off

    def sec(t):
        wdt = 0.038 * (1 - t) + 0.01 * t
        th = 0.0042 * (1 - 0.6 * t)
        # Обух снаружи (+bin), лезвие по вогнутой стороне (−bin), тонкое «ребро».
        return [(th * 0.5, wdt * 0.5), (th * 0.55, 0.0), (th * 0.3, -wdt * 0.35), (0.0004, -wdt * 0.5), (-0.0004, -wdt * 0.5), (-th * 0.3, -wdt * 0.35), (-th * 0.55, 0.0), (-th * 0.5, wdt * 0.5)]
    sweep(fe, "iron", pts, sec, hint=Vector((1, 0, 0)), col=lambda t, a: 0.85 + 0.15 * t)


def hoe(kit):
    wd = kit.part("hoe.wood")
    rnd = random.Random(3)
    pts = [Vector((0.006 * math.sin(i * 0.7) + rnd.uniform(-0.002, 0.002), 0.06 - i * 0.1, 0.004 * math.cos(i * 0.9))) for i in range(11)]
    pts[-1] = Vector((0.0, -0.965, 0.0))
    sweep(wd, "wood", pts, lambda t: circle(0.0165 + 0.003 * t, 10), col=lambda t, a: 0.7 + 0.3 * (1 - abs(t - 0.15)))
    fe = kit.part("hoe.iron")
    # Втулка: восьмигранная, насажена на конец рукояти.
    sweep(fe, "iron", [Vector((0, -0.9, 0)), Vector((0, -0.93, 0)), Vector((0, -0.985, 0))], lambda t: circle(0.031 + 0.005 * t, 10, 0.75), col=lambda t, a: 0.75)
    for dx in (-0.021, 0.021):
        tine = [Vector((dx * (1 - 0.15 * s), -0.958 - 0.025 * s * s, -0.015 - 0.23 * s)) for s in (i / 10 for i in range(11))]
        sweep(fe, "iron", tine, lambda t: [(x * (1 - 0.8 * t), y * (1 - 0.75 * t)) for x, y in [(-0.012, -0.008), (0.012, -0.008), (0.01, 0.009), (-0.01, 0.009)]],
              hint=Vector((1, 0, 0)), col=lambda t, a: 0.8 + 0.2 * t)


def spade(kit):
    wd = kit.part("spade.wood")
    pts = [Vector((0.0, 0.2 - i * 0.1, 0.002 * math.sin(i))) for i in range(10)] + [Vector((0.0, -0.79, 0.0))]
    sweep(wd, "wood", pts, lambda t: circle(0.017 + 0.004 * t * t, 10), col=lambda t, a: 0.75 + 0.25 * (1 - t))
    # Лопасть: доска 0,2 × 0,3 с плечиками, к краям тоньше; сетка по высоте.
    rows = 9
    cols = 9
    grid_f, grid_b = [], []
    for j in range(rows + 1):
        s = j / rows
        y = -0.765 - 0.3 * s
        # Широкие плечики сверху — на них давят ногой; углы скруглены.
        half = 0.082 + 0.018 * min(1.0, s / 0.14) ** 0.5 - 0.004 * max(0.0, s - 0.14) - 0.03 * max(0.0, (s - 0.86) / 0.14) ** 2
        rf, rb = [], []
        for i in range(cols + 1):
            x = (i / cols * 2 - 1) * half
            th = (0.013 * (1 - (x / max(half, 1e-3)) ** 2) + 0.004) * (1 - 0.45 * s)
            dirt = 0.55 + 0.45 * (1 - s) ** 0.7
            rf.append(wd.vert((x, y, -th), dirt))
            rb.append(wd.vert((x, y, th), dirt))
        grid_f.append(rf)
        grid_b.append(rb)
    # Волокна доски — вдоль лопасти (на фото они идут по u).
    uv = lambda i, j, g: (wd.v[g[j][i]].y / 0.55, wd.v[g[j][i]].x / 0.55 + 0.3)
    for j in range(rows):
        for i in range(cols):
            f = [grid_f[j][i], grid_f[j][i + 1], grid_f[j + 1][i + 1], grid_f[j + 1][i]]
            wd.face(f, [uv(i, j, grid_f), uv(i + 1, j, grid_f), uv(i + 1, j + 1, grid_f), uv(i, j + 1, grid_f)])
            b = [grid_b[j][i], grid_b[j + 1][i], grid_b[j + 1][i + 1], grid_b[j][i + 1]]
            wd.face(b, [uv(i, j, grid_b), uv(i, j + 1, grid_b), uv(i + 1, j + 1, grid_b), uv(i + 1, j, grid_b)])
    # Торцы доски.
    for j in range(rows):
        for i in (0, cols):
            a, b2 = (grid_f, grid_b) if i == 0 else (grid_b, grid_f)
            f = [a[j][i], a[j + 1][i], b2[j + 1][i], b2[j][i]]
            wd.face(f, [(wd.v[q].y / 0.55, wd.v[q].z / 0.55) for q in f])
    for i in range(cols):
        top = [grid_f[0][i], grid_b[0][i], grid_b[0][i + 1], grid_f[0][i + 1]]
        low = [grid_f[rows][i], grid_f[rows][i + 1], grid_b[rows][i + 1], grid_b[rows][i]]
        for f in (top, low):
            wd.face(f, [(wd.v[q].z / 0.55, wd.v[q].x / 0.55) for q in f])
    # Шейка: рукоять входит в утолщение доски.
    lathe(wd, "wood", [(0.026, -0.8), (0.024, -0.775), (0.02, -0.74), (0.0175, -0.725)], 10, col=lambda r, y: 0.7)
    # Железная оковка: полоса по низу и бокам, охватывает край доски.
    fe = kit.part("spade.iron")
    # Обвод низа лопасти (углы скруглены, как у доски).
    edge = [Vector(p) for p in ((-0.097, -1.0, 0), (-0.0965, -1.03, 0), (-0.092, -1.046, 0), (-0.081, -1.058, 0), (-0.066, -1.065, 0), (0.0, -1.066, 0),
                                (0.066, -1.065, 0), (0.081, -1.058, 0), (0.092, -1.046, 0), (0.0965, -1.03, 0), (0.097, -1.0, 0))]
    # Сечение: обхватывает кромку доски (толщина по z), заходит на доску на 1,6 см, наружу — 6 мм.
    sweep(fe, "iron", edge, lambda t: [(-0.0108, -0.016), (0.0108, -0.016), (0.0108, 0.002), (0.004, 0.006), (-0.004, 0.006), (-0.0108, 0.002)], hint=Vector((0, 0, 1)),
          col=lambda t, a: 0.6)


def adze(kit):
    wd = kit.part("adze.wood")
    pts = [Vector((0.0, 0.105 - i * 0.05, 0.004 * math.sin(i * 0.8))) for i in range(9)] + [Vector((0.0, -0.365, 0.0))]
    sweep(wd, "wood", pts, lambda t: circle(0.0155 + 0.003 * t, 10), col=lambda t, a: 0.72 + 0.28 * (1 - t))
    fe = kit.part("adze.iron")
    sweep(fe, "iron", [Vector((0, -0.3, 0)), Vector((0, -0.32, 0)), Vector((0, -0.372, 0))], lambda t: circle(0.022 + 0.004 * t, 8), col=lambda t, a: 0.75)
    # Клинок вперёд и чуть вниз, лезвие поперёк рукояти; сечение — плоское, к лезвию тоньше.
    blade = [Vector((0.0, -0.338 - 0.03 * s * s, -0.02 - 0.115 * s)) for s in (i / 8 for i in range(9))]
    sweep(fe, "iron", blade, lambda t: [(-(0.018 + 0.02 * t), -0.011 * (1 - 0.9 * t)), ((0.018 + 0.02 * t), -0.011 * (1 - 0.9 * t)), ((0.018 + 0.02 * t), 0.011 * (1 - 0.9 * t)), (-(0.018 + 0.02 * t), 0.011 * (1 - 0.9 * t))],
          hint=Vector((1, 0, 0)), col=lambda t, a: 0.75 + 0.25 * t)
    # Молоток на обухе.
    sweep(fe, "iron", [Vector((0, -0.336, 0.02)), Vector((0, -0.336, 0.042)), Vector((0, -0.336, 0.05))], lambda t: [(-0.013, -0.013), (0.013, -0.013), (0.013, 0.013), (-0.013, 0.013)] if t < 0.9 else [(-0.011, -0.011), (0.011, -0.011), (0.011, 0.011), (-0.011, 0.011)],
          hint=Vector((1, 0, 0)), col=lambda t, a: 0.6)


def pole(kit):
    wd = kit.part("pole.wood")
    rnd = random.Random(11)
    pts = []
    for i in range(21):
        y = 0.3 - i * 0.1
        pts.append(Vector((0.012 * math.sin(i * 0.45) + rnd.uniform(-0.003, 0.003), y, 0.01 * math.sin(i * 0.31 + 1.0))))

    def stain(t, a):
        # Низ (последние 0,7 м) — в сусле: тёмно-лиловый, к границе — потёки.
        y = 0.3 - 2.0 * t
        k = min(1.0, max(0.0, (-1.0 - y) / 0.25 + 0.15 * math.sin(a * 3)))
        return (0.85 - 0.6 * k, 0.78 - 0.68 * k, 0.72 - 0.55 * k)
    sweep(wd, "wood", pts, lambda t: circle(0.018 + 0.005 * t, 10), col=stain)


def cup(kit):
    """Глиняная чашка-скифос: глубокая, на низком поддоне, две горизонтальные ручки у края."""
    cl = kit.part("cup.clay")
    out = [(0.0, -0.012), (0.027, -0.012), (0.029, -0.008), (0.031, -0.002), (0.039, 0.012), (0.045, 0.03), (0.047, 0.05), (0.047, 0.064), (0.0475, 0.071)]
    inn = [(0.0, -0.003), (0.024, -0.001), (0.035, 0.012), (0.041, 0.03), (0.043, 0.05), (0.0435, 0.064), (0.0438, 0.071)]
    lathe(cl, "clay", out, 24, col=lambda r, y: 0.72 + 0.28 * min(1.0, (y + 0.012) / 0.06), reps=1)
    n0 = len(cl.f)
    lathe(cl, "clay", inn, 24, col=lambda r, y: 0.5, reps=1)
    for f in cl.f[n0:]:
        f[0].reverse()
        f[1].reverse()
    # Губа: кольцо между внешним и внутренним краем.
    r0 = [cl.vert((0.0475 * math.cos(k / 24 * math.tau), 0.071, 0.0475 * math.sin(k / 24 * math.tau)), 0.85) for k in range(24)]
    r1 = [cl.vert((0.0438 * math.cos(k / 24 * math.tau), 0.071, 0.0438 * math.sin(k / 24 * math.tau)), 0.75) for k in range(24)]
    for k in range(24):
        k1 = (k + 1) % 24
        cl.face([r0[k], r0[k1], r1[k1], r1[k]], [(k / 24, 0), ((k + 1) / 24, 0), ((k + 1) / 24, 0.01), (k / 24, 0.01)])
    # Две горизонтальные петли под краем (по бокам, ±X).
    for sx in (-1, 1):
        loop = []
        for i in range(13):
            t = i / 12
            # Концы — на стенке (r 0,045, ±0,45 рад), середина отстоит на 2,5 см.
            ph = 0.45 * (2 * t - 1)
            r = 0.044 + 0.025 * math.sin(math.pi * t)
            loop.append(Vector((sx * r * math.cos(ph), 0.057 + 0.004 * math.sin(math.pi * t), r * math.sin(ph))))
        sweep(cl, "clay", loop, lambda t: circle(0.0045, 8), hint=Vector((0, 1, 0)), col=lambda t, a: 0.82)
    wn = kit.part("cup.wine")
    ring = [wn.vert((0.0418 * math.cos(k / 24 * math.tau), 0.05, 0.0418 * math.sin(k / 24 * math.tau)), 1.0) for k in range(24)]
    ring.reverse()
    wn.face(ring, [(0.5 + 0.5 * math.cos(-k / 24 * math.tau), 0.5 + 0.5 * math.sin(-k / 24 * math.tau)) for k in range(24)])


def bast(kit):
    b = kit.part("bast.bast")
    rnd = random.Random(5)
    for j in range(12):
        a = j / 12 * math.tau
        ox, oz = 0.006 * math.cos(a), 0.006 * math.sin(a)
        drop = 0.17 + rnd.uniform(-0.03, 0.03)
        sw = Vector((rnd.uniform(-1, 1), 0, rnd.uniform(-1, 1))) * 0.01
        pts = []
        # Перегнута через руку: одна прядь — от конца вверх, через верх, вниз.
        for i in range(17):
            s = i / 16
            if s < 0.5:
                k = 1 - s / 0.5
                pts.append(Vector((ox - 0.012, 0.012 - drop * k, oz)) + sw * k * k)
            else:
                k = (s - 0.5) / 0.5
                pts.append(Vector((ox + 0.012, 0.012 - drop * k * 0.92, oz)) + sw * 0.7 * k * k)
        pts[8] = Vector((ox, 0.022, oz))
        c = 0.85 + rnd.uniform(-0.12, 0.1)
        sweep(b, "bast", pts, lambda t: [(-0.005, -0.0007), (0.005, -0.0007), (0.005, 0.0007), (-0.005, 0.0007)], hint=Vector((math.cos(a + 1.6), 0, math.sin(a + 1.6))),
              col=lambda t, aa: (c * 1.25, c * 1.08, c * 0.72))
    # Перехват под рукой.
    band = [Vector((0.024 * math.cos(i / 16 * math.tau), -0.03, 0.013 * math.sin(i / 16 * math.tau))) for i in range(17)]
    sweep(b, "bast", band, lambda t: [(-0.004, -0.0012), (0.004, -0.0012), (0.004, 0.0012), (-0.004, 0.0012)], hint=Vector((0, 1, 0)), col=lambda t, a: (0.85, 0.72, 0.45))


def bundle(kit):
    c = kit.part("bundle.bark")
    rnd = random.Random(7)
    for j in range(22):
        ang = rnd.uniform(0, math.tau)
        rr = 0.046 * math.sqrt(rnd.random())
        o = Vector((rr * math.cos(ang), 0.0, -0.1 + rr * math.sin(ang)))
        ln = 0.85 + 0.35 * rnd.random()
        y0 = -ln * 0.5 + rnd.uniform(-0.06, 0.06)
        nodes = int(ln / 0.11)
        pts = []
        for i in range(nodes + 1):
            t = i / nodes
            zig = 0.0025 * (1 if i % 2 else -1)
            bend = math.sin(t * math.pi) * 0.008
            pts.append(o + Vector((zig + bend * math.cos(ang), y0 + ln * t, bend * math.sin(ang))))
        r0 = 0.0085 - 0.002 * rnd.random()
        cc = 0.8 + rnd.uniform(-0.15, 0.15)
        sweep(c, "bark", pts, lambda t: circle(r0 * (1 - 0.55 * t), 7), hint=Vector((1, 0, 0)), col=lambda t, a: (cc, cc * 0.92, cc * 0.85))
    b = kit.part("bundle.bast")
    for y in (-0.24, 0.24):
        band = [Vector((0.062 * math.cos(i / 18 * math.tau), y, -0.1 + 0.062 * math.sin(i / 18 * math.tau))) for i in range(19)]
        rope(b, "bast", band, 2, 0.004, 0.003, 0.05, col=(0.9, 0.78, 0.5))


def stones(kit):
    for k in range(4):
        rnd = random.Random(40 + k)
        half = (0.15 * rnd.uniform(0.85, 1.15), 0.09 * rnd.uniform(0.8, 1.2), 0.11 * rnd.uniform(0.85, 1.15))
        blob(kit.part(f"stone{k}.stone"), "stone", Vector((0, 0, 0)), half, 90 + k)


BUILD = [basket, knife, hoe, spade, adze, pole, cup, bast, bundle, stones]


def to_mesh(name, part):
    """Меш Blender: координаты игры (x, y, z) → Blender (x, −z, y); экспорт с +Y вверх вернёт их."""
    me = bpy.data.meshes.new(name)
    verts = [(p.x, -p.z, p.y) for p in part.v]
    faces = [f[0] for f in part.f]
    me.from_pydata(verts, [], faces)
    uv = me.uv_layers.new(name="UVMap")
    li = 0
    for poly, (_, uvs) in zip(me.polygons, part.f):
        for k in range(poly.loop_total):
            uv.data[poly.loop_start + k].uv = uvs[k]
        li += poly.loop_total
    col = me.color_attributes.new("Col", "FLOAT_COLOR", "POINT")
    for i, cc in enumerate(part.c):
        col.data[i].color = (cc[0], cc[1], cc[2], 1.0)
    me.color_attributes.active_color = col
    me.validate(clean_customdata=False)
    # Треугольники: торцы-многоугольники иначе мешают экспортёру считать касательные.
    bm = bmesh.new()
    bm.from_mesh(me)
    bmesh.ops.triangulate(bm, faces=bm.faces[:], quad_method="BEAUTY", ngon_method="BEAUTY")
    bm.to_mesh(me)
    bm.free()
    me.shade_smooth()
    me.set_sharp_from_angle(angle=math.radians(50))
    return me


def build_all(out_dir):
    os.makedirs(out_dir, exist_ok=True)
    kit = Kit()
    for f in BUILD:
        f(kit)
    scene = bpy.data.scenes.get("mrpg_vine_tools") or bpy.data.scenes.new("mrpg_vine_tools")
    for ob in list(scene.objects):
        bpy.data.objects.remove(ob, do_unlink=True)
    meshes = []
    report = {}
    for name, part in kit.parts.items():
        me = to_mesh(name, part)
        meshes.append(me)
        ob = bpy.data.objects.new(name, me)
        scene.collection.objects.link(ob)
        report[name] = (len(part.v), len(part.f))
    path = os.path.join(out_dir, "vine_tools.glb")
    with bpy.context.temp_override(scene=scene, view_layer=scene.view_layers[0]):
        bpy.ops.export_scene.gltf(filepath=path, export_format="GLB", use_selection=False, export_materials="NONE", export_yup=True, export_animations=False,
                                  use_active_scene=True, export_tangents=True, export_vertex_color="ACTIVE", export_active_vertex_color_when_no_material=True)
    for ob in list(scene.objects):
        bpy.data.objects.remove(ob, do_unlink=True)
    for me in meshes:
        bpy.data.meshes.remove(me)
    bpy.data.scenes.remove(scene)
    return path, report


if __name__ == "__main__" and len(sys.argv) > 1 and not sys.argv[-1].endswith(".py"):
    p, rep = build_all(sys.argv[-1])
    for k, (nv, nf) in sorted(rep.items()):
        print(f"{k:16s} {nv:6d} вершин {nf:6d} граней")
    print(p)
