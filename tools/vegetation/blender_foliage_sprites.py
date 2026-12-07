"""Спрайты атласов листвы broadleaf / pine / scale (для build_atlases.py) — процедурно в Blender.

Прежние спрайты рисовал скрипт, которого нет в репозитории (лиственные — рендер чужого
фотоскана); этот строит ту же композицию в кадре 1×1 м (x от −0,5 до 0,5, z от 0 до 1): побег
сосны и кипариса растёт из середины низа кадра — так её ставят карточки листвы деревьев
(blender_trees.py: низ карточки у ветки), лиственная ветка, как в прежних клетках, идёт поперёк
кадра с листвой комом вокруг или собрана в плотный круглый ком. Камера ортографическая спереди,
фон прозрачный, Cycles с шумоподавлением.

  pine_0..3 — сосна: бурый побег с развилкой, хвоя пучками по две, к верхушке короче,
      кисть хвои смыкается на кончике;
  scale_0..3 — кипарис и можжевельник: плоская ветвь в три порядка тонких побегов с просветами
      (как у прежних спрайтов: вдали крона рябит, а не лежит сплошным пятном), чешуйки — чётки
      по краю побега;
  broadleaf_spr_0, 2, 3, 5 — облиственные веточки дуба, инжира, кустов: серые прутья,
      очередные листья с черешками и пучок листьев на концах, жилки и пятна на листьях.

Запуск (Blender как модуль Python, `pip install bpy`):
    python3 tools/vegetation/blender_foliage_sprites.py <папка> [имя ...]
Размер рендера — MRPG_RES (2048 по умолчанию), сэмплы — MRPG_SAMPLES (64).
Дальше: build_atlases.py <папка> <куда> 1024 и match_atlas_tone.py — тон под прежние атласы.
"""
import math
import os
import random
import sys

import bpy  # до bmesh: в модуле bpy из pip bmesh появляется только после него
import bmesh  # noqa: E402
from mathutils import Quaternion, Vector  # noqa: E402

RES = int(os.environ.get("MRPG_RES") or 2048)
SAMPLES = int(os.environ.get("MRPG_SAMPLES") or 64)
SCENE = "mrpg_foliage_sprites"

UP = Vector((0, 0, 1))
DEPTH = Vector((0, 1, 0))  # к камере и от неё


# ---------------------------------------------------------------------------------------------
# Сцена и материалы

def scene():
    sc = bpy.data.scenes.get(SCENE) or bpy.data.scenes.new(SCENE)
    for ob in list(sc.objects):
        bpy.data.objects.remove(ob, do_unlink=True)
    sc.render.engine = "CYCLES"
    sc.cycles.samples = SAMPLES
    sc.cycles.use_denoising = True
    sc.render.film_transparent = True
    sc.render.resolution_x = RES
    sc.render.resolution_y = RES
    sc.render.resolution_percentage = 100
    sc.render.image_settings.file_format = "PNG"
    sc.render.image_settings.color_mode = "RGBA"
    sc.view_settings.view_transform = "Standard"
    if not sc.world:
        sc.world = bpy.data.worlds.new(SCENE)
    sc.world.use_nodes = True
    bg = sc.world.node_tree.nodes["Background"]
    # Как у импостеров деревьев: голубоватое небо и солнце спереди-сверху.
    bg.inputs[0].default_value = (0.6, 0.65, 0.75, 1)
    bg.inputs[1].default_value = 1.2
    return sc


def add_lights_and_camera(sc):
    cam = bpy.data.objects.new("spr_cam", bpy.data.cameras.new("spr_cam"))
    cam.data.type = "ORTHO"
    cam.data.ortho_scale = 1.0
    cam.data.clip_start = 0.1
    cam.data.clip_end = 20.0
    cam.location = (0.0, -5.0, 0.5)
    cam.rotation_euler = (math.pi / 2, 0.0, 0.0)
    sc.collection.objects.link(cam)
    sc.camera = cam
    sun = bpy.data.objects.new("spr_sun", bpy.data.lights.new("spr_sun", "SUN"))
    sun.data.energy = 2.5
    sun.data.angle = math.radians(6)
    sun.rotation_euler = (0.9, 0.0, 0.5)
    sc.collection.objects.link(sun)


def material(name, build):
    m = bpy.data.materials.get(name)
    if m is None:
        m = bpy.data.materials.new(name)
        m.use_nodes = True
        build(m.node_tree)
    return m


def principled(nt):
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    p = nt.nodes.new("ShaderNodeBsdfPrincipled")
    nt.links.new(p.outputs[0], out.inputs["Surface"])
    return p


def bark_material(name, color, rough=0.8):
    def build(nt):
        p = principled(nt)
        noise = nt.nodes.new("ShaderNodeTexNoise")
        noise.inputs["Scale"].default_value = 180.0
        noise.inputs["Detail"].default_value = 6.0
        ramp = nt.nodes.new("ShaderNodeValToRGB")
        ramp.color_ramp.elements[0].color = tuple(c * 0.7 for c in color[:3]) + (1,)
        ramp.color_ramp.elements[1].color = tuple(min(1.0, c * 1.25) for c in color[:3]) + (1,)
        nt.links.new(noise.outputs["Fac"], ramp.inputs["Fac"])
        nt.links.new(ramp.outputs["Color"], p.inputs["Base Color"])
        p.inputs["Roughness"].default_value = rough

    return material(name, build)


