"""Волосы, бороды, усы и брови людей: assets/models/hair.glb.

Каждый вид собирается из двух частей:

1. Основа — оболочка над кожей головы (как прежние волосы), но с одним слоем и своей
   текстурой 2048: на ней пряди идут по направлению роста волос (поле направлений вида),
   край причёски или бороды редеет по отдельным прядям, а не рваным шумом.
2. Ленты-пряди (hair cards) — узкие полоски, уложенные по тому же полю направлений, с
   текстурой общего атласа прядей (hair_atlas.py). Они дают объём, чёткий силуэт, чёлку,
   свисающие концы бороды и отдельные пряди на краях.

Поле направлений — «полюса» на голове: волосы расходятся от макушки, текут вниз по щекам,
в стороны от середины верхней губы. Ленты растут шагами вдоль поля, прижимаясь к голове
(«по коже») или свисая под своим весом («свободно»), и обрываются у линии стрижки.

Ленты плоских слоёв видны только вблизи (материал `*.l1`, ЛОД толпы), свисающие — всегда
(`*.drape`), основа — всегда. Цели формы (телосложение, черты лица) лента берёт с кожи под
собой, веса костей — тоже, поэтому волосы идут за лицом и шеей.
"""

import math
import os

import numpy as np
from scipy.spatial import cKDTree

import bake
import glbwrite
import hair_atlas
from bake import smooth, value_noise
from humanrig import B, BONES

C_HEAD = np.array([0.0, 1.655, -0.045])
DOWN = np.array([0.0, -1.0, 0.0])
MOUTH = np.array([0.0, 1.568, -0.158])
SHEET = 2048
NORMAL_SHEET = 1024


def unit(v):
    v = np.asarray(v, float)
    return v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-12)


def on_plane(d, n):
    return unit(d - np.sum(d * n, -1, keepdims=True) * n)


def name_seed(name):
    """Устойчивое число по имени (hash() строк в Python меняется от запуска к запуску)."""
    import zlib
    return zlib.crc32(name.encode()) % 1000


def hash01(i, j, seed):
    return bake._hash3(np.asarray(i, np.int64), np.asarray(j, np.int64), np.zeros_like(np.asarray(i, np.int64)), seed)


# =============================================================================================
# Опорная поверхность: подразделённая кожа головы, шеи и плеч в позе покоя игры.


class Head:
    def __init__(self, bld):
        b = bld.base
        R = bld.rest
        tris = []
        for f, g in zip(b.faces[bld.fine_face0:], b.fgroups[bld.fine_face0:]):
            if g != "body@1":
                continue
            for k in range(1, len(f) - 1):
                tris.append((f[0], f[k], f[k + 1]))
        tris = np.array(tris)
        c = R[tris].mean(1)
        tris = tris[(c[:, 1] > 1.12) & (np.abs(c[:, 0]) < 0.3)]
        ids, inv = np.unique(tris, return_inverse=True)
        self.ids = ids
        self.tris = inv.reshape(-1, 3)
        self.P = R[ids]
        self.N = glbwrite.vertex_normals(self.P, self.tris)
        self.W = bld.rig.W[ids]
        self.morph = {k: v[ids] for k, v in bld.morphs.items()}
        bary = np.array([(1 / 3, 1 / 3, 1 / 3), (0.6, 0.2, 0.2), (0.2, 0.6, 0.2), (0.2, 0.2, 0.6), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)])
        # Точки поверхности: вершины и точки внутри треугольников (для точных расстояний).
        st = np.repeat(self.tris, len(bary), axis=0)
        sb = np.tile(bary, (len(self.tris), 1))
        self.sv, self.sb = st, sb
        self.SP = np.einsum("nk,nkj->nj", sb, self.P[st])
        self.SN = unit(np.einsum("nk,nkj->nj", sb, self.N[st]))
        self.tree = cKDTree(self.SP)
        self.rig = bld.rig
        self.mats = np.array([w @ ib for w, ib in zip(bld.rig.rest_world(), bld.rig.inverse_binds())])

    def outer(self, P, N, out=0.008, gap=0.0055):
        """Истина для точек наружной кожи: точка в out над кожей не ближе gap к другой коже."""
        d, _ = self.tree.query(P + N * out)
        return d > gap

    def query(self, Q, k=6):
        Q = np.atleast_2d(Q)
        d, i = self.tree.query(Q, k)
        w = 1.0 / (d + 2e-4) ** 2
        w /= w.sum(1, keepdims=True)
        p = np.einsum("nk,nkj->nj", w, self.SP[i])
        n = unit(np.einsum("nk,nkj->nj", w, self.SN[i]))
        return p, n, i, w

    def signed(self, Q):
        """Высота точки над кожей (по нормали), точка кожи под ней и нормаль."""
        p, n, _, _ = self.query(Q)
        return np.sum((Q - p) * n, 1), p, n

    def attach(self, Q, k=6):
        """Веса костей (n,15) и сдвиги целей формы {имя: (n,3)} кожи под точками Q."""
        _, _, i, w = self.query(Q, k)
        vi = self.sv[i]  # (n,k,3)
        vb = self.sb[i] * w[..., None]  # (n,k,3)
        vi = vi.reshape(len(Q), -1)
        vb = vb.reshape(len(Q), -1)
        W = np.einsum("nm,nmj->nj", vb, self.W[vi])
        W /= np.maximum(W.sum(1, keepdims=True), 1e-9)
        M = {name: np.einsum("nm,nmj->nj", vb, d[vi]) for name, d in self.morph.items()}
        return W, M

    def unskin(self, Q, Nq, W):
        """Из позы покоя игры в позу привязки (обратное смешанное скинирование)."""
        M = np.einsum("nj,jab->nab", W, self.mats)
        Mi = np.linalg.inv(M)
        v = np.einsum("nab,nb->na", Mi, np.c_[Q, np.ones(len(Q))])[:, :3]
        n = unit(np.einsum("nab,nb->na", Mi[:, :3, :3], Nq))
        return v, n


