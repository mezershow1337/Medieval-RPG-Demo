"""Лоза на беседке-перголе во дворе (src/level/city/houses.rs, `pergola`).

Модель — куст на один столб беседки. Начало координат — ось столба на полу двора; +Y (в игре
−Z) — внутрь беседки, к другому ряду столбов; X — вдоль беседки. Штамб поднимается рядом со
столбом (не в нём), над жердями расходится рукавами: два вдоль жерди над столбом, один-два
поперёк, по жердям. С рукавов — побеги этого года: лежат поверх жердей пологом, кончики
приподняты; за краем беседки никнут плетями. Грозди висят сквозь просветы между жердями.

Размеры беседки должны совпадать с `pergola`: столб до 2,35 м, поперечина на столбе
(верх 2,395), пять жердей вдоль беседки (ось на 2,42, радиус 0,022) через 0,45 м по глубине
1,8 м. Соседний столб — через 1,1–2,2 м, поэтому плети и грозди держатся в |X| ≤ 0,95
(не задевают его поперечину).

Варианты (`vine_arbor_{v}.glb`): 0 и 1 — полные (рукава в обе стороны); 2 — крайний столб,
короткая сторона −X (там жерди кончаются в 0,3 м за столбом); 3 — то же зеркально (+X).

Сетки и UV — как у `blender_vines.py`. Запуск: `python3 tools/vegetation/blender_vine_arbor.py
<папка>` или exec в Blender и `build_all(OUT_DIR)`.
"""
import math
import os
import random
import sys

import bpy  # noqa: F401  (с bpy из pip модуль bmesh появляется только после него)
import bmesh
from mathutils import Quaternion, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import blender_trees as bt  # noqa: E402
import blender_vines as bv  # noqa: E402

VARIANTS = 4
POST_TOP = 2.35
BEAM_TOP = 2.395
JOIST_TOP = 2.442
JOIST_R = 0.022
JOISTS = [0.0, 0.45, 0.9, 1.35, 1.8]
DEEP = 1.8
# Где можно никнуть плетям и висеть гроздьям (по |X|): дальше — поперечина соседнего столба.
SAFE = (0.13, 0.95)
Z = Vector((0, 0, 1))


def lying_z(r):
    """Высота оси ветви радиуса r, лежащей на жердях."""
    return JOIST_TOP + r + 0.002


