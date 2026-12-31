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
base = data / "inkflow"
addon = data / "fcitx5/addon/inkflow.conf"
im = data / "fcitx5/inputmethod/inkflow.conf"
if sys.argv[1:] not in (["install"], ["install", "--ibus"], ["uninstall"]):
    raise SystemExit("manage.py install [--ibus] | uninstall")
install = sys.argv[1] == "install"
component = base / "ibus/inkflow.xml"
environment = config / "environment.d/90-inkflow-ibus.conf"
ibus = "--ibus" in sys.argv if install else component.is_file()
release = tomllib.loads((root / "source/Cargo.toml").read_text("utf8"))["workspace"]["package"]["version"]
ident = "InkFlow " + release.rsplit(".", 1)[0]
desktop = data / "applications/io.github.inkflow.Studio.desktop"
marker = "# " + ident + "\n"


# This helper does not open the user's store or require installation.
try:
    language = subprocess.check_output([root / "lib/inkflow-cli", "--language"],
                                       text=True, stderr=subprocess.DEVNULL).strip()
except (OSError, subprocess.CalledProcessError):
    language = "en"


def tr(cn, tw, en):
    return cn if language == "zh-CN" else tw if language == "zh-TW" else en


def require(c, reason):
    if not c:
        raise SystemExit(reason)


def atomic(path, b):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        f.write(b if isinstance(b, bytes) else b.encode())
    os.replace(f.name, path)


def profile_text(src):
    groups = list(re.finditer(r"(?m)^\[Groups/(\d+)\]\s*$", src))
    require(groups, tr("没有找到 Fcitx5 的分组。请先完成 Fcitx5 拼音配置。", "沒有找到 Fcitx5 的分組。請先完成 Fcitx5 拼音配置。", "No Fcitx5 group found. Configure Pinyin in Fcitx5 first."))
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
        print(tr("正在临时重启当前用户的 Fcitx5…", "正在臨時重啟當前使用者的 Fcitx5…", "Restarting Fcitx5 for this user…"), flush=True)
        subprocess.run(["fcitx5-remote", "-e"], check=True)
        for i in range(60):
            if not alive():
                break
            time.sleep(0.08)
        time.sleep(0.35)
        require(not alive(), tr("Fcitx5 仍在运行。请从托盘退出后重试。", "Fcitx5 仍在執行。請從托盤退出後重試。", "Fcitx5 is still running. Quit it from the tray and try again."))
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
                print(tr("Fcitx5 未自动启动。请重新登录。", "Fcitx5 未自動啟動。請重新登入。", "Fcitx5 did not restart. Sign out and sign in again."))


managed = (base,) if ibus else (base, ext, addon, im)
# Retire an existing launcher only after the same ownership checks as other files.
if desktop.exists() or desktop.is_symlink():
    managed += (desktop,)


def ibus_environment():
    # IBus does not search XDG_DATA_HOME automatically. Keep existing paths.
    return marker + 'IBUS_COMPONENT_PATH="${IBUS_COMPONENT_PATH:-/usr/share/ibus/component}:' + str(component.parent) + '"\n'


def register_ibus():
    # Command lines are parsed by GLib after XML decoding.
    atomic(component, f"""<?xml version="1.0" encoding="utf-8"?>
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
""")
    atomic(environment, ibus_environment())


def invalidate_ibus_cache():
    # The daemon checks cached directory timestamps, not IBUS_COMPONENT_PATH.
    # Let the next login rebuild the generated user cache with its own environment.
    cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
    registry = cache / "ibus/bus/registry"
    if cache.is_absolute() and registry.is_file() and not registry.is_symlink():
        with registry.open("rb") as f:
            if f.read(4) == b"IBUS":
                registry.unlink()



def installed_version():
    """Only replace complete sets of files from a known InkFlow installation."""
    if not any(p.exists() or p.is_symlink() for p in managed):
        return None
    for p in managed:
        stamp = p / ".managed" if p in (base, ext) else p
        require(
            not p.is_symlink() and not stamp.is_symlink() and stamp.is_file(),
            tr(f"安装不完整或含有链接，未更改 {p}。", f"安裝不完整或含有連結，未更改 {p}。", f"Incomplete installation or links found. Left {p} unchanged."),
        )
        require(
            stamp.read_text().partition("\n")[0] == (ident if p in (base, ext) else "# " + ident),
            tr(f"版本或归属不一致，未更改 {p}。请先备份并卸载原版本。", f"版本或歸屬不一致，未更改 {p}。請先備份並卸載原版本。", f"Version or ownership mismatch. Left {p} unchanged. Back up and uninstall the previous version first."),
        )
    themes = base / "themes"
    require(
        themes.is_dir()
        and not themes.is_symlink()
        and not any(p.is_symlink() for p in themes.rglob("*"))
        and not (base / "active").is_symlink(),
        tr("主题目录异常，请先备份并检查。", "主題目錄異常，請先備份並檢查。", "Unexpected themes directory. Back it up and check it first."),
    )
    return ident


