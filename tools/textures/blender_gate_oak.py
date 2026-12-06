"""Створки крепостных ворот: вертикальные дубовые доски, ряды кованых гвоздей с ржавыми
потёками — моделируется и запекается в Blender (проверено на 5.3, BlenderMCP на ПК владельца).

Запуск: в Blender (Scripting → Run Script, или через BlenderMCP с глобалами MRPG_OUT и
MRPG_SRC), либо
    blender --background --python tools/textures/blender_gate_oak.py -- <папка_вывода> <папка_фото>
В папке фото нужны Wood060_2K-JPG_{Color,NormalGL,Roughness}.jpg (ambientCG, CC0; MRPG_PHOTO_RES=1K —
архив 1K) — волокно
дерева; всё остальное (доски, фаски, щели, гвозди, ржавчина) — своё.
Пишет MrpgGateOak_Color.png, _NormalGL.png, _Roughness.png, _AmbientOcclusion.png (2048²,
MRPG_SIZE=1024 — меньше),
дальше их забирает tools/textures/build_surface_textures.py (слой "gate").

Тайл — 1.2×1.2 м: шесть досок шириной 17–23 см (дуб VI века кололи и тесали, доски неровные),
между досками щели по 4 мм, на рёбрах фаски. Гвозди с квадратной кованой шляпкой (3 см) —
по два на доску в рядах через 30 см (ими доски прибиты к поперечинам с изнанки). Под каждой
шляпкой ржавый потёк вниз по волокну. Доски сплошные по высоте — тайл бесшовный: картинка
дерева повторяется ровно через 1.2 м, щель стоит на краю тайла.
Верх картинки — верх створки (на стенах шейдер кладёт мировой +Y вверх картинки).
"""
import bpy, math, os, random, sys, time

import numpy as np

ARGS = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
OUT = globals().get("MRPG_OUT") or (ARGS[0] if ARGS else os.path.join(os.path.expanduser("~"), "mrpg_gate"))
SRC = globals().get("MRPG_SRC") or (ARGS[1] if len(ARGS) > 1 else OUT)
os.makedirs(OUT, exist_ok=True)
SIZE = int(globals().get("MRPG_SIZE") or os.environ.get("MRPG_SIZE") or 2048)
RES = os.environ.get("MRPG_PHOTO_RES") or "2K"
PERIOD = 1.2
GAP = 0.004
ROWS = [0.15, 0.45, 0.75, 1.05]
TOP = 0.03  # лицо досок над подложкой

rng = random.Random(510)

sc = bpy.data.scenes.get("mrpg_gate") or bpy.data.scenes.new("mrpg_gate")
for o in list(sc.collection.all_objects):
    bpy.data.objects.remove(o, do_unlink=True)
if bpy.context.window:
    bpy.context.window.scene = sc


def photo(kind, non_color):
    path = os.path.join(SRC, "Wood060_%s-JPG_%s.jpg" % (RES, kind))
    im = bpy.data.images.load(path, check_existing=True)
    if non_color:
        im.colorspace_settings.name = 'Non-Color'
    return im


WOOD_C, WOOD_N, WOOD_R = photo("Color", False), photo("NormalGL", True), photo("Roughness", True)

# Ширины досок: случайные, в сумме ровно тайл.
widths = [rng.uniform(0.17, 0.23) for _ in range(6)]
s = sum(widths)
widths = [w * PERIOD / s for w in widths]
edges = [0.0]
for w in widths:
    edges.append(edges[-1] + w)

# Гвозди: (x, y) центров шляпок.
nails = []
for k in range(6):
    x0, x1 = edges[k], edges[k + 1]
    c, w = (x0 + x1) / 2, x1 - x0
    for y in ROWS:
        for side in (-1, 1):
            nails.append((c + side * w * 0.26 + rng.uniform(-0.008, 0.008), y + rng.uniform(-0.01, 0.01)))

