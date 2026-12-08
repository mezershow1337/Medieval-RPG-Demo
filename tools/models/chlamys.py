"""Хламида комита: полукруглый плащ, сколотый на правом плече фибулой, и придворная туника.

Так одеты сановники на мозаике Сан-Витале (Равенна, 547 г.) и на диптихах консулов начала
VI века: длинная белая хламида до икр, правая сторона открыта (рука свободна), левая рука и
бок под тканью; на прямой кромке спереди и сзади — таблион, нашитый прямоугольник пурпура
с золотым тканьём; у правого плеча — золотая арбалетовидная фибула. Под хламидой — туника
до колен с клавами и сегментами; у комита она красная, кермесом (дорогая краска, но не
пурпур, пурпур — знак августа).

Плащ строится в позе покоя игры (руки висят вдоль тела) как ткань, свисающая с тела:
по каждому углу вокруг тела радиус — наибольший радиус тела (без правой руки) от плеч до
этой высоты, плюс зазор и складки, расходящиеся к подолу. Ткань двухслойная (лицо и изнанка
по 5 мм с кромками), веса — как у юбки: сверху корпус, у левой руки — её кости, у подола —
бёдра. Цели формы (худой/полный) берутся с той вершины тела, что держит ткань на этой высоте.
"""

import os

import numpy as np

import bake
import geom
import glbwrite
from bake import fbm, smooth
from humanrig import B, BONES

# Что сделано в Blender на ПК владельца (tools/models/blender/chlamys_cloth.py): драпировка
# хламиды симуляцией ткани по телу и запечённые тени складок (AO) хламиды и туники.
DATA = os.path.join(os.path.dirname(os.path.abspath(__file__)), "data")


def load_drape():
    """Позиции лица плаща после симуляции ткани в Blender (ROWS×COLS×3, поза покоя) или None."""
    path = os.path.join(DATA, "chlamys_drape.npy")
    if not os.path.exists(path):
        return None
    d = np.load(path).astype(float)
    return d.reshape(ROWS, COLS, 3) if d.size == ROWS * COLS * 3 else None


# Облик комита (residents::komes_outfit): цели формы, что меняют тело. Ткань сидя считалась
# в Blender на теле с ними, и в игре они прибавляются к позиции привязки до скиннинга.
KOMES_SHAPE = {"aged": 0.55, "heavy": 0.25, "brow": 0.25, "square": 0.3}


def load_sit():
    """Хламида сидя в кресле (симуляция в Blender, chlamys_cloth.setup_sit) и поза игры, в
    которой она считалась (life_client::rule_seat): (ROWS×COLS×3, поза) или None."""
    import json

    path = os.path.join(DATA, "chlamys_sit_drape.npy")
    pose = os.path.join(DATA, "komes_sit_pose.json")
    if not (os.path.exists(path) and os.path.exists(pose)):
        return None
    d = np.load(path).astype(float)
    if d.size != ROWS * COLS * 3:
        return None
    return hang_front(smooth_crumples(d.reshape(ROWS, COLS, 3))), json.load(open(pose))


def hang_front(d, knee=0.62, keep=0.35):
    """Перёд, свисающий с колен: в симуляции он взят на ходу и ещё качается вперёд (кромка
    торчит из-за голеней). Ниже колен ведём его отвесно: наклон вперёд от точки на высоте
    колен оставляем на `keep`."""
    d = d.copy()
    for c in range(d.shape[1]):
        col = d[:, c]
        r0 = int(np.argmin(np.abs(col[:, 1] - knee)))
        if abs(col[r0, 1] - knee) > 0.06 or col[r0, 2] > -0.03:
            continue
        z0 = col[r0, 2]
        below = np.arange(r0 + 1, d.shape[0])
        fwd = np.minimum(col[below, 2] - z0, 0.0)
        d[below, c, 2] = col[below, 2] - fwd * (1.0 - keep)
    return d


def smooth_crumples(d, iters=8):
    """Разглаживает мелкие заломы симуляции (ткань без самостолкновений местами сминается
    в зубцы, особенно у свободной кромки): сглаживаем только там, где точка далеко от
    середины соседей, ворот (держит ткань) не трогаем."""
    d = d.copy()
    keep = np.zeros(d.shape[:2], bool)
    keep[:4] = True
    for _ in range(iters):
        q = np.pad(d, ((1, 1), (1, 1), (0, 0)), mode="edge")
        avg = (q[:-2, 1:-1] + q[2:, 1:-1] + q[1:-1, :-2] + q[1:-1, 2:]) / 4.0
        lap = avg - d
        w = smooth(0.003, 0.012, np.linalg.norm(lap, axis=-1)) * ~keep
        d += 0.6 * w[..., None] * lap
    return d


