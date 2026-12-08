"""Быстрое превью голов с волосами без Blender и без игры: свой программный растеризатор.

Читает готовые glb (люди и волосы), ставит скелет в позу покоя игры, смешивает цели формы и
рисует голову крупным планом: альфа-отсечение, карты нормалей, ключевой и заполняющий свет.
Нужен, чтобы перебирать причёски и бороды за секунды, а не за минуты запуска игры.

    python3 tools/models/preview_hair.py out.png причёска борода брови [цвет] [вид]
    # например: python3 tools/models/preview_hair.py /tmp/p.png hair.bowl beard.full brows.thick 2 q34
Виды: front, q34, side, back, low, top. Цвет — номер в appearance::HAIR_COLORS.
Переменные: W, H (размер), SS (сглаживание, по умолчанию 2), FACE (веса целей «имя=вес,…»).
"""

import io
import json
import os
import struct
import sys

import numpy as np
from PIL import Image

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import externalize_textures  # noqa: E402

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
HAIR_COLORS = [(0.13, 0.1, 0.085), (0.17, 0.11, 0.07), (0.24, 0.155, 0.095), (0.36, 0.2, 0.1), (0.48, 0.36, 0.22),
               (0.7, 0.56, 0.36), (0.52, 0.23, 0.1), (0.42, 0.4, 0.38), (0.76, 0.74, 0.71)]
# Оттенок волос в игре — цвет волос × тёплая поправка (у текстур волос серый канал), см. rig.rs.
HAIR_WARM = (1.0, 0.97, 0.93)


def srgb_to_lin(c):
    c = np.asarray(c, float)
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def lin_to_srgb(c):
    c = np.clip(c, 0, 1)
    return np.where(c <= 0.0031308, c * 12.92, 1.055 * c ** (1 / 2.4) - 0.055)


