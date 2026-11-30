"""Пифосы Херсонеса VI века для уровня: запускать в Blender на ПК владельца (через BlenderMCP).

Пифос лепили жгутами вручную, а не на круге: стенка чуть кривая, ось заваливается, венчик —
толстый валик с плоским верхом, на плечах — налепные пояса с защипами пальцами. Внутри стенки
просмолены (вино, масло), трещины стягивали свинцовыми скобами. Высота модели — 1 (в игре
масштабируется на `h`), ось Z вверх; экспорт в тот же формат «CROP», что и огородные растения
(tools/models/blender_crops.py), файл assets/models/pithos/pithos.bin.

Меши:
- `pithos_<v>` — тело (обожжённая глина): дно, стенка, пояса, венчик, губа внутрь;
- `pithos_<v>.in` — просмолённое нутро и тёмное содержимое на 0,7 высоты;
- `pithos_<v>.crack` — трещина (тёмная полоска по стенке), `pithos_<v>.clamp` — свинцовые скобы;
- `pithos_lid` — известняковая крышка-плита.

    exec(open(r"E:\\Downloads\\mrpg_crops\\blender_pithos.py").read()); build_all(); preview()
"""

import bpy
import math
import os
import random
import struct

OUT = os.environ.get("MRPG_CROPS_OUT", r"E:\Downloads\mrpg_crops")
UV_H = 1.5  # обычная высота пифоса в игре: развёртка в метрах под неё

# Профиль (высота, радиус) для двух вариантов: яйцевидный и с высокими плечами.
PROFILES = [
    [(0.0, 0.12), (0.03, 0.17), (0.1, 0.235), (0.25, 0.32), (0.42, 0.37), (0.56, 0.383), (0.68, 0.37), (0.8, 0.315), (0.88, 0.25), (0.925, 0.2), (0.945, 0.185)],
    [(0.0, 0.13), (0.03, 0.18), (0.12, 0.25), (0.3, 0.33), (0.5, 0.37), (0.64, 0.385), (0.74, 0.37), (0.83, 0.32), (0.9, 0.245), (0.93, 0.205), (0.95, 0.19)],
]
BANDS = [[0.6, 0.79], [0.66, 0.82]]


def prof_r(prof, z):
    for (z0, r0), (z1, r1) in zip(prof, prof[1:]):
        if z <= z1:
            t = (z - z0) / max(z1 - z0, 1e-6)
            t = t * t * (3 - 2 * t) * 0.35 + t * 0.65
            return r0 + (r1 - r0) * t
    return prof[-1][1]


def make(name, verts, faces, uvs, coll, smooth=True):
    me = bpy.data.meshes.new(name)
    me.from_pydata(verts, [], faces)
    uvl = me.uv_layers.new(name="UVMap")
    for poly in me.polygons:
        for li in poly.loop_indices:
            uvl.data[li].uv = uvs[me.loops[li].vertex_index]
    for poly in me.polygons:
        poly.use_smooth = smooth
    me.update()
    ob = bpy.data.objects.new(name, me)
    coll.objects.link(ob)
    return ob


def grid_faces(na, nv, base=0, flip=False):
    f = []
    for j in range(nv - 1):
        for i in range(na):
            a = base + j * na + i
            b = base + j * na + (i + 1) % na
            c = b + na
            d = a + na
            f.append((a, d, c, b) if flip else (a, b, c, d))
    return f


