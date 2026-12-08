"""Минимальный писатель glTF 2.0 (.glb): меши со скином, материалы PBR с текстурами PNG.

Координаты — как в игре (Y вверх). Blender для экспорта не нужен: так скелет и обратные
матрицы привязки получаются ровно такими, как их ждёт src/rig.rs.
"""

import hashlib
import io
import json
from pathlib import Path
import struct

import numpy as np
from PIL import Image


def vertex_normals(v, tris):
    n = np.zeros_like(v)
    fn = np.cross(v[tris[:, 1]] - v[tris[:, 0]], v[tris[:, 2]] - v[tris[:, 0]])
    for k in range(3):
        np.add.at(n, tris[:, k], fn)
    ln = np.linalg.norm(n, axis=1, keepdims=True)
    return n / np.maximum(ln, 1e-12)


def tangents(v, n, uv, tris):
    """Касательные по UV (как MikkTSpace в первом приближении), w — знак битангенса."""
    t = np.zeros_like(v)
    b = np.zeros_like(v)
    p0, p1, p2 = v[tris[:, 0]], v[tris[:, 1]], v[tris[:, 2]]
    u0, u1, u2 = uv[tris[:, 0]], uv[tris[:, 1]], uv[tris[:, 2]]
    e1, e2 = p1 - p0, p2 - p0
    d1, d2 = u1 - u0, u2 - u0
    r = d1[:, 0] * d2[:, 1] - d2[:, 0] * d1[:, 1]
    r = np.where(np.abs(r) < 1e-12, 1e-12, r)
    sdir = (e1 * d2[:, 1:2] - e2 * d1[:, 1:2]) / r[:, None]
    tdir = (e2 * d1[:, 0:1] - e1 * d2[:, 0:1]) / r[:, None]
    for k in range(3):
        np.add.at(t, tris[:, k], sdir)
        np.add.at(b, tris[:, k], tdir)
    t = t - n * np.sum(n * t, axis=1, keepdims=True)
    ln = np.linalg.norm(t, axis=1, keepdims=True)
    fallback = np.cross(n, np.array([0.0, 1.0, 0.0]))
    t = np.where(ln > 1e-9, t / np.maximum(ln, 1e-12), fallback)
    t /= np.maximum(np.linalg.norm(t, axis=1, keepdims=True), 1e-9)
    w = np.where(np.sum(np.cross(n, t) * b, axis=1) < 0.0, -1.0, 1.0)
    # glTF: UV с началом вверху — переворачиваем знак, т.к. v мы пишем как 1 - v.
    return np.c_[t, -w]


