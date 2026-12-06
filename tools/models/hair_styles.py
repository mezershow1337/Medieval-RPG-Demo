"""Виды причёсок, бород, усов и бровей для hair.py (assets/models/hair.glb).

Координаты — поза покоя игры: Y вверх, лицо смотрит в -Z, правое плечо +X; метры.
Голова: макушка y≈1.76, лоб z≈-0.15, затылок z≈0.06, уши |x|≈0.077 на y≈1.63,
рот (0, 1.568, -0.158), подбородок y≈1.52.
"""

import numpy as np

from bake import smooth as sm
from hair import (Cards, Flow, MOUTH, Pole, Style, beard_area, face_dist, hairline, moustache_area, unit)

# Макушка (завиток), чуть позади темени.
CROWN = (0.006, 1.752, 0.028)


def crown_flow(swirl=0.25, seed=0, gravity=None):
    return Flow([Pole(CROWN)], swirl=swirl, swirl_freq=35.0, seed=seed, gravity=gravity)


def parted_flow(side=0.0, swirl=0.2, seed=0, gravity=None):
    """Пробор: справа от него волосы текут вправо и вниз, слева — влево. side — сдвиг
    пробора по x (м). Полюс каждой половины — на противоположном боку темени."""
    right = Pole(point=(side - 0.06, 1.735, -0.055))
    left = Pole(point=(side + 0.06, 1.735, -0.055))

    def weights(P):
        w = sm(side - 0.002, side + 0.002, P[:, 0])
        return np.stack([w, 1 - w], -1)
    return Flow([right, left], weights=weights, swirl=swirl, swirl_freq=35.0, seed=seed, gravity=gravity)


def beard_flow(swirl=0.2, seed=0, tilt=0.25):
    """Борода растёт вниз (по меридианам от темени), чуть вперёд; под подбородком — к шее."""
    return Flow([Pole(axis=(0.0, 1.0, tilt))], swirl=swirl, swirl_freq=60.0, seed=seed)


def moustache_flow(swirl=0.1, seed=0, down=0.45):
    """Усы: от середины верхней губы в стороны и вниз (к углам рта, а не по щеке к ушам)."""
    return Flow([Pole(point=(0.0, 1.625, -0.19), center=(0.0, 1.60, -0.115))], swirl=swirl, swirl_freq=80.0, seed=seed,
                gravity=lambda P: down * sm(0.008, 0.025, np.abs(P[:, 0])))


def beard_moustache_flow(swirl=0.2, seed=0, tilt=0.25):
    """Борода с усами: над верхней губой — поле усов, остальное — бороды."""
    b = Pole(axis=(0.0, 1.0, tilt))
    m = Pole(point=(0.0, 1.625, -0.19), center=(0.0, 1.60, -0.115))

    def weights(P):
        w = moustache_area(P) * 0 + sm(MOUTH[1] - 0.004, MOUTH[1] + 0.004, P[:, 1]) * sm(0.05, 0.035, np.abs(P[:, 0]))
        return np.stack([1 - w, w], -1)
    return Flow([b, m], weights=weights, swirl=swirl, swirl_freq=60.0, seed=seed)


def brow_flow(arch=0.0):
    """Брови: от внутреннего конца к виску, у переносицы волоски торчат вверх."""
    r = Pole(point=(0.006, 1.652, -0.152), center=(0.032, 1.665, -0.09))
    l = Pole(point=(-0.006, 1.652, -0.152), center=(-0.032, 1.665, -0.09))

    def weights(P):
        w = sm(-0.003, 0.003, P[:, 0])
        return np.stack([w, 1 - w], -1)
    return Flow([r, l], weights=weights)


# ---------------------------------------------------------------------------------------------
# Пряди основы (слои рисунка: per_rad — прядей на радиан вокруг полюса, seg — длина отрезка).

def fine_layers(per=170.0, seg=0.03, curl=0.0, bright=(0.68, 1.15)):
    return [
        dict(per_rad=per, seg=seg, width=(0.6, 0.98), warp=3.0, warp_freq=40.0, curl=curl, bright=bright),
        dict(per_rad=per * 0.55, seg=seg * 1.6, width=(0.35, 0.8), warp=4.0, warp_freq=30.0, curl=curl * 1.3,
             bright=(bright[0] + 0.1, bright[1] + 0.12)),
    ]


def beard_layers(per=260.0, seg=0.012, curl=0.35, bright=(0.6, 1.2)):
    return [
        dict(per_rad=per, seg=seg, width=(0.55, 0.95), warp=2.0, warp_freq=90.0, curl=curl, curl_len=0.004, bright=bright),
        dict(per_rad=per * 0.6, seg=seg * 1.5, width=(0.3, 0.75), warp=3.0, warp_freq=70.0, curl=curl * 1.5, curl_len=0.005,
             bright=(bright[0] + 0.12, bright[1] + 0.12)),
    ]


