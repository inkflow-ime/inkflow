"""Replay synthetic text in a private Linux Fcitx5 session. No desktop fallback."""
import argparse
from collections import defaultdict
import json
import math
import os
from pathlib import Path
import random
import subprocess
import sys
from tempfile import TemporaryDirectory
import time

HERE = Path(__file__).resolve().parent
METHODS = ("inkflow", "pinyin", "rime", "qingjian", "msime", "windinput", "nova")
SEED = 20261231


def sandbox(im, assets, path, delay, reverse, idle, bundle=None):
    # Only named build artifacts and unpacked public resources enter the namespace.
    args = ["bwrap", "--die-with-parent", "--new-session", "--unshare-all", "--clearenv",
            "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--dir", "/run",
            "--dir", "/work", "--perms", "0700", "--dir", "/work/run", "--chdir", "/work",
            "--symlink", "usr/lib", "/lib", "--symlink", "usr/bin", "/bin",
            "--symlink", "usr/lib64", "/lib64"]

    def mount(src, dst):
        args.extend(["--ro-bind", str(src), str(dst)])

    for item in ("dbus-1", "passwd", "group", "fonts", "ld.so.cache", "machine-id", "localtime"):
        mount("/etc/" + item, "/etc/" + item)
    if im in ("inkflow", "pinyin", "nova"):
        mount("/usr", "/usr")
    else:
        args.extend(["--overlay-src", "/usr", "--overlay-src", str(assets / im / "usr"),
                     "--ro-overlay", "/usr"])
    share = Path("/work/.local/share")
    if im == "inkflow":
        build = (bundle or HERE.parent) / "build/linux"
        if bundle:
            # Explicit isolated CLI publication, never the desktop profile.
            version = f"{sys.version_info.major}.{sys.version_info.minor}"
            mount((bundle / "site").resolve(), f"/usr/local/lib/python{version}/dist-packages")
            # Ubuntu's BLAS and LAPACK links cross /etc/alternatives. Only
            # expose the two library targets needed by the packaged CPU worker.
            for lib in ("libblas.so.3", "liblapack.so.3"):
                link = Path("/usr/lib/x86_64-linux-gnu") / lib
                if link.exists() and link.is_symlink() and link.readlink().parent == Path("/etc/alternatives"):
                    mount(link.resolve(), link.readlink())
            for name in ("runtime.conf", "objects"):
                mount(build / "studio" / name, share / "inkflow-studio" / name)
        for item in ("lib/libinkflow.so", "lib/libinkflow_core.so", "resources/lexicon", "app/shortcuts.conf"):
            mount(build / item, share / "inkflow" / item)
    if im == "nova":
        mount(assets / "nova", "/nova")
        mount(assets / "arch/usr/lib", "/arch")
        mount(assets / "nova/.build/nova-data", share / "fcitx5/nova-data")
    for name, value in dict(PATH="/usr/bin:/bin", LANG="C.UTF-8", HOME="/work",
                            XDG_RUNTIME_DIR="/work/run").items():
        args.extend(["--setenv", name, value])
    for file in ("core.py", "run.py"):
        mount(HERE / file, "/evals/" + file)
    spec = "source/bindings/spec/protocol.json"
    mount(HERE.parent / spec, "/" + spec)
    mount(__file__, "/evals/replay.py")
    mount(path, "/cases.tsv")
    args.extend(["dbus-run-session", "--", "python3", "-B", "/evals/replay.py", im,
                 str(delay), str(int(reverse)), str(idle)])
    return subprocess.run(args, stdout=subprocess.PIPE, check=True, timeout=3600).stdout