def needle_material():
    """Хвоя и чешуйки: цвет из атрибута вершин Col (у каждой иглы свой), лёгкий блеск."""
    def build(nt):
        p = principled(nt)
        attr = nt.nodes.new("ShaderNodeAttribute")
        attr.attribute_name = "Col"
        nt.links.new(attr.outputs["Color"], p.inputs["Base Color"])
        p.inputs["Roughness"].default_value = 0.42
        try:
            p.inputs["Subsurface Weight"].default_value = 0.05
        except KeyError:
            pass

    return material("spr_needle", build)


def leaf_material():
    """Лист: цвет листа из Col, светлая средняя жилка и боковые жилки по UV (u — от жилки к краю,
    v — от основания к кончику), темнее у края, мелкие пятна шумом; немного просвечивает."""
    def build(nt):
        p = principled(nt)
        attr = nt.nodes.new("ShaderNodeAttribute")
        attr.attribute_name = "Col"
        uv = nt.nodes.new("ShaderNodeUVMap")
        uv.uv_map = "UVMap"
        sep = nt.nodes.new("ShaderNodeSeparateXYZ")
        nt.links.new(uv.outputs["UV"], sep.inputs["Vector"])
        # Средняя жилка: u < 0.05.
        mid = nt.nodes.new("ShaderNodeMapRange")
        mid.inputs["From Min"].default_value = 0.02
        mid.inputs["From Max"].default_value = 0.07
        mid.inputs["To Min"].default_value = 1.0
        mid.inputs["To Max"].default_value = 0.0
        nt.links.new(sep.outputs["X"], mid.inputs["Value"])
        # Боковые жилки: полосы по (v·9 − u·2), тонкие.
        k = nt.nodes.new("ShaderNodeMath")
        k.operation = "MULTIPLY_ADD"
        k.inputs[1].default_value = 9.0
        nt.links.new(sep.outputs["Y"], k.inputs[0])
        ku = nt.nodes.new("ShaderNodeMath")
        ku.operation = "MULTIPLY"
        ku.inputs[1].default_value = -2.2
        nt.links.new(sep.outputs["X"], ku.inputs[0])
        nt.links.new(ku.outputs[0], k.inputs[2])
        fr = nt.nodes.new("ShaderNodeMath")
        fr.operation = "PINGPONG"
        fr.inputs[1].default_value = 0.5
        nt.links.new(k.outputs[0], fr.inputs[0])
        vein = nt.nodes.new("ShaderNodeMapRange")
        vein.inputs["From Min"].default_value = 0.04
        vein.inputs["From Max"].default_value = 0.09
        vein.inputs["To Min"].default_value = 0.55
        vein.inputs["To Max"].default_value = 0.0
        nt.links.new(fr.outputs[0], vein.inputs["Value"])
        # Край темнее: u > 0.75.
        edge = nt.nodes.new("ShaderNodeMapRange")
        edge.inputs["From Min"].default_value = 0.72
        edge.inputs["From Max"].default_value = 1.0
        edge.inputs["To Min"].default_value = 1.0
        edge.inputs["To Max"].default_value = 0.72
        nt.links.new(sep.outputs["X"], edge.inputs["Value"])
        noise = nt.nodes.new("ShaderNodeTexNoise")
        noise.inputs["Scale"].default_value = 60.0
        noise.inputs["Detail"].default_value = 4.0
        mott = nt.nodes.new("ShaderNodeMapRange")
        mott.inputs["To Min"].default_value = 0.82
        mott.inputs["To Max"].default_value = 1.12
        nt.links.new(noise.outputs["Fac"], mott.inputs["Value"])
        light = nt.nodes.new("ShaderNodeMath")
        light.operation = "MAXIMUM"
        nt.links.new(mid.outputs[0], light.inputs[0])
        nt.links.new(vein.outputs[0], light.inputs[1])
        # Цвет жилок — светлее и желтее листа.
        vein_col = nt.nodes.new("ShaderNodeMix")
        vein_col.data_type = "RGBA"
        vein_col.blend_type = "SCREEN"
        vein_col.inputs["B"].default_value = (0.33, 0.36, 0.16, 1.0)
        nt.links.new(light.outputs[0], vein_col.inputs["Factor"])
        nt.links.new(attr.outputs["Color"], vein_col.inputs["A"])
        shade = nt.nodes.new("ShaderNodeMath")
        shade.operation = "MULTIPLY"
        nt.links.new(edge.outputs[0], shade.inputs[0])
        nt.links.new(mott.outputs[0], shade.inputs[1])
        tint = nt.nodes.new("ShaderNodeMix")
        tint.data_type = "RGBA"
        tint.blend_type = "MULTIPLY"
        tint.inputs["Factor"].default_value = 1.0
        nt.links.new(vein_col.outputs[2], tint.inputs["A"])
        comb = nt.nodes.new("ShaderNodeCombineXYZ")
        for i in range(3):
            nt.links.new(shade.outputs[0], comb.inputs[i])
        nt.links.new(comb.outputs[0], tint.inputs["B"])
        nt.links.new(tint.outputs[2], p.inputs["Base Color"])
        p.inputs["Roughness"].default_value = 0.55
        for name, v in (("Subsurface Weight", 0.08), ("Transmission Weight", 0.06)):
            try:
                p.inputs[name].default_value = v
            except KeyError:
                pass

    return material("spr_leaf", build)


