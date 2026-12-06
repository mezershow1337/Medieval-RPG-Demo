#!/usr/bin/env python3
"""Выносит встроенные картинки glb в отдельные файлы `tex/<модель>_<n>_<роль>.mtex.<jpg|png>`.

Зачем: загрузчик glTF в игре распаковывает все встроенные картинки модели разом, ещё до того,
как их увидит игра (сотня текстур 2048 у людей — 1,7 ГБ несжатых пикселей одновременно). Файлы
`*.mtex.*` грузит свой загрузчик игры (src/model_textures.rs): готовая сжатая текстура берётся
из кэша на диске без распаковки, а при первом запуске распаковка идёт в ограниченном пуле.

Байты картинок не перекодируются — качество то же. Роль в имени (c — цвет, n — нормали,
mr — металл/шероховатость, ao — затенение, e — свечение) нужна игре: у карты нормалей
мип-уровни строятся с перенормировкой. Повторный запуск ничего не ломает (внешние картинки
пропускаются).

Инструментам, которые читают картинки из готовых glb, — `image_bytes()`: отдаёт байты и
встроенной картинки, и вынесенной в файл.

Запуск:
  python tools/models/externalize_textures.py assets/models/humans.glb assets/models/items/*.glb
Только стандартная библиотека Python.
"""

import json
import re
import struct
import sys
import urllib.parse
from pathlib import Path

GLB_MAGIC = 0x46546C67  # 'glTF'
CHUNK_JSON = 0x4E4F534A
CHUNK_BIN = 0x004E4942

ROLE_PRIORITY = ["c", "e", "mr", "ao", "x", "n"]
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"


def read_glb(path: Path):
    data = path.read_bytes()
    magic, version, length = struct.unpack_from("<III", data, 0)
    if magic != GLB_MAGIC or version != 2:
        raise ValueError(f"{path}: не glb 2.0")
    off = 12
    js, bin_ = None, b""
    while off < length:
        clen, ctype = struct.unpack_from("<II", data, off)
        chunk = data[off + 8 : off + 8 + clen]
        if ctype == CHUNK_JSON:
            js = json.loads(chunk.decode("utf-8"))
        elif ctype == CHUNK_BIN:
            bin_ = bytes(chunk)
        off += 8 + clen
    if js is None:
        raise ValueError(f"{path}: нет JSON")
    return js, bin_


