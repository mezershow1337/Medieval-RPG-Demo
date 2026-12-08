"""Собирает assets/models/fauna.glb: птицы и морские звери Херсонеса ~510 г.

Птицы — средиземноморская чайка (хохотунья), большой баклан, серая ворона, галка, сизый голубь,
деревенская ласточка, белоголовый сип и летучая мышь (нетопырь). Море — афалина, белобочка
и тюлень-монах. Всё своё и процедурное: тела — протяжки сечений, крылья и хвосты — по перу
(маховые и рулевые рисуются каждое отдельно, а щели между «пальцами» сипа и вороны вырезает
альфа-маска), текстуры запекаются кодом по 3D-точке поверхности (bake.py), как у людей.

У каждой птицы две модели на одном скелете: «.fly» — в полёте (крылья раскрыты, лапы поджаты)
и «.sit» — сидит (крылья сложены по бокам, лапы стоят на земле). Скелет птицы: тело, шея,
голова, хвост и по три кости в каждом крыле (плечо, локоть, кисть). Анимацию считает код
игры (src/fauna_rig.rs).

Запуск (нужны numpy и Pillow; Blender не нужен):
    python3 tools/models/build_fauna.py           # пишет assets/models/fauna.glb (текстуры 2048)
    python3 tools/models/build_fauna.py --fast    # текстуры 1024, для проверки
    python3 tools/models/build_fauna.py --png DIR # ещё и атласы в DIR (посмотреть глазами)
"""

import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import bake  # noqa: E402
import glbwrite  # noqa: E402
from bake import fbm, smooth, value_noise  # noqa: E402

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
FAST = "--fast" in sys.argv
TEX = 1024 if FAST else 2048
# Поля вокруг островов UV (тексели) растут с размером текстуры: в мип-уровнях дальних видов
# у шва остаётся та же заливка, что была у текстур 1024.
PAD = TEX // 1024
PNG_DIR = sys.argv[sys.argv.index("--png") + 1] if "--png" in sys.argv else None


def rgb(*c):
    return np.array(c, float)


def lerp(a, b, t):
    t = np.asarray(t, float)[..., None]
    return a * (1 - t) + b * t


# =============================================================================================
# Виды птиц
#
# Размеры — настоящие (длина клюв—хвост L и размах крыльев, м). Профиль тела — станции
# (z/L, полуширина/L, полувысота/L, центр по высоте/L) от кончика клюва к основанию хвоста;
# перёд — минус Z. Крыло — станции по размаху s (0 — плечо, 1 — кончик): (s, сдвиг передней
# кромки назад/L, хорда/L). Маховые: (число первостепенных, длина самого длинного/L,
# «пальцы» 0..1), второстепенные — число. Хвост: (число рулевых, длина/L, раскрытие,
# вильчатость). Цвета красит функция вида (paint_*).

BIRDS = {
    "gull": dict(
        L=0.60, span=1.42, sit_h=0.17,
        body=[(-0.50, 0.004, 0.005, 0.135), (-0.47, 0.009, 0.014, 0.137), (-0.42, 0.014, 0.024, 0.140), (-0.39, 0.032, 0.040, 0.146),
              (-0.34, 0.044, 0.048, 0.146), (-0.29, 0.040, 0.044, 0.135), (-0.24, 0.040, 0.046, 0.110), (-0.17, 0.068, 0.078, 0.060),
              (-0.08, 0.090, 0.090, 0.022), (0.03, 0.086, 0.080, 0.010), (0.13, 0.064, 0.058, 0.016), (0.21, 0.036, 0.030, 0.028),
              (0.27, 0.016, 0.010, 0.036)],
        beak=-0.42, hook=0.010, eye=(-0.370, 0.86, 0.30), eye_r=0.010, eye_col=(0.85, 0.75, 0.25),
        shoulder=(-0.13, 0.055), elbow=0.30, wrist=0.52,
        wing=[(0.0, 0.0, 0.30), (0.30, 0.01, 0.29), (0.52, 0.03, 0.25), (0.75, 0.09, 0.19), (1.0, 0.20, 0.06)],
        prim=(10, 0.38, 0.05), sec=14, tail=(12, 0.20, 0.55, 0.0), legs=(0.115, 0.0045, "web"),
        flap=3.1, glide=0.75),
    "cormorant": dict(
        L=0.86, span=1.42, sit_h=0.16,
        body=[(-0.50, 0.004, 0.005, 0.120), (-0.45, 0.008, 0.012, 0.122), (-0.39, 0.013, 0.020, 0.125), (-0.37, 0.026, 0.032, 0.128),
              (-0.32, 0.032, 0.036, 0.126), (-0.28, 0.024, 0.028, 0.110), (-0.20, 0.026, 0.030, 0.080), (-0.12, 0.052, 0.058, 0.040),
              (-0.03, 0.070, 0.066, 0.012), (0.08, 0.064, 0.058, 0.008), (0.17, 0.042, 0.036, 0.012), (0.23, 0.022, 0.016, 0.018),
              (0.27, 0.012, 0.008, 0.020)],
        beak=-0.385, hook=0.012, eye=(-0.355, 0.80, 0.34), eye_r=0.007, eye_col=(0.15, 0.55, 0.35),
        shoulder=(-0.07, 0.040), elbow=0.30, wrist=0.53,
        wing=[(0.0, 0.0, 0.25), (0.30, 0.01, 0.25), (0.53, 0.03, 0.23), (0.80, 0.08, 0.18), (1.0, 0.14, 0.09)],
        prim=(10, 0.28, 0.25), sec=14, tail=(14, 0.20, 0.45, 0.0), legs=(0.08, 0.006, "web"),
        flap=4.4, glide=0.15),
    "crow": dict(
        L=0.47, span=0.98, sit_h=0.15,
        body=[(-0.50, 0.005, 0.007, 0.132), (-0.46, 0.016, 0.026, 0.138), (-0.41, 0.028, 0.044, 0.146), (-0.38, 0.044, 0.054, 0.150),
              (-0.32, 0.054, 0.060, 0.148), (-0.26, 0.048, 0.054, 0.128), (-0.21, 0.052, 0.058, 0.100), (-0.14, 0.080, 0.090, 0.055),
              (-0.04, 0.096, 0.096, 0.020), (0.06, 0.088, 0.080, 0.012), (0.14, 0.062, 0.052, 0.020), (0.20, 0.034, 0.026, 0.034),
              (0.24, 0.018, 0.012, 0.040)],
        beak=-0.40, hook=0.004, eye=(-0.375, 0.82, 0.34), eye_r=0.011, eye_col=(0.04, 0.03, 0.03),
        shoulder=(-0.10, 0.060), elbow=0.30, wrist=0.53,
        wing=[(0.0, 0.0, 0.40), (0.30, 0.01, 0.40), (0.53, 0.03, 0.37), (0.80, 0.08, 0.30), (1.0, 0.17, 0.17)],
        prim=(10, 0.36, 0.55), sec=11, tail=(12, 0.34, 0.30, -0.03), legs=(0.12, 0.0045, "perch"),
        flap=4.0, glide=0.25),
    "jackdaw": dict(
        L=0.34, span=0.70, sit_h=0.115,
        body=[(-0.50, 0.005, 0.006, 0.140), (-0.46, 0.012, 0.018, 0.142), (-0.42, 0.024, 0.036, 0.148), (-0.38, 0.048, 0.060, 0.150),
              (-0.32, 0.060, 0.066, 0.148), (-0.26, 0.055, 0.060, 0.128), (-0.21, 0.058, 0.064, 0.100), (-0.14, 0.088, 0.096, 0.055),
              (-0.04, 0.104, 0.100, 0.020), (0.06, 0.094, 0.084, 0.012), (0.14, 0.066, 0.056, 0.020), (0.20, 0.036, 0.028, 0.034),
              (0.24, 0.018, 0.012, 0.040)],
        beak=-0.42, hook=0.002, eye=(-0.385, 0.84, 0.34), eye_r=0.014, eye_col=(0.86, 0.88, 0.90),
        shoulder=(-0.10, 0.065), elbow=0.30, wrist=0.53,
        wing=[(0.0, 0.0, 0.42), (0.30, 0.01, 0.42), (0.53, 0.03, 0.38), (0.80, 0.08, 0.30), (1.0, 0.17, 0.17)],
        prim=(10, 0.38, 0.45), sec=10, tail=(12, 0.34, 0.30, 0.0), legs=(0.10, 0.0035, "perch"),
        flap=5.2, glide=0.2),
    "pigeon": dict(
        L=0.32, span=0.66, sit_h=0.085,
        body=[(-0.50, 0.005, 0.006, 0.150), (-0.47, 0.010, 0.012, 0.152), (-0.44, 0.020, 0.026, 0.158), (-0.41, 0.044, 0.056, 0.164),
              (-0.35, 0.062, 0.070, 0.160), (-0.29, 0.056, 0.062, 0.140), (-0.23, 0.066, 0.076, 0.100), (-0.15, 0.110, 0.115, 0.045),
              (-0.04, 0.125, 0.115, 0.012), (0.06, 0.108, 0.094, 0.010), (0.14, 0.070, 0.058, 0.020), (0.20, 0.034, 0.024, 0.030),
              (0.23, 0.016, 0.010, 0.034)],
        beak=-0.445, hook=0.002, eye=(-0.405, 0.80, 0.40), eye_r=0.013, eye_col=(0.85, 0.40, 0.08),
        shoulder=(-0.11, 0.075), elbow=0.30, wrist=0.52,
        wing=[(0.0, 0.0, 0.42), (0.30, 0.01, 0.41), (0.52, 0.03, 0.36), (0.78, 0.10, 0.26), (1.0, 0.22, 0.09)],
        prim=(10, 0.46, 0.05), sec=10, tail=(12, 0.36, 0.40, 0.0), legs=(0.075, 0.0035, "perch"),
        flap=6.5, glide=0.2),
    "swallow": dict(
        L=0.19, span=0.33, sit_h=0.05,
        body=[(-0.50, 0.006, 0.006, 0.110), (-0.47, 0.016, 0.014, 0.112), (-0.44, 0.040, 0.040, 0.118), (-0.38, 0.070, 0.066, 0.122),
              (-0.31, 0.072, 0.066, 0.112), (-0.25, 0.080, 0.080, 0.090), (-0.16, 0.100, 0.100, 0.050), (-0.05, 0.104, 0.094, 0.020),
              (0.05, 0.086, 0.074, 0.016), (0.13, 0.054, 0.044, 0.024), (0.19, 0.026, 0.018, 0.030), (0.22, 0.012, 0.008, 0.032)],
        beak=-0.465, hook=0.0, eye=(-0.42, 0.82, 0.36), eye_r=0.018, eye_col=(0.03, 0.02, 0.02),
        shoulder=(-0.12, 0.060), elbow=0.22, wrist=0.40,
        wing=[(0.0, 0.0, 0.40), (0.22, 0.03, 0.36), (0.40, 0.07, 0.30), (0.70, 0.22, 0.18), (1.0, 0.48, 0.05)],
        prim=(9, 0.70, 0.0), sec=9, tail=(12, 0.30, 0.50, 0.38), legs=(0.03, 0.002, "perch"),
        flap=9.0, glide=0.45),
    "vulture": dict(
        L=1.02, span=2.60, sit_h=0.30,
        body=[(-0.50, 0.004, 0.006, 0.150), (-0.47, 0.008, 0.016, 0.150), (-0.44, 0.014, 0.026, 0.152), (-0.41, 0.030, 0.036, 0.155),
              (-0.36, 0.036, 0.040, 0.150), (-0.31, 0.024, 0.026, 0.130), (-0.24, 0.028, 0.030, 0.100), (-0.19, 0.070, 0.060, 0.080),
              (-0.12, 0.110, 0.100, 0.035), (-0.02, 0.125, 0.110, 0.010), (0.09, 0.110, 0.090, 0.010), (0.17, 0.070, 0.055, 0.020),
              (0.23, 0.034, 0.022, 0.030), (0.26, 0.016, 0.010, 0.034)],
        beak=-0.43, hook=0.010, eye=(-0.405, 0.84, 0.36), eye_r=0.008, eye_col=(0.45, 0.28, 0.10),
        shoulder=(-0.10, 0.060), elbow=0.30, wrist=0.56,
        wing=[(0.0, 0.0, 0.62), (0.30, 0.0, 0.62), (0.56, 0.01, 0.60), (0.82, 0.03, 0.55), (1.0, 0.06, 0.48)],
        prim=(10, 0.50, 1.0), sec=20, tail=(14, 0.28, 0.40, -0.02), legs=(0.17, 0.010, "perch"),
        flap=1.6, glide=0.97),
    "bat": dict(
        L=0.065, span=0.24, sit_h=0.02,
        body=[(-0.50, 0.020, 0.020, 0.10), (-0.44, 0.060, 0.070, 0.13), (-0.34, 0.100, 0.100, 0.13), (-0.26, 0.090, 0.090, 0.10),
              (-0.14, 0.140, 0.130, 0.05), (0.0, 0.150, 0.130, 0.02), (0.14, 0.120, 0.100, 0.02), (0.26, 0.060, 0.050, 0.03),
              (0.32, 0.020, 0.020, 0.03)],
        beak=-0.52, hook=0.0, eye=(-0.40, 0.70, 0.40), eye_r=0.030, eye_col=(0.02, 0.02, 0.02),
        shoulder=(-0.14, 0.060), elbow=0.30, wrist=0.52,
        wing=[(0.0, -0.06, 0.62), (0.30, 0.0, 0.70), (0.52, 0.05, 0.75), (0.78, 0.25, 0.70), (1.0, 0.55, 0.30)],
        prim=(0, 0.0, 0.0), sec=0, tail=(0, 0.0, 0.0, 0.0), legs=(0.03, 0.002, "perch"),
        flap=11.0, glide=0.0, membrane=True),
}

