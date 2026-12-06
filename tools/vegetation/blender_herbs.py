"""Лекарственные травы Таврики для зарослей (`places::herb_patches`) — в Blender на ПК через BlenderMCP.

Две части:
1. Атлас листьев и цветков `herb_atlas.png` (1024×1024, клетки 4×4 по 256 px). Каждый лист,
   лепесток, соцветие собирается в Blender плоской геометрией (контур по форме листа вида,
   жилки, зубцы, пятна) и рендерится EEVEE сверху ортокамерой с прозрачным фоном (цвет —
   излучение, т. е. чистое альбедо: свет в игре свой). Прозрачные пиксели залиты цветом соседей,
   чтобы края на мипах не темнели.
2. Модели `herbs.glb`: меш `herb_<вид>_<n>` на каждый вариант. Стебли — трубки, листья — изогнутые
   сетки 4×2 с UV в клетку атласа, соцветия — карточки. Ботанические признаки соблюдены: у
   шалфея, мяты, зверобоя листья супротивные, у марены — мутовками, у подорожника и вайды —
   прикорневая розетка, у мака одиночный цветок с четырьмя лепестками и т. д.
   Второй UV-канал (TEXCOORD_1): x — гибкость на ветру (0 у корня, 1 на верхушке), y — фаза.
   Цвет вершин — затенение: у земли и в гуще темнее.

Запуск в Blender: exec этого файла, затем `build_all(OUT_DIR)`; результат в OUT_DIR.
Без интерфейса (Blender как модуль Python): `python3 blender_herbs.py atlas <папка>` — только атлас.
Размер клетки — `MRPG_CELL` (256 по умолчанию; 512 даёт атлас 2048×2048 с тем же рисунком:
листья — плоская геометрия, рендер просто чётче).
Высоты — в метрах, в игре модель масштабируется под нужную высоту (src/vegetation.rs).
"""
import bpy  # до bmesh: в модуле bpy из pip bmesh появляется только после него
import bmesh  # noqa: E402
import math
import os
import random

import numpy as np
from mathutils import Matrix, Vector

OUT_DIR = os.environ.get("MRPG_HERBS_OUT", r"E:\Downloads\mrpg_herbs")
CELL = int(os.environ.get("MRPG_CELL") or 256)
SS = 2
ATLAS = CELL * 4


def lin(c):
    """sRGB 0..255 → линейный 0..1."""
    def f(v):
        v = v / 255.0
        return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4
    return (f(c[0]), f(c[1]), f(c[2]), 1.0)


def mixc(a, b, t):
    return tuple(a[i] + (b[i] - a[i]) * t for i in range(3))


def shade(c, k):
    return tuple(max(0.0, min(255.0, v * k)) for v in c)


# ---------------------------------------------------------------------------------------------
# Атлас: клетки и подклетки

def cell_rect(i):
    """UV-прямоугольник клетки i (0..15, ряды сверху вниз): (u0, v0, du, dv)."""
    col, row = i % 4, i // 4
    return (col * 0.25, 1.0 - (row + 1) * 0.25, 0.25, 0.25)


def sub_rect(i, j):
    """Подклетка j (0 — левая верхняя, 1 — правая верхняя, 2 — левая нижняя, 3 — правая нижняя)."""
    u0, v0, du, dv = cell_rect(i)
    sc, sr = j % 2, j // 2
    return (u0 + sc * du / 2, v0 + (1 - sr) * dv / 2, du / 2, dv / 2)


# Клетки атласа (имя → номер; подклетки — (номер, j)).
C = {
    "sage": 0, "wormwood": 1, "yarrow": 2, "plantain": 3,
    "mallow": 4, "mint": 5, "comfrey": 6, "henbane": 7,
    "woad": 8, "inula": 9, "small": (10, 0), "thyme_sprig": (10, 1), "plantain_spike": (10, 2), "bud": (10, 3),
    "rose_leaf": 11, "poppy_petal": 12,
    "fl_hypericum": (13, 0), "fl_mallow": (13, 1), "fl_rose": (13, 2), "fl_inula": (13, 3),
    "fl_yarrow": (14, 0), "fl_thyme": (14, 1), "fl_henbane": (14, 2), "fl_comfrey": (14, 3),
    "sp_sage": (15, 0), "sp_mint": (15, 1), "sp_woad": (15, 2), "sp_wormwood": (15, 3),
}


def rect_of(name):
    c = C[name]
    return sub_rect(*c) if isinstance(c, tuple) else cell_rect(c)


# Доля ширины клетки, которую занимает нарисованный лист (считается по готовому атласу):
# сетка листа растягивается на 1/доля, чтобы видимая пластинка была заданной ширины.
FILL = {}


def compute_fill(atlas_path):
    import numpy as np
    img = bpy.data.images.load(atlas_path, check_existing=False)
    w, h = img.size
    a = np.array(img.pixels[:], dtype=np.float32).reshape(h, w, 4)[:, :, 3]
    bpy.data.images.remove(img)
    FILL.clear()
    for name in C:
        u0, v0, du, dv = rect_of(name)
        x0, x1 = int(u0 * w), int((u0 + du) * w)
        y0, y1 = int(v0 * h), int((v0 + dv) * h)
        cell = a[y0:y1, x0:x1] > 0.5
        widths = []
        for row in cell:
            xs = np.nonzero(row)[0]
            if len(xs):
                widths.append((xs[-1] - xs[0] + 1) / (x1 - x0))
        FILL[rect_of(name)] = max(0.2, float(np.percentile(widths, 90))) if widths else 1.0
    return {n: round(FILL[rect_of(n)], 2) for n in C}


class Flat:
    """Плоская цветная геометрия для рендера клетки (x, y в клетке −0.5..0.5, z — порядок слоёв)."""

    def __init__(self):
        self.bm = bmesh.new()
        self.col = self.bm.loops.layers.float_color.new("col")

    def tri_fan(self, center, pts, z, c_center, c_rim):
        cv = self.bm.verts.new((center[0], center[1], z))
        rv = [self.bm.verts.new((p[0], p[1], z)) for p in pts]
        n = len(rv)
        for k in range(n):
            a, b = rv[k], rv[(k + 1) % n]
            try:
                f = self.bm.faces.new((cv, a, b))
            except ValueError:
                continue
            for l in f.loops:
                cc = c_center if l.vert is cv else (c_rim(l.vert.co) if callable(c_rim) else c_rim)
                l[self.col] = lin(cc)

    def strip(self, left, right, z, colf):
        """Полоса из пар точек (левая, правая); colf(t, side) → цвет sRGB (side −1/0/1)."""
        n = len(left)
        mids = [((left[k][0] + right[k][0]) / 2, (left[k][1] + right[k][1]) / 2) for k in range(n)]
        L = [self.bm.verts.new((p[0], p[1], z)) for p in left]
        M = [self.bm.verts.new((p[0], p[1], z + 0.0005)) for p in mids]
        R = [self.bm.verts.new((p[0], p[1], z)) for p in right]
        for k in range(n - 1):
            t0, t1 = k / (n - 1), (k + 1) / (n - 1)
            for (a0, a1, b0, b1, s0, s1) in ((L[k], L[k + 1], M[k], M[k + 1], -1, 0), (M[k], M[k + 1], R[k], R[k + 1], 0, 1)):
                try:
                    f = self.bm.faces.new((a0, b0, b1, a1))
                except ValueError:
                    continue
                for l in f.loops:
                    v = l.vert
                    t = t0 if v in (a0, b0) else t1
                    s = s0 if v in (a0, a1) else s1
                    l[self.col] = lin(colf(t, s))

    def line(self, pts, w0, w1, z, c0, c1=None):
        """Жилка/стебелёк: полоса по точкам, ширина от w0 к w1."""
        c1 = c1 or c0
        left, right = [], []
        n = len(pts)
        for k in range(n):
            a = pts[max(k - 1, 0)]
            b = pts[min(k + 1, n - 1)]
            dx, dy = b[0] - a[0], b[1] - a[1]
            ln = math.hypot(dx, dy) or 1.0
            nx, ny = -dy / ln, dx / ln
            w = (w0 + (w1 - w0) * k / max(n - 1, 1)) / 2
            left.append((pts[k][0] + nx * w, pts[k][1] + ny * w))
            right.append((pts[k][0] - nx * w, pts[k][1] - ny * w))
        self.strip(left, right, z, lambda t, s: mixc(c0, c1, t))

    def disc(self, c, r, z, col, n=10, rim=None):
        pts = [(c[0] + math.cos(a) * r, c[1] + math.sin(a) * r) for a in (k / n * math.tau for k in range(n))]
        self.tri_fan(c, pts, z, col, rim or col)

    def polar(self, c, rfun, z, c_center, c_rim, n=72, rot=0.0):
        pts = []
        for k in range(n):
            a = k / n * math.tau
            r = rfun(a)
            pts.append((c[0] + math.cos(a + rot) * r, c[1] + math.sin(a + rot) * r))
        self.tri_fan(c, pts, z, c_center, c_rim)

    def to_object(self, scene, name, mat):
        me = bpy.data.meshes.new(name)
        self.bm.to_mesh(me)
        self.bm.free()
        me.materials.append(mat)
        ob = bpy.data.objects.new(name, me)
        scene.collection.objects.link(ob)
        return ob


def leaf_outline(length, wfun, n=40, base=(0.0, -0.47), ang=0.0, serr=0, depth=0.0, sharp=1.0):
    """Контур листа вдоль средней жилки: пары (левая, правая) точек. wfun(t) — полуширина.
    serr — число зубцов на сторону, depth — их глубина (доля ширины)."""
    left, right = [], []
    ca, sa = math.cos(ang), math.sin(ang)
    for k in range(n + 1):
        t = k / n
        w = wfun(t)
        if serr:
            ph = (t * serr) % 1.0
            w *= 1.0 - depth * (ph ** sharp)
        y = t * length
        for (x, out) in ((-w, left), (w, right)):
            out.append((base[0] + x * ca - y * sa, base[1] + x * sa + y * ca))
    return left, right


