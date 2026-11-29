"""Факел Херсона около 510 г. (src/torch.rs).

Собрать: python3 tools/models/build_items.py torch

Как делали: сосновое древко, на верхний конец — пучок колотой смолистой сосны (смольё,
греч. δᾷς, лат. taeda), обмотанный полосами старого льна, пропитанными варом (сосновой
смолой с жиром), и перевязанный пеньковой бечёвкой. Голова факела уже обожжена: верх
обуглен до черноты с серым пеплом на кромках, ниже — блестящий чёрный вар, ещё ниже —
бурая ткань; потёки вара застыли на древке. Металла нет: так факел дешёвый, его делает
любой.

Модель в «витринной» позе: древко вдоль Z, голова вверху (на земле она смотрит в −Z, как
остриё у оружия), низ древка на z = 0.
"""
import math
import random
import zlib

import itemkit as K
from itemkit import Vector, item

HAFT_TOP = 0.47
HEAD_LO = 0.37
HEAD_HI = 0.565


def _rng(key):
    return random.Random(zlib.crc32(key.encode()))


# =========================================================================== материалы


def _pine():
    """Сосновое древко: светлая древесина, волокна вдоль, ладонью затёрто у хвата."""
    K.organic_mat("torch_pine", (112, 80, 50), (60, 41, 24), rough=(0.6, 0.85), bump=0.22, grain="Z", grain_scale=5.0, dirt=0.45, wear=0.35, wear_color=(132, 98, 62))


def _head_mat():
    """Голова факела: снизу бурая ткань, выше — вар, сверху — уголь и пепел.
    Переход идёт по высоте (z), с рваным краем от шума."""
    m, nb, bsdf = K.new_material("torch_head")
    vec = nb.coord()
    sep = nb.new("ShaderNodeSeparateXYZ")
    nb.link(vec, sep.inputs["Vector"])
    z = sep.outputs["Z"]
    hz = nb.math("DIVIDE", nb.math("SUBTRACT", z, HEAD_LO), HEAD_HI - HEAD_LO)
    jag = nb.math("MULTIPLY", nb.math("SUBTRACT", nb.noise(26.0, 6, 0.65, vec, dist=0.6), 0.5), 0.34)
    hz = nb.math("ADD", hz, jag)
    # Полотно: переплетение и грубые нити.
    wx = nb.wave(820.0, vec, "BANDS", "X", distortion=0.7, detail=1)
    wz = nb.wave(820.0, vec, "BANDS", "Z", distortion=0.7, detail=1)
    wy = nb.wave(820.0, vec, "BANDS", "Y", distortion=0.7, detail=1)
    weave = nb.math("MAXIMUM", nb.math("MAXIMUM", wx, wz), wy)
    cloth = nb.mix(nb.noise(9.0, 5, 0.6, vec), K.lin((70, 48, 30)), K.lin((112, 82, 52)))
    cloth = nb.mix(nb.math("MULTIPLY", weave, 0.3), cloth, K.lin((40, 26, 16)))
    pd = nb.photo("Fabric019", 0.12, contrast=1.2)
    cloth = nb.mix(1.0, cloth, nb.mix(0.0, pd, pd), "MULTIPLY")
    pitch = nb.mix(nb.noise(30.0, 4, 0.5, vec), K.lin((8, 6, 4)), K.lin((22, 14, 8)))
    char = nb.mix(nb.noise(55.0, 6, 0.7, vec), K.lin((10, 9, 8)), K.lin((26, 23, 21)))
    # Пепел на выступах угля.
    ash = nb.ramp(nb.math("ADD", nb.pointiness(), nb.math("MULTIPLY", nb.noise(70.0, 4, 0.6, vec), 0.2)), [(0.58, 0.0), (0.64, 1.0)])
    char = nb.mix(nb.math("MULTIPLY", ash, 0.55), char, K.lin((120, 116, 110)))
    k_pitch = nb.ramp(hz, [(0.12, 0.0), (0.26, 1.0)])
    k_char = nb.ramp(hz, [(0.6, 0.0), (0.78, 1.0)])
    tone = nb.mix(k_pitch, cloth, pitch)
    tone = nb.mix(k_char, tone, char)
    d = nb.math("MULTIPLY", nb.math("SUBTRACT", 1.0, nb.ao(0.02)), 1.1, clamp=True)
    tone = nb.mix(d, tone, (0.006, 0.004, 0.003))
    nb.val(bsdf.inputs["Base Color"], tone)
    # Вар блестит, ткань и уголь матовые.
    rough = nb.mixf(k_pitch, 0.88, 0.4)
    rough = nb.mixf(k_char, rough, 0.92)
    rough = nb.math("ADD", rough, nb.math("MULTIPLY", nb.math("SUBTRACT", nb.noise(40.0, 3, 0.5, vec), 0.5), 0.12))
    nb.val(bsdf.inputs["Roughness"], rough)
    nb.val(bsdf.inputs["Metallic"], 0.0)
    height = nb.math("ADD", nb.math("MULTIPLY", weave, nb.math("SUBTRACT", 1.0, k_pitch)), nb.math("MULTIPLY", nb.noise(60.0, 6, 0.7, vec), nb.math("ADD", 0.25, k_char)))
    nb.val(bsdf.inputs["Normal"], nb.bump(height, 0.45, 0.0012))
    return m