def pithos(v, coll):
    rng = random.Random(510 + v * 17)
    prof = PROFILES[v]
    bands = BANDS[v]
    na = 36
    ph = [rng.uniform(0, math.tau) for _ in range(6)]
    lean = (rng.uniform(-0.012, 0.012), rng.uniform(-0.012, 0.012))
    notch_n = 46 + v * 6

    def wob(a, z):
        # Ручная лепка: стенка «гуляет» по кругу и по высоте, жгуты чуть читаются.
        w = 1.0 + 0.014 * math.sin(3 * a + ph[0] + z * 2.1) + 0.009 * math.sin(5 * a + ph[1] - z * 3.0)
        w += 0.005 * math.sin(z * 19.0 + ph[2]) * (0.6 + 0.4 * math.sin(a * 2 + ph[3]))
        return w

    def band(a, z):
        s = 0.0
        for zc in bands:
            d = (z - zc - 0.001) / 0.007
            if abs(d) < 3.0:
                notch = abs(math.sin(notch_n * a * 0.5 + ph[4]))
                # Защипы пальцами: пояс то выше, то в ямке; немного неровный по высоте.
                s += 0.016 * math.exp(-d * d) * (0.38 + 0.62 * notch)
        return s

    def axis(z):
        return (lean[0] * z, lean[1] * z)

    # Высоты рядов: гуще у поясов и венчика.
    zs = set()
    k = 0.0
    while k < 0.9:
        zs.add(round(k, 4))
        k += 0.05
    for z in (0.9, 0.915, 0.93):
        zs.add(z)
    zs = sorted(z for z in zs if z <= prof[-1][0])
    rim_rows = []
    rt = prof[-1][1]
    zt = prof[-1][0]
    # Венчик-валик: выходит наружу, плоский верх, губа внутрь.
    for (dr, dz) in [(0.012, 0.004), (0.035, 0.012), (0.046, 0.026), (0.047, 0.042), (0.04, 0.052), (0.02, 0.056), (-0.005, 0.056), (-0.022, 0.05), (-0.03, 0.038)]:
        rim_rows.append((rt + dr, zt + dz))
    verts, uvs = [], []
    rows = []
    for z in zs:
        rows.append((prof_r(prof, z), z, True))
    for r, z in rim_rows:
        rows.append((r, z, False))
    acc = 0.0
    prev = None
    for (r, z, body) in rows:
        if prev is not None:
            acc += math.hypot(r - prev[0], z - prev[1])
        prev = (r, z)
        for i in range(na):
            a = math.tau * i / na
            rr = r * wob(a, z)
            zz = z + (0.0 if body else 0.005 * math.sin(2 * a + ph[5]) + 0.003 * math.sin(5 * a + ph[0]))
            ox, oy = axis(zz)
            verts.append((ox + rr * math.cos(a), oy + rr * math.sin(a), zz))
            # v втрое реже, чем у круговой посуды: швы жгутов ~4 см, а не кольца круга по 12 мм.
            uvs.append((a * 0.36 * UV_H, acc * UV_H * 0.3))
    nv = len(rows)
    faces = grid_faces(na, nv)
    # Дно: плоское, чуть вогнутое.
    c = len(verts)
    verts.append((0.0, 0.0, 0.004))
    uvs.append((0.0, 0.0))
    for i in range(na):
        faces.append((c, (i + 1) % na, i))
    # Налепные пояса с защипами: отдельные кольца-валики поверх стенки, гуще по кругу, чтобы
    # ямки от пальцев читались (у самой стенки — плотнее, чем вся сетка тела).
    nb = 64
    for zc in bands:
        base = len(verts)
        prof_b = [(-0.013, -0.003, 0.0), (-0.005, 0.8, -0.001), (0.003, 1.0, 0.0), (0.012, -0.003, 0.0)]
        for (dz, kpk, _) in prof_b:
            for i in range(nb):
                a = math.tau * (i + 0.5 * (zc > 0.7)) / nb
                pinch = 1.0 if i % 2 == 0 else 0.38
                z = zc + dz - (0.003 if (i % 2 == 1 and kpk > 0) else 0.0)
                off = 0.016 * pinch * kpk if kpk > 0 else kpk
                rr = prof_r(prof, z) * wob(a, z) + off
                ox, oy = axis(z)
                verts.append((ox + rr * math.cos(a), oy + rr * math.sin(a), z))
                uvs.append((a * 0.36 * UV_H, (zc + dz) * UV_H * 0.3))
        faces += grid_faces(nb, len(prof_b), base=base)
    body = make("pithos_%d" % v, verts, faces, uvs, coll)

    # Нутро: от губы венчика вниз по стенке (толщина ~2,5 см), смола; на 0,7 — тёмное содержимое.
    verts, uvs = [], []
    inner = []
    r_lip, z_lip = rim_rows[-1]
    inner.append((r_lip, z_lip))
    z = z_lip - 0.03
    while z > 0.69:
        inner.append((prof_r(prof, min(z, zt)) - 0.028, z))
        z -= 0.03
    for j, (r, z) in enumerate(inner):
        for i in range(na):
            a = math.tau * i / na
            rr = r * wob(a, z)
            # Первый ряд — ровно по губе венчика (с её неровностью), без щели между мешами.
            zz = z + (0.005 * math.sin(2 * a + ph[5]) + 0.003 * math.sin(5 * a + ph[0]) if j == 0 else 0.0)
            ox, oy = axis(zz)
            verts.append((ox + rr * math.cos(a), oy + rr * math.sin(a), zz))
            uvs.append((a * 0.3 * UV_H, z * UV_H))
    # Ряды идут сверху вниз — без переворота грани смотрят внутрь сосуда.
    faces = grid_faces(na, len(inner))
    c = len(verts)
    zb = inner[-1][1]
    ox, oy = axis(zb)
    verts.append((ox, oy, zb))
    uvs.append((0.0, 0.0))
    last = (len(inner) - 1) * na
    for i in range(na):
        faces.append((c, last + i, last + (i + 1) % na))
    make("pithos_%d.in" % v, verts, faces, uvs, coll)

    # Трещина от венчика вниз по плечу и свинцовые скобы поперёк неё.
    a0 = rng.uniform(0, math.tau)
    pts = []
    z = zt - 0.01
    a = a0
    while z > 0.42:
        pts.append((a, z))
        z -= 0.025
        a += rng.uniform(-0.03, 0.03)

    def surf(a, z, off):
        r = prof_r(prof, min(z, zt)) * wob(a, z) + band(a, z) + off
        ox, oy = axis(z)
        return (ox + r * math.cos(a), oy + r * math.sin(a), z)

    verts, uvs, faces = [], [], []
    for (a, z) in pts:
        hw = 0.0035 / max(prof_r(prof, z), 0.1)
        verts.append(surf(a - hw, z, 0.0025))
        verts.append(surf(a + hw, z, 0.0025))
        uvs += [(0, z), (0.01, z)]
    for j in range(len(pts) - 1):
        b = j * 2
        faces.append((b, b + 2, b + 3, b + 1))
    make("pithos_%d.crack" % v, verts, faces, uvs, coll, smooth=False)

    verts, uvs, faces = [], [], []
    for (a, z) in pts[1::3][:4]:
        r = prof_r(prof, z)
        da = 0.055 / r
        # Скоба: плоская свинцовая полоса поперёк трещины, концы утоплены в просверленные дырки.
        cols = 6
        base = len(verts)
        for i in range(cols + 1):
            t = i / cols
            aa = a - da + 2 * da * t
            bulge = 0.006 + 0.004 * math.sin(math.pi * t)
            for dz in (-0.011, 0.011):
                verts.append(surf(aa, z + dz, bulge))
                uvs.append((t * 0.1, dz))
        for i in range(cols):
            p = base + i * 2
            faces.append((p, p + 2, p + 3, p + 1))
        # Торцы полосы до стенки.
        for (i0, dz0) in ((0, 0), (cols, 0)):
            p = base + i0 * 2
            aa = a - da + 2 * da * (i0 / cols)
            q = len(verts)
            verts.append(surf(aa, z - 0.011, -0.002))
            verts.append(surf(aa, z + 0.011, -0.002))
            uvs += [(0, 0), (0, 0.02)]
            faces.append((p, p + 1, q + 1, q) if i0 == 0 else (p, q, q + 1, p + 1))
        for i in range(cols):
            p = base + i * 2
            q = len(verts)
            aa0 = a - da + 2 * da * (i / cols)
            aa1 = a - da + 2 * da * ((i + 1) / cols)
            for dz in (-0.011, 0.011):
                verts.append(surf(aa0, z + dz, -0.002))
                verts.append(surf(aa1, z + dz, -0.002))
                uvs += [(0, 0), (0, 0.01)]
            faces.append((p, q, q + 1, p + 2))
            faces.append((p + 1, p + 3, q + 3, q + 2))
    make("pithos_%d.clamp" % v, verts, faces, uvs, coll, smooth=False)
    return body


