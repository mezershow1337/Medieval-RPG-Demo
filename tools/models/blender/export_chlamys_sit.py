"""Выгружает для Blender сцену «комит садится»: тело, придворную тунику и хламиду в позе покоя
игры и в позе сидя в кресле (поза из игры, `cargo test komes_seat_pose -- --ignored`), плюс
кресло и подножие как простые тела для столкновений. Читает chlamys_cloth.py (setup_sit).

    MRPG_POSE_OUT=komes_sit.json cargo test komes_seat_pose -- --ignored
    python3 tools/models/blender/export_chlamys_sit.py komes_sit.json out/komes_sit.npz

Координаты — система персонажа в игре: Y вверх, лицом к −Z, стопы на нуле (помост).
"""

import json
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

import numpy as np  # noqa: E402

import build_humans as bh  # noqa: E402
import chlamys  # noqa: E402

KOMES_SHAPE = chlamys.KOMES_SHAPE
pose_world = chlamys.pose_world


def shaped(bld, part, pos):
    """Позиции привязки с целями формы комита."""
    d = np.zeros_like(pos)
    for nm, w in KOMES_SHAPE.items():
        if nm in bld.morphs:
            d += w * bld.morphs[nm][part.src]
    return pos + d


def chlamys_face(bld):
    """Лицо хламиды в позе привязки (с формой комита), веса и опорные вершины."""
    P, th, y, src = chlamys.surface(bld)
    drape = chlamys.load_drape()
    if drape is not None:
        P = chlamys.keep_hand_room(drape, P, th, y)
    v = P.reshape(-1, 3)
    W = chlamys.weights(v, th.reshape(-1))
    bind = chlamys.rest_to_bind_lbs(bld.rig, v, W)
    d = np.zeros_like(bind)
    s = src.reshape(-1)
    for nm, w in KOMES_SHAPE.items():
        if nm in bld.morphs:
            d += w * bld.morphs[nm][np.maximum(s, 0)]
    return bind + d, W


def throne_boxes(foot_rest):
    """Кресло и подножие в системе комита (см. level/city/aula.rs throne(): комит стоит на
    0,45 м впереди середины сиденья, лицом от спинки). Коробки (min, max) — для столкновений."""
    seat_c = 0.45  # середина сиденья позади стоп
    hw, hd = 0.36, 0.3
    boxes = {
        # Сиденье с подушкой (её верх — 0,58 м над помостом).
        "seat": ((-hw - 0.03, 0.0, seat_c - hd - 0.03), (hw + 0.03, 0.58, seat_c + hd + 0.03)),
        "back": ((-hw, 0.58, seat_c + hd - 0.02), (hw, 1.48, seat_c + hd + 0.06)),
        "arm_r": ((hw - 0.06, 0.5, seat_c - hd - 0.04), (hw + 0.02, 0.78, seat_c + hd)),
        "arm_l": ((-hw - 0.02, 0.5, seat_c - hd - 0.04), (-hw + 0.06, 0.78, seat_c + hd)),
        "stool": ((-0.34, 0.0, -0.29), (0.34, foot_rest, 0.09)),
    }
    return boxes


def main(pose_path, out):
    pose = json.load(open(pose_path))
    bld = bh.Builder()
    rig = bld.rig
    rest = rig.rest_world()
    sit = pose_world(rig, pose)
    parts = {}
    body = bld.extract("body")
    top, sk = bh.tunic_parts(bld, "court")
    for name, part in (("body", body), ("tunic_top", top), ("tunic_skirt", sk)):
        pos, W, _ = bld.part_arrays(part)
        pos = shaped(bld, part, pos)
        parts[name] = (rig.skin(pos, W, rest), rig.skin(pos, W, sit), part.tris, part.uv)
    bind, W = chlamys_face(bld)
    c_rest = rig.skin(bind, W, rest)
    c_sit = rig.skin(bind, W, sit)
    _, _, uv, nv = chlamys.cloth_mesh(c_rest, chlamys.ROWS, chlamys.COLS)
    # Держит ткань ворот и булавка, как в стоячей симуляции.
    rows, cols = chlamys.ROWS, chlamys.COLS
    from bake import smooth
    r = np.arange(rows)[:, None] * np.ones((1, cols))
    c = np.ones((rows, 1)) * np.arange(cols)[None, :]
    grid = c_rest.reshape(rows, cols, 3)
    collar = smooth(2.5, 0.5, r)
    edge = np.minimum(c, cols - 1 - c)
    at_pin = smooth(4.0, 1.0, edge) * smooth(chlamys.PIN_Y - 0.07, chlamys.PIN_Y - 0.02, grid[..., 1])
    pin = np.maximum(collar, at_pin).reshape(-1)
    boxes = throne_boxes(float(pose.get("foot_rest", 0.15)))
    b = parts["body"][1]
    print("тело сидя: y", b[:, 1].min().round(3), "..", b[:, 1].max().round(3),
          "; ниже 0,58 м над сиденьем:", int(((b[:, 1] < 0.58) & (b[:, 2] > 0.15) & (np.abs(b[:, 0]) < 0.36)).sum()), "вершин")
    np.savez_compressed(
        out,
        chl_v=c_rest, chl_sit=c_sit, chl_uv=uv[:nv], chl_pin=pin, rows=rows, cols=cols,
        boxes=json.dumps(boxes),
        **{f"{n}_{k}": a for n, (v0, v1, t, u) in parts.items() for k, a in (("v", v0), ("sit", v1), ("t", t), ("uv", u))},
    )
    print("записано", out)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else "komes_sit.npz")
