"""Verify a local Windows distribution. Compare the staged and installed files with the same inventory."""

import argparse
import hashlib
import json
import os
from pathlib import Path, PureWindowsPath
import subprocess

if __package__:
    from .version import versions
else:
    from version import versions

PREFIX = "InkFlow-" + versions()["version"] + "-Windows11-x64"
EXE = PREFIX + "-Setup.exe"

CODE = {".exe", ".dll", ".ps1"}
TOOLS = json.loads(
    (Path(__file__).resolve().parents[1] / "artifacts.json").read_text("utf8")
)
BINARIES = set(TOOLS["native"]) | {
    f"InkFlow-{tool}.exe"
    for tool in TOOLS["platform"] + TOOLS["desktop"] + TOOLS["shared"]
}

REQUIRED = BINARIES | {
    "installation.json",
    "files.json",
    "Machine.ps1",
    "Update.ps1",
    "skills/inkflow/SKILL.md",
    "README.md",
    "LICENSE",
    "NOTICE.md",
    "sdk/LICENSE",
    "themes/LICENSE",
    "licenses/InkFlow-source.zip",
    "licenses/windinput/LICENSE",
    "licenses/rust/SOURCE.txt",
    "licenses/renderer/Rune-LICENSE",
}
REQUIRED.update(
    {
        "sdk/ui/LICENSE",
        "sdk/plugin/examples/LICENSE",
        "sdk/ui/README.md",
        "sdk/plugin/README.md",
        "sdk/scheme/README.md",
    }
)
if json.loads(
    (Path(__file__).resolve().parents[2] / "engine/schemes.json").read_text("utf8")
)["layouts"]:
    REQUIRED.update(
        "resources/lexicon/" + file
        for file in (
            "manifest.json",
            "layouts.json",
            "context.bin",
            "sources.json",
            "phonetic.lex",
            "radical.lex",
            "terms.lex",
            "traditional.lex",
            "english.lex",
            "emoji.lex",
            "licenses/rime-ice.tar.gz",
            "licenses/opencc-1.1.9.tar.gz",
        )
    )


def check(ok, message):
    if not ok:
        raise ValueError(message)


def signature(path, thumbprint):
    subprocess.run(
        [
            "powershell.exe",
            "-NoProfile",
            "-NonInteractive",
            "-File",
            str(Path(__file__).resolve().with_name("Sign.ps1")),
            "-VerifyOnly",
            "-Path",
            str(path),
            "-Thumbprint",
            thumbprint,
        ],
        check=True,
    )


def verify(root, thumbprint=None, installed=None, stage=None):
    manifest = json.loads(
        (root / f"{PREFIX}-manifest.json").read_text(encoding="utf-8")
    )
    check(
        set(manifest["sha256"])
        == {
            EXE,
        },
        "Missing distribution",
    )
    checksums = (root / f"{PREFIX}-SHA256.txt").read_text(encoding="ascii").splitlines()
    expected = []
    for name in (EXE,):
        with (root / name).open("rb") as f:
            sha = hashlib.file_digest(f, "sha256").hexdigest()
        check(sha == manifest["sha256"][name], f"SHA256 mismatch for {name}")
        expected.append(f"{sha}  {name}")
    check(checksums == expected, "Checksum list mismatch")
    if thumbprint:
        check(
            manifest["signature"] == "authenticode"
            and manifest["target"] == "x86_64-pc-windows-msvc"
            and (manifest["publisher_thumbprint"] or "").upper() == thumbprint.upper(),
            "Expected a signed MSVC candidate for this publisher",
        )
        check(os.name == "nt", "Authenticode verification requires Windows")
        signature(root / EXE, thumbprint)
    files = manifest["payload"]
    check(
        not any(
            n.startswith(("workers/", "resources/voice/", "resources/licenses/voice/"))
            for n in files
        ),
        "Voice must be separate",
    )
    check(REQUIRED.issubset(files), "Incomplete payload")
    check(manifest["version"] == versions()["version"], "Version mismatch")
    check(len(files) == len({p.casefold() for p in files}), "Duplicate files")
    for folder in (stage, installed):
        if not folder:
            continue
        if folder == stage:
            check(
                set(files)
                == {
                    p.relative_to(folder).as_posix()
                    for p in folder.rglob("*")
                    if p.is_file()
                },
                "Unexpected files",
            )
        for name, expected_hash in files.items():
            path = folder / name
            check(
                PureWindowsPath(name).as_posix() == name
                and not name.startswith("/")
                and ".." not in name.split("/")
                and ":" not in name
                and not path.is_symlink(),
                "Invalid path",
            )
            with path.open("rb") as f:
                check(
                    hashlib.file_digest(f, "sha256").hexdigest() == expected_hash,
                    f"Changed {name}",
                )
                if name in BINARIES:
                    if (
                        manifest["target"] == "x86_64-pc-windows-gnu"
                        and os.name != "nt"
                    ):
                        imports = subprocess.check_output(
                            ["objdump", "-p", str(path)], text=True, errors="replace"
                        )
                        for line in imports.splitlines():
                            if "DLL Name:" in line:
                                dll = line.split("DLL Name:", 1)[1].strip().lower()
                                check(
                                    not dll.startswith(
                                        ("libstdc++", "libgcc", "libwinpthread")
                                    ),
                                    f"Unbundled MinGW runtime in {name}: {dll}",
                                )
                    f.seek(0)
                    header = f.read(64)
                    check(header[:2] == b"MZ", "Not a PE file")
                    f.seek(int.from_bytes(header[60:], "little"))
                    machine = 0x14C if name.startswith("x86/") else 0x8664
                    check(
                        f.read(6) == b"PE\0\0" + machine.to_bytes(2, "little"),
                        f"Wrong PE architecture in {name}",
                    )
            if thumbprint and path.suffix.lower() in CODE:
                signature(path, thumbprint)
        if "resources/lexicon/manifest.json" in files:
            manifest_path = folder / "resources/lexicon/manifest.json"
            catalog = json.loads(manifest_path.read_text("utf8"))
            check(
                catalog["layouts"] == files["resources/lexicon/layouts.json"],
                "Layout digest mismatch",
            )
            check(catalog["context"] == files["resources/lexicon/context.bin"], "Context digest mismatch")
            for key, item in catalog["resources"].items():
                check(
                    item["format"] == 3
                    and item["sha256"] == files[f"resources/lexicon/{key}.lex"],
                    "Invalid dictionary",
                )
    if installed:
        check((installed / "Uninstall.exe").is_file(), "Missing NSIS uninstaller")
        if thumbprint:
            signature(installed / "Uninstall.exe", thumbprint)
    print(
        manifest["version"],
        len(files),
        "files OK.",
        "Publisher and timestamps verified."
        if thumbprint
        else "Hash checks only. Publisher not verified.",
    )
    return manifest


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument(
        "--publisher",
        help="Expected certificate thumbprint. Require signed Windows build.",
    )
    parser.add_argument("--stage", type=Path)
    parser.add_argument(
        "--installed",
        type=Path,
        help="Also compare the NSIS installation against the manifest.",
    )
    args = parser.parse_args()
    if args.publisher is not None and not args.publisher.strip():
        parser.error("Expected a non-empty certificate thumbprint")
    verify(args.directory, args.publisher, args.installed, args.stage)