# =============================================================================================
# Поле направлений роста волос.


class Pole:
    """Волосы расходятся от полюса: направление — по меридиану от точки `pole` (на сфере
    вокруг `center`) и дальше от неё. Координаты вдоль (θ) и поперёк (ψ) прядей — для
    рисунка прядей на основе."""

    def __init__(self, point=None, axis=None, center=C_HEAD, ref=(1.0, 0.0, 0.0)):
        """point — точка на голове, откуда расходятся волосы (или axis — направление от центра)."""
        self.c = np.asarray(center, float)
        self.a = unit(np.asarray(point, float) - self.c) if point is not None else unit(axis)
        r = np.asarray(ref, float)
        r = r - self.a * (r @ self.a)
        if np.linalg.norm(r) < 1e-6:
            r = np.array([0.0, 0.0, 1.0]) - self.a * self.a[2]
        self.b = unit(r)
        self.cc = np.cross(self.a, self.b)

    def dir(self, P):
        r = unit(P - self.c)
        cos = np.clip(r @ self.a, -1, 1)
        sin = np.sqrt(np.maximum(1 - cos * cos, 1e-8))
        return unit((cos[..., None] * r - self.a) / sin[..., None])

    def coords(self, P):
        d = P - self.c
        rr = np.linalg.norm(d, axis=-1)
        r = d / np.maximum(rr, 1e-9)[..., None]
        theta = np.arccos(np.clip(r @ self.a, -1, 1))
        psi = np.arctan2(r @ self.cc, r @ self.b)
        return theta, psi, rr


def toward(target):
    """Поле «к точке»: волосы зачёсаны к узлу хвоста, сходятся к кончику клиновидной бороды."""
    t = np.asarray(target, float)

    def f(P):
        return unit(t - P)
    return f


class Flow:
    """Несколько полюсов с весами по области: weights(P) -> (n, k), сумма 1."""

    def __init__(self, poles, weights=None, gravity=None, swirl=0.0, swirl_freq=40.0, seed=0):
        self.poles = poles
        self.weights = weights
        self.gravity = gravity  # функция P -> доля «вниз» (0..1) или None
        self.swirl = swirl
        self.swirl_freq = swirl_freq
        self.seed = seed

    def w(self, P):
        if self.weights is None or len(self.poles) == 1:
            return np.ones((len(P), 1))
        return self.weights(P)

    def dir(self, P, N):
        w = self.w(P)
        d = np.zeros_like(P)
        for k, p in enumerate(self.poles):
            dk = p.dir(P) if isinstance(p, Pole) else p(P)
            d += w[:, k:k + 1] * dk
        if self.gravity is not None:
            g = self.gravity(P)[:, None]
            d = unit(d) * (1 - g) + DOWN * g
        d = on_plane(d, N)
        if self.swirl:
            a = self.swirl * (value_noise(P, self.swirl_freq, self.seed + 11) - 0.5) * 2
            bn = np.cross(N, d)
            d = unit(d * np.cos(a)[:, None] + bn * np.sin(a)[:, None])
        return d


# =============================================================================================
# Рисунок прядей на основе (аналитический: координаты вдоль и поперёк прядей полюса).


def strand_layer(P, pole, texel, seed, per_rad=150.0, seg=0.025, width=(0.55, 0.95), warp=4.0, warp_freq=45.0,
                 curl=0.0, curl_len=0.006, bright=(0.68, 1.15)):
    """Один слой прядей: покрытие, яркость, высота, случайное число пряди и «конец пряди».

    per_rad — прядей на радиан вокруг полюса (ширина пряди ≈ r·sinθ / per_rad метров),
    seg — длина отрезка пряди (м), texel — размер текселя (м) для сглаживания."""
    theta, psi, rr = pole.coords(P)
    sin = np.sin(theta)
    u = psi * per_rad
    if warp:
        u = u + warp * (value_noise(P, warp_freq, seed + 1) - 0.5) * 2 + 0.5 * warp * (value_noise(P, warp_freq * 3.1, seed + 2) - 0.5)
    t = theta * rr / seg
    if curl:
        # Завитки: пряди вьются поперёк своего хода.
        u = u + curl * np.sin(theta * rr / curl_len * 2 * np.pi + hash01(np.floor(u), 7, seed) * 6.28)
    k = np.floor(u)
    f = u - k
    h1 = hash01(k, 1, seed)
    j = np.floor(t + h1 * 9.7)
    s = t + h1 * 9.7 - j
    h2 = hash01(k, j, seed + 3)
    h3 = hash01(k, j, seed + 5)
    wf = width[0] + (width[1] - width[0]) * h2
    # Отрезок сужается к концам — острые кончики, а не обрубленные полосы.
    taper = smooth(0.0, 0.18, s) * smooth(1.0, 0.7, s)
    hw = 0.5 * wf * taper
    c0 = 0.5 + 0.25 * (h3 - 0.5)
    dist = np.abs(f - c0)
    grad = per_rad / np.maximum(rr * sin, 1e-4)  # единиц u на метр поперёк
    ppu = 1.0 / np.maximum(grad * texel, 1e-6)  # текселей на прядь
    cov = np.clip((hw - dist) * ppu + 0.5, 0, 1)
    # Пряди уже текселя (у полюса) — среднее покрытие, без ряби.
    fine = smooth(0.8, 2.0, ppu)
    cov = cov * fine + (1 - fine) * (wf * 0.75)
    prof = np.sqrt(np.clip(1 - (dist / np.maximum(hw, 1e-4)) ** 2, 0, 1))
    lum = (bright[0] + (bright[1] - bright[0]) * hash01(k, j, seed + 9)) * (0.8 + 0.2 * prof) * (0.85 + 0.15 * s)
    return {"cov": cov, "lum": lum, "h": cov * prof, "rnd": h1, "rnd2": h2, "s": s}


