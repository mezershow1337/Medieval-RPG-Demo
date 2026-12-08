"""Пол зала приёмов комита: крупные плиты проконнесского мрамора вперевязку — моделируется
и запекается в Blender (проверено на 5.3).

Запуск: в Blender (Scripting → Run Script, или через BlenderMCP), либо
    blender --background --python tools/textures/blender_hall_floor.py -- <папка_вывода>
Пишет MrpgHallFloor_Color.png, _NormalGL.png, _Roughness.png, _AmbientOcclusion.png (2048²,
MRPG_SIZE=1024 — меньше),
дальше их забирает tools/textures/build_surface_textures.py (слой "hallfloor").

Тайл — 3,6×3,6 м: плиты 1,2×0,6 м, 3×6, 6 рядов, нечётные сдвинуты на полплиты (так клали полы
залов и базилик VI века: мрамор с Проконнеса, белый с серо-голубыми прожилками). Геометрия
выходит за края тайла и повторяется с тем же «случайным» разбросом по модулю тайла, поэтому
текстура бесшовная. У каждой плиты свой оттенок, рисунок и направление жил, лёгкий перекос
(плиты не лежат идеально ровно), фаска по кромкам, царапины и волосяные трещины по жилам; в швах —
тёмная затирка с грязью. Всё своё, без чужих ассетов.
"""
import bpy, bmesh, math, os, random, sys, time

OUT = globals().get("MRPG_OUT") or (sys.argv[sys.argv.index("--") + 1] if "--" in sys.argv else os.path.join(os.path.expanduser("~"), "mrpg_floor"))
os.makedirs(OUT, exist_ok=True)
NAME = "MrpgHallFloor"
SIZE = int(globals().get("MRPG_SIZE") or os.environ.get("MRPG_SIZE") or 2048)
PERIOD = 3.6
SW, SD = 1.2, 0.6      # плита: длина и ширина, м
COLS, ROWS = 3, 6
JOINT = 0.007          # шов, м
SCENE = "mrpg_hall_floor"

prev_scene = bpy.context.window.scene if bpy.context.window else None
sc = bpy.data.scenes.get(SCENE) or bpy.data.scenes.new(SCENE)
for o in list(sc.collection.all_objects):
    bpy.data.objects.remove(o, do_unlink=True)
if bpy.context.window:
    bpy.context.window.scene = sc


def rnd(i, j, k):
    return random.Random("hallfloor:%d:%d:%d" % (i % COLS, j % ROWS, k))


# Тёмная (bigio) плита — одна на тайл: две и больше в повторе тайла складывались в «шахматку».
DARK = set(random.Random("hallfloor:dark").sample(range(COLS * ROWS), 1))


def slab_mesh():
    bm = bmesh.new()
    w, d, t = SW - JOINT, SD - JOINT, 0.04
    vs = [bm.verts.new((x, y, z)) for z in (-t, 0.0) for y in (-d / 2, d / 2) for x in (-w / 2, w / 2)]
    for f in [(0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)]:
        bm.faces.new([vs[i] for i in f])
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    me = bpy.data.meshes.new("slab")
    bm.to_mesh(me)
    bm.free()
    return me