def launch(im):
    def write(path, text):
        dest = Path(path)
        dest.parent.mkdir(exist_ok=True, parents=True)
        dest.write_text(text)

    write(".config/fcitx5/profile",
          f"[Groups/0]\nName=Default\nDefault Layout=us\nDefaultIM={im}\n"
          f"[Groups/0/Items/0]\nName=keyboard-us\n[Groups/0/Items/1]\nName={im}\n"
          "[GroupOrder]\n0=Default\n")
    fcitx = Path(".local/share/fcitx5")
    prefix = []
    services = []
    if im == "inkflow":
        write(fcitx / "addon/inkflow.conf",
              "[Addon]\nName=InkFlow\nCategory=InputMethod\nVersion=0.18.0\n"
              "Library=/work/.local/share/inkflow/lib/libinkflow\nType=SharedLibrary\n"
              "OnDemand=True\n[Addon/Dependencies]\n0=core:5.1.19\n1=dbus\n")
        write(fcitx / "inputmethod/inkflow.conf",
              "[InputMethod]\nName=InkFlow\nLangCode=zh_CN\nAddon=inkflow\n")
    elif im == "rime":
        import shutil
        shutil.copytree("/usr/share/rime-data/lua", fcitx / "rime/lua")
    elif im == "nova":
        template = Path("/nova/data/nova-addon.conf.in").read_text()
        write(fcitx / "addon/nova.conf", template.replace("@LIBRARY@", "/nova/.build/stage/lib/libnova"))
        write(fcitx / "inputmethod/nova.conf", Path("/nova/data/nova.conf").read_text())
        prefix = ["/arch/ld-linux-x86-64.so.2", "--library-path", "/arch"]
    elif im == "qingjian":
        services.append(["qingjian-linux-server"])
    elif im == "windinput":
        write(".config/WindInput/config.toml", '[schema]\nactive="pinyin"\navailable=["pinyin"]\n')
        services.append(["/usr/lib/windinput/wind_input"])
    elif im == "msime":
        subprocess.run(["msime-linux-prepare", "--no-cloud-candidates", "--installed",
                        "/work/.config/msime-client"], check=True, stdout=subprocess.DEVNULL, timeout=45)
    services.append(prefix + ["/usr/bin/fcitx5", "-D", "-k", "--disable=all",
                              "--enable=keyboard,dbus,dbusfrontend,punctuation," + im])
    return [subprocess.Popen(cmd, stdout=subprocess.DEVNULL) for cmd in services]


def pss(children):
    # Include model workers launched by the IM, but not the session bus,
    # portal services or replay client. Children can be spawned by any thread.
    roots = {child.pid for child in children}
    parents = {}
    for proc in Path("/proc").glob("[0-9]*"):
        try:
            stat = (proc / "stat").read_text().rsplit(")", 1)[1].split()
            parents[int(proc.name)] = int(stat[1])
        except (FileNotFoundError, ProcessLookupError):
            continue
    pids = roots.copy()
    while extra := {pid for pid, parent in parents.items() if parent in pids} - pids:
        pids.update(extra)
    total = 0
    names = []
    for pid in sorted(pids):
        proc = Path("/proc") / str(pid)
        try:
            name = (proc / "comm").read_text().strip()
            mem = (proc / "smaps_rollup").read_text().splitlines()
        except (FileNotFoundError, ProcessLookupError):
            if pid in roots:
                raise RuntimeError("Input service stopped")
            continue
        total += int(next(line.split()[1] for line in mem if line.startswith("Pss:")))
        names.append(name)
    if any(child.poll() is not None for child in children):
        raise RuntimeError("Input service stopped")
    return round(total / 1024, 1), sorted(names)


def connect(im):
    import dbus
    from dbus.mainloop.glib import DBusGMainLoop

    DBusGMainLoop(set_as_default=True)
    bus = dbus.SessionBus()
    name = "org.fcitx.Fcitx5"
    for _ in range(200):
        if bus.name_has_owner(name):
            break
        time.sleep(.03)

    def obj(path, iface):
        return dbus.Interface(bus.get_object(name, path), "org.fcitx.Fcitx." + iface)

    ctrl = obj("/controller", "Controller1")
    factory = obj("/org/freedesktop/portal/inputmethod", "InputMethod1")
    path, _ = factory.CreateInputContext([("program", "eval")])
    ic = obj(path, "InputContext1")
    ic.SetCapability((1 << 39) | 2 | 16)  # ClientSideInputPanel, Preedit, FormattedPreedit
    ic.FocusIn()
    ctrl.SetCurrentIM(im)
    # WindInput builds the pinyin cache on first launch, even with an empty profile.
    time.sleep(10 if im == "windinput" else 3)
    if ctrl.CurrentInputMethod() != im:
        raise RuntimeError("Wrong input method")
    return ic