def _splint_mat():
    """Смольё: янтарно-бурая просмолённая сосна, концы обуглены."""
    m, nb, bsdf = K.new_material("torch_splint")
    vec = nb.coord()
    sep = nb.new("ShaderNodeSeparateXYZ")
    nb.link(vec, sep.inputs["Vector"])
    hz = nb.math("DIVIDE", nb.math("SUBTRACT", sep.outputs["Z"], HEAD_LO), HEAD_HI - HEAD_LO)
    hz = nb.math("ADD", hz, nb.math("MULTIPLY", nb.math("SUBTRACT", nb.noise(30.0, 5, 0.6, vec), 0.5), 0.25))
    g = nb.noise(3.0, 10, 0.7, nb.coord((90, 90, 3)), dist=1.5)
    wood = nb.mix(nb.ramp(g, [(0.35, 0.0), (0.65, 1.0)]), K.lin((92, 46, 16)), K.lin((150, 86, 34)))
    pd = nb.photo("Wood060", 0.25, (1.0, 1.0, 3.0), contrast=1.1)
    wood = nb.mix(1.0, wood, nb.mix(0.0, pd, pd), "MULTIPLY")
    char = nb.mix(nb.noise(60.0, 6, 0.7, vec), K.lin((9, 8, 7)), K.lin((30, 26, 22)))
    k_char = nb.ramp(hz, [(0.55, 0.0), (0.75, 1.0)])
    tone = nb.mix(k_char, wood, char)
    nb.val(bsdf.inputs["Base Color"], tone)
    nb.val(bsdf.inputs["Roughness"], nb.mixf(k_char, 0.34, 0.9))
    nb.val(bsdf.inputs["Normal"], nb.bump(nb.math("ADD", g, nb.math("MULTIPLY", k_char, nb.noise(80.0, 5, 0.7, vec))), 0.35, 0.001))
    return m


def _pitch_mat():
    """Застывшие потёки вара на древке."""
    K.organic_mat("torch_pitch", (30, 20, 12), (12, 8, 5), rough=(0.18, 0.32), bump=0.15, bump_scale=120.0, dirt=0.2)


def _cord_mat():
    K.organic_mat("torch_cord", (128, 100, 66), (70, 52, 32), rough=(0.75, 0.92), grain="Z", grain_scale=10.0, dirt=0.9)


# =========================================================================== геометрия


def _haft(top=HAFT_TOP):
    """Древко: колотая и обструганная сосна — сечение не идеально круглое, чуть изогнуто.
    `top` — где древко кончается (у головни оно прогорело и прячется в угле)."""
    rng = _rng("torch_haft")
    rings = []
    n = 26
    for i in range(n + 1):
        z = top * i / n
        r = 0.0158 - 0.0022 * (z / HAFT_TOP) ** 1.4
        if i == 0:
            rings.append((0.0, 0.0001))
            rings.append((0.0008, r * 0.72))
            rings.append((0.003, r * 0.94))
        rings.append((max(z, 0.005), r))
    rings.append((top + 0.004, 0.0105))
    rings.append((top + 0.006, 0.0001))
    bm = K.lathe(rings, 28)
    ph = [rng.uniform(0, math.tau) for _ in range(4)]

    def f(v):
        a = math.atan2(v.y, v.x)
        z = v.z
        # Грани от ножа (восемь неровных граней) и мелкие сколы.
        k = 1.0 + 0.035 * math.cos(8 * a + ph[0] + z * 3.0) + 0.018 * math.sin(3 * a + ph[1] + z * 11.0) + 0.012 * math.sin(z * 47.0 + ph[2] + a)
        bend = 0.006 * math.sin(z / HAFT_TOP * math.pi + ph[3])
        return (v.x * k + bend, v.y * k, z)

    K.deform(bm, f)
    K.mesh_obj("haft", bm, "torch_pine", smooth_angle=60, bevel=0.0)