def lid(coll):
    """Крышка — грубо отёсанная известняковая плита, чуть шире венчика."""
    rng = random.Random(77)
    na = 28
    verts, uvs, faces = [], [], []
    rings = [(0.0, 0.05), (0.12, 0.05), (0.2, 0.047), (0.232, 0.04), (0.24, 0.02), (0.236, 0.0)]
    ph = rng.uniform(0, math.tau)
    for (r, z) in rings:
        for i in range(na):
            a = math.tau * i / na
            w = 1.0 + 0.04 * math.sin(3 * a + ph) + 0.025 * math.sin(7 * a + ph * 2)
            verts.append((r * w * math.cos(a), r * w * math.sin(a), z + (0.004 * math.sin(5 * a) if r > 0 else 0)))
            uvs.append((r * math.cos(a), r * math.sin(a)))
    faces = grid_faces(na, len(rings), flip=True)
    make("pithos_lid", verts, faces, uvs, coll, smooth=False)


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
            for li in tri.loops:
                lo = me.loops[li]
                p = me.vertices[lo.vertex_index].co
                n = corner_normals[li].vector
                u = uvl[li].uv
                rec = (round(p.x, 5), round(p.z, 5), round(-p.y, 5), round(n.x, 4), round(n.z, 4), round(-n.y, 4), round(u.x, 5), round(u.y, 5))
                if rec not in key:
                    key[rec] = len(vbuf)
                    vbuf.append(rec)
                ibuf.append(key[rec])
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
    scene = bpy.data.scenes.get("mrpg_pithos") or bpy.data.scenes.new("mrpg_pithos")
    for ob in list(scene.objects):
        bpy.data.objects.remove(ob, do_unlink=True)
    coll = scene.collection
    for v in range(2):
        pithos(v, coll)
    lid(coll)
    objs = sorted([o for o in scene.objects if o.type == "MESH"], key=lambda o: o.name)
    for o in objs:
        o.data.validate()
    size = export_bin(objs, os.path.join(out, "pithos.bin"))
    return {"bytes": size, "meshes": {o.name: len(o.data.polygons) for o in objs}}


