"""Рендер атласа виноградной листвы в Blender (на ПК через BlenderMCP или `python3` с bpy).

Вход — карты листьев из `build_vine_atlas.py --maps <папка>`: leaf_<k>_albedo.png (цвет и
контур) и leaf_<k>_height.png (вздутия пластинки между жилками, жилки — бороздки). Здесь
каждый лист — настоящая сетка: пластинка чуть вогнута, сложена по средней жилке, вздутия —
смещением и рельефом; свет — солнце и небо Cycles. Ячейки атласа 2×2 по 512:
0–2 — одиночные листья (черешок внизу посередине), 3 — побег с шестью листьями и усиком.

    render_atlas(maps_dir, out_png)
"""
import math
import os
import random
import sys

import bpy
import bmesh
import numpy as np
from mathutils import Euler, Matrix, Vector

# Ячейка атласа: 1024 — атлас 2048 (MRPG_CELL=512 — прежний 1024; карты листьев — вдвое крупнее ячейки).
CELL = int(os.environ.get("MRPG_CELL") or 1024)
SCENE = "mrpg_vine_leaves"


def scene():
    sc = bpy.data.scenes.get(SCENE) or bpy.data.scenes.new(SCENE)
    for ob in list(sc.objects):
        bpy.data.objects.remove(ob, do_unlink=True)
    sc.render.engine = "CYCLES"
    sc.cycles.samples = 64
    sc.cycles.use_denoising = True
    sc.render.film_transparent = True
    sc.render.resolution_x = CELL
    sc.render.resolution_y = CELL
    sc.render.image_settings.file_format = "PNG"
    sc.render.image_settings.color_mode = "RGBA"
    sc.view_settings.view_transform = "Standard"
    if not sc.world:
        sc.world = bpy.data.worlds.new(SCENE)
    sc.world.use_nodes = True
    bg = sc.world.node_tree.nodes["Background"]
    bg.inputs[0].default_value = (0.75, 0.8, 0.9, 1)
    bg.inputs[1].default_value = 0.6
    sun = bpy.data.objects.new("leaf_sun", bpy.data.lights.new("leaf_sun", "SUN"))
    sun.data.energy = 2.0
    sun.data.angle = math.radians(8)
    sun.rotation_euler = (math.radians(28), math.radians(-14), 0.4)
    sc.collection.objects.link(sun)
    return sc


def leaf_material(k, maps_dir):
    name = f"vine_leaf_{k}"
    m = bpy.data.materials.get(name) or bpy.data.materials.new(name)
    m.use_nodes = True
    nt = m.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    p = nt.nodes.new("ShaderNodeBsdfPrincipled")
    alb = nt.nodes.new("ShaderNodeTexImage")
    alb.image = bpy.data.images.load(os.path.join(maps_dir, f"leaf_{k}_albedo.png"), check_existing=True)
    hgt = nt.nodes.new("ShaderNodeTexImage")
    hgt.image = bpy.data.images.load(os.path.join(maps_dir, f"leaf_{k}_height.png"), check_existing=True)
    hgt.image.colorspace_settings.name = "Non-Color"
    bump = nt.nodes.new("ShaderNodeBump")
    bump.inputs["Strength"].default_value = 0.85
    bump.inputs["Distance"].default_value = 0.004
    nt.links.new(alb.outputs["Color"], p.inputs["Base Color"])
    nt.links.new(alb.outputs["Alpha"], p.inputs["Alpha"])
    nt.links.new(hgt.outputs["Color"], bump.inputs["Height"])
    nt.links.new(bump.outputs["Normal"], p.inputs["Normal"])
    p.inputs["Roughness"].default_value = 0.62
    # Лист тонкий: немного света проходит насквозь.
    try:
        p.inputs["Transmission Weight"].default_value = 0.08
    except KeyError:
        pass
    nt.links.new(p.outputs[0], out.inputs[0])
    return m, hgt.image