def strands(P, flow, texel, layers, seed=0):
    """Наложение слоёв прядей. layers — список dict параметров strand_layer (с полюсом по полю)."""
    w = flow.w(P)
    out = None
    for li, lp in enumerate(layers):
        acc = None
        for k, pole in enumerate(flow.poles):
            if not isinstance(pole, Pole):
                continue
            m = w[:, k] > 0.001
            if not m.any():
                continue
            r = strand_layer(P[m], pole, texel[m], seed + li * 31 + k * 7, **lp)
            if acc is None:
                acc = {key: np.zeros(len(P)) for key in r}
            for key, val in r.items():
                acc[key][m] += w[m, k] * val
        if acc is None:
            continue
        if out is None:
            out = acc
            continue
        c = acc["cov"]
        for key in ("lum", "h"):
            out[key] = c * acc[key] + (1 - c) * out[key]
        out["cov"] = c + (1 - c) * out["cov"]
        for key in ("rnd", "rnd2", "s"):
            out[key] = np.where(c > 0.5, acc[key], out[key])
    return out


# =============================================================================================
# Области роста.


def hairline(P, nape=1.58, fore=1.712, temple_y=1.655, sideburn=1.612, recede=0.0):
    """Линия роста волос на голове: > 0 — внутри причёски (метры над линией)."""
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    ax = np.abs(x)
    y_fore = fore + 0.004 * np.cos(x / 0.03) + recede * smooth(0.012, 0.05, ax)
    temple = smooth(0.042, 0.066, ax)
    y_front = y_fore * (1 - temple) + temple_y * temple
    sb = smooth(0.066, 0.078, ax) * smooth(-0.095, -0.065, z)
    y_front = y_front * (1 - sb) + sideburn * sb
    front = smooth(-0.03, -0.085, z)
    line = y_front * front + nape * (1 - front)
    s = y - line
    ear = np.exp(-(((ax - 0.077) / 0.016) ** 2 + ((y - 1.627) / 0.031) ** 2 + ((z + 0.044) / 0.03) ** 2))
    return s - 0.04 * smooth(0.2, 0.65, ear)


def ear_zone(P):
    """< 1 внутри области уха (эллипсоид вокруг ушной раковины)."""
    ax = np.abs(P[:, 0])
    return ((np.maximum(0.083 - ax, 0) / 0.012) ** 2 + ((P[:, 1] - 1.627) / 0.036) ** 2 + ((P[:, 2] + 0.046) / 0.03) ** 2)


def is_ear(c):
    return abs(c[0]) > 0.0745 and 1.58 < c[1] < 1.662 and -0.08 < c[2] < -0.02


def face_dist(P, c, sx, sy):
    return np.sqrt(((P[:, 0] - c[0]) / sx) ** 2 + ((P[:, 1] - c[1]) / sy) ** 2)


def beard_area(P, cheek=0.0, neck=1.50, back=0.079, mouth="full", chin_only=0.0):
    """Область бороды: > 0 внутри (условные метры). cheek — сдвиг линии скул вниз,
    neck — нижний край по шее, back — до каких |x| у ушей, chin_only — сжать к подбородку."""
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    ax = np.abs(x)
    cheek_top = 1.612 - cheek - 0.55 * np.maximum(0.047 - ax, 0)
    s = np.minimum(cheek_top - y, y - neck)
    # Спереди: на щеках — до ушей, на шее — только спереди (не на затылке и не на боках шеи).
    zlim = -0.02 - 0.035 * smooth(1.575, 1.535, y)
    s = np.minimum(s, (zlim - z) * 0.5)
    s = np.minimum(s, back - ax + 0.04 * smooth(-0.07, -0.12, z))
    if chin_only:
        s = np.minimum(s, chin_only - ax)
    if mouth == "full":
        lips = face_dist(P, MOUTH + [0, -0.005, 0], 0.019, 0.0055)
    elif mouth == "open":
        lips = face_dist(P, MOUTH, 0.03, 0.011)
    else:
        lips = None
    if lips is not None:
        s = np.minimum(s, (lips - 1.0) * 0.008)
    return s


def moustache_area(P, droop=0.0, width=0.043, thick=1.0):
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    ax = np.abs(x)
    top = MOUTH[1] + 0.024 - 0.3 * np.maximum(ax - 0.01, 0)
    bot = MOUTH[1] + 0.0045 - (0.6 + 2.5 * droop) * np.maximum(ax - 0.017, 0)
    bot = bot - droop * 0.04 * smooth(0.02, 0.034, ax) * smooth(0.045, 0.034, ax)
    s = np.minimum(top - y, y - bot)
    s = np.minimum(s, (width + 0.006 * droop - ax) * 0.6)
    s = np.minimum(s, (-0.1 - z))
    # Под носом — тоньше.
    s = s - 0.004 * np.exp(-((ax / 0.011) ** 2 + ((y - top) / 0.004) ** 2))
    return s * thick