def make_arbor(tid, seed, side):
    """side: 0 — рукава в обе стороны; -1 / +1 — с этой стороны жерди кончаются (крайний столб)."""
    rnd = random.Random(seed)
    # Штамб с внутренней стороны — со стороны, где беседка продолжается.
    sx = -side if side else rnd.choice([-1, 1])
    xmin = -0.27 if side == -1 else -1.25
    xmax = 0.27 if side == 1 else 1.25
    branches = []
    # Штамб: старый, корявый — от пола у столба вверх, чуть обвивая столб (не касаясь его
    # граней), к верху выходит на свою сторону и ложится на жердь сверху.
    a_top = math.atan2(0.092, 0.1 * sx)
    ctrl = []
    for k in range(9):
        z = -0.08 + k / 8 * 2.3
        swing = 0.0 if z > 2.0 else rnd.uniform(-0.75, 0.75) * min(1.0, (2.0 - z) / 0.6)
        a = a_top + swing
        rad = 0.118 - 0.016 * k / 8 + (rnd.uniform(0.0, 0.025) if z < 2.0 else 0.0)
        ctrl.append(Vector((math.cos(a) * rad, math.sin(a) * rad, z)))
    tx, ty = ctrl[-1].x, ctrl[-1].y
    ctrl.append(Vector((tx, ty, 2.44)))
    ctrl.append(Vector((tx, ty * 0.5, 2.475)))
    pts = bv.polyline(ctrl, 34)
    r0 = rnd.uniform(0.04, 0.047)
    knobs = [rnd.uniform(0.1, 0.85) for _ in range(3)]
    radii = []
    for i in range(35):
        q = i / 34
        knob = sum(0.22 * math.exp(-((q - c) / 0.025) ** 2) for c in knobs)
        radii.append(r0 * (1.0 - 0.32 * q) * (1.0 + 0.12 * math.sin(i * 1.7 + seed) + knob) * (1.25 if q < 0.04 else 1.0))
    trunk = bt.Branch(pts, radii, 0)
    trunk.sway = [0.0] * len(pts)
    branches.append(trunk)
    head = pts[-1]
    arms = []

    def arm(points, r_start, r_end, segs):
        apts = bv.polyline(points, segs)
        radii = [r_start + (r_end - r_start) * i / segs for i in range(segs + 1)]
        # Лежит на жердях: над жердью — на её верху, между жердями чуть провисает.
        for i, p in enumerate(apts):
            near = min(abs(p.y - j) for j in JOISTS)
            sag = 0.0 if near < 0.03 else 0.006 * math.sin(min(near, 0.225) / 0.225 * math.pi / 2)
            if p.z > 2.4:
                p.z = lying_z(radii[i]) - sag
        b = bt.Branch(apts, radii, 1)
        b.sway = [0.0] * len(apts)
        branches.append(b)
        arms.append(b)
        return b

    ra = r0 * 0.66
    # Рукава вдоль жерди над столбом (Y = 0).
    ends = {+1: xmax - 0.1, -1: xmin + 0.1}
    for d in (+1, -1):
        L = ends[d]
        if abs(L) < 0.3:
            continue
        arm([head, Vector((tx + d * 0.12, 0.02, 2.47)), Vector((tx + d * 0.4, 0.0, 2.47)), Vector((L * 0.7 + rnd.uniform(-0.05, 0.05), 0.0, 2.47)), Vector((L, rnd.uniform(-0.01, 0.01), 2.47))],
            ra, ra * 0.45, 22)
    # Поперёк беседки — по жердям внутрь.
    cross_x = [tx + sx * 0.03]
    for d in (+1, -1):
        if abs(ends[d]) > 0.6:
            cross_x.append(d * rnd.uniform(0.6, 0.75))
    for cx in cross_x:
        start = head if abs(cx - tx) < 0.1 else Vector((cx, 0.0, 2.47))
        ylen = rnd.uniform(1.6, 1.75) if start is head else rnd.uniform(1.35, 1.65)
        arm([start, Vector((cx, 0.3, 2.47)), Vector((cx + rnd.uniform(-0.06, 0.06), ylen * 0.6, 2.47)), Vector((cx + rnd.uniform(-0.08, 0.08), ylen, 2.47))],
            ra * (0.85 if start is head else 0.6), ra * 0.4, 24)

    def supported(p):
        return xmin <= p.x <= xmax and -0.03 <= p.y <= DEEP + 0.03

    def may_droop(p):
        """Никнуть можно за краем: у крайнего столба — за концом жердей; по краям беседки
        (Y < 0, Y > 1,8) — только в стороне от поперечин."""
        if p.x < xmin or p.x > xmax:
            return 0.0 <= p.y <= DEEP
        return SAFE[0] <= abs(p.x) <= SAFE[1]

    # Побеги с рожков рукавов.
    shoots = []
    for a in arms:
        L = sum((a.pts[i + 1] - a.pts[i]).length for i in range(len(a.pts) - 1))
        t = rnd.uniform(0.06, 0.12)
        along_x = abs(a.pts[-1].x - a.pts[0].x) > abs(a.pts[-1].y - a.pts[0].y)
        while t < 0.97:
            p0, d0 = bv.lerp_pts(a.pts, t)
            for _ in range(rnd.choice([1, 1, 2, 2])):
                if along_x:
                    # С рукава над краем — больше внутрь беседки, часть наружу (никнет за край).
                    base_az = math.pi / 2 if rnd.random() < 0.78 else -math.pi / 2
                else:
                    base_az = 0.0 if rnd.random() < 0.5 else math.pi
                az = base_az + rnd.uniform(-0.75, 0.75)
                sh = grow_shoot(rnd, p0 + Z * 0.012, az, rnd.uniform(0.85, 1.5), supported, may_droop)
                if sh:
                    shoots.append(sh)
                    branches.append(sh)
            t += rnd.uniform(0.16, 0.24) / max(L, 0.3)
    return branches, shoots, xmin, xmax


