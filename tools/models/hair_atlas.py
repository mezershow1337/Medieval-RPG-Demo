"""Атлас прядей 2048×2048 для лент-прядей (hair cards) причёсок, бород, усов и бровей.

Каждая плитка атласа — пучок волос: корни сверху, кончики снизу. Волоски рисуются кривыми
со сглаживанием (×2 и уменьшение), у каждого своя длина, толщина, яркость и волна; к кончикам
пряди сходятся в пучки и сужаются — так у ленты чёткие отдельные пряди, а не шум.

На выходе: яркость (серый, цвет даёт игра — Outfit::hair_color), прозрачность и карта
нормалей (каждый волосок — цилиндр поперёк своего направления). Всё рисуется кодом.
"""

import numpy as np

SIZE = 2048
COL = SIZE // 8  # ширина плитки

# Плитки: имя -> (столбец, первая строка, высота в пикселях). Корни — вверху плитки.
TILES = {
    "straight_a": (0, 0, 2048),
    "straight_b": (1, 0, 2048),
    "wavy": (2, 0, 2048),
    "beard_long": (3, 0, 2048),
    "curly": (4, 0, 1024),
    "beard_short": (4, 1024, 1024),
    "short_dense": (5, 0, 1024),
    "short_wavy": (5, 1024, 1024),
    "wisp": (6, 0, 1024),
    "brow": (6, 1024, 1024),
    "braid": (7, 0, 2048),
}


def tile_uv(name, flip=False):
    """Рамка плитки в UV меша (начало внизу слева, как в bake.rasterize): u0, u1, v_корня, v_кончика."""
    c, r, h = TILES[name]
    u0, u1 = c * COL / SIZE, (c + 1) * COL / SIZE
    # Полпикселя запаса по краям, чтобы билинейная выборка не цепляла соседнюю плитку.
    du, dv = 1.0 / SIZE, 1.0 / SIZE
    u0, u1 = u0 + du, u1 - du
    v_root = 1.0 - r / SIZE - dv
    v_tip = 1.0 - (r + h) / SIZE + dv
    if flip:
        u0, u1 = u1, u0
    return u0, u1, v_root, v_tip


