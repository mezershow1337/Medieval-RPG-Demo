"""Виноградная лоза на колу (кольевая культура херсонесских клеров) для игры.

Модель — куст без кола (кол ставит уровень, `kit::vine_stake`): корявый старый штамб от
земли к «голове» на высоте 0,5–0,7 м, два-три коротких рукава, с них — побеги этого года:
большая часть подвязана к верхушке кола (~1,25 м) и свисает оттуда фонтаном, несколько
побегов уходят в стороны и никнут. Листья — по одному на карточке (атлас vine_atlas.png:
три листа и ветка), грозди — из отдельных ягод (ближний LOD) или бугристых конусов (дальний).

В каждом .glb: `<id>_lod0_bark`, `<id>_lod0_leaf`, `<id>_lod0_fruit`, `<id>_lod1_bark`,
`<id>_lod1_leaf`, `<id>_lod1_fruit`. Второй UV-канал (TEXCOORD_1): x — гибкость на ветру
(0 у земли, ~0,1 у подвязки, до 0,7 на концах побегов), y — фаза (одна на весь куст:
листья и грозди качаются вместе с побегами). Цвет вершин гроздей — яркость ягоды (оттенок
сорта и спелости задаёт материал в игре).

Запуск: `python3 tools/vegetation/blender_vines.py <папка>` (модуль bpy из pip) или exec
в Blender и `build_all(OUT_DIR)`.
"""
import math
import os
import random
import sys

import bpy  # с bpy из pip модуль bmesh появляется только после него
import bmesh
from mathutils import Quaternion, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import blender_trees as bt  # noqa: E402  (трубки ветвей и экспорт — общие с деревьями)

VARIANTS = 3
# Высота подвязки к колу; кол в игре — 1,35 м над землёй.
TIE = 1.25


def lerp_pts(pts, t):
    k = t * (len(pts) - 1)
    i0 = min(int(k), len(pts) - 2)
    return pts[i0].lerp(pts[i0 + 1], k - i0), (pts[i0 + 1] - pts[i0]).normalized()


def polyline(points, segs):
    """Гладкая ломаная через опорные точки (Катмулл–Ром), `segs` отрезков."""
    out = []
    n = len(points) - 1
    for i in range(segs + 1):
        t = i / segs * n
        k = min(int(t), n - 1)
        f = t - k
        p0 = points[max(k - 1, 0)]
        p1 = points[k]
        p2 = points[k + 1]
        p3 = points[min(k + 2, n)]
        f2, f3 = f * f, f * f * f
        out.append(0.5 * ((2 * p1) + (-p0 + p2) * f + (2 * p0 - 5 * p1 + 4 * p2 - p3) * f2 + (-p0 + 3 * p1 - 3 * p2 + p3) * f3))
    return out