def axis_points(length, n=20, base=(0.0, -0.47), ang=0.0, bend=0.0):
    pts = []
    for k in range(n + 1):
        t = k / n
        x = bend * length * t * t
        y = t * length
        ca, sa = math.cos(ang), math.sin(ang)
        pts.append((base[0] + x * ca - y * sa, base[1] + x * sa + y * ca))
    return pts


def ovate(t, w, tip=1.0, base_round=0.5):
    """Яйцевидный лист: широк ниже середины, к кончику сходит на нет."""
    return w * (math.sin(math.pi * min(t, 1.0) ** (0.75 + 0.25 * base_round)) ** 0.8) * (1.0 - t) ** (0.15 * tip) if t < 1.0 else 0.0


def lanceolate(t, w):
    return w * math.sin(math.pi * t) ** 0.9 * (1.0 - 0.25 * t)


def leaf_col(base, mid, tip_k=1.08, edge_k=0.9):
    def f(t, s):
        c = mixc(base, shade(base, tip_k), t)
        if s == 0:
            c = mixc(c, mid, 0.55)
        elif abs(s) == 1:
            c = shade(c, edge_k)
        return c
    return f


def veins(fl, length, w_fun, z, col, pairs=6, ang=0.9, base=(0.0, -0.47), curve=0.25, start=0.08, mid_w=0.012):
    """Средняя жилка и боковые жилки перистого листа."""
    fl.line(axis_points(length, 12, base), mid_w, mid_w * 0.3, z, col)
    for k in range(pairs):
        t = start + (0.85 - start) * k / max(pairs - 1, 1)
        y0 = base[1] + t * length
        w = w_fun(t) * 0.9
        for sgn in (-1, 1):
            pts = []
            for q in range(6):
                s = q / 5
                x = sgn * w * s
                y = y0 + w * s * math.tan(ang) * 0.5 + curve * w * s * s
                # Жилка не должна торчать за край пластинки (к вершине лист сужается).
                if q > 1 and abs(x) > w_fun(min(max((y - base[1]) / length, 0.0), 1.0)) * 0.86:
                    break
                pts.append((base[0] + x, y))
            if len(pts) >= 2:
                fl.line(pts, mid_w * 0.55, mid_w * 0.15, z + 0.001, col)


