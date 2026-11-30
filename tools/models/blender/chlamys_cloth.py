"""Ткань комита в Blender: драпировка хламиды симуляцией ткани и запечённое AO складок.

Запускается внутри Blender (на ПК владельца, через BlenderMCP), по шагам — каждый шаг
короткий, чтобы не держать общий Blender долго:

    exec(open(r"E:\\Downloads\\mrpg_komes\\chlamys_cloth.py").read()); setup()
    ...; simulate(1, 20); simulate(21, 40); simulate(41, 90)
    ...; export_drape(); bake_ao(); cleanup()

Вход — komes_scene.npz из export_chlamys_scene.py (выкройка хламиды, тело, придворная
туника в позе покоя игры). Выход в той же папке:
  chlamys_drape.npy           — лицо плаща после симуляции (ROWS×COLS×3, координаты игры);
  chlamys_ao.png              — AO хламиды в её развёртке (1024);
  tunic_court_ao.png,
  tunic_court_skirt_ao.png    — AO туники (со складками юбки) в развёртке туники.
Их кладут в tools/models/data/, дальше build_humans.py берёт их сам.

Игра: Y вверх, вперёд −Z. Blender: Z вверх. Переход (x, y, z) → (x, −z, y).
"""

import os

import bpy
import numpy as np

DIR = r"E:\Downloads\mrpg_komes"
SCENE = "mrpg_komes_cloth"
TEX = 1024


def to_bl(v):
    return np.c_[v[:, 0], -v[:, 2], v[:, 1]]


def from_bl(v):
    return np.c_[v[:, 0], v[:, 2], -v[:, 1]]


def _data():
    return np.load(os.path.join(DIR, "komes_scene.npz"))


def _scene():
    return bpy.data.scenes[SCENE]


class _Active:
    """Временно делает сцену ткани активной в окне (запекание и симуляция работают с ней),
    потом возвращает сцену, которая была (её используют другие задачи)."""

    def __enter__(self):
        self.win = bpy.context.window_manager.windows[0]
        self.prev = self.win.scene
        self.win.scene = _scene()
        return _scene()

    def __exit__(self, *a):
        self.win.scene = self.prev


def _mesh(sc, name, v, faces, uv=None):
    me = bpy.data.meshes.new(name)
    me.from_pydata(to_bl(v).tolist(), [], [list(map(int, f)) for f in faces])
    me.validate(clean_customdata=False)
    if uv is not None:
        layer = me.uv_layers.new(name="UV")
        loops = np.zeros(len(me.loops), int)
        me.loops.foreach_get("vertex_index", loops)
        layer.data.foreach_set("uv", uv[loops].astype(np.float32).ravel())
    for p in me.polygons:
        p.use_smooth = True
    me.update()
    ob = bpy.data.objects.new(name, me)
    sc.collection.objects.link(ob)
    return ob


