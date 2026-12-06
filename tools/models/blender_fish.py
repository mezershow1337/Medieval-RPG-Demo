"""Рыбы прибрежья Херсонеса в Blender: модели, рисунок на нодах, запекание в атлас, экспорт в glb.

На ПК владельца через BlenderMCP (переменная OUT — папка) или так:
    blender --background --python tools/models/blender_fish.py -- E:/Downloads/mrpg_tex/fish

Пишет `fish.glb` (меши `fish.<вид>`) и `fish_atlas.png` (2048², клетки 1024×512: два столбца,
четыре ряда; MRPG_SIZE=1024 — меньше). В игре: assets/models/fish.glb и assets/textures/fish_atlas.png (sea_life.rs).

Рыбы черноморские, жившие тут и в VI веке:
  0 mullet     — кефаль-лобан (Mugil cephalus): серебристая, спина свинцовая, тёмные продольные
                 полоски, широкая плоская голова; стаи в толще;
  1 scad       — ставрида (Trachurus mediterraneus): спина сине-зелёная, бока ярко-серебряные,
                 чёрное пятно на жаберной крышке, боковая линия щитков, вильчатый хвост; стаи;
  2 red_mullet — барабуля (Mullus barbatus): розово-красная с золотыми полосами, крутой лоб,
                 два усика под подбородком; держится у дна;
  3 goby       — бычок-кругляк (Neogobius melanostomus): большая голова, пёстрый буро-песочный,
                 чёрное пятно на первом спинном плавнике, веерные грудные плавники; лежит на дне;
  4 wrasse     — зеленушка (Symphodus tinca): высокое тело, зелёно-оливковая с синими и красными
                 крапинами, длинный спинной плавник; у зарослей.

Оси Blender: нос к +Y (в glTF это −Z — «вперёд» в игре), спина к +Z. Длина рыбы 1 (масштаб
задаёт игра). Второй UV-канал (`UVMap2`): x — доля длины от носа (0) к хвосту (1), им шейдер
изгибает тело (`shaders/sea_life.wesl`).
"""
import math
import os
import sys

import bpy  # до bmesh: в модуле bpy из pip bmesh появляется только после него
import bmesh  # noqa: E402
from mathutils import Vector  # noqa: E402

if "OUT" not in globals():
    OUT = sys.argv[sys.argv.index("--") + 1] if "--" in sys.argv else os.path.join(os.getcwd(), "fish")