# ---------------------------------------------------------------------------------------------
# Геометрия

def polyline(start, direction, length, n, rnd, wobble=0.0, plane_bias=0.6, droop=0.0):
    """Ветка — ломаная из n точек: направление чуть гуляет, к концу может склоняться вниз."""
    d = direction.normalized()
    pts = [start.copy()]
    step = length / (n - 1)
    for _ in range(n - 1):
        if wobble:
            axis = Vector((rnd.gauss(0, 0.35), rnd.gauss(0, 1.0) * plane_bias + 0.6, rnd.gauss(0, 0.35))).normalized()
            d = (Quaternion(axis, rnd.gauss(0, wobble)) @ d).normalized()
        if droop:
            d = (d - UP * droop * step).normalized()
        pts.append(pts[-1] + d * step)
    return pts


def point_at(pts, t):
    k = t * (len(pts) - 1)
    i0 = min(int(k), len(pts) - 2)
    f = k - i0
    p = pts[i0].lerp(pts[i0 + 1], f)
    axis = (pts[i0 + 1] - pts[i0]).normalized()
    return p, axis


def any_perp(v):
    a = v.cross(DEPTH)
    if a.length < 1e-4:
        a = v.cross(Vector((1, 0, 0)))
    return a.normalized()


def fit(pts, margin):
    """Сжимает ветку к её началу, чтобы вся она (с запасом margin на листья и хвою) осталась
    в кадре: x от −0,5 до 0,5, z от 0 до 1. Обрезанный краем клетки лист на карточке —
    прямая линия в кроне."""
    lo, hi = -0.5 + margin, 0.5 - margin
    top = 1.0 - margin
    s = pts[0]
    f = 1.0
    for p in pts[1:]:
        o = p - s
        if o.x > 1e-6 and p.x > hi:
            f = min(f, (hi - s.x) / o.x)
        if o.x < -1e-6 and p.x < lo:
            f = min(f, (lo - s.x) / o.x)
        if o.z > 1e-6 and p.z > top:
            f = min(f, (top - s.z) / o.z)
        if o.z < -1e-6 and p.z < margin * 0.5:
            f = min(f, (margin * 0.5 - s.z) / o.z)
    f = max(0.05, f)
    return [s + (p - s) * f for p in pts]


class Branches:
    """Прутья одним объектом-кривой: у каждой точки свой радиус (сужение к концу)."""

    def __init__(self, name, mat):
        self.cu = bpy.data.curves.new(name, "CURVE")
        self.cu.dimensions = "3D"
        self.cu.bevel_depth = 1.0
        self.cu.bevel_resolution = 3
        self.cu.use_fill_caps = True
        self.cu.materials.append(mat)
        self.name = name

    def add(self, pts, r0, r1):
        sp = self.cu.splines.new("POLY")
        sp.points.add(len(pts) - 1)
        for i, p in enumerate(pts):
            t = i / (len(pts) - 1)
            sp.points[i].co = (p.x, p.y, p.z, 1.0)
            sp.points[i].radius = r0 + (r1 - r0) * t

    def link(self, sc):
        ob = bpy.data.objects.new(self.name, self.cu)
        sc.collection.objects.link(ob)
        return ob


class Mesh:
    """Иглы, чешуйчатые побеги и листья — один bmesh с цветом вершин Col и UV."""

    def __init__(self, name):
        self.name = name
        self.bm = bmesh.new()
        self.col = self.bm.loops.layers.float_color.new("Col")
        self.uv = self.bm.loops.layers.uv.new("UVMap")

    def face(self, verts, color, uvs=None):
        try:
            f = self.bm.faces.new(verts)
        except ValueError:
            return None
        for i, l in enumerate(f.loops):
            l[self.col] = color
            if uvs:
                l[self.uv].uv = uvs[i]
        return f

    def tube(self, pts, radii, color, sides=3, flat=1.0, normal=None):
        """Трубка по ломаной; flat < 1 — сечение сплюснуто вдоль normal (плоский побег)."""
        rings = []
        for i, p in enumerate(pts):
            a = (pts[min(i + 1, len(pts) - 1)] - pts[max(i - 1, 0)]).normalized()
            n1 = (normal.cross(a) if normal is not None else any_perp(a)).normalized()
            if n1.length < 1e-4:
                n1 = any_perp(a)
            n2 = a.cross(n1).normalized()
            ring = []
            for s in range(sides):
                ang = 2 * math.pi * s / sides
                off = n1 * math.cos(ang) * radii[i] + n2 * math.sin(ang) * radii[i] * flat
                ring.append(self.bm.verts.new(p + off))
            rings.append(ring)
        for i in range(len(rings) - 1):
            for s in range(sides):
                s2 = (s + 1) % sides
                self.face([rings[i][s], rings[i][s2], rings[i + 1][s2], rings[i + 1][s]], color)
        tip = self.bm.verts.new(pts[-1] + (pts[-1] - pts[-2]).normalized() * radii[-1])
        for s in range(sides):
            self.face([rings[-1][s], rings[-1][(s + 1) % sides], tip], color)

    def link(self, sc, mat):
        me = bpy.data.meshes.new(self.name)
        self.bm.normal_update()
        self.bm.to_mesh(me)
        self.bm.free()
        me.materials.append(mat)
        for poly in me.polygons:
            poly.use_smooth = True
        ob = bpy.data.objects.new(self.name, me)
        sc.collection.objects.link(ob)
        return ob