# =============================================================================================
# Описания видов.


class Style:
    """Вид волос. kind: hair / beard / brows. coverage(P) -> метры (>0 внутри),
    keep(c) — какие грани кожи брать под основу (с запасом)."""

    def __init__(self, name, kind, coverage, flow, thick, layers, cards=(), edge=0.0035, jitter=0.004, fill=1.0,
                 base_dark=1.15, rough=0.5, keep_pad=0.012, stubble=0.0, extra=None, sheet=None, gap=0.0):
        self.name, self.kind = name, kind
        self.coverage, self.flow, self.thick = coverage, flow, thick
        self.layers, self.cards = layers, list(cards)
        self.edge, self.jitter, self.fill = edge, jitter, fill
        self.base_dark, self.rough = base_dark, rough
        # Яркость просветов между прядями внутри сплошной части (доля): у бровей без неё
        # густая середина выходила вдвое темнее цвета волос.
        self.gap = gap
        self.keep_pad, self.stubble = keep_pad, stubble
        self.extra = extra  # функция (bld, head) -> список дополнительных примитивов (коса, завязка)
        self.sheet = sheet


class Cards:
    """Слой лент. roots(P) -> вес места (0..1), length(P) -> длина (м), tiles — плитки атласа."""

    def __init__(self, roots, spacing, length, tiles, width=0.012, segs=4, lift=(0.003, 0.006), lift_jitter=0.0015,
                 hug_until=None, gravity=None, cut=None, flow=None, twist=0.3, taper=0.0, drape=False, seed=1,
                 min_len=0.008, steer=None, clear=None, face=None, slide=False, fall=None):
        self.roots, self.spacing, self.length, self.tiles = roots, spacing, length, tiles
        self.width, self.segs, self.lift, self.lift_jitter = width, segs, lift, lift_jitter
        self.hug_until = hug_until  # P -> bool: пока истинно — прижимать к голове
        self.gravity = gravity  # (s/L, P) -> доля «вниз»
        self.cut = cut  # P -> > 0 пока можно расти (линия стрижки)
        self.flow = flow
        self.twist, self.taper, self.drape = twist, taper, drape
        self.seed, self.min_len = seed, min_len
        self.steer = steer  # P -> направление-подсказка (к точке), с весом
        self.clear = clear  # P -> минимальная высота над кожей (одежда, плечи)
        # P -> куда повернуть лицевую сторону ленты (добавка к нормали кожи): пряди у лица,
        # которые иначе видны спереди только ребром.
        self.face = face
        # Свободная лента, упёршаяся в спину или шею, скользит по ним вниз (длинные волосы
        # сзади), а не останавливается; на плечах (кожа смотрит вверх) ложится как обычно.
        self.slide = slide
        # Куда тянет свободную ленту её вес (по умолчанию прямо вниз). Борода падает вниз и
        # чуть вперёд: свисает с челюсти, а не ложится на горло.
        self.fall = DOWN if fall is None else unit(np.asarray(fall, float))


# =============================================================================================
# Ленты.