def setup():
    if SCENE in bpy.data.scenes:
        cleanup()
    d = _data()
    sc = bpy.data.scenes.new(SCENE)
    sc.frame_start, sc.frame_end = 1, 90
    sc.render.fps = 24
    rows, cols = int(d["rows"]), int(d["cols"])
    r, c = np.meshgrid(np.arange(rows - 1), np.arange(cols - 1), indexing="ij")
    a = (r * cols + c).ravel()
    quads = np.c_[a, a + 1, a + cols + 1, a + cols]
    chl = _mesh(sc, "chlamys", d["chl_v"], quads, d["chl_uv"])
    nv = len(chl.data.vertices)
    assert nv == rows * cols, nv
    pin = chl.vertex_groups.new(name="pin")
    w = d["chl_pin"]
    for i in np.nonzero(w > 1e-3)[0]:
        pin.add([int(i)], float(w[i]), "REPLACE")

    for name in ("body", "tunic_top", "tunic_skirt"):
        ob = _mesh(sc, name, d[f"{name}_v"], d[f"{name}_t"], d[f"{name}_uv"])
        col = ob.modifiers.new("collision", "COLLISION")
        ob.collision.thickness_outer = 0.006
        ob.collision.thickness_inner = 0.02
        ob.collision.cloth_friction = 8.0

    # Шерсть средней плотности: тяжёлая, мягко гнётся, почти не тянется.
    cl = chl.modifiers.new("cloth", "CLOTH")
    s = cl.settings
    s.quality = 8
    s.mass = 0.012  # кг на вершину: ~1.6 кг на всю хламиду (≈2.2 м² плотной шерсти)
    s.air_damping = 2.0
    s.tension_stiffness = s.compression_stiffness = 30.0
    s.shear_stiffness = 15.0
    s.bending_stiffness = 0.4
    s.tension_damping = s.compression_damping = 5.0
    s.bending_damping = 0.5
    s.vertex_group_mass = "pin"
    s.pin_stiffness = 1.0
    cs = cl.collision_settings
    cs.distance_min = 0.005
    cs.collision_quality = 4
    cs.use_self_collision = False
    cl.point_cache.frame_start, cl.point_cache.frame_end = 1, 90
    return {"chlamys_verts": nv, "pinned": int((w > 0.5).sum())}


def simulate(f0, f1):
    """Кадры f0..f1 по порядку (кэш ткани копится в памяти между вызовами)."""
    with _Active() as sc:
        for f in range(f0, f1 + 1):
            sc.frame_set(f)
    return {"frame": f1}


def _draped():
    sc = _scene()
    ob = sc.objects["chlamys"]
    dg = bpy.context.evaluated_depsgraph_get()
    me = ob.evaluated_get(dg).data
    co = np.zeros(len(me.vertices) * 3)
    me.vertices.foreach_get("co", co)
    return from_bl(co.reshape(-1, 3))


def export_drape():
    d = _data()
    with _Active():
        v = _draped()
    rows, cols = int(d["rows"]), int(d["cols"])
    start = d["chl_v"]
    move = np.linalg.norm(v - start, axis=1)
    np.save(os.path.join(DIR, "chlamys_drape.npy"), v.reshape(rows, cols, 3).astype(np.float32))
    return {"max_move": float(move.max()), "mean_move": float(move.mean()), "y_min": float(v[:, 1].min())}


def _bake_target(ob, name):
    img = bpy.data.images.new(name, TEX, TEX, alpha=False, float_buffer=False)
    img.colorspace_settings.name = "Non-Color"
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    nt = mat.node_tree
    node = nt.nodes.new("ShaderNodeTexImage")
    node.image = img
    nt.nodes.active = node
    ob.data.materials.clear()
    ob.data.materials.append(mat)
    return img


def _bake(sc, active, others, name, selected_to_active=False):
    for o in sc.objects:
        o.select_set(False)
    img = _bake_target(active, name)
    for o in others:
        o.select_set(True)
    active.select_set(True)
    bpy.context.view_layer.objects.active = active
    b = sc.render.bake
    b.use_selected_to_active = selected_to_active
    b.cage_extrusion = 0.03
    b.max_ray_distance = 0.06
    b.margin = 8
    bpy.ops.object.bake(type="AO")
    img.filepath_raw = os.path.join(DIR, name + ".png")
    img.file_format = "PNG"
    img.save()
    return name


def _face_out(ob):
    """Нормали лица плаща — наружу, от оси тела (AO смотрит по нормали)."""
    me = ob.data
    n = np.zeros(len(me.polygons) * 3)
    c = np.zeros(len(me.polygons) * 3)
    me.polygons.foreach_get("normal", n)
    me.polygons.foreach_get("center", c)
    n, c = n.reshape(-1, 3), c.reshape(-1, 3)
    if (n[:, :2] * c[:, :2]).sum() < 0:
        me.flip_normals()
        me.update()


def _world(sc):
    w = bpy.data.worlds.new(SCENE)
    w.light_settings.distance = 0.12  # AO только от складок и тела рядом, не от неба
    sc.world = w