def replay(im, delay, reverse, idle):
    from run import edits
    import csv
    from gi.repository import GLib

    with open("/cases.tsv", encoding="utf8") as f:
        cases = list(csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE))
    random.Random(SEED).shuffle(cases)
    if reverse:
        cases.reverse()
    children = launch(im)
    ic = connect(im)
    context = GLib.MainContext.default()
    page, commits = [], []
    codes = {ord(ch): start+i for start, letters in
             [(24, "qwertyuiop"), (38, "asdfghjkl"), (52, "zxcvbnm"), (48, "'"), (65, " ")]
             for i, ch in enumerate(letters)}

    def panel(*args):
        page[:] = [str(word) for _, word in args[4]][:5]

    ic.connect_to_signal("UpdateClientSideUI", panel)
    ic.connect_to_signal("CommitString", lambda s: commits.append(str(s)))

    def drain():
        while context.pending():
            context.iteration(False)

    def press(k):
        start = time.perf_counter_ns()
        events, handled = ic.ProcessKeyEventBatch(k, codes[k], 0, False, 0)
        elapsed = time.perf_counter_ns() - start
        released, _ = ic.ProcessKeyEventBatch(k, codes[k], 0, True, 0)
        for typ, value in [*events, *released]:
            if typ == 0:
                commits.append(str(value))
        drain()
        return bool(handled), elapsed

    def reset():
        ic.Reset()
        drain()
        page.clear()
        commits.clear()

    _, first = press(ord("n"))
    for key in b"ihao":
        press(key)
    press(32)
    if "".join(commits) != "你好":
        raise RuntimeError("Canary did not commit the expected Chinese text")
    reset()
    before, warm_names = pss(children)
    active = []
    rows, keys, spaces = [], [], []
    for case in cases:
        reset()
        handled = True
        for key in case["pinyin"].replace(" ", "").encode():
            ok, elapsed = press(key)
            keys.append(elapsed)
            handled &= ok
        if delay:
            time.sleep(delay / 1000)
        drain()
        prefix = "".join(commits)
        # These two bridges append a glossary or reading after a space.
        words = [prefix + (s.partition(" ")[0] if im in ("qingjian", "rime") else s) for s in page]
        ok, elapsed = press(32)
        spaces.append(elapsed)
        result = "".join(commits) if handled and ok else ""
        target = case["sentence"].split("|")[0]
        rank = words.index(target) + 1 if target in words else 0
        rows.append([case["id"], result == target, rank, bool(words), bool(result),
                     bool(words and words[0] != result), bool(prefix), handled and ok,
                     edits(result, target), len(target)])
        if len(rows) % 100 == 0 or len(rows) == len(cases):
            value, names = pss(children)
            active.append([len(rows), value, names])
            print(im, len(rows), value, names, file=sys.stderr, flush=True)
    memory = [before, active[-1][1]]
    idle_names = []
    if idle:
        reset()
        time.sleep(idle)
        value, idle_names = pss(children)
        memory.append(value)

    def quantiles(values):
        values.sort()
        return [round(values[math.ceil(len(values) * p / 100) - 1] / 1e6, 3) for p in (50, 95, 99)]

    print(json.dumps(dict(rows=rows, key_ms=quantiles(keys), space_ms=quantiles(spaces),
                          keys=len(keys), first_ms=round(first/1e6, 3), pss_mib=memory,
                          active_pss=active, warm_processes=warm_names, idle_processes=idle_names)))


def paired(base, other):
    """Resample paired successes via discordant count and conditional wins."""
    if not base or base.keys() != other.keys():
        raise ValueError("Unpaired samples")
    win = sum(hit and not other[k] for k, hit in base.items())
    loss = sum(hit and not base[k] for k, hit in other.items())
    n, changed = len(base), win + loss
    rng = random.Random(SEED)
    deltas = []
    for _ in range(10000):
        k = rng.binomialvariate(n, changed / n)
        w = rng.binomialvariate(k, win / changed) if k else 0
        deltas.append(100 * (2 * w - k) / n)
    deltas.sort()
    return win, loss, round(deltas[249], 2), round(deltas[9749], 2)