def marble():
    """Проконнесский мрамор: серовато-белый с мягкими серо-голубыми полосами слоя и редкими
    тонкими жилками; изредка плита потемнее (bigio). Плита — свой срез блока: сдвиг координат,
    поворот слоя и оттенок берутся из seed плиты."""
    mat = bpy.data.materials.new("proconnesian")
    mat.use_nodes = True
    nt = mat.node_tree
    nt.nodes.clear()
    Nn, L = nt.nodes, nt.links
    out = Nn.new("ShaderNodeOutputMaterial")
    bsdf = Nn.new("ShaderNodeBsdfPrincipled")
    L.new(bsdf.outputs[0], out.inputs[0])
    tc = Nn.new("ShaderNodeTexCoord")
    seed = Nn.new("ShaderNodeAttribute"); seed.attribute_type = 'OBJECT'; seed.attribute_name = "seed"
    ang = Nn.new("ShaderNodeAttribute"); ang.attribute_type = 'OBJECT'; ang.attribute_name = "vein"
    tone = Nn.new("ShaderNodeAttribute"); tone.attribute_type = 'OBJECT'; tone.attribute_name = "tone"
    band = Nn.new("ShaderNodeAttribute"); band.attribute_type = 'OBJECT'; band.attribute_name = "band"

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

    def map_range(src, a, b, c, d, smooth=False):
        m = Nn.new("ShaderNodeMapRange")
        if smooth:
            m.interpolation_type = 'SMOOTHSTEP'
        m.inputs[1].default_value, m.inputs[2].default_value = a, b
        m.inputs[3].default_value, m.inputs[4].default_value = c, d
        L.new(src, m.inputs[0])
        return m.outputs[0]

    def mix(fac, a, b, blend='MIX'):
        m = Nn.new("ShaderNodeMix"); m.data_type = 'RGBA'; m.blend_type = blend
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

    def vmath(op, a, b):
        m = Nn.new("ShaderNodeVectorMath"); m.operation = op
        for k, v in enumerate((a, b)):
            if isinstance(v, tuple):
                m.inputs[k].default_value = v
            else:
                L.new(v, m.inputs[k])
        return m.outputs[0]

    # Координаты среза: объектные, сдвинутые на seed и повёрнутые на угол слоя плиты.
    off = Nn.new("ShaderNodeCombineXYZ")
    s37 = math_('MULTIPLY', seed.outputs["Fac"], 37.0)
    L.new(s37, off.inputs[0]); L.new(math_('MULTIPLY', seed.outputs["Fac"], 23.0), off.inputs[1]); L.new(s37, off.inputs[2])
    rot = Nn.new("ShaderNodeVectorRotate"); rot.rotation_type = 'Z_AXIS'
    L.new(tc.outputs["Object"], rot.inputs["Vector"]); L.new(ang.outputs["Fac"], rot.inputs["Angle"])
    P = vmath('ADD', rot.outputs[0], off.outputs[0])

    def noise(scale, detail=6, rough=0.55, dist=0.0, vec=None):
        n = Nn.new("ShaderNodeTexNoise")
        n.inputs["Scale"].default_value = scale
        n.inputs["Detail"].default_value = detail
        n.inputs["Roughness"].default_value = rough
        n.inputs["Distortion"].default_value = dist
        L.new(vec or P, n.inputs["Vector"])
        return n

    # Искривлённые координаты: слой в мраморе не прямой, его мнёт.
    warp = noise(0.9, 3, 0.5)
    Pw = vmath('ADD', P, vmath('MULTIPLY', vmath('SUBTRACT', warp.outputs["Color"], (0.5, 0.5, 0.5)), (0.35, 0.12, 0.35)))

    # Полосы слоя: широкие и мягкие, разной силы, — характерная «полосатость» проконнеса.
    wave = Nn.new("ShaderNodeTexWave"); wave.wave_type = 'BANDS'; wave.bands_direction = 'Y'
    wave.wave_profile = 'SIN'
    wave.inputs["Scale"].default_value = 1.1
    wave.inputs["Distortion"].default_value = 3.0
    wave.inputs["Detail"].default_value = 3.0
    wave.inputs["Detail Scale"].default_value = 1.2
    L.new(Pw, wave.inputs["Vector"])
    strata = map_range(wave.outputs["Fac"], 0.25, 1.0, 0.0, 1.0, True)
    fade = map_range(noise(0.6, 2, 0.5).outputs["Fac"], 0.35, 0.7, 0.15, 1.0, True)
    strata = math_('MULTIPLY', math_('MULTIPLY', strata, fade), band.outputs["Fac"])
    # Тонкие жилки: изолиния шума с крупным масштабом — длинные ломаные линии, местами пропадают.
    def veinlet(scale, width, seedvec):
        n = noise(scale, 3, 0.5, 0.0, vmath('ADD', Pw, seedvec))
        d = math_('ABSOLUTE', math_('SUBTRACT', n.outputs["Fac"], 0.5))
        line = map_range(d, 0.0, width, 1.0, 0.0, True)
        keep = map_range(noise(scale * 0.8, 2, 0.5, 0.0, vmath('ADD', P, seedvec)).outputs["Fac"], 0.48, 0.62, 0.0, 1.0, True)
        return math_('MULTIPLY', line, keep)
    v1 = veinlet(0.6, 0.006, (3.1, 7.7, 1.3))
    # Сетка волосяных жилок («кракле»): края ячеек Вороного по искривлённым координатам.
    vor = Nn.new("ShaderNodeTexVoronoi"); vor.feature = 'DISTANCE_TO_EDGE'
    vor.inputs["Scale"].default_value = 2.2
    vor.inputs["Detail"].default_value = 2.0
    vor.inputs["Randomness"].default_value = 1.0
    L.new(vmath('ADD', vmath('MULTIPLY', Pw, (1.0, 1.6, 1.0)), (11.0, 2.0, 5.0)), vor.inputs["Vector"])
    v2 = map_range(vor.outputs["Distance"], 0.0, 0.012, 1.0, 0.0, True)
    v2 = math_('MULTIPLY', v2, map_range(noise(1.1, 2, 0.5, 0.0, vmath('ADD', P, (5.0, 9.0, 1.0))).outputs["Fac"], 0.5, 0.64, 0.0, 1.0, True))
    veins = math_('MAXIMUM', v1, math_('MULTIPLY', v2, 0.55))
    cloud = noise(2.4, 8, 0.62, 0.3)

    # Оттенок плиты: серовато-белые, тёплые кремовые и редкие тёмно-серые (tone задаёт плита).
    ramp = Nn.new("ShaderNodeValToRGB")
    cr = ramp.color_ramp
    # Цвета линейные (≈ sRGB 0,50 … 0,72): полированный мрамор в зале не «снег», а тёплый серый.
    stops = [(0.0, (0.24, 0.25, 0.27)), (0.18, (0.28, 0.29, 0.31)), (0.3, (0.38, 0.39, 0.40)),
             (0.65, (0.44, 0.44, 0.43)), (1.0, (0.47, 0.45, 0.40))]
    cr.elements[0].position, cr.elements[0].color = stops[0][0], (*stops[0][1], 1)
    cr.elements[1].position, cr.elements[1].color = stops[-1][0], (*stops[-1][1], 1)
    for p, c in stops[1:-1]:
        cr.elements.new(p).color = (*c, 1)
    L.new(tone.outputs["Fac"], ramp.inputs[0])
    c = ramp.outputs[0]
    c = mix(map_range(cloud.outputs["Fac"], 0.3, 0.75, -0.10, 0.12), c, (0.20, 0.215, 0.24))
    c = mix(math_('MULTIPLY', strata, 0.6), c, (0.15, 0.17, 0.21))
    c = mix(math_('MULTIPLY', veins, 0.5), c, (0.12, 0.13, 0.15))
    # Изношенная полировка: грязь въелась в поры, у кромок и в сколах темнее.
    ao = Nn.new("ShaderNodeAmbientOcclusion"); ao.samples = 16; ao.inputs["Distance"].default_value = 0.03
    grime = noise(7.0, 6, 0.62)
    gm = map_range(grime.outputs["Fac"], 0.5, 0.78, 0.0, 0.22, True)
    c = mix(gm, c, (0.16, 0.13, 0.10))
    c = mix(map_range(ao.outputs["AO"], 0.97, 0.5, 0.0, 0.85), c, (0.04, 0.035, 0.03))
    # Царапины: вытянутые штрихи (растянутый шум), только чуть светлее и матовее.
    Ps = vmath('MULTIPLY', P, (1.0, 26.0, 1.0))
    sn = noise(5.0, 2, 0.5, 0.0, Ps)
    scratch = map_range(math_('ABSOLUTE', math_('SUBTRACT', sn.outputs["Fac"], 0.5)), 0.0, 0.012, 1.0, 0.0, True)
    scratch = math_('MULTIPLY', scratch, map_range(noise(2.0, 2).outputs["Fac"], 0.5, 0.66, 0.0, 1.0, True))
    c = mix(math_('MULTIPLY', scratch, 0.10), c, (0.58, 0.57, 0.54))
    L.new(c, bsdf.inputs["Base Color"])

    # Шероховатость: полировка затёрта до полуматовой, в царапинах и грязи — матовее.
    rough = map_range(noise(3.0, 4, 0.5).outputs["Fac"], 0.0, 1.0, 0.30, 0.48)
    rough = math_('MAXIMUM', rough, math_('ADD', math_('MULTIPLY', scratch, 0.6), math_('MULTIPLY', gm, 2.4)))
    L.new(rough, bsdf.inputs["Roughness"])

    # Рельеф: протёртые ногами ложбины, поры, жилки чуть вытравлены, царапины.
    b0 = Nn.new("ShaderNodeBump"); b0.inputs["Strength"].default_value = 0.7; b0.inputs["Distance"].default_value = 0.004
    L.new(noise(4.0, 6, 0.6).outputs["Fac"], b0.inputs["Height"])
    b1 = Nn.new("ShaderNodeBump"); b1.inputs["Strength"].default_value = 0.35; b1.inputs["Distance"].default_value = 0.0015
    L.new(noise(180.0, 2, 0.5).outputs["Fac"], b1.inputs["Height"]); L.new(b0.outputs[0], b1.inputs["Normal"])
    b2 = Nn.new("ShaderNodeBump"); b2.inputs["Strength"].default_value = 0.4; b2.inputs["Distance"].default_value = 0.001
    b2.invert = True
    L.new(math_('ADD', veins, math_('MULTIPLY', scratch, 0.6)), b2.inputs["Height"]); L.new(b1.outputs[0], b2.inputs["Normal"])
    L.new(b2.outputs[0], bsdf.inputs["Normal"])
    return mat