def bake_ao():
    """AO хламиды (по драпировке, с телом и туникой под ней) и туники (без плаща:
    юбку сперва делим и даём ей складки, чтобы их тени легли в текстуру)."""
    done = []
    with _Active() as sc:
        sc.render.engine = "CYCLES"
        sc.cycles.samples = 96
        sc.cycles.device = "CPU"
        _world(sc)
        chl = sc.objects["chlamys"]
        # Применяем драпировку: дальше ткань — обычный меш (одна поверхность: у изнанки та же
        # развёртка, и её тень от тела легла бы поверх лица).
        if chl.modifiers.get("cloth"):
            dg = bpy.context.evaluated_depsgraph_get()
            me = bpy.data.meshes.new_from_object(chl.evaluated_get(dg))
            chl.modifiers.clear()
            chl.data = me
        chl.modifiers.clear()
        _face_out(chl)
        done.append(_bake(sc, chl, [], "chlamys_ao"))

        # Туника: плащ не должен затенять её (без плаща её видно, когда комит сидит).
        chl.hide_render = True
        # И тело тоже: руки висят у юбки и двигаются — их тень на ткани была бы пятном.
        sc.objects["body"].hide_render = True
        top, sk = sc.objects["tunic_top"], sc.objects["tunic_skirt"]
        for ob in (top, sk):
            ob.modifiers.clear()
        done.append(_bake(sc, top, [], "tunic_court_ao"))

        # Юбка: копия, поделённая и собранная в вертикальные складки у пояса
        # (у туники ткани больше обхвата бёдер), запекается на гладкую юбку.
        hi = sk.copy()
        hi.data = sk.data.copy()
        hi.name = "tunic_skirt_folds"
        sc.collection.objects.link(hi)
        sub = hi.modifiers.new("sub", "SUBSURF")
        sub.levels = sub.render_levels = 3
        dg = bpy.context.evaluated_depsgraph_get()
        me = bpy.data.meshes.new_from_object(hi.evaluated_get(dg))
        hi.modifiers.clear()
        hi.data = me
        n = len(me.vertices)
        co = np.zeros(n * 3)
        nr = np.zeros(n * 3)
        me.vertices.foreach_get("co", co)
        me.vertices.foreach_get("normal", nr)
        co, nr = co.reshape(-1, 3), nr.reshape(-1, 3)
        g = from_bl(co)
        ang = np.arctan2(g[:, 0], -g[:, 2])
        y = g[:, 1]
        # Складки собираются у пояса (y≈1.05) и расходятся к подолу (y≈0.5).
        t = np.clip((1.05 - y) / 0.55, 0, 1)
        amp = 0.004 + 0.011 * t * t * (3 - 2 * t)
        ph = 0.7 * np.sin(ang * 3 + 1.3) + 0.4 * np.sin(ang * 7 - y * 9)
        f = 0.65 * np.sin(ang * 22 + ph) + 0.35 * np.sin(ang * 13 - 0.8 + 2 * y)
        co += nr * (amp * f)[:, None]
        me.vertices.foreach_set("co", co.ravel())
        me.update()
        # Рукава верха висят у бёдер и тенили бы юбку пятнами — верх для этого запекания прячем.
        top.hide_render = True
        done.append(_bake(sc, sk, [hi], "tunic_court_skirt_ao", selected_to_active=True))
    return {"baked": done}