def jitter(rnd, base, spread):
    k = rnd.uniform(1 - spread, 1 + spread)
    h = rnd.gauss(0, spread * 0.5)
    return (max(0.0, base[0] * k * (1 + h)), max(0.0, base[1] * k), max(0.0, base[2] * k * (1 - h)), 1.0)


# ---------------------------------------------------------------------------------------------
# Сосна

PINE_NEEDLE = (0.030, 0.085, 0.022)
PINE_OLD = (0.055, 0.075, 0.020)


def pine(seed, sc):
    rnd = random.Random(seed)
    bark = Branches("pine_bark", bark_material("spr_pine_bark", (0.085, 0.032, 0.014)))
    needles = Mesh("pine_needles")
    base = Vector((rnd.uniform(-0.03, 0.03), 0.0, 0.0))
    fork_h = rnd.uniform(0.24, 0.36)
    stem = polyline(base, Vector((rnd.uniform(-0.12, 0.12), 0, 1)), fork_h, 6, rnd, wobble=0.05)
    bark.add(stem, 0.014, 0.011)
    top = stem[-1]
    shoots = []
    lead_ang = rnd.uniform(-0.18, 0.18)
    shoots.append((lead_ang, rnd.uniform(0.55, 0.66)))
    n_side = rnd.choice([1, 2, 2, 3])
    sides = rnd.sample([-1, 1], 2) if n_side >= 2 else [rnd.choice([-1, 1])]
    for i in range(n_side):
        sgn = sides[i % len(sides)]
        shoots.append((lead_ang + sgn * rnd.uniform(0.45, 0.85), rnd.uniform(0.34, 0.5)))
    for ang, length in shoots:
        d = Vector((math.sin(ang), rnd.gauss(0, 0.25), math.cos(ang)))
        pts = fit(polyline(top, d, length, 9, rnd, wobble=0.07, droop=0.25), 0.17)
        bark.add(pts, 0.009, 0.004)
        brush(needles, pts, rnd)
    # Пара коротких хвоинок и на самом побеге под развилкой — как у прежних веточек.
    brush(needles, stem, rnd, start=0.55, scale=0.7)
    bark.link(sc)
    needles.link(sc, needle_material())


def brush(needles, pts, rnd, start=0.12, scale=1.0):
    """Хвоя по побегу: пучки по две иглы через 3,4 мм, по спирали золотым углом; к верхушке
    иглы короче и прижаты к побегу — кисть смыкается на кончике."""
    length = sum((pts[i + 1] - pts[i]).length for i in range(len(pts) - 1))
    n = int(length * (1 - start) / 0.0034)
    lmax = rnd.uniform(0.165, 0.2) * scale
    for i in range(n):
        t = start + (1 - start) * i / max(1, n - 1)
        p, axis = point_at(pts, t)
        az = i * 2.39996 + rnd.gauss(0, 0.25)
        side = Quaternion(axis, az) @ any_perp(axis)
        # Угол от побега: у основания кисти 60°, у верхушки 25°.
        tilt = math.radians(62 - 38 * ((t - start) / (1 - start)) ** 1.5 + rnd.gauss(0, 6))
        ln = lmax * (0.55 + 0.45 * math.sin(math.pi * min(1.0, (t - start) / (1 - start) * 0.85 + 0.15))) * rnd.uniform(0.85, 1.1)
        older = 1.0 - (t - start) / (1 - start)
        base_col = tuple(PINE_NEEDLE[c] * (1 - 0.35 * older) + PINE_OLD[c] * 0.35 * older for c in range(3))
        for k in range(2):
            d = (axis * math.cos(tilt) + side * math.sin(tilt)).normalized()
            d = (Quaternion(axis, (k - 0.5) * 0.5 + rnd.gauss(0, 0.08)) @ d).normalized()
            col = jitter(rnd, base_col, 0.22)
            seg = [p + d * ln * s - UP * ln * 0.08 * s * s for s in (0.0, 0.34, 0.67, 1.0)]
            needles.tube(seg, [0.0028, 0.0026, 0.0021, 0.0009], col, sides=4)


# ---------------------------------------------------------------------------------------------
# Кипарис и можжевельник

SCALE_GREEN = (0.034, 0.090, 0.050)
SCALE_TIP = (0.055, 0.125, 0.062)