class Glb:
    def __init__(self):
        self.bin = bytearray()
        self.j = {"asset": {"version": "2.0", "generator": "medieval-rpg tools/models"}, "scenes": [{"nodes": []}], "scene": 0,
                  "nodes": [], "meshes": [], "materials": [], "accessors": [], "bufferViews": [], "buffers": [],
                  "images": [], "textures": [], "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}]}
        self.images = {}
        self.image_bytes = {}

    def _view(self, data, target=None):
        while len(self.bin) % 4:
            self.bin.append(0)
        off = len(self.bin)
        self.bin += data
        bv = {"buffer": 0, "byteOffset": off, "byteLength": len(data)}
        if target:
            bv["target"] = target
        self.j["bufferViews"].append(bv)
        return len(self.j["bufferViews"]) - 1

    def accessor(self, arr, ctype, typ, target=None, minmax=False):
        arr = np.ascontiguousarray(arr)
        view = self._view(arr.tobytes(), target)
        acc = {"bufferView": view, "componentType": ctype, "count": int(arr.shape[0]), "type": typ}
        if minmax:
            acc["min"] = arr.min(axis=0).tolist()
            acc["max"] = arr.max(axis=0).tolist()
        self.j["accessors"].append(acc)
        return len(self.j["accessors"]) - 1

    def weights_accessor(self, w):
        """Веса костей как нормированные uint16 (glTF это разрешает, Bevy читает их в f32).
        Шаг 1/65535 — сдвиг вершины в микроны, глазу не виден. Округляем так, чтобы сумма
        весов вершины осталась ровно 1 (остаток отдаём самым большим дробным частям)."""
        w = np.asarray(w, np.float64)
        s = w.sum(axis=1, keepdims=True)
        w = np.divide(w, s, out=np.zeros_like(w), where=s > 0) * 65535.0
        q = np.floor(w)
        short = (65535 - q.sum(axis=1)).astype(int) * (s[:, 0] > 0)
        order = np.argsort(-(w - q), axis=1)
        for k in range(w.shape[1]):
            rows = np.nonzero(short > k)[0]
            q[rows, order[rows, k]] += 1
        acc = self.accessor(q.astype(np.uint16), 5123, "VEC4", 34962)
        self.j["accessors"][acc]["normalized"] = True
        return acc

    def target_accessor(self, arr, eps, minmax=False):
        """Сдвиги цели формы (морфа). Почти у всех целей сдвинута только часть вершин (черты лица
        не трогают затылок и волосы, телосложение — голову): такие пишем разреженным
        аксессором glTF (sparse) — только ненулевые сдвиги с их номерами. Сдвиги меньше eps
        (микрон для позиций) — нули."""
        arr = np.where(np.abs(arr) < eps, 0.0, arr).astype(np.float32)
        nz = np.nonzero(np.any(arr != 0.0, axis=1))[0]
        if len(nz) * 1.5 >= len(arr):
            return self.accessor(arr, 5126, "VEC3", 34962, minmax)
        if len(nz) == 0:
            nz = np.array([0])  # glTF: в разреженном аксессоре хотя бы одна запись
        small = len(arr) < 65536
        idx = self._view(nz.astype(np.uint16 if small else np.uint32).tobytes())
        val = self._view(np.ascontiguousarray(arr[nz]).tobytes())
        acc = {"componentType": 5126, "count": int(len(arr)), "type": "VEC3",
               "sparse": {"count": int(len(nz)), "indices": {"bufferView": idx, "componentType": 5123 if small else 5125},
                          "values": {"bufferView": val}}}
        if minmax:
            acc["min"] = arr.min(axis=0).tolist()
            acc["max"] = arr.max(axis=0).tolist()
        self.j["accessors"].append(acc)
        return len(self.j["accessors"]) - 1

    def image(self, key, img):
        """img — PIL.Image или путь к PNG. Одинаковые ключи используют одну текстуру."""
        if key in self.images:
            return self.images[key]
        if isinstance(img, str):
            data = open(img, "rb").read()
            mime = "image/png"
        else:
            buf = io.BytesIO()
            if img.mode in ("RGBA", "LA"):
                # С прозрачностью — PNG без потерь (края прядей и вырезы). «LA» — серый с
                # прозрачностью (волосы: цвет даёт игра), вдвое меньше RGBA в файле.
                img.save(buf, "PNG", optimize=True)
                mime = "image/png"
            else:
                # Шумные процедурные текстуры в PNG весят слишком много — пишем JPEG.
                # Прогрессивный JPEG — те же коэффициенты и те же пиксели, но файл на ~3 % меньше.
                img.save(buf, "JPEG", quality=88, optimize=True, progressive=True)
                mime = "image/jpeg"
            data = buf.getvalue()
        # Одинаковые по байтам картинки (общая шероховатость у разных рубах и т. п.) храним один раз.
        digest = hashlib.sha1(data).digest()
        src = self.image_bytes.get(digest)
        if src is None:
            view = self._view(data)
            self.j["images"].append({"bufferView": view, "mimeType": mime, "name": key})
            src = self.image_bytes[digest] = len(self.j["images"]) - 1
        self.j["textures"].append({"sampler": 0, "source": src})
        self.images[key] = len(self.j["textures"]) - 1
        return self.images[key]

    def material(self, name, color=(1, 1, 1, 1), base=None, mr=None, normal=None, metallic=0.0, roughness=1.0, alpha_cutoff=None, double=False, normal_scale=1.0, blend=False):
        m = {"name": name, "pbrMetallicRoughness": {"baseColorFactor": list(color), "metallicFactor": metallic, "roughnessFactor": roughness}}
        if base is not None:
            m["pbrMetallicRoughness"]["baseColorTexture"] = {"index": self.image(name + ".base", base) if not isinstance(base, int) else base}
        if mr is not None:
            m["pbrMetallicRoughness"]["metallicRoughnessTexture"] = {"index": self.image(name + ".mr", mr) if not isinstance(mr, int) else mr}
        if normal is not None:
            m["normalTexture"] = {"index": self.image(name + ".normal", normal) if not isinstance(normal, int) else normal, "scale": normal_scale}
        if blend:
            m["alphaMode"] = "BLEND"
        elif alpha_cutoff is not None:
            m["alphaMode"] = "MASK"
            m["alphaCutoff"] = alpha_cutoff
        if double:
            m["doubleSided"] = True
        self.j["materials"].append(m)
        return len(self.j["materials"]) - 1

    def _two_sided(self, p):
        """Двусторонний материал у меша с целями формы: Bevy не рисует такие меши (морфы +
        doubleSided), поэтому изнанку делаем геометрией — копия с обратным обходом и нормалями,
        а материал становится односторонним."""
        mat = p["material"]
        # Материал, уже переделанный в односторонний (вторая ступень детали с тем же материалом),
        # тоже требует изнанки.
        flipped = self.__dict__.setdefault("_flipped", set())
        if not p.get("targets") or not (self.j["materials"][mat].get("doubleSided") or mat in flipped):
            return p
        self.j["materials"][mat]["doubleSided"] = False
        flipped.add(mat)
        n = len(p["v"])
        q = dict(p)
        q["v"] = np.r_[p["v"], p["v"]]
        q["n"] = np.r_[p["n"], -p["n"]]
        q["uv"] = np.r_[p["uv"], p["uv"]]
        q["tris"] = np.r_[p["tris"], p["tris"][:, ::-1] + n]
        for k in ("joints", "weights"):
            if p.get(k) is not None:
                q[k] = np.r_[p[k], p[k]]
        q["targets"] = [{"POSITION": np.r_[t["POSITION"], t["POSITION"]], "NORMAL": np.r_[t["NORMAL"], -t["NORMAL"]]} for t in p["targets"]]
        return q

    def mesh(self, name, prims, skin=None):
        """prims: список dict(v, n, uv, tris, material, joints?, weights?, tangents?)."""
        out = []
        prims = [self._two_sided(p) for p in prims]
        for p in prims:
            attrs = {
                "POSITION": self.accessor(p["v"].astype(np.float32), 5126, "VEC3", 34962, True),
                "NORMAL": self.accessor(p["n"].astype(np.float32), 5126, "VEC3", 34962),
            }
            if p.get("uv") is not None:
                uv = p["uv"].astype(np.float32).copy()
                uv[:, 1] = 1.0 - uv[:, 1]
                attrs["TEXCOORD_0"] = self.accessor(uv, 5126, "VEC2", 34962)
                tg = tangents(p["v"], p["n"], p["uv"], p["tris"])
                attrs["TANGENT"] = self.accessor(tg.astype(np.float32), 5126, "VEC4", 34962)
            if p.get("joints") is not None:
                # Костей меньше 256 — номера влезают в байт (glTF это разрешает, Bevy читает).
                if p["joints"].max() < 256:
                    attrs["JOINTS_0"] = self.accessor(p["joints"].astype(np.uint8), 5121, "VEC4", 34962)
                else:
                    attrs["JOINTS_0"] = self.accessor(p["joints"].astype(np.uint16), 5123, "VEC4", 34962)
                attrs["WEIGHTS_0"] = self.weights_accessor(p["weights"])
            # Вершин в детали меньше 65536 — индексы 16-битные: вдвое меньше и в файле, и в видеопамяти.
            if p["tris"].max() < 65536:
                idx = self.accessor(p["tris"].astype(np.uint16).ravel(), 5123, "SCALAR", 34963)
            else:
                idx = self.accessor(p["tris"].astype(np.uint32).ravel(), 5125, "SCALAR", 34963)
            prim = {"attributes": attrs, "indices": idx, "material": p["material"]}
            # Цели формы (морфы): сдвиги позиций и нормалей, имена — в extras.targetNames меша.
            if p.get("targets"):
                prim["targets"] = [{"POSITION": self.target_accessor(t["POSITION"], 1e-6, True),
                                    "NORMAL": self.target_accessor(t["NORMAL"], 1e-4)} for t in p["targets"]]
            out.append(prim)
        mesh = {"name": name, "primitives": out}
        names = prims[0].get("target_names") if prims else None
        if names:
            mesh["weights"] = [0.0] * len(names)
            mesh["extras"] = {"targetNames": list(names)}
        self.j["meshes"].append(mesh)
        node = {"name": name, "mesh": len(self.j["meshes"]) - 1}
        if skin is not None:
            node["skin"] = skin
        self.j["nodes"].append(node)
        self.j["scenes"][0]["nodes"].append(len(self.j["nodes"]) - 1)

    def skeleton(self, names, parents, offsets, inverse_binds):
        """Узлы костей (локальные смещения) и скин с обратными матрицами привязки."""
        base = len(self.j["nodes"])
        for i, n in enumerate(names):
            self.j["nodes"].append({"name": n, "translation": [float(x) for x in offsets[i]]})
        for i, p in enumerate(parents):
            if p is None:
                self.j["scenes"][0]["nodes"].append(base + i)
            else:
                self.j["nodes"][base + p].setdefault("children", []).append(base + i)
        ibm = np.array([m.T.ravel() for m in inverse_binds], dtype=np.float32)  # столбцами
        acc = self.accessor(ibm, 5126, "MAT4")
        self.j.setdefault("skins", []).append({"name": "human", "joints": [base + i for i in range(len(names))], "inverseBindMatrices": acc, "skeleton": base})
        return len(self.j["skins"]) - 1

    def save(self, path):
        while len(self.bin) % 4:
            self.bin.append(0)
        self.j["buffers"] = [{"byteLength": len(self.bin)}]
        js = json.dumps(self.j, separators=(",", ":")).encode()
        while len(js) % 4:
            js += b" "
        total = 12 + 8 + len(js) + 8 + len(self.bin)
        with open(path, "wb") as f:
            f.write(struct.pack("<III", 0x46546C67, 2, total))
            f.write(struct.pack("<II", len(js), 0x4E4F534A))
            f.write(js)
            f.write(struct.pack("<II", len(self.bin), 0x004E4942))
            f.write(self.bin)
        # Картинки — отдельными файлами рядом (tex/*.mtex.*): игра грузит их своим загрузчиком
        # из кэша сжатых текстур, не распаковывая все разом (см. externalize_textures.py).
        import externalize_textures
        externalize_textures.externalize(Path(path))


def to_image(arr, mode="RGB"):
    a = np.clip(arr, 0.0, 1.0)
    return Image.fromarray((a * 255 + 0.5).astype(np.uint8), mode)