def cleanup(name=SCENE):
    """Удаляет сцену ткани и всё, что в ней создано; активной остаётся прежняя сцена."""
    if name not in bpy.data.scenes:
        return {"removed": False}
    sc = bpy.data.scenes[name]
    win = bpy.context.window_manager.windows[0]
    if win.scene == sc:
        others = [s for s in bpy.data.scenes if s != sc]
        win.scene = others[0]
    obs = list(sc.objects)
    meshes = {o.data for o in obs if o.type == "MESH"}
    mats = {m for me in meshes for m in me.materials if m}
    acts = {o.animation_data.action for o in obs if o.animation_data and o.animation_data.action}
    acts |= {me.shape_keys.animation_data.action for me in meshes if me.shape_keys and me.shape_keys.animation_data and me.shape_keys.animation_data.action}
    for o in obs:
        bpy.data.objects.remove(o)
    for me in meshes:
        if me.users == 0:
            bpy.data.meshes.remove(me)
    for m in mats:
        imgs = [n.image for n in m.node_tree.nodes if n.type == "TEX_IMAGE" and n.image]
        bpy.data.materials.remove(m)
        for im in imgs:
            bpy.data.images.remove(im)
    for a in acts:
        bpy.data.actions.remove(a)
    w = sc.world
    bpy.data.scenes.remove(sc)
    if w and w.users == 0:
        bpy.data.worlds.remove(w)
    return {"removed": True}


def preview(views=(("front", 0), ("q3", -45), ("side", 90), ("back", 180), ("left", -90))):
    """Серые снимки драпировки (Workbench) для проверки: drape_<вид>.png в DIR."""
    import math

    import mathutils

    out = []
    with _Active() as sc:
        cam = bpy.data.cameras.new("komes_preview")
        co = bpy.data.objects.new("komes_preview", cam)
        sc.collection.objects.link(co)
        sc.camera = co
        cam.lens = 60
        engine = sc.render.engine
        sc.render.engine = "BLENDER_WORKBENCH"
        sc.display.shading.light = "STUDIO"
        sc.display.shading.color_type = "SINGLE"
        sc.display.shading.show_cavity = True
        sc.render.resolution_x, sc.render.resolution_y = 600, 900
        for nm, ang in views:
            a = math.radians(ang)
            co.location = (3.2 * math.sin(a), 3.2 * math.cos(a), 0.95)
            co.rotation_euler = (mathutils.Vector((0, 0, 0.85)) - co.location).to_track_quat("-Z", "Y").to_euler()
            sc.render.filepath = os.path.join(DIR, f"drape_{nm}.png")
            bpy.ops.render.render(write_still=True)
            out.append(nm)
        sc.render.engine = engine
        bpy.data.objects.remove(co)
        bpy.data.cameras.remove(cam)
    return {"views": out}


# ---------------------------------------------------------------------------------------------
# Комит садится в кресло: та же хламида, симуляция от стоячей драпировки к позе сидя.
#
#     exec(open(r"E:\\Downloads\\mrpg_komes\\chlamys_cloth.py").read()); setup_sit()
#     ...; simulate_sit(1, 30); simulate_sit(31, 60); ... simulate_sit(121, SIT_END)
#     ...; export_sit(); preview_sit(); cleanup(SIT_SCENE)
#
# Вход — komes_sit.npz из export_chlamys_sit.py: тело, туника и хламида в покое и сидя (поза
# из игры), коробки кресла и подножия. Тело опускается в кресло ключом формы (кадры 10–60),
# ворот хламиды идёт за ним (ключ формы самой ткани, булавки следуют ему), кресло в это время
# придвигается сзади (см. setup_sit). Выход —
# chlamys_sit_drape.npy (лицо плаща сидя, ROWS×COLS×3, координаты персонажа игры).

SIT_SCENE = "mrpg_komes_sit"
SIT_END = 120
FRICTION = 40.0


def _sit_data():
    return np.load(os.path.join(DIR, "komes_sit.npz"))


def _shape_key(ob, sit, f0, f1):
    """Ключ формы «sit» с позициями сидя, его вес 0 → 1 за кадры f0..f1 (плавно)."""
    ob.shape_key_add(name="Basis", from_mix=False)
    k = ob.shape_key_add(name="sit", from_mix=False)
    k.data.foreach_set("co", to_bl(sit).astype(np.float32).ravel())
    k.value = 0.0
    k.keyframe_insert("value", frame=f0)
    k.value = 1.0
    k.keyframe_insert("value", frame=f1)
    _ease(ob.data.shape_keys.animation_data.action)