def grow(rnd):
    """Скелет куста: штамб, рукава, побеги. Возвращает (ветви, побеги, голова)."""
    branches = []
    # Штамб: от земли чуть в стороне от кола, корявый, подходит к колу у головы.
    base = Vector((rnd.uniform(0.06, 0.1), rnd.uniform(-0.04, 0.04), -0.08))
    head_h = rnd.uniform(0.5, 0.68)
    head = Vector((rnd.uniform(0.05, 0.08), rnd.uniform(-0.03, 0.03), head_h))
    ctrl = [base]
    for k in range(1, 5):
        t = k / 5
        p = base.lerp(head, t)
        ctrl.append(p + Vector((rnd.uniform(-0.05, 0.05), rnd.uniform(-0.05, 0.05), 0.0)))
    ctrl.append(head)
    pts = polyline(ctrl, 14)
    r0 = rnd.uniform(0.042, 0.055)
    radii = [r0 * (1.0 - 0.3 * i / 14) * (1.0 + 0.12 * math.sin(i * 1.9 + r0 * 50)) for i in range(15)]
    trunk = bt.Branch(pts, radii, 0)
    trunk.sway = [0.0] * len(pts)
    branches.append(trunk)
    # Рукава: короткие, толстые, в стороны и вверх.
    arms = []
    n_arms = rnd.randint(2, 3)
    az0 = rnd.uniform(0, math.tau)
    for a in range(n_arms):
        az = az0 + a * math.tau / n_arms + rnd.uniform(-0.4, 0.4)
        d = Vector((math.cos(az), math.sin(az), rnd.uniform(0.5, 0.9))).normalized()
        L = rnd.uniform(0.12, 0.24)
        end = head + d * L
        apts = polyline([head, head + d * L * 0.5 + Vector((0, 0, -0.02)), end], 5)
        arm = bt.Branch(apts, [r0 * 0.62 * (1.0 - 0.35 * i / 5) for i in range(6)], 1)
        arm.sway = [0.0] * len(apts)
        branches.append(arm)
        arms.append((end, az))
    # Побеги: от каждого рукава 2–4. «Колонные» — к подвязке и фонтаном вниз; «вольные» — в сторону.
    shoots = []
    for end, az in arms:
        for s in range(rnd.randint(3, 5)):
            free = rnd.random() < 0.35
            out_az = az + rnd.uniform(-0.8, 0.8)
            out = Vector((math.cos(out_az), math.sin(out_az), 0.0))
            if free:
                # Вольный побег: вверх-в сторону и поникает.
                L = rnd.uniform(0.7, 1.1)
                c = [end,
                     end + out * L * 0.25 + Vector((0, 0, L * 0.3)),
                     end + out * L * 0.55 + Vector((0, 0, L * 0.38)),
                     end + out * L * 0.85 + Vector((0, 0, L * 0.18)),
                     end + out * L * 1.0 + Vector((0, 0, -L * 0.1))]
            else:
                # К колу: вдоль кола до подвязки, оттуда — дугой наружу и вниз.
                tie = Vector((rnd.uniform(-0.03, 0.03), rnd.uniform(-0.03, 0.03), TIE + rnd.uniform(-0.06, 0.06)))
                arc = rnd.uniform(0.35, 0.6)
                drop = rnd.uniform(0.35, 0.75)
                c = [end,
                     end.lerp(tie, 0.5) + out * 0.03,
                     tie,
                     tie + out * arc * 0.5 + Vector((0, 0, rnd.uniform(0.18, 0.32))),
                     tie + out * arc + Vector((0, 0, rnd.uniform(0.0, 0.15))),
                     tie + out * arc * 1.25 + Vector((0, 0, -drop))]
            pts = polyline(c, 16)
            r = rnd.uniform(0.0075, 0.0105)
            sh = bt.Branch(pts, [max(r * (1.0 - 0.6 * i / 16), 0.004) for i in range(17)], 2)
            # Гибкость: у рукава ~0, у подвязки чуть-чуть, к концу — свободно.
            sway = []
            for i, p in enumerate(pts):
                t = i / 16
                sway.append(0.04 + 0.66 * max(0.0, (t - (0.15 if free else 0.4)) / (0.85 if free else 0.6)) ** 1.3)
            sh.sway = sway
            sh.free = free
            branches.append(sh)
            shoots.append(sh)
    return branches, shoots, head