TEX = globals().get("TEX") or int(os.environ.get("MRPG_SIZE") or 2048)
# Заливка за краем клеток: 6 пикселей на каждые 1024 (в мип-уровнях та же, что у атласа 1024).
MARGIN = 6 * max(1, TEX // 1024)
SCENE = "mrpg_fish"

# Клетка вида в атласе: (столбец, ряд) из 2×4.
CELLS = {"mullet": 0, "scad": 1, "red_mullet": 2, "goby": 3, "wrasse": 4}

# Профили тела: высота и ширина (в долях длины) по доле длины s от носа, смещение средней линии.
SPECIES = {
    "mullet": dict(h=0.19, w=0.15, peak=0.36, head=0.55, stalk=0.055, cz=0.0, fork=0.13, tail_h=0.2,
                   dorsal=[(0.33, 0.43, 0.09, 0.5), (0.6, 0.68, 0.07, 0.4)], anal=[(0.6, 0.7, 0.06)],
                   pect=(0.2, 0.06, 0.09), pelvic=(0.34, 0.05)),
    "scad": dict(h=0.21, w=0.105, peak=0.4, head=0.45, stalk=0.035, cz=0.0, fork=0.22, tail_h=0.26,
                 dorsal=[(0.3, 0.4, 0.1, 0.6), (0.43, 0.8, 0.045, 0.2)], anal=[(0.5, 0.8, 0.04)],
                 pect=(0.22, 0.0, 0.13), pelvic=(0.3, 0.04)),
    "red_mullet": dict(h=0.21, w=0.125, peak=0.3, head=0.8, stalk=0.05, cz=-0.01, fork=0.14, tail_h=0.22,
                       dorsal=[(0.27, 0.38, 0.12, 0.6), (0.52, 0.62, 0.07, 0.3)], anal=[(0.55, 0.65, 0.06)],
                       pect=(0.24, -0.02, 0.1), pelvic=(0.3, 0.05), barbels=True),
    "goby": dict(h=0.2, w=0.2, peak=0.18, head=0.9, stalk=0.07, cz=-0.02, fork=-0.06, tail_h=0.19,
                 dorsal=[(0.3, 0.42, 0.1, 0.5), (0.46, 0.76, 0.08, 0.1)], anal=[(0.5, 0.75, 0.065)],
                 pect=(0.24, -0.01, 0.17), pelvic=(0.27, 0.06), flat_belly=True),
    "wrasse": dict(h=0.3, w=0.12, peak=0.42, head=0.6, stalk=0.08, cz=0.0, fork=-0.03, tail_h=0.24,
                   dorsal=[(0.3, 0.8, 0.07, 0.15)], anal=[(0.6, 0.8, 0.07)],
                   pect=(0.28, 0.0, 0.11), pelvic=(0.34, 0.05), lips=True),
}

# Цвета: (брюхо, бок, спина) и рисунок — линейные RGB.
LOOK = {
    "mullet": dict(belly=(0.75, 0.76, 0.74), side=(0.42, 0.45, 0.46), back=(0.08, 0.11, 0.13), fin=(0.18, 0.2, 0.21)),
    "scad": dict(belly=(0.8, 0.8, 0.78), side=(0.55, 0.58, 0.58), back=(0.05, 0.13, 0.14), fin=(0.32, 0.33, 0.24)),
    "red_mullet": dict(belly=(0.8, 0.74, 0.7), side=(0.62, 0.3, 0.26), back=(0.48, 0.12, 0.1), fin=(0.6, 0.38, 0.26)),
    "goby": dict(belly=(0.5, 0.45, 0.34), side=(0.26, 0.21, 0.13), back=(0.13, 0.1, 0.06), fin=(0.18, 0.15, 0.1)),
    "wrasse": dict(belly=(0.5, 0.52, 0.36), side=(0.18, 0.26, 0.12), back=(0.08, 0.13, 0.06), fin=(0.22, 0.22, 0.12)),
}


def smooth(e0, e1, x):
    t = max(0.0, min(1.0, (x - e0) / (e1 - e0)))
    return t * t * (3 - 2 * t)


def profile(sp, s):
    """Высота и ширина тела, смещение средней линии в доле длины s (0 — нос, 0,84 — хвостовой стебель)."""
    p = SPECIES[sp]
    end = 0.84
    if s <= p["peak"]:
        k = s / p["peak"]
        # Нос: тупой у бычка и барабули, острый у ставриды.
        f = (1 - (1 - k) ** 2) ** (0.5 + 0.35 * (1 - p["head"]))
    else:
        k = (s - p["peak"]) / (end - p["peak"])
        f = 1 - smooth(0.0, 1.0, k) * (1 - p["stalk"] / p["h"])
    h = p["h"] * max(f, 0.04)
    w = p["w"] * max(f, 0.04) * (1.0 if s < p["peak"] else (1 - 0.55 * k))
    if sp == "goby" and s < 0.3:
        w *= 1.0 + 0.25 * (1 - s / 0.3)
    return h, w, p["cz"] * (1 - s)


def build_fish(sp):
    p = SPECIES[sp]
    bm = bmesh.new()
    uv_tex = []  # (вершина, u, v) для атласа
    rings, around = 28, 18
    end = 0.84
    grid = []
    for i in range(rings + 1):
        s = 0.012 + i / rings * (end - 0.012)
        h, w, cz = profile(sp, s)
        row = []
        for j in range(around):
            a = j / around * math.tau
            z = math.cos(a) * h * 0.5
            if p.get("flat_belly") and z < 0:
                z *= 0.65
            x = math.sin(a) * w * 0.5
            v = bm.verts.new((x, 0.5 - s, z + cz))
            row.append(v)
        grid.append(row)
    for i in range(rings):
        for j in range(around):
            bm.faces.new((grid[i][j], grid[i][(j + 1) % around], grid[i + 1][(j + 1) % around], grid[i + 1][j]))
    nose = bm.verts.new((0, 0.5, profile(sp, 0.0)[2] - 0.005))
    for j in range(around):
        bm.faces.new((nose, grid[0][(j + 1) % around], grid[0][j]))
    tail_c = bm.verts.new((0, 0.5 - end - 0.005, 0))
    for j in range(around):
        bm.faces.new((tail_c, grid[-1][j], grid[-1][(j + 1) % around]))
    body_faces = list(bm.faces)

    fins = []

    def fin(outline, paired=False):
        vs = [bm.verts.new(c) for c in outline]
        f = bm.faces.new(vs)
        f.material_index = 1
        fins.append((f, paired))

    # Хвост: вилка или закруглённый веер.
    th = p["tail_h"]
    y0 = 0.5 - end + 0.02
    if p["fork"] > 0:
        fk = p["fork"]
        fin([(0, y0, 0.012), (0, -0.5, th * 0.5), (0, -0.5 + fk * 0.35, th * 0.18), (0, -0.5 + fk, 0.0), (0, -0.5 + fk * 0.35, -th * 0.18), (0, -0.5, -th * 0.5), (0, y0, -0.012)])
    else:
        r = -p["fork"]
        pts = [(0, y0, 0.012)]
        for k in range(9):
            a = 0.5 * math.pi - k / 8 * math.pi
            pts.append((0, -0.5 + r * (1 - math.cos(a)), math.sin(a) * th * 0.5))
        pts.append((0, y0, -0.012))
        fin(pts)
    # Спинные и анальные плавники над/под телом.
    for (a, b, hgt, spine) in p["dorsal"]:
        ya, yb = 0.5 - a, 0.5 - b
        top_a = profile(sp, a)[0] * 0.5 + profile(sp, a)[2]
        top_b = profile(sp, b)[0] * 0.5 + profile(sp, b)[2]
        n = 8
        pts = [(0, ya, top_a - 0.004)]
        for k in range(n + 1):
            t = k / n
            y = ya + (yb - ya) * t
            base = top_a + (top_b - top_a) * t
            hh = hgt * math.sin(math.pi * t) ** 0.6 * (1 - 0.5 * spine * t)
            pts.append((0, y + 0.01 * (1 - t), base + hh))
        pts.append((0, yb, top_b - 0.004))
        fin(pts)
    for (a, b, hgt) in p["anal"]:
        ya, yb = 0.5 - a, 0.5 - b
        bot_a = -profile(sp, a)[0] * 0.5 * (0.65 if p.get("flat_belly") else 1) + profile(sp, a)[2]
        bot_b = -profile(sp, b)[0] * 0.5 * (0.65 if p.get("flat_belly") else 1) + profile(sp, b)[2]
        pts = [(0, ya, bot_a + 0.004), (0, ya - (yb - ya) * 0.1, bot_a - hgt), (0, yb, bot_b - hgt * 0.6), (0, yb - 0.01, bot_b + 0.004)]
        fin(pts)
    # Грудные плавники: веер у жаберной крышки, отведён в сторону.
    ps, pz, pl = p["pect"]
    h, w, cz = profile(sp, ps)
    for side in (-1, 1):
        x0 = side * w * 0.48
        pts = [(x0, 0.5 - ps, pz + cz + 0.012)]
        for k in range(7):
            a = -0.9 + k / 6 * 1.4
            pts.append((x0 + side * pl * 0.35 * math.cos(a) * 0.8, 0.5 - ps - pl * math.cos(a * 0.6), pz + cz + pl * 0.45 * math.sin(a)))
        pts.append((x0, 0.5 - ps, pz + cz - 0.012))
        fin(pts, paired=True)
    # Брюшные плавники.
    vs, vl = p["pelvic"]
    h, w, cz = profile(sp, vs)
    for side in (-1, 1):
        zb = -h * 0.5 * (0.65 if p.get("flat_belly") else 1) + cz
        fin([(side * w * 0.2, 0.5 - vs, zb + 0.005), (side * w * 0.45, 0.5 - vs - vl, zb - vl * 0.45), (side * w * 0.2, 0.5 - vs - vl * 0.8, zb - vl * 0.1)], paired=True)
    if p.get("barbels"):
        h, w, cz = profile(sp, 0.06)
        for side in (-1, 1):
            a = Vector((side * 0.012, 0.5 - 0.06, -h * 0.5 + cz))
            b = a + Vector((side * 0.01, -0.06, -0.025))
            vs4 = [bm.verts.new(a + Vector((0, 0, 0.003))), bm.verts.new(a - Vector((0, 0, 0.003))), bm.verts.new(b)]
            f = bm.faces.new(vs4)
            f.material_index = 1
            fins.append((f, True))
    if p.get("lips"):
        pass  # губы зеленушки нарисованы на текстуре

    # UV атласа: сбоку (по y и z); парные плавники — в свободный угол клетки над рылом.
    me = bpy.data.meshes.new(f"fish.{sp}")
    bm.to_mesh(me)
    bm.free()
    cell = CELLS[sp]
    cu, cv = (cell % 2) * 0.5, 1.0 - (cell // 2 + 1) * 0.25
    tex = me.uv_layers.new(name="UVMap")
    flex = me.uv_layers.new(name="UVMap2")
    n_body = len(body_faces)
    fin_ids = {i for i in range(n_body, len(me.polygons))}
    paired_ids = {n_body + k for k, (_, paired) in enumerate(fins) if paired}
    for poly in me.polygons:
        for li in poly.loop_indices:
            co = me.vertices[me.loops[li].vertex_index].co
            s = 0.5 - co.y
            if poly.index in paired_ids:
                # Свой квадрат: проекция на плоскость плавника, ужатая в угол [0,02..0,2]×[0,62..0,98].
                u = 0.02 + (0.5 - co.y - 0.05) * 0.9
                v = 0.8 + co.z * 1.4 + co.x * 0.8
                u, v = min(max(u, 0.01), 0.24), min(max(v, 0.6), 0.99)
            else:
                u = 0.03 + s * 0.94
                v = 0.5 + co.z / 0.44
            tex.data[li].uv = (cu + u * 0.5, cv + min(max(v, 0.0), 1.0) * 0.25)
            flex.data[li].uv = (min(max(s, 0.0), 1.0), 0.0)
    for poly in me.polygons:
        poly.use_smooth = poly.index not in fin_ids
    ob = bpy.data.objects.new(f"fish.{sp}", me)
    return ob


# ---------------------------------------------------------------------------------------------
# Рисунок (ноды, в координатах объекта) и запекание


def node_material(sp, part, img):
    L = LOOK[sp]
    m = bpy.data.materials.new(f"mrpg_fish_{sp}_{part}")
    m.use_nodes = True
    nt = m.node_tree
    for n in list(nt.nodes):
        nt.nodes.remove(n)
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    bsdf = nt.nodes.new("ShaderNodeBsdfPrincipled")
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    tc = nt.nodes.new("ShaderNodeTexCoord")
    sep = nt.nodes.new("ShaderNodeSeparateXYZ")
    nt.links.new(tc.outputs["Object"], sep.inputs[0])
    Y, Z = sep.outputs[1], sep.outputs[2]

    def math_node(op, a, b=None, val=None):
        n = nt.nodes.new("ShaderNodeMath")
        n.operation = op
        for idx, v in enumerate((a, b)):
            if v is None:
                continue
            if isinstance(v, (int, float)):
                n.inputs[idx].default_value = v
            else:
                nt.links.new(v, n.inputs[idx])
        if val is not None:
            n.inputs[1].default_value = val
        return n.outputs[0]

    def mix(a, b, fac):
        n = nt.nodes.new("ShaderNodeMix")
        n.data_type = "RGBA"
        for k, v in (("A", a), ("B", b)):
            if isinstance(v, tuple):
                n.inputs[k].default_value = v + (1.0,)
            else:
                nt.links.new(v, n.inputs[k])
        if isinstance(fac, (int, float)):
            n.inputs["Factor"].default_value = fac
        else:
            nt.links.new(fac, n.inputs["Factor"])
        return n.outputs["Result"]

    def ramp(src, stops):
        n = nt.nodes.new("ShaderNodeValToRGB")
        cr = n.color_ramp
        cr.elements[0].position, cr.elements[0].color = stops[0][0], stops[0][1] + (1.0,)
        cr.elements[1].position, cr.elements[1].color = stops[-1][0], stops[-1][1] + (1.0,)
        for pos, col in stops[1:-1]:
            e = cr.elements.new(pos)
            e.color = col + (1.0,)
        nt.links.new(src, n.inputs[0])
        return n.outputs["Color"]

    def spot(cy, cz, r, soft):
        """1 внутри круга (cy, cz) радиуса r на боку, мягкий край шириной soft."""
        dy = math_node("SUBTRACT", Y, cy)
        dz = math_node("SUBTRACT", Z, cz)
        d = math_node("SQRT", math_node("ADD", math_node("MULTIPLY", dy, dy), math_node("MULTIPLY", dz, dz)))
        k = math_node("DIVIDE", math_node("SUBTRACT", d, r - soft), soft)
        k.node.use_clamp = True
        return math_node("SUBTRACT", 1.0, k)

    def noise(scale, detail=4.0, rough=0.6):
        n = nt.nodes.new("ShaderNodeTexNoise")
        n.inputs["Scale"].default_value = scale
        n.inputs["Detail"].default_value = detail
        n.inputs["Roughness"].default_value = rough
        nt.links.new(tc.outputs["Object"], n.inputs["Vector"])
        return n.outputs["Fac"]

    def voronoi(scale, rnd=1.0):
        n = nt.nodes.new("ShaderNodeTexVoronoi")
        n.inputs["Scale"].default_value = scale
        n.inputs["Randomness"].default_value = rnd
        nt.links.new(tc.outputs["Object"], n.inputs["Vector"])
        return n.outputs["Distance"], n.outputs["Color"]

    # Высота на боку, нормированная: −1 — брюхо, 1 — спина.
    hz = math_node("DIVIDE", Z, SPECIES[sp]["h"] * 0.5)
    t = math_node("ADD", math_node("MULTIPLY", hz, 0.5), 0.5)
    col = ramp(t, [(0.0, L["belly"]), (0.38, L["belly"]), (0.52, L["side"]), (0.72, L["side"]), (0.9, L["back"]), (1.0, L["back"])])
    if part == "fin":
        # Лучи плавника: тонкие тёмные полоски, плёнка между ними светлее.
        rays = nt.nodes.new("ShaderNodeTexWave")
        rays.wave_type = "BANDS"
        rays.bands_direction = "Y"
        rays.inputs["Scale"].default_value = 60.0
        rays.inputs["Distortion"].default_value = 0.4
        nt.links.new(tc.outputs["Object"], rays.inputs["Vector"])
        col = mix(L["fin"], tuple(c * 0.7 for c in L["fin"]), math_node("MULTIPLY", math_node("GREATER_THAN", rays.outputs["Fac"], 0.8), 0.6))
        if sp == "goby":
            # Чёрное пятно на заднем краю первого спинного плавника.
            col = mix(col, (0.01, 0.01, 0.01), math_node("MULTIPLY", spot(0.5 - 0.39, SPECIES[sp]["h"] * 0.5 + 0.045, 0.03, 0.01), 0.95))
        if sp == "red_mullet":
            col = mix(col, (0.7, 0.5, 0.2), 0.3)
        if sp == "wrasse":
            col = mix(col, (0.12, 0.2, 0.35), math_node("MULTIPLY", noise(18.0), 0.5))
    else:
        n_fine = noise(60.0, 6.0, 0.7)
        if sp == "mullet":
            # Тёмные продольные полоски по верхней половине.
            wv = nt.nodes.new("ShaderNodeTexWave")
            wv.bands_direction = "Z"
            wv.inputs["Scale"].default_value = 9.0
            wv.inputs["Distortion"].default_value = 0.6
            nt.links.new(tc.outputs["Object"], wv.inputs["Vector"])
            stripes = math_node("MULTIPLY", math_node("GREATER_THAN", wv.outputs["Fac"], 0.72), math_node("GREATER_THAN", hz, 0.05))
            col = mix(col, tuple(c * 0.45 for c in L["side"]), math_node("MULTIPLY", stripes, 0.6))
        elif sp == "scad":
            # Боковая линия щитков: тёмная полоса, круто опускающаяся за грудным плавником.
            line_z = math_node("ADD", math_node("MULTIPLY", math_node("MAXIMUM", math_node("SUBTRACT", Y, 0.0), -0.4), 0.12), 0.02)
            dl = math_node("ABSOLUTE", math_node("SUBTRACT", Z, line_z))
            band = math_node("LESS_THAN", dl, 0.009)
            col = mix(col, (0.2, 0.22, 0.22), math_node("MULTIPLY", band, 0.8))
            col = mix(col, (0.01, 0.01, 0.015), spot(0.5 - 0.2, 0.035, 0.022, 0.008))
            col = mix(col, (0.9, 0.9, 0.88), math_node("MULTIPLY", math_node("GREATER_THAN", n_fine, 0.6), math_node("LESS_THAN", hz, 0.4)))
        elif sp == "red_mullet":
            for zz in (-0.005, 0.03):
                band = math_node("LESS_THAN", math_node("ABSOLUTE", math_node("SUBTRACT", Z, zz)), 0.0045)
                col = mix(col, (0.72, 0.5, 0.2), math_node("MULTIPLY", band, math_node("MULTIPLY", math_node("GREATER_THAN", Y, -0.3), 0.55)))
        elif sp == "goby":
            dist, _ = voronoi(28.0)
            blot = math_node("LESS_THAN", math_node("ADD", dist, math_node("MULTIPLY", noise(14.0), 0.3)), 0.32)
            col = mix(col, (0.06, 0.045, 0.025), math_node("MULTIPLY", blot, math_node("GREATER_THAN", hz, -0.5)))
            col = mix(col, (0.55, 0.5, 0.38), math_node("MULTIPLY", math_node("GREATER_THAN", noise(40.0), 0.62), 0.5))
        elif sp == "wrasse":
            dist, vc = voronoi(55.0)
            sp_mask = math_node("LESS_THAN", dist, 0.22)
            sep_c = nt.nodes.new("ShaderNodeSeparateColor")
            nt.links.new(vc, sep_c.inputs[0])
            blue = math_node("GREATER_THAN", sep_c.outputs[0], 0.5)
            spot_col = mix((0.5, 0.08, 0.05), (0.05, 0.18, 0.45), blue)
            col = mix(col, spot_col, math_node("MULTIPLY", sp_mask, math_node("GREATER_THAN", hz, -0.6)))
            col = mix(col, (0.01, 0.015, 0.01), spot(0.5 - 0.8, 0.0, 0.025, 0.01))
            # Голубые полоски на голове.
            hb = math_node("MULTIPLY", math_node("LESS_THAN", math_node("ABSOLUTE", math_node("SUBTRACT", math_node("ADD", Z, math_node("MULTIPLY", Y, 0.4)), 0.17)), 0.007), math_node("GREATER_THAN", Y, 0.33))
            col = mix(col, (0.1, 0.3, 0.55), hb)
        # Чешуя: мелкая сетка светлее/темнее.
        sc = nt.nodes.new("ShaderNodeTexVoronoi")
        sc.inputs["Scale"].default_value = 170.0 if sp != "goby" else 120.0
        nt.links.new(tc.outputs["Object"], sc.inputs["Vector"])
        scale_k = math_node("MULTIPLY", math_node("SUBTRACT", sc.outputs["Distance"], 0.4), 0.35)
        bc = nt.nodes.new("ShaderNodeBrightContrast")
        nt.links.new(col, bc.inputs["Color"])
        nt.links.new(scale_k, bc.inputs["Bright"])
        col = bc.outputs["Color"]
        # Жаберная крышка: тёмная дуга.
        gy = 0.5 - SPECIES[sp]["peak"] * 0.55
        gr = SPECIES[sp]["h"] * 0.45
        dgy = math_node("SUBTRACT", Y, gy + gr)
        dgz = math_node("SUBTRACT", Z, SPECIES[sp]["cz"])
        gd = math_node("SQRT", math_node("ADD", math_node("MULTIPLY", dgy, dgy), math_node("MULTIPLY", dgz, dgz)))
        arc = math_node("MULTIPLY", math_node("LESS_THAN", math_node("ABSOLUTE", math_node("SUBTRACT", gd, gr)), 0.004), math_node("LESS_THAN", Y, gy + gr * 0.6))
        col = mix(col, tuple(c * 0.55 for c in L["side"]), math_node("MULTIPLY", arc, 0.7))
        # Глаз: золотистая радужка, чёрный зрачок, блик.
        ey = 0.5 - (0.075 if sp != "goby" else 0.085)
        ez = SPECIES[sp]["h"] * (0.17 if sp != "goby" else 0.3) + SPECIES[sp]["cz"]
        er = 0.022 if sp != "goby" else 0.026
        col = mix(col, (0.55, 0.42, 0.16) if sp != "mullet" else (0.6, 0.6, 0.55), spot(ey, ez, er, 0.004))
        col = mix(col, (0.005, 0.005, 0.006), spot(ey, ez, er * 0.6, 0.003))
        col = mix(col, (0.9, 0.9, 0.9), spot(ey + er * 0.25, ez + er * 0.25, er * 0.15, 0.003))
    nt.links.new(col, bsdf.inputs["Base Color"])
    tex = nt.nodes.new("ShaderNodeTexImage")
    tex.image = img
    nt.nodes.active = tex
    return m


def fresh_scene():
    old = bpy.data.scenes.get(SCENE)
    if old is not None:
        for ob in list(old.objects):
            bpy.data.objects.remove(ob, do_unlink=True)
        bpy.data.scenes.remove(old)
    sc = bpy.data.scenes.new(SCENE)
    sc.render.engine = "CYCLES"
    sc.cycles.samples = 1
    sc.cycles.device = "CPU"
    return sc


def main():
    os.makedirs(OUT, exist_ok=True)
    sc = fresh_scene()
    img = bpy.data.images.get("mrpg_fish_atlas")
    if img is not None:
        bpy.data.images.remove(img)
    img = bpy.data.images.new("mrpg_fish_atlas", TEX, TEX, alpha=False)
    img.generated_color = (0.3, 0.32, 0.3, 1.0)
    obs = []
    for sp in CELLS:
        ob = build_fish(sp)
        sc.collection.objects.link(ob)
        ob.data.materials.append(node_material(sp, "body", img))
        ob.data.materials.append(node_material(sp, "fin", img))
        obs.append(ob)
    vl = sc.view_layers[0]
    for ob in obs:
        ob.select_set(True, view_layer=vl)
    vl.objects.active = obs[0]
    sc.render.bake.margin = MARGIN
    sc.render.bake.use_clear = False
    with bpy.context.temp_override(scene=sc, view_layer=vl, active_object=obs[0], selected_objects=obs, selected_editable_objects=obs, object=obs[0]):
        bpy.ops.object.bake(type="DIFFUSE", pass_filter={"COLOR"}, margin=MARGIN, use_clear=False)
    path = os.path.join(OUT, "fish_atlas.png")
    img.filepath_raw = path
    img.file_format = "PNG"
    img.save()
    # Экспорт: только меши (материал задаёт игра), два UV-канала.
    glb = os.path.join(OUT, "fish.glb")
    with bpy.context.temp_override(scene=sc, view_layer=vl, active_object=obs[0], selected_objects=obs, selected_editable_objects=obs):
        bpy.ops.export_scene.gltf(filepath=glb, export_format="GLB", use_selection=True, export_texcoords=True, export_normals=True, export_materials="NONE", export_yup=True, export_apply=False, export_animations=False, use_active_scene=True)
    return {"atlas": path, "glb": glb, "objects": [o.name for o in obs]}


result = main()