def grow_shoot(rnd, start, az, length, supported, may_droop):
    """Побег: поднимается от рожка, ложится на жерди, кончик приподнят; за краем — никнет."""
    step = 0.05
    n = max(4, int(length / step))
    d = Vector((math.cos(az), math.sin(az), 0.0))
    p = start.copy()
    pts = [p.copy()]
    sway = [0.03]
    pitch = 0.0
    drooping = False
    arch = rnd.uniform(0.04, 0.2)
    # Не всякий побег за краем свисает: часть кончается у края (верхушка загнута вверх).
    drop = rnd.uniform(0.22, 0.8) if rnd.random() < 0.65 else 0.0
    for i in range(1, n + 1):
        t = i / n
        d = Quaternion(Z, rnd.uniform(-0.09, 0.09)) @ d
        nxt = p + d * step
        if not drooping and not supported(nxt):
            if drop == 0.0 or not may_droop(nxt):
                break
            drooping = True
        if drooping:
            pitch = min(pitch + rnd.uniform(0.22, 0.34), 1.45)
            p = p + d * (step * math.cos(pitch)) - Z * (step * math.sin(pitch))
            if start.z - p.z > drop:
                pts.append(p.copy())
                sway.append(0.6)
                break
            sway.append(min(0.65, sway[-1] + 0.08))
        else:
            # Над жердями: дугой чуть вверх, кончик поднят (растущая верхушка тянется к свету).
            lift = arch * math.sin(math.pi * min(t * 1.3, 1.0)) + (0.07 * (t - 0.8) / 0.2 if t > 0.8 else 0.0)
            p = Vector((nxt.x, nxt.y, max(lying_z(0.008), start.z + lift)))
            sway.append(0.04 + 0.2 * t)
        pts.append(p.copy())
    if len(pts) < 5:
        return None
    # Побег этого года тонкий (5–6 мм у основания): снизу, сквозь листья, видны лишь штрихи.
    r = rnd.uniform(0.0046, 0.0062)
    m = len(pts) - 1
    sh = bt.Branch(pts, [max(r * (1.0 - 0.5 * i / m), 0.0028) for i in range(m + 1)], 2)
    sh.sway = sway
    sh.drooped = drooping
    # Своя фаза у побега: качаются вразнобой, и тон листвы (шейдер берёт его из фазы) пёстрый.
    sh.phase = rnd.random()
    return sh


def canopy_leaves(rnd, shoots, phase, lod, xmin, xmax):
    bm = bmesh.new()
    uv0 = bm.loops.layers.uv.new("UVMap")
    uv1 = bm.loops.layers.uv.new("Wind")
    normals = {}
    for sh in shoots:
        L = sum((sh.pts[i + 1] - sh.pts[i]).length for i in range(len(sh.pts) - 1))
        step = 0.05 if lod == 0 else 0.2
        t = 0.08 + rnd.uniform(0, 0.05)
        k = 0
        while t < 0.99:
            p, d = bv.lerp_pts(sh.pts, t)
            i = min(int(t * (len(sh.pts) - 1)), len(sh.sway) - 1)
            sway = sh.sway[i]
            phase = sh.phase
            hanging = d.z < -0.4
            side_dir = d.cross(Z)
            side_dir = side_dir.normalized() if side_dir.length > 1e-3 else Vector((1, 0, 0))
            sgn = 1 if k % 2 == 0 else -1
            # Наружу от беседки (для плетей за краем).
            out = Vector((0.0 if xmin <= p.x <= xmax else (1.0 if p.x > xmax else -1.0),
                          -1.0 if p.y < 0 else (1.0 if p.y > DEEP else 0.0), 0.0))
            out = out.normalized() if out.length > 0 else side_dir * sgn
            if lod == 0:
                s = rnd.uniform(0.17, 0.27) * (0.7 + 0.3 * min(1.0, t * 2.5)) * (1.1 if hanging else 1.0)
                if hanging:
                    # На плети лист повёрнут лицом наружу, к свету (не ребром).
                    hs = out.cross(Z).normalized()
                    up = (Z * rnd.uniform(0.5, 0.8) + hs * sgn * 0.45 + out * 0.2).normalized()
                    nrm = (out * 0.75 + Z * 0.35).normalized()
                else:
                    up = (side_dir * sgn * 0.8 + d * 0.25 + Z * rnd.uniform(0.25, 0.7)).normalized()
                    # Нормаль — к небу с разбросом: иначе весь полог освещён одинаково, и сверху
                    # он читается ровной зелёной плитой, а не листвой.
                    az = rnd.uniform(0, math.tau)
                    tilt = rnd.uniform(0.15, 0.75)
                    nrm = (Z + Vector((math.cos(az), math.sin(az), 0.0)) * tilt + side_dir * sgn * 0.2).normalized()
                if hanging:
                    side = up.cross(out).normalized()
                    side = Quaternion(up, rnd.uniform(-0.4, 0.4)) @ side
                    base = p + out * 0.025
                else:
                    up = Quaternion(Z, rnd.uniform(-0.45, 0.45)) @ up
                    side = up.cross(Z)
                    side = side.normalized() if side.length > 1e-3 else side_dir
                    side = Quaternion(up, rnd.uniform(-0.5, 0.5)) @ side
                    base = p + side_dir * sgn * 0.02 + Z * 0.014
                bv.leaf_quad(bm, uv0, uv1, None, normals, base - up * s * 0.1, up, side, s, rnd.randrange(3), sway, phase, nrm)
                if (k % 2 == 1 or rnd.random() < 0.5) and t > 0.15:
                    # Пасынок: лист поменьше, вверх и в другую сторону.
                    up2 = (Quaternion(Z, rnd.uniform(1.4, 2.4) * sgn) @ up + Z * 0.5).normalized()
                    side2 = up2.cross(Z)
                    side2 = side2.normalized() if side2.length > 1e-3 else side
                    s2 = s * rnd.uniform(0.6, 0.8)
                    bv.leaf_quad(bm, uv0, uv1, None, normals, base + Z * 0.02 - up2 * s2 * 0.1, up2, side2, s2, rnd.randrange(3), sway, phase, (Z * 0.9 + out * 0.1).normalized())
            else:
                s = rnd.uniform(0.42, 0.55)
                up = (side_dir * sgn * 0.6 + Z * 0.5 + (out * 0.4 if hanging else Vector())).normalized()
                side = Quaternion(up, rnd.uniform(-0.6, 0.6)) @ up.cross(Z).normalized()
                nrm = (Z * 0.8 + out * 0.3).normalized()
                bv.leaf_quad(bm, uv0, uv1, None, normals, p + Z * 0.02 - up * s * 0.15, up, side, s, 3, sway, phase, nrm)
                side2 = Quaternion(up, math.pi / 2) @ side
                bv.leaf_quad(bm, uv0, uv1, None, normals, p + Z * 0.02 - up * s * 0.15, up, side2, s * 0.9, 3, sway, phase, nrm)
            t += step / max(L, 0.3) * rnd.uniform(0.85, 1.15)
            k += 1
    return bm, normals