def _box(sc, name, lo, hi):
    import bmesh

    lo, hi = np.asarray(lo, float), np.asarray(hi, float)
    c = np.array([[x, y, z] for x in (lo[0], hi[0]) for y in (lo[1], hi[1]) for z in (lo[2], hi[2])])
    faces = [(0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)]
    ob = _mesh(sc, name, c, faces)
    bm = bmesh.new()
    bm.from_mesh(ob.data)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(ob.data)
    bm.free()
    return ob


def _fcurves(action):
    """Кривые действия (в Blender 4.4+ они в слоях действия)."""
    try:
        return list(action.fcurves)
    except AttributeError:
        return [fc for ly in action.layers for st in ly.strips for bag in st.channelbags for fc in bag.fcurves]


def _ease(action):
    for fc in _fcurves(action):
        for p in fc.keyframe_points:
            p.interpolation = "SINE"
            p.easing = "EASE_IN_OUT"


def _collider(ob, outer=0.006, inner=0.02, friction=8.0):
    ob.modifiers.new("collision", "COLLISION")
    ob.collision.thickness_outer = outer
    ob.collision.thickness_inner = inner
    ob.collision.cloth_friction = friction
    ob.collision.use_normal = False


def setup_sit():
    import json

    if SIT_SCENE in bpy.data.scenes:
        cleanup(SIT_SCENE)
    d = _sit_data()
    sc = bpy.data.scenes.new(SIT_SCENE)
    sc.frame_start, sc.frame_end = 1, SIT_END
    sc.render.fps = 24
    rows, cols = int(d["rows"]), int(d["cols"])
    r, c = np.meshgrid(np.arange(rows - 1), np.arange(cols - 1), indexing="ij")
    a = (r * cols + c).ravel()
    quads = np.c_[a, a + 1, a + cols + 1, a + cols]
    chl = _mesh(sc, "chlamys", d["chl_v"], quads, d["chl_uv"])
    pin = chl.vertex_groups.new(name="pin")
    w = d["chl_pin"]
    for i in np.nonzero(w > 1e-3)[0]:
        pin.add([int(i)], float(w[i]), "REPLACE")
    _shape_key(chl, d["chl_sit"], 10, 60)

    # Трение о тело большое: шерсть на коленях не соскальзывает с бёдер вбок.
    for name in ("body", "tunic_top", "tunic_skirt"):
        ob = _mesh(sc, name, d[f"{name}_v"], d[f"{name}_t"], d[f"{name}_uv"])
        _shape_key(ob, d[f"{name}_sit"], 10, 60)
        _collider(ob, friction=FRICTION)

    # Кресло: в начале оно на 10 см дальше (подлокотники — на 12 см шире), чтобы стоячая
    # хламида его не задевала, и за кадры 1–50 придвигается, пока комит садится: ткань сзади
    # ложится на сиденье под таз и свешивается с краёв. Подножие стоит на месте. Верх сиденья
    # для ткани — на 5 см ниже подушки: подушка мягкая, таз в неё проседает, а ткани под ним
    # нужен зазор (иначе её зажимает между телом и сиденьем).
    boxes = json.loads(str(d["boxes"]))
    for nm, (lo, hi) in boxes.items():
        lo, hi = list(lo), list(hi)
        if nm == "seat":
            hi[1] -= 0.05
        ob = _box(sc, nm, lo, hi)
        _collider(ob, outer=0.004, inner=0.05, friction=10.0)
        if nm == "stool":
            continue
        dx = {"arm_r": 0.12, "arm_l": -0.12}.get(nm, 0.0)
        ob.location = (dx, -0.1, 0)
        ob.keyframe_insert("location", frame=1)
        ob.location = (0, 0, 0)
        ob.keyframe_insert("location", frame=50)
        _ease(ob.animation_data.action)

    cl = chl.modifiers.new("cloth", "CLOTH")
    s = cl.settings
    s.quality = 10
    s.mass = 0.012
    s.air_damping = 2.0
    s.tension_stiffness = s.compression_stiffness = 30.0
    s.shear_stiffness = 15.0
    s.bending_stiffness = 0.4
    s.tension_damping = s.compression_damping = 5.0
    s.bending_damping = 0.5
    s.vertex_group_mass = "pin"
    s.pin_stiffness = 1.0
    cs = cl.collision_settings
    cs.distance_min = 0.005
    cs.collision_quality = 5
    # Без столкновений ткани с собой: у булавки кромки в выкройке заходят одна на другую, и
    # самостолкновение расталкивает их рывком (плащ взлетает).
    cs.use_self_collision = False
    cl.point_cache.frame_start, cl.point_cache.frame_end = 1, SIT_END
    return {"chlamys_verts": len(chl.data.vertices), "boxes": list(boxes)}


