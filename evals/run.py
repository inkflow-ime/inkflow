"""Evaluate the built InkFlow core with no personal data or AI plugins."""
import argparse
import csv
import hashlib
import json
import math
import platform
import sys
from collections import Counter, defaultdict
from concurrent.futures import ProcessPoolExecutor
from datetime import datetime, timezone, timedelta
from pathlib import Path

sys.dont_write_bytecode = True
from core import CONFIG, CORE, KEY, RESOURCES, InputError, isolated

HERE = Path(__file__).resolve().parent
NOVA_SHA = "29a7859b5b6ac4c95cb4eca065a87d9398499b90696a297fba11c72e0f61566b"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def samples(path, public):
    if public and digest(path) != NOVA_SHA:
        raise ValueError("nova-eval.tsv does not match the pinned release")
    cases = []
    ids = set()
    with path.open(encoding="utf-8", newline="") as stream:
        for row in csv.DictReader(stream, delimiter="\t", quoting=csv.QUOTE_NONE):
            uid = row["id"]
            code = row["pinyin"].replace(" ", "")
            answers = row["sentence"].split("|")
            if (not uid or uid in ids or not code or not row["domain"] or
                    not all("a" <= ch <= "z" or ch == "'" for ch in code) or not all(answers)):
                raise ValueError(f"Invalid case at line {len(cases)+2}")
            cases.append((uid, row["domain"], code.encode(), answers))
            ids.add(uid)
    if not cases:
        raise ValueError("Empty corpus")
    return cases


def edits(a, b):
    line = list(range(len(b)+1))
    for i, x in enumerate(a, 1):
        prev, line = line, [i]
        for j, y in enumerate(b, 1):
            line.append(min(line[-1]+1, prev[j]+1, prev[j-1]+(x != y)))
    return line[-1]


def normalized(s):
    # Same equivalences as nova-eval; strict metrics always stay separate.
    return "".join(s.split()).replace("其它", "其他").translate(str.maketrans("她它地得", "他他的的"))


def replay(session, code, times=None, spaces=None):
    session.clear()
    frame = session.frame
    prefix = ""
    for k in code:
        elapsed = session.key(k)
        if times is not None:
            times.append(elapsed)
        if not frame.handled:
            raise InputError("unhandled")
        prefix += frame.commit.decode()
    words = [prefix + w for w in frame.candidates()]
    if not words:
        raise InputError("no_candidates")
    elapsed = session.key(32)
    if spaces is not None:
        spaces.append(elapsed)
    commit = prefix + frame.commit.decode()
    complete = bool(frame.handled and frame.commit and not frame.composing)
    return words, commit, complete, bool(prefix)


def evaluate(batch):
    results = []
    with isolated() as session:
        for uid, group, code, answers in batch:
            target = answers[0]
            row = dict(id=uid, domain=group, length=len(target), keys=len(code))
            try:
                words, commit, complete, early = replay(session, code)
                row.update(early=early, incomplete=not complete,
                           different=complete and commit != words[0])
            except InputError as error:
                row["error"] = str(error)
                words, commit, complete = [], "", False
            first = words[0] if words else ""
            rank = next((i for i, word in enumerate(words, 1) if word in answers), 0)
            row.update(rank=rank, exact=first == target, edits=edits(first, target),
                       space=complete and commit in answers,
                       normalized=normalized(first) == normalized(target),
                       norm_edits=edits(normalized(first), normalized(target)))
            results.append(row)
    return results


def summary(rows):
    counts = Counter()
    for r in rows:
        counts.update({k: int(r.get(k, 0)) for k in
                       ("length", "keys", "exact", "edits", "space", "normalized",
                        "norm_edits", "incomplete", "early", "different")})
        counts["top1"] += r["rank"] == 1
        counts["top3"] += 0 < r["rank"] <= 3
        counts["page"] += r["rank"] > 0
        counts["rank_sum"] += r["rank"]
    return dict(n=len(rows), **counts,
                errors=dict(Counter(r["error"] for r in rows if "error" in r)))


def score(cases, jobs):
    if jobs == 1:
        return evaluate(cases)
    batches = [cases[i::jobs] for i in range(jobs)]
    with ProcessPoolExecutor(max_workers=jobs) as pool:
        return [r for part in pool.map(evaluate, batches) for r in part]


def grouped(rows, key):
    groups = defaultdict(list)
    for row in rows:
        groups[key(row)].append(row)
    return {k: summary(groups[k]) for k in sorted(groups)}


