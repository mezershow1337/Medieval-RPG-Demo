"""Водоросли Херсонеса в Blender: модели четырёх видов и рендер клеток атласа (сбоку, на прозрачном).

На ПК владельца через BlenderMCP (переменная OUT — папка для картинок) или так:
    blender --background --python tools/vegetation/blender_seaweed.py -- E:/Downloads/mrpg_tex/seaweed

Каждый вид строится в кадре 1×1 м (x от −0,5 до 0,5, корень на z = 0) и снимается
ортокамерой спереди в `cell_<n>.png` (1024²). Атлас из клеток собирает
tools/vegetation/pack_seaweed_atlas.py.

  0 — цистозира бородатая (Cystoseira barbata): бурый куст, ветвистые оси в шипиках,
      на концах цепочки воздушных пузырьков;
  1 — зостера (Zostera marina): длинные ленты морской травы, старые буреют;
  2 — ульва (Ulva rigida): волнистые тонкие листы морского салата с дырочками;
  3 — филлофора (Phyllophora crispa): тёмно-красные вильчатые пластины с курчавым краем.
Сцена своя (`mrpg_seaweed`): чужие сцены в открытом файле не трогаются.
"""
import math
import os
import random
import sys

import bpy  # до bmesh: в модуле bpy из pip bmesh появляется только после него
import bmesh  # noqa: E402
from mathutils import Matrix, Vector

if "OUT" not in globals():
    OUT = sys.argv[sys.argv.index("--") + 1] if "--" in sys.argv else os.path.join(os.getcwd(), "seaweed")
# MRPG_RES=2048 — клетки для атласа 2048×2048 (pack_seaweed_atlas.py … 1024).
RES = int(os.environ.get("MRPG_RES") or globals().get("RES", 1024))
ONLY = globals().get("ONLY", None)  # список номеров клеток или None — все
SCENE = "mrpg_seaweed"


# ---------------------------------------------------------------------------------------------
# Сцена


def fresh_scene():
    old = bpy.data.scenes.get(SCENE)
    if old is not None:
        for ob in list(old.objects):
            bpy.data.objects.remove(ob, do_unlink=True)
        for c in list(old.collection.children):
            bpy.data.collections.remove(c)
        bpy.data.scenes.remove(old)
    sc = bpy.data.scenes.new(SCENE)
    sc.render.engine = globals().get("ENGINE", "BLENDER_EEVEE")
    if sc.render.engine == "CYCLES":
        sc.cycles.samples = 24
        sc.cycles.device = "CPU"
    sc.render.film_transparent = True
    sc.render.resolution_x = RES
    sc.render.resolution_y = RES
    sc.render.resolution_percentage = 100
    sc.render.image_settings.file_format = "PNG"
    sc.render.image_settings.color_mode = "RGBA"
    sc.view_settings.view_transform = "Standard"
    sc.view_settings.look = "None"
    try:
        sc.eevee.taa_render_samples = 32
    except AttributeError:
        pass
    w = bpy.data.worlds.new("mrpg_seaweed_world")
    w.use_nodes = True
    bg = w.node_tree.nodes.get("Background")
    bg.inputs[0].default_value = (0.62, 0.66, 0.66, 1.0)
    bg.inputs[1].default_value = 0.5
    sc.world = w
    cam_d = bpy.data.cameras.new("mrpg_seaweed_cam")
    cam_d.type = "ORTHO"
    cam_d.ortho_scale = 1.0
    cam = bpy.data.objects.new("mrpg_seaweed_cam", cam_d)
    cam.location = (0.0, -6.0, 0.5)
    cam.rotation_euler = (math.pi / 2, 0.0, 0.0)
    sc.collection.objects.link(cam)
    sc.camera = cam
    sun_d = bpy.data.lights.new("mrpg_seaweed_sun", "SUN")
    sun_d.energy = 1.7
    sun_d.angle = math.radians(12)
    sun = bpy.data.objects.new("mrpg_seaweed_sun", sun_d)
    sun.rotation_euler = (math.radians(38), math.radians(-18), math.radians(20))
    sc.collection.objects.link(sun)
    return sc