# Маска ржавчины в координатах тайла: ореол вокруг шляпки и потёк вниз (с заворотом краёв).
px = SIZE / PERIOD
yy, xx = np.mgrid[0:SIZE, 0:SIZE].astype(np.float32)
xx = (xx + 0.5) / px
yy = (yy + 0.5) / px  # строка 0 буфера Blender — низ картинки, y растёт вверх
rust = np.zeros((SIZE, SIZE), np.float32)
nr = np.random.default_rng(510)
R = int(0.2 * px)
for (nx, ny) in nails:
    length = nr.uniform(0.05, 0.13)
    strength = nr.uniform(0.45, 1.0)
    cx, cy = int(nx * px), int(ny * px)
    ix = np.arange(cx - R // 4, cx + R // 4)
    iy = np.arange(cy - R, cy + R // 4)
    dx = ((ix + 0.5) / px - nx)[None, :]
    dy = ((iy + 0.5) / px - ny)[:, None]
    halo = np.exp(-(dx * dx + dy * dy) / (2 * 0.011 ** 2))
    below = np.clip(-dy, 0, None)
    wide = 0.004 + below * 0.06
    streak = np.where(dy < 0.004, np.exp(-(dx * dx) / (2 * wide ** 2)) * np.exp(-below / length), 0.0)
    rust[np.ix_(iy % SIZE, ix % SIZE)] += ((halo * 0.9 + streak * 1.15) * strength).astype(np.float32)
# Потёк неровный: полосы вдоль волокна (по X мелко, по Y плавно), с заворотом краёв.
# Полосы считаются на сетке 1024 столбцов при любом размере картинки: рисунок потёков тот же,
# у картинки 2048 он просто вдвое глаже.
cols = nr.random(1024).astype(np.float32)
for _ in range(3):
    cols = (cols + np.roll(cols, 1) + np.roll(cols, -1)) / 3
cols = (cols - cols.min()) / (cols.max() - cols.min())
if SIZE != 1024:
    cols = np.interp((np.arange(SIZE) + 0.5) * 1024 / SIZE - 0.5, np.arange(1024), cols, period=1024).astype(np.float32)
noise = cols[None, :] * (0.75 + 0.25 * np.sin(yy * (2 * np.pi / PERIOD) * 9 + cols[None, :] * 6))
rust = np.clip(rust * (0.55 + 0.6 * noise), 0, 1)
mask = bpy.data.images.get("gate_rust") or bpy.data.images.new("gate_rust", SIZE, SIZE, alpha=False, float_buffer=True)
mask.colorspace_settings.name = 'Non-Color'
rgba = np.ones((SIZE * SIZE, 4), np.float32)
rgba[:, :3] = rust.reshape(-1, 1)
mask.pixels.foreach_set(rgba.ravel())
mask.pack()


def node(nt, kind, **inputs):
    n = nt.nodes.new(kind)
    for k, v in inputs.items():
        n.inputs[k].default_value = v
    return n


def plank_material(k):
    mat = bpy.data.materials.new("gate_plank_%d" % k)
    mat.use_nodes = True
    nt = mat.node_tree
    bsdf = nt.nodes["Principled BSDF"]
    uv = nt.nodes.new("ShaderNodeUVMap"); uv.uv_map = "grain"
    tile = nt.nodes.new("ShaderNodeUVMap"); tile.uv_map = "tile"
    col = nt.nodes.new("ShaderNodeTexImage"); col.image = WOOD_C
    nrm = nt.nodes.new("ShaderNodeTexImage"); nrm.image = WOOD_N
    rgh = nt.nodes.new("ShaderNodeTexImage"); rgh.image = WOOD_R
    for t in (col, nrm, rgh):
        nt.links.new(uv.outputs["UV"], t.inputs["Vector"])
    rm = nt.nodes.new("ShaderNodeTexImage"); rm.image = mask; rm.interpolation = 'Linear'
    nt.links.new(tile.outputs["UV"], rm.inputs["Vector"])
    # Старый дуб под дождём и солнцем: светлее и серее полированного фото, у каждой доски свой тон.
    hsv = node(nt, "ShaderNodeHueSaturation", Hue=0.5 + rng.uniform(-0.012, 0.012), Saturation=rng.uniform(0.5, 0.66), Value=rng.uniform(1.05, 1.3))
    nt.links.new(col.outputs["Color"], hsv.inputs["Color"])
    grey = node(nt, "ShaderNodeMix"); grey.data_type = 'RGBA'; grey.blend_type = 'MIX'
    grey.inputs["Factor"].default_value = rng.uniform(0.18, 0.32)
    grey.inputs["B"].default_value = (0.2, 0.17, 0.13, 1)
    nt.links.new(hsv.outputs["Color"], grey.inputs["A"])
    # Ржавчина: рыжий у шляпки, к концу потёка — бурый.
    rust_f = node(nt, "ShaderNodeMath"); rust_f.operation = 'MULTIPLY'
    nt.links.new(rm.outputs["Color"], rust_f.inputs[0])
    rust_f.inputs[1].default_value = 1.0
    rust_c = node(nt, "ShaderNodeMix"); rust_c.data_type = 'RGBA'; rust_c.blend_type = 'MIX'
    nt.links.new(rust_f.outputs["Value"], rust_c.inputs["Factor"])
    rust_c.inputs["B"].default_value = (0.16, 0.055, 0.018, 1)
    nt.links.new(grey.outputs["Result"], rust_c.inputs["A"])
    nt.links.new(rust_c.outputs["Result"], bsdf.inputs["Base Color"])
    mr = node(nt, "ShaderNodeMapRange")
    mr.inputs["To Min"].default_value = 0.68
    mr.inputs["To Max"].default_value = 0.92
    nt.links.new(rgh.outputs["Color"], mr.inputs["Value"])
    nt.links.new(mr.outputs["Result"], bsdf.inputs["Roughness"])
    nm = node(nt, "ShaderNodeNormalMap", Strength=1.3)
    nm.uv_map = "grain"
    nt.links.new(nrm.outputs["Color"], nm.inputs["Color"])
    nt.links.new(nm.outputs["Normal"], bsdf.inputs["Normal"])
    return mat


def plank(k):
    """Доска: сечение с фасками и лёгкой выпуклостью, вытянуто вдоль Y за края тайла."""
    x0, x1 = edges[k] + GAP / 2, edges[k + 1] - GAP / 2
    top = TOP + rng.uniform(-0.002, 0.003)
    tilt = rng.uniform(-0.004, 0.004)
    ch = rng.uniform(0.003, 0.006)
    w = x1 - x0
    prof = [(x0, top - 0.02), (x0, top - ch), (x0 + ch * 0.6, top - ch * 0.15), (x0 + ch * 1.6, top)]
    for f in (0.25, 0.5, 0.75):
        prof.append((x0 + w * f, top + 0.0015 * math.sin(math.pi * f) + rng.uniform(-0.0004, 0.0004)))
    prof += [(x1 - ch * 1.6, top), (x1 - ch * 0.6, top - ch * 0.15), (x1, top - ch), (x1, top - 0.02)]
    pts = [(x, z + tilt * (x - x0) / w) for x, z in prof]
    off = rng.uniform(0, 1)
    ys = [-0.3 + i * 0.15 for i in range(13)]  # -0.3 .. 1.5
    verts, faces, grain, tiles = [], [], [], []
    n = len(pts)
    for y in ys:
        for x, z in pts:
            verts.append((x, y, z))
    for j in range(len(ys) - 1):
        for i in range(n - 1):
            a = j * n + i
            faces.append((a, a + 1, a + 1 + n, a + n))
    me = bpy.data.meshes.new("plank_%d" % k)
    me.from_pydata(verts, [], faces)
    g = me.uv_layers.new(name="grain")
    t = me.uv_layers.new(name="tile")
    # Волокно идёт вдоль доски (по Y): фото повёрнуто, повтор картинки — ровно тайл.
    for poly in me.polygons:
        for li in poly.loop_indices:
            x, y, z = verts[me.loops[li].vertex_index]
            g.data[li].uv = (y / PERIOD, off + x / PERIOD * 1.1)
            t.data[li].uv = (x / PERIOD, y / PERIOD)
    me.materials.append(plank_material(k))
    for p in me.polygons:
        p.use_smooth = True
    sc.collection.objects.link(bpy.data.objects.new("plank_%d" % k, me))
    return top


tops = [plank(k) for k in range(6)]

# Кованый гвоздь: квадратная шляпка, по краям оттянута молотом, сверху — грани от ударов.
iron = bpy.data.materials.new("gate_iron")
iron.use_nodes = True
nt = iron.node_tree
bsdf = nt.nodes["Principled BSDF"]
noise_n = node(nt, "ShaderNodeTexNoise", Scale=180.0, Detail=6.0)
ramp = nt.nodes.new("ShaderNodeValToRGB")
ramp.color_ramp.elements[0].position = 0.5
ramp.color_ramp.elements[0].color = (0.016, 0.014, 0.013, 1)
ramp.color_ramp.elements[1].position = 0.7
ramp.color_ramp.elements[1].color = (0.12, 0.05, 0.022, 1)
nt.links.new(noise_n.outputs["Fac"], ramp.inputs["Fac"])
nt.links.new(ramp.outputs["Color"], bsdf.inputs["Base Color"])
bsdf.inputs["Roughness"].default_value = 0.55
bump = node(nt, "ShaderNodeBump", Strength=0.35, Distance=0.0006)
nt.links.new(noise_n.outputs["Fac"], bump.inputs["Height"])
nt.links.new(bump.outputs["Normal"], bsdf.inputs["Normal"])

nv, nf = [], []
for (x, y) in nails:
    k = max(i for i in range(6) if edges[i] <= x % PERIOD)
    base = tops[k] + 0.001
    a = rng.uniform(-0.2, 0.2)
    half, top_half, h = rng.uniform(0.0135, 0.0155), rng.uniform(0.006, 0.008), rng.uniform(0.006, 0.008)
    rot = lambda u, v: (x + u * math.cos(a) - v * math.sin(a), y + u * math.sin(a) + v * math.cos(a))
    for ox in (-PERIOD, 0, PERIOD):
        for oy in (-PERIOD, 0, PERIOD):
            i0 = len(nv)
            ring = [(-1, -1), (1, -1), (1, 1), (-1, 1)]
            # низ шляпки, оттянутый край, средний пояс и макушка (пирамидка)
            for r, z in ((half, base - 0.001), (half * 0.96, base + h * 0.35), (half * 0.7, base + h * 0.8)):
                for u, v in ring:
                    px_, py_ = rot(u * r, v * r)
                    nv.append((px_ + ox, py_ + oy, z))
            cx, cy = rot(rng.uniform(-0.002, 0.002), rng.uniform(-0.002, 0.002))
            nv.append((cx + ox, cy + oy, base + h))
            for lvl in range(2):
                for i in range(4):
                    a0, a1 = i0 + lvl * 4 + i, i0 + lvl * 4 + (i + 1) % 4
                    nf.append((a0, a1, a1 + 4, a0 + 4))
            tip = i0 + 12
            for i in range(4):
                nf.append((i0 + 8 + i, i0 + 8 + (i + 1) % 4, tip))
nme = bpy.data.meshes.new("nails")
nme.from_pydata(nv, [], nf)
nme.materials.append(iron)
sc.collection.objects.link(bpy.data.objects.new("nails", nme))

# Подложка: в щелях между досками — тёмная глубина.
under = bpy.data.materials.new("gate_under"); under.use_nodes = True
under.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (0.02, 0.015, 0.01, 1)
um = bpy.data.meshes.new("gate_underlay")
um.from_pydata([(-2, -2, -0.01), (4, -2, -0.01), (4, 4, -0.01), (-2, 4, -0.01)], [], [(0, 1, 2, 3)])
um.materials.append(under)
sc.collection.objects.link(bpy.data.objects.new("gate_underlay", um))

pm_me = bpy.data.meshes.new("gate_bake_plane")
pm_me.from_pydata([(0, 0, 0.12), (PERIOD, 0, 0.12), (PERIOD, PERIOD, 0.12), (0, PERIOD, 0.12)], [], [(0, 1, 2, 3)])
uvl = pm_me.uv_layers.new(name="UVMap")
for li, (u, v) in enumerate([(0, 0), (1, 0), (1, 1), (0, 1)]):
    uvl.data[li].uv = (u, v)
pm = bpy.data.materials.new("gate_bake_target"); pm.use_nodes = True
tex = pm.node_tree.nodes.new("ShaderNodeTexImage")
pm.node_tree.nodes.active = tex
pm_me.materials.append(pm)
plane = bpy.data.objects.new("gate_bake_plane", pm_me)
sc.collection.objects.link(plane)

if not sc.world:
    sc.world = bpy.data.worlds.new("gate_world")
# AO — на масштабе щелей между досками и шляпок гвоздей.
sc.world.light_settings.distance = 0.03
sc.render.engine = 'CYCLES'
sc.cycles.device = 'CPU'
b = sc.render.bake
b.use_selected_to_active = True
b.cage_extrusion = 0.0
b.max_ray_distance = 0.3
b.margin = 0
b.normal_space = 'TANGENT'
view_layer = sc.view_layers[0]
for o in sc.collection.all_objects:
    o.select_set(o.type == 'MESH')
view_layer.objects.active = plane
done = {}
for kind, btype, samples in (("Color", "DIFFUSE", 8), ("NormalGL", "NORMAL", 8), ("Roughness", "ROUGHNESS", 8), ("AmbientOcclusion", "AO", 48)):
    im = bpy.data.images.new("gate_" + kind, SIZE, SIZE, alpha=False, float_buffer=(kind == "NormalGL"))
    if kind != "Color":
        im.colorspace_settings.name = 'Non-Color'
    tex.image = im
    sc.cycles.samples = samples
    t = time.time()
    kw = dict(type=btype)
    if btype == "DIFFUSE":
        kw["pass_filter"] = {'COLOR'}
    with bpy.context.temp_override(scene=sc, view_layer=view_layer):
        bpy.ops.object.bake(**kw)
    path = os.path.join(OUT, "MrpgGateOak_%s.png" % kind)
    im.filepath_raw = path
    im.file_format = 'PNG'
    im.save(filepath=path)
    done[kind] = round(time.time() - t, 1)
    print("%s: %.1f с -> %s" % (kind, time.time() - t, path), flush=True)
result = {"out": OUT, "secs": done}
