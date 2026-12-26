"""Обрезает карточки листвы деревьев по рисунку: пустые прозрачные углы видеокарта больше не рисует.

Листва дерева — прямоугольные карточки с картинкой веток из атласа, и две трети каждой прозрачны.
Прозрачная точка стоит почти столько же, сколько лист: её надо растеризовать, прочитать атлас и
отбросить, а таких слоёв в кроне десяток, и ещё столько же в картах теней. Здесь вместо
прямоугольника вокруг веток строится выпуклый многоугольник, который вмещает все непрозрачные точки
на всех мипах, где карточка этого LOD видна: рисунок не меняется ни на точку.

Положение, нормаль, развёртка и покачивание новых вершин берутся с прежних двух треугольников карточки.
У ели карточки не плоские, и там многоугольник ещё разрезан по прежней диагонали. Карточку с самой
высокой вершиной не трогаем: по ней игра считает рост дерева (vegetation.rs).

    python3 tools/vegetation/trim_cards.py assets [модель...]

Запускать после скриптов, которые собирают модели и атласы. Обрезанные карточки пропускаются.
"""
import json
import struct
import sys
from pathlib import Path

import numpy as np
from PIL import Image

ATLAS = {"pine": "pine", "oak": "broadleaf", "juniper": "scale", "cypress": "scale", "fig": "broadleaf", "shrub": "broadleaf", "fir": "bough"}
# Порог прозрачности материала — 0,45 (vegetation.rs); запас — на сжатие картинки.
CUTOFF = 0.45
MARGIN = 0.03
# LOD: до какого мипа карточка видна и сколько у неё будет углов. Вблизи карточки крупные, и лишняя
# вершина окупается; вдали — нет. У ели карточек вчетверо больше, чем у других, и они мельче.
LEVELS = {"lod0_leaf": 6, "lod1_leaf": 8, "imp": 8}
CORNERS = {"lod0_leaf": 6, "lod1_leaf": 4, "imp": 8}
FIR_CORNERS = 4

TYPES = {5126: "<f4", 5123: "<u2", 5125: "<u4", 5121: "u1"}
WIDTH = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}
GRID = 96  # точек сетки на сторону карточки там, где мип мельче
ANGLES = 48  # направлений, в которых пробуем вести рёбра


# ---------- glb ----------

def read_glb(path):
    b = path.read_bytes()
    n = struct.unpack("<I", b[12:16])[0]
    return json.loads(b[20 : 20 + n]), b[20 + n + 8 :]


def accessor(doc, data, i):
    a = doc["accessors"][i]
    v = doc["bufferViews"][a["bufferView"]]
    dt = np.dtype(TYPES[a["componentType"]])
    w = WIDTH[a["type"]]
    at = v.get("byteOffset", 0) + a.get("byteOffset", 0)
    step = v.get("byteStride", 0) or dt.itemsize * w
    raw = np.frombuffer(data, np.uint8, step * (a["count"] - 1) + dt.itemsize * w, at)
    rows = np.lib.stride_tricks.as_strided(raw, (a["count"], dt.itemsize * w), (step, 1))
    return np.ascontiguousarray(rows).view(dt).reshape(a["count"], w).copy()