def material(name, ramp, rough=0.55, noise_k=0.25, noise_scale=40.0, sss=0.0, ramp_key="z"):
    """Принципиальный материал: цвет по высоте (z в кадре) через ColorRamp, пятна шумом."""
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    nt = m.node_tree
    for n in list(nt.nodes):
        nt.nodes.remove(n)
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    bsdf = nt.nodes.new("ShaderNodeBsdfPrincipled")
    bsdf.inputs["Roughness"].default_value = rough
    if sss > 0:
        bsdf.inputs["Subsurface Weight"].default_value = sss
        bsdf.inputs["Subsurface Radius"].default_value = (0.02, 0.02, 0.01)
    tc = nt.nodes.new("ShaderNodeTexCoord")
    sep = nt.nodes.new("ShaderNodeSeparateXYZ")
    nt.links.new(tc.outputs["Object"], sep.inputs[0])
    cr = nt.nodes.new("ShaderNodeValToRGB")
    cr.color_ramp.elements.remove(cr.color_ramp.elements[1])
    e0 = cr.color_ramp.elements[0]
    e0.position, e0.color = ramp[0][0], ramp[0][1] + (1.0,)
    for pos, col in ramp[1:]:
        e = cr.color_ramp.elements.new(pos)
        e.color = col + (1.0,)
    nt.links.new(sep.outputs[{"x": 0, "y": 1, "z": 2}[ramp_key]], cr.inputs[0])
    noise = nt.nodes.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value = noise_scale
    noise.inputs["Detail"].default_value = 6.0
    nt.links.new(tc.outputs["Object"], noise.inputs["Vector"])
    mixn = nt.nodes.new("ShaderNodeMix")
    mixn.data_type = "RGBA"
    mixn.blend_type = "MULTIPLY"
    mixn.inputs["Factor"].default_value = noise_k
    nt.links.new(cr.outputs["Color"], mixn.inputs["A"])
    nt.links.new(noise.outputs["Color"], mixn.inputs["B"])
    bright = nt.nodes.new("ShaderNodeBrightContrast")
    bright.inputs["Bright"].default_value = 0.06 * noise_k
    nt.links.new(mixn.outputs["Result"], bright.inputs["Color"])
    nt.links.new(bright.outputs["Color"], bsdf.inputs["Base Color"])
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    return m


def obj_from_bm(bm, name, coll, mats):
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    for m in mats:
        me.materials.append(m)
    for p in me.polygons:
        p.use_smooth = True
    ob = bpy.data.objects.new(name, me)
    coll.objects.link(ob)
    return ob


# ---------------------------------------------------------------------------------------------
# Геометрия


def frame_vec(t):
    """Два перпендикуляра к направлению t."""
    up = Vector((0, 0, 1)) if abs(t.z) < 0.95 else Vector((1, 0, 0))
    a = t.cross(up).normalized()
    b = t.cross(a).normalized()
    return a, b


def tube(bm, pts, radii, ring=6, mat=0):
    """Труба вдоль ломаной с меняющимся радиусом (концы закрыты)."""
    rings = []
    for i, p in enumerate(pts):
        t = (pts[min(i + 1, len(pts) - 1)] - pts[max(i - 1, 0)]).normalized()
        a, b = frame_vec(t)
        r = radii[i]
        rings.append([bm.verts.new(p + (a * math.cos(k / ring * math.tau) + b * math.sin(k / ring * math.tau)) * r) for k in range(ring)])
    for i in range(len(rings) - 1):
        for k in range(ring):
            f = bm.faces.new((rings[i][k], rings[i][(k + 1) % ring], rings[i + 1][(k + 1) % ring], rings[i + 1][k]))
            f.material_index = mat
    for rg in (rings[0], rings[-1][::-1]):
        f = bm.faces.new(rg)
        f.material_index = mat