def write_glb(path: Path, js, bin_: bytes):
    j = json.dumps(js, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    j += b" " * (-len(j) % 4)
    b = bin_ + b"\0" * (-len(bin_) % 4)
    total = 12 + 8 + len(j) + (8 + len(b) if b else 0)
    out = struct.pack("<III", GLB_MAGIC, 2, total) + struct.pack("<II", len(j), CHUNK_JSON) + j
    if b:
        out += struct.pack("<II", len(b), CHUNK_BIN) + b
    path.write_bytes(out)


def image_file(glb_path, img):
    """Файл вынесенной картинки (None, если картинка встроена в glb)."""
    if "uri" not in img or img["uri"].startswith("data:"):
        return None
    return Path(glb_path).parent / urllib.parse.unquote(img["uri"])


def image_bytes(glb_path, js, bin_, img):
    """Байты картинки glb и её MIME — и встроенной (bufferView), и вынесенной в файл рядом."""
    file = image_file(glb_path, img)
    if file is not None:
        blob = file.read_bytes()
    else:
        v = js["bufferViews"][img["bufferView"]]
        start = v.get("byteOffset", 0)
        blob = bin_[start : start + v["byteLength"]]
    return blob, "image/png" if blob[:8] == PNG_MAGIC else "image/jpeg"


def image_roles(js):
    """Роль каждой картинки по материалам (номер картинки -> роль)."""
    tex_src = [t.get("source") for t in js.get("textures", [])]
    roles = {}

    def mark(info, role):
        if not info or "index" not in info:
            return
        i = info["index"]
        if i >= len(tex_src) or tex_src[i] is None:
            return
        img = tex_src[i]
        old = roles.get(img)
        # Если картинка в двух ролях, нормали — только если других нет (иначе цвет испортим
        # перенормировкой).
        if old is None or ROLE_PRIORITY.index(role) < ROLE_PRIORITY.index(old):
            roles[img] = role

    for m in js.get("materials", []):
        pbr = m.get("pbrMetallicRoughness", {})
        mark(pbr.get("baseColorTexture"), "c")
        mark(pbr.get("metallicRoughnessTexture"), "mr")
        mark(m.get("normalTexture"), "n")
        mark(m.get("occlusionTexture"), "ao")
        mark(m.get("emissiveTexture"), "e")
    return roles


def externalize(path: Path, tex_dir_name: str = "tex") -> int:
    js, bin_ = read_glb(path)
    images = js.get("images", [])
    views = js.get("bufferViews", [])
    roles = image_roles(js)
    image_views = {}
    for i, img in enumerate(images):
        if "bufferView" in img:
            image_views[i] = img["bufferView"]
    if not image_views:
        return 0
    # Виды буфера, которые нужны чему-то кроме картинок, оставляем.
    used_elsewhere = set()
    for acc in js.get("accessors", []):
        if "bufferView" in acc:
            used_elsewhere.add(acc["bufferView"])
        sp = acc.get("sparse")
        if sp:
            used_elsewhere.add(sp["indices"]["bufferView"])
            used_elsewhere.add(sp["values"]["bufferView"])
    tex_dir = path.parent / tex_dir_name
    tex_dir.mkdir(parents=True, exist_ok=True)
    stem = path.stem
    # Картинки прошлой сборки этой модели (номера и роли могли смениться) — убираем.
    own = re.compile(rf"^{re.escape(stem)}_\d+_[a-z]+\.mtex\.(jpg|png)$")
    for old in tex_dir.iterdir():
        if own.match(old.name):
            old.unlink()
    for i, view in image_views.items():
        v = views[view]
        start = v.get("byteOffset", 0)
        blob = bin_[start : start + v["byteLength"]]
        mime = images[i].get("mimeType", "")
        ext = "png" if mime == "image/png" or blob[:8] == PNG_MAGIC else "jpg"
        role = roles.get(i, "x")
        name = f"{stem}_{i}_{role}.mtex.{ext}"
        (tex_dir / name).write_bytes(blob)
        img = images[i]
        img.pop("bufferView", None)
        img.pop("mimeType", None)
        img["uri"] = f"{tex_dir_name}/{name}"
    # Пересобираем буфер без байтов картинок.
    drop = set(image_views.values()) - used_elsewhere
    remap = {}
    new_views = []
    new_bin = bytearray()
    for k, v in enumerate(views):
        if k in drop:
            continue
        start = v.get("byteOffset", 0)
        blob = bin_[start : start + v["byteLength"]]
        new_bin += b"\0" * (-len(new_bin) % 4)
        nv = dict(v)
        nv["byteOffset"] = len(new_bin)
        new_bin += blob
        remap[k] = len(new_views)
        new_views.append(nv)
    js["bufferViews"] = new_views
    for acc in js.get("accessors", []):
        if "bufferView" in acc:
            acc["bufferView"] = remap[acc["bufferView"]]
        sp = acc.get("sparse")
        if sp:
            sp["indices"]["bufferView"] = remap[sp["indices"]["bufferView"]]
            sp["values"]["bufferView"] = remap[sp["values"]["bufferView"]]
    for img in images:
        if "bufferView" in img:
            img["bufferView"] = remap[img["bufferView"]]
    if js.get("buffers"):
        js["buffers"][0]["byteLength"] = len(new_bin)
    write_glb(path, js, bytes(new_bin))
    return len(image_views)


def main(argv):
    if not argv:
        print(__doc__)
        return 1
    total = 0
    for a in argv:
        p = Path(a)
        n = externalize(p)
        total += n
        print(f"{p}: вынесено картинок {n}")
    print(f"всего {total}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