def build_cells():
    """Каждая клетка/подклетка: функция, рисующая во Flat в координатах −0.5..0.5."""
    cells = {}

    def sage(fl):
        # Шалфей лекарственный: продолговатый лист, мелкогородчатый край, сетчато-морщинистый,
        # серо-зелёный, опушённый (светлый налёт).
        L = 0.94
        wf = lambda t: 0.2 * math.sin(math.pi * min(t * 1.04, 1.0)) ** 0.7 * (1.0 - 0.3 * t)
        l, r = leaf_outline(L, wf, 176, serr=22, depth=0.045, sharp=0.6)
        fl.strip(l, r, 0.0, leaf_col((98, 112, 90), (128, 140, 116), 1.05, 1.08))
        veins(fl, L, wf, 0.002, (124, 134, 112), pairs=9, ang=1.0, mid_w=0.014)
        rnd = random.Random(1)
        # Морщинки — светлые и тёмные крапины по всей пластинке.
        for _ in range(260):
            t = rnd.random() * 0.95
            w = wf(t) * 0.85
            x = rnd.uniform(-w, w)
            c = (140, 148, 130) if rnd.random() < 0.5 else (82, 94, 76)
            fl.disc((x, -0.47 + t * L), rnd.uniform(0.004, 0.009), 0.003, c, 6)

    def wormwood(fl):
        # Полынь горькая: дважды-перисторассечённый лист, доли узкие, тупые, серебристые.
        rnd = random.Random(2)
        fl.line(axis_points(0.9, 14), 0.045, 0.022, 0.0, (80, 96, 74), (94, 106, 84))
        for k in range(5):
            t = 0.22 + k * 0.16
            for sgn in (-1, 1):
                ang = sgn * (0.95 - 0.1 * k)
                y0 = -0.47 + t * 0.9
                l1 = 0.42 * (1.0 - 0.55 * t)
                pts = [(math.sin(ang) * l1 * s, y0 + math.cos(ang) * l1 * s) for s in (q / 6 for q in range(7))]
                fl.line(pts, 0.055, 0.042, 0.001, (84, 100, 76), (100, 114, 90))
                # Вторичные доли.
                for q in range(1, 4):
                    s = q / 4
                    bx, by = pts[int(s * 6)]
                    for sg2 in (-1, 1):
                        a2 = ang + sg2 * 0.8
                        l2 = l1 * 0.32
                        p2 = [(bx + math.sin(a2) * l2 * u, by + math.cos(a2) * l2 * u) for u in (0, 0.5, 1.0)]
                        fl.line(p2, 0.046, 0.036, 0.0015, (86, 102, 78), (104, 118, 94))
                tip = pts[-1]
                fl.disc(tip, 0.026, 0.002, (104, 118, 94), 8)

    def yarrow(fl):
        # Тысячелистник: узкий лист, рассечённый на множество крошечных долек («перо»).
        fl.line(axis_points(0.92, 14), 0.022, 0.008, 0.0, (78, 106, 52))
        for k in range(30):
            t = 0.04 + k * 0.032
            y0 = -0.47 + t * 0.92
            span = 0.13 * math.sin(math.pi * min(t * 1.1, 1.0)) ** 0.6 + 0.02
            for sgn in (-1, 1):
                a = sgn * 1.15
                pts = [(math.sin(a) * span * u, y0 + math.cos(a) * span * u) for u in (0, 0.5, 1.0)]
                fl.line(pts, 0.012, 0.006, 0.001, (82, 110, 54), (98, 124, 62))
                for u in (0.45, 0.8):
                    bx, by = math.sin(a) * span * u, y0 + math.cos(a) * span * u
                    for s2 in (-1, 1):
                        a2 = a + s2 * 0.9
                        fl.line([(bx, by), (bx + math.sin(a2) * 0.03, by + math.cos(a2) * 0.03)], 0.008, 0.004, 0.0015, (90, 118, 58))

    def plantain(fl):
        # Подорожник большой: широкоовальный лист с 5–7 дуговидными жилками, черешок.
        L = 0.94
        wf = lambda t: 0.0 if t < 0.32 else 0.34 * math.sin(math.pi * min((t - 0.32) / 0.68, 1.0)) ** 0.65
        l, r = leaf_outline(L, wf, 50, serr=6, depth=0.03)
        fl.strip(l, r, 0.0, leaf_col((58, 88, 38), (80, 110, 56), 1.1, 0.92))
        fl.line(axis_points(0.36, 6), 0.05, 0.035, 0.001, (110, 130, 80))
        for k in (-2, -1, 0, 1, 2):
            pts = []
            for q in range(16):
                t = 0.32 + 0.66 * q / 15
                w = wf(t) * 0.78 * k / 2.5
                pts.append((w, -0.47 + t * L))
            fl.line(pts, 0.016, 0.006, 0.002, (98, 122, 74))
        rnd = random.Random(3)
        for _ in range(140):
            t = rnd.uniform(0.35, 0.95)
            w = wf(t) * 0.9
            fl.disc((rnd.uniform(-w, w), -0.47 + t * L), rnd.uniform(0.004, 0.008), 0.003, (46, 74, 32), 5)

    def mallow(fl):
        # Мальва лесная: округлый лист с 5–7 неглубокими лопастями, городчатый край, жилки
        # пальчатые от черешка, у основания тёмное пятнышко.
        c = (0.0, -0.08)
        rf = lambda a: 0.4 * (0.78 + 0.22 * abs(math.cos(3.5 * a))) * (1.0 - 0.05 * (math.sin(a * 40) > 0.6)) * (0.35 if abs(((a - math.pi * 1.5 + math.pi) % math.tau) - math.pi) < 0.25 else 1.0)
        fl.polar(c, rf, 0.0, (66, 98, 40), (84, 116, 52), 120)
        for k in range(7):
            a = math.pi * 1.5 + (k - 3) * 0.75 + math.pi
            pts = [(c[0] + math.cos(a) * 0.36 * s, c[1] + math.sin(a) * 0.36 * s) for s in (q / 6 for q in range(7))]
            fl.line(pts, 0.016, 0.004, 0.001, (98, 128, 70))
        fl.line([(0.0, -0.5), c], 0.03, 0.025, 0.002, (100, 120, 70))
        fl.disc(c, 0.03, 0.003, (52, 70, 34), 10)

    def mint(fl):
        # Мята: яйцевидно-ланцетный лист, остропильчатый край, морщинистый, ярко-зелёный.
        L = 0.94
        wf = lambda t: 0.25 * math.sin(math.pi * min(t, 1.0)) ** 0.75 * (1.0 - 0.35 * t)
        l, r = leaf_outline(L, wf, 104, serr=13, depth=0.14, sharp=2.0)
        fl.strip(l, r, 0.0, leaf_col((70, 118, 46), (96, 138, 64), 1.06, 0.92))
        veins(fl, L, wf, 0.002, (56, 96, 38), pairs=7, ang=0.8, mid_w=0.013)

    def comfrey(fl):
        # Окопник: крупный ланцетный лист, жёсткоопушённый, сетка жилок вдавлена.
        L = 0.95
        wf = lambda t: 0.22 * math.sin(math.pi * t) ** 0.85 * (1.0 - 0.15 * t)
        l, r = leaf_outline(L, wf, 50)
        fl.strip(l, r, 0.0, leaf_col((62, 92, 42), (88, 112, 64), 1.07, 0.95))
        veins(fl, L, wf, 0.002, (52, 78, 36), pairs=8, ang=1.05, mid_w=0.016)
        rnd = random.Random(6)
        for _ in range(220):
            t = rnd.uniform(0.04, 0.96)
            w = wf(t) * 0.9
            fl.disc((rnd.uniform(-w, w), -0.47 + t * L), 0.0035, 0.003, (110, 130, 92), 5)

    def henbane(fl):
        # Белена чёрная: крупный выемчато-лопастной лист, серо-зелёный, липко-опушённый,
        # светлая средняя жилка.
        L = 0.95
        wf = lambda t: 0.3 * math.sin(math.pi * t) ** 0.7 * (0.62 + 0.38 * abs(math.sin(math.pi * 4.5 * t)))
        l, r = leaf_outline(L, wf, 80)
        fl.strip(l, r, 0.0, leaf_col((88, 108, 74), (150, 160, 120), 1.05, 0.92))
        veins(fl, L, wf, 0.002, (138, 150, 112), pairs=5, ang=0.85, mid_w=0.03)

    def woad(fl):
        # Вайда красильная: продолговатый цельный лист, сизо-зелёный (налёт), гладкий.
        L = 0.95
        wf = lambda t: 0.16 * math.sin(math.pi * t) ** 0.6 * (1.0 + 0.2 * t)
        l, r = leaf_outline(L, wf, 40)
        fl.strip(l, r, 0.0, leaf_col((92, 122, 108), (150, 170, 150), 1.06, 0.95))
        fl.line(axis_points(L, 12), 0.022, 0.006, 0.002, (150, 170, 150))

    def inula(fl):
        # Девясил высокий: огромный эллиптический лист, неровно-зубчатый, сверху шершавый,
        # снизу бархатистый; жилки сетчатые.
        L = 0.95
        wf = lambda t: 0.28 * math.sin(math.pi * t) ** 0.8
        l, r = leaf_outline(L, wf, 128, serr=16, depth=0.05, sharp=1.5)
        fl.strip(l, r, 0.0, leaf_col((82, 108, 52), (120, 138, 86), 1.06, 0.94))
        veins(fl, L, wf, 0.002, (112, 132, 80), pairs=10, ang=0.95, mid_w=0.02)

    def small(fl):
        # Мелкий эллиптический лист (зверобой, марена), у зверобоя с просвечивающими точками.
        L = 0.92
        wf = lambda t: 0.17 * math.sin(math.pi * t) ** 0.7
        l, r = leaf_outline(L, wf, 30)
        fl.strip(l, r, 0.0, leaf_col((70, 102, 44), (94, 122, 60), 1.08, 0.92))
        fl.line(axis_points(L, 8), 0.025, 0.008, 0.001, (96, 124, 64))
        rnd = random.Random(10)
        for _ in range(20):
            t = rnd.uniform(0.1, 0.9)
            w = wf(t) * 0.7
            fl.disc((rnd.uniform(-w, w), -0.47 + t * L), 0.012, 0.002, (120, 146, 80), 6)

    def thyme_sprig(fl):
        # Веточка чабреца: тонкий стебелёк с супротивными крошечными листочками.
        fl.line(axis_points(0.92, 10, bend=0.08), 0.03, 0.02, 0.0, (110, 88, 70))
        for k in range(9):
            t = 0.08 + k * 0.1
            y = -0.47 + t * 0.92
            x = 0.08 * 0.92 * t * t
            for sgn in (-1, 1):
                a = sgn * 0.9
                L = 0.2 * (1.0 - 0.4 * t)
                l, r = leaf_outline(L, lambda u: 0.055 * math.sin(math.pi * u) ** 0.6, 10, base=(x, y), ang=-a)
                fl.strip(l, r, 0.001, leaf_col((72, 96, 56), (92, 112, 70), 1.08, 0.9))

    def plantain_spike(fl):
        # Колос подорожника: тонкий цветонос, плотный буровато-зелёный колос с белыми тычинками.
        fl.line(axis_points(0.94, 10), 0.03, 0.025, 0.0, (96, 110, 66))
        rnd = random.Random(11)
        for k in range(70):
            t = 0.45 + 0.53 * k / 70
            y = -0.47 + t * 0.94
            fl.disc((rnd.uniform(-0.05, 0.05), y), 0.03, 0.001, (104, 96, 62) if rnd.random() < 0.6 else (84, 92, 56), 7)
            if rnd.random() < 0.4:
                fl.disc((rnd.uniform(-0.08, 0.08), y), 0.012, 0.002, (226, 222, 200), 5)

    def bud(fl):
        # Бутон мака: поникший яйцевидный, щетинисто-опушённый.
        fl.polar((0.0, 0.05), lambda a: 0.3 * (0.75 + 0.25 * math.sin(a)), 0.0, (100, 126, 64), (78, 102, 50), 60)
        fl.line([(0.0, -0.5), (0.0, -0.25)], 0.05, 0.04, 0.001, (94, 118, 60))
        rnd = random.Random(12)
        for _ in range(60):
            a = rnd.uniform(0, math.tau)
            r = 0.3 * (0.75 + 0.25 * math.sin(a))
            fl.line([(math.cos(a) * r * 0.95, 0.05 + math.sin(a) * r * 0.95), (math.cos(a) * (r + 0.05), 0.05 + math.sin(a) * (r + 0.05))], 0.006, 0.003, 0.002, (150, 160, 120))

    def rose_leaf(fl):
        # Шиповник собачий: непарноперистый лист из 5–7 эллиптических пильчатых листочков.
        fl.line(axis_points(0.9, 10), 0.022, 0.012, 0.0, (88, 104, 56))
        pos = [(0.12, 1), (0.12, -1), (0.42, 1), (0.42, -1), (0.68, 1), (0.68, -1)]
        for (t, sgn) in pos:
            y0 = -0.47 + t * 0.9
            L = 0.3
            l, r = leaf_outline(L, lambda u: 0.085 * math.sin(math.pi * u) ** 0.75, 64, base=(0.0, y0), ang=-sgn * 1.05, serr=8, depth=0.18, sharp=2.0)
            fl.strip(l, r, 0.001, leaf_col((58, 94, 44), (82, 114, 60), 1.08, 0.88))
        l, r = leaf_outline(0.32, lambda u: 0.095 * math.sin(math.pi * u) ** 0.75, 64, base=(0.0, -0.47 + 0.62 * 0.9 + 0.08), serr=8, depth=0.18, sharp=2.0)
        fl.strip(l, r, 0.001, leaf_col((58, 94, 44), (82, 114, 60), 1.08, 0.88))

    def poppy_petal(fl):
        # Лепесток мака-самосейки: широкий, тонкий, алый, у основания чёрное пятно.
        rf = lambda a: 0.0
        pts_l, pts_r = leaf_outline(0.95, lambda t: 0.46 * math.sin(math.pi * min(0.15 + t * 0.85, 1.0)) ** 0.5 * (0.35 + 0.65 * min(t * 2.0, 1.0)), 40)

        def col(t, s):
            if t < 0.16:
                return (28, 22, 24)
            if t < 0.22:
                return mixc((28, 22, 24), (200, 28, 24), (t - 0.16) / 0.06)
            return mixc((206, 30, 24), (226, 46, 32), t) if s != 0 else (196, 26, 22)
        fl.strip(pts_l, pts_r, 0.0, col)
        rnd = random.Random(13)
        for k in range(16):
            a = -0.9 + 1.8 * k / 15
            pts = [(math.sin(a) * 0.4 * s, -0.47 + 0.15 + math.cos(a) * 0.75 * s) for s in (q / 5 for q in range(6))]
            fl.line(pts, 0.006, 0.003, 0.001, (186, 22, 20))

    def petals(fl, n, c, r, pw, col, centre, rot=0.0, notch=0.0, stripes=None):
        for k in range(n):
            a = rot + k / n * math.tau
            L = r
            wf = (lambda t, pw=pw, notch=notch: pw * math.sin(math.pi * min(0.1 + t * 0.92, 1.0)) ** 0.6 * (1.0 - notch * math.exp(-((t - 1.0) / 0.12) ** 2)))
            l, rr = leaf_outline(L, wf, 20, base=c, ang=a - math.pi / 2 + math.pi)
            fl.strip(l, rr, 0.001 * k / n, col)
            if stripes:
                for q in (-0.5, 0.0, 0.5):
                    pts = [(c[0] + math.cos(a + q * 0.25) * L * s, c[1] + math.sin(a + q * 0.25) * L * s) for s in (0.1, 0.5, 0.85)]
                    fl.line(pts, 0.008, 0.003, 0.002, stripes)
        fl.disc(c, centre[0], 0.003, centre[1], 12)

    def fl_hypericum(fl):
        # Зверобой продырявленный: 5 жёлтых лепестков с чёрными точками по краю, пучки тычинок.
        petals(fl, 5, (0.0, 0.0), 0.44, 0.18, lambda t, s: mixc((228, 180, 24), (246, 204, 46), t), (0.07, (220, 170, 30)), rot=0.3)
        rnd = random.Random(14)
        for _ in range(40):
            a = rnd.uniform(0, math.tau)
            r = rnd.uniform(0.04, 0.2)
            fl.line([(0, 0), (math.cos(a) * r, math.sin(a) * r)], 0.005, 0.004, 0.004, (238, 196, 60))
            fl.disc((math.cos(a) * r, math.sin(a) * r), 0.012, 0.005, (200, 120, 30), 5)
        for k in range(5):
            a = 0.3 + k / 5 * math.tau
            fl.disc((math.cos(a) * 0.36, math.sin(a) * 0.36), 0.012, 0.004, (40, 30, 20), 5)

    def fl_mallow(fl):
        # Мальва лесная: 5 выемчатых розово-лиловых лепестков с тёмными жилками.
        petals(fl, 5, (0.0, 0.0), 0.46, 0.2, lambda t, s: mixc((168, 84, 150), (196, 112, 176), t), (0.06, (230, 220, 220)), rot=0.2, notch=0.5, stripes=(96, 30, 90))

    def fl_rose(fl):
        # Шиповник: 5 обратносердцевидных бледно-розовых лепестков, к центру белеют, жёлтые тычинки.
        petals(fl, 5, (0.0, 0.0), 0.46, 0.22, lambda t, s: mixc((248, 236, 226), (236, 168, 186), min(t * 1.4, 1.0)), (0.1, (222, 186, 64)), rot=0.4, notch=0.35)
        rnd = random.Random(15)
        for _ in range(50):
            a = rnd.uniform(0, math.tau)
            r = rnd.uniform(0.04, 0.13)
            fl.disc((math.cos(a) * r, math.sin(a) * r), 0.012, 0.005, (210, 160, 40), 5)

    def fl_inula(fl):
        # Девясил: корзинка с многочисленными узкими жёлтыми язычками и оранжево-жёлтым диском.
        for k in range(46):
            a = k / 46 * math.tau
            L = 0.44 + 0.03 * math.sin(k * 7.3)
            l, r = leaf_outline(L, lambda t: 0.018 * math.sin(math.pi * min(0.2 + t, 1.0)) ** 0.4, 10, base=(0.0, 0.0), ang=a)
            fl.strip(l, r, 0.0005 * (k % 3), lambda t, s: mixc((236, 186, 26), (248, 206, 52), t))
        fl.disc((0, 0), 0.16, 0.004, (196, 132, 20), 24, rim=(214, 156, 28))
        rnd = random.Random(16)
        for _ in range(90):
            a = rnd.uniform(0, math.tau)
            r = rnd.uniform(0, 0.15)
            fl.disc((math.cos(a) * r, math.sin(a) * r), 0.008, 0.005, (226, 168, 40) if rnd.random() < 0.5 else (160, 100, 20), 5)

    def fl_yarrow(fl):
        # Тысячелистник: щиток из десятков мелких белых корзинок (вид сверху).
        rnd = random.Random(17)
        for _ in range(90):
            a = rnd.uniform(0, math.tau)
            r = 0.42 * math.sqrt(rnd.random())
            c = (math.cos(a) * r, math.sin(a) * r)
            for q in range(5):
                b = q / 5 * math.tau + rnd.random()
                fl.disc((c[0] + math.cos(b) * 0.022, c[1] + math.sin(b) * 0.022), 0.02, 0.001, (240, 238, 226), 6)
            fl.disc(c, 0.014, 0.003, (214, 204, 168), 6)

    def fl_thyme(fl):
        # Чабрец: головчатое соцветие из мелких розово-лиловых двугубых цветков.
        rnd = random.Random(18)
        for _ in range(60):
            a = rnd.uniform(0, math.tau)
            r = 0.38 * math.sqrt(rnd.random())
            c = (math.cos(a) * r, math.sin(a) * r)
            fl.disc(c, rnd.uniform(0.04, 0.06), 0.001 * rnd.random(), (196, 118, 172) if rnd.random() < 0.6 else (172, 96, 150), 7)
            fl.disc(c, 0.015, 0.004, (226, 176, 210), 5)

    def fl_henbane(fl):
        # Белена: воронковидный венчик, грязно-жёлтый с густой фиолетовой сеткой жилок и
        # тёмно-фиолетовым зевом.
        fl.polar((0, 0), lambda a: 0.45 * (0.9 + 0.1 * math.cos(5 * a)), 0.0, (70, 24, 56), (214, 196, 128), 80)
        for k in range(15):
            a = k / 15 * math.tau
            pts = [(math.cos(a) * 0.42 * s, math.sin(a) * 0.42 * s) for s in (0.12, 0.4, 0.7, 0.95)]
            fl.line(pts, 0.012, 0.005, 0.002, (110, 46, 88))
            for s in (0.45, 0.7):
                b = a + 0.2
                fl.line([(math.cos(a) * 0.42 * s, math.sin(a) * 0.42 * s), (math.cos(b) * 0.42 * (s + 0.12), math.sin(b) * 0.42 * (s + 0.12))], 0.006, 0.004, 0.002, (120, 56, 96))
        fl.disc((0, 0), 0.12, 0.003, (52, 18, 44), 16)

    def fl_comfrey(fl):
        # Окопник: завиток из поникших трубчато-колокольчатых лиловых цветков (вид сбоку).
        stalk = [(-0.35 + 0.7 * s, 0.35 - 0.25 * math.sin(math.pi * s)) for s in (q / 10 for q in range(11))]
        fl.line(stalk, 0.035, 0.02, 0.0, (88, 110, 60))
        for k in range(7):
            s = 0.08 + k * 0.13
            x, y = stalk[int(s * 10)]
            L = 0.32
            ang = math.pi + 0.15 * (k - 3)
            l, r = leaf_outline(L, lambda t: 0.07 * (0.6 + 0.5 * t) * (1.0 if t < 0.9 else 1.1), 14, base=(x, y), ang=ang)
            fl.strip(l, r, 0.001, lambda t, s2: mixc((96, 40, 100), (140, 70, 140), t) if s2 != 0 else (150, 84, 150))
            # Зубчики отгиба.
            tip = (x - math.sin(ang) * L, y + math.cos(ang) * L)
            fl.disc(tip, 0.06, 0.002, (150, 80, 148), 6)

    def spike(fl, whorls, flower, calyx, stalk_c, w0=0.2, fl_r=0.05, n_per=10, top=0.94, lips=False):
        fl.line(axis_points(top, 10), 0.03, 0.018, 0.0, stalk_c)
        rnd = random.Random(int(sum(flower)) + whorls)
        for k in range(whorls):
            t = 0.25 + 0.72 * k / max(whorls - 1, 1)
            y = -0.47 + t * top
            w = w0 * (1.0 - 0.4 * t)
            for q in range(n_per):
                x = rnd.uniform(-w, w)
                fl.disc((x * 0.6, y - 0.02), fl_r * 0.7, 0.001, calyx, 6)
                if lips:
                    # Двугубый венчик: верхняя губа шлемом, нижняя трёхлопастная.
                    fl.polar((x, y + 0.015), lambda a: fl_r * (1.0 + 0.4 * math.cos(a - math.pi / 2)), 0.002, shade(flower, 0.8), flower, 16)
                else:
                    fl.disc((x, y), fl_r * rnd.uniform(0.7, 1.1), 0.002, flower, 7)

    def sp_sage(fl):
        spike(fl, 6, (124, 96, 196), (92, 70, 110), (110, 120, 96), w0=0.24, fl_r=0.06, n_per=6, lips=True)

    def sp_mint(fl):
        spike(fl, 14, (196, 156, 206), (150, 110, 160), (96, 120, 70), w0=0.12, fl_r=0.04, n_per=10)

    def sp_woad(fl):
        # Метёлка мелких жёлтых цветков на тонких веточках (вайда; у марены — зеленее).
        fl.line(axis_points(0.94, 10), 0.025, 0.014, 0.0, (100, 120, 80))
        rnd = random.Random(21)
        for k in range(9):
            t = 0.3 + k * 0.075
            y0 = -0.47 + t * 0.94
            for sgn in (-1, 1):
                L = 0.38 * (1.0 - 0.6 * (t - 0.3))
                a = sgn * (0.9 - 0.3 * t)
                pts = [(math.sin(a) * L * s, y0 + math.cos(a) * L * s) for s in (q / 6 for q in range(7))]
                fl.line(pts, 0.012, 0.007, 0.001, (104, 124, 82))
                for (px, py) in pts[2:]:
                    for _ in range(3):
                        fl.disc((px + rnd.uniform(-0.03, 0.03), py + rnd.uniform(-0.02, 0.04)), 0.016, 0.002, (236, 212, 60) if rnd.random() < 0.8 else (210, 190, 50), 6)

    def sp_wormwood(fl):
        # Метёлка полыни: густые веточки с поникшими шаровидными серо-жёлтыми корзинками.
        fl.line(axis_points(0.94, 10), 0.036, 0.02, 0.0, (94, 106, 84))
        rnd = random.Random(22)
        for k in range(12):
            t = 0.12 + k * 0.07
            y0 = -0.47 + t * 0.94
            for sgn in (-1, 1):
                L = 0.3 * (1.0 - 0.5 * t)
                a = sgn * 0.7
                pts = [(math.sin(a) * L * s, y0 + math.cos(a) * L * s) for s in (q / 5 for q in range(6))]
                fl.line(pts, 0.02, 0.012, 0.001, (96, 110, 86))
                for (px, py) in pts[1:]:
                    fl.disc((px, py - 0.015), 0.017, 0.002, (120, 122, 92) if rnd.random() < 0.6 else (100, 112, 86), 7)

    for name, f in [("sage", sage), ("wormwood", wormwood), ("yarrow", yarrow), ("plantain", plantain), ("mallow", mallow),
                    ("mint", mint), ("comfrey", comfrey), ("henbane", henbane), ("woad", woad), ("inula", inula),
                    ("small", small), ("thyme_sprig", thyme_sprig), ("plantain_spike", plantain_spike), ("bud", bud),
                    ("rose_leaf", rose_leaf), ("poppy_petal", poppy_petal), ("fl_hypericum", fl_hypericum), ("fl_mallow", fl_mallow),
                    ("fl_rose", fl_rose), ("fl_inula", fl_inula), ("fl_yarrow", fl_yarrow), ("fl_thyme", fl_thyme),
                    ("fl_henbane", fl_henbane), ("fl_comfrey", fl_comfrey), ("sp_sage", sp_sage), ("sp_mint", sp_mint),
                    ("sp_woad", sp_woad), ("sp_wormwood", sp_wormwood)]:
        cells[name] = f
    return cells