def _splints():
    """Пучок смолистой лучины вокруг верха древка, концы торчат вразнобой."""
    rng = _rng("torch_splints")
    n = 9
    for i in range(n):
        a = 2 * math.pi * i / n + rng.uniform(-0.18, 0.18)
        r0 = 0.0165 + rng.uniform(-0.002, 0.002)
        z0 = HEAD_LO + 0.008 + rng.uniform(-0.004, 0.004)
        z1 = HEAD_HI - 0.022 + rng.uniform(-0.014, 0.01)
        lean = 0.009 + rng.uniform(-0.003, 0.004)
        w, t = rng.uniform(0.01, 0.014), rng.uniform(0.0055, 0.0075)
        path = []
        steps = 8
        for s in range(steps + 1):
            u = s / steps
            z = z0 + (z1 - z0) * u
            # Выпучены посередине (обмотка их стягивает снизу), сверху чуть расходятся.
            r = r0 + lean * math.sin(u * math.pi * 0.85) + 0.004 * u * u
            path.append((r * math.cos(a), r * math.sin(a), z))
        radii = [(w / 2 * (1.0 - 0.45 * (s / steps) ** 3), t / 2) for s in range(steps + 1)]
        bm = K.loft(path, radii, 6, up=(math.cos(a), math.sin(a), 0.0), twist=rng.uniform(-0.6, 0.6))
        K.mesh_obj("splint", bm, "torch_splint", smooth_angle=35)


def _wrap():
    """Обмотка: полосы пропитанного варом льна по спирали, комковатая, сверху — обугленный край."""
    rng = _rng("torch_wrap")
    lo, hi = HEAD_LO, HEAD_HI - 0.045
    rings = [(lo - 0.006, 0.0158), (lo - 0.002, 0.0225)]
    n = 22
    for i in range(n + 1):
        u = i / n
        z = lo + (hi - lo) * u
        r = 0.0262 + 0.0068 * math.sin(u * math.pi) ** 0.8
        rings.append((z, r))
    # Верх обмотки обгорел и сжался к лучине.
    rings += [(hi + 0.006, 0.026), (hi + 0.011, 0.0205), (hi + 0.014, 0.012), (hi + 0.0155, 0.0001)]
    bm = K.lathe(rings, 40)
    ph = [rng.uniform(0, math.tau) for _ in range(5)]
    pitch = 0.021

    def f(v):
        a = math.atan2(v.y, v.x)
        z = v.z
        r = math.hypot(v.x, v.y)
        if r < 1e-5:
            return (v.x, v.y, z)
        u = (z - lo) / (hi - lo)
        # Спиральные витки ткани: гребень на краю каждой полосы.
        turn = (z / pitch + a / (2 * math.pi) + ph[0]) % 1.0
        ridge = 0.0024 * max(0.0, 1.0 - abs(turn - 0.92) / 0.08) - 0.0007 * math.sin(turn * math.pi)
        lump = 0.0016 * math.sin(3 * a + z * 90 + ph[1]) + 0.0012 * math.sin(5 * a - z * 140 + ph[2]) + 0.0009 * math.sin(11 * a + z * 260 + ph[3])
        # Вверху обгорелые клочья: рваный край.
        burnt = 0.0 if u < 0.85 else -0.003 * (0.5 + 0.5 * math.sin(7 * a + ph[4])) * min(1.0, (u - 0.85) / 0.15)
        k = (r + ridge + lump + burnt) / r
        return (v.x * k, v.y * k, z)

    K.deform(bm, f)
    K.mesh_obj("wrap", bm, "torch_head", smooth_angle=70)
    # Свободный конец полосы, заправленный под бечёвку.
    a0 = ph[0]
    path = [(0.031 * math.cos(a0 + d), 0.031 * math.sin(a0 + d), lo + 0.012 - d * 0.004) for d in (0.0, 0.25, 0.5, 0.75)]
    K.mesh_obj("flap", K.loft(path, [(0.0012, 0.009)] * len(path), 6, up=(0, 0, 1)), "torch_head", smooth_angle=60)