# ---------------------------------------------------------------------------------------------
# Причёски.

def hair_short():
    """Короткая стрижка: пряди от макушки, на темени длиннее."""
    cov = lambda P: hairline(P)
    thick = lambda r: 0.0032 + 0.0042 * sm(1.6, 1.76, r[:, 1])
    flow = crown_flow(swirl=0.25, seed=3)
    cards = [
        cover_cards(cov, lambda P: 0.03 + 0.025 * sm(1.62, 1.74, P[:, 1]), spacing=0.0095, seed=11),
        edge_cards(cov, spacing=0.0065, length=0.014, seed=12),
    ]
    return Style("short", "hair", cov, flow, thick, fine_layers(), cards, edge=0.003, jitter=0.004, rough=0.5)


def hair_cropped():
    """Ёжик под машинку: густые короткие волоски, по краю — редкие."""
    cov = lambda P: hairline(P, nape=1.585)
    thick = lambda r: 0.0016 + 0.0007 * sm(1.6, 1.76, r[:, 1])
    flow = crown_flow(swirl=0.3, seed=4)
    layers = fine_layers(per=320.0, seg=0.007, bright=(0.62, 1.1))
    cards = [edge_cards(cov, spacing=0.006, length=0.007, width=0.006, tiles=("short_dense",), seed=13, over=0.003,
                        band=(-0.0008, 0.002, 0.01, 0.004), min_len=0.003)]
    return Style("cropped", "hair", cov, flow, thick, layers, cards, edge=0.0025, jitter=0.0035, rough=0.55)


def long_clear(P):
    """Зазор свободных прядей над кожей: над одеждой на шее и плечах (плащ, ламеллярный доспех)."""
    return 0.006 + 0.012 * sm(1.56, 1.50, P[:, 1]) + 0.026 * sm(1.50, 1.42, P[:, 1])


def hair_long():
    """Длинные волосы до плеч с пробором посередине."""
    cov = lambda P: hairline(P, nape=1.555)
    thick = lambda r: 0.0055 + 0.006 * sm(1.6, 1.76, r[:, 1])
    flow = Flow([Pole(point=(-0.06, 1.725, -0.1)), Pole(point=(0.06, 1.725, -0.1))],
                weights=lambda P: np.stack([sm(-0.002, 0.002, P[:, 0]), 1 - sm(-0.002, 0.002, P[:, 0])], -1),
                swirl=0.15, swirl_freq=30.0, seed=7)
    part = lambda P: sm(0.0, 0.004, np.abs(P[:, 0])) + sm(1.735, 1.70, P[:, 1])

    def cov_part(P):
        # Пробор: на темени по середине — тонкая полоска кожи.
        return np.minimum(cov(P), (np.abs(P[:, 0]) - 0.0006) + 0.02 * sm(1.74, 1.70, P[:, 1]) + 0.02 * sm(-0.03, 0.0, P[:, 2]))
    blunt = lambda P: P[:, 1] - (1.462 + 0.012 * (value_noise_xz(P) - 0.5))
    cards = [
        cover_cards(cov_part, lambda P: 0.07 + 0 * P[:, 0], spacing=0.0105, width=0.013, tiles=("straight_a", "straight_b", "wavy"),
                    seed=14, over=0.004, segs=4, region=lambda P: sm(1.64, 1.68, P[:, 1])),
        hang_cards(lambda P: sm(0.004, 0.012, cov(P)) * sm(1.62, 1.66, P[:, 1]), lambda P: 0.42 + 0 * P[:, 0], spacing=0.0118,
                   width=0.02, tiles=("straight_a", "straight_b", "wavy"), seed=15, gravity=0.0, clear=long_clear, segs=10,
                   lift=(0.0015, 0.004), cut=blunt, twist=0.35, hug_until=lambda P: P[:, 1] > 1.676, slide=True),
        edge_cards(cov_part, spacing=0.0065, length=0.02, seed=16),
        # Пряди у лица: от висков спускаются поверх ушей чуть дальше от головы и повёрнуты
        # лицевой стороной вперёд — спереди причёска обрамляет лицо, а не видна ребром.
        hang_cards(lambda P: sm(0.004, 0.012, cov(P)) * sm(1.655, 1.675, P[:, 1]) * sm(1.735, 1.715, P[:, 1])
                   * sm(-0.02, -0.05, P[:, 2]) * sm(0.035, 0.048, np.abs(P[:, 0])),
                   lambda P: 0.4 + 0 * P[:, 0], spacing=0.0075, width=0.019, tiles=("straight_a", "straight_b", "wavy"),
                   seed=17, gravity=0.0, clear=lambda P: long_clear(P) + 0.007 * sm(1.70, 1.66, P[:, 1]), segs=10,
                   lift=(0.002, 0.012), cut=blunt, twist=0.25, hug_until=lambda P: P[:, 1] > 1.70,
                   face=lambda P: np.array([[0.0, 0.0, -0.9]]) * sm(1.71, 1.67, P[:, 1])[:, None]),
        # Затылок: пряди падают прямо вниз и закрывают шею сзади. Без них поток от двух
        # полюсов пробора расходился на затылке влево и вправо, и в середине просвечивала шея.
        hang_cards(lambda P: sm(0.004, 0.012, cov(P)) * sm(0.0, 0.03, P[:, 2]) * sm(0.05, 0.035, np.abs(P[:, 0]))
                   * sm(1.6, 1.62, P[:, 1]) * sm(1.71, 1.69, P[:, 1]),
                   lambda P: 0.32 + 0 * P[:, 0], spacing=0.0105, width=0.021, tiles=("straight_a", "straight_b", "wavy"),
                   seed=18, gravity=0.0, clear=lambda P: long_clear(P) + 0.002, segs=9, lift=(0.002, 0.006), cut=blunt,
                   twist=0.3, hug_until=lambda P: P[:, 1] > 1.665, slide=True),
    ]
    # Пряди висят под своим весом ниже уровня ушей.
    cards[1].gravity = lambda f, P: 0.92 * sm(1.69, 1.63, P[:, 1])
    cards[3].gravity = lambda f, P: 0.92 * sm(1.70, 1.64, P[:, 1])
    cards[4].gravity = lambda f, P: 0.95 * sm(1.68, 1.64, P[:, 1])
    return Style("long", "hair", cov_part, flow, thick, fine_layers(per=150.0, seg=0.05), cards, edge=0.003, jitter=0.004,
                 rough=0.45)