def leaf_mesh(k, height_img, rnd):
    """Пластинка 1×1 (черешок — низ середины), сетка 80×80: вогнута, сложена по средней жилке,
    вздутия по карте высот."""
    n = 80
    w, h = height_img.size
    px = np.array(height_img.pixels[:], dtype=np.float32).reshape(h, w, 4)[..., 0]
    bm = bmesh.new()
    uv = bm.loops.layers.uv.new("UVMap")
    verts = []
    fold = rnd.uniform(0.05, 0.09)
    cup = rnd.uniform(0.04, 0.08)
    for j in range(n + 1):
        row = []
        for i in range(n + 1):
            u, v = i / n, j / n
            x, y = u - 0.5, v - 0.6
            r2 = x * x + y * y
            hz = px[min(int(v * (h - 1)), h - 1), min(int(u * (w - 1)), w - 1)]
            z = fold * abs(x) + cup * r2 * 2.0 + hz * 0.012 + 0.02 * math.sin(u * 7.0 + k) * math.sin(v * 5.0)
            row.append(bm.verts.new((x, y, z)))
        verts.append(row)
    for j in range(n):
        for i in range(n):
            f = bm.faces.new((verts[j][i], verts[j][i + 1], verts[j + 1][i + 1], verts[j + 1][i]))
            for l, (a, b) in zip(f.loops, [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)]):
                l[uv].uv = (a / n, b / n)
    me = bpy.data.meshes.new(f"vine_leaf_{k}")
    bm.to_mesh(me)
    bm.free()
    for poly in me.polygons:
        poly.use_smooth = True
    return me


def ortho_camera(sc, loc, rot, scale):
    cam = bpy.data.objects.new("leaf_cam", bpy.data.cameras.new("leaf_cam"))
    cam.data.type = "ORTHO"
    cam.data.ortho_scale = scale
    cam.location = loc
    cam.rotation_euler = rot
    sc.collection.objects.link(cam)
    sc.camera = cam
    return cam


def render(sc, path):
    sc.render.filepath = path
    with bpy.context.temp_override(scene=sc):
        bpy.ops.render.render(write_still=True, scene=sc.name)
    img = bpy.data.images.load(path, check_existing=False)
    w, h = img.size
    a = np.array(img.pixels[:], dtype=np.float32).reshape(h, w, 4)
    bpy.data.images.remove(img)
    return a


def cane(sc, pts, r, name, mat):
    cu = bpy.data.curves.new(name, "CURVE")
    cu.dimensions = "3D"
    cu.bevel_depth = r
    cu.bevel_resolution = 2
    sp = cu.splines.new("POLY")
    sp.points.add(len(pts) - 1)
    for p, q in zip(sp.points, pts):
        p.co = (q.x, q.y, q.z, 1.0)
        p.radius = 1.0
    ob = bpy.data.objects.new(name, cu)
    cu.materials.append(mat)
    sc.collection.objects.link(ob)
    return ob


def plain(name, color, rough=0.8):
    m = bpy.data.materials.get(name) or bpy.data.materials.new(name)
    m.use_nodes = True
    p = m.node_tree.nodes.get("Principled BSDF")
    p.inputs["Base Color"].default_value = color
    p.inputs["Roughness"].default_value = rough
    return m


