"""Огородные растения для игры: капуста-крамбе (листовая, как у ромеев VI века: кочанной
ещё не было — рыхлая розетка сизых волнистых листьев на кочерыжке), лук-порей (веер сложенных
перьев с белым ложным стеблем), зелень (салат, мангольд — розетка морщинистых листьев).

Запуск в Blender на ПК через BlenderMCP: exec этого файла, затем `build_all(OUT)`. В сцене
`mrpg_crops` появляются модели (их можно посмотреть и подправить), а в `OUT` пишутся
`crops.bin` (меши для игры) и превью `crops_prev.png`.

Формат crops.bin (little-endian): b"CROP", u32 число мешей; у каждого: u8 длина имени, имя
(utf-8), u32 число вершин, u32 число индексов, вершины (позиция xyz, нормаль xyz, uv — 8 f32;
оси игры: Y вверх), индексы u32. Лист двусторонний (у изнанки своя нормаль).

UV листьев — метка для шейдера (src/shaders/surface.wesl, вид 10): u = 20 + поперёк листа
(0…1, жилка на 0,5), v = вдоль листа (0 у черешка, 1 на кончике); у перьев лука u = 24 + ….
Кочерыжка и стебель — uv (0, 0), без жилок.
"""
import bpy
import bmesh
import math
import os
import random
import struct
from mathutils import Vector

OUT = os.environ.get("MRPG_CROPS_OUT", r"E:\Downloads\mrpg_crops")


def leaf_grid(base, radial, angle0, curl, length, width, cup, wave, freq, nu, nv, rng, tag=20.0, droop=0.0, keel=0.0, twist=0.0):
    """Лист как сетка nu×nv: черешок в `base`, растёт в вертикальной плоскости направления
    `radial` под углом `angle0` к горизонту, изгибается на `curl` к кончику (минус — вниз).
    Края приподняты (`cup`), по краю волна (`wave`, `freq`), `keel` — складка по жилке (лук).
    Возвращает (вершины, uv, грани)."""
    up = Vector((0, 0, 1))
    radial = Vector((radial.x, radial.y, 0)).normalized()
    side = up.cross(radial).normalized()
    # Ось листа — кривая в плоскости (radial, up).
    pts = []
    pos = Vector(base)
    steps = nv
    for j in range(steps + 1):
        v = j / steps
        th = angle0 + curl * v + droop * v * v
        pts.append((pos.copy(), th))
        ds = length / steps
        pos = pos + (radial * math.cos(th) + up * math.sin(th)) * ds
    verts, uvs, faces = [], [], []
    phase = rng.uniform(0, math.tau)
    petiole = 0.2 if tag < 24 else 0.0
    for j, (c, th) in enumerate(pts):
        v = j / steps
        # Полуширина: узкий черешок, широкая середина, круглый кончик (у перьев лука — лента).
        if tag >= 24:
            hw = width * (1.0 - 0.75 * v ** 2.5)
        elif v < petiole:
            hw = width * 0.09
        else:
            t = (v - petiole) / (1.0 - petiole)
            hw = width * (math.sin(math.pi * (0.06 + 0.94 * t)) ** 0.55) * (1.0 - 0.12 * t)
        hw = max(hw, width * 0.05)
        normal = -radial * math.sin(th) + up * math.cos(th)  # «верх» листа
        tw = twist * v
        sd = side * math.cos(tw) + normal * math.sin(tw)
        nn = normal * math.cos(tw) - side * math.sin(tw)
        for i in range(nu + 1):
            u = i / nu
            x = (u - 0.5) * 2.0
            z = cup * width * x * x - keel * width * (1.0 - abs(x))
            # Волна по краю: плавная вдоль листа, у каждого листа своя фаза; к черешку гаснет.
            z += wave * math.sin(v * freq * math.pi + phase + x * 0.8) * abs(x) ** 1.6 * min(1.0, max(0.0, v - petiole) * 4.0)
            p = c + sd * (x * hw) + nn * z
            verts.append(p)
            uvs.append((tag + u, v))
    for j in range(steps):
        for i in range(nu):
            a = j * (nu + 1) + i
            faces.append((a, a + 1, a + nu + 2, a + nu + 1))
    return verts, uvs, faces