def ribbon(bm, pts, widths, side, twist=0.0, mat=0, ruffle=0.0, seed=0.0):
    """Плоская лента вдоль ломаной; `side` — направление ширины у корня, крутится на `twist` рад."""
    rows = []
    n = len(pts)
    for i, p in enumerate(pts):
        t = (pts[min(i + 1, n - 1)] - pts[max(i - 1, 0)]).normalized()
        s = (side - t * side.dot(t)).normalized()
        s = Matrix.Rotation(twist * i / max(n - 1, 1), 4, t) @ s
        nrm = t.cross(s).normalized()
        w = widths[i] * 0.5
        rl = math.sin(i * 0.8 + seed) * ruffle * widths[i]
        rows.append((bm.verts.new(p - s * w + nrm * rl), bm.verts.new(p), bm.verts.new(p + s * w - nrm * rl)))
    for i in range(n - 1):
        for k in range(2):
            f = bm.faces.new((rows[i][k], rows[i][k + 1], rows[i + 1][k + 1], rows[i + 1][k]))
            f.material_index = mat


def path(rnd, start, direction, length, segs, wobble, bend=Vector((0, 0, 0))):
    pts = [start.copy()]
    d = direction.normalized()
    for i in range(segs):
        d = (d + Vector((rnd.gauss(0, wobble), rnd.gauss(0, wobble * 0.6), rnd.gauss(0, wobble * 0.3))) + bend / segs).normalized()
        p = pts[-1] + d * (length / segs)
        p.x = max(-0.47, min(0.47, p.x))
        p.z = max(0.0, min(0.98, p.z))
        pts.append(p)
    return pts


def spherical(rnd, spread):
    """Направление вверх с разбросом."""
    a = rnd.uniform(0, math.tau)
    tilt = rnd.uniform(0, spread)
    return Vector((math.sin(tilt) * math.cos(a), math.sin(tilt) * math.sin(a) * 0.6, math.cos(tilt)))


# ---------------------------------------------------------------------------------------------
# Виды


def cystoseira(coll, rnd):
    bm = bmesh.new()
    tips = []

    def branch(start, d, length, r0, level):
        segs = max(4, int(length / 0.02))
        pts = path(rnd, start, d, length, segs, 0.09, bend=Vector((rnd.gauss(0, 0.25), 0, 0)))
        radii = [max(r0 * (1 - 0.55 * i / segs), 0.0028) for i in range(segs + 1)]
        tube(bm, pts, radii, ring=6 if level < 2 else 4)
        # Шипики-веточки (ramuli) по всей оси.
        for i in range(1, segs + 1):
            for _ in range(5):
                k = rnd.random()
                p = pts[i - 1].lerp(pts[i], k)
                t = (pts[i] - pts[i - 1]).normalized()
                a, b = frame_vec(t)
                ang = rnd.uniform(0, math.tau)
                out = (a * math.cos(ang) + b * math.sin(ang)) * 0.8 + t * 0.6
                ln = rnd.uniform(0.012, 0.026) * (1.0 - 0.15 * level)
                tube(bm, [p, p + out.normalized() * ln], [max(radii[i] * 0.5, 0.0017), 0.0006], ring=3)
        if level < 3:
            for _ in range(rnd.randint(2, 4) if level == 0 else rnd.randint(1, 3)):
                i = int(rnd.uniform(0.25, 0.85) * segs)
                t = (pts[i + 1] - pts[i]).normalized()
                a, _ = frame_vec(t)
                side = rnd.choice([-1, 1])
                nd = (t + a * side * rnd.uniform(0.4, 0.9) + Vector((0, rnd.gauss(0, 0.3), 0))).normalized()
                branch(pts[i], nd, length * rnd.uniform(0.38, 0.6), radii[i] * 0.72, level + 1)
        tips.append((pts[-1], (pts[-1] - pts[-2]).normalized()))

    for j in range(12):
        start = Vector((rnd.gauss(0, 0.02), rnd.gauss(0, 0.02), 0.0))
        branch(start, spherical(rnd, 0.5), rnd.uniform(0.45, 0.8), rnd.uniform(0.011, 0.015), 0)
    # Воздушные пузырьки (аэроцисты) на концах части ветвей — отдельный материал, светлее.
    for p, t in tips:
        if rnd.random() < 0.5:
            continue
        for k in range(rnd.randint(1, 3)):
            c = p - t * (k * 0.022 + 0.004)
            m = bmesh.ops.create_uvsphere(bm, u_segments=8, v_segments=6, radius=1.0)
            r1 = rnd.uniform(0.0045, 0.007)
            rot = t.to_track_quat("Z", "Y").to_matrix().to_4x4()
            mat = Matrix.Translation(c) @ rot @ Matrix.Diagonal((r1, r1, r1 * 1.7, 1.0))
            bmesh.ops.transform(bm, matrix=mat, verts=m["verts"])
            for f in {f for v in m["verts"] for f in v.link_faces}:
                f.material_index = 1
    # Подошва-прикрепление.
    m = bmesh.ops.create_uvsphere(bm, u_segments=10, v_segments=6, radius=1.0)
    bmesh.ops.transform(bm, matrix=Matrix.Diagonal((0.035, 0.03, 0.012, 1.0)), verts=m["verts"])
    body = material("mrpg_cysto", [(0.0, (0.03, 0.018, 0.004)), (0.25, (0.09, 0.055, 0.01)), (0.6, (0.19, 0.13, 0.025)), (0.95, (0.3, 0.22, 0.04))], rough=0.5, noise_k=0.3)
    ves = material("mrpg_cysto_ves", [(0.0, (0.16, 0.11, 0.025)), (1.0, (0.36, 0.27, 0.06))], rough=0.3, noise_k=0.15)
    return obj_from_bm(bm, "cystoseira", coll, [body, ves])