# Кости птицы: тело (корень), шея, голова, хвост, левое крыло (плечо, локоть, кисть), правое.
BIRD_BONES = ["body", "neck", "head", "tail", "sh_l", "el_l", "wr_l", "sh_r", "el_r", "wr_r"]
BIRD_PARENT = [None, 0, 1, 0, 0, 4, 5, 0, 7, 8]


# =============================================================================================
# Геометрия


def interp_stations(st, n):
    """Станции профиля → плотный профиль из n колец (сплайн Катмулла—Рома по z)."""
    st = np.asarray(st, float)
    t = np.linspace(0, len(st) - 1, n)
    out = []
    for x in t:
        i = min(int(x), len(st) - 2)
        f = x - i
        p0 = st[max(i - 1, 0)]
        p1 = st[i]
        p2 = st[i + 1]
        p3 = st[min(i + 2, len(st) - 1)]
        out.append(0.5 * ((2 * p1) + (-p0 + p2) * f + (2 * p0 - 5 * p1 + 4 * p2 - p3) * f * f + (-p0 + 3 * p1 - 3 * p2 + p3) * f ** 3))
    out = np.array(out)
    out[:, 1:3] = np.maximum(out[:, 1:3], 0.001)
    return out


def loft(prof, m, belly=0.0, flat_top=0.0):
    """Тело по профилю (z, w, h, yc): кольца эллипсов. Шов по брюху. UV: u — вокруг, v — вдоль.
    Возвращает v, tris, uv и параметры (доля длины t, угол a) каждой вершины."""
    n = len(prof)
    a = np.linspace(np.pi, 3 * np.pi, m + 1)  # от брюха через бок к спине и обратно
    v, uv, ta = [], [], []
    for i, (z, w, h, yc) in enumerate(prof):
        for j, ang in enumerate(a):
            c = np.cos(ang)
            s = np.sin(ang)
            hh = h * (1 + belly * max(-c, 0) - flat_top * max(c, 0) * 0.3)
            v.append((s * w, yc + c * hh, z))
            uv.append((j / m, i / (n - 1)))
            ta.append((i / (n - 1), ang))
    tris = []
    for i in range(n - 1):
        for j in range(m):
            p = i * (m + 1) + j
            q = p + m + 1
            tris += [(p, q, p + 1), (p + 1, q, q + 1)]
    return np.array(v), np.array(tris), np.array(uv), np.array(ta)


def sheet(xs, zs_lo, zs_hi, rows, y_of, flip=False):
    """Пластина над областью: по x — колонки xs, по z — от zs_lo до zs_hi в каждой колонке.
    y_of(x, z, k) — высота точки (k — доля по z). Возвращает v, tris, и (x,z) каждой вершины."""
    v, xz = [], []
    for i, x in enumerate(xs):
        for k in np.linspace(0, 1, rows):
            z = zs_lo[i] + (zs_hi[i] - zs_lo[i]) * k
            v.append((x, y_of(x, z, k), z))
            xz.append((x, z))
    cols = len(xs)
    tris = []
    for i in range(cols - 1):
        for k in range(rows - 1):
            p = i * rows + k
            q = p + rows
            tris += [(p, p + 1, q), (q, p + 1, q + 1)] if not flip else [(p, q, p + 1), (q, q + 1, p + 1)]
    return np.array(v, float), np.array(tris), np.array(xz, float)


def normals(v, tris):
    return glbwrite.vertex_normals(v, tris)


def tube(path, radius, m=8):
    """Трубка по ломаной path (K,3) с радиусами radius (K,)."""
    path = np.asarray(path, float)
    radius = np.broadcast_to(np.asarray(radius, float), (len(path),))
    v = []
    for i, p in enumerate(path):
        d = path[min(i + 1, len(path) - 1)] - path[max(i - 1, 0)]
        d /= max(np.linalg.norm(d), 1e-9)
        up = np.array([0, 0, 1.0]) if abs(d[2]) < 0.9 else np.array([1.0, 0, 0])
        a = np.cross(d, up)
        a /= np.linalg.norm(a)
        b = np.cross(d, a)
        for j in range(m):
            ang = 2 * np.pi * j / m
            v.append(p + radius[i] * (np.cos(ang) * a + np.sin(ang) * b))
    tris = []
    for i in range(len(path) - 1):
        for j in range(m):
            p0 = i * m + j
            p1 = i * m + (j + 1) % m
            tris += [(p0, p0 + m, p1), (p1, p0 + m, p1 + m)]
    # Торец на конце.
    c = len(v)
    v.append(path[-1])
    for j in range(m):
        tris.append(((len(path) - 1) * m + j, c, (len(path) - 1) * m + (j + 1) % m))
    return np.array(v), np.array(tris)


def ellipsoid(c, r, m=10, n=8):
    v = []
    for i in range(n + 1):
        th = np.pi * i / n
        for j in range(m):
            ph = 2 * np.pi * j / m
            v.append((c[0] + r[0] * np.sin(th) * np.cos(ph), c[1] + r[1] * np.cos(th), c[2] + r[2] * np.sin(th) * np.sin(ph)))
    tris = []
    for i in range(n):
        for j in range(m):
            p = i * m + j
            q = i * m + (j + 1) % m
            tris += [(p, q, p + m), (q, q + m, p + m)]
    return np.array(v), np.array(tris)


# =============================================================================================
# Скелет и веса


def weights_1d(x, knots, bones, blend):
    """Веса по одной координате: на отрезках между узлами knots[i]..knots[i+1] — кость bones[i],
    у узлов — плавный переход шириной blend. Возвращает (N, 4) суставов и весов."""
    x = np.asarray(x, float)
    n = len(bones)
    W = np.zeros((len(x), n))
    for i in range(n):
        lo = -np.inf if i == 0 else knots[i - 1]
        hi = np.inf if i == n - 1 else knots[i]
        a = np.ones_like(x) if i == 0 else smooth(lo - blend, lo + blend, x)
        b = np.ones_like(x) if i == n - 1 else 1 - smooth(hi - blend, hi + blend, x)
        W[:, i] = a * b
    W /= np.maximum(W.sum(1, keepdims=True), 1e-9)
    J = np.zeros((len(x), 4), int)
    WW = np.zeros((len(x), 4))
    order = np.argsort(-W, axis=1)[:, :4]
    for k in range(min(4, n)):
        J[:, k] = np.asarray(bones)[order[:, k]]
        WW[:, k] = W[np.arange(len(x)), order[:, k]]
    WW /= np.maximum(WW.sum(1, keepdims=True), 1e-9)
    return J, WW


def fixed(n, bone):
    J = np.zeros((n, 4), int)
    J[:, 0] = bone
    W = np.zeros((n, 4))
    W[:, 0] = 1
    return J, W