def value_noise_xz(P, freq=60.0, seed=41):
    from bake import value_noise
    Q = P.copy()
    Q[:, 1] = 0.0
    return value_noise(Q, freq, seed)


def balding_cov(P):
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    # Венчик: ниже наклонной линии (сзади выше), спереди начинается за висками.
    y_lim = 1.668 + 0.45 * np.maximum(z, 0) - 0.01 * sm(0.02, -0.04, z)
    zb = -0.052 + 0.45 * (y - 1.63)
    ring = np.minimum(y_lim - y, (z - zb) * 0.8)
    return np.minimum(hairline(P, nape=1.585), ring)


def hair_balding():
    """Лысеющий: лысина ото лба до макушки, венчик коротких волос над ушами и на затылке."""
    cov = balding_cov
    thick = lambda r: 0.0028 + 0.0018 * sm(1.6, 1.68, r[:, 1])
    flow = crown_flow(swirl=0.25, seed=8)
    cards = [
        cover_cards(cov, lambda P: 0.025 + 0 * P[:, 0], spacing=0.0105, seed=17, over=0.004),
        edge_cards(cov, spacing=0.006, length=0.012, seed=18, over=0.005),
    ]
    return Style("balding", "hair", cov, flow, thick, fine_layers(per=200.0, seg=0.02), cards, edge=0.003, jitter=0.004, rough=0.5)


def bowl_cov(P):
    """Под горшок: всё выше ровного среза — чёлка над бровями, над ушами, на затылке."""
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    phi = np.abs(np.arctan2(x, -(z + 0.04)))  # 0 — лицо, π — затылок
    y_cut = 1.681 - 0.018 * sm(0.35, 1.15, phi) - 0.05 * sm(1.75, 2.6, phi)
    # Над ушами срез не ниже уха; спереди линия роста не мешает (волосы лежат на лбу).
    return np.minimum(y - y_cut, hairline(P, nape=1.58, fore=1.6, temple_y=1.6, sideburn=1.6) + 0.05)


def hair_bowl():
    """Стрижка под горшок: ровная чёлка до бровей и ровный срез вокруг головы."""
    cov = bowl_cov
    thick = lambda r: 0.0055 + 0.0045 * sm(1.66, 1.76, r[:, 1])
    flow = crown_flow(swirl=0.12, seed=9)
    cards = [
        cover_cards(cov, lambda P: 0.05 + 0.03 * sm(1.66, 1.74, P[:, 1]), spacing=0.0095, width=0.012,
                    tiles=("straight_a", "short_dense", "straight_b"), seed=19, over=0.0025, segs=4, lift=(0.001, 0.0028)),
        # Срез: частые пряди кончиками ровно по линии.
        edge_cards(cov, spacing=0.005, length=0.022, width=0.009, tiles=("short_dense", "straight_b"), seed=20, over=0.002,
                   band=(-0.001, 0.003, 0.025, 0.01), lift=(0.0012, 0.0025), segs=3),
    ]
    return Style("bowl", "hair", cov, flow, thick, fine_layers(per=150.0, seg=0.045), cards, edge=0.0015, jitter=0.0018,
                 rough=0.45)