def sample_roots(head, weight, spacing, rng, region=None):
    """Корни лент: точки кожи с весом > 0, прореженные по расстоянию spacing (диск Пуассона)."""
    P, N = head.SP, head.SN
    if region is not None:
        m = region(P)
        P, N = P[m], N[m]
    # Вес места может зависеть и от нормали кожи (ленты свисают только с низа челюсти).
    w = weight(P, N) if weight.__code__.co_argcount >= 2 else weight(P)
    cand = np.nonzero(w > 0.02)[0]
    # Только наружная кожа: не во рту и не в ноздрях (там точка над кожей упирается в кожу напротив).
    cand = cand[head.outer(P[cand], N[cand])]
    cand = cand[rng.random(len(cand)) < np.clip(w[cand], 0, 1)]
    rng.shuffle(cand)
    cell = spacing / math.sqrt(2)
    grid = {}
    out = []
    s2 = spacing * spacing
    for i in cand:
        p = P[i]
        key = tuple((p // cell).astype(int))
        ok = True
        for dx in (-2, -1, 0, 1, 2):
            for dy in (-2, -1, 0, 1, 2):
                for dz in (-2, -1, 0, 1, 2):
                    q = grid.get((key[0] + dx, key[1] + dy, key[2] + dz))
                    if q is not None and np.sum((P[q] - p) ** 2) < s2:
                        ok = False
                        break
                if not ok:
                    break
            if not ok:
                break
        if ok:
            grid[key] = i
            out.append(i)
    return P[np.array(out, int)] if out else np.zeros((0, 3))


def base_off(cs, Psk):
    """Высота основы над кожей под точками Psk: ленты лежат поверх неё."""
    b = getattr(cs, "base", 0.0)
    return np.asarray(b(Psk), float) if callable(b) else np.full(len(Psk), float(b))


def grow(head, cs, flow, roots, rng, step=0.0025):
    """Растит ленты от корней. Возвращает список полилиний (n_i, 3) и нормали кожи (n_i, 3)."""
    n = len(roots)
    if n == 0:
        return [], []
    L = cs.length(roots) * rng.uniform(0.85, 1.12, n)
    lift0 = cs.lift[0] + rng.uniform(-1, 1, n) * cs.lift_jitter
    lift1 = cs.lift[1] + rng.uniform(-1, 1, n) * cs.lift_jitter * 1.5
    d0, sp, sn = head.signed(roots)
    p = sp + sn * (base_off(cs, sp) + lift0)[:, None]
    paths = [[p[i].copy()] for i in range(n)]
    norms = [[sn[i].copy()] for i in range(n)]
    s = np.zeros(n)
    alive = L > cs.min_len
    fl = cs.flow or flow
    prev = None
    for it in range(400):
        idx = np.nonzero(alive)[0]
        if len(idx) == 0:
            break
        q = np.array([paths[i][-1] for i in idx])
        h, sp, sn = head.signed(q)
        d = fl.dir(q, sn)
        if cs.steer is not None:
            tgt, wgt = cs.steer(q)
            d = unit(d * (1 - wgt[:, None]) + on_plane(tgt, sn) * wgt[:, None])
        hug = np.ones(len(idx), bool) if cs.hug_until is None else cs.hug_until(q)
        if cs.gravity is not None:
            g = cs.gravity(s[idx] / L[idx], q)
            d = unit(d * (1 - g[:, None]) + cs.fall * g[:, None])
        # Свободно висящие — не вдавливаются в кожу (касательная + вниз).
        if prev is not None:
            pd = np.array([prev.get(i, d[k]) for k, i in enumerate(idx)])
            d = unit(0.55 * d + 0.45 * pd)  # плавный изгиб
        q2 = q + d * step
        h2, sp2, sn2 = head.signed(q2)
        frac = (s[idx] + step) / L[idx]
        lift = base_off(cs, sp2) + lift0[idx] + (lift1[idx] - lift0[idx]) * np.clip(frac, 0, 1)
        clear = lift if cs.clear is None else np.maximum(lift, cs.clear(q2))
        push = np.maximum(clear - h2, 0)
        q2 = np.where(hug[:, None], q2 + (lift - h2)[:, None] * sn2, q2 + push[:, None] * sn2)
        # Свободная лента тоже не уходит под кожу дальше, чем её подъём.
        h3, _, sn3 = head.signed(q2)
        q2 = q2 + np.maximum(np.minimum(clear, lift) - h3, 0)[:, None] * sn3
        if cs.cut is not None:
            stop = cs.cut(q2) < 0
        else:
            stop = np.zeros(len(idx), bool)
        # Прижатая лента не забирается на ухо (свободная его обходит — её держит зазор над кожей).
        stop |= hug & (ear_zone(q2) < 1.0)
        # Свободная лента, упёршаяся в плечо или спину, ложится на них и дальше не растёт
        # (иначе сползает по плечу в сторону).
        rest = ~hug & (push > step * 0.7) & (q2[:, 1] < 1.6)
        if cs.slide:
            rest &= sn2[:, 1] > 0.7
        stop |= rest
        newprev = {}
        for k, i in enumerate(idx):
            if stop[k]:
                alive[i] = False
                continue
            seg = np.linalg.norm(q2[k] - paths[i][-1])
            paths[i].append(q2[k])
            norms[i].append(sn2[k])
            s[i] += seg
            newprev[i] = unit(q2[k] - q[k])
            if s[i] >= L[i]:
                alive[i] = False
        prev = newprev
    out_p, out_n = [], []
    for i in range(n):
        pp = np.array(paths[i])
        if len(pp) < 3:
            continue
        seglen = np.linalg.norm(np.diff(pp, axis=0), axis=1)
        if seglen.sum() < cs.min_len:
            continue
        out_p.append(pp)
        out_n.append(unit(np.array(norms[i])))
    return out_p, out_n


def ribbons(paths, norms, cs, rng):
    """Полоски по полилиниям: вершины (rest), нормали, UV, треугольники."""
    V, N, UV, T = [], [], [], []
    base = 0
    for pp, nn in zip(paths, norms):
        seglen = np.linalg.norm(np.diff(pp, axis=0), axis=1)
        acc = np.r_[0, np.cumsum(seglen)]
        total = acc[-1]
        S = cs.segs
        ts = np.linspace(0, total, S + 1)
        P = np.stack([np.interp(ts, acc, pp[:, k]) for k in range(3)], -1)
        Nn = unit(np.stack([np.interp(ts, acc, nn[:, k]) for k in range(3)], -1))
        Tn = unit(np.gradient(P, axis=0))
        if cs.face is not None:
            Nn = unit(Nn + cs.face(P))
            Nn = unit(Nn - Tn * np.sum(Nn * Tn, axis=1, keepdims=True))
        Bn = unit(np.cross(Tn, Nn))
        tw = rng.uniform(-1, 1) * cs.twist
        # Поворот ленты вокруг её оси (не все лежат плашмя).
        Bn = unit(Bn * math.cos(tw) + np.cross(Tn, Bn) * math.sin(tw))
        frac = ts / max(total, 1e-6)
        w = cs.width * rng.uniform(0.8, 1.2) * (1 - cs.taper * frac)
        left = P - Bn * (w / 2)[:, None]
        right = P + Bn * (w / 2)[:, None]
        tile = cs.tiles[rng.integers(len(cs.tiles))]
        u0, u1, vr, vt = hair_atlas.tile_uv(tile, flip=bool(rng.integers(2)))
        # Плитка целиком, от корней до кончиков: корни в атласе проявляются постепенно,
        # и лента входит в основу без кромки.
        v = vr + (vt - vr) * frac
        vv = np.empty((2 * (S + 1), 3))
        vv[0::2], vv[1::2] = left, right
        nv = np.repeat(Nn, 2, axis=0)
        uv = np.empty((2 * (S + 1), 2))
        uv[0::2, 0], uv[1::2, 0] = u0, u1
        uv[0::2, 1] = uv[1::2, 1] = v
        tri = []
        for i in range(S):
            a, b_, c, d = base + 2 * i, base + 2 * i + 1, base + 2 * i + 2, base + 2 * i + 3
            tri += [(a, b_, c), (b_, d, c)]
        V.append(vv)
        N.append(nv)
        UV.append(uv)
        T += tri
        base += len(vv)
    if not V:
        return None
    return np.concatenate(V), np.concatenate(N), np.concatenate(UV), np.array(T)


# =============================================================================================
# Основа: оболочка и её текстура.


def base_part(bld, style, head):
    """Грани кожи под основу: где вид растёт (с запасом), без ушей; оболочка над кожей."""
    import build_humans as bh  # noqa: F401  (Part)
    b = bld.base
    R = bld.rest
    faces = []
    for fi in range(bld.fine_face0):
        if b.fgroups[fi] != "body":
            continue
        f = b.faces[fi]
        c = R[f].mean(0)
        if c[1] < 1.35 or is_ear(c):
            continue
        faces.append(fi)
    faces = np.array(faces)
    # Покрытие в вершинах и центрах граней: берём грань, если вид растёт где-то рядом.
    vid = np.unique(np.concatenate([b.faces[fi] for fi in faces]))
    cov_v = dict(zip(vid.tolist(), style.coverage(R[vid]).tolist()))
    keep = []
    for fi in faces:
        f = b.faces[fi]
        c = R[f].mean(0)[None]
        m = max(max(cov_v[v] for v in f), float(style.coverage(c)[0]))
        if m > -style.keep_pad:
            keep.append(fi)
    # Без граней во рту и в ноздрях: нормаль грани — по обходу в позе покоя.
    if keep:
        C = np.array([R[b.faces[fi]].mean(0) for fi in keep])
        Nf = unit(np.array([np.cross(R[b.faces[fi][1]] - R[b.faces[fi][0]], R[b.faces[fi][2]] - R[b.faces[fi][0]]) for fi in keep]))
        ok = head.outer(C, Nf)
        keep = [fi for fi, o in zip(keep, ok) if o]
    corners, src, uv, tris = {}, [], [], []
    for fi in keep:
        f, t = b.faces[fi], b.fuvs[fi]
        ids = []
        for vi, ti in zip(f, t):
            key = (vi, ti)
            if key not in corners:
                corners[key] = len(src)
                src.append(vi)
                uv.append(b.uv[ti] if ti >= 0 else (0, 0))
            ids.append(corners[key])
        for k in range(1, len(ids) - 1):
            tris.append((ids[0], ids[k], ids[k + 1]))
    part = bh.Part(src, np.array(uv, float), tris)
    part = bld.shell(part, style.thick, 2, min_gap=0.85)
    return part


def place_uv(part, rect):
    """Плотная укладка островов развёртки в прямоугольник листа rect=(u0, v0, u1, v1)."""
    u0, v0, u1, v1 = rect
    w, h = u1 - u0, v1 - v0
    uv = np.asarray(part.uv, float).copy()
    # Укладываем в квадрат с растяжкой по короткой стороне, потом сжимаем — масштаб общий.
    k = w / h
    uv[:, 1] *= k if k >= 1 else 1
    uv[:, 0] *= 1 / k if k < 1 else 1
    # Поворот островов на 90° здесь нельзя: растяжка по v для неквадратного места его исказила бы.
    packed, _ = bake.repack_uv(uv, np.asarray(part.tris), pad=0.012, rotate=(k == 1))
    if k >= 1:
        packed[:, 1] /= k
    else:
        packed[:, 0] *= k
    s = max(w, h)
    part.uv = np.c_[u0 + packed[:, 0] * s, v0 + packed[:, 1] * s]
    return part


def base_shader(style):
    def f(P, N, texel):
        cov = style.coverage(P)
        S = strands(P, style.flow, texel, style.layers, seed=name_seed(style.name) % 997)
        # Край: у каждой пряди свой порог — край идёт концами прядей, а не ровным обрезом.
        jit = (S["rnd"] - 0.5) * 2 * style.jitter + (S["rnd2"] - 0.5) * style.jitter * 0.6
        e = cov + jit
        strand_in = smooth(-style.edge, style.edge, e)
        inside = smooth(style.edge * 2, style.edge * 6, cov) * style.fill
        alpha = np.maximum(S["cov"] * strand_in, inside * np.maximum(S["cov"], 0.92))
        if style.stubble:
            # Щетина: из коротких штрихов остаётся доля style.stubble, к краю — меньше.
            dens = style.stubble * smooth(-style.edge, style.edge * 2, cov + jit * 0.5)
            alpha = S["cov"] * (S["rnd2"] < dens)
        lum = S["lum"] * style.base_dark * (0.92 + 0.16 * value_noise(P, 180.0, 5))
        if style.gap:
            lum = style.gap + (1 - style.gap) * lum
        return {"lum": lum, "alpha": np.clip(alpha, 0, 1), "height": S["h"]}
    return f


def bake_sheet(bld, items, size):
    """Запекает основы нескольких видов в один лист. items: [(part, shader)]."""
    import build_humans as bh
    lum = np.zeros((size, size))
    alpha = np.zeros((size, size))
    height = np.zeros((size, size))
    hit_all = np.zeros((size, size), bool)
    for part, shader in items:
        pos, W, rest = bld.part_arrays(part)
        n = glbwrite.vertex_normals(rest, np.asarray(part.tris))
        img, hit = bake.rasterize(part.uv, np.asarray(part.tris), np.c_[rest, n], size)
        P, N = img[..., :3], img[..., 3:6]
        N /= np.maximum(np.linalg.norm(N, axis=-1, keepdims=True), 1e-9)
        di, dj = bh.texel_steps(P, hit)
        tex = np.maximum(np.linalg.norm(di, axis=-1), np.linalg.norm(dj, axis=-1))
        tex = np.where(tex > 0, tex, np.median(tex[hit & (tex > 0)]) if (hit & (tex > 0)).any() else 1e-3)
        idx = np.nonzero(hit)
        # Сглаживание 2×2 по текселю: пряди тоньше пары текселей не рябят.
        acc = {"lum": 0.0, "alpha": 0.0, "height": 0.0}
        Pi, Ni, ti = P[idx], N[idx], tex[idx]
        dii, dji = di[idx], dj[idx]
        for oa in (-0.25, 0.25):
            for ob in (-0.25, 0.25):
                out = shader(Pi + oa * dii + ob * dji, Ni, ti)
                for k in acc:
                    acc[k] = acc[k] + out[k] * 0.25
        lum[idx] = acc["lum"]
        alpha[idx] = acc["alpha"]
        height[idx] = acc["height"]
        hit_all |= hit
    lum = bake.dilate(lum[..., None], hit_all, 8)[..., 0]
    height = bake.dilate(height[..., None], hit_all, 8)[..., 0]
    # Яркость под прозрачным — от соседних прядей (мип-уровни не темнеют по краю).
    lum = hair_atlas._bleed(lum, alpha * hit_all)
    return lum, alpha * hit_all, height


# =============================================================================================
# Примитивы glb.


def shell_prim(bld, part, mat):
    pos, W, rest = bld.part_arrays(part)
    tris = np.asarray(part.tris)
    n = glbwrite.vertex_normals(pos, tris)
    acc = np.zeros((len(bld.v), 3))
    np.add.at(acc, part.src, n)
    n = unit(acc[part.src])
    order = np.argsort(-W, axis=1)[:, :4]
    w4 = np.take_along_axis(W, order, axis=1)
    w4 /= np.maximum(w4.sum(1, keepdims=True), 1e-9)
    targets = {}
    for nm, d in bld.morphs.items():
        dd = d[part.src]
        n1 = glbwrite.vertex_normals(pos + dd, tris)
        a = np.zeros((len(bld.v), 3))
        np.add.at(a, part.src, n1)
        targets[nm] = (dd, unit(a[part.src]) - n)
    return {"v": pos, "n": n, "uv": part.uv, "tris": tris, "material": mat, "joints": order, "weights": w4, "_t": targets}


def card_prim(head, V, Nn, UV, T, mat):
    W, M = head.attach(V)
    vb, nb = head.unskin(V, Nn, W)
    order = np.argsort(-W, axis=1)[:, :4]
    w4 = np.take_along_axis(W, order, axis=1)
    w4 /= np.maximum(w4.sum(1, keepdims=True), 1e-9)
    targets = {nm: (d, np.zeros_like(d)) for nm, d in M.items()}
    return {"v": vb, "n": nb, "uv": UV, "tris": T, "material": mat, "joints": order, "weights": w4, "_t": targets}


def finish_targets(prims, names, eps=3e-4):
    """Оставляет цели формы, которые двигают деталь хоть где-то больше eps (0,3 мм)."""
    used = [nm for nm in names if any(np.abs(p["_t"][nm][0]).max() > eps for p in prims)]
    for p in prims:
        p["targets"] = [{"POSITION": p["_t"][nm][0], "NORMAL": p["_t"][nm][1]} for nm in used]
        p["target_names"] = used
        del p["_t"]
    return used


# =============================================================================================
# Сборка.


def build(bld, path, fast=False):
    import build_humans as bh
    import hair_styles

    head = Head(bld)
    glb = glbwrite.Glb()
    rig = bld.rig
    skin = glb.skeleton(BONES, bh.humanrig.PARENT, [rig.rest_offsets()[nm] for nm in BONES], rig.inverse_binds())
    size = SHEET // 2 if fast else SHEET
    nsize = NORMAL_SHEET // 2 if fast else NORMAL_SHEET

    # Атлас прядей — общий для всех лент.
    L, A, Nm = hair_atlas.build(fast=fast)
    atlas_base = glb.image("hair_atlas.base", glbwrite.to_image(np.stack([L, A], -1), "LA"))
    atlas_normal = glb.image("hair_atlas.normal", glbwrite.to_image(Nm))
    card_mats = {}

    def card_mat(name, double, rough):
        key = (name, double)
        if key not in card_mats:
            card_mats[key] = glb.material(name, base=atlas_base, normal=atlas_normal, metallic=0.0, roughness=rough,
                                          alpha_cutoff=0.5, double=double)
        return card_mats[key]

    morph_names = list(bld.morphs)
    styles = hair_styles.all_styles()
    only = os.environ.get("HAIR_ONLY")
    if only:
        # Для отладки: только названные виды (hair.short,beard.full,...) — листы собираются заново.
        styles = [st for st in styles if f"{st.kind}.{st.name}" in only.split(",")]
    # Листы основ: несколько видов в одном листе (прямоугольники по долям).
    sheets = {}
    for st in styles:
        sheets.setdefault(st.sheet or st.name, []).append(st)
    report = []
    rng = np.random.default_rng(510)
    for sheet_name, members in sheets.items():
        k = len(members)
        rects = layout(k)
        parts, items = [], []
        for st, rect in zip(members, rects):
            part = base_part(bld, st, head)
            part = place_uv(part, rect)
            parts.append(part)
            items.append((part, base_shader(st)))
        lum, alpha, height = bake_sheet(bld, items, size)
        base_img = glb.image(f"{sheet_name}.sheet.base", glbwrite.to_image(np.stack([lum, alpha], -1), "LA"))
        nrm = bake.height_to_normal(height, 4.0 * size / 2048)
        nrm = downsample(nrm, size // nsize)
        normal_img = glb.image(f"{sheet_name}.sheet.normal", glbwrite.to_image(nrm))
        for st, part in zip(members, parts):
            prefix = {"hair": "hair_", "beard": "beard_", "brows": "brows_"}[st.kind]
            # Щетина — полупрозрачная: точки вблизи, а вдали (мип-уровни усредняют прозрачность)
            # ровная тень по коже. С отсечкой по 0,5 редкие точки вдали просто исчезали.
            mat = glb.material(prefix + st.name, base=base_img, normal=normal_img, metallic=0.0, roughness=matte(st.rough),
                               alpha_cutoff=0.5, double=False, blend=bool(st.stubble))
            prims = [shell_prim(bld, part, mat)]
            if os.environ.get("HAIR_VERBOSE"):
                print(f"    основа: вершин {len(prims[0]['v'])}")
            ncards = 0
            for ci, cs in enumerate(st.cards):
                crng = np.random.default_rng(cs.seed + 101 * ci + 7919 * name_seed(st.name))
                cs.base = st.thick
                roots = sample_roots(head, cs.roots, cs.spacing, crng)
                paths, norms = grow(head, cs, st.flow, roots, crng)
                rb = ribbons(paths, norms, cs, crng)
                if rb is None:
                    continue
                V, Nn, UV, T = rb
                if os.environ.get("HAIR_VERBOSE"):
                    print(f"    слой {ci}: лент {len(paths)}, вершин {len(V)}")
                # Свисающие ленты видны всегда (ЛОД «основа»), прижатые — только вблизи. Обе —
                # односторонние: лицевая сторона смотрит от кожи (наружу причёски), а изнанку
                # видно только со стороны головы, которую она и закрывает. Двусторонние с целями
                # формы пришлось бы удваивать геометрией (Bevy не рисует такие меши).
                suffix = ".drape" if cs.drape else ".l1"
                prims.append(card_prim(head, V, Nn, UV, T, card_mat(prefix + st.name + suffix, False, matte(st.rough * 0.9))))
                ncards += len(paths)
            if st.extra is not None:
                for V, Nn, UV, T, mname, double, tex in st.extra(head, crng if st.cards else rng):
                    if tex == "atlas":
                        m = card_mat(mname, double, matte(st.rough))
                    else:
                        m = glb.material(mname, color=tex, metallic=0.0, roughness=0.7, double=double)
                    prims.append(card_prim(head, V, Nn, UV, T, m))
            used = finish_targets(prims, morph_names)
            part_name = {"hair": "hair.", "beard": "beard.", "brows": "brows."}[st.kind] + st.name
            glb.mesh(part_name, prims, skin=skin)
            nv = sum(len(p["v"]) * (2 if glb.j["materials"][p["material"]].get("doubleSided") is False and p["material"] in getattr(glb, "_flipped", set()) else 1) for p in prims)
            report.append((part_name, ncards, nv, len(used)))
            print(f"  {part_name}: лент {ncards}, вершин ~{nv}, целей {len(used)}")
    glb.save(path)
    print("записано", path, os.path.getsize(path) // 1024, "КБ")
    return report


def matte(rough):
    """Шероховатость материала волос. Блеск при 0,4–0,5 давал белёсую кайму: ленты и край
    основы, видные почти с ребра, отражали небо (Френель). Отражение (reflectance) не
    уменьшаем: у тёмных волос рассеянное отражение неба — заметная доля яркости."""
    return round(min(0.9, rough + 0.35), 3)


def layout(k):
    """Прямоугольники листа для k видов: 1 — весь лист, 2 — две половины, 3–4 — четверти,
    5–8 — полосы."""
    if k == 1:
        return [(0.0, 0.0, 1.0, 1.0)]
    if k == 2:
        return [(0.0, 0.5, 1.0, 1.0), (0.0, 0.0, 1.0, 0.5)]
    if k <= 4:
        return [(0.5 * (i % 2), 0.5 * (1 - i // 2), 0.5 * (i % 2) + 0.5, 0.5 * (1 - i // 2) + 0.5) for i in range(k)]
    h = 1.0 / k
    return [(0.0, 1 - (i + 1) * h, 1.0, 1 - i * h) for i in range(k)]


def downsample(img, f):
    if f <= 1:
        return img
    h, w = img.shape[:2]
    out = img.reshape(h // f, f, w // f, f, -1).mean(axis=(1, 3))
    n = out * 2 - 1
    n /= np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-6)
    return n * 0.5 + 0.5
