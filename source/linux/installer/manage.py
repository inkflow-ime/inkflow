#!/usr/bin/python3
import tomllib
import os, re, sys, shutil, subprocess, platform, time, tempfile, fcntl
from pathlib import Path
from gi.repository import Gio
from contextlib import contextmanager, nullcontext
from shlex import quote
from xml.sax.saxutils import escape

os.umask(0o077)
root = Path(__file__).resolve().parents[1]
data = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
profile = config / "fcitx5/profile"
uuid = "inkflow@local.prototype"
ext = data / "gnome-shell/extensions" / uuid
kwin = data / "kwin/scripts/inkflow-focus"
base = data / "inkflow"
addon = data / "fcitx5/addon/inkflow.conf"
im = data / "fcitx5/inputmethod/inkflow.conf"

import argparse
import hashlib
import json
import runpy

parser = argparse.ArgumentParser()
parser.add_argument("operation", choices=["install", "uninstall"])
parser.add_argument("--ibus", action="store_true")
parser.add_argument("--auto", action="store_true")
parser.add_argument("--yes", action="store_true")
parser.add_argument("--policy", choices=["off", "notify", "download", "auto"])
args = parser.parse_args()
install = args.operation == "install"
component = base / "ibus/inkflow.xml"
environment = config / "environment.d/90-inkflow-ibus.conf"
studio = data / "inkflow-studio"
state = data / "inkflow-updates"
tx = data / ".inkflow-transaction"
link = Path.home() / ".local/bin/inkflow"
ident = "inkflow-ime"
marker = "# " + ident + "\n"
# This helper does not open the user's store or require installation.
try:
    language = subprocess.check_output(
        [root / "lib/inkflow-cli", "--language"], text=True, stderr=subprocess.DEVNULL
    ).strip()
except (OSError, subprocess.CalledProcessError):
    language = "en"


def tr(cn, tw, en):
    return cn if language == "zh-CN" else tw if language == "zh-TW" else en


def require(c, reason):
    if not c:
        if reason == "cancelled" and sys.stdin.isatty():
            print(reason, file=sys.stderr)
            raise SystemExit(76)
        raise SystemExit(reason)


def atomic(path, b):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        f.write(b if isinstance(b, bytes) else b.encode())
        f.flush()
        os.fsync(f.fileno())
    os.replace(f.name, path)


def profile_text(src):
    groups = list(re.finditer(r"(?m)^\[Groups/(\d+)\]\s*$", src))
    require(
        groups,
        tr(
            "没有找到 Fcitx5 的分组。请先完成 Fcitx5 拼音配置。",
            "沒有找到 Fcitx5 的分組。請先完成 Fcitx5 拼音配置。",
            "No Fcitx5 group found. Configure Pinyin in Fcitx5 first.",
        ),
    )
    sections = re.split(r"(?m)(?=^\[)", src)
    removed = set()
    out = []
    counters = {}
    for sec in sections:
        m = re.match(r"\[Groups/(\d+)/Items/(\d+)\]", sec)
        if m and re.search(r'(?m)^Name="?inkflow"?\s*$', sec):
            removed.add(m[1])
            continue
        if m and m[1] in removed:
            sec = sec.replace(m[0], f"[Groups/{m[1]}/Items/{counters.get(m[1], 0)}]", 1)
        if m:
            counters[m[1]] = counters.get(m[1], 0) + 1
        out.append(sec)
    if install:
        if removed:
            return src
        for m in groups:
            num = m[1]
            out.insert(
                -1 if out[-1].startswith("[GroupOrder]") else len(out),
                f"\n[Groups/{num}/Items/{counters.get(num, 0)}]\nName=inkflow\nLayout=\n\n",
            )
    else:
        for i, sec in enumerate(out):
            m = re.match(r"\[Groups/(\d+)\]", sec)
            if not m:
                continue
            names = [
                n[1].strip('"')
                for x in out
                if x.startswith("[Groups/" + m[1] + "/Items/")
                if (n := re.search(r"(?m)^Name=(.+)$", x))
            ]
            fallback = (
                "pinyin"
                if "pinyin" in names
                else next(
                    (n for n in names if not n.startswith("keyboard-")),
                    names[0] if names else "",
                )
            )
            out[i] = re.sub(
                r'(?m)^DefaultIM="?inkflow"?$', lambda _: "DefaultIM=" + fallback, sec
            )
    return "".join(out)