def flat_material():
    m = bpy.data.materials.get("mrpg_herb_flat") or bpy.data.materials.new("mrpg_herb_flat")
    m.use_nodes = True
    nt = m.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    em = nt.nodes.new("ShaderNodeEmission")
    attr = nt.nodes.new("ShaderNodeAttribute")
    attr.attribute_name = "col"
    noise = nt.nodes.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value = 60.0
    noise.inputs["Detail"].default_value = 6.0
    ramp = nt.nodes.new("ShaderNodeMapRange")
    ramp.inputs["To Min"].default_value = 0.86
    ramp.inputs["To Max"].default_value = 1.12
    mul = nt.nodes.new("ShaderNodeMix")
    mul.data_type = "RGBA"
    mul.blend_type = "MULTIPLY"
    mul.inputs["Factor"].default_value = 1.0
    nt.links.new(noise.outputs["Fac"], ramp.inputs["Value"])
    nt.links.new(attr.outputs["Color"], mul.inputs[6])
    nt.links.new(ramp.outputs["Result"], mul.inputs[7])
    nt.links.new(mul.outputs[2], em.inputs["Color"])
    nt.links.new(em.outputs[0], out.inputs["Surface"])
    return m


def atlas_scene():
    sc = bpy.data.scenes.get("mrpg_herbs_atlas") or bpy.data.scenes.new("mrpg_herbs_atlas")
    for ob in list(sc.objects):
        bpy.data.objects.remove(ob, do_unlink=True)
    sc.render.engine = "BLENDER_EEVEE"
    sc.render.film_transparent = True
    sc.render.resolution_x = CELL * SS
    sc.render.resolution_y = CELL * SS
    sc.render.resolution_percentage = 100
    sc.render.image_settings.file_format = "PNG"
    sc.render.image_settings.color_mode = "RGBA"
    sc.view_settings.view_transform = "Standard"
    sc.view_settings.look = "None"
    try:
        sc.eevee.taa_render_samples = 16
    except AttributeError:
        pass
    if sc.world is None:
        sc.world = bpy.data.worlds.new("mrpg_herbs_world")
    sc.world.use_nodes = True
    bg = sc.world.node_tree.nodes.get("Background")
    if bg:
        bg.inputs["Strength"].default_value = 0.0
    cam_data = bpy.data.cameras.new("mrpg_herbs_cam")
    cam_data.type = "ORTHO"
    cam_data.ortho_scale = 1.0
    cam = bpy.data.objects.new("mrpg_herbs_cam", cam_data)
    cam.location = (0, 0, 5)
    sc.collection.objects.link(cam)
    sc.camera = cam
    return sc