me, mat = slab_mesh(), marble()
me.materials.append(mat)
objs = []
for j in range(-1, ROWS + 1):
    shift = SW / 2 if j % 2 else 0.0
    for i in range(-1, COLS + 1):
        r = rnd(i, j, 1)
        o = bpy.data.objects.new("slab_%d_%d" % (i, j), me)
        x, y = i * SW + SW / 2 + shift, j * SD + SD / 2
        # Плиты лежат не идеально: сдвиг на миллиметр, лёгкий перекос (кромка выше соседней).
        o.location = (x + r.uniform(-0.0015, 0.0015), y + r.uniform(-0.0015, 0.0015), r.uniform(-0.0012, 0.0012))
        o.rotation_euler = (r.uniform(-0.004, 0.004), r.uniform(-0.002, 0.002), r.uniform(-0.002, 0.002))
        o["seed"] = r.random()
        o["vein"] = r.uniform(-0.25, 0.25) + (math.pi / 2 if r.random() < 0.2 else 0.0)
        o["tone"] = r.uniform(0.14, 0.2) if (i % COLS) + (j % ROWS) * COLS in DARK else r.uniform(0.3, 0.92)
        o["band"] = r.uniform(0.35, 1.0)
        objs.append(o)

# Кромки: фаска и лёгкая волнистость лица плиты — в координатах «якоря» плиты (повтор по модулю
# тайла даёт ту же форму, текстура остаётся бесшовной).
wave_tex = bpy.data.textures.new("floor_wave", 'CLOUDS'); wave_tex.noise_scale = 0.3
for o in objs:
    sc.collection.objects.link(o)
    anchor = bpy.data.objects.new(o.name + "_anchor", None)
    anchor.location = (o.location.x - o["seed"] * 17.0, o.location.y - o["seed"] * 23.0, 0.0)
    sc.collection.objects.link(anchor)
    m = o.modifiers.new("bevel", "BEVEL"); m.width = 0.005; m.segments = 3; m.limit_method = 'ANGLE'
    s = o.modifiers.new("dense", "SUBSURF"); s.subdivision_type = 'SIMPLE'; s.levels = s.render_levels = 4
    d = o.modifiers.new("wave", "DISPLACE"); d.texture = wave_tex; d.strength = 0.0015
    d.texture_coords = 'OBJECT'; d.texture_coords_object = anchor; d.mid_level = 0.5