def add_skeleton(glb, prefix, names, parents, world):
    world = np.asarray(world, float)
    offsets = [world[i] - (world[parents[i]] if parents[i] is not None else 0) for i in range(len(names))]
    inv = []
    for p in world:
        M = np.eye(4)
        M[:3, 3] = -p
        inv.append(M)
    sk = glb.skeleton([f"{prefix}.{n}" for n in names], parents, offsets, inv)
    glb.j["skins"][sk]["name"] = prefix
    return sk


# =============================================================================================
# Перья: рисунок крыла и хвоста


def feather_field(px, pz, feathers):
    """Для точек (px, pz) — какое перо сверху (индекс или -1), доля длины вдоль пера (0 у
    основания), поперечная координата (-1..1) и «высота» для рельефа. feathers — список
    (x0, z0, dx, dz, length, width, tip): перо от (x0,z0) в направлении (dx,dz).
    Позже в списке — выше в стопке (перекрывает предыдущие)."""
    idx = np.full(px.shape, -1)
    along = np.zeros(px.shape)
    across = np.zeros(px.shape)
    for i, (x0, z0, dx, dz, ln, wd, tip) in enumerate(feathers):
        rx, rz = px - x0, pz - z0
        a = (rx * dx + rz * dz) / ln
        c = (rx * -dz + rz * dx) / (wd * 0.5)
        # Ширина пера: у основания уже, к концу сужается и закругляется (tip — острота).
        half = np.where(a < 0.85, 1.0, np.sqrt(np.clip(1 - ((a - 0.85) / 0.15) ** 2, 0, 1)) ** (1 + tip * 2))
        inside = (a >= -0.02) & (a <= 1.0) & (np.abs(c) <= half)
        idx = np.where(inside, i, idx)
        along = np.where(inside, a, along)
        across = np.where(inside, c / np.maximum(half, 1e-3), across)
    return idx, along, across


def wing_feathers(sp, B, x0, le, chord):
    """Маховые крыла в координатах крыла (x — наружу от плеча, z — назад). Возвращает список
    перьев, границу кроющих по хорде и вспомогательные функции."""
    n_p, plen, fingers = sp["prim"]
    n_s = sp["sec"]
    L = sp["L"]
    s_w = sp["wrist"]
    out = []
    # Второстепенные: от плеча до кисти, по хорде назад, концы — по задней кромке.
    for i in range(n_s):
        s = (i + 0.5) / n_s * s_w
        x = x0 + s * B
        z_le = le(s)
        c = chord(s)
        wd = s_w * B / n_s * 1.45
        out.append((x, z_le + c * 0.35, 0.03 * (s - s_w / 2), 1.0, c * 0.68, wd, 0.0))
    # Первостепенные: веером из кисти; внешние — длиннее и смотрят наружу.
    xw = x0 + s_w * B
    for i in range(n_p):
        k = i / max(n_p - 1, 1)
        a0, a1 = (20, 86) if fingers > 0.3 else (48, 88)
        ang = np.radians(a0 + (a1 - a0) * k ** 0.9)  # от «назад» к «наружу»
        dx, dz = np.sin(ang), np.cos(ang)
        base_x = xw + (1 - s_w) * B * 0.42 * k
        base_z = le(s_w + (1 - s_w) * 0.42 * k) + chord(s_w) * 0.28
        ln = plen * L * (0.55 + 0.45 * (1 - (1 - k) ** 2)) * (1.0 - 0.18 * fingers * (k > 0.92))
        wd = (0.05 * L if fingers > 0.3 else 0.075 * L) * (1.0 - 0.25 * k)
        out.append((base_x, base_z, dx, dz, ln, wd, 0.6 if fingers < 0.3 else 0.2))
    # Перья лягут стопкой: внешние первостепенные под внутренними — переворачиваем первостепенные.
    sec = out[:n_s]
    pri = out[n_s:]
    return sec + pri[::-1]


# =============================================================================================
# Раскраска видов: цвет (rgb), шероховатость по 3D-точке тела P (в долях L) и типу детали.


def noise(P, f, seed=0, o=3):
    return fbm(P, f, octaves=o, seed=seed)


def scales(u, v, seed=0):
    """Мелкие перья «черепицей»: ряды по v (кончики смотрят к +v), в ряду — по u, соседние ряды
    сдвинуты на полпера. Возвращает высоту (0 у основания, 1 у кончика), тень под кончиком и
    свой тон каждого пера (0..1)."""
    r = np.floor(v)
    cu = u + 0.5 * (r % 2)
    c = np.floor(cu)
    fu = cu - c
    fv = v - r
    jit = bake._hash3(r.astype(np.int64), c.astype(np.int64), np.zeros_like(r, dtype=np.int64), seed)
    tip = 0.78 + 0.22 * (1 - (2 * fu - 1) ** 2) + 0.08 * (jit - 0.5)
    inside = fv < tip
    k = np.where(inside, fv / tip, 0.0)
    h = np.where(inside, 0.25 + 0.75 * k ** 1.5, 0.15 + 0.1 * (fv - tip) / np.maximum(1 - tip, 1e-3))
    edge = np.where(inside, smooth(0.8, 1.0, k), 0.6)
    return h, edge, jit


def paint_gull(P, part, info):
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    white = rgb(0.93, 0.93, 0.91)
    grey = rgb(0.62, 0.66, 0.70)
    col = np.tile(white, (len(P), 1))
    if part == "body":
        up = info.get("up", np.zeros(len(P)))
        mantle = smooth(0.25, 0.55, up) * smooth(-0.24, -0.16, z) * (1 - smooth(0.14, 0.22, z))
        col = lerp(col, grey, mantle)
        # Клюв жёлтый с красным пятном на подклювье.
        beak = smooth(-0.415, -0.43, z)
        col = lerp(col, rgb(0.92, 0.78, 0.22), beak)
        spot = beak * smooth(0.015, 0.0, np.abs(z + 0.462)) * smooth(0.140, 0.128, y)
        col = lerp(col, rgb(0.78, 0.12, 0.06), spot)
    elif part in ("wing_top", "fold"):
        s, c = info["s"], info["c"]
        col = np.tile(grey, (len(P), 1))
        # Чёрные концы крыла с белыми «зеркальцами», белая задняя кромка.
        tip = smooth(0.70, 0.80, s) if part == "wing_top" else smooth(0.62, 0.72, s)
        col = lerp(col, rgb(0.08, 0.08, 0.09), tip)
        mirror = info.get("mirror", np.zeros(len(P)))
        col = lerp(col, white, mirror)
        col = lerp(col, white, smooth(0.80, 0.95, c) * (1 - tip) * 0.85)
    elif part == "wing_bot":
        s = info["s"]
        col = lerp(np.tile(rgb(0.88, 0.89, 0.90), (len(P), 1)), rgb(0.20, 0.20, 0.22), smooth(0.78, 0.9, s))
    elif part in ("tail_top", "tail_bot"):
        col = np.tile(white, (len(P), 1))
    elif part == "legs":
        col = np.tile(rgb(0.86, 0.72, 0.30), (len(P), 1))
    return col


def paint_cormorant(P, part, info):
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    black = rgb(0.035, 0.040, 0.040)
    bronze = rgb(0.16, 0.13, 0.08)
    col = np.tile(black, (len(P), 1))
    if part == "body":
        throat = smooth(0.035, 0.010, np.abs(z + 0.345)) * smooth(0.110, 0.122, -y + 0.235) * smooth(0.012, 0.03, np.abs(x) + 0.02)
        col = lerp(col, rgb(0.85, 0.82, 0.72), throat * 0.9)
        face = smooth(-0.355, -0.37, z) * (1 - smooth(-0.38, -0.39, z)) * smooth(0.12, 0.115, y)
        col = lerp(col, rgb(0.85, 0.62, 0.10), face * 0.8)
        col = lerp(col, rgb(0.30, 0.28, 0.24), smooth(-0.38, -0.39, z))
    elif part in ("wing_top", "fold"):
        # Кроющие крыла — бронзовые с чёрной каймой (чешуйчатый рисунок).
        edge = info.get("edge", np.zeros(len(P)))
        cov = 1 - smooth(0.45, 0.6, info["c"])
        col = lerp(np.tile(black, (len(P), 1)), bronze, cov * (1 - edge))
    elif part == "legs":
        col = np.tile(rgb(0.05, 0.05, 0.05), (len(P), 1))
    return col


def paint_crow(P, part, info, hooded=True):
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    black = rgb(0.030, 0.030, 0.034)
    grey = rgb(0.52, 0.52, 0.52) if hooded else rgb(0.50, 0.52, 0.55)
    col = np.tile(black, (len(P), 1))
    if part == "body":
        if hooded:
            # Серая ворона: голова, горло, крылья и хвост чёрные; остальное серое.
            g = smooth(-0.20, -0.14, z) * (1 - smooth(0.17, 0.22, z))
            bib = smooth(-0.16, -0.10, z) * smooth(0.05, 0.0, -y + 0.07)
            col = lerp(col, grey, np.clip(g - bib * 0.0, 0, 1))
        else:
            # Галка: серый затылок и щёки.
            nape = smooth(-0.37, -0.33, z) * (1 - smooth(-0.22, -0.18, z)) * smooth(0.11, 0.13, y + 0.03 * (np.abs(x) > 0.03))
            col = lerp(col, grey, nape)
            col = lerp(col, rgb(0.07, 0.07, 0.08), 1 - nape)
        col = lerp(col, rgb(0.03, 0.03, 0.03), smooth(-0.40, -0.41, z))
    elif part == "legs":
        col = np.tile(rgb(0.04, 0.04, 0.04), (len(P), 1))
    return col