def hair_curly():
    """Кудри: шапка мелких завитков."""
    cov = lambda P: hairline(P, fore=1.708)
    thick = lambda r: 0.007 + 0.007 * sm(1.6, 1.76, r[:, 1])
    flow = crown_flow(swirl=0.7, seed=10)
    layers = fine_layers(per=110.0, seg=0.02, curl=0.45)
    for lp in layers:
        lp["curl_len"] = 0.007
    cards = [
        cover_cards(cov, lambda P: 0.035 + 0 * P[:, 0], spacing=0.0088, width=0.013, tiles=("curly",), seed=21, over=0.007,
                    lift=(0.0015, 0.0045), twist=0.7),
        edge_cards(cov, spacing=0.0062, length=0.016, width=0.009, tiles=("curly",), seed=22, over=0.008),
    ]
    return Style("curly", "hair", cov, flow, thick, layers, cards, edge=0.004, jitter=0.005, rough=0.55)


TIE = np.array([0.0, 1.598, 0.074])


def braid_extra(head, rng):
    """Коса: от узла на затылке вниз по спине — три ленты атласа (назад и в стороны), завязка
    и кисточка на конце."""
    import hair
    import hair_atlas
    out = []
    # Ось косы: от узла вниз, над кожей и одеждой спины.
    _, sp, sn = head.signed(TIE[None])
    p = sp[0] + sn[0] * 0.014
    pts = [p.copy()]
    for _ in range(200):
        q = p + np.array([0.0, -0.004, 0.0004])
        h, sq, nq = head.signed(q[None])
        need = 0.016 + 0.03 * sm(1.5, 1.4, q[1])
        if h[0] < need:
            q = q + nq[0] * (need - h[0])
        p = q
        pts.append(p.copy())
        if p[1] < 1.27:
            break
    pts = np.array(pts)
    seg = np.linalg.norm(np.diff(pts, axis=0), axis=1)
    acc = np.r_[0, np.cumsum(seg)]
    S = 18
    ts = np.linspace(0, acc[-1], S + 1)
    C = np.stack([np.interp(ts, acc, pts[:, k]) for k in range(3)], -1)
    T = hair.unit(np.gradient(C, axis=0))
    back = hair.unit(np.cross(T, np.cross(np.array([0.0, 0.0, 1.0]), T)))  # «назад», поперёк оси
    side = hair.unit(np.cross(T, back))
    frac = ts / ts[-1]
    w = 0.034 * (1 - 0.45 * frac) * (1 - 0.35 * sm(0.0, 0.06, frac) * 0)
    u0, u1, vr, vt = hair_atlas.tile_uv("braid")
    # Атлас косы — 9 звеньев на 2048 px; звено ≈ ширина косы.
    reps = acc[-1] / (0.034 * 2048 / 256 * 0.85)
    for ang in (0.0, 1.05, -1.05):
        nrm = hair.unit(back * np.cos(ang) + side * np.sin(ang))
        axis = hair.unit(np.cross(T, nrm))  # обход так, чтобы лицевая сторона смотрела по nrm
        L = C - axis * (w / 2)[:, None]
        R = C + axis * (w / 2)[:, None]
        V = np.empty((2 * (S + 1), 3))
        V[0::2], V[1::2] = L, R
        Nn = np.repeat(nrm, 2, axis=0)
        UV = np.empty((2 * (S + 1), 2))
        UV[0::2, 0], UV[1::2, 0] = u0, u1
        UV[0::2, 1] = UV[1::2, 1] = vr + (vt - vr) * ((frac * reps) % 1.0)
        tri = []
        for i in range(S):
            a, b, c, d = 2 * i, 2 * i + 1, 2 * i + 2, 2 * i + 3
            tri += [(a, b, c), (b, d, c)]
        out.append((V, Nn, UV, np.array(tri), "hair_braid.drape", False, "atlas"))
    return out


def hair_braid():
    """Волосы зачёсаны назад и заплетены в косу до середины спины."""
    cov = lambda P: hairline(P)
    thick = lambda r: 0.0032 + 0.0025 * sm(1.6, 1.76, r[:, 1])
    flow = Flow([Pole(point=(0.0, 1.705, -0.17))], swirl=0.08, swirl_freq=30.0, seed=11)
    near_tie = lambda P: np.linalg.norm(P - TIE, axis=1) - 0.012
    cards = [
        cover_cards(cov, lambda P: 0.12 + 0 * P[:, 0], spacing=0.0105, width=0.012, tiles=("straight_a", "straight_b"), seed=23,
                    over=0.003, segs=5, lift=(0.0008, 0.002), twist=0.15),
        edge_cards(cov, spacing=0.0065, length=0.016, seed=24, tiles=("straight_b", "wisp")),
    ]
    cards[0].cut = lambda P: np.minimum(cov(P) + 0.003, near_tie(P))
    return Style("braid", "hair", cov, flow, thick, fine_layers(per=170.0, seg=0.06), cards, edge=0.003, jitter=0.004,
                 rough=0.45, extra=braid_extra)


