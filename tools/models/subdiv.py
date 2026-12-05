"""Подразделение Катмулла — Кларка (один шаг) для базового меша MakeHuman.

Меш MakeHuman рассчитан на сглаживание (в самом MakeHuman это галочка «Smooth»): без него
силуэты тела и одежды угловатые — рукава, подол, плечи, уши и пальцы гранёные.

Шаг подразделения линеен по вершинам, поэтому возвращается матрица S (новые вершины =
S @ старые): ею же переносятся веса скина и цели формы (морфы). Развёртка (UV) делится
линейно внутри исходных граней — запечённые текстуры ложатся на мелкую сетку так же, как
на крупную. Нумерация новых вершин: сначала точки исходных вершин, потом рёбер, потом граней.
"""

import numpy as np
import scipy.sparse as sp


def catmull_clark(nv, faces, fuvs, nuv):
    """faces — списки индексов вершин граней (любые многоугольники), fuvs — индексы UV их углов
    (-1 — нет UV), nv/nuv — число вершин и UV.

    Возвращает dict:
      S       — (nv', nv) разреженная матрица: позиции новых вершин из старых;
      Suv     — (nuv', nuv) разреженная матрица: UV новых углов из старых (линейно);
      faces, fuvs — четырёхугольники новой сетки (порядок обхода сохранён);
      parent  — номер исходной грани для каждой новой;
      corner  — номер угла исходной грани, у которого лежит новая;
      lin     — (для каждой новой грани) веса её 4 углов по углам исходной грани:
                список массивов (4, k) — где внутри исходной грани лежит новая.
    """
    nf = len(faces)
    # Рёбра: (min, max) -> номер.
    edge_id = {}
    edge_faces = []
    for fi, f in enumerate(faces):
        k = len(f)
        for i in range(k):
            a, b = f[i], f[(i + 1) % k]
            key = (a, b) if a < b else (b, a)
            e = edge_id.get(key)
            if e is None:
                e = edge_id[key] = len(edge_faces)
                edge_faces.append([])
            edge_faces[e].append(fi)
    ne = len(edge_faces)
    edges = np.array(list(edge_id.keys()), dtype=np.int64).reshape(-1, 2)
    nfaces_of_edge = np.array([len(x) for x in edge_faces])
    boundary = nfaces_of_edge != 2  # край меша или неманифолд — считаем складкой

    rows, cols, vals = [], [], []

    def add(r, c, w):
        rows.append(r)
        cols.append(c)
        vals.append(w)

    # Точки граней: среднее углов.
    fp0 = nv + ne
    for fi, f in enumerate(faces):
        w = 1.0 / len(f)
        for v in f:
            add(fp0 + fi, v, w)

    # Точки рёбер: внутри — (a + b + две точки граней) / 4, на краю — середина.
    ep0 = nv
    for e in range(ne):
        a, b = edges[e]
        if boundary[e]:
            add(ep0 + e, a, 0.5)
            add(ep0 + e, b, 0.5)
        else:
            add(ep0 + e, a, 0.25)
            add(ep0 + e, b, 0.25)
            for fi in edge_faces[e]:
                w = 0.25 / len(faces[fi])
                for v in faces[fi]:
                    add(ep0 + e, v, w)

    # Точки вершин.
    v_edges = [[] for _ in range(nv)]
    for e in range(ne):
        a, b = edges[e]
        v_edges[a].append(e)
        v_edges[b].append(e)
    v_faces = [[] for _ in range(nv)]
    for fi, f in enumerate(faces):
        for v in f:
            v_faces[v].append(fi)
    for v in range(nv):
        es = v_edges[v]
        if not es:
            add(v, v, 1.0)  # вершина вне граней — как есть
            continue
        bes = [e for e in es if boundary[e]]
        if bes:
            if len(bes) == 2:
                # Край: 3/4 сама + по 1/8 соседи по краю.
                add(v, v, 0.75)
                for e in bes:
                    o = edges[e][1] if edges[e][0] == v else edges[e][0]
                    add(v, o, 0.125)
            else:
                add(v, v, 1.0)  # угол или неманифолд — закрепляем
            continue
        n = len(es)
        # (Q + 2R + (n - 3) P) / n; Q — среднее точек граней, R — среднее середин рёбер.
        fs = v_faces[v]
        for fi in fs:
            w = 1.0 / (len(fs) * len(faces[fi])) / n
            for u in faces[fi]:
                add(v, u, w)
        for e in es:
            a, b = edges[e]
            add(v, a, 2.0 * 0.5 / len(es) / n)
            add(v, b, 2.0 * 0.5 / len(es) / n)
        add(v, v, (n - 3.0) / n)

    S = sp.csr_matrix((vals, (rows, cols)), shape=(nv + ne + nf, nv))

    # UV: линейно внутри граней. Ключи — пары UV-индексов углов и номер грани.
    uv_rows, uv_cols, uv_vals = [], [], []
    uv_edge = {}
    n_uv = nuv
    for i in range(nuv):
        uv_rows.append(i)
        uv_cols.append(i)
        uv_vals.append(1.0)

    def uv_mid(ta, tb):
        nonlocal n_uv
        if ta < 0 or tb < 0:
            return -1
        key = (ta, tb) if ta < tb else (tb, ta)
        t = uv_edge.get(key)
        if t is None:
            t = uv_edge[key] = n_uv
            n_uv += 1
            uv_rows.extend([t, t])
            uv_cols.extend([ta, tb])
            uv_vals.extend([0.5, 0.5])
        return t

    out_f, out_t, parent, corner, lin = [], [], [], [], []
    for fi, (f, ft) in enumerate(zip(faces, fuvs)):
        k = len(f)
        fpt = -1
        if all(t >= 0 for t in ft):
            fpt = n_uv
            n_uv += 1
            for t in ft:
                uv_rows.append(fpt)
                uv_cols.append(t)
                uv_vals.append(1.0 / k)
        eids = []
        etu = []
        for i in range(k):
            a, b = f[i], f[(i + 1) % k]
            eids.append(edge_id[(a, b) if a < b else (b, a)])
            etu.append(uv_mid(ft[i], ft[(i + 1) % k]))
        for i in range(k):
            ip = (i - 1) % k
            out_f.append([f[i], ep0 + eids[i], fp0 + fi, ep0 + eids[ip]])
            out_t.append([ft[i], etu[i], fpt, etu[ip]])
            parent.append(fi)
            corner.append(i)
            w = np.zeros((4, k))
            w[0, i] = 1.0
            w[1, i] = w[1, (i + 1) % k] = 0.5
            w[2, :] = 1.0 / k
            w[3, i] = w[3, ip] = 0.5
            lin.append(w)

    Suv = sp.csr_matrix((uv_vals, (uv_rows, uv_cols)), shape=(n_uv, nuv))
    return {"S": S, "Suv": Suv, "faces": out_f, "fuvs": out_t, "parent": np.array(parent),
            "corner": np.array(corner), "lin": lin}