def paint_pigeon(P, part, info):
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    blue = rgb(0.47, 0.50, 0.57)
    pale = rgb(0.62, 0.65, 0.70)
    col = np.tile(blue, (len(P), 1))
    if part == "body":
        head = smooth(-0.26, -0.30, z)
        col = lerp(col, rgb(0.36, 0.38, 0.45), head)
        # Переливчатая шея: зелень и пурпур.
        neck = smooth(-0.33, -0.27, z) * (1 - smooth(-0.18, -0.13, z))
        irid = 0.5 + 0.5 * np.sin(x * 60 + y * 40)
        col = lerp(col, lerp(rgb(0.22, 0.42, 0.30), rgb(0.42, 0.24, 0.42), irid), neck * 0.85)
        col = lerp(col, pale, smooth(0.0, 0.08, z) * smooth(0.3, 0.6, info.get("up", np.zeros(len(P)))) * 0.6)  # светлое надхвостье
        beak = smooth(-0.44, -0.45, z)
        col = lerp(col, rgb(0.20, 0.18, 0.18), beak)
        cere = smooth(0.012, 0.0, np.abs(z + 0.437)) * smooth(0.15, 0.16, y)
        col = lerp(col, rgb(0.92, 0.92, 0.90), cere)
    elif part in ("wing_top", "fold"):
        col = np.tile(pale, (len(P), 1))
        bars = info.get("bars", np.zeros(len(P)))
        col = lerp(col, rgb(0.06, 0.06, 0.07), bars)
        col = lerp(col, rgb(0.20, 0.21, 0.25), smooth(0.68, 0.80, info["s"]) * smooth(0.3, 0.5, info["c"]))
    elif part == "wing_bot":
        col = np.tile(rgb(0.80, 0.82, 0.84), (len(P), 1))
    elif part in ("tail_top", "tail_bot"):
        col = lerp(np.tile(blue, (len(P), 1)), rgb(0.08, 0.08, 0.09), smooth(0.75, 0.82, info["a"]))
    elif part == "legs":
        col = np.tile(rgb(0.80, 0.30, 0.30), (len(P), 1))
    return col


def paint_swallow(P, part, info):
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    steel = rgb(0.05, 0.08, 0.20)
    cream = rgb(0.92, 0.86, 0.76)
    col = np.tile(steel, (len(P), 1))
    if part == "body":
        under = smooth(0.05, -0.25, info.get("up", np.zeros(len(P)))) * smooth(-0.30, -0.25, z)
        col = lerp(col, cream, under)
        throat = smooth(-0.43, -0.40, z) * (1 - smooth(-0.30, -0.27, z)) * smooth(0.02, -0.02, y - 0.10)
        col = lerp(col, rgb(0.62, 0.20, 0.10), throat)
        col = lerp(col, rgb(0.02, 0.02, 0.02), smooth(-0.46, -0.47, z))
    elif part == "wing_bot":
        col = np.tile(rgb(0.30, 0.28, 0.28), (len(P), 1))
    elif part == "tail_bot":
        col = lerp(np.tile(rgb(0.12, 0.12, 0.14), (len(P), 1)), rgb(0.85, 0.82, 0.76), info.get("spot", np.zeros(len(P))))
    elif part == "legs":
        col = np.tile(rgb(0.10, 0.08, 0.08), (len(P), 1))
    return col


def paint_vulture(P, part, info):
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    sand = rgb(0.55, 0.42, 0.28)
    dark = rgb(0.13, 0.10, 0.08)
    col = np.tile(sand, (len(P), 1))
    if part == "body":
        n = noise(P, 30.0, 3)
        col = lerp(col, rgb(0.45, 0.33, 0.21), n)
        # Белый пушистый «воротник» и бледная голова на длинной шее.
        ruff = smooth(-0.27, -0.24, z) * (1 - smooth(-0.18, -0.15, z))
        col = lerp(col, rgb(0.90, 0.86, 0.78), ruff)
        head = smooth(-0.29, -0.33, z)
        col = lerp(col, rgb(0.80, 0.76, 0.70), head)
        col = lerp(col, rgb(0.35, 0.32, 0.28), smooth(-0.43, -0.44, z))
    elif part in ("wing_top", "fold"):
        cov = 1 - smooth(0.40, 0.55, info["c"])
        col = lerp(np.tile(dark, (len(P), 1)), sand, cov * (0.8 + 0.2 * noise(P, 20.0, 5)))
    elif part == "wing_bot":
        cov = 1 - smooth(0.30, 0.50, info["c"])
        col = lerp(np.tile(rgb(0.10, 0.08, 0.07), (len(P), 1)), rgb(0.42, 0.33, 0.24), cov)
    elif part in ("tail_top", "tail_bot"):
        col = np.tile(dark, (len(P), 1))
    elif part == "legs":
        col = np.tile(rgb(0.55, 0.52, 0.48), (len(P), 1))
    return col


def paint_bat(P, part, info):
    col = np.tile(rgb(0.24, 0.17, 0.12), (len(P), 1))
    if part in ("wing_top", "wing_bot", "fold"):
        col = np.tile(rgb(0.13, 0.10, 0.09), (len(P), 1))
    if part == "body":
        col = lerp(col, rgb(0.08, 0.06, 0.05), smooth(-0.30, -0.40, P[:, 2]))
    return col


PAINT = {"gull": paint_gull, "cormorant": paint_cormorant, "crow": lambda P, p, i: paint_crow(P, p, i, True),
         "jackdaw": lambda P, p, i: paint_crow(P, p, i, False), "pigeon": paint_pigeon, "swallow": paint_swallow,
         "vulture": paint_vulture, "bat": paint_bat}


# =============================================================================================
# Атлас: куда в текстуре ложится каждая деталь (u0, v0, u1, v1).

REGION = {
    "body": (0.0, 0.0, 0.46, 0.60),
    "wing_top": (0.46, 0.0, 1.0, 0.30),
    "wing_bot": (0.46, 0.30, 1.0, 0.60),
    "fold": (0.0, 0.60, 0.50, 0.84),
    "tail_top": (0.50, 0.60, 0.75, 1.0),
    "tail_bot": (0.75, 0.60, 1.0, 1.0),
    "legs": (0.0, 0.84, 0.25, 1.0),
}


def to_region(uv01, part):
    u0, v0, u1, v1 = REGION[part]
    pad = 0.006
    return np.c_[u0 + pad + uv01[:, 0] * (u1 - u0 - 2 * pad), v0 + pad + uv01[:, 1] * (v1 - v0 - 2 * pad)]


class Atlas:
    """Набор деталей вида: геометрия, UV в атласе и атрибуты для раскраски."""

    def __init__(self):
        self.parts = []  # (part, uv, tris, attrs dict name -> (N,k))

    def add(self, part, uv, tris, **attrs):
        self.parts.append((part, uv, tris, attrs))


# =============================================================================================
# Птица