def zostera(coll, rnd):
    bm = bmesh.new()
    for j in range(24):
        start = Vector((rnd.gauss(0, 0.07), rnd.gauss(0, 0.05), 0.0))
        d = Vector((rnd.gauss(0, 0.12), rnd.gauss(0, 0.1), 1.0))
        ln = rnd.uniform(0.45, 0.95)
        pts = path(rnd, start, d, ln, 30, 0.018, bend=Vector((rnd.gauss(0, 0.6), rnd.gauss(0, 0.3), 0)))
        w = rnd.uniform(0.02, 0.028)
        widths = [w * (0.7 + 0.3 * min(1.0, i / 6)) * (1.0 - 0.2 * i / 30) for i in range(31)]
        widths[-1] *= 0.5
        side = Vector((math.cos(rnd.uniform(-0.6, 0.6)), math.sin(rnd.uniform(-0.6, 0.6)), 0))
        ribbon(bm, pts, widths, side, twist=rnd.gauss(0, 0.9), mat=rnd.choice([0, 0, 0, 1, 2]))
    fresh = material("mrpg_zostera", [(0.0, (0.015, 0.045, 0.008)), (0.25, (0.04, 0.12, 0.018)), (0.75, (0.09, 0.23, 0.035)), (1.0, (0.16, 0.25, 0.05))], rough=0.45, noise_k=0.2, noise_scale=60)
    mid = material("mrpg_zostera_mid", [(0.0, (0.03, 0.05, 0.012)), (0.5, (0.1, 0.17, 0.05)), (1.0, (0.24, 0.22, 0.08))], rough=0.5, noise_k=0.3, noise_scale=60)
    old = material("mrpg_zostera_old", [(0.0, (0.04, 0.05, 0.015)), (0.4, (0.15, 0.15, 0.05)), (1.0, (0.3, 0.24, 0.1))], rough=0.6, noise_k=0.45, noise_scale=70)
    return obj_from_bm(bm, "zostera", coll, [fresh, mid, old])