def tube(c0, c1, r0, r1, sides):
    verts, uvs, faces = [], [], []
    d = (c1 - c0).normalized()
    a = Vector((1, 0, 0)) if abs(d.z) > 0.9 else Vector((0, 0, 1))
    s = d.cross(a).normalized()
    w = s.cross(d)
    for k, (c, r) in enumerate([(c0, r0), (c1, r1)]):
        for i in range(sides):
            ang = 2 * math.pi * i / sides
            verts.append(c + (s * math.cos(ang) + w * math.sin(ang)) * r)
            uvs.append((0.0, 0.0))
    for i in range(sides):
        j = (i + 1) % sides
        faces.append((i, j, sides + j, sides + i))
    # Торец сверху.
    top = len(verts)
    verts.append(c1)
    uvs.append((0.0, 0.0))
    for i in range(sides):
        faces.append((sides + i, sides + (i + 1) % sides, top))
    return verts, uvs, faces


class Acc:
    def __init__(self):
        self.parts = []  # (verts, uvs, faces, two_sided)

    def add(self, part, two_sided=True):
        v, u, f = part
        self.parts.append((v, u, f, two_sided))


def krambe(rng, k):
    """Капуста листовая: кочерыжка, 6–8 больших сизых листьев лежат розеткой, 4–5 внутренних
    стоят чашей, в сердце 3 молодых свёрнутых листа."""
    acc = Acc()
    stem_h = rng.uniform(0.07, 0.11)
    acc.add(tube(Vector((0, 0, -0.02)), Vector((0, 0, stem_h)), 0.024, 0.02, 7), two_sided=False)
    a0 = rng.uniform(0, math.tau)
    n_out = 7 if k == 0 else 8
    for i in range(n_out):
        a = a0 + i * math.tau / n_out + rng.uniform(-0.25, 0.25)
        r = Vector((math.cos(a), math.sin(a), 0))
        h = rng.uniform(0.0, stem_h * 0.6)
        acc.add(leaf_grid(Vector((0, 0, h)) + r * 0.015, r, math.radians(rng.uniform(42, 58)), -rng.uniform(0.9, 1.3), rng.uniform(0.27, 0.32), rng.uniform(0.11, 0.13), 0.28, 0.014, 5, 4, 6, rng, droop=-0.35))
    for i in range(5):
        a = a0 + 0.4 + i * math.tau / 5 + rng.uniform(-0.2, 0.2)
        r = Vector((math.cos(a), math.sin(a), 0))
        acc.add(leaf_grid(Vector((0, 0, stem_h)) + r * 0.01, r, math.radians(rng.uniform(64, 76)), -rng.uniform(0.4, 0.7), rng.uniform(0.17, 0.21), rng.uniform(0.08, 0.095), 0.45, 0.008, 4, 4, 5, rng))
    for i in range(3):
        a = a0 + 1.1 + i * math.tau / 3
        r = Vector((math.cos(a), math.sin(a), 0))
        acc.add(leaf_grid(Vector((0, 0, stem_h + 0.01)), r, math.radians(82), -0.7, 0.12, 0.055, 0.7, 0.003, 3, 3, 4, rng), two_sided=False)
    return acc