def fan_triangle(w):
    """В какой треугольник веера из угла 0 исходной грани попадает точка с весами углов w (k,):
    веер (0, t+1, t+2). Для четырёхугольника — по какую сторону диагонали 0–2."""
    k = len(w)
    if k <= 3:
        return 0
    return int(np.argmax([w[t + 1] + w[t + 2] for t in range(k - 2)]))


def _closest_on_tri(p, a, b, c):
    """Ближайшие точки треугольников (a, b, c) к точкам p (всё (..., 3)): барицентрические (u, v, w)."""
    ab, ac, ap = b - a, c - a, p - a
    d1 = (ab * ap).sum(-1)
    d2 = (ac * ap).sum(-1)
    bp = p - b
    d3 = (ab * bp).sum(-1)
    d4 = (ac * bp).sum(-1)
    cp = p - c
    d5 = (ab * cp).sum(-1)
    d6 = (ac * cp).sum(-1)
    va = d3 * d6 - d5 * d4
    vb = d5 * d2 - d1 * d6
    vc = d1 * d4 - d3 * d2
    den = np.where(np.abs(va + vb + vc) < 1e-20, 1e-20, va + vb + vc)
    v = vb / den
    w = vc / den
    bary = np.stack([1 - v - w, v, w], -1)

    def put(mask, val):
        bary[mask] = val[mask] if np.ndim(val) == bary.ndim else val

    eps = 1e-20
    # Области Вороного вершин и рёбер (Эриксон, «Real-Time Collision Detection», 5.1.5).
    t_ab = d1 / np.where(np.abs(d1 - d3) < eps, eps, d1 - d3)
    t_ac = d2 / np.where(np.abs(d2 - d6) < eps, eps, d2 - d6)
    t_bc = (d4 - d3) / np.where(np.abs((d4 - d3) + (d5 - d6)) < eps, eps, (d4 - d3) + (d5 - d6))
    z = np.zeros_like(d1)
    m_bc = (va <= 0) & (d4 - d3 >= 0) & (d5 - d6 >= 0)
    put(m_bc, np.stack([z, 1 - t_bc, t_bc], -1))
    m_ac = (vb <= 0) & (d2 >= 0) & (d6 <= 0)
    put(m_ac, np.stack([1 - t_ac, z, t_ac], -1))
    m_ab = (vc <= 0) & (d1 >= 0) & (d3 <= 0)
    put(m_ab, np.stack([1 - t_ab, t_ab, z], -1))
    one = np.ones_like(d1)
    put((d6 >= 0) & (d5 <= d6), np.stack([z, z, one], -1))
    put((d3 >= 0) & (d4 <= d3), np.stack([z, one, z], -1))
    put((d1 <= 0) & (d2 <= 0), np.stack([one, z, z], -1))
    return bary