def write_glb(path, doc, data, changed):
    """`changed` — новые данные по номеру описания; остальное переписывается как есть."""
    out = bytearray()
    views = []
    for i, a in enumerate(doc["accessors"]):
        x = changed.get(i)
        if x is None:
            x = accessor(doc, data, i)
        dt = x.dtype
        while len(out) % 4:
            out.append(0)
        view = {"buffer": 0, "byteOffset": len(out), "byteLength": x.nbytes}
        old = doc["bufferViews"][a["bufferView"]]
        if "target" in old:
            view["target"] = old["target"]
        views.append(view)
        out += x.tobytes()
        a["bufferView"] = len(views) - 1
        a.pop("byteOffset", None)
        a["count"] = len(x)
        a["componentType"] = next(k for k, t in TYPES.items() if np.dtype(t) == dt)
        for k, f in (("min", np.min), ("max", np.max)):
            if k in a:
                a[k] = [float(v) if dt.kind == "f" else int(v) for v in f(x, axis=0)]
    # Картинок внутри этих моделей нет: всё, на что ссылается файл, — описанные выше массивы.
    assert not doc.get("images"), "в модели есть вложенные картинки"
    doc["bufferViews"] = views
    while len(out) % 4:
        out.append(0)
    doc["buffers"] = [{"byteLength": len(out)}]
    j = json.dumps(doc, separators=(",", ":"), ensure_ascii=False).encode()
    j += b" " * (-len(j) % 4)
    head = struct.pack("<III", 0x46546C67, 2, 12 + 8 + len(j) + 8 + len(out))
    path.write_bytes(head + struct.pack("<II", len(j), 0x4E4F534A) + j + struct.pack("<II", len(out), 0x004E4942) + bytes(out))


# ---------- картинка ----------

def alpha_mips(path):
    """Мипы альфы — как в игре: на каждом альфа усилена так, чтобы доля непрозрачного не менялась
    (`keep_alpha_coverage` в vegetation.rs)."""
    a = np.asarray(Image.open(path).convert("RGBA"))[..., 3].astype(np.float32)
    mips = [a]
    while mips[-1].shape[0] > 1:
        x = mips[-1]
        mips.append(np.floor((x[0::2, 0::2] + x[1::2, 0::2] + x[0::2, 1::2] + x[1::2, 1::2] + 2) / 4))
    want = (a / 255 > CUTOFF).mean()
    out = [a]
    for x in mips[1:]:
        lo, hi = 0.5, 4.0
        for _ in range(12):
            mid = (lo + hi) / 2
            if (x / 255 * mid > CUTOFF).mean() < want:
                lo = mid
            else:
                hi = mid
        out.append(np.floor(np.minimum(x * hi, 255)))
    return out


def sample(m, u, v):
    n = m.shape[0]
    x, y = u * n - 0.5, v * n - 0.5
    x0, y0 = np.floor(x).astype(int), np.floor(y).astype(int)
    fx, fy = x - x0, y - y0
    at = lambda i, j: m[np.mod(j, n), np.mod(i, n)]
    return (at(x0, y0) * (1 - fx) + at(x0 + 1, y0) * fx) * (1 - fy) + (at(x0, y0 + 1) * (1 - fx) + at(x0 + 1, y0 + 1) * fx) * fy


def solid_points(mips, rect, last):
    """Точки карточки (доли 0..1), где хоть на одном мипе до `last` выборка бывает непрозрачной."""
    u0, v0, u1, v1 = rect
    limit = (CUTOFF - MARGIN) * 255
    pts = []
    s = (np.arange(GRID) + 0.5) / GRID
    gx, gy = np.meshgrid(s, s)
    for m in mips[: last + 1]:
        n = m.shape[0]
        if (u1 - u0) * n > GRID or (v1 - v0) * n > GRID:
            # Тексель виден там, куда дотягивается его выборка: на полтекселя за край.
            x0, x1 = max(int(u0 * n) - 1, 0), min(int(np.ceil(u1 * n)) + 1, n)
            y0, y1 = max(int(v0 * n) - 1, 0), min(int(np.ceil(v1 * n)) + 1, n)
            ys, xs = np.nonzero(m[y0:y1, x0:x1] > limit)
            for dx in (-0.5, 1.5):
                for dy in (-0.5, 1.5):
                    pts.append(np.stack([((xs + x0 + dx) / n - u0) / (u1 - u0), ((ys + y0 + dy) / n - v0) / (v1 - v0)], 1))
        else:
            on = sample(m, u0 + (u1 - u0) * gx, v0 + (v1 - v0) * gy) > limit
            h = 0.5 / GRID
            for dx in (-h, h):
                for dy in (-h, h):
                    pts.append(np.stack([gx[on] + dx, gy[on] + dy], 1))
    p = np.concatenate(pts)
    return np.clip(p[((p > -0.02) & (p < 1.02)).all(1)], 0, 1)


