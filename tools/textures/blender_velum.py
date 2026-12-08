"""Ткань занавеса (velum) апсиды в зале комита: шерсть, крашенная мареной, с вытканными
круглыми медальонами в жемчужной кайме — так выглядят завесы и шёлка VI века (мозаики
Равенны, коптские и сасанидские ткани). Рисунок и ткань делаются и запекаются в Blender
(проверено на 5.3).

Запуск: в Blender (Scripting → Run Script, или через BlenderMCP), либо
    blender --background --python tools/textures/blender_velum.py -- <папка_вывода>
Пишет MrpgVelum_Color.png, _NormalGL.png, _Roughness.png, _AmbientOcclusion.png (2048²,
MRPG_SIZE=1024 — меньше);
их забирает tools/textures/build_surface_textures.py (слой "velum").

Тайл 0,6×0,6 м, бесшовный: 4×4 мелких медальона (⌀ ≈ 11 см) рядами со сдвигом, между
ними — крестики-розетки. Переплетение — саржа 2/2 (диагональный рубчик, видно издали). Маска рисунка считается numpy прямо в Blender и подаётся в материал как
картинка; полотняное переплетение, ворс, неровность пряжи и выцветание — узлы шейдера.
Всё своё, без чужих ассетов.
"""
import bpy, math, os, sys, time
import numpy as np

OUT = globals().get("MRPG_OUT") or (sys.argv[sys.argv.index("--") + 1] if "--" in sys.argv else os.path.join(os.path.expanduser("~"), "mrpg_velum"))
os.makedirs(OUT, exist_ok=True)
NAME = "MrpgVelum"
SIZE = int(globals().get("MRPG_SIZE") or os.environ.get("MRPG_SIZE") or 2048)
PERIOD = 0.6
SCENE = "mrpg_velum"
THREADS = 160          # нитей на тайл (≈ 3,75 мм: плотная шерсть тяжёлой завесы)
MASK = THREADS * 2     # рисунок ткут по ниткам — контуры ступенчатые, по полунитке
GRID = 4               # медальонов на тайл по каждой стороне

prev_scene = bpy.context.window.scene if bpy.context.window else None
sc = bpy.data.scenes.get(SCENE) or bpy.data.scenes.new(SCENE)
for o in list(sc.collection.all_objects):
    bpy.data.objects.remove(o, do_unlink=True)
if bpy.context.window:
    bpy.context.window.scene = sc


def sstep(a, b, x):
    t = np.clip((x - a) / (b - a), 0.0, 1.0)
    return t * t * (3 - 2 * t)


def band(x, lo, hi, soft):
    return sstep(lo - soft, lo + soft, x) * (1 - sstep(hi - soft, hi + soft, x))


