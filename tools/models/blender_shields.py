"""Щиты для людей: овальный (хризма) и круглый (четверти) — сборка в Blender на ПК владельца.

Запись сессии BlenderMCP по шагам: каждый шаг — функция, выполнять по порядку в Blender 5.x
(Scripting -> Run Script запускает всё подряд). Пути — как на ПК владельца (E:/Downloads).

Источники:
  * фото-текстуры CC0 ambientCG 1K: Planks021 (доски сзади), Leather037 (кожа лица и обода),
    Wood060 / Wood098 (рукоять, торцы), Metal053C (умбон, заклёпки, оковка) — zip в E:/Downloads\\mrpg_tex;
  * маски рисунка oval_design.png / round_design.png (2048², make_design_masks() — обычный python
    с Pillow, не Blender) — положить в E:/Downloads\\mrpg_shields.

Результат: assets/models/shields.glb (shield_oval.body/.boss, shield_round.body/.boss, карты 2048²
и у доски, и у умбона; MRPG_SIZE=1024 — меньше). Оси: в Blender строим B = (gx, -gz, gy),
экспорт glTF даёт (x, z, -y): лицо щита смотрит в -z игры, рукоять поперёк обратной стороны (client::SHIELD_GRIP).

Без Blender на ПК (bpy как модуль, на серверах GitHub): tools/bake/shields.py — качает фото
ambientCG, задаёт папки через MRPG_SHIELD_SRC (zip ambientCG) и MRPG_SHIELD_WORK (рабочая папка)
и выполняет шаги по порядку; MRPG_PREVIEW=0 — без снимков-превью (EEVEE без окна не рендерит).
"""

import os