def _cords():
    """Пеньковая бечёвка: три витка у нижнего края обмотки и два посередине."""
    rng = _rng("torch_cords")
    for zc, r, turns in ((HEAD_LO + 0.004, 0.0258, 3), (HEAD_LO + 0.074, 0.0335, 2)):
        for t in range(turns):
            z = zc + t * 0.0052
            tilt = rng.uniform(-6, 6)
            bm = K.torus((0, 0, 0), r + 0.0012 * math.sin(t * 1.7), 0.00225, "XY", n=56, segs=8)

            def f(v, tilt=tilt, z=z):
                a = math.atan2(v.y, v.x)
                # Бечёвка свита: мелкая винтовая неровность и наклон витка.
                tw = 0.00035 * math.sin(a * 46 + v.z * 900)
                return (v.x * (1 + tw / 0.03), v.y * (1 + tw / 0.03), v.z + z + math.radians(tilt) * 0.03 * math.cos(a))

            K.deform(bm, f)
            K.mesh_obj("cord", bm, "torch_cord", smooth_angle=60)


def _drips():
    """Потёки вара, застывшие на древке под головой."""
    rng = _rng("torch_drips")
    for i in range(4):
        a = rng.uniform(0, math.tau)
        z_top = HEAD_LO - 0.004
        length = rng.uniform(0.022, 0.06)
        width = rng.uniform(0.0035, 0.006)
        r_haft = 0.0158 - 0.0022 * ((z_top - length / 2) / HAFT_TOP) ** 1.4
        steps = 7
        path, radii = [], []
        for s in range(steps + 1):
            u = s / steps
            z = z_top - length * u
            rr = r_haft + 0.0006
            path.append((rr * math.cos(a), rr * math.sin(a), z))
            # Капля утолщается к низу и обрывается.
            wdt = width * (0.55 + 0.45 * u) * (1.0 if u < 0.85 else 1.0 - (u - 0.85) / 0.15 * 0.7)
            radii.append((wdt / 2, 0.0013 + 0.0011 * u))
        bm = K.loft(path, radii, 8, up=(math.cos(a), math.sin(a), 0.0))
        K.mesh_obj("drip", bm, "torch_pitch", smooth_angle=80, subsurf=1)


def _mats():
    _pine()
    _head_mat()
    _splint_mat()
    _pitch_mat()
    _cord_mat()


@item("torch", (1, 3), name="Факел", pose="flat", azimuth=16, elevation=10, margin=0.92, roll=-12)
def torch():
    _mats()
    _haft()
    _splints()
    _wrap()
    _cords()
    _drips()
    _ = Vector


def _stump():
    """Что остаётся от головы: обугленный ком лучины и пепла, бечёвка сгорела."""
    rng = _rng("torch_stump")
    lo, hi = HEAD_LO, HEAD_LO + 0.07
    rings = [(lo - 0.006, 0.0158), (lo - 0.002, 0.0205)]
    for i in range(13):
        u = i / 12
        rings.append((lo + (hi - lo) * u, 0.022 - 0.004 * u * u))
    rings += [(hi + 0.006, 0.014), (hi + 0.009, 0.0001)]
    bm = K.lathe(rings, 32)
    ph = [rng.uniform(0, math.tau) for _ in range(3)]

    def f(v):
        a = math.atan2(v.y, v.x)
        r = math.hypot(v.x, v.y)
        if r < 1e-5:
            return (v.x, v.y, v.z)
        # Уголь растрескан и обломан неровно.
        d = 0.0022 * math.sin(5 * a + v.z * 160 + ph[0]) + 0.0016 * math.sin(9 * a - v.z * 300 + ph[1]) + 0.001 * math.sin(17 * a + ph[2])
        top = max(0.0, (v.z - hi + 0.02) / 0.03)
        return (v.x * (r + d) / r, v.y * (r + d) / r, v.z - 0.012 * top * (0.5 + 0.5 * math.sin(4 * a + ph[0])))

    K.deform(bm, f)
    K.mesh_obj("stump", bm, "torch_char", smooth_angle=50)