def scale_shoot(mesh, pts, width, rnd):
    """Плоский чешуйчатый побег: сечение сплюснуто в плоскости веточки, ширина пульсирует —
    чешуйки чётками по краю; к концу светлее (молодой прирост)."""
    seg = []
    radii = []
    length = sum((pts[i + 1] - pts[i]).length for i in range(len(pts) - 1))
    n = max(4, int(length / 0.002))
    for i in range(n + 1):
        t = i / n
        p, _ = point_at(pts, t)
        seg.append(p)
        bead = 0.7 + 0.3 * abs(math.sin(t * length / 0.006 * math.pi))
        radii.append(width * 0.5 * bead * (1 - 0.45 * t))
    young = rnd.uniform(0, 0.6)
    col = jitter(rnd, tuple(SCALE_GREEN[c] + (SCALE_TIP[c] - SCALE_GREEN[c]) * young for c in range(3)), 0.18)
    mesh.tube(seg, radii, col, sides=4, flat=0.35, normal=DEPTH)


def side_dir(axis, sgn, deg, rnd, depth=0.15):
    """Направление бокового побега: под углом deg к оси, в плоскости веточки, чуть к камере
    или от неё."""
    side = axis.cross(DEPTH).normalized() * sgn
    ang = math.radians(deg)
    return (axis * math.cos(ang) + side * math.sin(ang) + DEPTH * rnd.gauss(0, depth)).normalized()


# Длина бокового побега по высоте оси: длиннее всех на трети высоты — ветвь овальная,
# не ёлочка, к верхушке сходится.
SCALE_REACH = [(0.0, 0.12), (0.3, 0.38), (0.55, 0.32), (0.8, 0.18), (1.0, 0.08)]


def scale_reach(t):
    for (t0, l0), (t1, l1) in zip(SCALE_REACH, SCALE_REACH[1:]):
        if t <= t1:
            return l0 + (l1 - l0) * (t - t0) / (t1 - t0)
    return SCALE_REACH[-1][1]


def scale(seed, sc):
    """Плоская ветвь кипариса и можжевельника: 2–3 оси от низа кадра, на них длинные боковые
    побеги, на побегах — короткие веточки, у основания длинных побегов веточки сами ветвятся.
    Побеги тонкие, между ними просвет: вдали ветвь рябит светом и тенью, а не лежит сплошным
    пятном; длины и углы гуляют, часть веточек пропущена — край кроны рваный."""
    rnd = random.Random(seed)
    bark = Branches("scale_bark", bark_material("spr_scale_bark", (0.07, 0.03, 0.014)))
    mesh = Mesh("scale_shoots")
    n_axes = rnd.choice([2, 2, 3])
    axes = []
    base = Vector((rnd.uniform(-0.04, 0.04), 0.0, 0.0))
    for a in range(n_axes):
        ang = rnd.uniform(-0.1, 0.1) + (a - (n_axes - 1) / 2) * rnd.uniform(0.14, 0.26)
        start = base + Vector((a * 0.025 - 0.0125 * (n_axes - 1), rnd.uniform(-0.01, 0.01), rnd.uniform(0, 0.04) * a))
        length = rnd.uniform(0.86, 0.97) - start.z
        pts = fit(polyline(start, Vector((math.sin(ang), 0, math.cos(ang))), length, 12, rnd, wobble=0.05, plane_bias=0.2), 0.02)
        axes.append(pts)
        # Низ оси — одревесневший бурый стебель, выше — зелёный побег.
        bark.add(pts[:5], 0.0065, 0.0045)
    for pts in axes:
        scale_shoot(mesh, pts[3:], 0.016, rnd)
        length = sum((pts[i + 1] - pts[i]).length for i in range(len(pts) - 1))
        n1 = int(length / rnd.uniform(0.028, 0.035))
        for i in range(n1):
            if rnd.random() < 0.08:
                continue
            t = 0.06 + 0.91 * i / max(1, n1 - 1)
            p, axis = point_at(pts, t)
            d = side_dir(axis, 1 if i % 2 else -1, rnd.uniform(45, 75) + 12 * (1 - t), rnd)
            l1 = scale_reach(t) * rnd.uniform(0.7, 1.3)
            b1 = fit(polyline(p, d, l1, 7, rnd, wobble=0.08, plane_bias=0.1, droop=0.25 * (1 - t)), 0.02)
            scale_shoot(mesh, b1, 0.0145, rnd)
            l1 = sum((b1[k + 1] - b1[k]).length for k in range(len(b1) - 1))
            n2 = int(l1 / rnd.uniform(0.015, 0.019))
            for j in range(n2):
                if rnd.random() < 0.08:
                    continue
                s = 0.1 + 0.85 * j / max(1, n2)
                q, ax2 = point_at(b1, s)
                d2 = side_dir(ax2, 1 if j % 2 else -1, rnd.uniform(38, 60), rnd, 0.2)
                if l1 > 0.12 and rnd.random() < 0.05 + 0.28 * (1 - s):
                    # Длинная веточка у основания побега — со своими чешуйчатыми кончиками.
                    l2 = (0.11 * (1 - s) + 0.04) * rnd.uniform(0.8, 1.25)
                    b2 = fit(polyline(q, d2, l2, 5, rnd, wobble=0.06, plane_bias=0.1), 0.012)
                    scale_shoot(mesh, b2, 0.013, rnd)
                    l2 = sum((b2[k + 1] - b2[k]).length for k in range(len(b2) - 1))
                    n3 = int(l2 / 0.016)
                    for k in range(n3):
                        u = 0.2 + 0.75 * k / max(1, n3)
                        r, ax3 = point_at(b2, u)
                        d3 = side_dir(ax3, 1 if k % 2 else -1, rnd.uniform(38, 58), rnd, 0.2)
                        l3 = (0.03 * (1 - u) + 0.014) * rnd.uniform(0.8, 1.2)
                        scale_shoot(mesh, fit(polyline(r, d3, l3, 3, rnd), 0.008), 0.012, rnd)
                else:
                    l2 = (0.05 * (1 - 0.6 * s) + 0.018) * rnd.uniform(0.75, 1.3)
                    scale_shoot(mesh, fit(polyline(q, d2, l2, 4, rnd, wobble=0.05, plane_bias=0.1), 0.01), 0.013, rnd)
    bark.link(sc)
    mesh.link(sc, needle_material())