def preserve_themes(old):
    # A stock ID may contain hand edits. Keep an intact backup before replacing
    # any copy. Restore only user-owned directories without a name collision.
    backup = data / ("inkflow-themes-" + str(time.time_ns()))
    shutil.copytree(old / "themes", backup)
    print(tr("主题备份", "主題備份", "Theme backup"), backup)
    for theme in backup.iterdir():
        dest = base / "themes" / theme.name
        if theme.is_dir() and not dest.exists():
            shutil.copytree(theme, dest)


@contextmanager
def install_transaction(settings, upgrading):
    if not install:
        yield None
        return
    files = [environment if ibus else profile] + [
        data / "inkflow-studio" / name
        for name in ("selection.json", "runtime.conf")
    ]
    before = {}
    for path in files:
        require(
            not path.is_symlink() and (not path.exists() or path.is_file()),
            tr(f"无法安全更新 {path}", f"無法安全更新 {path}", f"Cannot safely update {path}"),
        )
        before[path] = path.read_bytes() if path.exists() else None
    previous = {} if ibus else {
        k: settings.get_strv(k) for k in ("enabled-extensions", "disabled-extensions")
    }
    data.mkdir(parents=True, exist_ok=True)
    temp = Path(tempfile.mkdtemp(prefix=".inkflow-upgrade-", dir=data))
    saved = {}
    started = False
    try:
        if upgrading:
            for i, path in enumerate(managed):
                dest = temp / str(i)
                os.replace(path, dest)
                saved[path] = dest
        started = True
        yield saved.get(base)
    except BaseException:
        print(tr("安装未完成，正在恢复旧文件与用户设置。", "安裝未完成，正在恢復舊檔案與使用者設定。", "Installation incomplete. Restoring files and preferences."), file=sys.stderr)
        try:
            if started:
                for i, path in enumerate(managed):
                    if path.exists() or path.is_symlink():
                        os.replace(path, temp / ("new-" + str(i)))
            for path, dest in saved.items():
                os.replace(dest, path)
            for path, content in before.items():
                if content is None:
                    path.unlink(missing_ok=True)
                elif not path.exists() or path.read_bytes() != content:
                    atomic(path, content)
            for k, v in previous.items():
                if list(settings.get_strv(k)) != list(v):
                    require(settings.set_strv(k, v), tr("无法恢复扩展设置。", "無法恢復擴充套件設定。", "Could not restore extension settings."))
            if not ibus:
                Gio.Settings.sync()
        except BaseException:
            print(tr("恢复未完成，请保留备份目录", "恢復未完成，請保留備份目錄", "Recovery incomplete. Keep the backup at"), temp, file=sys.stderr)
            raise
        shutil.rmtree(temp, ignore_errors=True)
        raise
    shutil.rmtree(temp, ignore_errors=True)