def report(paths):
    runs = [json.loads(path.read_text()) for path in paths]
    if len({(d["sha256"], d["delay"], d["reverse"], d["idle"], d["keys"]) for d in runs}) != 1:
        raise ValueError("Different corpus, wait time, idle window, key count or input order")
    identities = {(d["method"], d.get("core_sha256"), d.get("runtime_sha256")) for d in runs}
    if len(identities) != len(runs):
        raise ValueError("Duplicate method and configuration")
    base = next((d for d in runs if d["method"] == "inkflow"), None)
    if not base:
        raise ValueError("Include the InkFlow result for paired comparison")
    # Retain distinct InkFlow configurations in one paired comparison.
    if sum(d["method"] == "inkflow" for d in runs) > 1:
        for path, data in zip(paths, runs):
            if data["method"] == "inkflow":
                data["method"] = f"inkflow/{path.stem}"
    if len({d["method"] for d in runs}) != len(runs):
        raise ValueError("Use distinct filenames for InkFlow configurations")
    hits = {r[0]: r[1] for r in base["rows"]}
    if any([r[0] for r in d["rows"]] != list(hits) for d in runs):
        raise ValueError("Different sample IDs or order")
    print("输入法\t样本\t空格命中\t首项\t前五\t可读页\t提交CER%\t未处理\t仅InkFlow\t仅对方\t差值下界\t差值上界")
    for data in runs:
        rows = data["rows"]
        scores = {r[0]: r[1] for r in rows}
        pages = sum(r[3] for r in rows)
        print(data["method"], len(rows), sum(scores.values()),
              sum(r[2] == 1 for r in rows) if pages else "-",
              sum(bool(r[2]) for r in rows) if pages else "-", pages,
              round(100 * sum(r[8] for r in rows) / sum(r[9] for r in rows), 2),
              sum(not r[7] for r in rows), *paired(hits, scores), sep="\t")
    from statistics import median
    print("\n输入法\t编码键数\tP50/ms\tP95/ms\tP99/ms\t空格P95/ms\t活跃PSS中位/MiB\tPSS/MiB（暖机、结束、可选闲置）")
    for data in runs:
        active = [sample[1] for sample in data.get("active_pss", [])]
        print(data["method"], data["keys"], *data["key_ms"], data["space_ms"][1],
              round(median(active), 1) if active else "-", *data["pss_mib"], sep="\t")


def main():
    from run import samples, digest
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("method", nargs="?", choices=METHODS)
    parser.add_argument("--report", nargs="+", type=Path)
    parser.add_argument("--assets", type=Path)
    parser.add_argument("--bundle", type=Path, help="isolated InkFlow build with studio and site")
    parser.add_argument("--cases", type=Path, default=HERE / "cases.tsv")
    parser.add_argument("--delay", type=int, default=50, choices=range(1001), metavar="MS")
    parser.add_argument("--reverse", action="store_true")
    parser.add_argument("--idle", type=int, default=0, choices=range(301), metavar="SECONDS")
    parser.add_argument("--per-domain", type=int, metavar="N")
    opts = parser.parse_args()
    if opts.report:
        return report(opts.report)
    if not opts.method or not opts.assets:
        parser.error("Specify a method and --assets")
    identity = {}
    if opts.bundle:
        if opts.method != "inkflow":
            parser.error("--bundle requires inkflow")
        build = opts.bundle / "build/linux"
        runtime = build / "studio/runtime.conf"
        config = dict(line.split("=", 1) for line in runtime.read_text().splitlines() if "=" in line)
        key = json.loads(config["input"])["sha256"]
        if (len(key) != 64 or any(c not in "0123456789abcdef" for c in key)
                or digest(build / "studio/objects" / key) != key):
            parser.error("Invalid bundle input object")
        identity = dict(input_sha256=key, runtime_sha256=digest(runtime),
                        core_sha256=digest(build / "lib/libinkflow_core.so"))
    cases = samples(opts.cases, opts.cases.name == "nova-eval.tsv")
    if opts.per_domain is not None:
        groups = defaultdict(list)
        for case in cases:
            groups[case[1]].append(case)
        rng = random.Random(SEED)
        if not 0 < opts.per_domain <= min(map(len, groups.values())):
            parser.error("Sample exceeds domain size")
        cases = [c for name in sorted(groups) for c in rng.sample(groups[name], opts.per_domain)]
    # Do not pass source context, metadata or alternative answers into the sandbox.
    with TemporaryDirectory() as temp:
        path = Path(temp) / "cases.tsv"
        with path.open("w") as f:
            print("id\tpinyin\tsentence", file=f)
            for uid, _, code, answers in cases:
                print(uid, code.decode(), answers[0], sep="\t", file=f)
        raw = sandbox(opts.method, opts.assets.resolve(), path, opts.delay, opts.reverse, opts.idle,
                      opts.bundle.resolve() if opts.bundle else None)
    data = json.loads(raw)
    data.update(identity)
    rows = data["rows"]
    if sorted(r[0] for r in rows) != sorted(c[0] for c in cases) or not any(r[4] for r in rows):
        raise RuntimeError("Incomplete or empty replay")
    data.update(method=opts.method, sha256=digest(opts.cases), delay=opts.delay, reverse=opts.reverse,
                idle=opts.idle, per_domain=opts.per_domain)
    print(json.dumps(data, ensure_ascii=False))


if __name__ == "__main__":
    if __file__ == "/evals/replay.py" and os.environ.get("HOME") == "/work" and Path.cwd() == Path("/work"):
        replay(sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4]))
    else:
        main()
