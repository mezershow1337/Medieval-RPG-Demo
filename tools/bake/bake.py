#!/usr/bin/env python3
"""Запекание текстур и моделей на серверах GitHub (.github/workflows/bake.yml).

Там доступны фото-источники генераторов (ambientCG, Poly Haven, MakeHuman) и много машин
сразу: предметы, люди и фотоматериалы в 2048 запекаются часами, а так — параллельно.

Задачи — в tools/bake/jobs.txt, по строке «имя: команда». Workflow запускается push-ем в
ветку claude/…, который меняет этот файл: каждая задача идёт на своей машине, изменённые
файлы assets/ и src/ собираются в один коммит в ту же ветку. Строки «after: команда» выполняются по порядку уже после
всех задач, на одной машине: так из частей, запечённых порознь (например, своих слоёв
фотоматериалов в bake-out/), собирается общий результат. Папка bake-out/ переезжает из задач
в «after» и в репозиторий не попадает.

Подкоманды (их вызывает workflow):
  plan <jobs.txt>          — задачи для матрицы и команды «after» (строки jobs=… и after=…
                             для $GITHUB_OUTPUT);
  collect <папка>          — изменения рабочей копии: files.tar и deleted.txt;
  apply <папка артефактов> — разложить результаты всех задач по рабочей копии;
  after <jobs.txt>         — выполнить команды «after».
Только стандартная библиотека Python.
"""

import json
import re
import subprocess
import sys
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
# Что задачи меняют: модели, текстуры, иконки и сгенерированные таблицы в src/; bake-out/ —
# промежуточные файлы для команд «after».
TRACKED = ["assets", "src", "bake-out"]


def parse(path):
    jobs, after = [], []
    for line in Path(path).read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        name, cmd = line.split(":", 1)
        name, cmd = name.strip(), cmd.strip()
        if name == "after":
            after.append(cmd)
            continue
        if not re.fullmatch(r"[a-z0-9][a-z0-9_-]*", name):
            raise SystemExit(f"имя задачи «{name}»: только строчные латинские буквы, цифры, - и _")
        jobs.append({"name": name, "cmd": cmd})
    names = [j["name"] for j in jobs]
    if len(set(names)) != len(names):
        raise SystemExit("имена задач повторяются")
    return jobs, after


def plan(path):
    jobs, _ = parse(path)
    if not jobs:
        raise SystemExit("в jobs.txt нет задач")
    print("jobs=" + json.dumps(jobs, ensure_ascii=False))


def after(path):
    _, cmds = parse(path)
    for cmd in cmds:
        print("after:", cmd, flush=True)
        subprocess.run(["bash", "-euo", "pipefail", "-c", cmd], cwd=ROOT, check=True)


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def collect(out):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    changed, deleted = [], []
    for line in git("status", "--porcelain", "-z", "--untracked-files=all", "--", *TRACKED[:-1]).split("\0"):
        if not line:
            continue
        code, path = line[:2], line[3:]
        (deleted if "D" in code else changed).append(path)
    # bake-out/ в .gitignore — git status его не видит, берём папку целиком.
    changed += sorted(str(f.relative_to(ROOT)) for f in (ROOT / TRACKED[-1]).rglob("*") if f.is_file())
    with tarfile.open(out / "files.tar", "w") as tar:
        for p in changed:
            tar.add(ROOT / p, arcname=p)
    (out / "deleted.txt").write_text("".join(p + "\n" for p in deleted), encoding="utf-8")
    print(f"изменено {len(changed)}, удалено {len(deleted)}")


def apply(root):
    total = 0
    for d in sorted(Path(root).iterdir()):
        tar_path = d / "files.tar"
        if not tar_path.exists():
            continue
        for p in (d / "deleted.txt").read_text(encoding="utf-8").splitlines():
            if p and (ROOT / p).exists():
                (ROOT / p).unlink()
        with tarfile.open(tar_path) as tar:
            names = tar.getnames()
            bad = [n for n in names if n.startswith("/") or ".." in Path(n).parts or Path(n).parts[0] not in TRACKED]
            if bad:
                raise SystemExit(f"{d.name}: чужие пути в архиве: {bad[:3]}")
            tar.extractall(ROOT, filter="data")
        total += len(names)
        print(f"{d.name}: файлов {len(names)}")
    print("всего", total)


if __name__ == "__main__":
    cmd, arg = sys.argv[1], sys.argv[2]
    {"plan": plan, "collect": collect, "apply": apply, "after": after}[cmd](arg)
