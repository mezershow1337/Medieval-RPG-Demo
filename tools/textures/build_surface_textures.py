#!/usr/bin/env python3
"""Фотоматериалы уровня: камень, дерево, земля, черепица, ткань, металл.

Источники — ambientCG (https://ambientcg.com) и Poly Haven (https://polyhaven.com, id в нижнем
регистре), все материалы там под лицензией CC0 (общественное достояние); слои roof и thatch —
свои (Blender). Скрипт:
  1. берёт (или скачивает) архивы <Id>_2K-JPG.zip, либо карты <id>_Color/NormalGL/Roughness/
     AmbientOcclusion.(jpg|png) из папки;
  2. для каждого слоя собирает две картинки 2048×2048:
       <layer>_albedo.jpg — цвет × мягкая AO (sRGB);
       <layer>_nrm.jpg    — R,G = нормаль (OpenGL, +Y вверх), B = шероховатость;
  3. пишет assets/textures/surface/*.jpg и src/surface_layers.rs
     (номера слоёв, средний линейный цвет слоя — по нему шейдер перекрашивает фото
     в цвет материала, и масштаб тайла в метрах).

Запуск:  python3 tools/textures/build_surface_textures.py [папка_с_zip_или_jpg] [--only слой,слой]
Без папки архивы качаются с ambientCG в ~/.cache/mrpg-ambientcg.
MRPG_SIZE=1024 — размер картинок слоёв (по умолчанию 2048), MRPG_PHOTO_RES=1K — архивы
ambientCG 1K (по умолчанию 2K: фото не мельче картинки слоя; тем же архивом пользуются
генераторы моделей через tools/models/photo.py).
--only пересобирает только названные слои: остальные картинки не трогаются, а их средний
цвет берётся из прежнего src/surface_layers.rs (так добавляют новый слой, не меняя старых).
Нужны только Pillow и numpy.
"""
import io, os, sys, zipfile, urllib.request
import numpy as np
from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "assets", "textures", "surface")
RS = os.path.join(ROOT, "src", "surface_layers.rs")
SIZE = int(os.environ.get("MRPG_SIZE") or 2048)
RES = os.environ.get("MRPG_PHOTO_RES") or "2K"