def render_to_array(sc, path):
    sc.render.filepath = path
    bpy.ops.render.render(write_still=True, scene=sc.name)
    img = bpy.data.images.load(path, check_existing=False)
    a = np.array(img.pixels[:], dtype=np.float32).reshape(img.size[1], img.size[0], 4)
    bpy.data.images.remove(img)
    return a


def downsample(a, k):
    h, w = a.shape[0] // k, a.shape[1] // k
    pre = a.copy()
    pre[..., :3] *= pre[..., 3:4]
    pre = pre.reshape(h, k, w, k, 4).mean(axis=(1, 3))
    al = pre[..., 3:4]
    pre[..., :3] = np.where(al > 1e-4, pre[..., :3] / np.maximum(al, 1e-4), 0.0)
    return pre


def bleed(a, iters=24 * CELL // 256):
    """Цвет прозрачных пикселей — от ближайших непрозрачных (альфа не трогается)."""
    rgb = a[..., :3].copy()
    known = a[..., 3] > 0.05
    for _ in range(iters):
        acc = np.zeros_like(rgb)
        cnt = np.zeros(rgb.shape[:2], dtype=np.float32)
        for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            k = np.roll(known, (dy, dx), axis=(0, 1))
            acc += np.roll(rgb, (dy, dx), axis=(0, 1)) * k[..., None]
            cnt += k
        grow = (~known) & (cnt > 0)
        rgb[grow] = acc[grow] / cnt[grow][:, None]
        known = known | grow
    out = a.copy()
    out[..., :3] = rgb
    return out


def build_atlas(out_dir):
    os.makedirs(out_dir, exist_ok=True)
    sc = atlas_scene()
    mat = flat_material()
    cells = build_cells()
    atlas = np.zeros((ATLAS, ATLAS, 4), dtype=np.float32)
    tmp = os.path.join(out_dir, "_cell.png")
    # Клетки с подклетками рендерим целиком: четыре рисунка по четвертям.
    groups = {}
    for name, c in C.items():
        key = c[0] if isinstance(c, tuple) else c
        groups.setdefault(key, []).append((name, c))
    for key, items in sorted(groups.items()):
        for ob in [o for o in sc.objects if o.type == "MESH"]:
            bpy.data.objects.remove(ob, do_unlink=True)
        for name, c in items:
            fl = Flat()
            cells[name](fl)
            ob = fl.to_object(sc, f"herbcell_{name}", mat)
            if isinstance(c, tuple):
                j = c[1]
                ob.scale = (0.5, 0.5, 1.0)
                ob.location = ((j % 2 - 0.5) * 0.5, (0.5 - j // 2) * 0.5, 0.0)
        arr = downsample(render_to_array(sc, tmp), SS)
        if key <= 12:
            # Листья приглушаем под степную траву игры: на солнце сочная зелень горела салатом.
            lum = (arr[:, :, :3] * (0.3, 0.59, 0.11)).sum(axis=2, keepdims=True)
            arr[:, :, :3] = (arr[:, :, :3] * 0.72 + lum * 0.28) * 0.88
        col, row = key % 4, key // 4
        # Пиксели Blender идут снизу вверх, ряд 0 атласа — сверху.
        y0 = ATLAS - (row + 1) * CELL
        atlas[y0:y0 + CELL, col * CELL:(col + 1) * CELL] = arr
    for ob in [o for o in sc.objects if o.type == "MESH"]:
        bpy.data.objects.remove(ob, do_unlink=True)
    atlas = bleed(atlas)
    img = bpy.data.images.new("herb_atlas", ATLAS, ATLAS, alpha=True)
    img.pixels[:] = atlas.ravel()
    path = os.path.join(out_dir, "herb_atlas.png")
    img.filepath_raw = path
    img.file_format = "PNG"
    img.save()
    bpy.data.images.remove(img)
    if os.path.exists(tmp):
        os.remove(tmp)
    return path


# ---------------------------------------------------------------------------------------------
# Модели

class Plant:
    def __init__(self, height):
        self.bm = bmesh.new()
        self.uv = self.bm.loops.layers.uv.new("UVMap")
        self.wind = self.bm.loops.layers.uv.new("Wind")
        self.col = self.bm.loops.layers.float_color.new("Col")
        self.h = height

    def _face(self, vs, uvs, cols, phase):
        try:
            f = self.bm.faces.new(vs)
        except ValueError:
            return None
        for l, uv, c in zip(f.loops, uvs, cols):
            l[self.uv].uv = uv
            flex = max(0.0, min(1.0, l.vert.co.z / self.h)) ** 1.4
            l[self.wind].uv = (flex, phase)
            l[self.col] = (c, c, c, 1.0)
        return f

    def ao(self, p):
        """Затенение в вершине: у земли и внутри куста темнее."""
        z = max(0.0, min(1.0, p.z / self.h))
        r = math.hypot(p.x, p.y) / max(self.h * 0.6, 0.05)
        return 0.45 + 0.55 * min(1.0, z ** 0.6 * 0.8 + min(r, 1.0) * 0.35)

    def tube(self, pts, r0, r1, rect, phase, sides=5):
        """Стебель: трубка по точкам; текстура — узкая полоска по центру клетки (цвет стебля)."""
        rings = []
        n = len(pts)
        for k, p in enumerate(pts):
            a = pts[max(k - 1, 0)]
            b = pts[min(k + 1, n - 1)]
            d = (b - a).normalized()
            side = d.cross(Vector((0, 0, 1)))
            if side.length < 1e-4:
                side = Vector((1, 0, 0))
            side.normalize()
            up = side.cross(d).normalized()
            r = r0 + (r1 - r0) * k / max(n - 1, 1)
            rings.append([self.bm.verts.new(p + (side * math.cos(q / sides * math.tau) + up * math.sin(q / sides * math.tau)) * r) for q in range(sides)])
        u0, v0, du, dv = rect
        for k in range(n - 1):
            for q in range(sides):
                a, b = rings[k][q], rings[k][(q + 1) % sides]
                c, d2 = rings[k + 1][(q + 1) % sides], rings[k + 1][q]
                uvs = [(u0 + du * (0.45 + 0.1 * q / sides), v0 + dv * 0.3)] * 4
                self._face((a, b, c, d2), uvs, [self.ao(v.co) for v in (a, b, c, d2)], phase)

    def leaf(self, base, direction, length, width, rect, phase, droop=0.6, fold=0.25, roll=0.0, na=4, rise=None):
        """Лист: сетка na×2 вдоль средней жилки, кончик поникает на droop (рад), половинки
        листа сложены вдоль жилки (fold)."""
        width = width / FILL.get(tuple(rect), 1.0)
        d = Vector(direction).normalized()
        side = d.cross(Vector((0, 0, 1)))
        if side.length < 1e-4:
            side = Vector((1, 0, 0))
        side.normalize()
        if roll:
            side = Matrix.Rotation(roll, 3, d) @ side
        normal = side.cross(d).normalized()
        if normal.z < 0:
            normal = -normal
        u0, v0, du, dv = rect
        grid = []
        p = Vector(base)
        cur = d.copy()
        step = length / na
        for k in range(na + 1):
            t = k / na
            row = []
            for s in (-1, 0, 1):
                off = side * (s * width * 0.5) + normal * (fold * width * 0.5 * (1 - abs(s)) * math.sin(math.pi * min(t * 1.2, 1.0)))
                row.append(self.bm.verts.new(p + off))
            grid.append(row)
            # Кончик поникает: направление поворачивается вниз вокруг оси `side`.
            ang = droop * (2 * t + 1) / na
            cur = (Matrix.Rotation(-ang, 3, side) @ cur).normalized()
            p = p + cur * step
        for k in range(na):
            for s in range(2):
                vs = (grid[k][s], grid[k][s + 1], grid[k + 1][s + 1], grid[k + 1][s])
                uvs = [(u0 + du * (0.03 + 0.94 * (s + ds) / 2), v0 + dv * (0.03 + 0.94 * (k + dk) / na)) for (ds, dk) in ((0, 0), (1, 0), (1, 1), (0, 1))]
                self._face(vs, uvs, [self.ao(v.co) * (0.9 + 0.1 * (k + 1) / na) for v in vs], phase)

    def card(self, center, right, up, w, h, rect, phase, bright=1.0):
        right = Vector(right).normalized() * (w / 2)
        up = Vector(up).normalized() * (h / 2)
        c = Vector(center)
        vs = [self.bm.verts.new(p) for p in (c - right - up, c + right - up, c + right + up, c - right + up)]
        u0, v0, du, dv = rect
        uvs = [(u0 + du * 0.02, v0 + dv * 0.02), (u0 + du * 0.98, v0 + dv * 0.02), (u0 + du * 0.98, v0 + dv * 0.98), (u0 + du * 0.02, v0 + dv * 0.98)]
        self._face(vs, uvs, [min(1.0, self.ao(v.co) * bright) for v in vs], phase)

    def flower_up(self, center, size, rect, phase, tilt=0.25, rnd=None):
        """Цветок/щиток лицом вверх (наклон tilt)."""
        rnd = rnd or random
        a = rnd.uniform(0, math.tau)
        right = Vector((math.cos(a), math.sin(a), 0))
        fwd = Vector((-math.sin(a), math.cos(a), 0))
        up = (fwd * math.cos(tilt) + Vector((0, 0, 1)) * math.sin(tilt)).normalized()
        up = (Matrix.Rotation(-math.pi / 2 + tilt, 3, right) @ fwd)
        self.card(center, right, up, size, size, rect, phase, 1.15)

    def cross(self, base, height, width, rect, phase, yaw=0.0, n=2, lean=None):
        """Скрещённые вертикальные карточки (колос, метёлка) от base вверх."""
        top_dir = Vector(lean or (0, 0, 1)).normalized()
        for k in range(n):
            a = yaw + k * math.pi / n
            right = Vector((math.cos(a), math.sin(a), 0))
            self.card(Vector(base) + top_dir * (height / 2), right, top_dir, width, height, rect, phase, 1.1)

    def to_mesh(self, name):
        bmesh.ops.recalc_face_normals(self.bm, faces=self.bm.faces)
        # Гладкие нормали: сложенный по жилке лист и круглый стебель без граней (снизу широкие
        # листья мальвы и окопника читались плоскими многоугольниками).
        for f in self.bm.faces:
            f.smooth = True
        me = bpy.data.meshes.new(name)
        self.bm.to_mesh(me)
        self.bm.free()
        me.color_attributes.active_color = me.color_attributes["Col"]
        return me


def stem_path(base, height, lean, bend, rnd, n=6):
    """Точки стебля: от основания вверх с наклоном и изгибом."""
    a = rnd.uniform(0, math.tau)
    d = Vector((math.cos(a), math.sin(a), 0))
    pts = []
    for k in range(n + 1):
        t = k / n
        pts.append(Vector(base) + d * (lean * height * t + bend * height * t * t) + Vector((0, 0, height * t * (1.0 - 0.12 * bend * t))))
    return pts, d


def along(pts, t):
    """Точка и направление на ломаной pts при доле длины t."""
    n = len(pts) - 1
    x = min(max(t, 0.0), 1.0) * n
    i = min(int(x), n - 1)
    f = x - i
    p = pts[i].lerp(pts[i + 1], f)
    return p, (pts[i + 1] - pts[i]).normalized()


def horiz(a, up=0.0):
    return Vector((math.cos(a), math.sin(a), up)).normalized()


STEM = (0.28, 0.0, 0.25, 0.25)  # полоска стебля берётся из середины клетки «small» → задаётся ниже


def stem_rect(name):
    u0, v0, du, dv = rect_of(name)
    return (u0 + du * 0.42, v0 + dv * 0.1, du * 0.16, dv * 0.3)


def opposite_leaves(p, pts, rect, rnd, phase, levels, L, W, t0=0.1, t1=0.85, droop=0.5, decuss=True, up=0.35, shrink=0.45):
    for k in range(levels):
        t = t0 + (t1 - t0) * k / max(levels - 1, 1)
        c, d = along(pts, t)
        a0 = rnd.uniform(0, math.tau) if k == 0 else a0 + (math.pi / 2 if decuss else 0.0) + rnd.uniform(-0.2, 0.2)
        s = 1.0 - shrink * t
        for q in (0, math.pi):
            p.leaf(c, horiz(a0 + q, up), L * s, W * s, rect, phase, droop=droop)


def alternate_leaves(p, pts, rect, rnd, phase, n, L, W, t0=0.1, t1=0.9, droop=0.5, up=0.4, shrink=0.5, petiole=0.0, petiole_rect=None):
    a = rnd.uniform(0, math.tau)
    for k in range(n):
        t = t0 + (t1 - t0) * k / max(n - 1, 1)
        c, d = along(pts, t)
        a += 2.4  # золотой угол
        s = 1.0 - shrink * t
        dirv = horiz(a, up)
        if petiole > 0:
            end = c + dirv * petiole * s
            p.tube([c, end], 0.003, 0.002, petiole_rect, phase, sides=3)
            c = end
        p.leaf(c, dirv, L * s, W * s, rect, phase, droop=droop)


def rosette(p, rect, rnd, phase, n, L, W, up=0.25, droop=0.45, r0=0.01):
    a = rnd.uniform(0, math.tau)
    for k in range(n):
        a += 2.4
        s = rnd.uniform(0.75, 1.1)
        p.leaf(Vector((math.cos(a) * r0, math.sin(a) * r0, 0.01)), horiz(a, up * rnd.uniform(0.6, 1.4)), L * s, W * s, rect, phase, droop=droop)


# Виды: функция сборки (Plant, rnd) и высота модели (м).
def m_salvia(rnd):
    # Шалфей лекарственный — полукустарник ~0.5 м: деревянистое основание, много олиственных
    # побегов, листья супротивные, черешковые, сверху — колосья с мутовками лиловых цветков.
    H = 0.55
    p = Plant(H)
    leaf, stem = rect_of("sage"), stem_rect("sage")
    for i in range(rnd.randint(16, 22)):
        h = rnd.uniform(0.22, 0.36)
        pts, d = stem_path((rnd.uniform(-0.05, 0.05), rnd.uniform(-0.05, 0.05), 0), h, rnd.uniform(0.3, 0.7), 0.15, rnd)
        ph = rnd.random()
        p.tube(pts, 0.005, 0.003, stem, ph)
        opposite_leaves(p, pts, leaf, rnd, ph, 7, 0.075, 0.03, 0.1, 0.95, droop=0.35, up=0.5, shrink=0.45)
        if rnd.random() < 0.45:
            top = pts[-1]
            p.cross(top, rnd.uniform(0.16, 0.22), 0.09, rect_of("sp_sage"), ph, rnd.uniform(0, 3))
    return p, H


def m_thymus(rnd):
    # Чабрец (тимьян Каллье) — подушка ~0.12 м из ползучих веточек, сверху головки розово-лиловых цветков.
    H = 0.14
    p = Plant(H)
    sprig = rect_of("thyme_sprig")
    for i in range(80):
        a = rnd.uniform(0, math.tau)
        r = 0.2 * math.sqrt(rnd.random())
        base = Vector((math.cos(a) * r, math.sin(a) * r, 0.0))
        ph = rnd.random()
        lean = horiz(a + rnd.uniform(-0.6, 0.6), rnd.uniform(0.8, 2.2))
        p.cross(base, rnd.uniform(0.07, 0.11), 0.06, sprig, ph, rnd.uniform(0, 3), lean=lean)
    for i in range(36):
        a = rnd.uniform(0, math.tau)
        r = 0.17 * math.sqrt(rnd.random())
        c = Vector((math.cos(a) * r, math.sin(a) * r, rnd.uniform(0.085, 0.12)))
        p.flower_up(c, 0.04, rect_of("fl_thyme"), rnd.random(), tilt=0.5, rnd=rnd)
    return p, H


def m_hypericum(rnd):
    # Зверобой продырявленный ~0.6 м: прямые двугранные стебли, листья мелкие супротивные,
    # сидячие; наверху щитковидная метёлка ярко-жёлтых цветков.
    H = 0.65
    p = Plant(H)
    leaf, stem = rect_of("small"), stem_rect("small")
    for i in range(rnd.randint(7, 11)):
        h = rnd.uniform(0.45, 0.62)
        pts, d = stem_path((rnd.uniform(-0.06, 0.06), rnd.uniform(-0.06, 0.06), 0), h, rnd.uniform(0.04, 0.15), 0.05, rnd)
        ph = rnd.random()
        p.tube(pts, 0.004, 0.0025, stem, ph)
        opposite_leaves(p, pts, leaf, rnd, ph, 12, 0.03, 0.012, 0.06, 0.85, droop=0.15, up=0.6, shrink=0.3)
        # Пазушные веточки верхней половины — тоже с листьями и цветками.
        for k in range(3):
            c, dd = along(pts, 0.55 + 0.12 * k)
            a = rnd.uniform(0, math.tau)
            bp = [c, c + horiz(a, 1.2) * 0.06, c + horiz(a, 1.8) * 0.13]
            p.tube(bp, 0.0022, 0.0015, stem, ph, sides=3)
            opposite_leaves(p, bp, leaf, rnd, ph, 3, 0.022, 0.009, 0.2, 0.8, droop=0.15, up=0.6)
            for q in range(rnd.randint(2, 4)):
                p.flower_up(bp[-1] + Vector((rnd.uniform(-0.02, 0.02), rnd.uniform(-0.02, 0.02), rnd.uniform(-0.01, 0.01))), rnd.uniform(0.026, 0.032), rect_of("fl_hypericum"), ph, tilt=0.4, rnd=rnd)
        top = pts[-1]
        for k in range(rnd.randint(8, 12)):
            a = rnd.uniform(0, math.tau)
            r = rnd.uniform(0.0, 0.06)
            c = top + Vector((math.cos(a) * r, math.sin(a) * r, rnd.uniform(-0.04, 0.01)))
            p.tube([top - Vector((0, 0, 0.05)), c], 0.0015, 0.001, stem, ph, sides=3)
            p.flower_up(c, rnd.uniform(0.028, 0.034), rect_of("fl_hypericum"), ph, tilt=0.35, rnd=rnd)
    return p, H


def m_hyoscyamus(rnd):
    # Белена чёрная ~0.6 м: розетка крупных выемчато-лопастных листьев, толстый опушённый стебель
    # с сидячими листьями, вверху однобокая кисть грязно-жёлтых воронок с фиолетовой сеткой.
    H = 0.6
    p = Plant(H)
    leaf, stem = rect_of("henbane"), stem_rect("henbane")
    rosette(p, leaf, rnd, rnd.random(), 9, 0.22, 0.12, up=0.3, droop=0.55)
    for i in range(rnd.randint(1, 2)):
        pts, d = stem_path((0, 0, 0), rnd.uniform(0.42, 0.55), 0.06, 0.12, rnd)
        ph = rnd.random()
        p.tube(pts, 0.008, 0.005, stem, ph)
        alternate_leaves(p, pts, leaf, rnd, ph, 8, 0.15, 0.08, 0.12, 0.72, droop=0.4, up=0.25)
        for k in range(9):
            t = 0.6 + 0.38 * k / 8
            c, dd = along(pts, t)
            side = dd.cross(Vector((0, 0, 1))).normalized()
            p.card(c + side * 0.025, side, (dd + side * 0.4).normalized(), 0.04, 0.04, rect_of("fl_henbane"), ph, 1.1)
    return p, H


def m_artemisia(rnd):
    # Полынь горькая ~0.8 м: плотный серебристо-серый куст из многих облиственных стеблей,
    # листья дважды-перисторассечённые, вверху — рыхлые метёлки из коротких веточек с поникшими
    # корзинками. Метёлки собраны из веточек с мелкими карточками в разные стороны: крупные
    # скрещённые карточки выглядели плоскими полупрозрачными «призраками».
    H = 0.8
    p = Plant(H)
    leaf, stem = rect_of("wormwood"), stem_rect("wormwood")
    pan = rect_of("sp_wormwood")
    rosette(p, leaf, rnd, rnd.random(), 12, 0.15, 0.13, up=0.4, droop=0.5, r0=0.03)
    for i in range(rnd.randint(16, 20)):
        h = rnd.uniform(0.45, 0.78)
        pts, d = stem_path((rnd.uniform(-0.09, 0.09), rnd.uniform(-0.09, 0.09), 0), h, rnd.uniform(0.08, 0.3), 0.1, rnd)
        ph = rnd.random()
        p.tube(pts, 0.006, 0.003, stem, ph)
        alternate_leaves(p, pts, leaf, rnd, ph, 15, 0.12, 0.11, 0.04, 0.93, droop=0.45, up=0.3, shrink=0.7)
        # Метёлка: веточки по верхней трети стебля, на каждой 2–3 пучка корзинок.
        for k in range(7):
            t = 0.64 + 0.36 * k / 6
            c, dd = along(pts, t)
            a = rnd.uniform(0, math.tau)
            L = 0.1 * (1.15 - 0.6 * (t - 0.64) / 0.36)
            tip = c + horiz(a, 0.9) * L
            p.tube([c, (c + tip) * 0.5 + Vector((0, 0, 0.01)), tip], 0.0022, 0.0012, stem, ph, sides=3)
            for q in range(3):
                u = 0.35 + 0.32 * q
                bc = c + (tip - c) * u
                b2 = rnd.uniform(0, math.tau)
                p.card(bc + Vector((0, 0, -0.012)), horiz(b2), Vector((rnd.uniform(-0.3, 0.3), rnd.uniform(-0.3, 0.3), 1.0)), 0.065, 0.085, pan, ph, 0.95)
    return p, H


def m_achillea(rnd):
    # Тысячелистник ~0.5 м: прикорневые перистые листья, прямые стебли с мелкими листьями,
    # наверху плоский щиток из белых корзинок.
    H = 0.5
    p = Plant(H)
    leaf, stem = rect_of("yarrow"), stem_rect("yarrow")
    rosette(p, leaf, rnd, rnd.random(), 14, 0.17, 0.04, up=0.45, droop=0.4)
    for i in range(rnd.randint(4, 7)):
        h = rnd.uniform(0.36, 0.48)
        pts, d = stem_path((rnd.uniform(-0.04, 0.04), rnd.uniform(-0.04, 0.04), 0), h, rnd.uniform(0.02, 0.08), 0.04, rnd)
        ph = rnd.random()
        p.tube(pts, 0.0035, 0.0025, stem, ph)
        alternate_leaves(p, pts, leaf, rnd, ph, 8, 0.08, 0.022, 0.08, 0.78, droop=0.25, up=0.5)
        # Щиток: центральный и два боковых, чуть ниже и наклонены наружу — сбоку виден куполок.
        top = pts[-1]
        p.flower_up(top + Vector((0, 0, 0.006)), rnd.uniform(0.07, 0.09), rect_of("fl_yarrow"), ph, tilt=1.35, rnd=rnd)
        for q in range(3):
            a = rnd.uniform(0, math.tau)
            c = top + horiz(a) * 0.025 + Vector((0, 0, -0.006))
            p.tube([top - Vector((0, 0, 0.03)), c], 0.0015, 0.001, stem, ph, sides=3)
            p.flower_up(c, rnd.uniform(0.045, 0.055), rect_of("fl_yarrow"), ph, tilt=0.95, rnd=rnd)
    return p, H


def m_plantago(rnd):
    # Подорожник большой: розетка широких черешковых листьев у самой земли, тонкие цветоносы с колосками.
    H = 0.3
    p = Plant(H)
    leaf = rect_of("plantain")
    # Листья приподняты дугой (30–45°) и поникают кончиком: плоская «тарелка» из листьев
    # издали читалась как кувшинка на земле.
    rosette(p, leaf, rnd, rnd.random(), 7, 0.19, 0.12, up=0.75, droop=0.55, r0=0.015)
    rosette(p, leaf, rnd, rnd.random(), 5, 0.14, 0.1, up=1.05, droop=0.45, r0=0.01)
    for i in range(rnd.randint(4, 7)):
        a = rnd.uniform(0, math.tau)
        lean = (math.cos(a) * 0.18, math.sin(a) * 0.18, 1.0)
        p.cross((0, 0, 0.01), rnd.uniform(0.24, 0.32), 0.055, rect_of("plantain_spike"), rnd.random(), rnd.uniform(0, 3), n=3, lean=lean)
    return p, H


def m_rosa(rnd):
    # Шиповник собачий ~1.5 м: дугами поникающие колючие побеги, непарноперистые листья,
    # бледно-розовые цветки и красные плоды-ягоды.
    H = 1.5
    p = Plant(H)
    leaf, stem = rect_of("rose_leaf"), stem_rect("rose_leaf")
    for i in range(rnd.randint(15, 19)):
        h = rnd.uniform(0.8, 1.45)
        pts, d = stem_path((rnd.uniform(-0.16, 0.16), rnd.uniform(-0.16, 0.16), 0), h, rnd.uniform(0.08, 0.22), 0.32, rnd, n=8)
        ph = rnd.random()
        p.tube(pts, 0.012, 0.004, stem, ph)
        for k in range(40):
            t = 0.12 + 0.88 * k / 39
            c, dd = along(pts, t)
            a = rnd.uniform(0, math.tau)
            p.leaf(c, horiz(a, 0.2), 0.17, 0.13, leaf, ph, droop=0.35, fold=0.1)
            if t > 0.35 and rnd.random() < 0.2:
                p.flower_up(c + horiz(a, 0.5) * 0.07, rnd.uniform(0.065, 0.08), rect_of("fl_rose"), ph, tilt=0.6, rnd=rnd)
            elif t > 0.3 and rnd.random() < 0.14:
                hip = c + horiz(a + 1.0, -0.3) * 0.06
                p.card(hip, horiz(a + 2.6), Vector((0, 0, 1)), 0.028, 0.038, rect_of("bud"), ph, 0.9)
    return p, H


def m_malva(rnd):
    # Мальва лесная ~0.8 м: восходящие стебли, длинночерешковые округлые лопастные листья,
    # в пазухах розово-лиловые цветки с тёмными полосками.
    H = 0.8
    p = Plant(H)
    leaf, stem = rect_of("mallow"), stem_rect("mallow")
    rosette(p, leaf, rnd, rnd.random(), 6, 0.12, 0.12, up=0.3)
    for i in range(rnd.randint(5, 8)):
        h = rnd.uniform(0.55, 0.78)
        pts, d = stem_path((rnd.uniform(-0.05, 0.05), rnd.uniform(-0.05, 0.05), 0), h, rnd.uniform(0.1, 0.25), 0.15, rnd)
        ph = rnd.random()
        p.tube(pts, 0.006, 0.0035, stem, ph)
        alternate_leaves(p, pts, leaf, rnd, ph, 8, 0.11, 0.11, 0.12, 0.9, droop=0.3, up=0.2, petiole=0.06, petiole_rect=stem)
        for k in range(4):
            c, dd = along(pts, 0.4 + 0.15 * k)
            a = rnd.uniform(0, math.tau)
            p.flower_up(c + horiz(a, 0.3) * 0.04, rnd.uniform(0.045, 0.055), rect_of("fl_mallow"), ph, tilt=0.5, rnd=rnd)
    return p, H


def m_papaver(rnd):
    # Мак-самосейка ~0.5 м: прикорневые перисторассечённые листья, тонкие щетинистые стебли,
    # одиночный алый цветок — четыре широких лепестка чашей вокруг коробочки; поникшие бутоны.
    H = 0.5
    p = Plant(H)
    leaf, stem = rect_of("henbane"), stem_rect("bud")
    rosette(p, leaf, rnd, rnd.random(), 9, 0.14, 0.05, up=0.35)
    for i in range(rnd.randint(5, 9)):
        h = rnd.uniform(0.35, 0.48)
        pts, d = stem_path((rnd.uniform(-0.04, 0.04), rnd.uniform(-0.04, 0.04), 0), h, rnd.uniform(0.04, 0.12), 0.08, rnd)
        ph = rnd.random()
        p.tube(pts, 0.0025, 0.002, stem, ph, sides=4)
        top = pts[-1]
        if rnd.random() < 0.75:
            a0 = rnd.uniform(0, math.tau)
            for k in range(4):
                a = a0 + k * math.pi / 2
                dirv = horiz(a, 1.1)
                p.leaf(top - Vector((0, 0, 0.004)), dirv, 0.045, 0.05, rect_of("poppy_petal"), ph, droop=-0.45, fold=-0.2)
            p.card(top + Vector((0, 0, 0.012)), horiz(a0), Vector((0, 0, 1)), 0.012, 0.016, rect_of("bud"), ph, 0.6)
        else:
            # Бутон висит вниз головой.
            bud = top + Vector((d.x * 0.02, d.y * 0.02, -0.02))
            p.card(bud, horiz(rnd.uniform(0, 6)), Vector((0, 0, -1)), 0.02, 0.026, rect_of("bud"), ph, 0.9)
    return p, H


def m_mentha(rnd):
    # Мята ~0.45 м: прямые четырёхгранные стебли, листья супротивные накрест, на верхушке
    # колос из мутовок лиловых цветков.
    H = 0.45
    p = Plant(H)
    leaf, stem = rect_of("mint"), stem_rect("mint")
    for i in range(rnd.randint(11, 16)):
        h = rnd.uniform(0.28, 0.42)
        pts, d = stem_path((rnd.uniform(-0.08, 0.08), rnd.uniform(-0.08, 0.08), 0), h, rnd.uniform(0.02, 0.12), 0.05, rnd)
        ph = rnd.random()
        p.tube(pts, 0.004, 0.003, stem, ph, sides=4)
        opposite_leaves(p, pts, leaf, rnd, ph, 7, 0.06, 0.03, 0.08, 0.8, droop=0.4, up=0.25, shrink=0.35)
        p.cross(pts[-1] - Vector((0, 0, 0.01)), rnd.uniform(0.07, 0.1), 0.035, rect_of("sp_mint"), ph, rnd.uniform(0, 3))
    return p, H


def m_rubia(rnd):
    # Марена красильная: цепкие раскидистые стебли ~0.5 м, листья мутовками по 4–6,
    # мелкие зеленовато-жёлтые цветки метёлкой.
    H = 0.5
    p = Plant(H)
    leaf, stem = rect_of("small"), stem_rect("small")
    for i in range(rnd.randint(10, 14)):
        h = rnd.uniform(0.3, 0.48)
        pts, d = stem_path((rnd.uniform(-0.08, 0.08), rnd.uniform(-0.08, 0.08), 0), h, rnd.uniform(0.5, 0.9), 0.3, rnd)
        ph = rnd.random()
        p.tube(pts, 0.003, 0.002, stem, ph, sides=4)
        for k in range(7):
            c, dd = along(pts, 0.1 + 0.125 * k)
            nwh = rnd.randint(4, 6)
            a0 = rnd.uniform(0, math.tau)
            for q in range(nwh):
                p.leaf(c, horiz(a0 + q * math.tau / nwh, 0.3), 0.045, 0.012, leaf, ph, droop=0.25, fold=0.1, na=2)
        p.cross(pts[-1], 0.08, 0.06, rect_of("sp_woad"), ph, rnd.uniform(0, 3))
    return p, H


def m_isatis(rnd):
    # Вайда красильная ~0.9 м: розетка продолговатых сизых листьев, ветвистый стебель со
    # стреловидными стеблеобъемлющими листьями, наверху рыхлая метёлка мелких жёлтых цветков.
    H = 0.95
    p = Plant(H)
    leaf, stem = rect_of("woad"), stem_rect("woad")
    rosette(p, leaf, rnd, rnd.random(), 12, 0.22, 0.05, up=0.35, droop=0.4)
    for i in range(rnd.randint(2, 4)):
        h = rnd.uniform(0.7, 0.9)
        pts, d = stem_path((rnd.uniform(-0.03, 0.03), rnd.uniform(-0.03, 0.03), 0), h, rnd.uniform(0.02, 0.06), 0.05, rnd)
        ph = rnd.random()
        p.tube(pts, 0.006, 0.003, stem, ph)
        alternate_leaves(p, pts, leaf, rnd, ph, 8, 0.1, 0.03, 0.08, 0.58, droop=0.2, up=0.7, shrink=0.4)
        for k in range(5):
            c, dd = along(pts, 0.62 + 0.08 * k)
            a = rnd.uniform(0, math.tau)
            p.cross(c, h * 0.3, 0.16, rect_of("sp_woad"), ph, a, lean=(math.cos(a) * 0.5, math.sin(a) * 0.5, 1.0))
    return p, H


def m_symphytum(rnd):
    # Окопник лекарственный ~0.8 м: крупные шершавые ланцетные листья, крылатый стебель,
    # поникшие завитки лиловых колокольчиков.
    H = 0.8
    p = Plant(H)
    leaf, stem = rect_of("comfrey"), stem_rect("comfrey")
    rosette(p, leaf, rnd, rnd.random(), 9, 0.3, 0.11, up=0.35, droop=0.6)
    for i in range(rnd.randint(3, 5)):
        h = rnd.uniform(0.55, 0.75)
        pts, d = stem_path((rnd.uniform(-0.05, 0.05), rnd.uniform(-0.05, 0.05), 0), h, rnd.uniform(0.05, 0.15), 0.1, rnd)
        ph = rnd.random()
        p.tube(pts, 0.008, 0.005, stem, ph)
        alternate_leaves(p, pts, leaf, rnd, ph, 5, 0.17, 0.06, 0.15, 0.75, droop=0.45, up=0.3, shrink=0.4)
        for k in range(5):
            c, dd = along(pts, 0.76 + 0.06 * k)
            a = rnd.uniform(0, math.tau)
            p.card(c + horiz(a, -0.4) * 0.03, horiz(a + 1.57), Vector((0, 0, 1)), 0.07, 0.07, rect_of("fl_comfrey"), ph, 1.05)
    return p, H


def m_inula(rnd):
    # Девясил высокий ~1.6 м: огромные прикорневые листья, мощный стебель со стеблеобъемлющими
    # листьями, крупные жёлтые корзинки на концах ветвей.
    H = 1.6
    p = Plant(H)
    leaf, stem = rect_of("inula"), stem_rect("inula")
    rosette(p, leaf, rnd, rnd.random(), 7, 0.5, 0.2, up=0.4, droop=0.55)
    for i in range(rnd.randint(2, 3)):
        h = rnd.uniform(1.2, 1.55)
        pts, d = stem_path((rnd.uniform(-0.05, 0.05), rnd.uniform(-0.05, 0.05), 0), h, rnd.uniform(0.02, 0.06), 0.04, rnd, n=8)
        ph = rnd.random()
        p.tube(pts, 0.014, 0.006, stem, ph, sides=6)
        alternate_leaves(p, pts, leaf, rnd, ph, 9, 0.28, 0.11, 0.08, 0.74, droop=0.4, up=0.3, shrink=0.6)
        for k in range(rnd.randint(4, 7)):
            c, dd = along(pts, 0.82 + 0.04 * k)
            a = rnd.uniform(0, math.tau)
            end = c + horiz(a, 1.6) * rnd.uniform(0.08, 0.18)
            p.tube([c, end], 0.004, 0.003, stem, ph, sides=4)
            p.flower_up(end, rnd.uniform(0.07, 0.09), rect_of("fl_inula"), ph, tilt=0.7, rnd=rnd)
    return p, H


SPECIES = {
    "salvia": m_salvia, "thymus": m_thymus, "hypericum": m_hypericum, "hyoscyamus": m_hyoscyamus,
    "artemisia": m_artemisia, "achillea": m_achillea, "plantago": m_plantago, "rosa": m_rosa,
    "malva": m_malva, "papaver": m_papaver, "mentha": m_mentha, "rubia": m_rubia,
    "isatis": m_isatis, "symphytum": m_symphytum, "inula": m_inula,
}
VARIANTS = 2


def build_models(out_dir, only=None):
    os.makedirs(out_dir, exist_ok=True)
    sc = bpy.data.scenes.get("mrpg_herbs") or bpy.data.scenes.new("mrpg_herbs")
    for ob in list(sc.objects):
        bpy.data.objects.remove(ob, do_unlink=True)
    report = {"fill": compute_fill(os.path.join(out_dir, "herb_atlas.png"))}
    for i, (name, fn) in enumerate(SPECIES.items()):
        if only and name not in only:
            continue
        for v in range(VARIANTS):
            rnd = random.Random(7000 + i * 101 + v * 13)
            nm = f"herb_{name}_{v}"
            # Старые объекты/сетки с этим именем мешают: Blender дал бы новой сетке суффикс .001.
            for ob in [o for o in bpy.data.objects if o.name == nm or o.name.startswith(nm + ".")]:
                bpy.data.objects.remove(ob, do_unlink=True)
            for me in [m for m in bpy.data.meshes if m.name == nm or m.name.startswith(nm + ".")]:
                bpy.data.meshes.remove(me)
            plant, h = fn(rnd)
            me = plant.to_mesh(f"herb_{name}_{v}")
            ob = bpy.data.objects.new(me.name, me)
            sc.collection.objects.link(ob)
            report[me.name] = {"tris": sum(len(f.vertices) - 2 for f in me.polygons), "h": h}
    path = os.path.join(out_dir, "herbs.glb")
    with bpy.context.temp_override(scene=sc, view_layer=sc.view_layers[0]):
        bpy.ops.export_scene.gltf(filepath=path, export_format="GLB", use_selection=False, export_materials="NONE",
                                  export_yup=True, export_animations=False, use_active_scene=True,
                                  export_vertex_color="ACTIVE", export_active_vertex_color_when_no_material=True)
    return path, report


def build_all(out_dir=OUT_DIR):
    atlas = build_atlas(out_dir)
    path, report = build_models(out_dir)
    return {"atlas": atlas, "glb": path, "models": report}


if __name__ == "__main__":
    import sys

    if len(sys.argv) >= 3 and sys.argv[1] == "atlas":
        print(build_atlas(sys.argv[2]))
    else:
        print(build_all(sys.argv[1] if len(sys.argv) > 1 else OUT_DIR))