# ---------- многоугольник ----------

def hull(p):
    p = np.unique(p.round(5), axis=0)
    if len(p) < 3:
        return p
    p = p[np.lexsort((p[:, 1], p[:, 0]))]

    def half(q):
        h = []
        for a in q:
            while len(h) > 1 and (h[-1][0] - h[-2][0]) * (a[1] - h[-2][1]) - (h[-1][1] - h[-2][1]) * (a[0] - h[-2][0]) <= 0:
                h.pop()
            h.append(a)
        return h

    lo, up = half(p), half(p[::-1])
    return np.array(lo[:-1] + up[:-1])


def area(p):
    x, y = p[:, 0], p[:, 1]
    return abs(np.dot(x, np.roll(y, -1)) - np.dot(y, np.roll(x, -1))) / 2


def frame(h):
    """Четырёхугольник наименьшей площади вокруг `h` с углами внутри карточки."""
    from itertools import combinations

    ang = np.arange(ANGLES) * 2 * np.pi / ANGLES
    nr = np.stack([np.cos(ang), np.sin(ang)], 1)
    c = np.array(list(combinations(range(ANGLES), 4)))
    gap = np.diff(np.concatenate([c, c[:, :1] + ANGLES], 1), axis=1)
    c = c[(gap < ANGLES // 2).all(1) & (gap > 1).all(1)]
    far = (h @ nr.T).max(0)
    co, si = nr[:, 0], nr[:, 1]
    det = co[:, None] * si[None, :] - si[:, None] * co[None, :]
    det = np.where(abs(det) < 1e-9, np.nan, det)
    x = (far[:, None] * si[None, :] - far[None, :] * si[:, None]) / det
    y = (far[None, :] * co[:, None] - far[:, None] * co[None, :]) / det
    vx, vy = x[c, np.roll(c, -1, 1)], y[c, np.roll(c, -1, 1)]
    eps = 1e-4
    ok = ((vx > -eps) & (vx < 1 + eps) & (vy > -eps) & (vy < 1 + eps)).all(1)
    if not ok.any():
        return None
    vx, vy = vx[ok], vy[ok]
    s = abs((vx * np.roll(vy, -1, 1) - vy * np.roll(vx, -1, 1)).sum(1)) / 2
    b = s.argmin()
    return np.clip(np.stack([vx[b], vy[b]], 1), 0, 1)


def chop(p, h):
    """Срезает у выпуклого `p` самый большой угол, пустой от `h`."""
    best = None
    for a in np.linspace(0, 2 * np.pi, 180, endpoint=False):
        n = np.array([np.cos(a), np.sin(a)])
        s = p @ n - (h @ n).max()
        if not 1 <= (s > 1e-9).sum() <= 2:
            continue
        q = []
        for i in range(len(p)):
            j = (i + 1) % len(p)
            if s[i] <= 1e-9:
                q.append(p[i])
            if (s[i] <= 1e-9) != (s[j] <= 1e-9):
                q.append(p[i] + (p[j] - p[i]) * (s[i] / (s[i] - s[j])))
        q = np.array(q)
        gain = (area(p) - area(q)) / (len(q) - len(p) + 1.0001)
        if best is None or gain > best[0]:
            best = (gain, q)
    return best[1] if best and best[0] > 0 else p


def polygon(h, corners):
    """Выпуклый многоугольник вокруг `h`: не больше `corners` углов, все — внутри карточки."""
    lo, hi = h.min(0), h.max(0)
    box = np.array([[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]])
    made = []
    for p in (frame(h), box):
        if p is None:
            continue
        while len(p) < corners:
            q = chop(p, h)
            if len(q) > corners or (len(q) <= len(p) and area(q) >= area(p) - 1e-9):
                break
            p = q
        made.append(p)
    p = min(made, key=area)
    if np.dot(p[:, 0], np.roll(p[:, 1], -1)) - np.dot(p[:, 1], np.roll(p[:, 0], -1)) < 0:
        p = p[::-1]
    return p


def clip(p, a, b, keep):
    """Часть выпуклого `p` по ту сторону прямой a–b, где лежит точка `keep`."""
    n = np.array([b[1] - a[1], a[0] - b[0]])
    if np.dot(keep - a, n) < 0:
        n = -n
    s = (p - a) @ n
    out = []
    for i in range(len(p)):
        j = (i + 1) % len(p)
        if s[i] >= -1e-9:
            out.append(p[i])
        if (s[i] > 1e-9 and s[j] < -1e-9) or (s[i] < -1e-9 and s[j] > 1e-9):
            out.append(p[i] + (p[j] - p[i]) * (s[i] / (s[i] - s[j])))
    return np.array(out).reshape(-1, 2)


# ---------- карточки ----------

def fan(k):
    return [(0, i, i + 1) for i in range(1, k - 1)]


def trim(mesh, index, mips, last, corners, cache, keep_top):
    """Новые вершины и треугольники сетки листвы. `mesh` — массивы по имени."""
    uv, pos = mesh["TEXCOORD_0"].astype(np.float64), mesh["POSITION"].astype(np.float64)
    top = pos[:, 1].argmax() if keep_top else -1
    verts = {k: [] for k in mesh}
    tris = []
    count = 0
    before = after = 0.0
    skipped = 0

    def add(rows, order):
        nonlocal count
        for k in mesh:
            verts[k].append(rows[k])
        tris.append(np.array(order) + count)
        count += len(rows["POSITION"])

    for t in range(0, len(index), 2):
        pair = index[t : t + 2]
        ids = sorted(set(pair.flatten()))
        size = sum(np.linalg.norm(np.cross(pos[q[1]] - pos[q[0]], pos[q[2]] - pos[q[0]])) / 2 for q in pair)
        before += size
        whole = {k: x[ids].astype(np.float64) for k, x in mesh.items()}
        as_is = [[ids.index(i) for i in q] for q in pair]
        lo, hi = uv[ids].min(0), uv[ids].max(0)
        span = np.maximum(hi - lo, 1e-9)
        at = (uv[ids] - lo) / span
        # Только прямоугольные карточки: остальные (уже обрезанные, стебли) остаются как были.
        card = len(pair) == 2 and len(ids) == 4 and len(set(map(tuple, at.round(3)))) == 4 and abs(at - at.round()).max() < 1e-3
        if not card or top in ids:
            add(whole, as_is)
            after += size
            skipped += 1
            continue
        key = tuple(np.concatenate([lo, hi]).round(5))
        if key not in cache:
            cache[key] = polygon(hull(solid_points(mips, key, last)), corners)
        poly = cache[key]
        at = at.round()
        corner = {tuple(c): i for i, c in enumerate(at.astype(int))}
        q = whole["POSITION"]
        bend = np.linalg.norm(q[corner[0, 0]] + q[corner[1, 1]] - q[corner[1, 0]] - q[corner[0, 1]]) / np.linalg.norm(q[corner[1, 1]] - q[corner[0, 0]])
        # Обход — как у прежних треугольников.
        e, f = at[as_is[0][1:]] - at[as_is[0][0]]
        flip = e[0] * f[1] - e[1] * f[0] < 0
        side = [np.linalg.inv(np.concatenate([at[q3], np.ones((3, 1))], 1)) for q3 in as_is]

        def value(p, k):
            """Значения в точках `p` карточки по треугольнику `k` прежней пары."""
            w = np.concatenate([p, np.ones((len(p), 1))], 1) @ side[k]
            return {name: w @ x[as_is[k]] for name, x in whole.items()}

        if bend < 1e-3:
            inside = [(np.concatenate([poly, np.ones((len(poly), 1))], 1) @ s).min(1) for s in side]
            first = inside[0] >= inside[1]
            a, b = value(poly, 0), value(poly, 1)
            rows = {name: np.where(first[:, None], a[name], b[name]) for name in whole}
            parts = [(rows, len(poly))]
        else:
            shared = [i for i in as_is[0] if i in as_is[1]]
            parts = []
            for k in range(2):
                own = next(i for i in as_is[k] if i not in shared)
                piece = clip(poly, at[shared[0]], at[shared[1]], at[own])
                if len(piece) >= 3 and area(piece) > 1e-6:
                    parts.append((value(piece, k), len(piece)))
        for rows, n in parts:
            order = [(a, c, b) if flip else (a, b, c) for a, b, c in fan(n)]
            add(rows, order)
            p = rows["POSITION"]
            after += sum(np.linalg.norm(np.cross(p[b] - p[a], p[c] - p[a])) / 2 for a, b, c in order)

    out = {}
    for k, x in mesh.items():
        v = np.concatenate(verts[k])
        if k == "NORMAL":
            v /= np.maximum(np.linalg.norm(v, axis=1, keepdims=True), 1e-9)
        if x.dtype.kind != "f":
            v = np.clip(v.round(), 0, np.iinfo(x.dtype).max)
        out[k] = v.astype(x.dtype)
    ix = np.concatenate(tris).astype(np.uint32).reshape(-1, 3)
    # Одинаковые вершины половинок у диагонали — одной вершиной.
    rows = np.concatenate([out[k].astype(np.float64).round(6) for k in out], 1)
    _, first, back = np.unique(rows, axis=0, return_index=True, return_inverse=True)
    rank = np.argsort(np.argsort(first))
    ix = rank[back.reshape(-1)][ix]
    keep = np.sort(first)
    return {k: v[keep] for k, v in out.items()}, ix, after / before, skipped


def main():
    root = Path(sys.argv[1] if len(sys.argv) > 1 else "assets")
    only = sys.argv[2:]
    atlases = {}
    for path in sorted((root / "models/vegetation").glob("*.glb")):
        name = path.stem
        kind = name.rsplit("_", 1)[0]
        if kind not in ATLAS or (only and name not in only):
            continue
        doc, data = read_glb(path)
        changed = {}
        for mesh in doc["meshes"]:
            lod = mesh["name"].removeprefix(name + "_")
            if lod not in LEVELS:
                continue
            # У импостора картинка своя.
            pic = f"{name}_imp" if lod == "imp" else f"{ATLAS[kind]}_atlas"
            if pic not in atlases:
                atlases[pic] = (alpha_mips(root / f"textures/vegetation/{pic}.png"), {})
            mips, seen = atlases[pic]
            corners = FIR_CORNERS if kind == "fir" and lod != "imp" else CORNERS[lod]
            prim = mesh["primitives"][0]
            arrays = {k: accessor(doc, data, i) for k, i in prim["attributes"].items()}
            index = accessor(doc, data, prim["indices"]).reshape(-1, 3).astype(np.int64)
            cache = seen.setdefault((LEVELS[lod], corners), {})
            new, ix, share, skipped = trim(arrays, index, mips, LEVELS[lod], corners, cache, lod == "lod0_leaf")
            for k, i in prim["attributes"].items():
                changed[i] = new[k]
            small = len(new["POSITION"]) < 65536
            changed[prim["indices"]] = ix.reshape(-1, 1).astype(np.uint16 if small else np.uint32)
            print(f"{mesh['name']:20s} площадь {share:.2f}, вершин {len(arrays['POSITION'])} → {len(new['POSITION'])}, треугольников {len(index)} → {len(ix)}, не тронуто карточек {skipped}", flush=True)
        write_glb(path, doc, data, changed)


if __name__ == "__main__":
    main()