# (слой, id ambientCG, метров на тайл, что это)
LAYERS = [
    ("ashlar", "large_sandstone_blocks_01", 3.0, "крупные тёсаные блоки известняка, выветренные, с лишайником (фотоскан Poly Haven)"),
    ("rubble", "medieval_blocks_05", 2.0, "бутовая кладка из рваного известняка на растворе (фотоскан Poly Haven)"),
    ("plaster", "worn_mossy_plasterwall", 1.8, "старая известковая штукатурка в потёках (фотоскан Poly Haven)"),
    ("roof", "MrpgByzRoof", 1.5, "черепица VI века: тегулы и калиптеры (своя, Blender: tools/textures/blender_byz_roof.py, глина — из фотоскана)"),
    ("wood", "weathered_brown_planks", 2.6, "строганые доски с ясными волокнами: мебель, двери, ящики (фотоскан Poly Haven; прежний Planks039 в пятнах читался мрамором)"),
    ("beam", "rough_wood", 1.6, "обветренное окорённое дерево с трещинами усушки: брёвна срубов, стойки, жерди (фотоскан Poly Haven, повёрнут волокнами вдоль u; прежний wood_trunk_wall — стена из брёвен — на круглом бревне читался досками)"),
    ("earth", "Ground109", 3.0, "утоптанная сухая земля"),
    ("grass", "Grass004", 2.5, "трава"),
    ("soil", "Ground102", 3.5, "сухая степная почва"),
    ("rock", "Rock026", 4.0, "слоистая скала"),
    ("cobble", "PavingStones138", 2.4, "булыжная мостовая"),
    ("flagstone", "Tiles143", 3.4, "известняковые плиты пола"),
    ("marble", "Marble014", 2.0, "мрамор"),
    ("brick", "Bricks097", 1.6, "старый кирпич (для плинфы)"),
    ("wool", "Fabric045", 0.6, "грубая шерстяная ткань"),
    ("iron", "rust_coarse_01", 1.2, "кованое железо в ржавчине и окалине: котлы, оковки, инструмент (фотоскан Poly Haven)"),
    ("bronze", "Metal047B", 1.2, "бронза/медь с патиной"),
    ("gold", "Metal048C", 1.0, "золото"),
    ("gravel", "Gravel041", 2.0, "береговая галька"),
    ("thatch", "MrpgThatch", 1.5, "солома и камыш: ряды пучков стеблей внахлёст (своя, Blender: tools/textures/blender_thatch.py)"),
    # Утварь и убранство домов. Новые слои — только в конец: шейдер рельефа знает почву и гальку по номерам.
    ("ceramic", "Clay002", 0.9, "обожжённая глина: амфоры, пифосы, горшки, миски"),
    ("leather", "Leather014", 0.7, "дублёная кожа: мехи, ремни, сёдла, переплёты"),
    ("linen", "rough_linen", 0.6, "небелёный лён грубого тканья: навесы, паруса, мешки, тюфяки (фотоскан Poly Haven)"),
    ("felt", "Fabric034", 0.7, "валяная шерсть: войлок юрт, кошмы, подстилки"),
    ("rug", "Carpet015", 1.1, "тканый шерстяной ковёр"),
    ("wicker", "Wicker010B", 0.45, "плетёнка из лозы: корзины, плетни, верши"),
    ("limewash", "Plaster003", 2.2, "свежая известковая побелка: фасады жилых домов"),
    # Варианты основных слоёв (см. VARIANTS): у каждого дома свой, чтобы потёртости черепицы,
    # камни кладки и пятна штукатурки не повторялись от дома к дому.
    ("roof_b", "MrpgByzRoof1", 1.5, "черепица, вариант 2: другой обжиг, сколы, потёки и лишайник (blender_byz_roof.py, MRPG_SEED=1)"),
    ("roof_c", "MrpgByzRoof2", 1.5, "черепица, вариант 3 (blender_byz_roof.py, MRPG_SEED=2)"),
    ("rubble_b", "yellow_stone_wall", 2.2, "бутовая кладка, вариант 2: ряды помельче, камень ровнее (фотоскан Poly Haven)"),
    ("rubble_c", "castle_wall_varriation", 2.4, "бутовая кладка, вариант 3: плитняк на известковом растворе (фотоскан Poly Haven)"),
    ("ashlar_b", "sandstone_blocks_05", 3.4, "тёсаные блоки, вариант 2: рваная лицевая сторона, ровные ряды (фотоскан Poly Haven)"),
    ("ashlar_c", "seaworn_sandstone_brick", 3.4, "тёсаные блоки, вариант 3: гладкие, выветренные морем (фотоскан Poly Haven)"),
    ("plaster_b", "Plaster007", 2.2, "старая штукатурка, вариант 2: белёсая, в разводах"),
    ("plaster_c", "white_rough_plaster", 1.6, "старая штукатурка, вариант 3: облупилась до камня (фотоскан Poly Haven)"),
    ("limewash_b", "PaintedPlaster017", 2.2, "побелка, вариант 2: гладкая, в волосяных трещинах"),
    ("limewash_c", "Plaster007", 2.8, "побелка, вариант 3: с разводами от дождя"),
    ("wood_b", "weathered_planks", 4.0, "доски, вариант 2: узкие, обветренные (фотоскан Poly Haven)"),
    ("wood_c", "old_planks_02", 4.0, "доски, вариант 3: старые, с сучками (фотоскан Poly Haven)"),
    # Горы Главной гряды (дальняя земля, far_terrain.rs): снег и серая скала высокогорья.
    ("snow", "Snow006", 3.0, "снег: слежавшийся, с мелкими застругами (горы выше снеговой линии)"),
    ("alprock", "Rock030", 5.0, "серый сланец и известняк высокогорья: скалы Главной гряды"),
    ("gate", "MrpgGateOak", 1.2, "створки крепостных ворот: дубовые доски с коваными гвоздями и ржавыми потёками (своя, Blender: tools/textures/blender_gate_oak.py, волокно — Wood060)"),
    ("hallfloor", "MrpgHallFloor", 3.6, "пол зала комита: плиты проконнесского мрамора вперевязку со швами (blender_hall_floor.py)"),
    ("velum", "MrpgVelum", 0.6, "завеса апсиды: шерсть, крашенная мареной, медальоны в жемчужной кайме (blender_velum.py)"),
    # Новые слои — только в конец (номера слоёв выше не сдвигаются).
    ("hessian", "hessian_230", 0.5, "мешковина из пеньки грубого тканья: мешки с зерном, тюки (фотоскан Poly Haven)"),
    # Не тайл, а одна картина на всю иконку (в шейдере — по UV 0..1, см. Mat::Icon). Источник —
    # фото синайской иконы Христа Пантократора, VI век, энкаустика (общественное достояние,
    # Wikimedia Commons «Spas vsederzhitel sinay.jpg»), обрезана по краю доски; нормали — из мелких
    # мазков яркости (scratchpad-скрипт в описании PR).
    ("icon", "sinai_icon", 1.0, "икона VI века: Христос Пантократор, Синай (общественное достояние)"),
]