def motif():
    """Маски рисунка в координатах тайла (0..1): R — охристый уток, G — сливочный (жемчуг),
    B — индиго; A — тёмный контур. Всё периодично по краям тайла.

    Мелкий узор, как на шёлках и шерстяных завесах VI века: ряды небольших медальонов
    (⌀ ≈ 11 см) в жемчужной кайме, со сдвигом через ряд на полшага; внутри — четырёхлепестковый
    цветок, в промежутках — крестик-розетка. 4×4 медальона на тайл 0,6 м."""
    n = MASK
    u = (np.arange(n) + 0.5) / n
    x, y = np.meshgrid(u, u)
    soft = 0.35 / n
    gold = np.zeros_like(x); cream = np.zeros_like(x); blue = np.zeros_like(x); line = np.zeros_like(x)
    k = GRID
    step = 1.0 / k
    R = 0.36 * step  # радиус медальона (в долях тайла)
    for j in range(-1, k + 1):
        for i in range(-1, k + 1):
            cx = (i + 0.5 + 0.5 * (j % 2)) * step
            cy = (j + 0.5) * step
            dx, dy = x - cx, y - cy
            r = np.hypot(dx, dy)
            if (r < R * 1.15).sum() == 0:
                continue
            th = np.arctan2(dy, dx)
            ring = band(r, 0.86 * R, R, soft)
            pr = 0.92 * R
            m = 16
            a = (th / (2 * np.pi) * m) % 1.0 - 0.5
            pd = np.hypot(a * 2 * np.pi * pr / m, r - pr)
            pearl = 1 - sstep(0.05 * R - soft, 0.05 * R + soft, pd)
            gold += ring * (1 - pearl)
            cream += pearl * ring
            line += band(r, 0.82 * R, 0.86 * R, soft) + band(r, R, R + 0.04 * R, soft)
            # Цветок индиго с охристой серединкой.
            pet = 0.62 * R * (0.45 + 0.55 * np.abs(np.cos(2 * th)) ** 0.8)
            inside = 1 - sstep(pet - soft, pet + soft, r)
            blue += inside * sstep(0.16 * R - soft, 0.16 * R + soft, r)
            gold += 1 - sstep(0.16 * R - soft, 0.16 * R + soft, r)
            line += band(r - pet, -0.05 * R, 0.0, soft) * (r < 0.7 * R)
    # Крестики-розетки в треугольных промежутках между тремя соседними медальонами.
    for j in range(-1, k + 1):
        for i in range(-1, k + 1):
            xa = (i + 0.5 + 0.5 * (j % 2)) * step
            for cx, cy in ((xa + 0.5 * step, (j + 0.5 + 1 / 3) * step), (xa, (j + 0.5 + 2 / 3) * step)):
                dx, dy = x - cx, y - cy
                ax, ay = np.abs(dx), np.abs(dy)
                arm = (np.minimum(ax, ay) < 0.03 * step) & (ax + ay < 0.13 * step)
                gold += arm * 0.8
                cream += np.hypot(dx, dy) < 0.035 * step
    m = np.stack([np.clip(gold, 0, 1), np.clip(cream, 0, 1), np.clip(blue, 0, 1), np.clip(line, 0, 1)], -1)
    im = bpy.data.images.new("velum_motif", n, n, alpha=True, float_buffer=True)
    im.colorspace_settings.name = 'Non-Color'
    im.pixels.foreach_set(m.astype(np.float32).ravel())
    im.pack()
    return im