# ---------------------------------------------------------------------------------------------
# Лиственные веточки

LEAF_COLORS = [(0.060, 0.150, 0.030), (0.095, 0.180, 0.035), (0.045, 0.110, 0.025), (0.130, 0.200, 0.040)]


def leaf(mesh, base, direction, face_dir, length, width, rnd):
    """Лист: черешок, пластинка эллипс с острым кончиком, сложена по средней жилке, кончик
    чуть отогнут. UV: u — от жилки (0) к краю (1), v — от основания к кончику."""
    d = direction.normalized()
    side = face_dir.cross(d).normalized()
    nrm = d.cross(side).normalized()
    pet = length * 0.16
    p0 = base + d * pet
    # Черешок.
    mesh.tube([base, base + d * pet * 0.5, p0], [0.0009, 0.0008, 0.0007], (0.10, 0.12, 0.05, 1.0), sides=3)
    col = jitter(rnd, rnd.choice(LEAF_COLORS), 0.2)
    fold = rnd.uniform(0.12, 0.28)
    curl = rnd.uniform(-0.12, 0.18)
    n = 8
    rows = []
    for i in range(n + 1):
        t = i / n
        w = width * 0.5 * (math.sin(math.pi * t ** 0.85) ** 0.9)
        c = p0 + d * length * t + nrm * length * curl * t * t
        left = c - side * w + nrm * fold * w
        right = c + side * w + nrm * fold * w
        rows.append((mesh.bm.verts.new(left), mesh.bm.verts.new(c), mesh.bm.verts.new(right), t))
    for i in range(n):
        l0, c0, r0, t0 = rows[i]
        l1, c1, r1, t1 = rows[i + 1]
        mesh.face([c0, c1, l1, l0], col, [(0, t0), (0, t1), (1, t1), (1, t0)])
        mesh.face([c0, r0, r1, c1], col, [(0, t0), (1, t0), (1, t1), (0, t1)])


def broadleaf(seed, sc, spread=1.0, leafiness=1.0, leaf_len=0.036, height=0.52, radius=0.42, stem=True, fill=30):
    """Облиственная веточка, как прежние клетки — плотный округлый ком листвы с серыми прутьями
    внутри: короткий стебель из середины низа кадра, от него веером прутья до края кроны (центр
    на высоте height, радиус radius), на прутьях боковые веточки; листья очередные, по 1–3 в
    узле, на концах пучки."""
    rnd = random.Random(seed)
    bark = Branches("leaf_twigs", bark_material("spr_twig_bark", (0.13, 0.125, 0.11), rough=0.75))
    mesh = Mesh("leaves")
    margin = leaf_len * 1.45
    if stem:
        base = Vector((rnd.uniform(-0.03, 0.03), 0.0, 0.0))
        trunk = polyline(base, Vector((rnd.uniform(-0.1, 0.1), 0, 1)), rnd.uniform(0.1, 0.17), 4, rnd, wobble=0.1, plane_bias=0.5)
        bark.add(trunk, 0.010, 0.008)
        hub = trunk[-1]
    else:
        # Прутья сходятся у нижнего края кома, стебля под ним нет (как в прежней плотной клетке).
        hub = Vector((rnd.uniform(0.0, 0.08), 0.0, height - radius * 0.8))
    center = Vector((0.0, 0.0, height))
    twigs = []
    n_main = rnd.randint(6, 8)
    for i in range(n_main):
        # Веер от −80° до +80° от вертикали; концы прутьев — у края округлой кроны.
        a = math.radians(-92 + 184 * (i + rnd.uniform(0.25, 0.75)) / n_main) * spread
        r = radius * rnd.uniform(0.82, 1.0)
        target = center + Vector((math.sin(a) * r, rnd.gauss(0, 0.08), math.cos(a) * r))
        d = target - hub
        pts = fit(polyline(hub, d, d.length, 8, rnd, wobble=0.2, plane_bias=0.5), margin)
        bark.add(pts, 0.0062, 0.0018)
        twigs.append((pts, 1))
        for _ in range(rnd.randint(3, 5)):
            q, ax2 = point_at(pts, rnd.uniform(0.25, 0.85))
            side2 = ax2.cross(DEPTH).normalized() * rnd.choice([-1, 1])
            d2 = (ax2 * 0.65 + side2 * 0.75 + DEPTH * rnd.gauss(0, 0.3)).normalized()
            t2 = fit(polyline(q, d2, d.length * rnd.uniform(0.3, 0.5), 5, rnd, wobble=0.22, plane_bias=0.5), margin)
            bark.add(t2, 0.003, 0.0012)
            twigs.append((t2, 2))
    # Короткие веточки с листьями по всему кругу кроны — к каждой от ближайшего прутика:
    # ком листвы сплошной, без пустых клиньев между прутьями.
    joints = [p for pts, _ in twigs for p in pts[1:]]
    for _ in range(fill):
        while True:
            q = center + Vector((rnd.uniform(-1, 1), 0, rnd.uniform(-1, 1))) * radius
            if (q - center).length <= radius and q.z > 0.14:
                break
        q.y = rnd.gauss(0, 0.06)
        j = min(joints, key=lambda p: (p - q).length)
        d3 = q - j
        if d3.length < 0.02:
            continue
        t3 = fit(polyline(j, d3, min(d3.length, 0.14), 4, rnd, wobble=0.2, plane_bias=0.5), margin)
        bark.add(t3, 0.0022, 0.001)
        twigs.append((t3, 3))
    leaves_on(mesh, twigs, rnd, leafiness, leaf_len)
    bark.link(sc)
    mesh.link(sc, leaf_material())