# Крупные пятна на фото (тёмный лишайник на одном блоке) при повторе тайла бросаются в глаза:
# у этих слоёв гасим низкие частоты яркости (доля 0..1), мелкая фактура остаётся.
FLATTEN = {"ashlar": 0.85, "plaster": 0.4, "ashlar_b": 0.3, "ashlar_c": 0.5, "plaster_b": 0.4, "plaster_c": 0.25, "limewash_c": 0.5}

# Вариант → (основной слой, поворот картинки на 90°, доля цветности). Средний цвет варианта
# приводится к среднему основного слоя: шейдер перекрашивает фото по среднему основного, и
# дом с другим вариантом кладки остаётся того же тона. Поворот — доски на фото идут сверху
# вниз, а у основного слоя слева направо. Цветность < 1 гасит пестроту (сине-рыжий плитняк).
# SOFTEN — во сколько раз ослабить нормали: рваный камень фотоскана вблизи рябил полосами.
SOFTEN = {"ashlar_b": 0.6}
# Основные слои, которые надо повернуть на 90° (волокна бревна на фото идут сверху вниз, а
# шейдер ждёт их вдоль u).
TURN = {"beam"}
VARIANTS = {
    "roof_b": ("roof", False, 1.0), "roof_c": ("roof", False, 1.0),
    "rubble_b": ("rubble", False, 1.0), "rubble_c": ("rubble", False, 0.45),
    "ashlar_b": ("ashlar", False, 1.0), "ashlar_c": ("ashlar", False, 1.0),
    "plaster_b": ("plaster", False, 1.0), "plaster_c": ("plaster", False, 0.7),
    "limewash_b": ("limewash", False, 1.0), "limewash_c": ("limewash", False, 0.6),
    "wood_b": ("wood", True, 1.0), "wood_c": ("wood", True, 1.0),
}


def flatten(lin, k):
    lum = lin.mean(-1)
    # Сетка 64×64 клеток на тайл при любом размере картинки: «низкие частоты» — те же доли тайла.
    n = 64
    b = SIZE // n
    small = lum.reshape(n, b, n, b).mean((1, 3))
    for _ in range(3):  # сглаживание с заворотом краёв — тайл остаётся бесшовным
        small = (small + np.roll(small, 1, 0) + np.roll(small, -1, 0) + np.roll(small, 1, 1) + np.roll(small, -1, 1)) / 5
    pad = 2
    big = Image.fromarray(np.pad(small, pad, mode="wrap").astype(np.float32), "F")
    big = big.resize(((n + 2 * pad) * b,) * 2, Image.BILINEAR)
    low = np.asarray(big)[pad * b:pad * b + SIZE, pad * b:pad * b + SIZE][:SIZE, :SIZE]
    gain = (lum.mean() / np.maximum(low, 1e-4)) ** k
    return lin * gain[..., None]