def tonsure_cov(P):
    crown = np.array([0.0, 1.756, 0.022])
    return np.minimum(hairline(P, fore=1.714), (np.linalg.norm(P - crown, axis=1) - 0.047) * 0.8)


def hair_tonsure():
    """Тонзура: выбритая макушка, венчик коротких волос (у монахов и клириков)."""
    cov = tonsure_cov
    thick = lambda r: 0.003 + 0.0015 * sm(1.6, 1.72, r[:, 1])
    flow = crown_flow(swirl=0.2, seed=12)
    cards = [
        cover_cards(cov, lambda P: 0.028 + 0 * P[:, 0], spacing=0.0098, seed=25, over=0.004),
        edge_cards(cov, spacing=0.0058, length=0.013, seed=26, over=0.004),
    ]
    return Style("tonsure", "hair", cov, flow, thick, fine_layers(per=190.0, seg=0.025), cards, edge=0.0022, jitter=0.003, rough=0.5)


def all_hair():
    return [hair_short(), hair_cropped(), hair_long(), hair_balding(), hair_bowl(), hair_curly(), hair_braid(), hair_tonsure()]


# ---------------------------------------------------------------------------------------------
# Общие слои лент.

def edge_cards(cov, spacing=0.006, length=0.014, width=0.008, tiles=("wisp", "short_wavy"), seed=12, over=0.007,
               band=(-0.001, 0.003, 0.016, 0.006), lift=(0.0, 0.0008), flow=None, segs=2, min_len=0.005, region=None):
    """Редкие короткие пряди у самой линии роста: край идёт кончиками прядей, а не контуром.
    region(P) — где край виден (у бороды — не под челюстью)."""
    reg = region or (lambda P: 1.0)
    return Cards(roots=lambda P: sm(band[0], band[1], cov(P)) * sm(band[2], band[3], cov(P)) * reg(P), spacing=spacing,
                 length=lambda P: length + 0 * P[:, 0], tiles=tiles, width=width, segs=segs, lift=lift,
                 lift_jitter=0.0004, cut=lambda P: cov(P) + over, twist=0.15, seed=seed, flow=flow, min_len=min_len)


def cover_cards(cov, length, spacing=0.0085, width=0.011, tiles=("short_dense", "short_wavy"), seed=11, over=0.006,
                lift=(-0.0004, 0.0016), segs=3, region=None, flow=None, twist=0.15, min_len=0.008):
    """Пряди поверх основы, прижатые к голове: объём и неровный силуэт."""
    w = (lambda P: sm(0.0, 0.01, cov(P)) * region(P)) if region is not None else (lambda P: sm(0.0, 0.01, cov(P)))
    return Cards(roots=w, spacing=spacing, length=length, tiles=tiles, width=width, segs=segs, lift=lift,
                 lift_jitter=0.0008, cut=lambda P: cov(P) + over, twist=twist, seed=seed, flow=flow, min_len=min_len)


def hang_cards(roots, length, spacing=0.008, width=0.012, tiles=("beard_short", "beard_long"), seed=23, gravity=0.85,
               clear=None, steer=None, segs=4, lift=(0.0008, 0.003), cut=None, twist=0.4, flow=None, hug_until=None, face=None,
               slide=False, fall=None, lift_jitter=0.0008):
    """Свисающие пряди (с низа челюсти, концы бороды, длинные волосы): двусторонние, видны всегда."""
    if clear is None:
        clear = lambda P: 0.004 + 0.012 * sm(1.52, 1.47, P[:, 1]) + 0.03 * sm(1.47, 1.40, P[:, 1])
    return Cards(roots=roots, spacing=spacing, length=length, tiles=tiles, width=width, segs=segs, lift=lift,
                 lift_jitter=lift_jitter, hug_until=hug_until or (lambda P: np.zeros(len(P), bool)),
                 gravity=lambda f, P: gravity + 0 * f, cut=cut or (lambda P: P[:, 1] - 1.2), twist=twist, drape=True,
                 seed=seed, clear=clear, steer=steer, flow=flow, face=face, slide=slide, fall=fall)


# ---------------------------------------------------------------------------------------------
# Бороды.

def jaw_under(P, N, y_top=1.565, front=-0.035):
    """Низ челюсти и подбородка (кожа смотрит вниз или вперёд-вниз): отсюда свисает борода."""
    return sm(y_top, y_top - 0.02, P[:, 1]) * sm(front, front - 0.02, P[:, 2]) * sm(0.15, -0.35, N[:, 1])


# Борода свисает с челюсти вниз и чуть вперёд, а не ложится на горло.
BEARD_FALL = (0.0, -1.0, -0.35)