def bunches(rnd, shoots):
    """Грозди: с лежащих побегов, в просветах между жердями, в стороне от поперечин."""
    spots = []
    order = [s for s in shoots if not getattr(s, "drooped", False)] + [s for s in shoots if getattr(s, "drooped", False)]
    rnd.shuffle(order)
    for sh in order:
        for _ in range(rnd.choice([1, 2, 2, 3])):
            t = rnd.uniform(0.08, 0.6)
            p, _ = bv.lerp_pts(sh.pts, t)
            if not (SAFE[0] <= abs(p.x) <= SAFE[1]) or not (0.12 <= p.y <= DEEP - 0.12):
                continue
            gap = min(abs(p.y - (j + 0.225)) for j in JOISTS[:-1])
            if gap > 0.09 or p.z > 2.56:
                continue
            i = int(t * (len(sh.pts) - 1))
            spots.append((p.copy(), sh.sway[i], sh.phase))
    out = []
    for s in spots:
        if all((s[0] - q[0]).length > 0.2 for q in out):
            out.append(s)
    return out[:9]


def make(tid, seed, side):
    branches, shoots, xmin, xmax = make_arbor(tid, seed, side)
    rnd = random.Random(seed * 3 + 1)
    phase = rnd.random()
    meshes = {}
    for lod, sides in ((0, 7), (1, 4)):
        bm = bmesh.new()
        uv0 = bm.loops.layers.uv.new("UVMap")
        uv1 = bm.loops.layers.uv.new("Wind")
        for b in branches:
            s = sides if b.level < 2 else max(3, sides - 3)
            if lod == 1 and b.level >= 2:
                s = 3
            before = len(bm.faces)
            bt.tube(bm, uv0, uv1, b, s, 99)
            bm.faces.ensure_lookup_table()
            ph = getattr(b, "phase", phase)
            for f in bm.faces[before:]:
                for l in f.loops:
                    l[uv1].uv = (l[uv1].uv[0], ph)
        meshes[f"{tid}_lod{lod}_bark"] = bt.build_mesh(f"{tid}_lod{lod}_bark", bm)
        bm, normals = canopy_leaves(random.Random(seed * 7 + lod), shoots, phase, lod, xmin, xmax)
        meshes[f"{tid}_lod{lod}_leaf"] = bv.finish(f"{tid}_lod{lod}_leaf", bm, normals)
    spots = bunches(random.Random(seed * 13), shoots)
    for lod in (0, 1):
        meshes[f"{tid}_lod{lod}_fruit"] = bv.fruit_mesh(f"{tid}_lod{lod}_fruit", random.Random(seed * 17 + lod), spots, phase, lod, stalk=0.06)
    return meshes


def build_all(out_dir):
    os.makedirs(out_dir, exist_ok=True)
    scene = bpy.data.scenes.get("mrpg_vines") or bpy.data.scenes.new("mrpg_vines")
    report = {}
    for v, side in enumerate((0, 0, -1, 1)):
        tid = f"vine_arbor_{v}"
        meshes = make(tid, 5200 + 41 * v, side)
        bt.export(tid, meshes, out_dir, scene)
        report[tid] = {n: len(m.polygons) for n, m in meshes.items()}
    return report


if __name__ == "__main__":
    print(build_all(sys.argv[1] if len(sys.argv) > 1 else "assets/models/vegetation"))
