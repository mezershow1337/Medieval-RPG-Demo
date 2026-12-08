"""Собирает атлас водорослей 2×2 (2048×2048, RGBA) из рендеров Blender.

    python3 tools/vegetation/pack_seaweed_atlas.py <папка с cell_0..3.png> assets/textures/vegetation/seaweed_atlas.png [клетка]

Клетка по умолчанию 1024 px (рендеры клеток — 2048², `MRPG_RES=2048`); с 512 и рендерами 1024²
получается прежний атлас 1024×1024.

Клетки рендерит tools/vegetation/blender_seaweed.py (на ПК владельца, BlenderMCP):
0 — цистозира, 1 — зостера, 2 — ульва, 3 — филлофора. Уменьшаем с предумножением альфы (без
тёмной каймы), прозрачные пиксели заливаем цветом ближайшей ветви (на мипах края не темнеют).
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

CELL = int(sys.argv[3]) if len(sys.argv) > 3 else 1024


def dilate(rgba):
    solid = rgba[..., 3] > 24
    _, (iy, ix) = ndimage.distance_transform_edt(~solid, return_indices=True)
    out = rgba.copy()
    out[..., :3] = rgba[iy, ix, :3]
    return out


def main(src, out):
    atlas = np.zeros((CELL * 2, CELL * 2, 4), np.uint8)
    for k in range(4):
        im = Image.open(Path(src) / f"cell_{k}.png").convert("RGBA")
        a = np.asarray(im, np.float32) / 255.0
        a[..., :3] *= a[..., 3:4]
        pm = Image.fromarray((a * 255 + 0.5).astype(np.uint8), "RGBA").resize((CELL, CELL), Image.LANCZOS)
        b = np.asarray(pm, np.float32) / 255.0
        al = np.clip(b[..., 3:4], 1e-4, 1.0)
        b[..., :3] = np.clip(b[..., :3] / al, 0, 1)
        # Тонкие веточки после уменьшения полупрозрачны: альфа чуть плотнее, чтобы маска 0,45 их не съела.
        b[..., 3] = np.clip(b[..., 3] * 1.35, 0, 1)
        y, x = divmod(k, 2)
        atlas[y * CELL:(y + 1) * CELL, x * CELL:(x + 1) * CELL] = (b * 255 + 0.5).astype(np.uint8)
    atlas = dilate(atlas)
    Path(out).parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(atlas).save(out, optimize=True)
    print("покрытие", [(atlas[(k // 2) * CELL:(k // 2 + 1) * CELL, (k % 2) * CELL:(k % 2 + 1) * CELL, 3] > 110).mean().round(3) for k in range(4)])


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else "assets/textures/vegetation/seaweed_atlas.png")