def alive():
    return (
        subprocess.call(
            ["fcitx5-remote", "--check"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        == 0
    )


@contextmanager
def stopped():
    running = alive()
    if running:
        print(
            tr(
                "正在临时重启当前用户的 Fcitx5…",
                "正在臨時重啟當前使用者的 Fcitx5…",
                "Restarting Fcitx5 for this user…",
            ),
            flush=True,
        )
        subprocess.run(["fcitx5-remote", "-e"], check=True)
        for i in range(60):
            if not alive():
                break
            time.sleep(0.08)
        time.sleep(0.35)
        require(
            not alive(),
            tr(
                "Fcitx5 仍在运行。请从托盘退出后重试。",
                "Fcitx5 仍在執行。請從托盤退出後重試。",
                "Fcitx5 is still running. Quit it from the tray and try again.",
            ),
        )
    try:
        yield
    finally:
        if running:
            subprocess.Popen(
                ["fcitx5", "-d"],
                cwd="/",
                start_new_session=True,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            for i in range(50):
                if alive():
                    break
                time.sleep(0.1)
            if not alive():
                print(
                    tr(
                        "Fcitx5 未自动启动。请重新登录。",
                        "Fcitx5 未自動啟動。請重新登入。",
                        "Fcitx5 did not restart. Sign out and sign in again.",
                    )
                )


def ibus_environment():
    # IBus does not search XDG_DATA_HOME automatically. Keep existing paths.
    return (
        marker
        + 'IBUS_COMPONENT_PATH="${IBUS_COMPONENT_PATH:-/usr/share/ibus/component}:'
        + str(component.parent)
        + '"\n'
    )


def stage_ibus(dest):
    # Command lines are parsed by GLib after XML decoding.
    atomic(
        dest / "ibus/inkflow.xml",
        f"""<?xml version="1.0" encoding="utf-8"?>
<component>
  <name>org.freedesktop.IBus.InkFlow</name>
  <description>InkFlow Pinyin</description>
  <exec>{escape(quote(str(base / "lib/inkflow-ibus")))}</exec>
  <version>{release}</version>
  <license>MPL-2.0</license>
  <author>InkFlow</author>
  <homepage>https://github.com/inkflow-ime/inkflow</homepage>
  <textdomain>inkflow</textdomain>
  <engines>
    <engine>
      <name>inkflow</name>
      <longname>InkFlow</longname>
      <language>zh_CN</language>
      <layout>us</layout>
      <rank>80</rank>
      <symbol>墨</symbol>
      <icon_prop_key>InputMode</icon_prop_key>
      <icon>{escape(str(base / "app/assets/inkflow.svg"))}</icon>
    </engine>
  </engines>
</component>
""",
    )


def invalidate_ibus_cache():
    # The daemon checks cached directory timestamps, not IBUS_COMPONENT_PATH.
    # Let the next login rebuild the generated user cache with its own environment.
    cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
    registry = cache / "ibus/bus/registry"
    if cache.is_absolute() and registry.is_file() and not registry.is_symlink():
        with registry.open("rb") as f:
            if f.read(4) == b"IBUS":
                registry.unlink()


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def version(value):
    match = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)(?:-beta\.(\d+))?", value)
    require(match, "Invalid product version")
    return tuple(int(x or 65535) for x in match.groups())


def check_owner(path):
    require(
        not path.is_symlink() and (not path.exists() or path.owner() == data.owner()),
        f"Unmanaged path {path}",
    )


def recovery():
    if not tx.exists():
        return
    check_owner(tx)
    require((tx / "owner").read_text() == ident, "Unknown transaction")
    info = tx / "pending.json"
    if info.exists():
        plan = json.loads(info.read_text())
        require(plan["owner"] == ident, "Unknown transaction")
        if plan.get("phase") != "committed":
            for i, path in enumerate((base, ext, addon, im, environment, kwin)):
                old = tx / str(i)
                if not str(i) in plan["managed"]:
                    continue
                if old.exists() or not plan["managed"][str(i)]:
                    if path.exists():
                        os.replace(path, tx / f"failed-{i}")
                    if old.exists():
                        os.replace(old, path)
            for i, path in enumerate(
                (profile, studio / "runtime.conf", studio / "selection.json")
            ):
                if str(i) not in plan["snapshots"]:
                    continue
                backup = tx / f"snapshot-{i}"
                if path.exists() and digest(path) not in plan["snapshots"][str(i)]:
                    print("Preserved a concurrent edit:", path, file=sys.stderr)
                    continue
                if backup.exists():
                    atomic(path, backup.read_bytes())
                else:
                    path.unlink(missing_ok=True)
            if plan.get("settings"):
                settings = Gio.Settings.new("org.gnome.shell")
                for key, values in plan["settings"].items():
                    settings.set_strv(key, values)
                Gio.Settings.sync()
    require((tx / "owner").read_text() == ident, "Unknown transaction")
    shutil.rmtree(tx)


def auto_guard():
    if not args.auto:
        return
    if (
        not install
        or not (state / "policy.json").is_file()
        or json.loads((state / "policy.json").read_text())["policy"] != "auto"
    ):
        raise SystemExit(75)
    for entry in Path("/proc").iterdir():
        if not entry.name.isdecimal() or entry.name == str(os.getpid()):
            continue
        try:
            if entry.stat().st_uid != os.getuid():
                continue
            name = (entry / "comm").read_text().strip()
            if name in {"fcitx5", "ibus-daemon"} or (
                name.startswith("inkflow-") and name != "inkflow-cli"
            ):
                raise SystemExit(75)
        except (FileNotFoundError, ProcessLookupError):
            pass
        except PermissionError:
            raise SystemExit(75)


def preflight():
    require(not (base / ".voice-update").exists(), "Finish voice recovery first")
    if (base / "voice.json").exists():
        require(install, "Disable dependent projects and run voice remove first")
        voice = json.loads((base / "voice.json").read_text())
        require(
            voice["platform"] == "linux"
            and voice["api"] == 1
            and voice["arch"] == "x86_64",
            "Update voice component first",
        )
        for name, entry in voice["files"].items():
            path = base / name
            require(
                path.resolve().is_relative_to(base.resolve())
                and digest(path) == entry["sha256"],
                "Invalid voice resource",
            )
    if not install:
        return None
    require(shutil.disk_usage(data).free > 512 * 1024**2, "Need 512 MiB free space")
    if ibus:
        require(
            shutil.which("ibus-daemon") and (root / "lib/inkflow-ibus").is_file(),
            "Install ibus ibus-gtk4",
        )
    else:
        require(
            profile.is_file() and shutil.which("fcitx5-remote"),
            "Start Fcitx5 and add a keyboard with fcitx5-configtool first",
        )
        fcitx = subprocess.check_output(
            ["fcitx5", "--version"], stderr=subprocess.STDOUT, text=True
        )
        require(
            version(re.search(r"\d+\.\d+\.\d+", fcitx)[0]) >= version("5.1.19"),
            "Requires Fcitx5 5.1.19",
        )
    for cmd in ("bwrap", "prlimit", "ldd"):
        require(
            shutil.which(cmd), f"Missing {cmd}. Install bubblewrap util-linux libc-bin"
        )
    for path in (root / "lib").iterdir():
        if not path.is_file() or path.name == (
            "libinkflow.so" if ibus else "inkflow-ibus"
        ):
            continue
        result = subprocess.run(["ldd", path], text=True, capture_output=True)
        require(
            result.returncode == 0 and "not found" not in result.stdout,
            f"Missing runtime dependencies for {path.name}\n{result.stdout}",
        )
    return subprocess.check_output(
        [root / "lib/inkflow-cli", "--preflight"],
        text=True,
        env={**os.environ, "INKFLOW_INSTALL_FRONTEND": mode},
    ).strip()


def prepare(dest):
    for folder in (
        "resources/lexicon",
        "themes",
        "sdk",
        "skills",
        "docs",
        "app",
        "licenses",
    ):
        shutil.copytree(root / folder, dest / folder)
    for name in (
        "README.md",
        "NOTICE.md",
        "LICENSE",
        "uninstall.sh",
        "scripts/manage.py",
        "scripts/uninstall.sh",
        "scripts/update.py",
    ):
        (dest / name).parent.mkdir(exist_ok=True)
        shutil.copy2(root / name, dest / name)
    shutil.copy2(root / "source/pins.json", dest / "licenses/pins.json")
    lib = dest / "lib"
    lib.mkdir()
    loader = Path("/lib64/ld-linux-x86-64.so.2")
    caps = (
        subprocess.check_output(
            [loader, "--help"], text=True, env={**os.environ, "LC_ALL": "C"}
        )
        if loader.exists()
        else ""
    )
    for path in (root / "lib").iterdir():
        if not path.is_file():
            continue
        if (
            path.name == "libinkflow_core.so"
            and "x86-64-v3 (supported, searched)" in caps
        ):
            path = path.parent / "glibc-hwcaps/x86-64-v3" / path.name
        shutil.copy2(path, lib / path.name)
    for name in ("state", "cache"):
        (dest / name).mkdir()
    (dest / "inkflow").symlink_to("lib/inkflow-cli")
    atomic(dest / "active", (root / "source/themes.txt").read_text().splitlines()[0])
    if ibus:
        stage_ibus(dest)
    files = {
        str(p.relative_to(dest)): digest(p)
        for p in dest.rglob("*")
        if p.is_file() and not p.is_symlink() and p.name != "active"
    }
    atomic(dest / "files.json", json.dumps(files))
    atomic(
        dest / "installation.json",
        json.dumps(
            dict(
                product=ident,
                version=release,
                platform="linux",
                frontend=mode,
                channel="beta" if "-beta." in release else "latest",
                root=str(base),
                inventory=digest(dest / "files.json"),
            )
        ),
    )


def preserve(previous):
    if not previous.exists():
        return
    files = json.loads((previous / "files.json").read_text())
    backup = data / ("inkflow-backup-" + str(time.time_ns()))
    voice = (previous / "voice.json").exists()
    for path in previous.rglob("*"):
        rel = path.relative_to(previous)
        name = str(rel)
        if path.is_symlink():
            require(
                name == "inkflow" and os.readlink(path) == "lib/inkflow-cli",
                f"Review link {path}",
            )
            continue
        if (
            not path.is_file()
            or name in ("installation.json", "files.json", "active")
            or rel.parts[0] == "cache"
        ):
            continue
        if name in files and digest(path) == files[name]:
            continue
        target = backup / rel
        if (
            install
            and not (base / rel).exists()
            and (
                rel.parts[0] in ("state", "themes")
                or name == "services.json"
                or (
                    voice
                    and (
                        name == "voice.json"
                        or name.startswith(
                            (
                                "lib/workers/",
                                "resources/voice/",
                                "resources/licenses/voice/",
                            )
                        )
                    )
                )
            )
        ):
            target = base / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(path, target)
    if backup.exists():
        print("Saved user files:", backup)


def register(settings, upgrading):
    if install and use_gnome:
        ext.mkdir(parents=True)
        atomic(ext / ".managed", ident)
        shutil.copytree(root / "extension", ext, dirs_exist_ok=True)
    if install and use_kwin:
        kwin.mkdir(parents=True)
        atomic(kwin / ".managed", ident)
        shutil.copytree(root / "source/linux/kwin", kwin, dirs_exist_ok=True)
        if ibus:
            script = kwin / "contents/code/main.js"
            atomic(script, script.read_text().replace("org.fcitx.Fcitx5", "org.inkflow.IBus"))
    if settings and not (install and upgrading):
        for key in ("enabled-extensions", "disabled-extensions"):
            values = [x for x in settings.get_strv(key) if x != uuid]
            if install and use_gnome and key == "enabled-extensions":
                values.append(uuid)
            require(settings.set_strv(key, values), "Cannot change GNOME extensions")
        Gio.Settings.sync()
    if ibus:
        if install:
            atomic(environment, ibus_environment())
        invalidate_ibus_cache()
        return
    if install:
        atomic(
            addon,
            marker
            + f"""[Addon]
Name=InkFlow
Category=InputMethod
Version={release}
Library={base}/lib/libinkflow
Type=SharedLibrary
OnDemand=True
Configurable=False

[Addon/Dependencies]
0=core:5.1.19
1=dbus
""",
        )
        atomic(
            im,
            marker
            + """[InputMethod]
Name=InkFlow
Name[zh_CN]=InkFlow
Icon=fcitx-pinyin
Label=IF
Addon=inkflow
Configurable=False
""",
        )
    if profile.exists():
        old = profile.read_text()
        new = profile_text(old)
        if old != new:
            atomic(profile, new)


def main():
    global ibus, release, mode, use_gnome, use_kwin
    require(
        os.getuid() != 0
        and data.is_absolute()
        and config.is_absolute()
        and not re.search(r'[\n\r\\"]', str(data)),
        "Run as a normal user with absolute XDG paths",
    )
    require(
        platform.machine() == "x86_64" and platform.system() == "Linux",
        "Linux x86_64 only",
    )
    data.mkdir(parents=True, exist_ok=True)
    lock = os.open(data, os.O_RDONLY | os.O_DIRECTORY)
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    check_owner(tx)
    if tx.exists():
        require(not args.auto, "Manual recovery required")
        try:
            recovery()
        except (Exception, SystemExit) as error:
            print(f"Recovery required. Keep {tx}: {error}", file=sys.stderr)
            raise SystemExit(78)
    check_owner(base)
    check_owner(state)
    if install and (link.exists() or link.is_symlink()):
        require(link_ok(), f"Unmanaged command at {link}. Move it first.")
    # Manual package changes must not race a running download or policy change.
    locks = []
    if state.exists() and not os.environ.get("INKFLOW_UPDATER_LOCKED"):
        for name in ("check.lock", "policy.lock"):
            check_owner(state / name)
            job = (state / name).open("a+")
            fcntl.flock(job, fcntl.LOCK_EX | fcntl.LOCK_NB)
            locks.append(job)
    previous = None
    if base.exists():
        for name in ("installation.json", "files.json"):
            check_owner(base / name)
        previous = json.loads((base / "installation.json").read_text())
        require(
            previous["product"] == ident
            and previous["root"] == str(base)
            and previous["platform"] == "linux"
            and previous["inventory"] == digest(base / "files.json"),
            "Unverified installation. Preserve the directory.",
        )
    elif not install:
        print("not_installed")
        return
    require(
        not args.auto or previous,
        "Automatic installation requires an existing installation",
    )
    mode = previous["frontend"] if previous else ("ibus" if args.ibus else "fcitx5")
    require(
        mode in ("fcitx5", "ibus") and (not args.ibus or mode == "ibus"),
        "Input framework conflict",
    )
    ibus = mode == "ibus"
    release = (
        tomllib.loads((root / "source/Cargo.toml").read_text())["workspace"]["package"][
            "version"
        ]
        if install
        else previous["version"]
    )
    managed = {0: base, **({4: environment} if ibus else {2: addon, 3: im})}
    desktop = os.getenv("XDG_CURRENT_DESKTOP", "").lower().split(":")

    def owned(folder):
        marker_file = folder / ".managed"
        return previous and marker_file.is_file() and marker_file.read_text().strip() == ident

    use_gnome = owned(ext) or bool(
        install and "gnome" in desktop and shutil.which("gnome-shell")
        and re.search(r"\b50\.", subprocess.check_output(["gnome-shell", "--version"], text=True))
    )
    use_kwin = owned(kwin) or (install and "kde" in desktop)
    if use_gnome:
        managed[1] = ext
    if use_kwin:
        managed[5] = kwin
    for i, path in managed.items():
        check_owner(path)
        if i and path.exists():
            require(
                previous
                and (path / ".managed" if i in (1, 5) else path).read_text().splitlines()[0]
                == (ident if i in (1, 5) else marker.strip()),
                f"Unmanaged {path}",
            )
    if ibus:
        require(
            not re.search(r"[:$]", str(data))
            and (
                not environment.exists()
                or environment.read_text() == ibus_environment()
            ),
            "Check IBus environment file",
        )
    if previous and install:
        require(version(previous["version"]) <= version(release), "Downgrade refused")
        require(
            not args.auto
            or previous["channel"] == ("beta" if "-beta." in release else "latest"),
            "Wrong update channel",
        )
        if previous["channel"] == "latest" and "-beta." in release:
            require(
                not args.auto
                and sys.stdin.isatty()
                and input("Switch from stable to beta? [y/N] ").lower() == "y",
                "Switch to beta not confirmed",
            )
        if previous["version"] == release:
            files = json.loads((base / "files.json").read_text())
            if (
                all(
                    (base / name).is_file()
                    and not (base / name).is_symlink()
                    and digest(base / name) == value
                    for name, value in files.items()
                )
                and all(p.exists() for p in managed.values())
                and (component.exists() if ibus else True)
                and link_ok()
            ):
                print("already_installed", release)
                return
    auto_guard()
    revision = preflight()
    policyfile = state / "policy.json"
    policy = (
        json.loads(policyfile.read_text())["policy"]
        if previous and policyfile.is_file()
        else (args.policy or "download")
    )
    require(policy in ("off", "notify", "download", "auto"), "Unknown policy")
    print(
        args.operation,
        previous["version"] if previous else "-",
        release,
        base,
        mode,
        "updates:",
        policy,
        flush=True,
    )
    if not args.yes and not args.auto:
        require(
            sys.stdin.isatty()
            and input("Preserve personal data. Continue? [y/N] ").lower() == "y",
            "cancelled",
        )
    if args.auto:
        require(policy == "auto", "Authorization revoked")
    check_owner(studio)
    studio.mkdir(parents=True, exist_ok=True)
    lease = (studio / "resources.lock").open("a+")
    fcntl.flock(lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
    settings = None
    if use_gnome and Gio.SettingsSchemaSource.get_default().lookup(
        "org.gnome.shell", True
    ):
        settings = Gio.Settings.new("org.gnome.shell")
    helper = runpy.run_path(str(root / "scripts/update.py"))
    tx.mkdir()
    atomic(tx / "owner", ident)
    plan = dict(
        owner=ident,
        managed={str(i): path.exists() for i, path in managed.items()},
        snapshots={},
        settings={},
    )
    journal = tx / "pending.json"
    try:
        if install:
            prepare(tx / "new")
        if settings:
            for k in ("enabled-extensions", "disabled-extensions"):
                plan["settings"][k] = list(settings.get_strv(k))
        for i, path in enumerate(
            (profile, studio / "runtime.conf", studio / "selection.json")
        ):
            if not i and ibus:
                continue
            check_owner(path)
            plan["snapshots"][str(i)] = []
            if path.exists():
                shutil.copy2(path, tx / f"snapshot-{i}")
                plan["snapshots"][str(i)].append(digest(path))
        if not ibus and profile.exists():
            plan["snapshots"]["0"].append(
                hashlib.sha256(profile_text(profile.read_text()).encode()).hexdigest()
            )
        auto_guard()
        with (
            nullcontext()
            if ibus or args.auto or not shutil.which("fcitx5-remote")
            else stopped()
        ):
            atomic(journal, json.dumps(plan))
            auto_guard()
            for i, path in managed.items():
                if path.exists():
                    os.replace(path, tx / str(i))
            if install:
                os.replace(tx / "new", base)
            preserve(tx / "0")
            register(settings, (tx / "1").exists())
            if install:
                subprocess.run(
                    [base / "lib/inkflow-cli", "--restore"],
                    check=True,
                    env={**os.environ, "INKFLOW_INSTALL_REVISION": revision},
                )
            plan["phase"] = "committed"
            atomic(journal, json.dumps(plan))
    except BaseException as error:
        started = journal.exists()
        try:
            recovery()
        except (Exception, SystemExit) as failure:
            print(f"Recovery required. Keep {tx}: {failure}", file=sys.stderr)
            raise SystemExit(78)
        if started and not (isinstance(error, SystemExit) and error.code == 75):
            print(f"Installation rolled back: {error}", file=sys.stderr)
            raise SystemExit(77)
        raise
    shutil.rmtree(tx)
    if install:
        switching = previous and previous["channel"] != (
            "beta" if "-beta." in release else "latest"
        )
        if switching and policy == "auto":
            policy = "download"
        if not link.exists() and not link.is_symlink():
            link.parent.mkdir(parents=True, exist_ok=True)
            link.symlink_to(base / "inkflow")
        if switching or not previous or not policyfile.exists():
            try:
                helper["schedule"](policy, initial=True)
            except (OSError, ValueError) as e:
                atomic(
                    policyfile, json.dumps(dict(policy=policy, revision="unscheduled"))
                )
                print(f"Updates inactive: {e}", file=sys.stderr)
        for cached in state.glob("InkFlow-*-Ubuntu26.04-x86_64.tar.gz"):
            if cached.is_file():
                cached.unlink()
        for p in ("candidate.json", "result.json", "last-error"):
            (state / p).unlink(missing_ok=True)
        print(
            "installed",
            base / "inkflow",
            "Sign in again, then",
            "add the InkFlow IBus input source" if ibus else "select InkFlow",
        )
    else:
        if link_ok():
            link.unlink()
        if policyfile.exists():
            helper["schedule"]("off")
            for p in state.iterdir():
                if p.name in {
                    "candidate.json",
                    "policy.json",
                    "result.json",
                    "last-error",
                    "check.lock",
                    "policy.lock",
                } or re.fullmatch(
                    r"InkFlow-[0-9.beta-]+-Ubuntu26.04-x86_64.tar.gz", p.name
                ):
                    p.unlink()
        print(
            "Uninstalled. Personal data retained.",
            "Remove the IBus input source." if ibus else "Sign in again.",
        )


def link_ok():
    return link.is_symlink() and os.readlink(link) == str(base / "inkflow")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError, KeyError) as e:
        sys.exit(
            f"Installation incomplete: {e}. Check files and permissions, then retry with the complete package."
        )