@item("torch_burnt", (1, 3), name="Догоревший факел", pose="flat", azimuth=16, elevation=10, margin=0.92, roll=-12)
def torch_burnt():
    _mats()
    m, nb, bsdf = K.new_material("torch_char")
    vec = nb.coord()
    char = nb.mix(nb.noise(70.0, 6, 0.7, vec), K.lin((8, 7, 6)), K.lin((28, 25, 22)))
    ash = nb.ramp(nb.math("ADD", nb.pointiness(), nb.math("MULTIPLY", nb.noise(90.0, 4, 0.6, vec), 0.25)), [(0.6, 0.0), (0.67, 1.0)])
    nb.val(bsdf.inputs["Base Color"], nb.mix(nb.math("MULTIPLY", ash, 0.3), char, K.lin((92, 88, 84))))
    nb.val(bsdf.inputs["Roughness"], 0.93)
    cracks = nb.voronoi(140.0, vec, feature="DISTANCE_TO_EDGE", out="Distance")
    nb.val(bsdf.inputs["Normal"], nb.bump(nb.math("ADD", nb.ramp(cracks, [(0.0, 0.0), (0.06, 1.0)]), nb.noise(60.0, 6, 0.7, vec)), 0.6, 0.0015))
    _haft(top=HEAD_LO + 0.045)
    _drips()
    _stump()


def _flint_mats():
    K.metal_mat("striker_iron", (96, 94, 92), (52, 50, 48), rough=(0.45, 0.7), rust=0.55, dirt=0.8, bump=0.35)
    K.organic_mat("flint", (58, 52, 48), (26, 24, 24), rough=(0.25, 0.45), bump=0.2, bump_scale=60.0, dirt=0.3)
    K.organic_mat("tinder", (150, 122, 84), (92, 70, 44), rough=(0.85, 0.95), bump=0.6, bump_scale=200.0, dirt=0.5)
    K.common_materials()


@item("fire_steel", (1, 1), name="Огниво", pose="upright", azimuth=22, elevation=40, margin=0.86)
def fire_steel():
    """Кресало (железная скоба с загнутыми концами), кремень и комок трута — так добывали
    огонь в VI в.: искру высекают ударом кресала по острой кромке кремня."""
    _flint_mats()
    rng = _rng("fire_steel")
    # Кресало: плоская полоса, концы загнуты в завитки (форма «калачик»).
    path = []
    for i in range(41):
        u = i / 40
        x = -0.034 + 0.068 * u
        # Ровная ударная кромка снизу, сверху — плавный подъём к завиткам.
        path.append((x, 0.0, 0.004))
    curl_l = [(-0.034 - 0.009 * math.sin(t * math.pi), 0.0, 0.004 + 0.012 * (1 - math.cos(t * math.pi)) / 2 * 1.6) for t in [i / 12 for i in range(1, 13)]]
    curl_r = [(0.034 + 0.009 * math.sin(t * math.pi), 0.0, 0.004 + 0.012 * (1 - math.cos(t * math.pi)) / 2 * 1.6) for t in [i / 12 for i in range(1, 13)]]
    full = list(reversed(curl_l)) + path + curl_r
    bm = K.loft(full, [(0.0045, 0.0022)] * len(full), 8, up=(0, 1, 0))
    K.rot(bm, "X", 90)
    K.move(bm, 0.0, 0.02, 0.0)
    K.mesh_obj("striker", bm, "striker_iron", smooth_angle=50, bevel=0.0004)
    # Кремень: колотый осколок с острыми гранями.
    fl = K.lathe([(0.0, 0.0001), (0.002, 0.012), (0.009, 0.014), (0.016, 0.009), (0.019, 0.0001)], 7)
    K.deform(fl, lambda v: (v.x * (1.25 + 0.2 * math.sin(v.y * 300)), v.y * 0.8, v.z * (1 + 0.15 * math.cos(v.x * 260))))
    K.move(fl, -0.014, -0.026, 0.0)
    K.mesh_obj("flint", fl, "flint", smooth_angle=20)
    # Трут: сухой гриб-трутовик и пакля комком.
    tb = K.lathe([(0.0, 0.0001), (0.002, 0.009), (0.008, 0.011), (0.013, 0.007), (0.015, 0.0001)], 16)
    K.deform(tb, lambda v: (v.x + 0.0015 * math.sin(v.y * 500 + rng.random() * 0.0), v.y, v.z * (1 + 0.2 * math.sin(v.x * 400))))
    K.move(tb, 0.02, -0.024, 0.0)
    K.mesh_obj("tinder", tb, "tinder", smooth_angle=70)