def beard_clear(drop=0.03, base=0.004):
    """Зазор свисающей бороды от кожи: под челюстью борода быстро отходит от шеи (между бородой
    и горлом — тень, как у настоящей), ниже — над одеждой на груди."""
    def f(P):
        y = P[:, 1]
        cloth = 0.004 + 0.012 * sm(1.52, 1.47, y) + 0.03 * sm(1.47, 1.40, y)
        return np.maximum(cloth, base + drop * sm(1.556, 1.505, y))
    return f


def beard_style(name, area, moustache=None, thick_cheek=0.0034, thick_chin=0.0055, hang=0.0, hang_jaw=None, pointed=None,
                cover_len=(0.02, 0.012), sheet="beards_a", curl=0.35, tiles_cover=("beard_short", "curly"),
                tiles_hang=("beard_short", "beard_long"), hang_spacing=0.0058, gravity=0.85, lip_cards=True, seed=0,
                drop=0.03, hang_lift=(0.001, 0.009), cover_spacing=0.0085):
    """Борода: area — область (м, > 0 внутри), moustache — область усов или None, hang — на сколько свисает
    с подбородка (м), hang_jaw — с боков челюсти (по умолчанию половина), pointed — точка, к которой сходятся
    концы (клин), drop — насколько борода внизу отходит от шеи (м)."""
    def cov(P):
        c = area(P)
        return np.maximum(c, moustache(P)) if moustache is not None else c
    thick = lambda r: thick_cheek + (thick_chin - thick_cheek) * sm(1.6, 1.53, r[:, 1])
    flow = beard_moustache_flow(seed=5 + seed) if moustache is not None else beard_flow(seed=5 + seed)
    cards = [
        cover_cards(area, lambda P: cover_len[0] + cover_len[1] * sm(1.6, 1.55, P[:, 1]), spacing=cover_spacing, width=0.0105,
                    tiles=tiles_cover, seed=21 + seed, over=0.004, lift=(0.0008, 0.004), segs=2),
        edge_cards(area, spacing=0.0072, length=0.011, width=0.007, tiles=("wisp", "beard_short"), seed=24 + seed,
                   over=0.004, band=(-0.001, 0.002, 0.009, 0.003),
                   region=lambda P: sm(1.53, 1.55, P[:, 1]) * sm(1.0, 1.3, face_dist(P, MOUTH, 0.04, 0.02))),
    ]
    if hang:
        hj = hang * 0.55 if hang_jaw is None else hang_jaw
        steer = None
        if pointed is not None:
            tgt = np.asarray(pointed, float)
            steer = lambda P: (unit(tgt - P), 0.55 * sm(P[:, 1].max() * 0 + 1.56, 1.5, P[:, 1]))
        # Свисающая часть: от низа челюсти и подбородка падает вниз-вперёд и отходит от шеи
        # (beard_clear), слои лент на разной высоте над кожей дают объём.
        cards.append(hang_cards(lambda P, N: sm(0.0, 0.004, area(P)) * jaw_under(P, N),
                                lambda P: hj + (hang - hj) * sm(0.045, 0.0, np.abs(P[:, 0])), spacing=hang_spacing,
                                width=0.014 if hang < 0.06 else 0.018, tiles=tiles_hang, seed=23 + seed, gravity=gravity,
                                steer=steer, segs=4 if hang < 0.06 else 6, clear=beard_clear(drop), lift=hang_lift,
                                lift_jitter=0.0015, slide=True, fall=BEARD_FALL))
    if moustache is not None and lip_cards:
        cards.append(Cards(roots=lambda P: sm(0.0, 0.003, moustache(P)), spacing=0.0055,
                           length=lambda P: 0.015 + 0.006 * sm(0.0, 0.03, np.abs(P[:, 0])), tiles=("beard_short",),
                           width=0.007, segs=3, lift=(0.0015, 0.0035), lift_jitter=0.0006, twist=0.2, seed=22 + seed,
                           flow=moustache_flow(seed=6 + seed), cut=lambda P: cov(P) + 0.004))
    return Style(name, "beard", cov, flow, thick, beard_layers(curl=curl), cards, edge=0.0025, jitter=0.0035,
                 rough=0.55, keep_pad=0.007, sheet=sheet)


def beard_short():
    """Короткая подстриженная борода с усами: ровно по челюсти, на подбородке чуть длиннее."""
    return beard_style("short", lambda P: beard_area(P, neck=1.522, mouth="open", cheek=0.003), lambda P: moustache_area(P, droop=0.0),
                       thick_cheek=0.0022, thick_chin=0.0034, hang=0.016, hang_jaw=0.01, cover_len=(0.012, 0.006),
                       sheet="beards_a", curl=0.4, lip_cards=False, seed=1, drop=0.012, hang_lift=(0.001, 0.005),
                       hang_spacing=0.0062)