def leaf_quad(bm, uv0, uv1, col, normals, p, up, side, s, cell, sway, phase, nrm):
    corners = [p - side * s / 2, p + side * s / 2, p + side * s / 2 + up * s, p - side * s / 2 + up * s]
    vs = [bm.verts.new(c) for c in corners]
    f = bm.faces.new(vs)
    cx, cy = (cell % 2) * 0.5, (1 - cell // 2) * 0.5
    for l, (u, v) in zip(f.loops, [(0, 0), (1, 0), (1, 1), (0, 1)]):
        l[uv0].uv = (cx + u * 0.5, cy + v * 0.5)
        l[uv1].uv = (sway, phase)
        if col is not None:
            l[col] = (1.0, 1.0, 1.0, 1.0)
    normals[f] = [nrm] * 4


def leaves(rnd, shoots, phase, lod):
    """Карточки листьев вдоль побегов. LOD0 — лист на узел; LOD1 — ветки (ячейка 3), реже и крупнее."""
    bm = bmesh.new()
    uv0 = bm.loops.layers.uv.new("UVMap")
    uv1 = bm.loops.layers.uv.new("Wind")
    normals = {}
    center = Vector((0, 0, 0.95))
    for sh in shoots:
        L = sum((sh.pts[i + 1] - sh.pts[i]).length for i in range(len(sh.pts) - 1))
        step = 0.075 if lod == 0 else 0.26
        t = 0.1 + rnd.uniform(0, 0.05)
        k = 0
        while t < 0.99:
            p, d = lerp_pts(sh.pts, t)
            i = int(t * (len(sh.pts) - 1))
            sway = sh.sway[i]
            # Лист отходит от узла поочерёдно в стороны, смотрит наружу и к небу.
            out = p - center
            out.z = 0
            out = out.normalized() if out.length > 1e-3 else Vector((1, 0, 0))
            side_dir = d.cross(Vector((0, 0, 1)))
            side_dir = side_dir.normalized() if side_dir.length > 1e-3 else Vector((0, 1, 0))
            sgn = 1 if k % 2 == 0 else -1
            if lod == 0:
                s = rnd.uniform(0.17, 0.25) * (0.75 + 0.25 * min(1.0, t * 2.5))
                base = p + side_dir * sgn * 0.03
                # Черешок в атласе — нижняя четверть ячейки: карточка начинается от узла.
                up = (out * 0.55 + side_dir * sgn * 0.35 + Vector((0, 0, rnd.uniform(0.35, 0.85)))).normalized()
                up = Quaternion(out, rnd.uniform(-0.5, 0.5)) @ up
                side = up.cross(out).normalized()
                if side.length < 1e-3:
                    side = side_dir
                side = Quaternion(up, rnd.uniform(-0.7, 0.7)) @ side
                cell = rnd.randrange(3)
                nrm = (up.cross(side).normalized() * 0.4 + out * 0.4 + Vector((0, 0, 0.6))).normalized()
                if nrm.z < 0:
                    nrm = -nrm
                leaf_quad(bm, uv0, uv1, None, normals, base - up * s * 0.12, up, side, s, cell, sway, phase, nrm)
                if k % 2 == 1 and t > 0.25:
                    # Пасынок из пазухи: лист поменьше, в другую сторону и выше.
                    up2 = Quaternion(Vector((0, 0, 1)), rnd.uniform(1.2, 2.2) * sgn) @ up
                    side2 = up2.cross(Vector((0, 0, 1))).normalized() if abs(up2.z) < 0.98 else side
                    s2 = s * rnd.uniform(0.6, 0.8)
                    n2 = (up2.cross(side2).normalized() * 0.4 + Vector((0, 0, 0.7))).normalized()
                    if n2.z < 0:
                        n2 = -n2
                    leaf_quad(bm, uv0, uv1, None, normals, p + Vector((0, 0, 0.02)) - up2 * s2 * 0.1, up2, side2, s2, rnd.randrange(3), sway, phase, n2)
            else:
                s = rnd.uniform(0.42, 0.55)
                up = (out * 0.6 + Vector((0, 0, 0.55))).normalized()
                side = Quaternion(up, rnd.uniform(-0.6, 0.6)) @ up.cross(out).normalized()
                nrm = (out * 0.5 + Vector((0, 0, 0.7))).normalized()
                leaf_quad(bm, uv0, uv1, None, normals, p - up * s * 0.2, up, side, s, 3, sway, phase, nrm)
                # Вторая карточка крестом — ветка видна и сбоку, и сверху.
                side2 = Quaternion(up, math.pi / 2) @ side
                leaf_quad(bm, uv0, uv1, None, normals, p - up * s * 0.2, up, side2, s * 0.9, 3, sway, phase, nrm)
            t += step / max(L, 0.3) * rnd.uniform(0.85, 1.15)
            k += 1
    return bm, normals


def finish(name, bm, normals):
    bm.faces.ensure_lookup_table()
    flat = []
    for f in bm.faces:
        flat.extend(normals[f])
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    me.normals_split_custom_set(flat)
    return me


def berry(bm, uv1, col, c, r, sway, phase, shade, rings=4, segs=6):
    """Ягода: низкополигональная сфера, нормали — гладкие (от центра)."""
    verts = []
    top = bm.verts.new(c + Vector((0, 0, r)))
    bot = bm.verts.new(c - Vector((0, 0, r)))
    ring_v = []
    for i in range(1, rings):
        th = math.pi * i / rings
        ring = []
        for j in range(segs):
            ph = math.tau * j / segs
            ring.append(bm.verts.new(c + Vector((math.sin(th) * math.cos(ph), math.sin(th) * math.sin(ph), math.cos(th))) * r))
        ring_v.append(ring)
    faces = []
    for j in range(segs):
        faces.append(bm.faces.new((top, ring_v[0][j], ring_v[0][(j + 1) % segs])))
        faces.append(bm.faces.new((bot, ring_v[-1][(j + 1) % segs], ring_v[-1][j])))
    for i in range(rings - 2):
        for j in range(segs):
            a, b2 = ring_v[i][j], ring_v[i][(j + 1) % segs]
            c2, d = ring_v[i + 1][(j + 1) % segs], ring_v[i + 1][j]
            faces.append(bm.faces.new((a, d, c2, b2)))
    out = {}
    for f in faces:
        for l in f.loops:
            l[uv1].uv = (sway, phase)
            l[col] = (shade, shade, shade, 1.0)
        out[f] = [(l.vert.co - c).normalized() for l in f.loops]
    return out


def clusters(rnd, shoots, phase):
    """Места гроздей: на нижних узлах побегов, под листьями и чуть снаружи куста
    (гроздь висит на плодоножке из-под листа). (точка подвеса, гибкость)."""
    spots = []
    order = list(shoots)
    rnd.shuffle(order)
    for sh in order:
        n = rnd.choice([1, 1, 2])
        for k in range(n):
            t = rnd.uniform(0.15, 0.35) if not getattr(sh, "free", False) else rnd.uniform(0.2, 0.5)
            p, d = lerp_pts(sh.pts, t)
            out = Vector((p.x, p.y, 0.0))
            out = out.normalized() if out.length > 1e-3 else Vector((1, 0, 0))
            p = p + out * rnd.uniform(0.06, 0.14)
            p.z = min(max(p.z, 0.62), 0.95) + rnd.uniform(-0.05, 0.05)
            i = int(t * (len(sh.pts) - 1))
            spots.append((p, sh.sway[i]))
    # Гроздья не друг в друге.
    out = []
    for p, sw in spots:
        if all((p - q).length > 0.14 for q, _ in out):
            out.append((p, sw))
    return out[:7]


def fruit_mesh(name, rnd, spots, phase, lod, stalk=0.03):
    bm = bmesh.new()
    # Первый слой UV уходит в TEXCOORD_0, второй — в TEXCOORD_1: шейдер листвы ждёт ветер во
    # втором канале (без него конвейер не собирается и кадр не рисуется до конца).
    uv0 = bm.loops.layers.uv.new("UVMap")
    uv1 = bm.loops.layers.uv.new("Wind")
    col = bm.loops.layers.float_color.new("Color")
    normals = {}
    for spot in spots:
        # (точка подвеса, гибкость[, фаза]): у беседочной лозы фаза своя у каждого побега.
        p, sway = spot[0], spot[1]
        phase = spot[2] if len(spot) > 2 else phase
        length = rnd.uniform(0.13, 0.19)
        width = length * rnd.uniform(0.5, 0.62)
        # Плодоножка.
        top = p - Vector((0, 0, stalk))
        if lod == 0:
            # Плодоножка — от узла побега до плеч грозди (иначе гроздь висит в воздухе).
            st = bt.Branch([p + Vector((0, 0, 0.012)), top - Vector((0, 0, 0.012))], [0.0042, 0.0034], 3)
            st.sway = [sway, sway]
            before = set(bm.faces)
            bt.tube(bm, uv0, uv1, st, 5, 99)
            for f in bm.faces:
                if f in before:
                    continue
                for l in f.loops:
                    l[uv1].uv = (sway, phase)
                    # Плодоножка темнее ягод (зеленовато-бурая под цветом сорта).
                    l[col] = (0.45, 0.45, 0.45, 1.0)
                normals[f] = [(l.vert.co - Vector((p.x, p.y, l.vert.co.z))).normalized() for l in f.loops]
            # Гребень грозди: короткая трубка из двух колец (внутри ягод не видна).
            n = int(30 + 16 * (length - 0.13) / 0.06)
            ax = Vector((rnd.uniform(-0.15, 0.15), rnd.uniform(-0.15, 0.15), -1)).normalized()
            for b in range(n):
                q = (b + 0.5) / n
                # Конус: широкий у плеч (с «крылом»), узкий к низу.
                along = q ** 0.85 * length
                rad = width * 0.5 * (1.0 - q) ** 0.75 * (1.15 if q < 0.2 else 1.0)
                a = b * 2.39996 + rnd.uniform(-0.3, 0.3)
                off = Vector((math.cos(a), math.sin(a), 0)) * rad * math.sqrt(rnd.uniform(0.35, 1.0))
                c = top + ax * along + off
                r = rnd.uniform(0.0075, 0.0095)
                shade = rnd.uniform(0.75, 1.1)
                normals.update(berry(bm, uv1, col, c, r, sway, phase, shade))
        else:
            # Бугристый конус: 6 граней, 4 яруса.
            ax = Vector((0, 0, -1))
            rings = []
            for k in range(5):
                q = k / 4
                rad = width * 0.5 * (1.0 - q) ** 0.75 + 0.004
                ring = []
                for j in range(6):
                    a = j * math.tau / 6 + k * 0.5
                    ring.append(bm.verts.new(top + ax * (q * length) + Vector((math.cos(a), math.sin(a), 0)) * rad * rnd.uniform(0.85, 1.1)))
                rings.append(ring)
            tip = bm.verts.new(top + ax * (length + 0.01))
            # Дальний LOD: верх конуса доходит до узла побега (плодоножку вдали не видно).
            cap = bm.verts.new(p + Vector((0, 0, 0.005)))
            faces = []
            for k in range(4):
                for j in range(6):
                    faces.append(bm.faces.new((rings[k][j], rings[k + 1][j], rings[k + 1][(j + 1) % 6], rings[k][(j + 1) % 6])))
            for j in range(6):
                faces.append(bm.faces.new((rings[4][j], tip, rings[4][(j + 1) % 6])))
                faces.append(bm.faces.new((cap, rings[0][j], rings[0][(j + 1) % 6])))
            mid = top + ax * (length * 0.4)
            for f in faces:
                for l in f.loops:
                    l[uv1].uv = (sway, phase)
                    l[col] = (0.92, 0.92, 0.92, 1.0)
                normals[f] = [(l.vert.co - mid).normalized() for l in f.loops]
    bm.faces.ensure_lookup_table()
    flat = []
    for f in bm.faces:
        flat.extend(normals[f])
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    me.normals_split_custom_set(flat)
    return me


def make_vine(tid, seed):
    rnd = random.Random(seed)
    branches, shoots, head = grow(rnd)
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
            # Фаза — общая на куст: в tube фаза берётся из хеша точки, правим после.
            bt.tube(bm, uv0, uv1, b, s, 99)
        for f in bm.faces:
            for l in f.loops:
                l[uv1].uv = (l[uv1].uv[0], phase)
        meshes[f"{tid}_lod{lod}_bark"] = bt.build_mesh(f"{tid}_lod{lod}_bark", bm)
        bm, normals = leaves(random.Random(seed * 7 + lod), shoots, phase, lod)
        meshes[f"{tid}_lod{lod}_leaf"] = finish(f"{tid}_lod{lod}_leaf", bm, normals)
    spots = clusters(random.Random(seed * 13), shoots, phase)
    for lod in (0, 1):
        meshes[f"{tid}_lod{lod}_fruit"] = fruit_mesh(f"{tid}_lod{lod}_fruit", random.Random(seed * 17 + lod), spots, phase, lod)
    return meshes


def build_all(out_dir):
    os.makedirs(out_dir, exist_ok=True)
    scene = bpy.data.scenes.get("mrpg_vines") or bpy.data.scenes.new("mrpg_vines")
    report = {}
    for v in range(VARIANTS):
        tid = f"vine_{v}"
        meshes = make_vine(tid, 4100 + 31 * v)
        bt.export(tid, meshes, out_dir, scene)
        report[tid] = {n: len(m.polygons) for n, m in meshes.items()}
    return report


if __name__ == "__main__":
    print(build_all(sys.argv[1] if len(sys.argv) > 1 else "assets/models/vegetation"))