def leaves_on(mesh, twigs, rnd, leafiness, leaf_len, bare=(0.18, 0.1)):
    """Листья по прутьям: очередные, по 1–3 в узле, во все стороны вокруг прутика, на концах
    пучки по 4–6. bare — голая доля начала у ветки первого порядка и у остальных."""
    for pts, level in twigs:
        length = sum((pts[i + 1] - pts[i]).length for i in range(len(pts) - 1))
        start = bare[0] if level == 1 else bare[1]
        n = int(length * (1 - start) / (0.0062 / leafiness))
        for i in range(n):
            t = start + (1 - start) * (i + rnd.uniform(0.0, 0.6)) / max(1, n)
            p, axis = point_at(pts, min(t, 0.99))
            # Листья во все стороны вокруг прутика (и к камере, и от неё), иногда парой.
            for _ in range(rnd.choice([1, 2, 2, 3])):
                perp = Quaternion(axis, rnd.uniform(0, 2 * math.pi)) @ any_perp(axis)
                ang = math.radians(rnd.uniform(30, 80))
                d = (axis * math.cos(ang) + perp * math.sin(ang)).normalized()
                face = (-DEPTH + Vector((rnd.gauss(0, 0.75), rnd.gauss(0, 0.3), rnd.gauss(0, 0.75)))).normalized()
                ln = leaf_len * rnd.uniform(0.75, 1.2) * (0.8 + 0.25 * t)
                leaf(mesh, p, d, face, ln, ln * rnd.uniform(0.42, 0.55), rnd)
        # Пучок на конце: 4–6 листьев веером.
        tip, axis = point_at(pts, 1.0)
        k = rnd.randint(4, 6)
        for j in range(k):
            a = (j - (k - 1) / 2) * rnd.uniform(0.45, 0.6)
            d = (Quaternion(DEPTH, a) @ axis + DEPTH * rnd.gauss(0, 0.2)).normalized()
            face = (-DEPTH + Vector((rnd.gauss(0, 0.4), 0, rnd.gauss(0, 0.4)))).normalized()
            ln = leaf_len * rnd.uniform(0.85, 1.25)
            leaf(mesh, tip, d, face, ln, ln * rnd.uniform(0.42, 0.55), rnd)


def fill_twigs(bark, twigs, rnd, count, spread, margin):
    """Короткие веточки вокруг ветвей — к каждой точке рядом с веткой от ближайшего узла: листва
    лежит комом вокруг ветки, а не рядами вдоль прутьев."""
    joints = [p for pts, _ in twigs for p in pts[1:]]
    base = list(twigs)
    weights = [sum((pts[i + 1] - pts[i]).length for i in range(len(pts) - 1)) for pts, _ in base]
    lo, hi = -0.5 + margin, 0.5 - margin
    for _ in range(count):
        pts, _ = rnd.choices(base, weights)[0]
        p, _ = point_at(pts, rnd.uniform(0.1, 1.0))
        q = p + Vector((rnd.gauss(0, spread), rnd.gauss(0, 0.05), rnd.gauss(0, spread)))
        q.x = min(hi, max(lo, q.x))
        q.z = min(1.0 - margin, max(margin, q.z))
        j = min(joints, key=lambda v: (v - q).length)
        d3 = q - j
        if d3.length < 0.02:
            continue
        t3 = fit(polyline(j, d3, min(d3.length, 0.12), 4, rnd, wobble=0.25, plane_bias=0.5), margin)
        bark.add(t3, 0.0018, 0.0008)
        twigs.append((t3, 3))