def fetch(asset, src):
    """Возвращает словарь карта -> PIL.Image."""
    maps = {}
    names = {"Color": "color", "NormalGL": "normal", "Roughness": "rough", "AmbientOcclusion": "ao"}
    if src and os.path.isdir(src):
        for f in os.listdir(src):
            if f.startswith(asset + "_"):
                for k, v in names.items():
                    if f.endswith("_" + k + ".jpg") or f.endswith("_" + k + ".png"):
                        maps[v] = Image.open(os.path.join(src, f))
        zp = os.path.join(src, f"{asset}_{RES}-JPG.zip")
        if not maps and os.path.exists(zp):
            maps = from_zip(open(zp, "rb").read(), names)
    if not maps and asset.islower():
        maps = from_polyhaven(asset, names)
    if not maps:
        cache = os.path.expanduser("~/.cache/mrpg-ambientcg")
        os.makedirs(cache, exist_ok=True)
        zp = os.path.join(cache, f"{asset}_{RES}-JPG.zip")
        if not os.path.exists(zp) or os.path.getsize(zp) == 0:
            url = f"https://ambientcg.com/get?file={asset}_{RES}-JPG.zip"
            print("скачиваю", url)
            req = urllib.request.Request(url, headers={"User-Agent": "mrpg-texture-builder"})
            open(zp, "wb").write(urllib.request.urlopen(req, timeout=120).read())
        maps = from_zip(open(zp, "rb").read(), names)
    return maps


def from_polyhaven(asset, names):
    """Фотоскан Poly Haven (CC0, https://polyhaven.com/license), карты 2K."""
    import json
    get = lambda u: urllib.request.urlopen(urllib.request.Request(u, headers={"User-Agent": "mrpg-texture-builder"}), timeout=120).read()
    files = json.loads(get("https://api.polyhaven.com/files/" + asset))
    keys = {"Diffuse": "color", "nor_gl": "normal", "Rough": "rough", "AO": "ao"}
    maps = {}
    for k, v in keys.items():
        if k in files:
            d = files[k]["2k"]
            fmt = "jpg" if "jpg" in d else "png"
            print("скачиваю", d[fmt]["url"])
            maps[v] = Image.open(io.BytesIO(get(d[fmt]["url"])))
    return maps


def from_zip(data, names):
    z = zipfile.ZipFile(io.BytesIO(data))
    maps = {}
    for m in z.namelist():
        for k, v in names.items():
            if m.endswith("_" + k + ".jpg") or m.endswith("_" + k + ".png"):
                maps[v] = Image.open(io.BytesIO(z.read(m)))
    return maps


def arr(im, mode):
    im = im.convert(mode)
    if im.size != (SIZE, SIZE):
        im = im.resize((SIZE, SIZE), Image.LANCZOS)
    return np.asarray(im).astype(np.float32) / 255.0


def to_lin(c):
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def to_srgb(l):
    return np.where(l <= 0.0031308, l * 12.92, 1.055 * np.power(np.clip(l, 0, None), 1 / 2.4) - 0.055)


def old_means():
    """Средние цвета слоёв из прежнего surface_layers.rs."""
    import re
    if not os.path.exists(RS):
        return {}
    text = open(RS, encoding="utf-8").read()
    return {m.group(1): np.array([float(v) for v in m.group(2).split(",")]) for m in re.finditer(r'name: "(\w+)".*?mean: \[([^\]]+)\]', text)}