# Затирка в швах: тёмный известковый раствор с грязью, ниже лица плит.
grout = bpy.data.materials.new("floor_grout"); grout.use_nodes = True
grout.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (0.035, 0.03, 0.025, 1)
grout.node_tree.nodes["Principled BSDF"].inputs["Roughness"].default_value = 0.95
gm = bpy.data.meshes.new("floor_grout")
gm.from_pydata([(-3, -3, -0.006), (6, -3, -0.006), (6, 6, -0.006), (-3, 6, -0.006)], [], [(0, 1, 2, 3)])
gm.materials.append(grout)
sc.collection.objects.link(bpy.data.objects.new("floor_grout", gm))

pme = bpy.data.meshes.new("floor_bake_plane")
pme.from_pydata([(0, 0, 0.2), (PERIOD, 0, 0.2), (PERIOD, PERIOD, 0.2), (0, PERIOD, 0.2)], [], [(0, 1, 2, 3)])
uv = pme.uv_layers.new(name="UVMap")
for li, (u, v) in enumerate([(0, 0), (1, 0), (1, 1), (0, 1)]):
    uv.data[li].uv = (u, v)
pm = bpy.data.materials.new("floor_bake_target"); pm.use_nodes = True
tex = pm.node_tree.nodes.new("ShaderNodeTexImage")
pm.node_tree.nodes.active = tex
pme.materials.append(pm)
plane = bpy.data.objects.new("floor_bake_plane", pme)
sc.collection.objects.link(plane)

sc.render.engine = 'CYCLES'
sc.cycles.device = 'CPU'
b = sc.render.bake
b.use_selected_to_active = True
b.cage_extrusion = 0.0
b.max_ray_distance = 0.5
b.margin = 0
b.normal_space = 'TANGENT'
view_layer = sc.view_layers[0]
for o in sc.collection.all_objects:
    o.select_set(o.type == 'MESH')
view_layer.objects.active = plane
for kind, btype, samples in (("Color", "DIFFUSE", 4), ("NormalGL", "NORMAL", 4), ("Roughness", "ROUGHNESS", 4), ("AmbientOcclusion", "AO", 48)):
    im = bpy.data.images.new("floor_" + kind, SIZE, SIZE, alpha=False, float_buffer=(kind == "NormalGL"))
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

# Сцена общая с другими задачами: возвращаем прежнюю и убираем свою.
if prev_scene and bpy.context.window:
    bpy.context.window.scene = prev_scene
if not globals().get("MRPG_KEEP"):
    for o in list(sc.collection.all_objects):
        bpy.data.objects.remove(o, do_unlink=True)
    bpy.data.scenes.remove(sc)
    for t in ("floor_wave",):
        if t in bpy.data.textures:
            bpy.data.textures.remove(bpy.data.textures[t])
