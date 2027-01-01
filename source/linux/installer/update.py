#!/usr/bin/python3
"""One-shot scheduler integration. No commands run from a timer definition's environment."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import uuid

os.umask(0o077)
home = Path.home()
base = Path(os.getenv("XDG_DATA_HOME") or home / ".local/share")
config = Path(os.getenv("XDG_CONFIG_HOME") or home / ".config")
root = base / "inkflow"
state = base / "inkflow-updates"
units = config / "systemd/user"
prefix = "# Managed by inkflow-ime\n"


def ctl(*args):
    if not os.environ.get("XDG_RUNTIME_DIR"):
        return False
    try:
        return (
            subprocess.run(
                ["/usr/bin/systemctl", "--user", *args], timeout=10, capture_output=True
            ).returncode
            == 0
        )
    except (OSError, subprocess.TimeoutExpired):
        return False


def atomic(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False, mode="w") as f:
        f.write(text)
        f.flush()
        os.fsync(f.fileno())
    os.replace(f.name, path)


def schedule(policy, initial=False):
    if policy not in {"off", "notify", "download", "auto"} or state.is_symlink():
        raise ValueError("Invalid update policy or path")
    timer = units / "inkflow-update.timer"
    service = units / "inkflow-update.service"
    for path in (timer, service):
        if path.is_symlink() or (
            path.exists() and not path.read_text().startswith(prefix)
        ):
            raise ValueError(f"Unmanaged unit {path}")
    if policy == "off":
        ctl("disable", "--now", timer.name)
        timer.unlink(missing_ok=True)
        service.unlink(missing_ok=True)
        ctl("daemon-reload")
    else:

        def quote(s):
            if not s.is_absolute() or any(ord(c) < 32 for c in str(s)):
                raise ValueError("Invalid path")
            return (
                str(s)
                .replace("\\", "\\\\")
                .replace('"', '\\"')
                .replace("%", "%%")
                .replace("$", "$$")
            )

        if not initial and not ctl("show-environment"):
            raise ValueError("systemd --user unavailable")
        atomic(
            service,
            prefix
            + f"""[Unit]
Description=Check InkFlow releases
[Service]
Type=oneshot
Nice=15
IOSchedulingClass=idle
TimeoutStartSec=12min
Environment="XDG_DATA_HOME={quote(base)}" "XDG_CONFIG_HOME={quote(config)}"
ExecStart="{quote(root / "lib/inkflow-cli")}" --update-task
""",
        )
        atomic(
            timer,
            prefix
            + """[Unit]
Description=Daily InkFlow update
[Timer]
OnCalendar=daily
Persistent=true
RandomizedDelaySec=30min
[Install]
WantedBy=timers.target
""",
        )
        if not (ctl("daemon-reload") and ctl("enable", "--now", timer.name)):
            if not initial:
                raise ValueError("Cannot enable user timer")
            print(
                "Updates inactive. Retry updates policy in a systemd user session.",
                file=sys.stderr,
            )
    atomic(
        state / "policy.json",
        json.dumps({"policy": policy, "revision": uuid.uuid4().hex}),
    )


def install(archive, auto):
    if archive.parent != state or archive.is_symlink():
        raise ValueError("Invalid candidate")
    with tempfile.TemporaryDirectory(dir=state) as tmp:
        with tarfile.open(archive, "r:gz") as tf:
            total = 0
            for member in tf:
                total += member.size
                if total > 2**31 or not (member.isfile() or member.isdir()):
                    raise ValueError("Invalid package")
                tf.extract(member, tmp, filter="data")
        (folder,) = Path(tmp).iterdir()
        return subprocess.run(
            ["/bin/bash", "install.sh", "--auto" if auto else "--yes"],
            cwd=folder,
            stdin=subprocess.DEVNULL,
            env={**os.environ, "INKFLOW_UPDATER_LOCKED": "1"},
        ).returncode


def main():
    action = sys.argv[1]
    if action == "status":
        return int(not ctl("is-active", "inkflow-update.timer"))
    if action == "network":
        if Path("/usr/bin/nmcli").exists():
            out = subprocess.run(
                ["/usr/bin/nmcli", "-t", "-f", "GENERAL.METERED", "device", "show"],
                capture_output=True,
                env={**os.environ, "LC_ALL": "C"},
                timeout=8,
            )
            return int(b"yes" in out.stdout.lower())
    elif action == "notify":
        if Path("/usr/bin/notify-send").exists():
            subprocess.run(
                [
                    "/usr/bin/notify-send",
                    "InkFlow " + sys.argv[2],
                    "有可用更新。使用 inkflow updates install 预览安装。",
                ],
                timeout=5,
            )
    elif action == "policy":
        schedule(sys.argv[2])
    elif action in ("apply", "auto"):
        return install(Path(sys.argv[2]), action == "auto")
    elif action not in ("network", "notify"):
        raise ValueError("unknown update operation")
    return 0


if __name__ == "__main__":
    sys.exit(main())