def material(mask):
    mat = bpy.data.materials.new("velum_wool")
    mat.use_nodes = True
    nt = mat.node_tree
    nt.nodes.clear()
    Nn, L = nt.nodes, nt.links
    out = Nn.new("ShaderNodeOutputMaterial")
    bsdf = Nn.new("ShaderNodeBsdfPrincipled")
    L.new(bsdf.outputs[0], out.inputs[0])
    tc = Nn.new("ShaderNodeTexCoord")

    def math_(op, a, b=None):
        m = Nn.new("ShaderNodeMath"); m.operation = op
        for k, v in enumerate((a, b)):
            if v is None:
                continue
            if isinstance(v, (int, float)):
                m.inputs[k].default_value = v
            else:
                L.new(v, m.inputs[k])
        return m.outputs[0]

    def map_range(src, a, b, c, d):
        m = Nn.new("ShaderNodeMapRange"); m.interpolation_type = 'SMOOTHSTEP'
        m.inputs[1].default_value, m.inputs[2].default_value = a, b
        m.inputs[3].default_value, m.inputs[4].default_value = c, d
        L.new(src, m.inputs[0])
        return m.outputs[0]

    def mix(fac, a, b):
        m = Nn.new("ShaderNodeMix"); m.data_type = 'RGBA'
        if isinstance(fac, float):
            m.inputs["Factor"].default_value = fac
        else:
            L.new(fac, m.inputs["Factor"])
        for slot, v in ((6, a), (7, b)):
            if isinstance(v, tuple):
                m.inputs[slot].default_value = (*v, 1)
            else:
                L.new(v, m.inputs[slot])
        return m.outputs[2]

    uv = tc.outputs["UV"]
    sep = Nn.new("ShaderNodeSeparateXYZ"); L.new(uv, sep.inputs[0])
    # Бесшовный шум: тайл (u, v) кладётся на тор в 4D — (cos u, sin u, cos v, sin v).
    ring = [math_(f, math_('MULTIPLY', sep.outputs[k], 2 * math.pi)) for k in (0, 1) for f in ('COSINE', 'SINE')]

    def noise(scale, detail=4, rough=0.55):
        r = scale / (2 * math.pi)
        n = Nn.new("ShaderNodeTexNoise"); n.noise_dimensions = '4D'
        n.inputs["Scale"].default_value = 1.0
        n.inputs["Detail"].default_value = detail
        n.inputs["Roughness"].default_value = rough
        v = Nn.new("ShaderNodeCombineXYZ")
        for k in range(3):
            L.new(math_('MULTIPLY', ring[k], r), v.inputs[k])
        L.new(v.outputs[0], n.inputs["Vector"])
        L.new(math_('MULTIPLY', ring[3], r), n.inputs["W"])
        return n.outputs["Fac"]

    # Пряжа неровная: нитки слегка гуляют по ширине и толщине.
    wob = math_('MULTIPLY', math_('SUBTRACT', noise(6.0, 3), 0.5), 0.004)
    def threads(coord, phase):
        w = math_('ADD', math_('MULTIPLY', math_('ADD', coord, wob), THREADS), phase)
        s = math_('SINE', math_('MULTIPLY', w, 2 * math.pi))
        return math_('ABSOLUTE', s)
    weft = threads(sep.outputs[1], 0.0)                        # уток — по горизонтали, лицевой
    warp = threads(sep.outputs[0], 0.25)
    # Саржа 2/2: уток идёт поверх двух нитей основы и под двумя, со сдвигом на нить в каждом
    # ряду — по ткани бегут диагональные рубчики.
    col_i = math_('FLOOR', math_('MULTIPLY', sep.outputs[0], THREADS))
    row_i = math_('FLOOR', math_('MULTIPLY', sep.outputs[1], THREADS))
    diag = math_('FLOORED_MODULO', math_('ADD', col_i, row_i), 4.0)
    over = map_range(math_('LESS_THAN', diag, 1.5), 0.0, 1.0, 0.15, 0.85)
    height = math_('ADD', math_('MULTIPLY', weft, over), math_('MULTIPLY', warp, math_('SUBTRACT', 1.0, over)))
    fuzz = noise(THREADS * 2.2, 2, 0.5)
    height = math_('ADD', math_('MULTIPLY', height, 0.8), math_('MULTIPLY', fuzz, 0.35))

    img = Nn.new("ShaderNodeTexImage"); img.image = mask; img.interpolation = 'Closest'
    L.new(uv, img.inputs["Vector"])
    rgb = Nn.new("ShaderNodeSeparateColor"); L.new(img.outputs["Color"], rgb.inputs[0])
    gold, cream, blue = rgb.outputs[0], rgb.outputs[1], rgb.outputs[2]
    line = img.outputs["Alpha"]

    # Марена: глубокий кирпично-красный, неровно прокрашен; рисунок — охра, сливки, индиго.
    dye = noise(3.0, 5, 0.6)
    c = mix(map_range(dye, 0.3, 0.75, 0.0, 1.0), (0.17, 0.022, 0.018), (0.23, 0.036, 0.024))
    c = mix(map_range(noise(22.0, 3), 0.55, 0.8, 0.0, 0.35), c, (0.12, 0.016, 0.015))
    # Рисунок приглушён: индиго выцветшее, «золото» — охристая шерсть, жемчуг — некрашеная.
    c = mix(math_('MULTIPLY', blue, 0.9), c, (0.040, 0.040, 0.070))
    fadeg = map_range(noise(9.0, 3), 0.3, 0.7, 0.0, 1.0)
    c = mix(math_('MULTIPLY', gold, 0.85), c, mix(fadeg, (0.27, 0.15, 0.045), (0.33, 0.2, 0.06)))
    c = mix(math_('MULTIPLY', cream, 0.85), c, (0.36, 0.29, 0.19))
    c = mix(math_('MULTIPLY', line, 0.7), c, (0.07, 0.025, 0.02))
    # Между нитками тень, на макушках нитей — светлее (ворс ловит свет).
    shade = map_range(height, 0.1, 1.0, 0.42, 1.05)
    cm = Nn.new("ShaderNodeMix"); cm.data_type = 'RGBA'; cm.blend_type = 'MULTIPLY'
    cm.inputs["Factor"].default_value = 1.0
    L.new(c, cm.inputs[6])
    sh = Nn.new("ShaderNodeCombineColor")
    for k in range(3):
        L.new(shade, sh.inputs[k])
    L.new(sh.outputs[0], cm.inputs[7])
    L.new(cm.outputs[2], bsdf.inputs["Base Color"])
    # Шерсть матовая; золотистый уток (крашеный шёлк) чуть глаже.
    rough = math_('SUBTRACT', 0.92, math_('MULTIPLY', gold, 0.18))
    L.new(rough, bsdf.inputs["Roughness"])
    bump = Nn.new("ShaderNodeBump"); bump.inputs["Strength"].default_value = 1.0
    bump.inputs["Distance"].default_value = 0.0006
    L.new(math_('ADD', height, math_('MULTIPLY', math_('ADD', gold, cream), 0.25)), bump.inputs["Height"])
    L.new(bump.outputs[0], bsdf.inputs["Normal"])
    # Для AO: высота нитей в канале Emission не нужна — AO печём по рельефу из бампа.
    return mat