def build_bird(key, sp):
    L = sp["L"]
    B = sp["span"] / 2
    prof = interp_stations([(z * L, w * L, h * L, y * L) for z, w, h, y in sp["body"]], 44)
    membrane = sp.get("membrane", False)
    bv, bt, buv, bta = loft(prof, 22, belly=0.15)
    # Крючок клюва: кончик опускается.
    tip = smooth(sp["beak"] * L, -0.5 * L, bv[:, 2])
    bv[:, 1] -= tip ** 2 * sp["hook"] * L * 3
    # Точки костей.
    z_sh, y_sh = sp["shoulder"][0] * L, sp["shoulder"][1] * L
    w_at = lambda z: np.interp(z, prof[:, 0], prof[:, 1])  # noqa: E731
    y_at = lambda z: np.interp(z, prof[:, 0], prof[:, 3])  # noqa: E731
    h_at = lambda z: np.interp(z, prof[:, 0], prof[:, 2])  # noqa: E731
    x0 = w_at(z_sh) * 0.72
    z_head = sp["eye"][0] * L + 0.06 * L
    z_neck = z_head + 0.10 * L
    z_tail = prof[-1, 0] - 0.04 * L
    world = np.zeros((10, 3))
    world[1] = (0, y_at(z_neck), z_neck)
    world[2] = (0, y_at(z_head), z_head)
    world[3] = (0, y_at(z_tail) + h_at(z_tail) * 0.3, z_tail)
    for side, base in ((-1, 4), (1, 7)):
        world[base] = (side * x0, y_sh, z_sh)
        world[base + 1] = (side * (x0 + sp["elbow"] * B), y_sh, z_sh + 0.01 * L)
        world[base + 2] = (side * (x0 + sp["wrist"] * B), y_sh, z_sh + 0.02 * L)

    # --- Крылья (в полёте) ---
    wing = np.array(sp["wing"], float)
    le = lambda s: z_sh - 0.06 * L * (1 - s) * 0 + np.interp(s, wing[:, 0], wing[:, 1]) * L - 0.03 * L  # noqa: E731
    chord = lambda s: np.interp(s, wing[:, 0], wing[:, 2]) * L  # noqa: E731
    feathers = [] if membrane else wing_feathers(sp, B, x0, le, chord)
    # Огибающая: передняя кромка — по профилю; задняя — по самым дальним точкам перьев.
    S = 26
    ss = np.linspace(0, 1, S) ** 0.9
    xs = x0 + ss * B
    lo = np.array([le(s) for s in ss])
    hi = np.array([le(s) + chord(s) for s in ss])
    tip_x = x0 + B
    if feathers:
        for (fx, fz, dx, dz, ln, wd, _) in feathers:
            for t in np.linspace(0, 1, 12):
                px, pz = fx + dx * ln * t, fz + dz * ln * t
                for off in (-0.5, 0.5):
                    qx, qz = px - dz * wd * off, pz + dx * wd * off
                    tip_x = max(tip_x, qx)
        xs = x0 + np.linspace(0, 1, S) ** 0.9 * (tip_x - x0 + 0.004)
        sx = (xs - x0) / B
        lo = np.array([le(min(s, 1.0)) for s in sx])
        hi = lo + np.array([chord(min(s, 1.0)) for s in sx])
        # Подтягиваем заднюю кромку огибающей к перьям.
        for (fx, fz, dx, dz, ln, wd, _) in feathers:
            for t in np.linspace(0, 1, 24):
                for off in (-0.55, 0, 0.55):
                    qx = fx + dx * ln * t - dz * wd * off
                    qz = fz + dz * ln * t + dx * wd * off
                    i = np.searchsorted(xs, qx)
                    for j in (i - 1, i):
                        if 0 <= j < S:
                            hi[j] = max(hi[j], qz + 0.004)
                            lo[j] = min(lo[j], qz - 0.004) if t > 0.5 else lo[j]
        # Сглаживаем огибающую.
        for _ in range(2):
            hi[1:-1] = np.maximum(hi[1:-1], 0.5 * (hi[:-2] + hi[2:]))
    else:
        lo = np.array([le(s) for s in ss])
        hi = lo + np.array([chord(s) for s in ss])
    camber = 0.05 if not membrane else 0.08

    def y_wing(x, z, k, top):
        s = np.clip((x - x0) / B, 0, 1.2)
        c_local = np.interp(x, xs, hi - lo)
        th = 0.010 * L * (1 - k) * (1 - 0.7 * s) + 0.0015
        return y_sh + camber * c_local * np.sin(np.pi * k) * (1 - 0.5 * s) + (th if top else -th) * 0.5 - 0.004 * L * s

    wing_parts = []
    for top in (True, False):
        v, t, xz = sheet(xs, lo, hi, 9, lambda x, z, k: y_wing(x, z, k, top), flip=not top)
        wing_parts.append((top, v, t, xz))

    # Рисунок крыла по (x, z): какое перо, его зона, альфа.
    def wing_info(xz):
        px, pz = xz[:, 0], xz[:, 1]
        s = np.clip((px - x0) / B, 0, 1.3)
        c = (pz - np.array([le(min(q, 1.0)) for q in s])) / np.maximum(np.array([chord(min(q, 1.0)) for q in s]), 1e-4)
        info = {"s": s, "c": c}
        if membrane:
            # Перепонка между пальцами: зубчатая задняя кромка.
            fingers = np.abs(np.sin(s * np.pi * 2.2 + 0.3))
            edge = c < 0.98 - 0.25 * (1 - fingers) * smooth(0.3, 0.6, s)
            info["alpha"] = edge.astype(float)
            info["height"] = 0.2 * smooth(0.02, 0.0, np.abs(np.sin(s * np.pi * 2.2 + 0.3)) * 0.05)
            info["feather"] = np.zeros(len(px))
            return info
        idx, along, across = feather_field(px, pz, feathers)
        n_sec = sp["sec"]
        cover_line = 0.40 - 0.06 * smooth(0.5, 1.0, s)  # граница кроющих
        in_cov = (c < cover_line) & (s <= 1.0)
        # Кроющие: ряды «черепицы» вдоль размаха, кончики смотрят назад.
        cov_h, cov_edge, cov_tone = scales(s * 30, np.clip(c / np.maximum(cover_line, 1e-3), 0, 1.05) * 4.2, 5)
        feather = idx >= 0
        alpha = in_cov | feather
        # У основания крыла всё непрозрачно (стык с телом).
        alpha |= (s < 0.05) & (c < 1.0)
        shaft = np.exp(-(across / 0.07) ** 2) * feather * (along < 0.97)
        barbs = 0.5 + 0.5 * np.sin((along * 90 + np.abs(across) * 8) * (1 + 0 * across))
        h = np.where(in_cov, cov_h, 0.15 + 0.7 * (1 - np.abs(across)) ** 0.5 * feather + 0.1 * shaft)
        # Тень у края пера и тёмная щель между перьями (виден край следующего).
        edge_dark = smooth(0.75, 1.0, np.abs(across)) * feather * (~in_cov)
        info.update(alpha=alpha.astype(float), height=h, shaft=shaft, barbs=barbs, edge=np.where(in_cov, cov_edge * 0.5, edge_dark), tone=np.where(in_cov, cov_tone, 0.5),
                    feather=feather & ~in_cov, along=along, prim=(idx >= n_sec) & feather & ~in_cov)
        # Видовые пометки: «зеркальца» чайки, полосы голубя.
        if key == "gull":
            info["mirror"] = (idx >= n_sec) & (along > 0.80) & (along < 0.93) & (idx >= len(feathers) - 2)
            info["mirror"] = info["mirror"].astype(float) * (1 - smooth(0.6, 0.9, np.abs(across)))
        if key == "pigeon":
            b1 = (np.abs(c - 0.52) < 0.05) & (s < 0.5)
            b2 = (np.abs(c - 0.30) < 0.04) & (s < 0.45)
            info["bars"] = (b1 | b2).astype(float)
        return info

    # --- Хвост ---
    n_t, tlen, spread, fork = sp["tail"]
    tail_feathers = []
    if n_t:
        tz = world[3][2] - 0.02 * L
        for i in range(n_t):
            k = (i + 0.5) / n_t * 2 - 1  # -1..1
            ang = k * spread * 0.5
            ln = tlen * L * (1 + fork * 3.2 * abs(k) ** 3 + (0.4 if key == "swallow" and abs(k) > 0.8 else 0))
            tail_feathers.append((k * 0.012 * L, tz, np.sin(ang), np.cos(ang), ln, tlen * L * 0.26, 0.1))
        # Средние перья — сверху стопки.
        tail_feathers.sort(key=lambda f: -abs(f[0]))
    if tail_feathers:
        tx_max = max(abs(f[0] + f[2] * f[4]) + f[5] for f in tail_feathers) + 0.01 * L
        tz0 = world[3][2] - 0.03 * L
        tz1 = max(f[1] + f[3] * f[4] for f in tail_feathers) + 0.01 * L
        txs = np.linspace(-tx_max, tx_max, 13)
        tlo = np.full(13, tz0)
        thi = np.full(13, tz1)
        tail_y = world[3][1]
        tail_parts = []
        for top in (True, False):
            v, t, xz = sheet(txs, tlo, thi, 12, lambda x, z, k: tail_y + (0.0025 if top else -0.0025) - 0.02 * (z - tz0) * 0 + 0.0, flip=not top)
            tail_parts.append((top, v, t, xz))

    def tail_info(xz):
        idx, along, across = feather_field(xz[:, 0], xz[:, 1], tail_feathers)
        feather = idx >= 0
        info = {"s": np.zeros(len(xz)), "c": np.ones(len(xz)), "a": along, "alpha": (feather | ((xz[:, 1] < tz0 + 0.03 * L) & (np.abs(xz[:, 0]) < 0.025 * L))).astype(float),
                "height": 0.2 + 0.6 * (1 - np.abs(across)) ** 0.5 * feather, "shaft": np.exp(-(across / 0.07) ** 2) * feather,
                "edge": smooth(0.75, 1.0, np.abs(across)) * feather, "feather": feather, "along": along}
        if key == "swallow":
            info["spot"] = (feather & (along > 0.55) & (along < 0.70) & (np.abs(across) < 0.6)).astype(float)
        return info

    # --- Сложенные крылья (сидит): пластины на боках, маховые лежат поверх хвоста ---
    fold_parts = []
    if not membrane:
        z0f = z_sh - 0.02 * L
        reach = {"gull": 0.16, "cormorant": 0.04, "crow": 0.06, "jackdaw": 0.05, "pigeon": 0.04, "swallow": 0.14, "vulture": 0.03}[key]
        z1f = prof[-1, 0] + reach * L + 0.02 * L
        for side in (-1, 1):
            n = 18
            zs = np.linspace(z0f, z1f, n)
            rows = 7
            v, xz = [], []
            for i, zz in enumerate(zs):
                z_ref = prof[-1, 0] - 0.07 * L
                if zz <= z_ref:
                    w, h, yc = w_at(zz), h_at(zz), y_at(zz)
                else:
                    # Концы крыльев за телом: лежат поверх хвоста, сходясь к середине.
                    k_out = (zz - z_ref) / (z1f - z_ref)
                    w = w_at(z_ref) * (1 - 0.75 * k_out)
                    h = h_at(z_ref) * (1 - 0.55 * k_out)
                    yc = y_at(z_ref) + h_at(z_ref) * 0.25 * k_out
                t_len = (zz - z0f) / (z1f - z0f)
                # Верх крыла — у спины, низ — на боку; к концу крыло сходится к хвосту.
                a_top = np.radians(30 + 40 * t_len)
                a_bot = np.radians(105 - 25 * t_len)
                for k in np.linspace(0, 1, rows):
                    a = a_top + (a_bot - a_top) * k
                    grow = 0.010 * L + 0.012 * L * np.sin(np.pi * min(t_len * 1.4, 1))
                    xx = side * (np.sin(a) * w + grow * np.sin(a))
                    yy = yc + np.cos(a) * h + grow * np.cos(a) * 0.6
                    v.append((xx, yy, zz))
                    xz.append((t_len, k))
            tris = []
            for i in range(n - 1):
                for k in range(rows - 1):
                    p = i * rows + k
                    q = p + rows
                    tri = [(p, q, p + 1), (p + 1, q, q + 1)]
                    if side < 0:
                        tri = [(a, c, b) for a, b, c in tri]
                    tris += tri
            fold_parts.append((np.array(v), np.array(tris), np.array(xz)))

    def fold_info(tk):
        t, k = tk[:, 0], tk[:, 1]
        # Зоны: спереди кроющие, дальше второстепенные, в конце — первостепенные «копьём».
        s = np.where(t > 0.55, 0.65 + 0.35 * (t - 0.55) / 0.45, t * 0.5)
        c = np.clip(t * 1.4, 0, 1)
        cov = t < 0.42
        ch, ce, ct = scales(k * 9, t / 0.42 * 5.0, 9)
        # Маховые лежат стопкой наискось: каждое следующее перо — ниже и длиннее.
        band = k * 5.0 + (t - 0.42) * 3.0
        frac = band - np.floor(band)
        fh = 0.3 + 0.6 * (1 - frac)
        tip_alpha = (t < 0.97 - 0.18 * np.abs(k - 0.35)) | (t < 0.7)
        info = {"s": s, "c": c, "alpha": tip_alpha.astype(float), "height": np.where(cov, ch, fh),
                "edge": np.where(cov, ce * 0.5, smooth(0.85, 1.0, frac) * 0.8), "tone": np.where(cov, ct, 0.5),
                "feather": np.ones(len(t), bool), "shaft": np.zeros(len(t)), "along": t}
        if key == "gull":
            info["mirror"] = ((t > 0.86) & (t < 0.93) & (k < 0.5)).astype(float)
        if key == "pigeon":
            info["bars"] = ((np.abs(t - 0.38) < 0.04) | (np.abs(t - 0.52) < 0.04)).astype(float) * (k < 0.7)
        return info

    # --- Лапы ---
    leg_len, leg_r, foot = sp["legs"]
    sit_h = sp["sit_h"]
    leg_parts = []
    z_leg = 0.02 * L
    for side in (-1, 1):
        hip = np.array([side * w_at(z_leg) * 0.45, y_at(z_leg) - h_at(z_leg) * 0.6, z_leg])
        ground = -sit_h
        knee = hip + np.array([0, -(hip[1] - ground) * 0.45, 0.01 * L])
        ankle = np.array([hip[0] * 1.05, ground + 0.008 * L + leg_r, z_leg - 0.005])
        pv, pt = tube([hip, knee, ankle], [leg_r * 1.6, leg_r, leg_r * 0.8], 6)
        leg_parts.append((pv, pt))
        toes = [(-0.5, 1.0), (0.0, 1.15), (0.5, 1.0), (np.pi, 0.5)]
        tl = max(leg_len * 0.45, 0.02 * L + 0.01)
        for ang, f in toes:
            d = np.array([np.sin(ang) * 0.8, 0, -np.cos(ang)])
            pts = [ankle, ankle + d * tl * f * 0.5 + np.array([0, -leg_r * 0.5, 0]), ankle + d * tl * f + np.array([0, -leg_r * 0.8, 0])]
            tv, tt = tube(pts, [leg_r * 0.8, leg_r * 0.6, leg_r * 0.35], 5)
            leg_parts.append((tv, tt))
        if foot == "web":
            a = ankle + np.array([0, -leg_r * 0.7, 0])
            web = [a, a + np.array([np.sin(-0.5) * 0.8, 0, -np.cos(-0.5)]) * tl, a + np.array([0, 0, -1]) * tl * 1.15, a + np.array([np.sin(0.5) * 0.8, 0, -np.cos(0.5)]) * tl]
            wv = np.array(web)
            wt = np.array([(0, 2, 1), (0, 3, 2), (0, 1, 2), (0, 2, 3)])
            leg_parts.append((wv, wt))

    # Глаза.
    ez, ey, ex = sp["eye"]
    eyes = []
    for side in (-1, 1):
        zc = ez * L
        c = np.array([side * w_at(zc) * ex * 2.4, y_at(zc) + h_at(zc) * 0.25, zc])
        c[0] = side * (w_at(zc) * 0.88)
        r = sp["eye_r"] * L * 0.9 / max(L, 1e-6) * L
        eyes.append(ellipsoid(c, (r * 0.5, r, r)))

    return dict(L=L, world=world, body=(bv, bt, buv, bta), body_skin=lambda v: body_weights(v, z_head, z_neck, z_sh, z_tail, L),
                wing_parts=wing_parts, wing_info=wing_info, tail_parts=tail_parts if tail_feathers else [], tail_info=tail_info,
                fold_parts=fold_parts, fold_info=fold_info, leg_parts=leg_parts, eyes=eyes, x0=x0, B=B, sit_h=sit_h,
                xs=xs, lo=lo, hi=hi, elbow=sp["elbow"], wrist=sp["wrist"], membrane=membrane)