def main():
    require(os.getuid() != 0, tr("请用普通用户运行，不要使用 sudo。", "請用普通使用者執行，不要使用 sudo。", "Run as a regular user without sudo."))
    require(
        data.is_absolute()
        and config.is_absolute()
        and not re.search(r'[\n\r\\"]', str(data)),
        tr("不支持的用户目录格式。", "不支援的使用者目錄格式。", "Unsupported home directory path."),
    )
    require(
        platform.machine() == "x86_64" and platform.system() == "Linux",
        tr("仅支持 Linux x86_64。", "僅支援 Linux x86_64。", "Linux x86_64 is required."),
    )
    if install:
        studio = data / "inkflow-studio"
        snapshot = studio / "runtime.conf"
        require(not (studio / "input.conf").exists() and
                (not snapshot.exists() or b"\ninput=" in snapshot.read_bytes()),
                tr("发现旧格式资料。已停止安装并保留原目录，请先单独备份和整理。",
                   "發現舊格式資料。已停止安裝並保留原目錄，請先單獨備份和整理。",
                   "Earlier data format detected. Installation stopped. Back up and review the original directory."))
    # Serialize install and uninstall requests.
    # Hold a process-scoped lock until exit, including the Fcitx restart.
    data.mkdir(parents=True, exist_ok=True)
    lock = os.open(data, os.O_RDONLY | os.O_DIRECTORY)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        raise SystemExit(tr("已有安装或卸载操作正在进行，请稍后重试。", "已有安裝或解除安裝操作正在進行，請稍後重試。", "Another installation or removal is in progress. Try again later."))
    if base.exists():
        require(ibus == component.is_file(), tr("请先卸载另一种输入框架的 InkFlow。", "請先解除安裝另一種輸入框架的 InkFlow。", "Uninstall the other InkFlow input framework first."))
    if ibus:
        require(not re.search(r'[:$]', str(data)), tr("IBus 不支持此目录名。", "IBus 不支援此目錄名稱。", "Unsupported directory name for IBus."))
        require(not environment.is_symlink() and
                (not environment.exists() or (base.is_dir() and environment.is_file()
                                              and environment.read_text() == ibus_environment())),
                tr("IBus 环境配置已被修改。", "IBus 環境設定已被修改。", "IBus environment file is not owned by InkFlow or has changed."))
        if install:
            require(shutil.which("ibus-daemon") and (root / "lib/inkflow-ibus").is_file(),
                    tr("请安装 IBus 并使用包含 IBus 引擎的安装包。", "請安裝 IBus 並使用包含 IBus 引擎的安裝包。", "Install IBus and use a package built with the IBus engine."))
        settings = None
    else:
        require(
            shutil.which("fcitx5") and shutil.which("fcitx5-remote"), tr("请先安装 Fcitx5。", "請先安裝 Fcitx5。", "Install Fcitx5 first.")
        )
        require(
            profile.is_file() and not profile.is_symlink(),
            tr("请先在 Fcitx5 配置中添加常用输入法，并使用普通的 profile 文件。", "請先在 Fcitx5 配置中新增常用輸入法，並使用普通的 profile 檔案。", "Configure an input method in Fcitx5 and use a regular profile file."),
        )
        settings = Gio.Settings.new("org.gnome.shell")
    version_before = installed_version() if install else None
    if install:
        require(shutil.which("ldd"), "ldd is required")
        if version_before:
            print(tr(f"正在重新安装 {ident}，保留个人数据和主题。", f"正在重新安裝 {ident}，保留個人資料和主題。", f"Reinstalling {ident}. Personal data and themes will be kept."))
        if not ibus:
            require(shutil.which("gnome-shell"), "GNOME Shell is required")
            require(
                re.search(
                    r"\b50\.",
                    subprocess.check_output(["gnome-shell", "--version"], text=True),
                ),
                tr("本包仅支持 GNOME Shell 50。", "本包僅支援 GNOME Shell 50。", "This package requires GNOME Shell 50."),
            )
            version = subprocess.check_output(
                ["fcitx5", "--version"], text=True, stderr=subprocess.STDOUT
            )
            found = re.search(r"(\d+)\.(\d+)\.(\d+)", version)
            require(
                found and tuple(map(int, found.groups())) >= (5, 1, 19),
                tr("需要 Fcitx5 5.1.19 或更新版本。", "需要 Fcitx5 5.1.19 或更新版本。", "Fcitx5 5.1.19 or later is required."),
            )
        require(
            Path("/usr/bin/bwrap").is_file()
            and Path("/usr/bin/prlimit").is_file(),
            tr("请安装 bubblewrap 和 util-linux。", "請安裝 bubblewrap 和 util-linux。", "Install bubblewrap and util-linux."),
        )
        for f in (root / "lib").rglob("*"):
            if f.name == ("libinkflow.so" if ibus else "inkflow-ibus"):
                continue
            if not f.is_file():
                continue
            ld = subprocess.run(
                ["ldd", str(f)],
                capture_output=True,
                text=True,
                env=dict(os.environ, LC_ALL="C"),
            )
            require(
                ld.returncode == 0 and "not found" not in ld.stdout + ld.stderr,
                tr("缺少依赖 ", "缺少依賴 ", "Missing dependency for ") + str(f) + "\n" + ld.stdout + ld.stderr,
            )
        require(
            shutil.disk_usage(next(p for p in (data, *data.parents) if p.is_dir())).free
            > 512 * 1024**2,
            tr("请至少留出 512 MiB 可用空间。", "請至少留出 512 MiB 可用空間。", "At least 512 MiB of free space is required."),
        )
    else:
        require(
            any(p.exists() for p in managed if p != desktop),
            tr("当前用户没有安装此原型。", "當前使用者沒有安裝此原型。", "InkFlow is not installed for this user."),
        )
        for path in managed:
            if not path.exists() and not path.is_symlink():
                continue
            directory = path in (base, ext)
            stamp = path / ".managed" if directory else path
            require(
                not path.is_symlink() and not stamp.is_symlink() and stamp.is_file()
                and (stamp.read_text() == ident if directory else stamp.read_text().startswith(marker)),
                tr("无法确认归属，已停止。", "無法確認歸屬，已停止。", "Cannot verify ownership. Stopping."),
            )
    if not ibus:
        profile_text(profile.read_text())
    if install:
        revision = subprocess.check_output([root / "lib/inkflow-cli", "--preflight"], text=True).strip()
    credentials = base / "services.json"
    if credentials.is_symlink():
        raise ValueError("Unsafe services.json")
    if credentials.exists():
        backup = data / ("inkflow-services-" + str(time.time_ns()) + ".json")
        with credentials.open("rb") as src, os.fdopen(os.open(backup, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "wb") as dst:
            shutil.copyfileobj(src, dst)
            dst.flush()
            os.fsync(dst.fileno())
        print("InkFlow services backup", backup)
    framework = nullcontext() if ibus else stopped()
    if not install and ((base / "voice.json").exists() or (base / ".voice-update").exists()):
        raise SystemExit("Remove the voice component with inkflow voice remove before uninstalling.")
    with framework, install_transaction(settings, version_before) as previous_install:
        if not install and (base / "themes").is_dir():
            save = data / ("inkflow-themes-" + str(time.time_ns()))
            shutil.copytree(base / "themes", save, symlinks=True)
            print(tr("主题备份", "主題備份", "Theme backup"), save)
        old = "" if ibus else profile.read_text()
        new = "" if ibus else profile_text(old)
        if old != new:
            backup = profile.with_name(
                "profile.before-inkflow-" + sys.argv[1] + "-" + str(time.time_ns())
            )
            atomic(backup, old)
            print(tr("配置备份", "配置備份", "Configuration backup"), backup)
        if install:
            base.mkdir(parents=True)
            atomic(base / ".managed", ident)
            for name in (
                *(("resources/lexicon",) if (root / "resources/lexicon").is_dir() else ()),

                "themes",
                "sdk",
                "docs",
                "app",
            ):
                shutil.copytree(root / name, base / name)
            shutil.copytree(root / "licenses",base / "licenses",ignore=shutil.ignore_patterns("sherpa-deps.txt"))
            lib = base / "lib"
            lib.mkdir()
            source_lib = root / "lib"
            loader = Path("/lib64/ld-linux-x86-64.so.2")
            caps = ""
            if loader.is_file():
                try:
                    probe = subprocess.run([loader, "--help"], capture_output=True, text=True,
                                           env={"LC_ALL": "C"}, timeout=3)
                    if probe.returncode == 0:
                        caps = probe.stdout
                except (OSError, subprocess.TimeoutExpired):
                    pass
            for name in ("inkflow-cli", "inkflow-panel", "inkflow-dict", "inkflow-plugins",
                         "inkflow-lookup", "libinkflow.so", "libinkflow_core.so", "inkflow-ibus"):
                src = source_lib / name
                if name == "inkflow-ibus" and not src.exists():
                    continue
                if name == "libinkflow_core.so" and "x86-64-v3 (supported, searched)" in caps:
                    src = source_lib / "glibc-hwcaps/x86-64-v3" / name
                shutil.copy2(src, lib / name)
            for name in ("state", "cache"):
                (base / name).mkdir()
            atomic(base / "active", (root / "source/themes.txt").read_text("utf8").splitlines()[0])
            for name in ("README.md", "LICENSE", "NOTICE.md"):
                shutil.copy2(root / name, base / name)
            shutil.copy2(root / "source/pins.json", base / "licenses/pins.json")
            (base / "scripts").mkdir()
            (base / "inkflow").symlink_to("lib/inkflow-cli")
            shutil.copy2(root / "scripts/manage.py", base / "scripts/manage.py")
            for name in ("uninstall.sh",):
                shutil.copy2(root / "scripts" / name, base / "scripts" / name)
                shutil.copy2(root / name, base / name)
            (base / "source").mkdir()
            shutil.copy2(root / "source/Cargo.toml", base / "source/Cargo.toml")
            if previous_install:
                preserve_themes(previous_install)
                if (previous_install / ".voice-update").exists():
                    raise RuntimeError("Finish interrupted voice installation before upgrading.")
                optional = ("lib/workers", "resources/voice", "resources/licenses/voice", "voice.json")
                managed_voice = (previous_install / "voice.json").is_file()
                save_voice = data / ("inkflow-unmanaged-voice-" + str(time.time_ns()))
                for rel in optional:
                    src = previous_install / rel
                    if src.is_symlink():
                        raise ValueError(rel)
                    if src.is_dir():
                        dest = base if managed_voice else save_voice
                        shutil.copytree(src, dest / rel, symlinks=True)
                    elif src.is_file():
                        shutil.copy2(src, base / rel)
                if save_voice.exists():
                    print("Unmanaged worker and voice backup", save_voice)
            subprocess.run([base / "lib/inkflow-cli", "--restore"], check=True,
                           env={**os.environ, "INKFLOW_INSTALL_REVISION": revision})
        if ibus:
            if install:
                register_ibus()
                invalidate_ibus_cache()
                print(tr("请注销并登录，在系统键盘设置中添加中文输入源 InkFlow。", "請登出並登入，在系統鍵盤設定中新增中文輸入來源 InkFlow。", "Sign out and back in, then add InkFlow under Chinese in keyboard settings."))
            else:
                invalidate_ibus_cache()
                environment.unlink(missing_ok=True)
                desktop.unlink(missing_ok=True)
                shutil.rmtree(base)
                print(tr("已移除 IBus 引擎，保留个人词库和设置。请重新登录。", "已移除 IBus 引擎，保留個人詞庫和設定。請重新登入。", "IBus engine removed. Personal dictionaries and preferences were kept. Sign in again."))
            return
        if install:
            ext.mkdir(parents=True)
            atomic(ext / ".managed", ident)
            shutil.copytree(root / "extension", ext, dirs_exist_ok=True)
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
LangCode=zh_CN
Addon=inkflow
Configurable=False
""",
            )
        if old != new:
            atomic(profile, new)
        for key in ["enabled-extensions", "disabled-extensions"]:
            if previous_install:
                break  # Preserve the user's extension state on upgrade.
            values = [s for s in settings.get_strv(key) if s != uuid]
            if key == "enabled-extensions" and install:
                values.append(uuid)
            if values != list(settings.get_strv(key)) and not settings.set_strv(
                key, values
            ):
                print(tr("请在“扩展”应用中手动调整 InkFlow。", "請在“擴充套件”應用中手動調整 InkFlow。", "Adjust InkFlow manually in the Extensions app."))
        Gio.Settings.sync()
        if not install:
            for f in [addon, im, desktop]:
                f.unlink(missing_ok=True)
            for p in [ext, base]:
                if p.exists():
                    shutil.rmtree(p)
        else:
            if settings.get_boolean("disable-user-extensions"):
                print(tr("请在 GNOME 扩展管理器里开启用户扩展。", "請在 GNOME 擴充套件管理器裡開啟使用者擴充套件。", "Enable user extensions in GNOME Extensions."))
    print(
        tr("重装完成。请注销并登录以重新加载 GNOME 扩展。", "重裝完成。請登出並登入以重新載入 GNOME 擴充套件。", "Reinstalled. Sign out and sign back in to reload the GNOME extension.")
        if version_before
        else tr("安装完成。请注销并登录，再从 Fcitx5 切换至“InkFlow”。", "安裝完成。請登出並登入，再從 Fcitx5 切換至“InkFlow”。", "Installed. Sign out and sign back in, then select InkFlow in Fcitx5.")
        if install
        else tr("卸载完成。个人词库和偏好设置已保留。重新登录可清除已加载的扩展。", "解除安裝完成。個人詞庫和偏好設定已保留。重新登入可清除已載入的擴充套件。", "Removed. Personal dictionaries and preferences were kept. Sign in again to unload the extension.")
    )


main()