mask = motif()
mat = material(mask)
me = bpy.data.meshes.new("velum_plane")
me.from_pydata([(0, 0, 0), (PERIOD, 0, 0), (PERIOD, PERIOD, 0), (0, PERIOD, 0)], [], [(0, 1, 2, 3)])
uvl = me.uv_layers.new(name="UVMap")
for li, (u, v) in enumerate([(0, 0), (1, 0), (1, 1), (0, 1)]):
    uvl.data[li].uv = (u, v)
me.materials.append(mat)
plane = bpy.data.objects.new("velum_plane", me)
sc.collection.objects.link(plane)
tex = mat.node_tree.nodes.new("ShaderNodeTexImage")
mat.node_tree.nodes.active = tex

sc.render.engine = 'CYCLES'
sc.cycles.device = 'CPU'
b = sc.render.bake
b.use_selected_to_active = False
b.margin = 0
b.normal_space = 'TANGENT'
view_layer = sc.view_layers[0]
plane.select_set(True)
view_layer.objects.active = plane
for kind, btype, samples in (("Color", "DIFFUSE", 4), ("NormalGL", "NORMAL", 4), ("Roughness", "ROUGHNESS", 4)):
    im = bpy.data.images.new("velum_" + kind, SIZE, SIZE, alpha=False, float_buffer=(kind == "NormalGL"))
    if kind != "Color":
        im.colorspace_settings.name = 'Non-Color'
    tex.image = im
    sc.cycles.samples = samples
    t = time.time()
    kw = dict(type=btype)
    if btype == "DIFFUSE":
        kw["pass_filter"] = {'COLOR'}
    bpy.ops.object.bake(**kw)
    path = os.path.join(OUT, "%s_%s.png" % (NAME, kind))
    im.filepath_raw = path
    im.file_format = 'PNG'
    im.save(filepath=path)
    print("%s: %.1f с -> %s" % (kind, time.time() - t, path))

if prev_scene and bpy.context.window:
    bpy.context.window.scene = prev_scene
if not globals().get("MRPG_KEEP"):
    for o in list(sc.collection.all_objects):
        bpy.data.objects.remove(o, do_unlink=True)
    bpy.data.scenes.remove(sc)
    for im in ("velum_motif",):
        if im in bpy.data.images:
            bpy.data.images.remove(bpy.data.images[im])