def preview(out=OUT):
    """Превью: два пифоса и крышка под солнцем (EEVEE), сбоку и сверху."""
    scene = bpy.data.scenes["mrpg_pithos"]
    for ob in list(scene.objects):
        if ob.type in ("CAMERA", "LIGHT") or ob.name.startswith("prev_"):
            bpy.data.objects.remove(ob, do_unlink=True)

    def mat(name, col, rough):
        m = bpy.data.materials.get(name) or bpy.data.materials.new(name)
        m.use_nodes = True
        b = m.node_tree.nodes.get("Principled BSDF")
        b.inputs["Base Color"].default_value = col
        b.inputs["Roughness"].default_value = rough
        return m

    mats = {"": mat("prev_clay", (0.42, 0.2, 0.1, 1), 0.8), "in": mat("prev_pitch", (0.03, 0.025, 0.02, 1), 0.4), "crack": mat("prev_pitch", (0.03, 0.025, 0.02, 1), 0.4), "clamp": mat("prev_lead", (0.25, 0.25, 0.27, 1), 0.5), "lid": mat("prev_stone", (0.6, 0.56, 0.48, 1), 0.9)}
    for ob in [o for o in scene.objects if o.type == "MESH"]:
        kind = ob.name.split(".")[1] if "." in ob.name else ("lid" if "lid" in ob.name else "")
        ob.data.materials.clear()
        ob.data.materials.append(mats[kind])
        v = 1 if ob.name.startswith("pithos_1") else 0
        ob.location = (v * 1.0 - 0.5, 0, 0)
        if ob.name == "pithos_lid":
            ob.location = (1.1, 0.2, 0)
    bpy.ops.mesh.primitive_plane_add(size=6)
    ground = bpy.context.active_object
    ground.name = "prev_ground"
    if ground.users_scene[0] != scene:
        for c in ground.users_collection:
            c.objects.unlink(ground)
        scene.collection.objects.link(ground)
    ground.data.materials.clear()
    ground.data.materials.append(mat("prev_soil", (0.3, 0.26, 0.2, 1), 0.95))
    cam = bpy.data.objects.new("prev_cam", bpy.data.cameras.new("prev_cam"))
    scene.collection.objects.link(cam)
    sun_d = bpy.data.lights.new("prev_sun", "SUN")
    sun_d.energy = 4.0
    sun = bpy.data.objects.new("prev_sun", sun_d)
    sun.rotation_euler = (math.radians(45), math.radians(10), math.radians(-40))
    scene.collection.objects.link(sun)
    scene.camera = cam
    eng = [e.identifier for e in bpy.types.RenderSettings.bl_rna.properties["engine"].enum_items]
    scene.render.engine = "BLENDER_EEVEE_NEXT" if "BLENDER_EEVEE_NEXT" in eng else "BLENDER_EEVEE"
    scene.render.resolution_x = 1024
    scene.render.resolution_y = 640
    if scene.world is None:
        scene.world = bpy.data.worlds.new("prev_world")
    scene.world.use_nodes = True
    bg = scene.world.node_tree.nodes.get("Background")
    if bg:
        bg.inputs[0].default_value = (0.5, 0.6, 0.75, 1)
        bg.inputs[1].default_value = 0.6
    shots = []
    for tag, loc, rot in [("side", (0.3, -4.2, 0.9), (84, 0, 0)), ("top", (0.3, -2.0, 3.0), (36, 0, 0))]:
        cam.location = loc
        cam.rotation_euler = (math.radians(rot[0]), 0, 0)
        scene.render.filepath = os.path.join(out, "pithos_prev_%s.png" % tag)
        bpy.ops.render.render(write_still=True, scene=scene.name)
        shots.append(scene.render.filepath)
    return shots