def body_weights(v, z_head, z_neck, z_sh, z_tail, L):
    """Тело: хвост сзади, шея и голова спереди (по z; перёд — минус)."""
    z = -v[:, 2]  # растёт к голове
    knots = [-(z_tail - 0.06 * L), -(z_neck + 0.03 * L), -(z_head + 0.015 * L)]
    return weights_1d(z, knots, [3, 0, 1, 2], 0.025 * L)


def wing_weights(x_abs, x0, B, elbow, wrist, base):
    s = (x_abs - x0) / B
    return weights_1d(s, [elbow, wrist], [base, base + 1, base + 2], 0.06)


# =============================================================================================
# Запекание атласа вида


def bake_bird(key, m):
    """Красит атлас вида. Возвращает (base RGBA, normal RGB) картинки и UV всех деталей."""
    paint = PAINT[key]
    L = m["L"]
    size = TEX
    base = np.zeros((size, size, 4))
    height = np.zeros((size, size))
    rough = np.full((size, size), 0.75)
    hit_all = np.zeros((size, size), bool)

    def splat(part, uv, tris, attrs):
        nonlocal base, height, hit_all
        keys = list(attrs.keys())
        arr = np.concatenate([np.asarray(attrs[k], float).reshape(len(uv), -1) for k in keys], axis=1)
        img, hit = bake.rasterize(uv, tris, arr, size)
        sl = {}
        off = 0
        for k in keys:
            w = np.asarray(attrs[k]).reshape(len(uv), -1).shape[1]
            sl[k] = img[hit][:, off:off + w]
            off += w
        return hit, sl

    # Тело: 3D-точка (в долях L) и параметры кольца.
    bv, bt, buv, bta = m["body"]
    uvb = to_region(buv, "body")
    hit, a = splat("body", uvb, bt, {"P": bv / L, "ta": bta})
    P = a["P"]
    up = np.cos(a["ta"][:, 1])
    col = paint(P, "body", {"up": up})
    # Мелкие перья тела — черепица рядами по поверхности (в UV тела), кончики к хвосту.
    u = (a["ta"][:, 1] - np.pi) / (2 * np.pi)
    t = a["ta"][:, 0]
    warp = 0.6 * (value_noise(P, 18.0, 3) - 0.5)
    h, edge, tone = scales(u * 34 + warp, t * 52 + warp, 1)
    h = h * 0.6 + 0.25 * value_noise(P, 140.0, 7)
    beak = P[:, 2] < BIRDS[key]["beak"] if key in BIRDS else np.zeros(len(P), bool)
    h = np.where(beak, 0.5 + 0.05 * value_noise(P, 200.0, 3), h)
    shade = 1.0 - 0.10 * edge + 0.06 * (tone - 0.5) + 0.05 * (value_noise(P, 60.0, 11) - 0.5)
    col = col * np.where(beak, 1.0, shade)[:, None]
    base[hit] = np.c_[np.clip(col, 0, 1), np.ones(len(col))]
    height[hit] = h
    rough[hit] = np.where(beak, 0.42, 0.78)
    hit_all |= hit

    def feather_paint(part, info, col):
        """Общий рисунок пера: стержень, бородки, тёмная кайма, светлая вершина."""
        if "feather" not in info:
            return col
        f = info["feather"].astype(float)
        shaft = info.get("shaft", np.zeros(len(col)))
        barbs = info.get("barbs", np.ones(len(col)) * 0.5)
        edge = info.get("edge", np.zeros(len(col)))
        col = col * (1 - 0.22 * edge[:, None]) * (1 + 0.06 * (info.get("tone", np.full(len(col), 0.5)) - 0.5))[:, None]
        col = col * (1 - 0.12 * (f * (barbs - 0.5)))[:, None]
        lum = col.mean(1, keepdims=True)
        col = col + np.where(lum < 0.3, 0.10, -0.10) * shaft[:, None]
        return col

    for top, v, tris, xz in m["wing_parts"]:
        part = "wing_top" if top else "wing_bot"
        if not top:
            pass
        # UV крыла — по (x, z) в рамке огибающей (обе стороны крыла и оба крыла — одна развёртка).
        span_u = (xz[:, 0] - m["xs"][0]) / (m["xs"][-1] - m["xs"][0])
        zmin, zmax = m["lo"].min(), m["hi"].max()
        chord_v = (xz[:, 1] - zmin) / (zmax - zmin)
        uv = to_region(np.c_[span_u, chord_v], part)
        if top:
            m["wing_uv_top"] = uv
        else:
            m["wing_uv_bot"] = uv
        hit, a = splat(part, uv, tris, {"xz": xz, "P": v / L})
        info = m["wing_info"](a["xz"])
        col = paint(a["P"], part, info)
        if part == "wing_bot" and key not in ("gull", "pigeon", "vulture", "swallow"):
            col = col * 0.85 + 0.02
        col = feather_paint(part, info, col)
        if part == "wing_bot":
            col = col * 1.05
        alpha = info["alpha"]
        base[hit] = np.c_[np.clip(col, 0, 1), alpha]
        height[hit] = info["height"]
        rough[hit] = 0.72
        hit_all |= hit

    if m["tail_parts"]:
        txs = np.concatenate([p[3][:, 0] for p in m["tail_parts"]])
        tzs = np.concatenate([p[3][:, 1] for p in m["tail_parts"]])
        for top, v, tris, xz in m["tail_parts"]:
            part = "tail_top" if top else "tail_bot"
            uv = to_region(np.c_[(xz[:, 0] - txs.min()) / np.ptp(txs), (xz[:, 1] - tzs.min()) / np.ptp(tzs)], part)
            if top:
                m["tail_uv_top"] = uv
            else:
                m["tail_uv_bot"] = uv
            hit, a = splat(part, uv, tris, {"xz": xz, "P": v / L})
            info = m["tail_info"](a["xz"])
            col = feather_paint(part, info, paint(a["P"], part, info))
            base[hit] = np.c_[np.clip(col, 0, 1), info["alpha"]]
            height[hit] = info["height"]
            hit_all |= hit

    for i, (v, tris, tk) in enumerate(m["fold_parts"]):
        uv = to_region(np.c_[tk[:, 0], tk[:, 1]], "fold")
        m.setdefault("fold_uv", []).append(uv)
        if i == 1:
            continue  # обе стороны — одна развёртка
        hit, a = splat("fold", uv, tris, {"tk": tk, "P": v / L})
        info = m["fold_info"](a["tk"])
        col = feather_paint("fold", info, paint(a["P"], "fold", info))
        base[hit] = np.c_[np.clip(col, 0, 1), info["alpha"]]
        height[hit] = info["height"]
        hit_all |= hit

    # Лапы — ровный цвет вида с чешуйками.
    u0, v0, u1, v1 = REGION["legs"]
    lc = paint(np.zeros((1, 3)), "legs", {})[0]
    yy, xx = np.mgrid[0:size, 0:size]
    reg = (xx >= u0 * size) & (xx < u1 * size) & ((size - 1 - yy) >= v0 * size) & ((size - 1 - yy) < v1 * size)
    n = value_noise(np.c_[xx[reg] / 20.0, yy[reg] / 20.0, np.zeros(reg.sum())], 1.0, 9)
    base[reg] = np.c_[np.clip(lc[None, :] * (0.85 + 0.25 * n[:, None]), 0, 1), np.ones(reg.sum())]
    height[reg] = 0.5 + 0.2 * np.sin(yy[reg] * 0.9)
    rough[reg] = 0.6
    hit_all |= reg
    m["legs_uv"] = np.array([(u0 + u1) / 2, (v0 + v1) / 2])

    rgb_img = bake.dilate(base[..., :3], hit_all, 6 * PAD)
    a_img = base[..., 3].copy()
    a_img[~hit_all] = 0.0
    nrm = bake.height_to_normal(bake.dilate(height[..., None], hit_all, 4 * PAD)[..., 0], 1.2 * TEX / 1024)
    return np.dstack([rgb_img, a_img]), nrm, rough


