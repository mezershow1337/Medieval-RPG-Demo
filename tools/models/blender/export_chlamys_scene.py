"""Выгружает для Blender всё, что нужно для ткани комита: выкройку хламиды (до драпировки),
тело и придворную тунику в позе покоя игры. Результат — один .npz, его читает
chlamys_cloth.py внутри Blender (симуляция ткани + запекание AO).

    python3 tools/models/blender/export_chlamys_scene.py out/komes_scene.npz
"""

import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

import numpy as np  # noqa: E402

import build_humans as bh  # noqa: E402
import chlamys  # noqa: E402
from bake import smooth  # noqa: E402


def main(out):
    bld = bh.Builder()
    P, th, y, src = chlamys.surface(bld)
    grid = P.reshape(chlamys.ROWS, chlamys.COLS, 3)
    _, _, uv, nv = chlamys.cloth_mesh(P.reshape(-1, 3), chlamys.ROWS, chlamys.COLS)
    # Держится ткань только воротом (верхние ряды) и булавкой на правом плече (концы кромок
    # у булавки); на плечи и руку она ложится сама — тяжестью, по столкновению с телом.
    rows, cols = chlamys.ROWS, chlamys.COLS
    r = np.arange(rows)[:, None] * np.ones((1, cols))
    c = np.ones((rows, 1)) * np.arange(cols)[None, :]
    collar = smooth(2.5, 0.5, r)
    edge = np.minimum(c, cols - 1 - c)
    at_pin = smooth(4.0, 1.0, edge) * smooth(chlamys.PIN_Y - 0.07, chlamys.PIN_Y - 0.02, grid[..., 1])
    pin = np.maximum(collar, at_pin).reshape(-1)
    body = bld.extract("body")
    top, sk = bh.tunic_parts(bld, "court")
    parts = {}
    for name, part in (("body", body), ("tunic_top", top), ("tunic_skirt", sk)):
        _, _, rest = bld.part_arrays(part)
        parts[name] = (rest, part.tris, part.uv)
    np.savez_compressed(
        out,
        chl_v=grid.reshape(-1, 3), chl_uv=uv[:nv], chl_pin=pin, rows=chlamys.ROWS, cols=chlamys.COLS,
        **{f"{n}_{k}": a for n, (v, t, u) in parts.items() for k, a in (("v", v), ("t", t), ("uv", u))},
    )
    print("записано", out)


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "komes_scene.npz")