def render_atlas(maps_dir, out_png, work_dir=None):
    work_dir = work_dir or os.path.dirname(out_png)
    os.makedirs(work_dir, exist_ok=True)
    rnd = random.Random(511)
    cells = []
    mats = []
    meshes = []
    for k in range(4):
        m, himg = leaf_material(k, maps_dir)
        mats.append(m)
        me = leaf_mesh(k, himg, rnd)
        me.materials.append(m)
        meshes.append(me)
    # Одиночные листья: вид сверху, черешок у нижнего края ячейки.
    for k in range(3):
        sc = scene()
        ob = bpy.data.objects.new("leaf", meshes[k])
        sc.collection.objects.link(ob)
        ortho_camera(sc, (0, 0.0, 3), (0, 0, 0), 1.0)
        cells.append(render(sc, os.path.join(work_dir, f"cell_{k}.png")))
    # Побег: лоза снизу вверх, листья поочерёдно, наклонены к зрителю; усик.
    sc = scene()
    brown = plain("vine_cane", (0.2, 0.12, 0.06, 1))
    tend = plain("vine_tendril", (0.32, 0.36, 0.12, 1))
    pts = []
    p = Vector((0, -0.5, 0))
    d = Vector((0, 1, 0))
    for i in range(21):
        pts.append(p.copy())
        d = (d + Vector((rnd.gauss(0, 0.06), 0, 0))).normalized()
        p = p + d * 0.045
    cane(sc, pts, 0.011, "cane", brown)
    nodes = [3, 6, 9, 12, 15, 18]
    for k, ni in enumerate(nodes):
        q = pts[ni]
        side = 1 if k % 2 == 0 else -1
        s = (0.46 - 0.03 * k) * rnd.uniform(0.92, 1.05)
        ob = bpy.data.objects.new(f"sl{k}", meshes[k % 4])
        ob.scale = (s, s, s)
        ang = side * math.radians(rnd.uniform(30, 55))
        tilt = math.radians(rnd.uniform(20, 45))
        ob.rotation_euler = Euler((tilt, 0.0, -ang), "XYZ")
        # Черешок листа (точка (0,-0.6) сетки) — у узла, чуть в сторону.
        base = q + Vector((side * s * 0.12, 0, 0.02 * (k % 2)))
        rot = ob.rotation_euler.to_matrix()
        ob.location = base - rot @ (Vector((0, -0.6, 0)) * s)
        sc.collection.objects.link(ob)
        cane(sc, [q, base], 0.005, f"pet{k}", tend)
    # Усик — спираль из узла.
    t0 = pts[11]
    tp = []
    a = 0.6
    turn = 0.0
    pp = t0.copy()
    for i in range(50):
        tp.append(pp.copy())
        turn += 0.02 + 0.25 * (i / 50) ** 2
        a += turn * 0.4
        pp = pp + Vector((math.cos(a), math.sin(a), 0)) * 0.006
    cane(sc, tp, 0.0025, "tendril", tend)
    ortho_camera(sc, (0, 0.0, 3), (0, 0, 0), 1.02)
    cells.append(render(sc, os.path.join(work_dir, "cell_3.png")))
    # Атлас 2×2 (верхний ряд картинки — ячейки 0 и 1). Пиксели Blender идут снизу вверх.
    atlas = np.zeros((CELL * 2, CELL * 2, 4), np.float32)
    for k, c in enumerate(cells):
        row, col = divmod(k, 2)
        y0 = (1 - row) * CELL
        atlas[y0:y0 + CELL, col * CELL:(col + 1) * CELL] = c
    # Прозрачное — цветом ближнего листа (на мипах края не темнеют).
    a = atlas[..., 3]
    solid = a > 0.12
    rgb = atlas[..., :3].copy()
    filled = solid.copy()
    for _ in range(24):
        acc = np.zeros_like(rgb)
        cnt = np.zeros(a.shape, np.float32)
        for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            m = np.roll(np.roll(filled, dy, 0), dx, 1)
            acc += np.roll(np.roll(rgb, dy, 0), dx, 1) * m[..., None]
            cnt += m
        grow = (~filled) & (cnt > 0)
        rgb[grow] = acc[grow] / cnt[grow][:, None]
        filled |= grow
    rgb[~filled] = rgb[solid].mean(axis=0)
    atlas[..., :3] = rgb
    img = bpy.data.images.new("vine_atlas", CELL * 2, CELL * 2, alpha=True)
    img.pixels = atlas.ravel()
    img.filepath_raw = out_png
    img.file_format = "PNG"
    img.save()
    bpy.data.images.remove(img)
    return {"cells": len(cells), "coverage": [float((c[..., 3] > 0.5).mean()) for c in cells]}


if __name__ == "__main__":
    print(render_atlas(sys.argv[1], sys.argv[2]))