class GlbFile:
    def __init__(self, path):
        data = open(path, "rb").read()
        jl = struct.unpack("<I", data[12:16])[0]
        self.path = path
        self.j = json.loads(data[20:20 + jl])
        self.bin = data[20 + jl + 8:]
        self._img = {}

    def view(self, i):
        bv = self.j["bufferViews"][i]
        o = bv.get("byteOffset", 0)
        return self.bin[o:o + bv["byteLength"]]

    def accessor(self, i):
        a = self.j["accessors"][i]
        ct = {5126: np.float32, 5123: np.uint16, 5125: np.uint32, 5121: np.uint8}[a["componentType"]]
        nc = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}[a["type"]]
        if "bufferView" in a:
            arr = np.frombuffer(self.view(a["bufferView"]), ct, count=a["count"] * nc).reshape(a["count"], nc).astype(np.float64)
        else:
            arr = np.zeros((a["count"], nc))
        if a.get("normalized"):
            arr = arr / {np.uint16: 65535.0, np.uint8: 255.0}[ct]
        if "sparse" in a:
            s = a["sparse"]
            it = {5123: np.uint16, 5125: np.uint32, 5121: np.uint8}[s["indices"]["componentType"]]
            idx = np.frombuffer(self.view(s["indices"]["bufferView"]), it, count=s["count"]).astype(int)
            val = np.frombuffer(self.view(s["values"]["bufferView"]), ct, count=s["count"] * nc).reshape(-1, nc)
            arr = arr.copy()
            arr[idx] = val
        return arr

    def texture(self, ti, srgb):
        key = (ti, srgb)
        if key not in self._img:
            src = self.j["textures"][ti]["source"]
            # Картинка встроена в glb или вынесена рядом в tex/ (externalize_textures.py).
            blob, _ = externalize_textures.image_bytes(self.path, self.j, self.bin, self.j["images"][src])
            im = Image.open(io.BytesIO(blob))
            im = im.convert("RGBA")
            a = np.asarray(im, np.float32) / 255.0
            self._img[key] = a
        return self._img[key]

    def mesh(self, name):
        for m in self.j["meshes"]:
            if m["name"] == name:
                return m
        return None

    def bones(self):
        """Мировые матрицы костей в покое (по смещениям узлов) и обратные матрицы привязки."""
        sk = self.j["skins"][0]
        joints = sk["joints"]
        ib = self.accessor(sk["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1)
        parent = {}
        for i, nd in enumerate(self.j["nodes"]):
            for c in nd.get("children", []):
                parent[c] = i
        world = {}

        def w(n):
            if n in world:
                return world[n]
            T = np.eye(4)
            T[:3, 3] = self.j["nodes"][n].get("translation", [0, 0, 0])
            M = w(parent[n]) @ T if n in parent else T
            world[n] = M
            return M
        return np.array([w(n) @ ib[k] for k, n in enumerate(joints)])


def load_part(glbs, name, weights=None):
    """Примитивы детали в позе покоя: список dict(v, n, t, uv, tris, mat, glb)."""
    for g in glbs:
        m = g.mesh(name)
        if m is not None:
            break
    else:
        return []
    skin = g.bones()
    out = []
    names = m.get("extras", {}).get("targetNames", [])
    for p in m["primitives"]:
        A = p["attributes"]
        v = g.accessor(A["POSITION"])
        n = g.accessor(A["NORMAL"])
        if weights and "targets" in p:
            for k, nm in enumerate(names):
                wt = weights.get(nm, 0.0)
                if wt:
                    v = v + wt * g.accessor(p["targets"][k]["POSITION"])
                    n = n + wt * g.accessor(p["targets"][k]["NORMAL"])
        uv = g.accessor(A["TEXCOORD_0"]) if "TEXCOORD_0" in A else np.zeros((len(v), 2))
        t = g.accessor(A["TANGENT"]) if "TANGENT" in A else np.c_[np.ones((len(v), 1)), np.zeros((len(v), 2)), np.ones((len(v), 1))]
        if "JOINTS_0" in A:
            J = g.accessor(A["JOINTS_0"]).astype(int)
            Wt = g.accessor(A["WEIGHTS_0"])
            M = np.einsum("nk,nkij->nij", Wt, skin[J])
            v = np.einsum("nij,nj->ni", M, np.c_[v, np.ones(len(v))])[:, :3]
            n = np.einsum("nij,nj->ni", M[:, :3, :3], n)
            t3 = np.einsum("nij,nj->ni", M[:, :3, :3], t[:, :3])
            t = np.c_[t3, t[:, 3]]
        n /= np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-9)
        tris = g.accessor(p["indices"]).astype(int).reshape(-1, 3)
        mat = g.j["materials"][p["material"]]
        out.append({"v": v, "n": n, "t": t, "uv": uv, "tris": tris, "mat": mat, "glb": g})
    return out


def look_at(eye, target, fov_deg, W, H):
    eye, target = np.asarray(eye, float), np.asarray(target, float)
    f = target - eye
    f /= np.linalg.norm(f)
    r = np.cross(f, [0, 1, 0])
    r /= np.linalg.norm(r)
    u = np.cross(r, f)
    fy = 1 / np.tan(np.radians(fov_deg) / 2)

    def proj(p):
        d = p - eye
        x, y, z = d @ r, d @ u, d @ f
        sx = (x / z * fy * (H / W)) * 0.5 + 0.5
        sy = 0.5 - (y / z * fy) * 0.5
        return np.c_[sx * W, sy * H, z]
    return proj, eye


def render(prims, eye, target, W=900, H=900, fov=30.0, ss=2, tint=None, skin_tint=(0.92, 0.88, 0.85), sun=(-0.45, 0.75, 0.55), bg=(0.55, 0.62, 0.7)):
    Ws, Hs = W * ss, H * ss
    proj, eye = look_at(eye, target, fov, Ws, Hs)
    zbuf = np.full(Ws * Hs, np.inf)
    gid = np.full(Ws * Hs, -1, np.int64)  # (номер примитива << 32) | треугольник
    gb = np.zeros((Ws * Hs, 2), np.float32)
    for pi, p in enumerate(prims):
        S = proj(p["v"])
        tris = p["tris"]
        mat = p["mat"]
        cutoff = mat.get("alphaCutoff", 0.5) if mat.get("alphaMode") == "MASK" else None
        tex = None
        if cutoff is not None and "baseColorTexture" in mat["pbrMetallicRoughness"]:
            tex = p["glb"].texture(mat["pbrMetallicRoughness"]["baseColorTexture"]["index"], True)
        st = S[tris]  # (T,3,3)
        ok = (st[:, :, 2] > 0.05).all(1)
        # Отсечение задних граней (если материал односторонний).
        e1 = st[:, 1, :2] - st[:, 0, :2]
        e2 = st[:, 2, :2] - st[:, 0, :2]
        area = e1[:, 0] * e2[:, 1] - e1[:, 1] * e2[:, 0]
        if not mat.get("doubleSided"):
            ok &= area < 0  # экран: y вниз, обход против часовой в мире -> по часовой на экране
        ok &= np.abs(area) > 1e-9
        lo = np.floor(st[:, :, :2].min(1)).astype(int)
        hi = np.ceil(st[:, :, :2].max(1)).astype(int)
        ok &= (hi[:, 0] >= 0) & (hi[:, 1] >= 0) & (lo[:, 0] < Ws) & (lo[:, 1] < Hs)
        idx = np.nonzero(ok)[0]
        ext = np.maximum(hi[idx] - lo[idx], 1).max(1)
        for k in (1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024):
            sel = idx[(ext <= k) & (ext > k // 2)]
            if len(sel) == 0:
                continue
            ii, jj = np.meshgrid(np.arange(k + 2), np.arange(k + 2), indexing="ij")
            ox = ii.ravel()[None, :] + lo[sel, 0][:, None]
            oy = jj.ravel()[None, :] + lo[sel, 1][:, None]
            for ch in np.array_split(np.arange(len(sel)), max(1, len(sel) * ox.shape[1] // 3_000_000 + 1)):
                s = sel[ch]
                px, py = ox[ch] + 0.5, oy[ch] + 0.5
                a, b, c = st[s, 0], st[s, 1], st[s, 2]
                den = (b[:, 1] - c[:, 1]) * (a[:, 0] - c[:, 0]) + (c[:, 0] - b[:, 0]) * (a[:, 1] - c[:, 1])
                l0 = ((b[:, 1] - c[:, 1])[:, None] * (px - c[:, 0][:, None]) + (c[:, 0] - b[:, 0])[:, None] * (py - c[:, 1][:, None])) / den[:, None]
                l1 = ((c[:, 1] - a[:, 1])[:, None] * (px - c[:, 0][:, None]) + (a[:, 0] - c[:, 0])[:, None] * (py - c[:, 1][:, None])) / den[:, None]
                l2 = 1 - l0 - l1
                inside = (l0 >= 0) & (l1 >= 0) & (l2 >= 0) & (ox[ch] >= 0) & (oy[ch] >= 0) & (ox[ch] < Ws) & (oy[ch] < Hs)
                ti, pk = np.nonzero(inside)
                if len(ti) == 0:
                    continue
                L0, L1, L2 = l0[ti, pk], l1[ti, pk], l2[ti, pk]
                # Перспективно-верная интерполяция: через 1/z.
                iz = L0 / a[ti, 2] + L1 / b[ti, 2] + L2 / c[ti, 2]
                z = 1 / iz
                w0, w1 = L0 / a[ti, 2] * z, L1 / b[ti, 2] * z
                tri = s[ti]
                if tex is not None:
                    uv = w0[:, None] * p["uv"][tris[tri, 0]] + w1[:, None] * p["uv"][tris[tri, 1]] + (1 - w0 - w1)[:, None] * p["uv"][tris[tri, 2]]
                    al = sample(tex, uv)[:, 3]
                    keep = al >= cutoff
                    tri, z, w0, w1, pk, ti = tri[keep], z[keep], w0[keep], w1[keep], pk[keep], ti[keep]
                if len(tri) == 0:
                    continue
                pix = (oy[ch][ti, pk] * Ws + ox[ch][ti, pk]).astype(np.int64)
                order = np.lexsort((z, pix))
                pix, z, tri, w0, w1 = pix[order], z[order], tri[order], w0[order], w1[order]
                first = np.r_[True, pix[1:] != pix[:-1]]
                pix, z, tri, w0, w1 = pix[first], z[first], tri[first], w0[first], w1[first]
                closer = z < zbuf[pix]
                pix = pix[closer]
                zbuf[pix] = z[closer]
                gid[pix] = (pi << 32) | tri[closer]
                gb[pix] = np.c_[w0[closer], w1[closer]]
    # Затенение.
    img = np.tile(np.asarray(srgb_to_lin(bg)), (Ws * Hs, 1))
    sun = np.asarray(sun, float)
    sun /= np.linalg.norm(sun)
    for pi, p in enumerate(prims):
        m = (gid >> 32) == pi
        m &= gid >= 0
        if not m.any():
            continue
        pix = np.nonzero(m)[0]
        tri = (gid[pix] & 0xFFFFFFFF).astype(int)
        w0, w1 = gb[pix, 0], gb[pix, 1]
        w2 = 1 - w0 - w1
        T = p["tris"][tri]

        def interp(a):
            return w0[:, None] * a[T[:, 0]] + w1[:, None] * a[T[:, 1]] + w2[:, None] * a[T[:, 2]]
        n = interp(p["n"])
        n /= np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-9)
        P = interp(p["v"])
        V = eye - P
        V /= np.linalg.norm(V, axis=1, keepdims=True)
        # Двусторонний материал: изнанка — нормаль к камере.
        flip = np.sum(n * V, 1) < 0
        if p["mat"].get("doubleSided"):
            n[flip] *= -1
        uv = interp(p["uv"])
        mat = p["mat"]
        pbr = mat["pbrMetallicRoughness"]
        col = np.ones((len(pix), 3)) * np.asarray(pbr.get("baseColorFactor", [1, 1, 1, 1])[:3])
        if "baseColorTexture" in pbr:
            col = col * srgb_to_lin(sample(p["glb"].texture(pbr["baseColorTexture"]["index"], True), uv)[:, :3])
        name = mat.get("name", "")
        base = name.split(".")[0]
        if tint is not None and (base.startswith("hair_") or base.startswith("beard_") or base.startswith("brows_")):
            col = col * srgb_to_lin(np.asarray(tint) * np.asarray(HAIR_WARM))
        elif base == "skin" or name.startswith("skin"):
            col = col * srgb_to_lin(skin_tint)
        if "normalTexture" in mat and not os.environ.get("NONORMAL"):
            nm = sample(p["glb"].texture(mat["normalTexture"]["index"], False), uv)[:, :3] * 2 - 1
            nm[:, :2] *= mat["normalTexture"].get("scale", 1.0)
            t = interp(p["t"][:, :3])
            t = t - n * np.sum(t * n, 1, keepdims=True)
            t /= np.maximum(np.linalg.norm(t, axis=1, keepdims=True), 1e-9)
            sgn = p["t"][T[:, 0], 3]
            bt = np.cross(n, t) * sgn[:, None]
            n2 = nm[:, 0:1] * t + nm[:, 1:2] * bt + nm[:, 2:3] * n
            n = n2 / np.maximum(np.linalg.norm(n2, axis=1, keepdims=True), 1e-9)
        rough = pbr.get("roughnessFactor", 1.0)
        if "metallicRoughnessTexture" in pbr:
            rough = rough * sample(p["glb"].texture(pbr["metallicRoughnessTexture"]["index"], False), uv)[:, 1]
        ndl = np.clip(np.sum(n * sun, 1), 0, 1)
        Hh = sun + V
        Hh /= np.linalg.norm(Hh, axis=1, keepdims=True)
        ndh = np.clip(np.sum(n * Hh, 1), 0, 1)
        a2 = np.maximum(np.asarray(rough), 0.08) ** 4
        D = a2 / (np.pi * (ndh ** 2 * (a2 - 1) + 1) ** 2)
        spec = 0.04 * D * ndl * 0.25
        sky = 0.5 + 0.5 * n[:, 1]
        ambient = (0.22 * sky + 0.08)[:, None] * np.array([0.85, 0.9, 1.0])
        fill = np.clip(np.sum(n * np.array([0.6, 0.2, 0.5]) / 0.81, 1), 0, 1)[:, None] * 0.12
        light = ndl[:, None] * np.array([1.0, 0.95, 0.88]) * 2.2 + ambient + fill
        img[pix] = col * light + spec[:, None] * np.array([1.0, 0.95, 0.88]) * 2.2
    img = lin_to_srgb(img / (1 + img * 0.15) * 1.08).reshape(Hs, Ws, 3)
    im = Image.fromarray((img * 255 + 0.5).astype(np.uint8))
    if ss > 1:
        im = im.resize((W, H), Image.LANCZOS)
    return im


def sample(tex, uv):
    """Билинейная выборка (uv — как в glTF: v вниз)."""
    h, w = tex.shape[:2]
    x = (uv[:, 0] % 1.0) * w - 0.5
    y = (uv[:, 1] % 1.0) * h - 0.5
    x0 = np.floor(x).astype(int)
    y0 = np.floor(y).astype(int)
    fx, fy = (x - x0)[:, None], (y - y0)[:, None]
    x0 %= w
    y0 %= h
    x1, y1 = (x0 + 1) % w, (y0 + 1) % h
    return (tex[y0, x0] * (1 - fx) + tex[y0, x1] * fx) * (1 - fy) + (tex[y1, x0] * (1 - fx) + tex[y1, x1] * fx) * fy


VIEWS = {
    "front": ((0.0, 1.62, -0.85), (0.0, 1.6, -0.03)),
    "q34": ((0.55, 1.66, -0.62), (0.0, 1.6, -0.03)),
    "side": ((0.82, 1.62, -0.05), (0.0, 1.6, -0.03)),
    "back": ((-0.40, 1.95, 0.62), (0.0, 1.62, -0.03)),
    "low": ((0.16, 1.40, -0.78), (0.0, 1.56, -0.05)),
    "top": ((0.2, 2.2, -0.42), (0.0, 1.66, -0.03)),
    "brows": ((0.08, 1.68, -0.48), (0.0, 1.665, -0.1)),
    "beard": ((0.3, 1.56, -0.62), (0.0, 1.54, -0.06)),
}


def main():
    out = sys.argv[1]
    args = sys.argv[2:]
    parts = [a for a in args if not a.isdigit() and a not in VIEWS]
    nums = [int(a) for a in args if a.isdigit()]
    views = [a for a in args if a in VIEWS]
    color = nums[0] if nums else 2
    view = views[0] if views else "q34"
    glbs = [GlbFile(os.environ.get("GLB", os.path.join(ROOT, "assets/models/humans.glb")))]
    hair = os.environ.get("HAIR_GLB", os.path.join(ROOT, "assets/models/hair.glb"))
    if os.path.exists(hair):
        glbs.insert(0, GlbFile(hair))  # новые волосы — раньше прежних из humans.glb
    face = {}
    for kv in os.environ.get("FACE", "").split(","):
        if "=" in kv:
            k, v = kv.split("=")
            face[k] = float(v)
    prims = []
    for name in ["body.head.lod0", "eyes", "tunic.byz.lod0"] + parts:
        prims += load_part(glbs, name, face)
    is_card = lambda p: p["mat"].get("name", "").endswith((".l1", ".drape"))
    if os.environ.get("NOCARDS"):
        prims = [p for p in prims if not is_card(p)]
    if os.environ.get("NOBASE"):
        prims = [p for p in prims if is_card(p) or not p["mat"].get("name", "").startswith(("hair_", "beard_", "brows_"))]
    eye, target = VIEWS[view]
    if os.environ.get("CAM"):
        # CAM="глаз x,y,z,цель x,y,z" — свой ракурс.
        c = [float(t) for t in os.environ["CAM"].split(",")]
        eye, target = tuple(c[:3]), tuple(c[3:6])
    kw = {}
    if os.environ.get("SUN"):
        kw["sun"] = tuple(float(t) for t in os.environ["SUN"].split(","))
    W, H = int(os.environ.get("W", 900)), int(os.environ.get("H", 900))
    im = render(prims, eye, target, W, H, ss=int(os.environ.get("SS", 2)), tint=HAIR_COLORS[color],
                fov=float(os.environ.get("FOV", 30.0)), **kw)
    im.save(out)
    print("записано", out)


if __name__ == "__main__":
    main()