def beard_full():
    """Полная борода: щёки, челюсть и шея, свисает с подбородка на 3 см."""
    return beard_style("full", lambda P: beard_area(P, neck=1.528, mouth="full"), lambda P: moustache_area(P, droop=0.2),
                       hang=0.045, sheet="beards_a", seed=0, hang_spacing=0.005)


def beard_long():
    """Длинная борода до груди (у старцев, священников и знати)."""
    return beard_style("long", lambda P: beard_area(P, neck=1.528, mouth="full"), lambda P: moustache_area(P, droop=0.35),
                       thick_chin=0.0065, hang=0.14, hang_jaw=0.085, tiles_hang=("beard_long", "wavy"), hang_spacing=0.0052,
                       gravity=0.92, sheet="beards_b", curl=0.25, seed=2, drop=0.035, hang_lift=(0.001, 0.012))


def beard_pointed():
    """Клином: концы сходятся к точке под подбородком."""
    return beard_style("pointed", lambda P: beard_area(P, neck=1.528, mouth="full", cheek=0.004), lambda P: moustache_area(P, droop=0.25),
                       hang=0.08, hang_jaw=0.035, pointed=(0.0, 1.43, -0.175), tiles_hang=("beard_long", "beard_short"),
                       sheet="beards_b", seed=3, hang_spacing=0.0054, gravity=0.6)


def goatee_area(P):
    ax, y = np.abs(P[:, 0]), P[:, 1]
    # Клочок на подбородке: шире у губы, книзу сужается.
    chin = np.minimum(0.024 - ax - 0.3 * np.maximum(1.545 - y, 0), 1.556 - y)
    return np.minimum(beard_area(P, neck=1.508, mouth="open"), chin * 0.8)


def beard_goatee():
    """Бородка: усы и клочок на подбородке."""
    return beard_style("goatee", goatee_area, lambda P: moustache_area(P, droop=0.15, width=0.034), thick_cheek=0.0022, thick_chin=0.003,
                       hang=0.018, hang_jaw=0.006, pointed=(0.0, 1.48, -0.15), cover_len=(0.012, 0.004), sheet="beards_c", seed=4)


def moustache_style(name, droop, width, length, hang_ends=0.0, sheet="beards_c", seed=0):
    area = lambda P: moustache_area(P, droop=droop, width=width)
    flow = moustache_flow(seed=6 + seed)
    thick = lambda r: 0.0016 + 0 * r[:, 0]
    cards = [
        Cards(roots=lambda P: sm(0.0, 0.003, area(P)), spacing=0.005,
              length=lambda P: length + length * 0.3 * sm(0.012, 0.03, np.abs(P[:, 0])), tiles=("beard_short",),
              width=0.007, segs=3, lift=(0.0012, 0.003), lift_jitter=0.0006, twist=0.2, seed=22 + seed,
              cut=lambda P: area(P) + 0.004),
        edge_cards(area, spacing=0.0055, length=0.008, width=0.005, tiles=("wisp", "beard_short"), seed=24 + seed,
                   over=0.003, band=(-0.0008, 0.0015, 0.006, 0.002), flow=flow),
    ]
    if hang_ends:
        # Концы усов свисают мимо углов рта: от уголка губ — вниз по коже.
        # Над губой прижаты к коже, ниже угла рта висят свободно (не ложатся на щёку).
        corner = lambda P: sm(0.0, 0.002, area(P)) * sm(0.017, 0.023, np.abs(P[:, 0])) * sm(0.036, 0.03, np.abs(P[:, 0]))
        cards.append(Cards(roots=corner, spacing=0.0034, length=lambda P: hang_ends + 0 * P[:, 0], tiles=("beard_long", "straight_b"),
                           width=0.008, segs=5, lift=(0.0015, 0.0035), lift_jitter=0.0006, twist=0.3, seed=27 + seed,
                           hug_until=lambda P: P[:, 1] > MOUTH[1] - 0.002, gravity=lambda f, P: 0.75 + 0.25 * sm(0.0, 0.3, f),
                           taper=0.45, cut=lambda P: P[:, 1] - 1.47, clear=lambda P: 0.003 + 0 * P[:, 0], flow=flow))
    return Style(name, "beard", area, flow, thick, beard_layers(per=300.0, seg=0.01, curl=0.2), cards, edge=0.0018,
                 jitter=0.0025, rough=0.55, keep_pad=0.006, sheet=sheet)


def beard_moustache():
    """Усы без бороды."""
    return moustache_style("moustache", droop=0.1, width=0.034, length=0.014, seed=5)


def beard_drooping():
    """Вислые усы: концы спускаются мимо углов рта до подбородка (у степняков и аланов)."""
    return moustache_style("drooping", droop=0.3, width=0.035, length=0.016, hang_ends=0.042, sheet="beards_d", seed=6)