# =============================================================================================
# Морские звери


def sea_profile(stations, L, n=48):
    return interp_stations([(z * L, w * L, h * L, y * L) for z, w, h, y in stations], n)


DOLPHIN = [(-0.50, 0.010, 0.012, -0.02), (-0.47, 0.022, 0.020, -0.018), (-0.44, 0.030, 0.026, -0.015), (-0.41, 0.040, 0.040, 0.0),
           (-0.37, 0.060, 0.066, 0.012), (-0.30, 0.082, 0.088, 0.012), (-0.18, 0.100, 0.108, 0.010), (-0.05, 0.102, 0.110, 0.008),
           (0.08, 0.090, 0.096, 0.006), (0.20, 0.064, 0.070, 0.006), (0.30, 0.040, 0.050, 0.008), (0.38, 0.022, 0.034, 0.008),
           (0.44, 0.012, 0.020, 0.006), (0.48, 0.008, 0.010, 0.004)]
SEAL = [(-0.50, 0.020, 0.020, 0.04), (-0.46, 0.050, 0.044, 0.05), (-0.41, 0.068, 0.060, 0.06), (-0.35, 0.064, 0.058, 0.06),
        (-0.29, 0.080, 0.075, 0.06), (-0.20, 0.120, 0.105, 0.07), (-0.07, 0.150, 0.125, 0.075), (0.07, 0.150, 0.120, 0.07),
        (0.20, 0.120, 0.095, 0.06), (0.30, 0.080, 0.065, 0.05), (0.38, 0.045, 0.040, 0.04), (0.43, 0.025, 0.025, 0.035)]


def fin(bf, bb, tf, tb, thick, m=8, rows=7, sickle=0.25):
    """Плавник-трапеция: основание от bf (перед) до bb (зад), конец от tf до tb. Сечение —
    обтекаемая линза (толще у передней кромки), к концу тоньше; задняя кромка серпом."""
    bf, bb, tf, tb = (np.asarray(p, float) for p in (bf, bb, tf, tb))
    span_dir = (tf + tb) / 2 - (bf + bb) / 2
    chord_dir = bb - bf
    side = np.cross(chord_dir, span_dir)
    side /= max(np.linalg.norm(side), 1e-9)
    v = []
    for r in range(rows + 1):
        k = r / rows
        f = bf + (tf - bf) * k
        b = bb + (tb - bb) * k
        b = b + (f - b) * sickle * np.sin(np.pi * k) * 0.5
        for j in range(m):
            a = 2 * np.pi * j / m
            x = 0.5 - 0.5 * np.cos(a)  # 0 у передней кромки, 1 у задней
            prof = np.sin(a) * (1 - x) ** 0.6 * np.sqrt(max(x, 0.0)) * 1.6
            v.append(f + (b - f) * x + side * prof * thick * (1 - 0.75 * k))
    tris = []
    for r in range(rows):
        for j in range(m):
            p = r * m + j
            q = r * m + (j + 1) % m
            tris += [(p, q, p + m), (q, q + m, p + m)]
    c = len(v)
    v.append((tf + tb) / 2)
    for j in range(m):
        tris.append((rows * m + j, rows * m + (j + 1) % m, c))
    return np.array(v), np.array(tris)


def build_dolphin(common):
    L = 2.1 if common else 2.6
    prof = sea_profile(DOLPHIN, L)
    if common:
        prof[:, 1] *= 0.92
        prof[:, 2] *= 0.92
    v, t, uv, ta = loft(prof, 24, belly=0.05)
    parts = [("body", v, t, uv)]
    # Спинной плавник, грудные, хвостовые лопасти.
    zf = -0.02 * L
    yt = np.interp(zf, prof[:, 0], prof[:, 3]) + np.interp(zf, prof[:, 0], prof[:, 2])
    dv, dt = fin((0, yt - 0.01, zf - 0.09 * L), (0, yt - 0.01, zf + 0.07 * L), (0, yt + 0.12 * L, zf + 0.07 * L), (0, yt + 0.115 * L, zf + 0.10 * L), 0.022 * L, sickle=0.5)
    parts.append(("fin", dv, dt, None))
    for side in (-1, 1):
        zp = -0.27 * L
        yb = np.interp(zp, prof[:, 0], prof[:, 3]) - np.interp(zp, prof[:, 0], prof[:, 2]) * 0.4
        xb = side * np.interp(zp, prof[:, 0], prof[:, 1]) * 0.85
        pv, pt = fin((xb, yb, zp - 0.035 * L), (xb, yb, zp + 0.035 * L), (xb + side * 0.13 * L, yb - 0.06 * L, zp + 0.07 * L), (xb + side * 0.14 * L, yb - 0.065 * L, zp + 0.09 * L), 0.016 * L, sickle=0.3)
        parts.append(("pec", pv, pt, None))
        zt = 0.45 * L
        fv, ft = fin((0, 0.006 * L, zt - 0.045 * L), (0, 0.006 * L, zt + 0.03 * L), (side * 0.21 * L, 0.004 * L, zt + 0.07 * L), (side * 0.22 * L, 0.004 * L, zt + 0.10 * L), 0.016 * L, sickle=0.6)
        parts.append(("fluke", fv, ft, None))
    world = np.array([(0, 0, 0), (0, 0.01 * L, -0.25 * L), (0, 0.005 * L, 0.15 * L), (0, 0.005 * L, 0.30 * L), (0, 0.004 * L, 0.42 * L)])
    return L, prof, parts, world


def build_seal():
    L = 2.4
    prof = sea_profile(SEAL, L)
    v, t, uv, ta = loft(prof, 24, belly=-0.25, flat_top=0.0)
    parts = [("body", v, t, uv)]
    for side in (-1, 1):
        zp = -0.22 * L
        yb = np.interp(zp, prof[:, 0], prof[:, 3]) - np.interp(zp, prof[:, 0], prof[:, 2]) * 0.6
        xb = side * np.interp(zp, prof[:, 0], prof[:, 1]) * 0.85
        pv, pt = fin((xb, yb, zp - 0.035 * L), (xb, yb, zp + 0.035 * L), (xb + side * 0.09 * L, yb - 0.05 * L, zp + 0.04 * L), (xb + side * 0.10 * L, yb - 0.05 * L, zp + 0.08 * L), 0.02 * L, sickle=0.1)
        parts.append(("pec", pv, pt, None))
        zt = 0.42 * L
        hv, ht = fin((side * 0.012 * L, 0.035 * L, zt - 0.02 * L), (side * 0.012 * L, 0.035 * L, zt + 0.015 * L), (side * 0.07 * L, 0.03 * L, zt + 0.12 * L), (side * 0.11 * L, 0.03 * L, zt + 0.15 * L), 0.014 * L, sickle=-0.3)
        parts.append(("fluke", hv, ht, None))
    # Нос: ноздри и усы — рисуются текстурой.
    world = np.array([(0, 0.07 * L, 0.0), (0, 0.07 * L, -0.20 * L), (0, 0.065 * L, -0.33 * L), (0, 0.06 * L, -0.40 * L), (0, 0.06 * L, 0.20 * L), (0, 0.04 * L, 0.38 * L)])
    return L, prof, parts, world


DOLPHIN_BONES = ["root", "head", "tail1", "tail2", "fluke"]
DOLPHIN_PARENT = [None, 0, 0, 2, 3]
SEAL_BONES = ["root", "chest", "neck", "head", "hips", "flippers"]
SEAL_PARENT = [None, 0, 1, 2, 0, 4]


def sea_paint(kind, P, N):
    """P — точка в долях L (y вверх), N — нормаль. Контртень: тёмная спина, светлое брюхо."""
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    up = N[:, 1]
    if kind == "bottlenose":
        back = rgb(0.30, 0.33, 0.36)
        flank = rgb(0.55, 0.58, 0.60)
        belly = rgb(0.86, 0.86, 0.84)
        col = lerp(lerp(belly, flank, smooth(-0.6, -0.1, up)), back, smooth(0.1, 0.7, up))
        # Тёмный «плащ» на спине перед плавником.
        cape = smooth(0.3, 0.6, up) * smooth(-0.35, -0.2, z) * (1 - smooth(0.05, 0.2, z))
        col = lerp(col, rgb(0.22, 0.24, 0.27), cape * 0.6)
    elif kind == "common":
        back = rgb(0.12, 0.13, 0.15)
        belly = rgb(0.90, 0.90, 0.88)
        col = lerp(belly, back, smooth(0.0, 0.35, up))
        # «Песочные часы» на боку: жёлтый перед, серый зад.
        # Граница «часов» — волнистая: спереди жёлтое пятно клином, сзади серое; между ними
        # тёмная спина спускается мысом под плавником.
        wave = 0.10 * np.sin(z * 9.0 + 0.6) + 0.06 * (fbm(P, 4.0, 2, 3) - 0.5)
        sidek = smooth(0.48 + wave, 0.18 + wave, up) * smooth(-0.55, -0.2, up + 0.25)
        front = sidek * smooth(-0.38, -0.30, z) * (1 - smooth(-0.10, 0.0, z + 0.04 * np.sin(up * 6)))
        rear = sidek * smooth(-0.02, 0.06, z) * (1 - smooth(0.24, 0.32, z))
        col = lerp(col, rgb(0.76, 0.66, 0.42), 0.85 * front)
        col = lerp(col, rgb(0.50, 0.52, 0.55), 0.8 * rear)
        # Тёмная полоса от клюва к глазу.
        col = lerp(col, back, smooth(0.02, 0.0, np.abs(y - 0.0)) * smooth(-0.40, -0.44, z) * (1 - smooth(-0.30, -0.33, z)) * 0.7)
    else:  # seal
        back = rgb(0.17, 0.15, 0.13)
        belly = rgb(0.52, 0.48, 0.42)
        col = lerp(belly, back, smooth(-0.5, 0.1, up))
        patch = smooth(-0.4, -0.75, up) * smooth(-0.10, 0.0, z) * (1 - smooth(0.12, 0.20, z))
        col = lerp(col, rgb(0.82, 0.80, 0.74), patch * 0.85)
        col = col * (0.85 + 0.3 * fbm(P, 9.0, 4, 21)[:, None])
    col = col * (0.94 + 0.12 * fbm(P, 25.0, 3, 4)[:, None])
    # Шрамы-царапины у дельфинов (следы зубов сородичей) — тонкие светлые штрихи.
    if kind != "seal":
        scr = np.abs(np.sin(z * 260 + x * 40 + fbm(P, 6.0, 2, 8) * 20))
        col = lerp(col, col * 1.25 + 0.05, (scr > 0.995) * smooth(-0.2, 0.3, up) * (fbm(P, 3.0, 2, 13) > 0.62) * 0.4)
    return col