def corpus(cases, jobs):
    rows = score(cases, jobs)
    if len(rows) != len(cases) or len({r["id"] for r in rows}) != len(cases):
        raise RuntimeError("Incomplete replay")
    return {"total": summary(rows), "domains": grouped(rows, lambda r: r["domain"]),
            "lengths": grouped(rows, lambda r: "01-10" if r["length"] <= 10 else
                               "11-20" if r["length"] <= 20 else "21+"),
            "miss_ids": sorted(r["id"] for r in rows if not r["exact"]),
            "error_ids": {r["id"]: r["error"] for r in rows if "error" in r}}


def operations():
    """Exercise user actions, including rejection of an old page token."""
    result = {}
    with isolated() as s:
        f = s.frame

        def type_code(code):
            s.clear()
            for key in code:
                s.key(key)
                if not f.handled or f.commit:
                    raise InputError("unexpected_input")
            if not f.count:
                raise InputError("no_candidates")
            return f.candidates()

        def check(name, action):
            try:
                result[name] = "通过" if action() else "不符合预期"
            except InputError as exc:
                result[name] = str(exc)

        def select(key, row, index):
            words = type_code(b"ni")
            if len(words) <= index:
                return False
            s.key(key, f.token if key == KEY["PICK"] else 0, row)
            return bool(f.handled and not f.composing and f.commit.decode() == words[index])

        def page():
            first = type_code(b"shi")
            s.key(KEY["NEXT"])
            changed = f.offset > 0 and f.candidates() != first and not f.commit
            s.key(KEY["PREV"])
            return changed and not f.offset and f.candidates() == first and not f.commit

        def stale():
            type_code(b"ni")
            token = f.token
            s.key(ord("h"))
            try:
                s.key(KEY["PICK"], token, 0)
            except InputError as exc:
                return str(exc) == "rc_5"
            return False

        def edit(action, raw, commit=b""):
            type_code(b"nihao")
            s.key(KEY[action])
            return bool(f.handled and f.raw == raw and f.commit == commit and
                        bool(f.composing) == bool(raw))

        check("空格选择首项", lambda: select(32, 0, 0))
        check("数字键选择首项", lambda: select(49, 0, 0))
        check("数字键选择第二项", lambda: select(50, 0, 1))
        check("候选 ID 选择第二项", lambda: select(KEY["PICK"], 1, 1))
        check("翻页再返回", page)
        check("退格保留前缀", lambda: edit("BACK", b"niha"))
        check("Esc 取消", lambda: edit("ESC", b""))
        check("提交原码", lambda: edit("COMMIT_RAW", b"", b"nihao"))
        check("拒绝过期选择", stale)
    return result


def latency(cases, idle):
    from time import sleep

    def pss():
        for line in Path("/proc/self/smaps_rollup").read_text().splitlines():
            if line.startswith("Pss:"):
                return round(int(line.split()[1]) / 1024, 1)
        raise RuntimeError("No PSS metric")

    times, spaces, errors = [], [], Counter()
    with isolated() as s:
        cold = s.key(ord("n"))
        if not s.frame.count:
            raise RuntimeError("Warmup did not produce candidates")
        memory = [pss()] if idle else []
        for _, _, code, _ in cases:
            try:
                replay(s, code, times, spaces)
            except InputError as exc:
                errors[str(exc)] += 1
        if idle:
            memory.append(pss())
            s.clear()
            sleep(min(idle, 30))
            if idle >= 30:
                s.idle()
                sleep(idle - 30)
            memory.append(pss())
    if not times or not spaces:
        raise RuntimeError("No successful keys for latency measurement")
    times.sort()
    spaces.sort()
    stats = {f"p{q}": round(times[math.ceil(len(times)*q/100)-1]/1e6, 3)
             for q in (50, 95, 99)}
    return dict(first_ms=round(cold/1e6, 3), n=len(times), pss_mib=memory, idle=idle,
                space_p95=round(spaces[math.ceil(len(spaces)*.95)-1]/1e6, 3), **stats, errors=dict(errors))