def quat_mat(q):
    x, y, z, w = q
    return np.array([
        [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
        [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
        [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
    ])


def pose_world(rig, pose):
    """Мировые матрицы костей для позы игры (RigPose: таз + локальные повороты), как
    rig::apply_poses: перенос — смещение покоя (у таза — pose.pelvis), поворот — локальный."""
    from humanrig import PARENT

    off = rig.rest_offsets()
    mats = []
    for i, n in enumerate(BONES):
        M = np.eye(4)
        M[:3, :3] = quat_mat(pose["rot"][i])
        M[:3, 3] = pose["pelvis"] if i == 0 else off[n]
        mats.append(M if PARENT[i] is None else mats[PARENT[i]] @ M)
    return mats


def sit_target(rig, face, tris, W, v_bind, shape_d, pose):
    """Морф «sit»: смещение позиций привязки, при котором скиннинг в позе сидя даёт ткань
    из симуляции. face — лицо сидя (ROWS·COLS×3), изнанка — внутрь по нормалям лица."""
    nf = 2 * (ROWS - 1) * (COLS - 1)
    n = glbwrite.vertex_normals(face, tris[:nf])
    v = np.r_[face, face - n * THICK]
    mats = pose_world(rig, pose)
    ib = rig.inverse_binds()
    M = np.zeros((len(v), 4, 4))
    for j in range(len(BONES)):
        if W[:, j].any():
            M += W[:, j, None, None] * (mats[j] @ ib[j])[None]
    vb = np.einsum("nij,nj->ni", np.linalg.inv(M), np.c_[v, np.ones(len(v))])[:, :3]
    return vb - v_bind - shape_d


def load_ao(name, size):
    """Запечённая в Blender карта затенения (AO) в развёртке детали, (size, size) 0..1, или None."""
    path = os.path.join(DATA, name)
    if not os.path.exists(path):
        return None
    from PIL import Image

    im = Image.open(path).convert("L").resize((size, size), Image.LANCZOS)
    return np.asarray(im, float) / 255.0


def apply_ao(tex, ao, strength=1.0, floor=0.4):
    """Затенение складок: темнее цвет, глубже рельеф во впадинах. floor — самая глубокая тень:
    AO запечено в позе покоя, а в движении ткань раскрывается, чёрных пятен быть не должно."""
    if ao is None:
        return tex
    a = 1.0 - strength * (1.0 - np.maximum(ao, floor))
    tex = dict(tex)
    tex["color"] = tex["color"] * a[..., None]
    if "height" in tex:
        tex["height"] = tex["height"] + 0.6 * (a[..., None] if tex["height"].ndim == 3 else a)
    return tex


# Ось, вокруг которой считаются углы (θ = 0 — вперёд, −Z; 90° — вправо, +X).
AXIS_Z = 0.0
TOP = 1.495
PIN_Y = 1.43
COLS = 160
ROWS = 84
CLEAR = 0.032
THICK = 0.005


def theta_of(x, z):
    """Угол вокруг тела в градусах, 0..360: 0 — перед, 90 — правый бок, 180 — спина."""
    return np.degrees(np.arctan2(x, -(z - AXIS_Z))) % 360.0


def half_open(y):
    """Полуширина разреза справа (град): у булавки кромки заходят одна на другую, ниже — расходятся."""
    return -9.0 + 59.0 * smooth(PIN_Y + 0.01, 1.2, y)


def hem_y(th):
    """Подол: до середины икр, как у сановников Сан-Витале; спереди чуть выше. Сидя перёд
    ложится на колени и свисает с них, а обувь на подножии видна из-под подола."""
    return 0.3 + 0.02 * np.cos(np.radians(th))


def top_y(th):
    """Верхний край: у шеи, спереди чуть ниже (ворот)."""
    return TOP - 0.035 * np.clip(np.cos(np.radians(th)), 0, 1) ** 2


def fold(th, y):
    """Складки: 0..1, у шеи мелкие и частые, к подолу крупные. th — градусы."""
    a = np.radians(th)
    s = smooth(PIN_Y, 0.5, y)
    f1 = 0.5 + 0.5 * np.sin(13.0 * a + 1.3 * np.sin(3.0 * a + 0.7) + 2.0 * s)
    f2 = 0.5 + 0.5 * np.sin(23.0 * a + 0.8 * np.sin(5.0 * a) - 1.5 * s)
    return np.clip(0.75 * f1 ** 1.6 + 0.25 * f2, 0, 1)


def fold_amp(y):
    return 0.006 + 0.04 * smooth(1.35, 0.35, y)


def tablion(th, y):
    """Маска таблиона (0..1) и его кайма: спереди у правой кромки и сзади напротив."""
    w = half_open(np.minimum(y, 1.15))
    # Углы — от −180 до 180: передний таблион заходит за середину груди (через 0°).
    th = (th + 180.0) % 360.0 - 180.0
    f0, f1 = 90.0 - w - 46.0, 90.0 - w - 5.0
    b0, b1 = 90.0 + w + 5.0, 90.0 + w + 46.0
    ys = smooth(0.84, 0.86, y) * smooth(1.2, 1.18, y)
    front = smooth(f0, f0 + 1.2, th) * smooth(f1, f1 - 1.2, th)
    back = smooth(b0, b0 + 1.2, th) * smooth(b1, b1 - 1.2, th)
    m = ys * np.maximum(front, back)
    # Кайма: 1,5 см золотом по краю.
    ys_in = smooth(0.855, 0.87, y) * smooth(1.185, 1.17, y)
    fi = smooth(f0 + 1.8, f0 + 2.6, th) * smooth(f1 - 1.8, f1 - 2.6, th)
    bi = smooth(b0 + 1.8, b0 + 2.6, th) * smooth(b1 - 1.8, b1 - 2.6, th)
    inner = ys_in * np.maximum(fi, bi)
    return m, np.clip(m - inner, 0, 1)


# ---------------------------------------------------------------------------------------------
# Шейдеры


def court_tunic_shader(wool, srgb, tex):
    def f(P, N, hit):
        x, y, z = P[..., 0], P[..., 1], P[..., 2]
        ax = np.abs(x)
        weave, fuzz = wool(P, seed=31, N=N, cloth="Fabric030", texel=2.4 / tex)
        base = srgb(0.5, 0.075, 0.07)
        col = base * (0.8 + 0.1 * fuzz + 0.2 * weave)[..., None]
        # Шёлковый отлив по нитке: чуть светлее там, где ткань смотрит вверх.
        col *= (0.95 + 0.1 * np.clip(N[..., 1], 0, 1))[..., None]
        gold = srgb(0.78, 0.6, 0.26)
        purple = srgb(0.24, 0.06, 0.12)
        front_back = smooth(0.3, 0.6, np.abs(N[..., 2]))
        clavi = smooth(0.017, 0.011, np.abs(ax - 0.08)) * smooth(1.47, 1.44, y) * front_back
        clavi_edge = smooth(0.019, 0.016, np.abs(ax - 0.08)) * smooth(1.47, 1.44, y) * front_back - clavi
        # Сегменты: квадратные нашивки на плечах спереди и у подола.
        seg = np.zeros_like(x)
        for cy, cx, h in ((1.3, 0.11, 0.05), (0.6, 0.12, 0.045)):
            seg = np.maximum(seg, smooth(h, h - 0.006, np.abs(ax - cx)) * smooth(h, h - 0.006, np.abs(y - cy)))
        cuff = smooth(0.016, 0.01, np.abs(y - 0.925)) * smooth(0.17, 0.2, ax)
        hem = smooth(0.016, 0.01, np.abs(y - 0.53))
        band = np.clip(clavi + seg + cuff + hem, 0, 1)
        # Тканый узор по золоту: пурпурные ромбы.
        ang = np.arctan2(x, z)
        diam = (np.abs(((ang * 40) % 2) - 1) + np.abs(((y * 140) % 2) - 1)) < 0.75
        bcol = np.where(diam[..., None], purple, gold * (0.85 + 0.3 * fuzz[..., None]))
        col = col * (1 - band[..., None]) + bcol * band[..., None]
        col = col * (1 - 0.8 * np.clip(clavi_edge, 0, 1)[..., None]) + purple * 0.8 * np.clip(clavi_edge, 0, 1)[..., None]
        grime = smooth(0.7, 0.48, y) * 0.15 + 0.06 * fbm(P, 6.0, 3, 7)
        col *= (1 - 0.3 * grime)[..., None]
        metal = 0.35 * band * (1 - diam)
        rough = 0.62 + 0.1 * fuzz - 0.2 * band
        height = 0.35 * weave + 0.4 * fuzz + 1.2 * band
        return {"color": col, "rough": rough, "metal": metal, "height": height * 0.6}

    return f


def chlamys_shader(wool, srgb, tex):
    def f(P, N, hit):
        x, y, z = P[..., 0], P[..., 1], P[..., 2]
        th = theta_of(x, z)
        thw = (th + 180.0) % 360.0 - 180.0
        weave, fuzz = wool(P, seed=37, N=N, cloth="Fabric030", texel=2.0 / tex)
        base = srgb(0.9, 0.88, 0.82)
        col = base * (0.82 + 0.08 * fuzz + 0.16 * weave)[..., None]
        # Во впадинах складок ткань темнее.
        fl = fold(th, y)
        low = smooth(1.42, 1.1, y)
        col *= (0.74 + 0.26 * fl * low + 0.26 * (1 - low))[..., None]
        m, edge = tablion(th, y)
        purple = srgb(0.26, 0.05, 0.13)
        gold = srgb(0.8, 0.62, 0.27)
        # Таблион: пурпур с золотой сеткой ромбов и розетками.
        lat = (np.abs(((thw * 0.4) % 2) - 1) + np.abs(((y * 45) % 2) - 1))
        lattice = smooth(0.12, 0.05, np.abs(lat - 1.0))
        rosette = smooth(0.35, 0.2, np.hypot(((thw * 0.4) % 2) - 1, ((y * 45) % 2) - 1))
        inner = np.clip(m - edge, 0, 1)
        gold_mask = np.clip(edge + inner * np.maximum(lattice, rosette * 0.9), 0, 1)
        tcol = purple * (0.85 + 0.3 * fuzz[..., None])
        tcol = tcol * (1 - gold_mask[..., None]) + gold * (0.85 + 0.3 * fuzz[..., None]) * gold_mask[..., None]
        col = col * (1 - m[..., None]) + tcol * m[..., None]
        # Подол чуть запылён.
        grime = smooth(0.5, 0.3, y) * 0.3 + 0.05 * fbm(P, 5.0, 3, 41)
        col *= (1 - 0.3 * grime)[..., None]
        metal = 0.4 * m * gold_mask
        rough = 0.78 + 0.08 * fuzz - 0.25 * m * gold_mask
        height = 0.4 * weave + 0.5 * fuzz + 0.8 * m + 0.6 * gold_mask * m
        return {"color": col, "rough": rough, "metal": metal, "height": height * 0.5}

    return f


def fibula_shader(P, N, hit):
    """Золото: литое, начищенное, в углублениях темнее."""
    n = fbm(P, 900.0, 3, 61)
    col = np.array([0.95, 0.72, 0.33]) ** 2.2 * (0.8 + 0.3 * n)[..., None]
    return {"color": col, "rough": 0.22 + 0.15 * n, "metal": np.ones_like(n), "height": n * 0.2}


# ---------------------------------------------------------------------------------------------
# Геометрия


def body_profile(bld):
    """Наибольший радиус тела вокруг оси по углу и высоте (сетка ROWS×360) и чья это вершина."""
    rest = bld.rest
    groups = {"body", "helper-skirt"}
    ids = np.array(sorted({i for f, g in zip(bld.base.faces, bld.base.fgroups) if g in groups for i in f}))
    p = rest[ids]
    # Без головы и без правой руки ниже плеча (она снаружи плаща).
    keep = (p[:, 1] < TOP + 0.01) & ~((p[:, 0] > 0.155) & (p[:, 1] < PIN_Y - 0.02))
    ids, p = ids[keep], p[keep]
    th = theta_of(p[:, 0], p[:, 2])
    r = np.hypot(p[:, 0], p[:, 2] - AXIS_Z)
    ybins = np.linspace(TOP, 0.12, 222)
    dy = ybins[0] - ybins[1]
    rad = np.zeros((len(ybins), 360))
    who = np.full((len(ybins), 360), -1)
    tb = np.floor(th).astype(int) % 360
    yb = np.clip(np.round((TOP - p[:, 1]) / dy).astype(int), 0, len(ybins) - 1)
    for k in range(len(p)):
        # Каждая вершина «заслоняет» несколько градусов вокруг себя (иначе дырки между вершинами).
        for d in (-2, -1, 0, 1, 2):
            t = (tb[k] + d) % 360
            if r[k] > rad[yb[k], t]:
                rad[yb[k], t] = r[k]
                who[yb[k], t] = ids[k]
    # Пустые клетки (между вершинами) берут соседей по кругу.
    for _ in range(4):
        empty = who < 0
        if not empty.any():
            break
        for d in (1, -1):
            nb = np.roll(who, d, 1)
            take = empty & (nb >= 0)
            who[take] = nb[take]
            rad[take] = np.maximum(rad[take], np.roll(rad, d, 1)[take])
            empty = who < 0
    # Сверху вниз: ткань висит с самого широкого места выше (накопленный максимум).
    def hang(rad, who):
        for i in range(1, len(ybins)):
            m = rad[i - 1] > rad[i]
            rad[i][m] = rad[i - 1][m]
            if who is not None:
                who[i][m] = who[i - 1][m]
    hang(rad, who)
    # Ткань не повторяет каждую неровность: расширяем профиль (максимум по ±7° и на 2,5 см вниз),
    # потом сильно сглаживаем — так поверхность гладкая и всё равно снаружи тела.
    dil = rad.copy()
    for d in range(1, 8):
        dil = np.maximum(dil, np.maximum(np.roll(rad, d, 1), np.roll(rad, -d, 1)))
    rad = dil.copy()
    for d in range(1, 5):
        rad[d:] = np.maximum(rad[d:], dil[:-d])
    for _ in range(24):
        sm = (np.roll(rad, 2, 1) + np.roll(rad, 1, 1) * 2 + rad * 2 + np.roll(rad, -1, 1) * 2 + np.roll(rad, -2, 1)) / 8
        sm2 = sm.copy()
        sm2[1:-1] = (sm[:-2] + 2 * sm[1:-1] + sm[2:]) / 4
        rad = sm2
    hang(rad, None)
    return ybins, rad, who


def sample(ybins, grid, y, th):
    """Билинейная выборка сетки (высота × градус)."""
    dy = ybins[0] - ybins[1]
    fy = np.clip((TOP - y) / dy, 0, len(ybins) - 1.001)
    i0 = np.floor(fy).astype(int)
    ty = fy - i0
    t = th % 360.0
    j0 = np.floor(t).astype(int) % 360
    j1 = (j0 + 1) % 360
    tx = t - np.floor(t)
    a = grid[i0, j0] * (1 - tx) + grid[i0, j1] * tx
    b = grid[i0 + 1, j0] * (1 - tx) + grid[i0 + 1, j1] * tx
    return a * (1 - ty) + b * ty


def pick(ybins, who, y, th):
    dy = ybins[0] - ybins[1]
    i = np.clip(np.round((TOP - y) / dy).astype(int), 0, len(ybins) - 1)
    return who[i, np.round(th).astype(int) % 360]


def surface(bld):
    """Сетка плаща: позиции лица (ROWS×COLS), углы, высоты и опорные вершины тела."""
    ybins, rad, who = body_profile(bld)
    u = np.linspace(0, 1, COLS)
    v = np.linspace(0, 1, ROWS)
    # Высоты: сперва по «среднему» углу, потом поправим по углу каждой колонки.
    V, U = np.meshgrid(v, u, indexing="ij")
    # Угол зависит от высоты (разрез расходится книзу): сначала грубо считаем высоту.
    th_mid = 90.0 + 180.0 * np.ones_like(U)
    y = top_y(th_mid) + (hem_y(th_mid) - top_y(th_mid)) * V ** 1.08
    for _ in range(3):
        w = half_open(y)
        th = (90.0 + w) + U * (360.0 - 2.0 * w)
        y = top_y(th) + (hem_y(th) - top_y(th)) * V ** 1.08
    # У шеи ткань лежит плотно, ниже плеч — с зазором.
    r = sample(ybins, rad, y, th) + CLEAR * (0.35 + 0.65 * smooth(TOP, 1.4, y))
    # Лёгкий расклёш к подолу и складки.
    r += 0.03 * smooth(1.0, 0.3, y) + fold_amp(y) * fold(th, y)
    # Левая кисть в покое чуть впереди бедра: над ней ткань с запасом, чтобы пальцы не торчали.
    a_l = np.radians(th)
    left_front = smooth(0.2, 0.9, -np.sin(a_l)) * smooth(-0.3, 0.3, np.cos(a_l))
    r += 0.03 * left_front * smooth(0.62, 0.78, y) * smooth(1.05, 0.88, y)
    # Перехлёст у булавки: передняя кромка ложится поверх задней.
    over = th - 360.0 - (90.0 + half_open(y))
    r += 0.008 * smooth(-6.0, 0.0, over)
    a = np.radians(th)
    P = np.stack([r * np.sin(a), y, AXIS_Z - r * np.cos(a)], -1)
    src = pick(ybins, who, y, th)
    return P, th, y, src


def keep_hand_room(drape, P, th, y):
    """В покое игры левая кисть чуть впереди, чем в позе симуляции: где выкройка давала ей
    запас, ткань после симуляции не должна лечь ближе к оси (иначе пальцы проткнут плащ)."""
    a = np.radians(th)
    # Кончики пальцев в покое — у бедра спереди-слева, на 2 см дальше, чем в симуляции.
    room = smooth(0.2, 0.9, -np.sin(a)) * smooth(-0.4, 0.2, np.cos(a)) * smooth(0.54, 0.7, y) * smooth(1.1, 0.92, y)

    def radial(Q):
        return np.hypot(Q[..., 0], Q[..., 2] - AXIS_Z)
    lack = np.maximum(radial(P) + 0.025 - radial(drape), 0.0) * room
    d = drape.copy()
    out = np.stack([d[..., 0], np.zeros_like(lack), d[..., 2] - AXIS_Z], -1)
    out /= np.maximum(np.linalg.norm(out, axis=-1, keepdims=True), 1e-9)
    return d + out * lack[..., None]


HAND_L = np.array([-0.185, 0.79, -0.019])  # середина левой кисти в позе покоя игры


def weights(P, th):
    """Веса: корпус сверху, таз и бёдра у подола; ткань у левой руки отчасти идёт за рукой.

    Целиком за рукой ткань не пускаем: согнутое предплечье утащило бы кусок плаща и
    у кисти вышел бы «рукав» со складкой. Доля руки плавно убывает от плеча к подолу."""
    n = len(P)
    y = P[:, 1]
    x = P[:, 0]
    side = 1 / (1 + np.exp(-x / 0.05))
    # Без руки: корпус сверху, таз и бёдра ниже (как у юбки).
    Wb = np.zeros((n, len(BONES)))
    hip = smooth(1.08, 0.82, y)
    # За ногами идёт только перёд плаща: сзади и с боков ткань висит от таза (иначе сидя
    # задние полы проворачиваются вместе с бёдрами сквозь сиденье). Выше колена — за бедром,
    # ниже — за голенью: сидя перёд ложится на бёдра и свисает с колен, закрывая голени.
    front = smooth(-0.1, 0.6, np.cos(np.radians(th)))
    legs = 0.85 * smooth(0.92, 0.55, y) * front
    shin = smooth(0.55, 0.42, y)
    Wb[:, B["torso"]] = 1 - hip
    Wb[:, B["pelvis"]] = hip * (1 - legs)
    for bone_t, bone_s, sd in (("thigh_r", "shin_r", side), ("thigh_l", "shin_l", 1 - side)):
        Wb[:, B[bone_t]] = hip * legs * sd * (1 - shin)
        Wb[:, B[bone_s]] = hip * legs * sd * shin
    # Рука: плечо — выше локтя (1,12), ниже — предплечье; переход мягкий.
    Wa = np.zeros((n, len(BONES)))
    fore = smooth(1.2, 1.0, y)
    Wa[:, B["upper_arm_l"]] = 1 - fore
    Wa[:, B["forearm_l"]] = fore
    near_arm = smooth(-0.1, -0.18, x) * smooth(1.42, 1.32, y)
    a = near_arm * (0.75 * smooth(0.55, 1.2, y)) * smooth(0.5, 0.95, y)
    W = (1 - a)[:, None] * Wb + a[:, None] * Wa
    # Над левой кистью ткань идёт за предплечьем: в покое игры рука висит чуть впереди,
    # чем в позе симуляции (предплечье согнуто на ~13°, пальцы на 10–13 см впереди), и иначе
    # кончики пальцев проходят сквозь плащ.
    hd = np.linalg.norm((P - HAND_L) * np.array([1.0, 0.7, 1.0]), axis=1)
    wh = smooth(0.26, 0.08, hd) * (1 - a)
    Wf = np.zeros_like(W)
    Wf[:, B["forearm_l"]] = 1.0
    W = (1 - wh)[:, None] * W + wh[:, None] * Wf
    W /= np.maximum(W.sum(1, keepdims=True), 1e-9)
    return W


def rest_to_bind_lbs(rig, P, W):
    """Обратный линейный скиннинг: из позы покоя игры в позу привязки (по вершине)."""
    rw = rig.rest_world()
    ib = rig.inverse_binds()
    M = np.zeros((len(P), 4, 4))
    for j in range(len(BONES)):
        if W[:, j].any():
            M += W[:, j, None, None] * (rw[j] @ ib[j])[None]
    Ph = np.c_[P, np.ones(len(P))]
    return np.einsum("nij,nj->ni", np.linalg.inv(M), Ph)[:, :3]


def cloth_mesh(P, rows, cols):
    """Двухслойная ткань из сетки лица: лицо, изнанка (внутрь на THICK) и кромки."""
    grid = P.reshape(rows, cols, 3)
    tris = geom.grid_tris(rows, cols, closed=False)
    flat = grid.reshape(-1, 3)
    n = glbwrite.vertex_normals(flat, tris)
    # Наружу ли смотрит лицо (от оси)?
    out = flat.copy()
    out[:, 1] = 0
    out[:, 2] -= AXIS_Z
    if (n * out).sum() < 0:
        tris = tris[:, ::-1]
        n = -n
    inner = flat - n * THICK
    nv = len(flat)
    uv = np.stack(np.meshgrid(np.linspace(0.005, 0.995, rows), np.linspace(0.005, 0.995, cols), indexing="ij"), -1).reshape(-1, 2)[:, ::-1]
    v = np.r_[flat, inner]
    t = [tris, tris[:, ::-1] + nv]
    uvs = np.r_[uv, uv]
    # Кромки: обходим край сетки по кругу и сшиваем лицо с изнанкой.
    ring = [(0, c) for c in range(cols)] + [(r, cols - 1) for r in range(1, rows)] + \
           [(rows - 1, c) for c in range(cols - 2, -1, -1)] + [(r, 0) for r in range(rows - 2, 0, -1)]
    ids = np.array([r * cols + c for r, c in ring])
    m = len(ids)
    a, b = ids, np.roll(ids, -1)
    strip = np.r_[np.c_[a, b, b + nv], np.c_[a, b + nv, a + nv]]
    # Кромка должна смотреть наружу от сетки: сверяем с направлением к центру сетки.
    sn = glbwrite.vertex_normals(v, strip)
    centre = flat.mean(0)
    if (sn[ids] * (flat[ids] - centre)).sum() < 0:
        strip = strip[:, ::-1]
    t.append(strip)
    return v, np.concatenate(t), uvs, nv


def fibula(pin, out_dir):
    """Арбалетовидная фибула (около 7,5 см): поперечина с тремя луковками, дужка, длинная ножка.
    pin — где она скалывает ткань, out_dir — наружу от плеча."""
    parts = []
    # Своя система: X — вдоль поперечины (вперёд-назад по плечу), Y — вниз по ножке, Z — наружу.
    bar = geom.lathe([(0.0055, 0.0), (0.0055, 0.046)], 12)
    v, t, uv = bar
    v = v - [0, 0.023, 0]
    v = v[:, [1, 0, 2]]  # ось лучевого тела — по X
    parts.append((v, t, uv))
    for xk in (-0.026, 0.026):
        parts.append(geom.lathe([(0.0, -0.011), (0.006, -0.008), (0.0075, -0.002), (0.004, 0.004), (0.0012, 0.009), (0.0, 0.011)], 12, center=(xk, 0, 0)))
        s = parts[-1]
        vv = s[0].copy() - [xk, 0, 0]
        vv = vv[:, [1, 0, 2]] + [xk, 0, 0]
        parts[-1] = (vv, s[1], s[2])
    knob = geom.lathe([(0.0, 0.0), (0.006, 0.003), (0.007, 0.008), (0.004, 0.013), (0.0012, 0.017), (0.0, 0.019)], 12, center=(0, 0.004, 0))
    parts.append((knob[0] * [1, -1, 1] + [0, 0.0, 0.0], knob[1][:, ::-1], knob[2]))
    # Дужка: дуга от поперечины к ножке.
    path = [np.array([0, 0.004 + 0.018 * s, 0.012 * np.sin(np.pi * s) + 0.004]) for s in np.linspace(0, 1, 9)]
    sec = [geom.ellipse(0.0045, 0.004, 10) for _ in path]
    parts.append(geom.sweep(sec, path=path, closed=True, cap=True))
    # Ножка: длинная пластина с гранями.
    parts.append(geom.box(0.011, 0.04, 0.005, c=(0, 0.044, 0.003)))
    parts.append(geom.box(0.014, 0.004, 0.006, c=(0, 0.065, 0.003)))
    v, t, uv = geom.merge(*parts)
    # В мир: Y вниз — вдоль −Y мира, Z — наружу от плеча, X — вперёд (−Z мира).
    zw = np.asarray(out_dir, float)
    zw /= np.linalg.norm(zw)
    yw = np.array([0, -1.0, 0])
    yw -= zw * (yw @ zw)
    yw /= np.linalg.norm(yw)
    xw = np.cross(yw, zw)
    R = np.stack([xw, yw, zw], 1)
    return (v @ R.T + pin, t, uv)


def build(bld, tex, wool, srgb, morph_names):
    """Придворная туника и хламида (вызывается из build_humans.build)."""
    P, th, y, src = surface(bld)
    rows, cols = ROWS, COLS
    # Узор (таблион) рисуем по исходной выкройке, чтобы складки ткани его не искажали.
    v_cut, tris, uv, nv = cloth_mesh(P.reshape(-1, 3), rows, cols)
    drape = load_drape()
    if drape is not None:
        print("  хламида: драпировка из Blender")
        P = keep_hand_room(drape, P, th, y)
    v, tris2, _, _ = cloth_mesh(P.reshape(-1, 3), rows, cols)
    tris = tris2
    th2 = np.r_[th.reshape(-1), th.reshape(-1)]
    W = weights(v, th2)
    rig = bld.rig
    v_bind = rest_to_bind_lbs(rig, v, W)
    src2 = np.r_[src.reshape(-1), src.reshape(-1)]
    # Где опорной вершины нет (редкие пустые клетки), берём ближайшую по сетке.
    if (src2 < 0).any():
        good = np.nonzero(src2 >= 0)[0]
        bad = np.nonzero(src2 < 0)[0]
        for i in bad:
            src2[i] = src2[good[np.argmin(((v[good] - v[i]) ** 2).sum(1))]]
    from build_humans import Part

    part = Part(src2, uv, tris, pos=v_bind, W=W)
    W_cut = weights(v_cut, th2)
    cut = Part(src2, uv, tris, pos=rest_to_bind_lbs(rig, v_cut, W_cut), W=W_cut)
    tex_c = apply_ao(bld.bake(cut, tex, chlamys_shader(wool, srgb, tex)), load_ao("chlamys_ao.png", tex))
    mat = bld.material("chlamys", tex_c, normal_strength=1.4 * tex / 1024, metallic=1.0)

    # Фибула — на правом плече у булавки, чуть снаружи ткани.
    i_pin = np.argmin(np.abs(y[:, 0] - (PIN_Y - 0.01)))
    k = np.argmin(np.abs(y[:, -1] - (PIN_Y - 0.03)))
    pin = (P[i_pin, 0] + P[k, -1]) / 2
    out_dir = np.array([pin[0], 0.35, pin[2] - AXIS_Z])
    pin = pin + out_dir / np.linalg.norm(out_dir) * 0.009
    fv, ft, fuv = fibula(pin, out_dir)
    fmat = bld.rigid_bake((fv, ft, fuv), 2048, fibula_shader, "chlamys_fibula", normal_strength=1.0 * 8)

    names = list(morph_names)
    # Сидя (комит в кресле) ткань лежит по симуляции из Blender: морф «sit», его вес игра
    # ставит по позе (rig::drive_sit_morph).
    sit = load_sit()
    sit_d = None
    if sit is not None:
        shape_d = sum(w * bld.morphs[nm][src2] for nm, w in KOMES_SHAPE.items() if nm in bld.morphs)
        # Веса — как их увидит игра: четыре старших кости на вершину (иначе там, где их
        # больше, скиннинг в игре разойдётся с симуляцией и ткань встанет зубцом).
        order = np.argsort(-W, axis=1)[:, :4]
        W4 = np.zeros_like(W)
        np.put_along_axis(W4, order, np.take_along_axis(W, order, axis=1), axis=1)
        W4 /= np.maximum(W4.sum(1, keepdims=True), 1e-9)
        sit_d = sit_target(rig, sit[0].reshape(-1, 3), tris, W4, v_bind, shape_d, sit[1])
        print(f"  хламида: морф sit до {np.linalg.norm(sit_d, axis=1).max():.2f} м")
    prims = []
    for pos, tri, uvs, Wv, srcv, m in ((v_bind, tris, uv, W, src2, mat),):
        n = glbwrite.vertex_normals(pos, tri)
        order = np.argsort(-Wv, axis=1)[:, :4]
        w4 = np.take_along_axis(Wv, order, axis=1)
        w4 /= np.maximum(w4.sum(1, keepdims=True), 1e-9)
        targets = []
        for nm in names:
            d = bld.morphs[nm][srcv]
            n1 = glbwrite.vertex_normals(pos + d, tri)
            targets.append({"POSITION": d, "NORMAL": n1 - n})
        if sit_d is not None:
            n1 = glbwrite.vertex_normals(pos + sit_d, tri)
            targets.append({"POSITION": sit_d, "NORMAL": n1 - n})
        prims.append({"v": pos, "n": n, "uv": uvs, "tris": tri, "material": m, "joints": order, "weights": w4,
                      "targets": targets, "target_names": names + (["sit"] if sit_d is not None else [])})
    # Фибула: целиком на корпусе, сдвигается вместе с тканью под ней.
    fb = bld.rest_to_bind(fv, "torso")
    near = src.reshape(-1)[np.argmin(((P.reshape(-1, 3) - pin) ** 2).sum(1))]
    prims.append({"v": fb, "n": glbwrite.vertex_normals(fb, ft), "uv": fuv, "tris": ft, "material": fmat,
                  "joints": np.tile([B["torso"], 0, 0, 0], (len(fb), 1)), "weights": np.tile([1.0, 0, 0, 0], (len(fb), 1)),
                  "targets": [{"POSITION": np.tile(bld.morphs[nm][max(near, 0)], (len(fb), 1)), "NORMAL": np.zeros_like(fb)} for nm in names]
                  + ([{"POSITION": np.zeros_like(fb), "NORMAL": np.zeros_like(fb)}] if sit_d is not None else []),
                  "target_names": names + (["sit"] if sit_d is not None else [])})
    bld.glb.mesh("chlamys", prims, skin=bld.skin)
    print(f"  хламида: {len(v)} вершин, фибула {len(fv)}")