def sea_atlas(kind, L, parts):
    """UV: тело — своей развёрткой, плавники — по проекции на нижнюю полосу."""
    size = TEX
    base = np.zeros((size, size, 3))
    height = np.zeros((size, size))
    hit_all = np.zeros((size, size), bool)
    out = []
    fin_i = 0
    fins = [p for p in parts if p[0] != "body"]
    for name, v, t, uv in parts:
        if name == "body":
            uvr = np.c_[uv[:, 0] * 0.98 + 0.01, uv[:, 1] * 0.70 + 0.01]
        else:
            # Плавник — своя клетка в нижней полосе: проекция на его главную плоскость.
            c = v.mean(0)
            q = v - c
            _, _, vt = np.linalg.svd(q, full_matrices=False)
            pu, pv = q @ vt[0], q @ vt[1]
            pu = (pu - pu.min()) / max(np.ptp(pu), 1e-6)
            pv = (pv - pv.min()) / max(np.ptp(pv), 1e-6)
            cell = 1.0 / max(len(fins), 1)
            uvr = np.c_[0.01 + (fin_i + 0.04 + pu * 0.92) * cell * 0.98, 0.73 + pv * 0.25]
            fin_i += 1
        n = normals(v, t)
        img, hit = bake.rasterize(uvr, t, np.c_[v / L, n], size)
        P, N = img[hit][:, :3], img[hit][:, 3:]
        N /= np.maximum(np.linalg.norm(N, axis=1, keepdims=True), 1e-6)
        col = sea_paint(kind, P, N)
        if name != "body":
            col = col * 0.45 + sea_paint(kind, P, np.tile([[0.0, 1.0, 0.0]], (len(P), 1))) * 0.55
        base[hit] = col
        height[hit] = 0.5 + 0.25 * fbm(P, 40.0, 3, 2) + (0.25 * value_noise(P, 400.0, 5) if kind == "seal" else 0)
        hit_all |= hit
        out.append((name, v, t, uvr, n))
    base = bake.dilate(base, hit_all, 6 * PAD)
    nrm = bake.height_to_normal(bake.dilate(height[..., None], hit_all, 4 * PAD)[..., 0], (1.5 if kind == "seal" else 0.6) * TEX / 1024)
    return out, base, nrm


# =============================================================================================
# Сборка glb


def main():
    glb = glbwrite.Glb()
    eye_mats = {}
    previews = {}
    for key, sp in BIRDS.items():
        print("птица", key, flush=True)
        m = build_bird(key, sp)
        tex, nrm, rough = bake_bird(key, m)
        img = glbwrite.to_image(tex, "RGBA")
        if PNG_DIR:
            os.makedirs(PNG_DIR, exist_ok=True)
            img.save(os.path.join(PNG_DIR, f"{key}.png"))
            glbwrite.to_image(nrm).save(os.path.join(PNG_DIR, f"{key}_n.png"))
        mat = glb.material(f"fauna.{key}", base=img, normal=glbwrite.to_image(nrm), roughness=0.78, alpha_cutoff=0.5)
        ec = sp["eye_col"]
        if ec not in eye_mats:
            eye_mats[ec] = glb.material(f"fauna.eye{len(eye_mats)}", color=(*ec, 1.0), roughness=0.12)
        eye_mat = eye_mats[ec]
        sk = add_skeleton(glb, key, BIRD_BONES, BIRD_PARENT, m["world"])
        bv, bt, buv, _ = m["body"]
        J, W = m["body_skin"](bv)
        body = dict(v=bv, n=normals(bv, bt), uv=to_region(buv, "body"), tris=bt, material=mat, joints=J, weights=W)
        eyes = []
        for ev, et in m["eyes"]:
            eJ, eW = fixed(len(ev), 2)
            eyes.append(dict(v=ev, n=normals(ev, et), uv=np.zeros((len(ev), 2)) + 0.5, tris=et, material=eye_mat, joints=eJ, weights=eW))
        # Хвост.
        tails = []
        for (top, v, t, _), uv in zip(m["tail_parts"], (m.get("tail_uv_top"), m.get("tail_uv_bot"))):
            tJ, tW = fixed(len(v), 3)
            tails.append(dict(v=v, n=normals(v, t), uv=uv, tris=t, material=mat, joints=tJ, weights=tW))
        # В полёте: тело, глаза, хвост и два крыла.
        fly = [body] + eyes + tails
        for top, v, t, _ in m["wing_parts"]:
            uv = m["wing_uv_top"] if top else m["wing_uv_bot"]
            for side, sbase in ((-1, 4), (1, 7)):
                vv = v.copy()
                vv[:, 0] *= side
                tt = t if side > 0 else t[:, ::-1]
                wJ, wW = wing_weights(np.abs(vv[:, 0]), m["x0"], m["B"], m["elbow"], m["wrist"], sbase)
                fly.append(dict(v=vv, n=normals(vv, tt), uv=uv, tris=tt, material=mat, joints=wJ, weights=wW))
        glb.mesh(f"{key}.fly", fly, skin=sk)
        # Сидит: тело, глаза, хвост, сложенные крылья, лапы.
        sit = [body] + eyes + tails
        for (v, t, _), uv in zip(m["fold_parts"], m.get("fold_uv", [])):
            fJ, fW = fixed(len(v), 0)
            sit.append(dict(v=v, n=normals(v, t), uv=uv, tris=t, material=mat, joints=fJ, weights=fW))
        if m["membrane"]:
            # Летучая мышь висит вниз головой со сложенными крыльями — крылья в полёте, прижатые кодом.
            for top, v, t, _ in m["wing_parts"]:
                uv = m["wing_uv_top"] if top else m["wing_uv_bot"]
                for side, sbase in ((-1, 4), (1, 7)):
                    vv = v.copy()
                    vv[:, 0] *= side
                    tt = t if side > 0 else t[:, ::-1]
                    wJ, wW = wing_weights(np.abs(vv[:, 0]), m["x0"], m["B"], m["elbow"], m["wrist"], sbase)
                    sit.append(dict(v=vv, n=normals(vv, tt), uv=uv, tris=tt, material=mat, joints=wJ, weights=wW))
        for v, t in m["leg_parts"]:
            lJ, lW = fixed(len(v), 0)
            sit.append(dict(v=v, n=normals(v, t), uv=np.tile(m["legs_uv"], (len(v), 1)), tris=t, material=mat, joints=lJ, weights=lW))
        glb.mesh(f"{key}.sit", sit, skin=sk)
        previews[key] = m

    # --- Дельфины и тюлень ---
    for kind in ("bottlenose", "common", "seal"):
        print("море", kind, flush=True)
        if kind == "seal":
            L, prof, parts, world = build_seal()
            names, parents = SEAL_BONES, SEAL_PARENT
        else:
            L, prof, parts, world = build_dolphin(kind == "common")
            names, parents = DOLPHIN_BONES, DOLPHIN_PARENT
        out, base, nrm = sea_atlas(kind, L, parts)
        if PNG_DIR:
            glbwrite.to_image(base).save(os.path.join(PNG_DIR, f"{kind}.png"))
        mat = glb.material(f"fauna.{kind}", base=glbwrite.to_image(base), normal=glbwrite.to_image(nrm), roughness=0.38 if kind != "seal" else 0.55)
        sk = add_skeleton(glb, kind, names, parents, world)
        prims = []
        for name, v, t, uv, n in out:
            z = -v[:, 2]
            if kind == "seal":
                J, W = weights_1d(z, [-world[5][2] + 0.05 * L, -world[4][2] + 0.08 * L, -world[1][2] - 0.05 * L, -world[2][2] - 0.02 * L, -world[3][2] - 0.01 * L],
                                  [5, 4, 0, 1, 2, 3], 0.05 * L)
            else:
                J, W = weights_1d(z, [-world[4][2] + 0.03 * L, -world[3][2] + 0.04 * L, -world[2][2] + 0.05 * L, -world[1][2] - 0.05 * L], [4, 3, 2, 0, 1], 0.06 * L)
            if name == "fluke":
                J, W = fixed(len(v), 4 if kind != "seal" else 5)
            if name == "pec":
                J, W = fixed(len(v), 0 if kind != "seal" else 1)
            prims.append(dict(v=v, n=n, uv=uv, tris=t, material=mat, joints=J, weights=W))
        # Глаза.
        for side in (-1, 1):
            ze = (-0.40 if kind != "seal" else -0.44) * L
            ye = np.interp(ze, prof[:, 0], prof[:, 3]) + np.interp(ze, prof[:, 0], prof[:, 2]) * (0.05 if kind != "seal" else 0.35)
            xe = side * np.interp(ze, prof[:, 0], prof[:, 1]) * 0.92
            r = 0.007 * L if kind != "seal" else 0.009 * L
            ev, et = ellipsoid((xe, ye, ze), (r * 0.6, r, r * 1.2))
            if (0.04, 0.03, 0.03) not in eye_mats:
                eye_mats[(0.04, 0.03, 0.03)] = glb.material(f"fauna.eye{len(eye_mats)}", color=(0.04, 0.03, 0.03, 1.0), roughness=0.12)
            eJ, eW = fixed(len(ev), 1 if kind != "seal" else 3)
            prims.append(dict(v=ev, n=normals(ev, et), uv=np.zeros((len(ev), 2)) + 0.5, tris=et, material=eye_mats[(0.04, 0.03, 0.03)], joints=eJ, weights=eW))
        glb.mesh(kind, prims, skin=sk)

    out = os.path.join(ROOT, "assets", "models", "fauna.glb")
    glb.save(out)
    print("записано", out, os.path.getsize(out) // 1024, "КБ")


if __name__ == "__main__":
    main()