def metadata(jobs):
    folder = RESOURCES / "lexicon"
    catalog = json.loads((folder / "manifest.json").read_bytes())
    if digest(folder / "layouts.json") != catalog["layouts"] or any(
        digest(folder / f"{k}.lex") != catalog["resources"][k]["sha256"]
        for k in ("phonetic", "radical", "terms", "traditional", "english", "emoji")
    ):
        raise RuntimeError("Dictionary digest mismatch")
    cpu = next((line.split(":", 1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                if line.startswith("model name")), platform.machine())
    return dict(date=datetime.now(timezone(timedelta(hours=8))).isoformat(timespec="seconds"),
                kernel=platform.release(), cpu=cpu, jobs=jobs, config=CONFIG,
                core=digest(CORE), engine=catalog["resources"]["phonetic"]["sha256"], layouts=catalog["layouts"],
                resources=digest(folder / "manifest.json"),
                cases=digest(HERE / "cases.tsv"))


def report(data):
    m, t = data["environment"], data["latency"]
    print("# InkFlow 全拼基准\n")
    print(f"{m['date']} · Linux {m['kernel']} · {m['cpu']}\n")
    print("InkFlow 全拼，简体，首屏 5 项，逐键连写，不使用前文、学习、个人词库或插件。")
    print("表内命中率接受自建集列出的备选答案，公开集逐字匹配。字符错误率按第一标准答案计算。失败计入分母。\n")
    for key, title in [("local", "自建场景"), ("public", "公开整句")]:
        if key not in data:
            continue
        part = data[key]
        r = part["total"]
        print(f"## {title}（{r['n']} 条）\n")
        print(f"严格首选 {r['exact']}/{r['n']}（{r['exact']/r['n']:.2%}），"
              f"字符错误率 {r['edits']/r['length']:.2%}。")
        if key == "public":
            print(f"归一化首选 {r['normalized']}/{r['n']}（{r['normalized']/r['n']:.2%}），"
                  f"归一化字符错误率 {r['norm_edits']/r['length']:.2%}。")
        if r["page"]:
            print(f"首屏命中时平均排名 {r['rank_sum']/r['page']:.2f}。")
        print(f"调用失败或无候选 {sum(r['errors'].values())} 条，"
              f"提前提交 {r['early']} 条，空格未完整提交 {r['incomplete']} 条，"
              f"完整提交与首项不同 {r['different']} 条。\n")
        if r["errors"]:
            print("、".join(f"`{k}` {v} 条" for k, v in r["errors"].items()) + "\n")
        print("| 分组 | 例数 | 首选 | 前三 | 首屏 | 空格一次提交正确 | 字符错误率 | 失败数 |")
        print("|---|---:|---:|---:|---:|---:|---:|---:|")
        groups = [("总体", r), *part["domains"].items(),
                  *((k + " 字", v) for k, v in part["lengths"].items())]
        for name, row in groups:
            n = row["n"]
            print(f"| {name} | {n} | {row['top1']/n:.2%} | {row['top3']/n:.2%} | "
                  f"{row['page']/n:.2%} | {row['space']/n:.2%} | "
                  f"{row['edits']/row['length']:.2%} | {sum(row['errors'].values())} |")
        print()
    print("## 核心操作与延迟\n")
    for name, status in data["actions"].items():
        print(f"- {name}　{status}")
    print(f"\n单进程首键 {t['first_ms']} ms。后续 {t['n']} 个成功的编码键，"
          f"P50 {t['p50']} ms，P95 {t['p95']} ms，P99 {t['p99']} ms。"
          f"有 {sum(t['errors'].values())} 条未完成回放。")
    print("\n只测核心调用，未测候选绘制和真实应用投递。\n")
    print("## 复现信息\n")
    print(f"- 公开集进程数　{m['jobs']}" if "public" in data else "- 仅自建集，单进程")
    for key, label in [("core", "核心 SHA-256"), ("engine", "词典 SHA-256"),
                       ("resources", "词典资源版本"), ("cases", "自建集 SHA-256")]:
        print(f"- {label}　`{m[key]}`")
    if "public" in data:
        print(f"- 公开集 SHA-256　`{NOVA_SHA}`")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--nova", type=Path, help="Pinned public nova-eval.tsv (data only)")
    parser.add_argument("--jobs", type=int, default=1, choices=range(1, 9),
                        help="Independent public corpus workers")
    parser.add_argument("--idle", type=int, default=0, help="Sample process PSS after idle seconds")
    parser.add_argument("--json", action="store_true", help="Emit metrics and IDs instead of Markdown")
    args = parser.parse_args()
    local = samples(HERE / "cases.tsv", False)
    data = {"environment": metadata(args.jobs)}
    if args.nova:
        data["public"] = corpus(samples(args.nova, True), args.jobs)
    data["local"] = corpus(local, 1)
    data["actions"] = operations()
    data["latency"] = latency(local, args.idle)
    if args.json:
        print(json.dumps(data, ensure_ascii=False, indent=2))
    else:
        report(data)
    empty = any(not data[k]["total"]["page"] for k in ("local", "public") if k in data)
    if empty or any(value != "通过" for value in data["actions"].values()):
        sys.exit(1)


if __name__ == "__main__":
    main()