def main():
    args = sys.argv[1:]
    only = None
    if "--only" in args:
        k = args.index("--only")
        only = set(args[k + 1].split(","))
        del args[k:k + 2]
    src = args[0] if args else None
    os.makedirs(OUT, exist_ok=True)
    kept = old_means() if only else {}
    rows = []
    for i, (layer, asset, meters, what) in enumerate(LAYERS):
        if only is not None and layer not in only:
            if layer not in kept:
                sys.exit("слоя %s нет в прежнем surface_layers.rs — соберите его тоже" % layer)
            rows.append((i, layer, asset, meters, kept[layer], what))
            continue
        m = fetch(asset, src)
        base, turn, chroma = VARIANTS.get(layer, (None, layer in TURN, 1.0))
        if turn:
            m = {k: v.transpose(Image.ROTATE_90) for k, v in m.items()}
        color = arr(m["color"], "RGB")
        lin = to_lin(color)
        if chroma != 1.0:
            lum = lin.mean(-1, keepdims=True)
            lin = lum + (lin - lum) * chroma
        if "ao" in m:
            # AO вносим в цвет мягко: прямой свет её не знает, а SSAO крупнее масштабом.
            ao = arr(m["ao"], "L")[..., None]
            lin = lin * (0.35 + 0.65 * ao)
        if layer in FLATTEN:
            lin = flatten(lin, FLATTEN[layer])
        if base:
            want = next(r[4] for r in rows if r[1] == base)
            lin = lin * (want / lin.reshape(-1, 3).mean(0))
        alb = (np.clip(to_srgb(lin), 0, 1) * 255 + 0.5).astype(np.uint8)
        Image.fromarray(alb, "RGB").save(os.path.join(OUT, layer + "_albedo.jpg"), quality=93, subsampling=0)
        nrm = arr(m["normal"], "RGB")
        if turn:
            # Картинку повернули против часовой: вектор «вправо» теперь смотрит вверх.
            nrm = np.stack([1.0 - nrm[..., 1], nrm[..., 0], nrm[..., 2]], -1)
        if layer in SOFTEN:
            nrm = np.concatenate([0.5 + (nrm[..., :2] - 0.5) * SOFTEN[layer], nrm[..., 2:]], -1)
        rough = arr(m["rough"], "L") if "rough" in m else np.full((SIZE, SIZE), 0.8, np.float32)
        pack = np.stack([nrm[..., 0], nrm[..., 1], rough], -1)
        Image.fromarray((pack * 255 + 0.5).astype(np.uint8), "RGB").save(os.path.join(OUT, layer + "_nrm.jpg"), quality=95, subsampling=0)
        mean = lin.reshape(-1, 3).mean(0)
        rows.append((i, layer, asset, meters, mean, what))
        print("%-10s %-16s %.1f м  средний цвет %s" % (layer, asset, meters, np.round(mean, 3)))

    with open(RS, "w", encoding="utf-8") as f:
        f.write("//! Сгенерировано tools/textures/build_surface_textures.py — не править руками.\n")
        f.write("//! Фотоматериалы ambientCG и Poly Haven (CC0), своя черепица и солома из Blender: assets/textures/surface/<слой>_albedo.jpg и _nrm.jpg.\n\n")
        f.write("/// Слой фотоматериала: имя файла, id на ambientCG или Poly Haven, метров на тайл, средний линейный цвет.\n")
        f.write("pub struct Layer {\n    pub name: &'static str,\n    pub source: &'static str,\n    pub meters: f32,\n    pub mean: [f32; 3],\n}\n\n")
        f.write("pub const LAYERS: &[Layer] = &[\n")
        for i, layer, asset, meters, mean, what in rows:
            f.write("    // %d — %s\n" % (i, what))
            f.write('    Layer { name: "%s", source: "%s", meters: %.2f, mean: [%.4f, %.4f, %.4f] },\n' % (layer, asset, meters, *mean))
        f.write("];\n\n")
        for i, layer, *_ in rows:
            f.write("pub const L_%s: u32 = %d;\n" % (layer.upper(), i))
    print("готово:", OUT, RS)


if __name__ == "__main__":
    main()