def beard_stubble():
    """Щетина за несколько дней: короткие тёмные штрихи без прядей-лент."""
    def cov(P):
        return np.maximum(beard_area(P, neck=1.507, mouth="open", cheek=0.002), moustache_area(P, droop=0.0))
    # Щетина полупрозрачная (см. hair.build): вдали — ровная тень, поэтому штрихов гуще и они
    # темнее волос — иначе тень выходила едва заметной рыжинкой на коже.
    layers = [dict(per_rad=320.0, seg=0.0022, width=(0.6, 0.95), warp=1.5, warp_freq=120.0, bright=(0.5, 0.9))]
    return Style("stubble", "beard", cov, beard_moustache_flow(seed=9), lambda r: 0.0007 + 0 * r[:, 0], layers, [],
                 edge=0.003, jitter=0.004, fill=0.0, base_dark=0.6, rough=0.6, stubble=0.8, keep_pad=0.006, sheet="beards_d")


def all_beards():
    return [beard_short(), beard_full(), beard_long(), beard_pointed(), beard_goatee(), beard_moustache(), beard_drooping(),
            beard_stubble()]


# ---------------------------------------------------------------------------------------------
# Брови.

def brow_area(P, width=1.0, thick=1.0, inner=0.0, arch=0.0, droop=0.0, join=0.0):
    """Брови: > 0 внутри (м). width — длина (доля), thick — толщина (доля), inner — сдвиг
    внутреннего конца к переносице (м), arch — излом дуги, join — сросшиеся (0..1)."""
    x, y, z = P[:, 0], P[:, 1], P[:, 2]
    out = np.full(len(P), -1.0)
    for s in (-1, 1):
        xb = (x - s * 0.033) * s  # вдоль брови: < 0 к переносице, > 0 к виску
        yc = 1.664 + (0.004 + arch * 0.003) * np.cos(xb / 0.025 * 1.3) - (0.003 + droop * 0.004) * np.maximum(xb - 0.012, 0) / 0.01
        half = (0.0040 - 0.0019 * sm(0.0, 0.026, xb) + 0.0006 * sm(-0.008, -0.018, xb)) * thick
        # Концы: внутренний — в 14 мм от середины лба (inner сдвигает к переносице), скруглённый;
        # внешний — у виска, сходит на нет.
        x_in = -0.019 - inner
        x_out = -0.019 + 0.045 * width
        half = half * np.sqrt(np.clip((xb - x_in) / 0.007, 0, 1)) * np.sqrt(np.clip((x_out - xb) / 0.012, 0, 1))
        d = half - np.abs(y - yc)
        d = np.minimum(d, (xb - x_in) * 0.35)
        d = np.minimum(d, (x_out - xb) * 0.25)
        d = np.minimum(d, (-0.13 - z) * 0.5)
        out = np.maximum(out, d)
    if join:
        yb = 1.6625
        bridge = np.minimum(0.0022 * join - np.abs(y - yb), (0.016 - np.abs(x)) * 0.3)
        bridge = np.minimum(bridge, (-0.14 - z) * 0.5)
        out = np.maximum(out, bridge)
    return out


def brows_style(name, density=1.0, length=0.0075, **area):
    """Брови рисуются только на основе: густая середина из коротких волосков и редкие длинные
    волоски по краю. Ленты на бровях читались штриховкой — их нет (и вершин меньше)."""
    del length
    cov = lambda P: brow_area(P, **area)
    thick = lambda r: 0.0009 + 0 * r[:, 0]
    flow = brow_flow()
    layers = [
        dict(per_rad=230.0 * density, seg=0.0042, width=(0.55, 0.95), warp=0.5, warp_freq=260.0, bright=(0.65, 1.05)),
        dict(per_rad=120.0 * density, seg=0.0065, width=(0.3, 0.65), warp=0.7, warp_freq=180.0, bright=(0.75, 1.2)),
    ]
    return Style(name, "brows", cov, flow, thick, layers, [], edge=0.0009, jitter=0.0011, fill=1.0, base_dark=0.95,
                 rough=0.55, keep_pad=0.004, sheet="brows", gap=0.4)


def all_brows():
    return [
        brows_style("natural"),
        # Густые: шире, ближе к переносице, волоски длиннее.
        brows_style("thick", density=1.35, length=0.009, thick=1.45, width=1.04, inner=0.003),
        # Тонкие: узкие, высокой дугой.
        brows_style("thin", density=0.9, length=0.006, thick=0.55, arch=0.7),
        # Сросшиеся над переносицей.
        brows_style("unibrow", density=1.15, length=0.008, thick=1.15, inner=0.007, join=1.0),
        # Дугой: изогнутые, с опущенным хвостом.
        brows_style("arched", density=1.0, length=0.0075, thick=0.9, arch=1.3, droop=0.6),
    ]


def all_styles():
    return all_hair() + all_beards() + all_brows()