def simulate_sit(f0, f1):
    import time

    t = time.time()
    win = bpy.context.window_manager.windows[0]
    prev = win.scene
    win.scene = bpy.data.scenes[SIT_SCENE]
    try:
        for f in range(f0, f1 + 1):
            win.scene.frame_set(f)
    finally:
        win.scene = prev
    return {"frame": f1, "sec": round(time.time() - t, 1)}


def export_sit(name="chlamys_sit_drape"):
    d = _sit_data()
    win = bpy.context.window_manager.windows[0]
    prev = win.scene
    sc = bpy.data.scenes[SIT_SCENE]
    win.scene = sc
    try:
        dg = bpy.context.evaluated_depsgraph_get()
        me = sc.objects["chlamys"].evaluated_get(dg).data
        co = np.zeros(len(me.vertices) * 3)
        me.vertices.foreach_get("co", co)
        v = from_bl(co.reshape(-1, 3))
    finally:
        win.scene = prev
    rows, cols = int(d["rows"]), int(d["cols"])
    np.save(os.path.join(DIR, name + ".npy"), v.reshape(rows, cols, 3).astype(np.float32))
    move = np.linalg.norm(v - d["chl_sit"], axis=1)
    return {"frame": sc.frame_current, "y_min": float(v[:, 1].min()), "max_from_lbs": float(move.max()), "mean_from_lbs": float(move.mean())}


def preview_sit(views=(("front", 0), ("q3", -40), ("right", 70), ("left", -90), ("back", 160), ("low", 0)), tag=""):
    """Серые снимки сидящего (Workbench): sit_<вид><tag>.png в DIR."""
    import math

    import mathutils

    out = []
    win = bpy.context.window_manager.windows[0]
    prev = win.scene
    sc = bpy.data.scenes[SIT_SCENE]
    win.scene = sc
    try:
        cam = bpy.data.cameras.new("komes_sit_cam")
        co = bpy.data.objects.new("komes_sit_cam", cam)
        sc.collection.objects.link(co)
        sc.camera = co
        cam.lens = 55
        sc.render.engine = "BLENDER_WORKBENCH"
        sc.display.shading.light = "STUDIO"
        sc.display.shading.color_type = "OBJECT"
        sc.display.shading.show_cavity = True
        sc.render.resolution_x, sc.render.resolution_y = 700, 800
        for o in sc.objects:
            o.color = (0.95, 0.93, 0.88, 1) if o.name == "chlamys" else (0.55, 0.42, 0.3, 1)
        for nm, ang in views:
            a = math.radians(ang)
            h = 0.25 if nm == "low" else 1.1
            # Комит смотрит в −Z игры = +Y Blender.
            co.location = (2.6 * math.sin(a), 2.6 * math.cos(a), h)
            co.rotation_euler = (mathutils.Vector((0, 0.15, 0.7)) - co.location).to_track_quat("-Z", "Y").to_euler()
            sc.render.filepath = os.path.join(DIR, f"sit_{nm}{tag}.png")
            bpy.ops.render.render(write_still=True)
            out.append(nm)
        bpy.data.objects.remove(co)
        bpy.data.cameras.remove(cam)
    finally:
        win.scene = prev
    return {"views": out}
