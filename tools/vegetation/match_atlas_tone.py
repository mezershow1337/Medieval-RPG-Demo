"""Выравнивает тон нового атласа листвы под прежний: квантили каждого канала по непрозрачным
пикселям приводятся к квантилям прежнего атласа (тот же разброс светлых и тёмных, тот же
средний цвет), рисунок и прозрачность не меняются.

    python3 tools/vegetation/match_atlas_tone.py <новый.png> <прежний.png> <куда.png>

Нужен, когда спрайты листвы перерисованы (blender_foliage_sprites.py): деревья вдали и
импостеры сохраняют прежний цвет крон, только листья чётче.
"""
import sys

import numpy as np
from PIL import Image


def match(new: np.ndarray, old: np.ndarray) -> np.ndarray:
    out = new.astype(np.float32).copy()
    m_new = new[..., 3] > 128
    m_old = old[..., 3] > 128
    q = np.linspace(0, 100, 257)
    for c in range(3):
        src = np.percentile(new[..., c][m_new], q)
        dst = np.percentile(old[..., c][m_old], q)
        # Одинаковые квантили (плоские участки) — сдвигаем на эпсилон, чтобы интерполяция шла.
        src = np.maximum.accumulate(src + np.arange(len(src)) * 1e-4)
        out[..., c] = np.interp(new[..., c].astype(np.float32), src, dst)
    return np.clip(out + 0.5, 0, 255).astype(np.uint8)


def main(new_path, old_path, out_path):
    new = np.asarray(Image.open(new_path).convert("RGBA"))
    old = np.asarray(Image.open(old_path).convert("RGBA"))
    res = match(new, old)
    Image.fromarray(res, "RGBA").save(out_path, optimize=True)
    m = res[..., 3] > 128
    mo = old[..., 3] > 128
    print(out_path, "средний цвет", res[m][:, :3].mean(0).round(1), "прежний", old[mo][:, :3].mean(0).round(1))


if __name__ == "__main__":
    main(*sys.argv[1:4])