def spray(seed, sc, entry, aim, leafiness=1.0, leaf_len=0.042, sides=(4, 6), bend=0.18, reach=0.45, fill=50, spread=0.08):
    """Облиственная ветка поперёк кадра, как три прежние клетки (средняя, вытянутая, редкая):
    серая ветка входит с края кадра (entry) и идёт к aim, от неё в обе стороны боковые ветви
    с веточками, листья по всем веточкам и пучками на концах — неровный ком листвы с прутьями
    внутри, без стебля снизу. reach — длина боковых ветвей в долях главной."""
    rnd = random.Random(seed)
    bark = Branches("leaf_twigs", bark_material("spr_twig_bark", (0.13, 0.125, 0.11), rough=0.75))
    mesh = Mesh("leaves")
    margin = leaf_len * 1.2
    d = aim - entry
    main = fit(polyline(entry, d, d.length, 10, rnd, wobble=bend, plane_bias=0.4), margin)
    bark.add(main, 0.0085, 0.0025)
    twigs = [(main, 1)]
    n = rnd.randint(*sides)
    for k in range(n):
        t = 0.12 + 0.8 * (k + rnd.uniform(0.2, 0.8)) / n
        q, ax = point_at(main, t)
        side = ax.cross(DEPTH).normalized() * (1 if (k + seed) % 2 == 0 else -1)
        a = math.radians(rnd.uniform(32, 68))
        d2 = (ax * math.cos(a) + side * math.sin(a) + DEPTH * rnd.gauss(0, 0.2)).normalized()
        l2 = d.length * reach * rnd.uniform(0.7, 1.15) * (1.15 - 0.45 * t)
        sec = fit(polyline(q, d2, l2, 6, rnd, wobble=0.25, plane_bias=0.4), margin)
        bark.add(sec, 0.0048 * (1.1 - 0.5 * t), 0.0014)
        twigs.append((sec, 2))
        for _ in range(rnd.randint(2, 3)):
            q3, ax3 = point_at(sec, rnd.uniform(0.3, 0.85))
            side3 = ax3.cross(DEPTH).normalized() * rnd.choice([-1, 1])
            d3 = (ax3 * 0.7 + side3 * 0.7 + DEPTH * rnd.gauss(0, 0.25)).normalized()
            ter = fit(polyline(q3, d3, l2 * rnd.uniform(0.3, 0.5), 4, rnd, wobble=0.25, plane_bias=0.4), margin)
            bark.add(ter, 0.0024, 0.001)
            twigs.append((ter, 3))
    fill_twigs(bark, twigs, rnd, fill, spread, margin)
    leaves_on(mesh, twigs, rnd, leafiness, leaf_len, bare=(0.15, 0.1))
    bark.link(sc)
    mesh.link(sc, leaf_material())


# ---------------------------------------------------------------------------------------------

SPRITES = {
    "pine_0": lambda sc: pine(101, sc),
    "pine_1": lambda sc: pine(202, sc),
    "pine_2": lambda sc: pine(303, sc),
    "pine_3": lambda sc: pine(404, sc),
    "scale_0": lambda sc: scale(11, sc),
    "scale_1": lambda sc: scale(22, sc),
    "scale_2": lambda sc: scale(33, sc),
    "scale_3": lambda sc: scale(44, sc),
    # Как четыре прежние клетки: ветка снизу слева вверх, плотный круглый ком, ветка поперёк
    # верхней части кадра и редкая ветка слева в нижней части.
    "broadleaf_spr_0": lambda sc: spray(7, sc, Vector((-0.3, 0.0, 0.06)), Vector((0.02, 0.0, 0.92)), leafiness=0.32, leaf_len=0.036, fill=70),
    "broadleaf_spr_2": lambda sc: broadleaf(8, sc, leafiness=0.42, leaf_len=0.036, radius=0.46, height=0.5, stem=False, fill=230),
    "broadleaf_spr_3": lambda sc: spray(9, sc, Vector((-0.47, 0.0, 0.3)), Vector((0.43, 0.0, 0.64)), leafiness=0.3, leaf_len=0.036, fill=65),
    "broadleaf_spr_5": lambda sc: spray(10, sc, Vector((-0.47, 0.0, 0.45)), Vector((0.4, 0.0, 0.2)), leafiness=0.28, leaf_len=0.034, reach=0.4, fill=55),
}


def render(name, out_dir):
    sc = scene()
    add_lights_and_camera(sc)
    SPRITES[name](sc)
    sc.render.filepath = os.path.join(out_dir, f"{name}.png")
    bpy.ops.render.render(write_still=True, scene=sc.name)
    print("спрайт", name, "готов", flush=True)


def main(out_dir, only):
    os.makedirs(out_dir, exist_ok=True)
    for name in SPRITES:
        if only and name not in only:
            continue
        render(name, out_dir)


if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if a != "--"]
    main(args[0], args[1:])