SRC = os.environ.get("MRPG_SHIELD_SRC") or r"E:\Downloads\mrpg_tex"
WORK = os.environ.get("MRPG_SHIELD_WORK") or r"E:\Downloads\mrpg_shields"
TEXD = os.path.join(WORK, "tex")
BAKED = os.path.join(WORK, "bake")
# Фото ambientCG: 2K — не мельче карт щита.
RES = os.environ.get("MRPG_PHOTO_RES") or "2K"
# Карты доски и умбона (были 1024 и 512). Заливка за краем островов UV растёт с размером.
BODY = int(os.environ.get("MRPG_SIZE") or 2048)
BOSS = BODY
MARGIN = 8 * max(1, BODY // 1024)
PREVIEW = os.environ.get("MRPG_PREVIEW", "1") != "0"


def use_scene(sc):
    """Сцена щитов — текущая. Без окна (bpy как модуль) сцена одна: её заранее зовут mrpg_shields."""
    import bpy
    if bpy.context.window is not None:
        bpy.context.window.scene = sc
    elif bpy.context.scene != sc:
        raise RuntimeError("без окна сцена щитов должна быть текущей (bpy.context.scene.name = 'mrpg_shields')")


def render_still(sc):
    import bpy
    if PREVIEW:
        bpy.ops.render.render(write_still=True, scene=sc.name)


def make_design_masks(out_dir="."):
    from PIL import Image, ImageDraw, ImageFilter
    import math, os
    N=2048; S=0.55  # картинка покрывает [-S,S] по x,y щита (м)
    def px(x,y): return ((x+S)/(2*S)*N, (S-y)/(2*S)*N)
    def mm(v): return v/(2*S)*N
    # --- овальный: R = жёлтое кольцо, G = белое (внутреннее кольцо + хризма)
    im=Image.new('RGB',(N,N),(0,0,0)); d=ImageDraw.Draw(im)
    rx,ry=0.42,0.52
    def ell_ring(k,w,col):
        for t in range(3600):
            a=t/3600*2*math.pi
            x,y=rx*k*math.cos(a), ry*k*math.sin(a)
            cx,cy=px(x,y); r=mm(w/2)
            d.ellipse([cx-r,cy-r,cx+r,cy+r],fill=col)
    ell_ring(0.80,0.024,(255,0,0))   # жёлтое кольцо
    ell_ring(0.40,0.018,(0,255,0))   # белое кольцо вокруг хризмы
    # хризма: Χ и Ρ, концы с засечками
    R=0.15; w=mm(0.022)
    def seg(x0,y0,x1,y1,width=w):
        d.line([px(x0,y0),px(x1,y1)],fill=(0,255,0),width=int(width))
        for (x,y) in ((x0,y0),(x1,y1)):
            cx,cy=px(x,y); r=width/2; d.ellipse([cx-r,cy-r,cx+r,cy+r],fill=(0,255,0))
    k=R*0.72
    seg(-k,-k,k,k); seg(-k,k,k,-k)
    seg(0,-R,0,R)
    # петля Р (справа вверху)
    cx,cy=px(0.045,R-0.045); r=mm(0.045)
    d.ellipse([cx-r,cy-r,cx+r,cy+r],outline=(0,255,0),width=int(w))
    for (x0,y0,x1,y1) in [(-0.03,-R,0.03,-R)]:
        seg(x0,y0,x1,y1,w*0.8)
    im=im.filter(ImageFilter.GaussianBlur(1.2)); im.save(os.path.join(out_dir,'oval_design.png'))
    # --- круглый: R = чёрные четверти (иначе охра)
    im=Image.new('RGB',(N,N),(0,0,0)); d=ImageDraw.Draw(im)
    rr=0.43
    c=px(0,0); r=mm(rr)
    for q in range(4):
        if q%2==0:
            d.pieslice([c[0]-r,c[1]-r,c[0]+r,c[1]+r], q*90-90+45, q*90+45, fill=(255,0,0))
    im=im.filter(ImageFilter.GaussianBlur(1.5)); im.save(os.path.join(out_dir,'round_design.png'))


def step_01():
    """Распаковать нужные CC0-текстуры ambientCG из mrpg_tex."""
    import os, zipfile
    d=SRC
    names=sorted(os.listdir(d))
    out=TEXD
    os.makedirs(out, exist_ok=True)
    want=["Planks021","Planks039","Leather037","Leather014","Metal047B","Metal048C","Fabric045","Wood060","Wood049","Wood066","Rust","Metal053C"]
    got={}
    for n in names:
        for w in want:
            if n.startswith(w+"_") and n.endswith(".zip"):
                z=zipfile.ZipFile(os.path.join(d,n))
                sub=os.path.join(out,w); os.makedirs(sub,exist_ok=True)
                z.extractall(sub); got[w]=os.listdir(sub)
    result={"all":[n for n in names if n.endswith('.zip')][60:], "got":got}


def step_02():
    """догрузить Wood098."""
    import os, zipfile
    d=SRC; out=TEXD
    for w in ["Wood098"]:
        z=zipfile.ZipFile(os.path.join(d,w+f"_{RES}-JPG.zip")); sub=os.path.join(out,w); os.makedirs(sub,exist_ok=True); z.extractall(sub)
    result=os.listdir(out)


def step_03():
    """геометрия: доски-основа, кожа, обод, умбон, рукоять (своя сцена mrpg_shields)."""
    import bpy, bmesh, math
    from mathutils import Vector

    # Своя сцена, чтобы не мешать другим (ворота, водоросли).
    sc = bpy.data.scenes.get("mrpg_shields") or bpy.data.scenes.new("mrpg_shields")
    use_scene(sc)
    for o in list(sc.collection.all_objects):
        bpy.data.objects.remove(o, do_unlink=True)

    def B(g):  # игровые координаты (x вправо, y вверх, лицо щита к -z) -> Blender
        return Vector((g[0], -g[2], g[1]))

    def make_obj(name, verts, faces):
        me = bpy.data.meshes.new(name)
        me.from_pydata([B(v) for v in verts], [], faces)
        me.validate(); me.update()
        ob = bpy.data.objects.new(name, me)
        sc.collection.objects.link(ob)
        return ob

    def board(name, rx, ry, bulge, thick, hole=0.062, nA=128, nT=18):
        def zf(x, y):
            rn2 = (x / rx) ** 2 + (y / ry) ** 2
            return -bulge * (1 - min(rn2, 1.0))
        V = []; F = []
        for i in range(nT + 1):
            t = i / nT
            t = t ** 0.8
            for j in range(nA):
                a = 2 * math.pi * j / nA
                hx, hy = hole * math.cos(a), hole * math.sin(a)
                ex, ey = rx * math.cos(a), ry * math.sin(a)
                x, y = hx + (ex - hx) * t, hy + (ey - hy) * t
                V.append((x, y, zf(x, y)))
        nf = len(V)
        V += [(x, y, z + thick) for (x, y, z) in V[:nf]]
        idx = lambda i, j: i * nA + (j % nA)
        for i in range(nT):
            for j in range(nA):
                a, b, c, d = idx(i, j), idx(i, j + 1), idx(i + 1, j + 1), idx(i + 1, j)
                F.append((a, d, c, b))                 # лицо (к -z)
                F.append((nf + a, nf + b, nf + c, nf + d))  # изнанка
        for j in range(nA):  # внешняя кромка и край отверстия под умбоном
            a, b = idx(nT, j), idx(nT, j + 1)
            F.append((a, b, nf + b, nf + a))
            a, b = idx(0, j), idx(0, j + 1)
            F.append((a, nf + a, nf + b, b))
        ob = make_obj(name, V, F)
        return ob, zf

    def tube_rim(name, rx, ry, zf, thick, r=0.0085, nA=160, nR=10):
        V = []; F = []
        for j in range(nA):
            a = 2 * math.pi * j / nA
            ex, ey = rx * math.cos(a), ry * math.sin(a)
            n = Vector((math.cos(a) / rx, math.sin(a) / ry, 0)).normalized()
            cz = zf(ex * 0.999, ey * 0.999) + thick * 0.5
            c = Vector((ex, ey, cz)) - n * 0.003
            for k in range(nR):
                b = 2 * math.pi * k / nR
                p = c + n * (r * math.cos(b)) + Vector((0, 0, 1)) * (r * 1.15 * math.sin(b))
                V.append(tuple(p))
        for j in range(nA):
            for k in range(nR):
                a = j * nR + k; b = j * nR + (k + 1) % nR
                c = ((j + 1) % nA) * nR + (k + 1) % nR; d = ((j + 1) % nA) * nR + k
                F.append((a, b, c, d))
        return make_obj(name, V, F)

    def handle(name, zf, thick, half=0.17, w=0.034, h=0.02, n=40):
        # Деревянная ручка поперёк изнанки: лежит на доске, над отверстием — хват.
        V = []; F = []
        for i in range(n + 1):
            x = -half + 2 * half * i / n
            zb = zf(x, 0.0) + thick if abs(x) > 0.064 else zf(0.064, 0.0) + thick
            for (y, dz) in ((-w / 2, 0.0), (w / 2, 0.0), (w / 2, h), (-w / 2, h)):
                V.append((x, y, zb + dz))
        for i in range(n):
            for k in range(4):
                a = i * 4 + k; b = i * 4 + (k + 1) % 4; c = (i + 1) * 4 + (k + 1) % 4; d = (i + 1) * 4 + k
                F.append((a, d, c, b))
        F.append((0, 1, 2, 3)); m = n * 4; F.append((m + 3, m + 2, m + 1, m))
        return make_obj(name, V, F)

    def lathe(name, prof, z0, n=48, flip=False):
        V = []; F = []
        for (r, h) in prof:
            for j in range(n):
                a = 2 * math.pi * j / n
                V.append((r * math.cos(a), r * math.sin(a), z0 - h))
        for i in range(len(prof) - 1):
            for j in range(n):
                a = i * n + j; b = i * n + (j + 1) % n; c = (i + 1) * n + (j + 1) % n; d = (i + 1) * n + j
                F.append((a, b, c, d) if not flip else (a, d, c, b))
        return make_obj(name, V, F)

    def rivets(name, pts, r=0.0075, h=0.004, n=10):
        V = []; F = []
        for (x, y, z, s) in pts:
            base = len(V)
            for k in range(3):
                rr = r * (1.0, 0.75, 0.0)[k] if k < 2 else 0.0
                for j in range(n):
                    a = 2 * math.pi * j / n
                    V.append((x + rr * math.cos(a), y + rr * math.sin(a), z + s * h * (0.0, 0.7, 1.0)[k]))
            for k in range(2):
                for j in range(n):
                    a = base + k * n + j; b = base + k * n + (j + 1) % n; c = base + (k + 1) * n + (j + 1) % n; d = base + (k + 1) * n + j
                    F.append((a, b, c, d) if s < 0 else (a, d, c, b))
        return make_obj(name, V, F)

    out = {}
    for key, rx, ry, bulge, thick, boss_prof, boss_z in (
        ("oval", 0.42, 0.52, 0.05, 0.012, [(0.092, 0.0), (0.092, 0.004), (0.084, 0.006), (0.066, 0.008), (0.064, 0.02), (0.058, 0.04), (0.046, 0.058), (0.028, 0.07), (0.0, 0.075)], None),
        ("round", 0.43, 0.43, 0.022, 0.011, [(0.095, 0.0), (0.095, 0.004), (0.086, 0.006), (0.07, 0.008), (0.068, 0.035), (0.04, 0.065), (0.02, 0.095), (0.014, 0.108), (0.016, 0.112), (0.0, 0.116)], None),
    ):
        bo, zf = board(f"{key}_board", rx, ry, bulge, thick)
        rim = tube_rim(f"{key}_rim", rx, ry, zf, thick)
        hd = handle(f"{key}_handle", zf, thick)
        zc = zf(0.07, 0.0)
        rv_pts = [(0.079 * math.cos(a), 0.079 * math.sin(a), zf(0.079, 0) + thick, 1) for a in (0.785, 2.356, 3.927, 5.498)]
        rv_pts += [(x, 0.0, zf(x, 0) + thick + 0.02, 1) for x in (-0.15, 0.15)]
        rv = rivets(f"{key}_nails", rv_pts)
        # Умбон: снаружи на лице, полый (внутренняя сторона на 2 мм глубже), заклёпки на фланце.
        outer = lathe(f"{key}_boss", boss_prof, zc - 0.0005)
        inner = lathe(f"{key}_boss_in", [(max(r - 0.002, 0.0), max(h - 0.002, 0.0)) for (r, h) in boss_prof[3:]], zc - 0.0005, flip=True)
        heads = rivets(f"{key}_boss_heads", [(0.079 * math.cos(a), 0.079 * math.sin(a), zf(0.079, 0) - 0.004, -1) for a in (0.785, 2.356, 3.927, 5.498)], r=0.007, h=0.005)
        out[key] = [o.name for o in (bo, rim, hd, rv, outer, inner, heads)]
    result = out


def step_04():
    """материалы из фото-текстур и масок рисунка."""
    import bpy, math
    T = TEXD
    D = WORK
    def img(path, color=True):
        im = bpy.data.images.load(path, check_existing=True)
        if not color: im.colorspace_settings.name = "Non-Color"
        return im

    def new_mat(name):
        m = bpy.data.materials.get(name) or bpy.data.materials.new(name)
        m.use_nodes = True
        nt = m.node_tree; nt.nodes.clear()
        out = nt.nodes.new("ShaderNodeOutputMaterial")
        bsdf = nt.nodes.new("ShaderNodeBsdfPrincipled")
        nt.links.new(bsdf.outputs[0], out.inputs[0])
        return m, nt, bsdf

    def coords(nt):
        tc = nt.nodes.new("ShaderNodeTexCoord")
        return tc.outputs["Object"]

    def sep(nt, v):
        s = nt.nodes.new("ShaderNodeSeparateXYZ"); nt.links.new(v, s.inputs[0]); return s

    def comb(nt, x, y, z=0.0):
        c = nt.nodes.new("ShaderNodeCombineXYZ")
        for i, val in enumerate((x, y, z)):
            if isinstance(val, (int, float)): c.inputs[i].default_value = val
            else: nt.links.new(val, c.inputs[i])
        return c.outputs[0]

    def math_(nt, op, a, b=None, clamp=False):
        n = nt.nodes.new("ShaderNodeMath"); n.operation = op; n.use_clamp = clamp
        for i, val in enumerate((a, b)):
            if val is None: continue
            if isinstance(val, (int, float)): n.inputs[i].default_value = val
            else: nt.links.new(val, n.inputs[i])
        return n.outputs[0]

    def mixc(nt, f, a, b, blend="MIX"):
        n = nt.nodes.new("ShaderNodeMix"); n.data_type = "RGBA"; n.blend_type = blend
        for sock, val in ((n.inputs[0], f), (n.inputs[6], a), (n.inputs[7], b)):
            if isinstance(val, (int, float)): sock.default_value = val
            elif isinstance(val, tuple): sock.default_value = val
            else: nt.links.new(val, sock)
        return n.outputs[2]

    def tex(nt, path, vec, color=True, proj="FLAT"):
        n = nt.nodes.new("ShaderNodeTexImage"); n.image = img(path, color); n.projection = proj
        nt.links.new(vec, n.inputs[0]); return n

    def noise(nt, vec, scale, detail=6.0, rough=0.6):
        n = nt.nodes.new("ShaderNodeTexNoise"); n.inputs["Scale"].default_value = scale
        n.inputs["Detail"].default_value = detail; n.inputs["Roughness"].default_value = rough
        nt.links.new(vec, n.inputs[0]); return n.outputs[0]

    def ramp(nt, f, a, b):
        n = nt.nodes.new("ShaderNodeMapRange"); n.inputs[1].default_value = a; n.inputs[2].default_value = b
        n.clamp = True; nt.links.new(f, n.inputs[0]); return n.outputs[0]

    def normal_map(nt, path, vec, strength=1.0):
        t = tex(nt, path, vec, color=False)
        nm = nt.nodes.new("ShaderNodeNormalMap"); nm.inputs[0].default_value = strength
        nt.links.new(t.outputs[0], nm.inputs[1]); return nm.outputs[0]

    def scale_vec(nt, v, s, off=(0, 0, 0)):
        n = nt.nodes.new("ShaderNodeMapping"); n.inputs["Scale"].default_value = (s, s, s); n.inputs["Location"].default_value = off
        nt.links.new(v, n.inputs[0]); return n.outputs[0]

    def planar_xz(nt, s, swap=False, off=(0.0, 0.0)):
        o = sep(nt, coords(nt))
        x, z = o.outputs[0], o.outputs[2]
        if swap: x, z = z, x
        return comb(nt, math_(nt, "MULTIPLY_ADD", x, s) if False else math_(nt, "ADD", math_(nt, "MULTIPLY", x, s), off[0]), math_(nt, "ADD", math_(nt, "MULTIPLY", z, s), off[1]))

    # ---------- лицо щита: краска по коже, маска росписи из картинки ----------
    def front_mat(key, field, design, c_r, c_g, quarters=False):
        m, nt, bsdf = new_mat(f"sh_{key}_front")
        o = sep(nt, coords(nt))
        uv = comb(nt, math_(nt, "MULTIPLY", math_(nt, "ADD", o.outputs[0], 0.55), 1 / 1.1), math_(nt, "MULTIPLY", math_(nt, "ADD", o.outputs[2], 0.55), 1 / 1.1))
        mask = tex(nt, design, uv, color=False); mask.extension = "CLIP"
        ms = nt.nodes.new("ShaderNodeSeparateColor"); nt.links.new(mask.outputs[0], ms.inputs[0])
        leather_uv = planar_xz(nt, 1.6)
        lc = tex(nt, os.path.join(T, "Leather037", f"Leather037_{RES}-JPG_Color.jpg"), leather_uv)
        col = mixc(nt, ms.outputs[0], field, c_r)
        col = mixc(nt, ms.outputs[1], col, c_g)
        # Краска лежит по коже: фактура кожи просвечивает, мазки кисти, выцветание.
        brush = noise(nt, scale_vec(nt, coords(nt), 1.0), 18.0, 4.0, 0.5)
        col = mixc(nt, 0.22, col, lc.outputs[0], "MULTIPLY")
        col = mixc(nt, ramp(nt, brush, 0.35, 0.75), col, (0.0, 0.0, 0.0, 1), "MIX")  # placeholder replaced below
        nt.nodes.remove(col.node)  # убрать заглушку
        col = mixc(nt, 0.22, mixc(nt, ms.outputs[1], mixc(nt, ms.outputs[0], field, c_r), c_g), lc.outputs[0], "MULTIPLY")
        fade = mixc(nt, ramp(nt, brush, 0.3, 0.8), col, (1.0, 0.95, 0.85, 1), "SCREEN")
        col = mixc(nt, 0.12, col, fade)
        # Сколы краски: проступает тёмная кожа (у края больше).
        rad = math_(nt, "SQRT", math_(nt, "ADD", math_(nt, "POWER", math_(nt, "DIVIDE", o.outputs[0], 0.42 if key == "oval" else 0.43), 2.0), math_(nt, "POWER", math_(nt, "DIVIDE", o.outputs[2], 0.52 if key == "oval" else 0.43), 2.0)))
        chip_n = noise(nt, scale_vec(nt, coords(nt), 1.0), 34.0, 8.0, 0.7)
        chip = ramp(nt, math_(nt, "ADD", chip_n, math_(nt, "MULTIPLY", ramp(nt, rad, 0.8, 1.0), 0.22)), 0.66, 0.7)
        col = mixc(nt, chip, col, mixc(nt, 0.0, lc.outputs[0], lc.outputs[0]), "MIX")
        col = mixc(nt, chip, col, (0.16, 0.1, 0.06, 1), "MULTIPLY")
        # Грязь и копоть ближе к низу и к краю.
        dirt = ramp(nt, math_(nt, "ADD", noise(nt, coords(nt), 5.0, 5.0, 0.6), math_(nt, "MULTIPLY", ramp(nt, o.outputs[2], 0.1, -0.5), 0.3)), 0.5, 1.0)
        col = mixc(nt, math_(nt, "MULTIPLY", dirt, 0.45), col, (0.25, 0.2, 0.15, 1), "MULTIPLY")
        nt.links.new(col, bsdf.inputs["Base Color"])
        rough = math_(nt, "ADD", 0.55, math_(nt, "MULTIPLY", chip, 0.2))
        nt.links.new(rough, bsdf.inputs["Roughness"])
        nrm = normal_map(nt, os.path.join(T, "Leather037", f"Leather037_{RES}-JPG_NormalGL.jpg"), leather_uv, 0.6)
        bump = nt.nodes.new("ShaderNodeBump"); bump.inputs[0].default_value = 0.25; bump.inputs["Distance"].default_value = 0.002
        nt.links.new(chip, bump.inputs["Height"]); nt.links.new(nrm, bump.inputs["Normal"])
        nt.links.new(bump.outputs[0], bsdf.inputs["Normal"])
        return m

    # ---------- изнанка: доски клеёной основы (вертикальные), засаленная у ручки ----------
    def back_mat(key):
        m, nt, bsdf = new_mat(f"sh_{key}_back")
        uv = planar_xz(nt, 1.0, swap=True, off=(0.13, 0.31))
        c = tex(nt, os.path.join(T, "Planks021", f"Planks021_{RES}-JPG_Color.jpg"), uv)
        col = mixc(nt, 1.0, c.outputs[0], (0.78, 0.6, 0.42, 1), "MULTIPLY")
        o = sep(nt, coords(nt))
        grime = ramp(nt, math_(nt, "ADD", noise(nt, coords(nt), 7.0, 6.0, 0.6), math_(nt, "MULTIPLY", ramp(nt, math_(nt, "ABSOLUTE", o.outputs[0]), 0.25, 0.0), ramp(nt, math_(nt, "ABSOLUTE", o.outputs[2]), 0.12, 0.0))), 0.45, 1.1)
        col = mixc(nt, math_(nt, "MULTIPLY", grime, 0.6), col, (0.3, 0.22, 0.15, 1), "MULTIPLY")
        nt.links.new(col, bsdf.inputs["Base Color"])
        r = tex(nt, os.path.join(T, "Planks021", f"Planks021_{RES}-JPG_Roughness.jpg"), uv, color=False)
        nt.links.new(math_(nt, "MULTIPLY_ADD", r.outputs[0], 0.25, 0.62) if False else math_(nt, "ADD", math_(nt, "MULTIPLY", r.outputs[0], 0.25), 0.62), bsdf.inputs["Roughness"])
        nt.links.new(normal_map(nt, os.path.join(T, "Planks021", f"Planks021_{RES}-JPG_NormalGL.jpg"), uv, 1.0), bsdf.inputs["Normal"])
        return m

    def end_grain_mat(key):
        m, nt, bsdf = new_mat(f"sh_{key}_edge")
        c = tex(nt, os.path.join(T, "Wood060", f"Wood060_{RES}-JPG_Color.jpg"), scale_vec(nt, coords(nt), 3.0), proj="BOX")
        nt.links.new(mixc(nt, 1.0, c.outputs[0], (0.7, 0.6, 0.5, 1), "MULTIPLY"), bsdf.inputs["Base Color"])
        bsdf.inputs["Roughness"].default_value = 0.8
        return m

    # ---------- оковка края: сыромятная кожа, прошитая через доску ----------
    def rim_mat(key):
        m, nt, bsdf = new_mat(f"sh_{key}_rim")
        o = sep(nt, coords(nt))
        ang = math_(nt, "ARCTAN2", o.outputs[2], o.outputs[0])
        st = math_(nt, "FRACT", math_(nt, "MULTIPLY", ang, 31.0))
        stitch = ramp(nt, math_(nt, "ABSOLUTE", math_(nt, "SUBTRACT", st, 0.5)), 0.12, 0.06)
        c = tex(nt, os.path.join(T, "Leather037", f"Leather037_{RES}-JPG_Color.jpg"), scale_vec(nt, coords(nt), 2.5), proj="BOX")
        col = mixc(nt, 1.0, c.outputs[0], (0.95, 0.8, 0.62, 1), "MULTIPLY")
        wear = ramp(nt, noise(nt, coords(nt), 40.0, 6.0, 0.6), 0.5, 0.8)
        col = mixc(nt, math_(nt, "MULTIPLY", wear, 0.35), col, (0.85, 0.7, 0.5, 1), "SCREEN")
        col = mixc(nt, stitch, col, (0.22, 0.14, 0.08, 1))
        nt.links.new(col, bsdf.inputs["Base Color"])
        bsdf.inputs["Roughness"].default_value = 0.62
        bump = nt.nodes.new("ShaderNodeBump"); bump.inputs[0].default_value = 0.6; bump.inputs["Distance"].default_value = 0.0015
        nt.links.new(math_(nt, "SUBTRACT", 1.0, stitch), bump.inputs["Height"]); nt.links.new(bump.outputs[0], bsdf.inputs["Normal"])
        return m

    # ---------- ручка: дерево, посередине обмотка кожаным ремнём ----------
    def handle_mat(key):
        m, nt, bsdf = new_mat(f"sh_{key}_handle")
        o = sep(nt, coords(nt))
        wood = tex(nt, os.path.join(T, "Wood060", f"Wood060_{RES}-JPG_Color.jpg"), comb(nt, math_(nt, "MULTIPLY", o.outputs[0], 1.5), math_(nt, "MULTIPLY", o.outputs[1], 8.0)))
        wrap_zone = ramp(nt, math_(nt, "ABSOLUTE", o.outputs[0]), 0.066, 0.062)
        spiral = math_(nt, "FRACT", math_(nt, "ADD", math_(nt, "MULTIPLY", o.outputs[0], 55.0), math_(nt, "MULTIPLY", o.outputs[2], 20.0)))
        ridge = ramp(nt, math_(nt, "ABSOLUTE", math_(nt, "SUBTRACT", spiral, 0.5)), 0.5, 0.35)
        lc = tex(nt, os.path.join(T, "Leather037", f"Leather037_{RES}-JPG_Color.jpg"), scale_vec(nt, coords(nt), 4.0), proj="BOX")
        leather = mixc(nt, ridge, mixc(nt, 1.0, lc.outputs[0], (0.55, 0.4, 0.3, 1), "MULTIPLY"), mixc(nt, 1.0, lc.outputs[0], (0.85, 0.66, 0.48, 1), "MULTIPLY"))
        col = mixc(nt, wrap_zone, mixc(nt, 1.0, wood.outputs[0], (0.85, 0.72, 0.58, 1), "MULTIPLY"), leather)
        nt.links.new(col, bsdf.inputs["Base Color"])
        bsdf.inputs["Roughness"].default_value = 0.6
        bump = nt.nodes.new("ShaderNodeBump"); bump.inputs[0].default_value = 0.5; bump.inputs["Distance"].default_value = 0.002
        nt.links.new(math_(nt, "MULTIPLY", ridge, wrap_zone), bump.inputs["Height"]); nt.links.new(bump.outputs[0], bsdf.inputs["Normal"])
        return m

    # ---------- железо: кованый умбон, тёмный, с ржавчиной в углублениях ----------
    def iron_mat(name):
        m, nt, bsdf = new_mat(name)
        c = tex(nt, os.path.join(T, "Metal053C", f"Metal053C_{RES}-JPG_Color.jpg"), scale_vec(nt, coords(nt), 6.0), proj="BOX")
        base = mixc(nt, 1.0, c.outputs[0], (0.32, 0.31, 0.3, 1), "MULTIPLY")
        hammer = noise(nt, coords(nt), 90.0, 3.0, 0.5)
        rust_n = noise(nt, coords(nt), 22.0, 8.0, 0.65)
        rust = ramp(nt, rust_n, 0.58, 0.72)
        col = mixc(nt, rust, base, (0.32, 0.16, 0.07, 1))
        col = mixc(nt, math_(nt, "MULTIPLY", ramp(nt, hammer, 0.3, 0.7), 0.25), col, (0.5, 0.5, 0.5, 1), "SCREEN")
        nt.links.new(col, bsdf.inputs["Base Color"])
        nt.links.new(math_(nt, "SUBTRACT", 1.0, math_(nt, "MULTIPLY", rust, 0.85)), bsdf.inputs["Metallic"])
        nt.links.new(math_(nt, "ADD", 0.38, math_(nt, "MULTIPLY", rust, 0.45)), bsdf.inputs["Roughness"])
        bump = nt.nodes.new("ShaderNodeBump"); bump.inputs[0].default_value = 0.35; bump.inputs["Distance"].default_value = 0.002
        nt.links.new(hammer, bump.inputs["Height"]); nt.links.new(bump.outputs[0], bsdf.inputs["Normal"])
        return m

    mats = {}
    mats["oval_front"] = front_mat("oval", (0.42, 0.06, 0.035, 1), os.path.join(D, "oval_design.png"), (0.78, 0.56, 0.16, 1), (0.86, 0.82, 0.7, 1))
    mats["round_front"] = front_mat("round", (0.6, 0.43, 0.17, 1), os.path.join(D, "round_design.png"), (0.1, 0.085, 0.07, 1), (0.86, 0.82, 0.7, 1))
    for k in ("oval", "round"):
        mats[k + "_back"] = back_mat(k); mats[k + "_edge"] = end_grain_mat(k); mats[k + "_rim"] = rim_mat(k); mats[k + "_handle"] = handle_mat(k)
    mats["iron"] = iron_mat("sh_iron")
    result = {"mats": [m.name for m in mats.values()]}


def step_05():
    """раздать материалы по частям."""
    import bpy, math
    from mathutils import Vector
    sc = bpy.data.scenes["mrpg_shields"]
    M = bpy.data.materials
    def setmats(ob, names):
        ob.data.materials.clear()
        for n in names: ob.data.materials.append(M[n])
    for k in ("oval", "round"):
        b = bpy.data.objects[f"{k}_board"]
        setmats(b, [f"sh_{k}_front", f"sh_{k}_back", f"sh_{k}_edge"])
        for p in b.data.polygons:
            ny = p.normal.y
            p.material_index = 0 if ny > 0.35 else (1 if ny < -0.35 else 2)
            p.use_smooth = True
        for part, mat in (("rim", f"sh_{k}_rim"), ("handle", f"sh_{k}_handle"), ("nails", "sh_iron"), ("boss", "sh_iron"), ("boss_in", "sh_iron"), ("boss_heads", "sh_iron")):
            o = bpy.data.objects[f"{k}_{part}"]; setmats(o, [mat])
            for p in o.data.polygons: p.use_smooth = part not in ("handle",)
    # Раздвинуть: овальный слева, круглый справа (только для превью).
    for o in sc.collection.all_objects:
        o.location.x = -0.5 if o.name.startswith("oval") else 0.5
    # Свет и камера для превью.
    def ensure(name, data):
        o = bpy.data.objects.get(name)
        if o is None:
            o = bpy.data.objects.new(name, data); sc.collection.objects.link(o)
        return o
    sun = ensure("sh_sun", bpy.data.lights.new("sh_sun", "SUN")); sun.data.energy = 3.5
    sun.rotation_euler = (math.radians(55), 0, math.radians(30))
    cam = ensure("sh_cam", bpy.data.cameras.new("sh_cam")); sc.camera = cam; cam.data.lens = 50
    w = sc.world or bpy.data.worlds.new("sh_world"); sc.world = w; w.use_nodes = True
    w.node_tree.nodes["Background"].inputs[1].default_value = 0.6
    w.node_tree.nodes["Background"].inputs[0].default_value = (0.55, 0.6, 0.7, 1)
    sc.render.engine = "BLENDER_EEVEE"
    sc.render.resolution_x = 1400; sc.render.resolution_y = 800
    sc.view_settings.view_transform = "Standard"
    def shot(path, loc, target):
        cam.location = Vector(loc)
        d = Vector(target) - cam.location
        cam.rotation_euler = d.to_track_quat("-Z", "Y").to_euler()
        sc.render.filepath = path
        render_still(sc)
    shot(os.path.join(WORK, "prev_front.png"), (0.0, 2.6, 0.15), (0.0, 0.0, 0.0))
    shot(os.path.join(WORK, "prev_back.png"), (0.25, -2.4, 0.4), (0.0, 0.0, 0.0))
    result = {"ok": True}


def step_06():
    """нормали: замкнутые пересчитать, открытые развернуть по направлению."""
    import bpy, bmesh
    from mathutils import Vector
    fixed = {}
    for o in bpy.data.scenes["mrpg_shields"].collection.all_objects:
        if o.type != "MESH": continue
        me = o.data
        bm = bmesh.new(); bm.from_mesh(me)
        closed = all(e.is_manifold for e in bm.edges)
        if closed:
            bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
        else:
            # Открытые (умбон, заклёпки): нормали наружу от оси умбона / от центра заклёпки.
            c = Vector((0, 0, 0))
            for f in bm.faces:
                fc = f.calc_center_median()
                if o.name.endswith("boss"):
                    out = Vector((fc.x, fc.y + 0.06, fc.z))  # ось по Y, центр сферы позади
                    want = out
                elif o.name.endswith("boss_in"):
                    want = -Vector((fc.x, fc.y + 0.06, fc.z))
                else:
                    want = None
                if want is not None and f.normal.dot(want) < 0:
                    f.normal_flip()
        bm.to_mesh(me); bm.free(); me.update()
        fixed[o.name] = closed
    # Перераскрасить доску по новым нормалям.
    for k in ("oval", "round"):
        b = bpy.data.objects[f"{k}_board"]
        for p in b.data.polygons:
            ny = p.normal.y
            p.material_index = 0 if ny > 0.35 else (1 if ny < -0.35 else 2)
    result = fixed


def step_07():
    """подстройка цвета заклёпок и сколов."""
    import bpy
    def find_mix(m, col):
        for n in m.node_tree.nodes:
            if n.bl_idname == "ShaderNodeMix" and n.data_type == "RGBA":
                v = tuple(round(x, 2) for x in n.inputs[7].default_value[:3])
                if v == col: return n
    for k in ("oval", "round"):
        m = bpy.data.materials[f"sh_{k}_back"]
        n = find_mix(m, (0.78, 0.6, 0.42)); n.inputs[7].default_value = (0.58, 0.46, 0.35, 1)
        n = find_mix(m, (0.3, 0.22, 0.15)); n.inputs[0].links and None
    m = bpy.data.materials["sh_round_front"]
    n = find_mix(m, (0.1, 0.09, 0.07)) or find_mix(m, (0.1, 0.08, 0.07))
    if n: n.inputs[7].default_value = (0.035, 0.03, 0.026, 1)
    for m in bpy.data.materials:
        if m.name.startswith("sh_"): m.use_backface_culling = True
    import math
    from mathutils import Vector
    sc = bpy.data.scenes["mrpg_shields"]; cam = bpy.data.objects["sh_cam"]
    def shot(path, loc, target):
        cam.location = Vector(loc); d = Vector(target) - cam.location
        cam.rotation_euler = d.to_track_quat("-Z", "Y").to_euler()
        sc.render.filepath = path; render_still(sc)
    shot(os.path.join(WORK, "prev_front.png"), (0.3, 2.4, 0.35), (0.0, 0.0, 0.0))
    shot(os.path.join(WORK, "prev_back.png"), (0.25, -2.4, 0.4), (0.0, 0.0, 0.0))
    shot(os.path.join(WORK, "prev_close.png"), (-0.62, -0.5, 0.1), (-0.5, 0.0, 0.0))
    result = {"round_fix": bool(n)}


def step_08():
    """подстройка оттенка досок сзади."""
    import bpy
    def find_mix(m, col, blend=None):
        out = []
        for n in m.node_tree.nodes:
            if n.bl_idname == "ShaderNodeMix" and n.data_type == "RGBA":
                v = tuple(round(x, 2) for x in n.inputs[7].default_value[:3])
                if v == col and (blend is None or n.blend_type == blend): out.append(n)
        return out
    log = {}
    for k in ("oval", "round"):
        m = bpy.data.materials[f"sh_{k}_back"]
        ns = find_mix(m, (0.58, 0.46, 0.35)); log[k + "_back"] = len(ns)
        for n in ns: n.inputs[7].default_value = (0.46, 0.37, 0.29, 1)
        for n in find_mix(m, (0.3, 0.22, 0.15)): n.inputs[7].default_value = (0.22, 0.17, 0.13, 1)
        m = bpy.data.materials[f"sh_{k}_front"]
        ns = find_mix(m, (0.16, 0.1, 0.06)); log[k + "_chip"] = len(ns)
        for n in ns: n.inputs[7].default_value = (0.5, 0.36, 0.24, 1)
        # Ручка: волокна вдоль ручки (x), не поперёк.
        m = bpy.data.materials[f"sh_{k}_handle"]; nt = m.node_tree
        for n in nt.nodes:
            if n.bl_idname == "ShaderNodeTexImage" and "Wood060" in n.image.name:
                comb = n.inputs[0].links[0].from_node
                sepn = [l.from_node for l in comb.inputs[0].links][0].inputs[0].links[0].from_node  # multiply <- separate
                mul_y = comb.inputs[1].links[0].from_node
                nt.links.new(sepn.outputs[2], mul_y.inputs[0])
                mul_y.inputs[1].default_value = 6.0
        for n in find_mix(m, (0.85, 0.72, 0.58)): n.inputs[7].default_value = (0.62, 0.5, 0.4, 1)
    m = bpy.data.materials["sh_iron"]; nt = m.node_tree
    for n in nt.nodes:
        if n.bl_idname == "ShaderNodeMath" and n.operation == "ADD" and abs(n.inputs[0].default_value - 0.38) < 1e-3:
            n.inputs[0].default_value = 0.55
    for n in find_mix(m, (0.32, 0.31, 0.3)): n.inputs[7].default_value = (0.22, 0.21, 0.2, 1)
    import math
    from mathutils import Vector
    sc = bpy.data.scenes["mrpg_shields"]; cam = bpy.data.objects["sh_cam"]
    def shot(path, loc, target):
        cam.location = Vector(loc); d = Vector(target) - cam.location
        cam.rotation_euler = d.to_track_quat("-Z", "Y").to_euler()
        sc.render.filepath = path; render_still(sc)
    shot(os.path.join(WORK, "prev_back.png"), (0.25, -2.4, 0.4), (0.0, 0.0, 0.0))
    shot(os.path.join(WORK, "prev_close.png"), (-0.62, -0.5, 0.1), (-0.5, 0.0, 0.0))
    result = log


def step_09():
    """слить детали в body и boss."""
    import bpy
    sc = bpy.data.scenes["mrpg_shields"]
    use_scene(sc)
    for o in sc.collection.all_objects: o.location.x = 0.0
    def join(names, newname):
        bpy.ops.object.select_all(action="DESELECT")
        objs = [bpy.data.objects[n] for n in names]
        for o in objs: o.select_set(True)
        bpy.context.view_layer.objects.active = objs[0]
        bpy.ops.object.join()
        o = bpy.context.view_layer.objects.active
        o.name = newname; o.data.name = newname
        return o
    res = {}
    for k in ("oval", "round"):
        body = join([f"{k}_board", f"{k}_rim", f"{k}_handle", f"{k}_nails"], f"shield_{k}.body")
        boss = join([f"{k}_boss", f"{k}_boss_in", f"{k}_boss_heads"], f"shield_{k}.boss")
        for o, margin in ((body, 0.004), (boss, 0.01)):
            bpy.ops.object.select_all(action="DESELECT"); o.select_set(True); bpy.context.view_layer.objects.active = o
            bpy.ops.object.mode_set(mode="EDIT"); bpy.ops.mesh.select_all(action="SELECT")
            bpy.ops.uv.smart_project(angle_limit=1.15, island_margin=margin, area_weight=1.0, scale_to_bounds=True)
            bpy.ops.object.mode_set(mode="OBJECT")
        res[k] = [body.name, boss.name, len(body.data.polygons), len(boss.data.polygons)]
    result = res


def step_10():
    """UV: развёртка, обод отдельной полосой."""
    import bpy, os
    sc = bpy.data.scenes["mrpg_shields"]; use_scene(sc)
    sc.render.engine = "CYCLES"; sc.cycles.samples = 8; sc.cycles.device = "CPU"
    try:
        prefs = bpy.context.preferences.addons["cycles"].preferences
        prefs.get_devices()
        if any(d.type in ("CUDA", "OPTIX") for d in prefs.devices):
            prefs.compute_device_type = "OPTIX" if any(d.type == "OPTIX" for d in prefs.devices) else "CUDA"
            for d in prefs.devices: d.use = True
            sc.cycles.device = "GPU"
    except Exception as e:
        pass
    sc.render.bake.margin = MARGIN
    OUT = BAKED
    os.makedirs(OUT, exist_ok=True)
    def bake(obj, size, kind, tag, noncolor):
        name = f"{obj.name}_{tag}"
        im = bpy.data.images.get(name) or bpy.data.images.new(name, size, size, alpha=False)
        im.scale(size, size)
        if noncolor: im.colorspace_settings.name = "Non-Color"
        for slot in obj.material_slots:
            nt = slot.material.node_tree
            n = nt.nodes.get("BAKE_TARGET") or nt.nodes.new("ShaderNodeTexImage")
            n.name = "BAKE_TARGET"; n.image = im
            nt.nodes.active = n
        bpy.ops.object.select_all(action="DESELECT"); obj.select_set(True); bpy.context.view_layer.objects.active = obj
        if kind == "DIFFUSE":
            bpy.ops.object.bake(type="DIFFUSE", pass_filter={"COLOR"}, use_clear=True)
        else:
            bpy.ops.object.bake(type=kind, use_clear=True)
        im.filepath_raw = os.path.join(OUT, name + ".png"); im.file_format = "PNG"; im.save()
        return im.filepath_raw
    done = []
    for k in ("oval", "round"):
        for part, size in (("body", BODY), ("boss", BOSS)):
            o = bpy.data.objects[f"shield_{k}.{part}"]
            for kind, tag, nc in (("DIFFUSE", "col", False), ("ROUGHNESS", "rough", True), ("NORMAL", "nrm", True)):
                done.append(bake(o, size, kind, tag, nc))
    result = {"files": done, "device": sc.cycles.device}


def step_11():
    """запечь цвет, шероховатость и нормали."""
    import bpy, os
    sc = bpy.data.scenes["mrpg_shields"]; use_scene(sc)
    OUT = BAKED
    def bake(obj, size, kind, tag):
        im = bpy.data.images[f"{obj.name}_{tag}"]
        for slot in obj.material_slots:
            nt = slot.material.node_tree; n = nt.nodes["BAKE_TARGET"]; n.image = im; nt.nodes.active = n
        bpy.ops.object.select_all(action="DESELECT"); obj.select_set(True); bpy.context.view_layer.objects.active = obj
        if kind == "DIFFUSE": bpy.ops.object.bake(type="DIFFUSE", pass_filter={"COLOR"}, use_clear=True)
        else: bpy.ops.object.bake(type=kind, use_clear=True)
        im.save()
    for k in ("oval", "round"):
        o = bpy.data.objects[f"shield_{k}.body"]
        for kind, tag in (("DIFFUSE", "col"), ("ROUGHNESS", "rough"), ("NORMAL", "nrm")):
            bake(o, BODY, kind, tag)
    result = {"ok": 1}


def step_12():
    """UV рукояти вдоль волокон."""
    import bpy, bmesh, math
    sc = bpy.data.scenes["mrpg_shields"]; use_scene(sc)
    res = {}
    for k, rx, ry in (("oval", 0.42, 0.52), ("round", 0.43, 0.43)):
        o = bpy.data.objects[f"shield_{k}.body"]
        rim_idx = [i for i, s in enumerate(o.material_slots) if s.material.name == f"sh_{k}_rim"][0]
        bpy.ops.object.select_all(action="DESELECT"); o.select_set(True); bpy.context.view_layer.objects.active = o
        bpy.ops.object.mode_set(mode="EDIT")
        bm = bmesh.from_edit_mesh(o.data)
        for f in bm.faces: f.select = f.material_index != rim_idx
        bmesh.update_edit_mesh(o.data)
        bpy.ops.uv.smart_project(angle_limit=1.15, island_margin=0.004, area_weight=1.0, scale_to_bounds=True)
        bm = bmesh.from_edit_mesh(o.data); uv = bm.loops.layers.uv.active
        for f in bm.faces:
            if f.material_index != rim_idx:
                for l in f.loops: l[uv].uv.y *= 0.925
            else:
                us = []; vs = []
                for l in f.loops:
                    p = l.vert.co
                    a = math.atan2(p.z, p.x)
                    u = (a / (2 * math.pi)) % 1.0
                    ex, ez = rx * math.cos(a), ry * math.sin(a)
                    n = (math.cos(a) / rx, math.sin(a) / ry); nl = math.hypot(*n); n = (n[0] / nl, n[1] / nl)
                    dr = (p.x - ex) * n[0] + (p.z - ez) * n[1]
                    v = (math.atan2(p.y, dr) / (2 * math.pi)) % 1.0
                    us.append(u); vs.append(v)
                if max(us) - min(us) > 0.5: us = [u + 1.0 if u < 0.5 else u for u in us]
                if max(vs) - min(vs) > 0.5: vs = [v + 1.0 if v < 0.5 else v for v in vs]
                for l, u, v in zip(f.loops, us, vs):
                    l[uv].uv = (u * 0.995, 0.935 + v * 0.06 * 0.5)
        bmesh.update_edit_mesh(o.data)
        bpy.ops.object.mode_set(mode="OBJECT")
        res[k] = rim_idx
    result = res


def step_13():
    """перепечь после правки UV."""
    import bpy, os
    sc = bpy.data.scenes["mrpg_shields"]; use_scene(sc)
    def bake(obj, kind, tag):
        im = bpy.data.images[f"{obj.name}_{tag}"]
        for slot in obj.material_slots:
            nt = slot.material.node_tree; n = nt.nodes["BAKE_TARGET"]; n.image = im; nt.nodes.active = n
        bpy.ops.object.select_all(action="DESELECT"); obj.select_set(True); bpy.context.view_layer.objects.active = obj
        if kind == "DIFFUSE": bpy.ops.object.bake(type="DIFFUSE", pass_filter={"COLOR"}, use_clear=True)
        else: bpy.ops.object.bake(type=kind, use_clear=True)
        im.save()
    for k in ("oval", "round"):
        o = bpy.data.objects[f"shield_{k}.body"]
        for kind, tag in (("DIFFUSE", "col"), ("ROUGHNESS", "rough"), ("NORMAL", "nrm")):
            bake(o, kind, tag)
    result = {"ok": 1}


def step_14():
    """последние правки сетки."""
    import bpy, bmesh
    sc = bpy.data.scenes["mrpg_shields"]; use_scene(sc)
    for k in ("oval", "round"):
        o = bpy.data.objects[f"shield_{k}.body"]
        rim_idx = [i for i, s in enumerate(o.material_slots) if s.material.name == f"sh_{k}_rim"][0]
        bpy.ops.object.select_all(action="DESELECT"); o.select_set(True); bpy.context.view_layer.objects.active = o
        bpy.ops.object.mode_set(mode="EDIT")
        bm = bmesh.from_edit_mesh(o.data)
        rim_uv = {}
        uv = bm.loops.layers.uv.active
        for f in bm.faces:
            f.select = f.material_index != rim_idx
            if f.material_index == rim_idx:
                for l in f.loops: rim_uv[l.index] = l[uv].uv.copy()
        bmesh.update_edit_mesh(o.data)
        bpy.ops.uv.smart_project(angle_limit=1.15, island_margin=0.004, area_weight=1.0, scale_to_bounds=False)
        bpy.ops.uv.select_all(action="SELECT")
        bpy.ops.uv.pack_islands(rotate=True, rotate_method="CARDINAL", scale=True, margin_method="SCALED", margin=0.004, shape_method="CONCAVE")
        bm = bmesh.from_edit_mesh(o.data); uv = bm.loops.layers.uv.active
        for f in bm.faces:
            if f.material_index != rim_idx:
                for l in f.loops: l[uv].uv.y *= 0.925
            else:
                for l in f.loops: l[uv].uv = rim_uv[l.index]
        bmesh.update_edit_mesh(o.data); bpy.ops.object.mode_set(mode="OBJECT")
    def bake(obj, kind, tag):
        im = bpy.data.images[f"{obj.name}_{tag}"]
        for slot in obj.material_slots:
            nt = slot.material.node_tree; n = nt.nodes["BAKE_TARGET"]; n.image = im; nt.nodes.active = n
        bpy.ops.object.select_all(action="DESELECT"); obj.select_set(True); bpy.context.view_layer.objects.active = obj
        if kind == "DIFFUSE": bpy.ops.object.bake(type="DIFFUSE", pass_filter={"COLOR"}, use_clear=True)
        else: bpy.ops.object.bake(type=kind, use_clear=True)
        im.save()
    for k in ("oval", "round"):
        o = bpy.data.objects[f"shield_{k}.body"]
        for kind, tag in (("DIFFUSE", "col"), ("ROUGHNESS", "rough"), ("NORMAL", "nrm")):
            bake(o, kind, tag)
    result = {"ok": 1}


def step_15():
    """итоговые материалы на запечённых картах."""
    import bpy, os
    sc = bpy.data.scenes["mrpg_shields"]; use_scene(sc)
    def final_mat(name, col, rough, nrm, metallic):
        m = bpy.data.materials.get(name) or bpy.data.materials.new(name)
        m.use_nodes = True; nt = m.node_tree; nt.nodes.clear()
        out = nt.nodes.new("ShaderNodeOutputMaterial"); b = nt.nodes.new("ShaderNodeBsdfPrincipled")
        nt.links.new(b.outputs[0], out.inputs[0])
        t = nt.nodes.new("ShaderNodeTexImage"); t.image = col; nt.links.new(t.outputs[0], b.inputs["Base Color"])
        r = nt.nodes.new("ShaderNodeTexImage"); r.image = rough; rough.colorspace_settings.name = "Non-Color"
        if metallic > 0:
            sepc = nt.nodes.new("ShaderNodeSeparateColor"); nt.links.new(r.outputs[0], sepc.inputs[0])
            nt.links.new(sepc.outputs[0], b.inputs["Roughness"])
            b.inputs["Metallic"].default_value = metallic
        else:
            nt.links.new(r.outputs[0], b.inputs["Roughness"]); b.inputs["Metallic"].default_value = 0.0
        n = nt.nodes.new("ShaderNodeTexImage"); n.image = nrm; nrm.colorspace_settings.name = "Non-Color"
        nm = nt.nodes.new("ShaderNodeNormalMap"); nt.links.new(n.outputs[0], nm.inputs[1]); nt.links.new(nm.outputs[0], b.inputs["Normal"])
        m.use_backface_culling = True
        return m
    I = bpy.data.images
    objs = []
    for k in ("oval", "round"):
        for part, metal in (("body", 0.0), ("boss", 0.75)):
            o = bpy.data.objects[f"shield_{k}.{part}"]
            mname = f"shield_{k}" if part == "body" else f"shield_{k}_boss"
            m = final_mat(mname, I[f"{o.name}_col"], I[f"{o.name}_rough"], I[f"{o.name}_nrm"], metal)
            o.data.materials.clear(); o.data.materials.append(m)
            objs.append(o)
    bpy.ops.object.select_all(action="DESELECT")
    for o in objs: o.select_set(True)
    bpy.context.view_layer.objects.active = objs[0]
    path = os.path.join(WORK, "shields.glb")
    bpy.ops.export_scene.gltf(filepath=path, export_format="GLB", use_selection=True, export_yup=True, export_apply=True,
                              export_image_format="JPEG", export_jpeg_quality=90, export_tangents=True, export_materials="EXPORT")
    bpy.ops.wm.save_as_mainfile(filepath=os.path.join(WORK, "shields.blend"), copy=True)
    result = {"size": os.path.getsize(path)}


def step_16():
    """экспорт shields.glb."""
    import bpy, os
    sc = bpy.data.scenes["mrpg_shields"]; use_scene(sc)
    path = os.path.join(WORK, "shields.glb")
    objs = [bpy.data.objects[f"shield_{k}.{p}"] for k in ("oval", "round") for p in ("body", "boss")]
    bpy.ops.object.select_all(action="DESELECT")
    for o in objs: o.select_set(True)
    bpy.context.view_layer.objects.active = objs[0]
    bpy.ops.export_scene.gltf(filepath=path, export_format="GLB", use_selection=True, use_active_scene=True, export_yup=True, export_apply=True,
                              export_image_format="JPEG", export_jpeg_quality=90, export_tangents=True, export_materials="EXPORT")
    result = {"size": os.path.getsize(path), "scene": bpy.context.scene.name}


STEPS = [step_01, step_02, step_03, step_04, step_05, step_06, step_07, step_08, step_09, step_10, step_11, step_12, step_13, step_14, step_15, step_16]

if __name__ == "__main__":
    try:
        import bpy  # noqa: F401
    except ImportError:
        make_design_masks()
    else:
        for step in STEPS:
            step()