def ulva(coll, rnd):
    bm = bmesh.new()
    for j in range(9):
        h = rnd.uniform(0.3, 0.6)
        w = h * rnd.uniform(0.6, 0.85)
        yaw = rnd.uniform(-0.9, 0.9)
        tilt = rnd.gauss(0, 0.35)
        base = Vector((rnd.gauss(0, 0.08), rnd.gauss(0, 0.06), 0.0))
        lobes = rnd.randint(3, 6)
        ph = rnd.uniform(0, math.tau)
        rings, around = 10, 64
        grid = []
        for ri in range(rings + 1):
            u = ri / rings
            row = []
            for ai in range(around):
                a = ai / around * math.tau
                edge = 1.0 + 0.1 * math.sin(lobes * a + ph) + 0.03 * math.sin(7 * a + ph * 3)
                lx = math.sin(a) * w * 0.5 * edge * u
                lz = (1.0 - math.cos(a)) * h * 0.5 * edge * u
                pinch = 0.3 + 0.7 * min(1.0, lz / (h * 0.15) if h > 0 else 1.0)
                lx *= pinch
                # Гофр: край волнится сильнее середины.
                ly = math.sin(a * (lobes + 2) + ph) * 0.03 * u ** 2.0 + math.sin(a * 3 + ph) * 0.02 * u
                p = Vector((lx, ly, lz))
                p = Matrix.Rotation(tilt, 3, "X") @ (Matrix.Rotation(yaw, 3, "Z") @ p)
                row.append(bm.verts.new(base + p + Vector((0, 0, 0.004))))
            grid.append(row)
        for ri in range(rings):
            for ai in range(around):
                if ri > 2 and rnd.random() < 0.012:
                    continue  # дырочка
                bm.faces.new((grid[ri][ai], grid[ri][(ai + 1) % around], grid[ri + 1][(ai + 1) % around], grid[ri + 1][ai]))
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-5)
    m = material("mrpg_ulva", [(0.0, (0.06, 0.16, 0.035)), (0.3, (0.16, 0.36, 0.08)), (0.65, (0.25, 0.5, 0.12)), (1.0, (0.33, 0.58, 0.16))], rough=0.35, noise_k=0.2, noise_scale=25)
    return obj_from_bm(bm, "ulva", coll, [m])


def phyllophora(coll, rnd):
    bm = bmesh.new()

    def blade(start, d, length, w0, level, side):
        segs = 24
        pts = path(rnd, start, d, length, segs, 0.05, bend=Vector((rnd.gauss(0, 0.3), 0, 0)))
        widths = [w0 * (0.15 + 0.85 * min(1.0, i / segs * 1.5) ** 0.8) for i in range(segs + 1)]
        ribbon(bm, pts, widths, side, twist=rnd.gauss(0, 0.2), ruffle=0.14, seed=rnd.uniform(0, 9))
        if level < 2:
            t = (pts[-1] - pts[-2]).normalized()
            a, _ = frame_vec(t)
            for sgn in (-1, 1):
                if rnd.random() < 0.85:
                    blade(pts[-1] - t * 0.01, (t + a * sgn * rnd.uniform(0.35, 0.6)).normalized(), length * rnd.uniform(0.55, 0.75), widths[-1] * 0.7, level + 1, side)

    for j in range(10):
        start = Vector((rnd.gauss(0, 0.09), rnd.gauss(0, 0.06), 0.0))
        side = Vector((math.cos(rnd.uniform(-0.7, 0.7)), math.sin(rnd.uniform(-0.7, 0.7)), 0))
        blade(start, spherical(rnd, 0.6), rnd.uniform(0.2, 0.3), rnd.uniform(0.1, 0.14), 0, side)
    m = material("mrpg_phyllo", [(0.0, (0.06, 0.006, 0.01)), (0.3, (0.17, 0.02, 0.03)), (0.7, (0.3, 0.05, 0.06)), (1.0, (0.4, 0.1, 0.09))], rough=0.4, noise_k=0.25, noise_scale=35)
    return obj_from_bm(bm, "phyllophora", coll, [m])


BUILDERS = [cystoseira, zostera, ulva, phyllophora]


def main():
    os.makedirs(OUT, exist_ok=True)
    sc = fresh_scene()
    done = []
    for k, build in enumerate(BUILDERS):
        if ONLY is not None and k not in ONLY:
            continue
        coll = bpy.data.collections.new(f"mrpg_seaweed_{k}")
        sc.collection.children.link(coll)
        build(coll, random.Random(510 + k))
    for k in range(len(BUILDERS)):
        coll = bpy.data.collections.get(f"mrpg_seaweed_{k}")
        if coll is None:
            continue
        for c in sc.collection.children:
            c.hide_render = c is not coll
        sc.render.filepath = os.path.join(OUT, f"cell_{k}.png")
        bpy.ops.render.render(write_still=True, scene=sc.name)
        done.append(sc.render.filepath)
    return done


result = {"written": main()}