def project_uv(P, uv_lin, src_P, src_uv, src_tris, k=12, chart=0.08):
    """UV для точек P мелкой сетки по крупной детали, на которой запекалась текстура: ближайшая
    точка поверхности крупной детали и UV в ней. Так узор, запечённый по 3D-положению (полосы
    клави, кромки, швы), остаётся на том же месте и не идёт зигзагом по граням крупной сетки.
    uv_lin — линейные UV мелкой сетки: из кандидатов берутся только треугольники той же
    области развёртки (по разнице UV < chart), иначе на швах развёртки UV перепрыгнули бы."""
    from scipy.spatial import cKDTree

    A, Bv, C = src_P[src_tris[:, 0]], src_P[src_tris[:, 1]], src_P[src_tris[:, 2]]
    cen = (A + Bv + C) / 3
    k = min(k, len(cen))
    _, cand = cKDTree(cen).query(P, k=k)
    cand = cand.reshape(len(P), k)
    p = np.repeat(P[:, None, :], k, 1)
    bary = _closest_on_tri(p, A[cand], Bv[cand], C[cand])
    q = (bary[..., 0:1] * A[cand] + bary[..., 1:2] * Bv[cand] + bary[..., 2:3] * C[cand])
    d = np.linalg.norm(q - p, axis=-1)
    tu = src_uv[src_tris[cand]]  # (N, k, 3, 2)
    uvc = (bary[..., :, None] * tu).sum(-2)
    off = np.linalg.norm(uvc - uv_lin[:, None, :], axis=-1)
    d = np.where(off < chart, d, np.inf)
    best = d.argmin(1)
    ok = np.isfinite(d[np.arange(len(P)), best])
    out = uv_lin.copy()
    out[ok] = uvc[np.arange(len(P)), best][ok]
    return out, ok


def project_uv_parents(P, uv_lin, tris, tri_parent, src_P, src_uv, src_tris, src_ids):
    """Как project_uv, но кандидаты для вершины — только треугольники крупной детали, внутри
    которых лежат треугольники мелкой сетки вокруг неё (tri_parent — их вершины в исходных
    номерах, src_ids — исходные номера вершин крупной детали). UV не уходит в чужую область
    развёртки даже там, где поверхности сложены вплотную (сжатые в кулак пальцы)."""
    from collections import defaultdict

    by_key = defaultdict(list)
    for t, tr in enumerate(src_tris):
        by_key[tuple(sorted(src_ids[tr].tolist()))].append(t)
    cands = [set() for _ in range(len(P))]
    for tr, par in zip(np.asarray(tris), np.asarray(tri_parent)):
        ts = by_key.get(tuple(sorted(par.tolist())), ())
        for v in tr:
            cands[v].update(ts)
    m = max(1, max(len(c) for c in cands))
    cand = np.full((len(P), m), -1)
    for i, c in enumerate(cands):
        cand[i, :len(c)] = sorted(c)
    valid = cand >= 0
    cc = np.where(valid, cand, 0)
    A, Bv, C = src_P[src_tris[:, 0]], src_P[src_tris[:, 1]], src_P[src_tris[:, 2]]
    p = np.repeat(P[:, None, :], m, 1)
    bary = _closest_on_tri(p, A[cc], Bv[cc], C[cc])
    q = bary[..., 0:1] * A[cc] + bary[..., 1:2] * Bv[cc] + bary[..., 2:3] * C[cc]
    d = np.linalg.norm(q - p, axis=-1)
    uvc = (bary[..., :, None] * src_uv[src_tris[cc]]).sum(-2)
    off = np.linalg.norm(uvc - uv_lin[:, None, :], axis=-1)
    # Копии треугольника по разные стороны шва развёртки: та, что ближе к своей UV.
    score = np.where(valid, d + np.where(off < 0.08, 0.0, 10.0 + off), np.inf)
    best = score.argmin(1)
    ok = np.isfinite(score[np.arange(len(P)), best])
    out = uv_lin.copy()
    out[ok] = uvc[np.arange(len(P)), best][ok]
    return out, ok