def _smooth(e0, e1, x):
    t = np.clip((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3 - 2 * t)


class Canvas:
    """Холст плитки с увеличением ss: яркость, прозрачность и нормаль, наложение «поверх»."""

    def __init__(self, w, h, ss):
        self.w, self.h, self.ss = w * ss, h * ss, ss
        self.L = np.zeros((self.h, self.w), np.float32)
        self.A = np.zeros((self.h, self.w), np.float32)
        self.N = np.zeros((self.h, self.w, 3), np.float32)
        self.N[..., 2] = 1.0

    def strand(self, xs, ys, hw, lum):
        """Волосок-кривая: xs (n,) по строкам ys (n,) (целые строки холста, по возрастанию),
        полутолщина hw (n,) и яркость lum (n,) в каждой строке — всё в пикселях холста."""
        if len(ys) < 2:
            return
        dx = np.gradient(xs)
        inv = 1.0 / np.sqrt(1.0 + dx * dx)  # перпендикуляр к волоску короче горизонтали
        lo = int(max(0, np.floor((xs - hw).min()) - 2))
        hi = int(min(self.w, np.ceil((xs + hw).max()) + 3))
        if hi <= lo:
            return
        X = np.arange(lo, hi, dtype=np.float32)[None, :] + 0.5
        d = (X - xs[:, None]) * inv[:, None]  # поперёк волоска, со знаком
        cov = np.clip(hw[:, None] - np.abs(d) + 0.5, 0.0, 1.0)
        s = np.clip(d / np.maximum(hw[:, None], 0.3), -1.0, 1.0)
        shade = lum[:, None] * (1.0 - 0.28 * s * s)
        # Нормаль цилиндра: наклон поперёк волоска (в координатах картинки y вниз).
        ax, ay = inv, -dx * inv  # единичный вектор поперёк (повёрнутое направление волоска)
        nx = s * ax[:, None]
        ny = s * ay[:, None]
        nz = np.sqrt(np.clip(1.0 - s * s, 0.0, 1.0)) + 0.35
        nl = np.sqrt(nx * nx + ny * ny + nz * nz)
        rows = ys.astype(int)
        L = self.L[rows, lo:hi]
        A = self.A[rows, lo:hi]
        N = self.N[rows, lo:hi]
        self.L[rows, lo:hi] = cov * shade + (1 - cov) * L
        self.A[rows, lo:hi] = cov + (1 - cov) * A
        n = np.stack([nx / nl, -ny / nl, nz / nl], -1)  # y картинки вниз -> касательная +y вверх
        self.N[rows, lo:hi] = cov[..., None] * n + (1 - cov[..., None]) * N

    def result(self):
        """Уменьшение до плитки: яркость — средняя по закрытым волосками точкам."""
        ss = self.ss
        h, w = self.h // ss, self.w // ss

        def down(a):
            return a.reshape(h, ss, w, ss, *a.shape[2:]).mean(axis=(1, 3))
        A = down(self.A)
        L = down(self.L * self.A) / np.maximum(A, 1e-4)
        N = down(self.N * self.A[..., None]) + (1 - A)[..., None] * np.array([0, 0, 1.0])
        N /= np.maximum(np.linalg.norm(N, axis=-1, keepdims=True), 1e-6)
        return L, A, N


def _smooth_noise(rng, n, width):
    """Гладкий шум длины n (среднее 0, размах ~1) — гауссово сглаживание белого шума."""
    if n < 2:
        return np.zeros(n)
    w = max(int(width), 1)
    k = np.exp(-0.5 * (np.arange(-3 * w, 3 * w + 1) / w) ** 2)
    x = np.convolve(rng.normal(0, 1, n + 6 * w), k / k.sum(), mode="same")[3 * w:3 * w + n]
    return x / max(x.std(), 1e-6)


def clump_tile(w, h, rng, n=60, length=(0.72, 1.0), width=(1.1, 1.9), nclumps=5, clump=0.65,
               wave=0.0, wavelen=(0.25, 0.6), curl=0.0, curl_len=(0.06, 0.1), kink=0.0,
               root_dark=0.9, tip_light=0.1, taper=0.35, root_fade=0.05, root_spread=0.12, spread=0.42, bright=(0.72, 1.18), ss=2):
    """Пучок волос. width — полутолщина волоска у корня в пикселях плитки.

    Корни разбросаны по первым root_spread высоты плитки и проявляются постепенно
    (root_fade): начало ленты уходит в основу без прямой кромки поперёк."""
    cv = Canvas(w, h, ss)
    W, H = cv.w, cv.h
    margin = (0.08 + 1.2 * curl) * W
    centers = np.sort(W / 2 + rng.uniform(-1, 1, nclumps) * (W / 2 - margin * 1.6))
    order = rng.permutation(n)
    depth = rng.uniform(0, 1, n)
    for k in np.argsort(depth):
        # Гуще к середине плитки: края ленты редкие, без прямой кромки вдоль.
        x0 = np.clip(W / 2 + rng.normal(0, spread) * (W / 2 - margin), margin, W - margin)
        c = centers[np.argmin(np.abs(centers - x0))] + rng.normal(0, 0.03 * W)
        e = rng.uniform(*length)
        y_end = int(e * H) - 1
        y0 = int(rng.uniform(0, root_spread) * H * rng.uniform(0.3, 1.0))
        ys = np.arange(y0, y_end)
        if len(ys) < 4:
            continue
        t = ys / H
        u = t / e
        pull = clump * (u ** 1.6) * rng.uniform(0.7, 1.15)
        xs = x0 + (c - x0) * pull
        if wave:
            lam = rng.uniform(*wavelen)
            xs = xs + wave * W * rng.uniform(0.5, 1.0) * np.sin(2 * np.pi * t / lam + rng.uniform(0, 6.3)) * (0.3 + 0.7 * u)
        phase = np.zeros_like(t)
        if curl:
            lam = rng.uniform(*curl_len)
            ph0 = rng.uniform(0, 6.3)
            # Шаг завитка и размах у каждого волоска свои и понемногу плывут вдоль него.
            drift = np.cumsum(_smooth_noise(rng, len(t), len(t) / 6)) / len(t) * 2.0
            phase = 2 * np.pi * (t / lam + drift) + ph0
            amp = curl * W * rng.uniform(0.6, 1.25) * (1 + 0.35 * _smooth_noise(rng, len(t), len(t) / 5))
            xs = xs + amp * np.sin(phase) * (0.6 + 0.4 * u)
        if kink:
            # Неровная волна жёстких волос бороды (сглаженное блуждание, без изломов).
            walk = np.cumsum(_smooth_noise(rng, len(t), H / 45.0))
            walk -= np.linspace(0, walk[-1], len(walk))
            xs = xs + kink * W * walk / max(np.abs(walk).max(), 1e-6) * 0.06
        # Сужение к кончику.
        hw = rng.uniform(*width) * ss * np.clip((1 - u) / taper, 0, 1) ** 0.6
        hw = np.maximum(hw, 0.0)
        b = rng.uniform(*bright)
        lum = b * (root_dark + (1 - root_dark) * _smooth(0.0, 0.45, u)) * (1 + tip_light * _smooth(0.55, 1.0, u)) * (0.78 + 0.22 * depth[k])
        if curl:
            lum = lum * (0.78 + 0.22 * np.cos(phase))
        if root_fade:
            hw = hw * _smooth(y0 / H / e, y0 / H / e + root_fade, u)
        xs = np.clip(xs, 2, W - 3)
        cv.strand(xs.astype(np.float32), ys, hw.astype(np.float32), lum.astype(np.float32))
    del order
    return cv.result()


def braid_tile(w, h, rng, periods=9, ss=2):
    """Коса из трёх прядей: наклонные доли поочерёдно слева и справа, в каждой — волоски вдоль доли."""
    cv = Canvas(w, h, ss)
    W, H = cv.w, cv.h
    p = H / periods
    lobes = int(periods * 2) + 2
    for i in range(-1, lobes):
        side = 1 if i % 2 == 0 else -1
        yc = i * p / 2
        for _ in range(44):
            off = rng.uniform(-0.5, 0.5)
            # Волосок доли: от края косы к середине и вниз, по дуге.
            u = np.linspace(0, 1, 160)
            lens = np.sin(np.pi * np.clip(u * 0.9 + 0.05, 0, 1)) ** 0.3  # волоски доли чуть сходятся к её концам
            x = W / 2 + side * (0.46 * W) * (1 - u) * (1 - 0.15 * u) - side * 0.04 * W * u
            y = yc - 0.55 * p + u * 1.0 * p + off * 0.62 * p * lens
            x = x + off * 0.08 * W * side * lens
            ys = np.arange(int(np.ceil(max(y.min(), 0))), int(min(y.max(), H - 1)))
            if len(ys) < 2:
                continue
            xs = np.interp(ys, y, x)
            uu = np.interp(ys, y, u)
            hw = rng.uniform(1.1, 1.7) * ss * np.clip(np.sin(np.pi * np.clip(uu, 0, 1)) * 4.0, 0.3, 1.0)
            # Концы доли уходят под соседние — там темнее.
            lum = rng.uniform(0.8, 1.15) * (0.45 + 0.55 * np.sin(np.pi * np.clip(uu, 0, 1)) ** 0.6) * (0.85 + 0.15 * (0.5 - abs(off)) * 2)
            cv.strand(xs.astype(np.float32), ys, hw.astype(np.float32), lum.astype(np.float32))
    L, A, N = cv.result()
    # Края косы чуть округлее (не обрубленные).
    X = (np.arange(w) + 0.5) / w
    A = A * _smooth(0.0, 0.06, X)[None, :] * _smooth(1.0, 0.94, X)[None, :]
    return L, A, N


def build(fast=False):
    """Атлас: яркость (H,W), прозрачность (H,W), нормаль (H,W,3) в [0,1]."""
    size = SIZE // 2 if fast else SIZE
    k = size / SIZE
    L = np.full((size, size), 0.7, np.float32)
    A = np.zeros((size, size), np.float32)
    N = np.zeros((size, size, 3), np.float32)
    N[..., 2] = 1.0
    rng = np.random.default_rng(510)
    specs = {
        "straight_a": dict(n=120, width=(1.2, 2.0), nclumps=6, clump=0.6, wave=0.006),
        "straight_b": dict(n=90, width=(1.3, 2.1), nclumps=4, clump=0.75, wave=0.01, length=(0.6, 1.0)),
        "wavy": dict(n=105, width=(1.2, 2.0), nclumps=5, clump=0.55, wave=0.05, wavelen=(0.18, 0.3)),
        "beard_long": dict(n=120, width=(1.2, 2.0), nclumps=6, clump=0.6, wave=0.03, wavelen=(0.12, 0.22), kink=1.0, bright=(0.65, 1.25), root_dark=0.82),
        "curly": dict(n=80, width=(1.3, 2.1), nclumps=5, clump=0.35, curl=0.075, curl_len=(0.08, 0.13), length=(0.6, 1.0), root_dark=0.82),
        "beard_short": dict(n=110, width=(1.2, 2.0), nclumps=6, clump=0.5, wave=0.04, wavelen=(0.15, 0.3), kink=1.2, bright=(0.65, 1.25), root_dark=0.82, length=(0.6, 1.0)),
        "short_dense": dict(n=130, width=(1.3, 2.1), nclumps=7, clump=0.5, wave=0.008, length=(0.65, 1.0)),
        "short_wavy": dict(n=110, width=(1.3, 2.1), nclumps=6, clump=0.5, wave=0.045, wavelen=(0.3, 0.5), length=(0.6, 1.0)),
        "wisp": dict(n=18, width=(0.9, 1.4), nclumps=2, clump=0.5, wave=0.03, length=(0.5, 1.0), root_dark=0.85),
        "brow": dict(n=46, width=(1.5, 2.4), nclumps=4, clump=0.25, wave=0.02, length=(0.35, 0.95), taper=0.8, root_dark=0.8, tip_light=0.05),
    }
    for name, (c, r, h) in TILES.items():
        x0, y0, th = int(c * COL * k), int(r * k), int(h * k)
        tw = int(COL * k)
        if name == "braid":
            l, a, n = braid_tile(tw, th, rng)
        else:
            sp = dict(specs[name])
            sp["width"] = tuple(v * k for v in sp["width"]) if fast else sp["width"]
            l, a, n = clump_tile(tw, th, rng, **sp)
        L[y0:y0 + th, x0:x0 + tw] = l
        A[y0:y0 + th, x0:x0 + tw] = a
        N[y0:y0 + th, x0:x0 + tw] = n
    # Средняя яркость волосков ~0,9, как у прежних текстур: оттенок задаёт игра (цвет волос),
    # и тёмные волосы не уходят в чёрный.
    L = L * 1.3
    # Яркость под прозрачными местами — как у соседних волосков (мип-уровни не темнеют по краям).
    L = _bleed(L, A)
    return np.clip(L, 0, 1), np.clip(A, 0, 1), N * 0.5 + 0.5


def _bleed(L, A, steps=12):
    out = L.copy()
    w = (A > 0.05).astype(np.float32)
    acc, cnt = out * w, w.copy()
    for _ in range(steps):
        acc = (acc + np.roll(acc, 1, 0) + np.roll(acc, -1, 0) + np.roll(acc, 1, 1) + np.roll(acc, -1, 1)) / 5
        cnt = (cnt + np.roll(cnt, 1, 0) + np.roll(cnt, -1, 0) + np.roll(cnt, 1, 1) + np.roll(cnt, -1, 1)) / 5
    fill = acc / np.maximum(cnt, 1e-6)
    return np.where(A > 0.05, out, np.where(cnt > 1e-4, fill, 0.7))


if __name__ == "__main__":
    import sys
    import time

    from PIL import Image
    t = time.time()
    L, A, N = build(fast="--fast" in sys.argv)
    print(f"атлас за {time.time() - t:.1f} с")
    out = sys.argv[1] if len(sys.argv) > 1 and not sys.argv[1].startswith("--") else "/tmp/hair_atlas"
    Image.fromarray((np.stack([L, A], -1) * 255 + 0.5).astype(np.uint8), "LA").save(out + "_la.png")
    Image.fromarray((N * 255 + 0.5).astype(np.uint8)).save(out + "_n.png")
    # Для глаз: прядь на тёмном фоне.
    vis = (L * A + 0.15 * (1 - A))
    Image.fromarray((np.clip(vis, 0, 1) * 255).astype(np.uint8)).save(out + "_vis.png")