def prason(rng, k):
    """Лук-порей: белый ложный стебель, из него веером 6–8 сложенных по жилке перьев,
    концы отгибаются и поникают."""
    acc = Acc()
    shank = rng.uniform(0.12, 0.16)
    acc.add(tube(Vector((0, 0, -0.03)), Vector((0, 0, shank)), 0.016, 0.014, 7), two_sided=False)
    fan = rng.uniform(0, math.pi)
    n = 7 if k == 0 else 6
    for i in range(n):
        s = -1 if i % 2 == 0 else 1
        a = fan + (0 if s > 0 else math.pi) + rng.uniform(-0.25, 0.25)
        r = Vector((math.cos(a), math.sin(a), 0))
        lift = math.radians(88 - (i // 2) * rng.uniform(8, 13))
        acc.add(leaf_grid(Vector((0, 0, shank * (0.55 + 0.1 * (i // 2)))), r, lift, -rng.uniform(0.5, 1.1), rng.uniform(0.3, 0.42), 0.022, 0.0, 0.002, 3, 2, 8, rng, tag=24.0, droop=-rng.uniform(0.4, 1.0), keel=0.5, twist=rng.uniform(-0.6, 0.6)))
    return acc


def greens(rng, k):
    """Зелень (салат, мангольд): низкая розетка из 9–11 морщинистых овальных листьев."""
    acc = Acc()
    a0 = rng.uniform(0, math.tau)
    n = 10 if k == 0 else 9
    for i in range(n):
        a = a0 + i * 2.39996  # золотой угол — листья по спирали
        r = Vector((math.cos(a), math.sin(a), 0))
        inner = i / n
        ang = math.radians(30 + 45 * inner + rng.uniform(-6, 6))
        acc.add(leaf_grid(Vector((0, 0, 0.005 + 0.02 * inner)), r, ang, -rng.uniform(0.5, 1.0) * (1.2 - inner), rng.uniform(0.15, 0.2) * (1.05 - 0.35 * inner), rng.uniform(0.075, 0.09) * (1.0 - 0.3 * inner), 0.32, 0.01, 9, 4, 5, rng))
    return acc


CROPS = [("krambe", krambe), ("prason", prason), ("greens", greens)]


def to_mesh(name, acc, coll):
    verts, uvs, faces = [], [], []
    for (v, u, f, two) in acc.parts:
        o = len(verts)
        verts.extend(v)
        uvs.extend(u)
        faces.extend([tuple(i + o for i in fa) for fa in f])
        if two:
            o2 = len(verts)
            # Изнанка — те же точки, обход обратный (своя нормаль; лицо и изнанка не
            # рисуются одновременно — задние грани отсекаются).
            verts.extend(v)
            uvs.extend(u)
            faces.extend([tuple(i + o2 for i in reversed(fa)) for fa in f])
    me = bpy.data.meshes.new(name)
    me.from_pydata([tuple(p) for p in verts], [], faces)
    uv = me.uv_layers.new(name="UVMap")
    for poly in me.polygons:
        for li in poly.loop_indices:
            vi = me.loops[li].vertex_index
            uv.data[li].uv = uvs[vi]
    me.update()
    for poly in me.polygons:
        poly.use_smooth = True
    ob = bpy.data.objects.new(name, me)
    coll.objects.link(ob)
    return ob


def export_bin(objs, path):
    out = bytearray(b"CROP")
    out += struct.pack("<I", len(objs))
    for ob in objs:
        me = ob.data
        me.calc_loop_triangles()
        uvl = me.uv_layers.active.data
        corner_normals = me.corner_normals
        key = {}
        vbuf, ibuf = [], []
        for tri in me.loop_triangles:
            ids = []
            for li in tri.loops:
                lo = me.loops[li]
                p = me.vertices[lo.vertex_index].co
                n = corner_normals[li].vector
                u = uvl[li].uv
                # Blender Z вверх → в игре Y вверх: (x, y, z) → (x, z, −y).
                rec = (round(p.x, 5), round(p.z, 5), round(-p.y, 5), round(n.x, 4), round(n.z, 4), round(-n.y, 4), round(u.x, 5), round(u.y, 5))
                if rec not in key:
                    key[rec] = len(vbuf)
                    vbuf.append(rec)
                ids.append(key[rec])
            ibuf.extend(ids)
        nm = ob.name.encode("utf-8")
        out += struct.pack("<B", len(nm)) + nm
        out += struct.pack("<II", len(vbuf), len(ibuf))
        for rec in vbuf:
            out += struct.pack("<8f", *rec)
        out += struct.pack("<%dI" % len(ibuf), *ibuf)
    with open(path, "wb") as f:
        f.write(out)
    return len(out)


def build_all(out=OUT):
    os.makedirs(out, exist_ok=True)
    scene = bpy.data.scenes.get("mrpg_crops") or bpy.data.scenes.new("mrpg_crops")
    for ob in list(scene.objects):
        bpy.data.objects.remove(ob, do_unlink=True)
    coll = scene.collection
    objs = []
    stats = {}
    for name, fn in CROPS:
        for k in range(2):
            rng = random.Random(len(name) * 1000 + k * 77 + 13)
            acc = fn(rng, k)
            ob = to_mesh("%s_%d" % (name, k), acc, coll)
            objs.append(ob)
            stats[ob.name] = len(ob.data.polygons)
    size = export_bin(objs, os.path.join(out, "crops.bin"))
    return {"bytes": size, "polys": stats}


def preview(out=OUT):
    """Превью: модели в ряд на земле под солнцем, вид сверху-сбоку (EEVEE)."""
    scene = bpy.data.scenes["mrpg_crops"]
    for ob in list(scene.objects):
        if ob.type != "MESH" or ob.name.startswith("prev_"):
            if ob.type in ("CAMERA", "LIGHT") or ob.name.startswith("prev_"):
                bpy.data.objects.remove(ob, do_unlink=True)
    meshes = [ob for ob in scene.objects if ob.type == "MESH"]
    leaf = bpy.data.materials.get("prev_leaf") or bpy.data.materials.new("prev_leaf")
    leaf.use_nodes = True
    bsdf = leaf.node_tree.nodes.get("Principled BSDF")
    bsdf.inputs["Base Color"].default_value = (0.08, 0.16, 0.05, 1)
    bsdf.inputs["Roughness"].default_value = 0.6
    for i, ob in enumerate(sorted(meshes, key=lambda o: o.name)):
        ob.location = ((i % 3) * 0.7 - 0.7, (i // 3) * 0.7 - 0.35, 0)
        ob.data.materials.clear()
        ob.data.materials.append(leaf)
    bpy.ops.mesh.primitive_plane_add(size=4)
    ground = bpy.context.active_object
    ground.name = "prev_ground"
    if ground.users_scene[0] != scene:
        for c in ground.users_collection:
            c.objects.unlink(ground)
        scene.collection.objects.link(ground)
    gm = bpy.data.materials.get("prev_soil") or bpy.data.materials.new("prev_soil")
    gm.use_nodes = True
    gm.node_tree.nodes.get("Principled BSDF").inputs["Base Color"].default_value = (0.18, 0.13, 0.08, 1)
    ground.data.materials.clear()
    ground.data.materials.append(gm)
    cam_d = bpy.data.cameras.new("prev_cam")
    cam = bpy.data.objects.new("prev_cam", cam_d)
    scene.collection.objects.link(cam)
    cam.location = (0, -1.95, 1.3)
    cam.rotation_euler = (math.radians(57), 0, 0)
    sun_d = bpy.data.lights.new("prev_sun", "SUN")
    sun_d.energy = 4.0
    sun = bpy.data.objects.new("prev_sun", sun_d)
    sun.rotation_euler = (math.radians(40), math.radians(15), math.radians(30))
    scene.collection.objects.link(sun)
    scene.camera = cam
    scene.render.engine = "BLENDER_EEVEE_NEXT" if "BLENDER_EEVEE_NEXT" in [e.identifier for e in bpy.types.RenderSettings.bl_rna.properties["engine"].enum_items] else "BLENDER_EEVEE"
    scene.render.resolution_x = 1024
    scene.render.resolution_y = 640
    scene.render.filepath = os.path.join(out, "crops_prev.png")
    if scene.world is None:
        scene.world = bpy.data.worlds.new("prev_world")
    scene.world.use_nodes = True
    bg = scene.world.node_tree.nodes.get("Background")
    if bg:
        bg.inputs["Color"].default_value = (0.5, 0.6, 0.75, 1)
        bg.inputs["Strength"].default_value = 0.6
    bpy.ops.render.render(write_still=True, scene=scene.name)
    scene.camera = None
    return scene.render.filepath
