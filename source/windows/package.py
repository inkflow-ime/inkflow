"""Stage and verify the Windows x64 package, with the same pinned resources as Linux."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(HERE.parent))
from engine import copy_themes, notices  # noqa: E402
from release.version import versions  # noqa: E402
from release.verify import BINARIES, ZIP_ONLY  # noqa: E402


VERSION_INFO = versions()
VERSION = VERSION_INFO["version"]
FILEVERSION = VERSION_INFO["fileVersion"]
PREFIX = "InkFlow-Windows11-x64"
SIGN_SCRIPT = HERE / "release/Sign.ps1"


def digest(file):
    with file.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def signing_command():
    return ["powershell.exe", "-NoProfile", "-NonInteractive", "-File", str(SIGN_SCRIPT)]


def sign(path):
    subprocess.run([*signing_command(), "-Path", str(path)], check=True)


def installer(stage: Path, signer=None) -> Path:
    compiler = shutil.which("makensis")
    if not compiler:
        for key in ("ProgramFiles(x86)", "ProgramFiles"):
            path = Path(os.environ.get(key, "")) / "NSIS" / "makensis.exe"
            if path.is_file():
                compiler = str(path)
                break
    if not compiler:
        raise RuntimeError("Install NSIS 3 with the Simplified Chinese language files.")
    # Only remove known payload files. Leave user additions and data intact.
    remove = stage.parent / "remove.nsh"
    with remove.open("w", encoding="utf-8-sig") as f:
        for item in sorted(stage.rglob("*"), reverse=True):
            rel = item.relative_to(stage)
            if rel.as_posix() in ZIP_ONLY:
                continue
            name = str(rel).replace("/", "\\").replace("$", "$$")
            verb = "RMDir" if item.is_dir() else "Delete /REBOOTOK"
            print(f'{verb} "$INSTDIR\\{name}"', file=f)
    result = stage.parent / f"{PREFIX}-Setup.exe"
    flag = "/" if os.name == "nt" else "-"
    signing = [f"{flag}DSIGN_UNINSTALL={signer}"] if signer else []
    subprocess.run([compiler, flag+"V2", *signing, f"{flag}DVERSION={VERSION}",
                    f"{flag}DFILEVERSION={FILEVERSION}", f"{flag}DSTAGE={stage}", f"{flag}DOUTPUT={result}",
                    f"{flag}DREMOVE={remove}", str(HERE / "installer/InkFlow.nsi")], check=True)
    return result


def source_archive(stage):
    """Include the build inputs from this tree, even without a Git checkout."""
    with tempfile.TemporaryDirectory(dir=stage.parent) as tmp:
        src = Path(tmp)
        copy_themes(src)
        paths = [
            "build.ps1", "LICENSE", "NOTICE.md", "app/shortcuts.conf", "app/assets/inkflow.svg",
            "source/Cargo.*", "source/*.py", "source/pins.json",
            "source/themes.txt", "source/README.md", "licenses/renderer/*",
            "licenses/rust-extra/*", "licenses/CC0-1.0.txt",
            "sdk/LICENSE", "sdk/*.json", "sdk/*.ts", "sdk/*.tsx", "sdk/*.txt", "sdk/*.md",
            "sdk/*/*.tsv", "sdk/*/*.vim", "sdk/*/*.json", "sdk/*/*.h", "sdk/*/*.md",
            "sdk/*/LICENSE", "sdk/plugin/examples/LICENSE", "sdk/*/*.rs", "sdk/*/*.tsx", "sdk/plugin/examples/*.json",
            "source/bindings/generate.py", "source/bindings/spec/*", "source/bindings/generated/*",
            "source/bindings/tools/Cargo.*", "source/bindings/tools/src/*.rs",
            "source/engine/probe.cpp","source/engine/prepare_lexicon.py","source/engine/schemes.json","source/engine/terms.txt", "source/rune-fonts/*.rs",
            "source/voice/bpe.vocab", "licenses/sherpa-deps.txt",
            "source/voice/recognizer.c", "source/voice/windows.cpp", "source/voice/README.md",
            "source/desktop/build.rs", "source/desktop/src/routing.cpp", "source/desktop/src/registry.json", "source/desktop/src/locale.json",
            "source/services/src/native.js", "source/windows/Cargo.*", "source/windows/*.py",
            "source/windows/artifacts.json", "source/windows/version.json", "source/windows/build.ps1",
            "source/windows/CMakeLists.txt", "source/windows/README.md", "source/windows/tsf/tip.def",
            "source/windows/tray/inkflow.*", "source/windows/third_party/windinput/*",
            "source/windows/installer/*.ps1", "source/windows/installer/*.nsi",
            "source/windows/release/README.md", "source/ui/examples/*.rs",
            "source/windows/release/*.ps1", "source/windows/release/*.py",
        ]
        for ext in ("rs", "h", "cpp"):
            paths.append(f"source/windows/*/*.{ext}")
        for module in ("lexicon","engine","core", "desktop", "plugin-client", "plugins", "project-data",
                       "services", "sound", "ui", "voice"):
            paths.extend(f"source/{module}/{pattern}" for pattern in
                         ("Cargo.toml", "*.rs", "*.h", "src/*.rs", "src/*/*.rs"))
        with zipfile.ZipFile(stage / "licenses/InkFlow-source.zip", "w",
                             zipfile.ZIP_DEFLATED, strict_timestamps=False) as bundle:
            for file in sorted({p for pattern in paths for p in ROOT.glob(pattern)}):
                if file.is_file():
                    if file.resolve() != file.absolute():
                        raise ValueError(f"Unexpected source link: {file}")
                    bundle.write(file, file.relative_to(ROOT))
            for file in sorted(src.rglob("*")):
                if file.is_file():
                    bundle.write(file, file.relative_to(src))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binaries", type=Path)
    parser.add_argument("target", choices=["x86_64-pc-windows-msvc", "x86_64-pc-windows-gnu"])
    parser.add_argument("--sign", action="store_true")
    args = parser.parse_args()
    if args.sign:
        if os.name != "nt" or args.target != "x86_64-pc-windows-msvc":
            parser.error("Signed candidates require the Windows MSVC build")
        subprocess.run(signing_command(), check=True)
    out = ROOT / "build/dist"
    if args.sign:
        out = out / "signed" / VERSION
    out.mkdir(parents=True, exist_ok=True)
    name = f"{PREFIX}-Preview"
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        stage = Path(tmp) / name
        stage.mkdir()
        for filename in sorted(BINARIES):
            (stage / filename).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(args.binaries / filename, stage / filename)
        for filename in (*ZIP_ONLY, "Start.ps1"):
            shutil.copyfile(HERE / "installer" / filename, stage / filename)
        shutil.copyfile(HERE / "README.md", stage / "README.md")
        data = stage / "resources"
        data.mkdir()
        if json.loads((ROOT/"source/engine/schemes.json").read_text("utf8"))["layouts"]:
            shutil.copytree(ROOT / "build/windows/resources/lexicon", data / "lexicon")
        shutil.copytree(ROOT / "sdk/scheme", stage / "sdk/scheme")
        shutil.copytree(ROOT / "sdk/editor", stage / "sdk/editor")
        shutil.copytree(ROOT / "sdk/plugin/examples", stage / "sdk/plugin/examples")
        for rel in (
            "LICENSE", "README.md", "ui/README.md", "ui/eclipse.json", "ui/LICENSE", "celadon/LICENSE", "rescue/LICENSE", "plugin/README.md",
            "native.json", "shader.json", "example.tsx.txt", "graphics.ts", "sdk.tsx", "types.d.ts",
            "tsconfig.json", "celadon/index.tsx", "celadon/manifest.json",
        ):
            dst = stage / "sdk" / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / "sdk" / rel, dst)
        (stage / "source").mkdir()
        shutil.copyfile(ROOT / "source/pins.json", stage / "source/pins.json")
        copy_themes(stage)
        shutil.copytree(ROOT / "licenses/renderer", stage / "licenses/renderer")
        for name in ("LICENSE", "NOTICE.md", "licenses/CC0-1.0.txt"):
            shutil.copyfile(ROOT / name, stage / name)
        source_archive(stage)
        (stage / "licenses/windinput").mkdir()
        for notice in ("LICENSE", "README.md"):
            shutil.copy(HERE / "third_party/windinput" / notice, stage / "licenses/windinput")
        notices(stage / "licenses/rust", target=args.target, windows=True)
        shutil.copy(ROOT / stage / "licenses")
        # Both manual installation scripts use the same staged file list.
        files = sorted(p.relative_to(stage).as_posix() for p in stage.rglob("*")
                       if p.is_file() and p.relative_to(stage).as_posix() not in ZIP_ONLY)
        inventory = "@(" + ", ".join("'" + f.replace("'", "''") + "'" for f in files) + ")"
        for name in ZIP_ONLY:
            script = stage / name
            body = script.read_text("utf8")
            if body.count("@() # PACKAGE_FILES") != 1:
                raise ValueError("Missing installation manifest marker")
            script.write_text(body.replace("@() # PACKAGE_FILES", inventory), "utf-8-sig")
        if args.sign:
            for file in sorted(stage.rglob("*")):
                if file.suffix.lower() in (".dll", ".exe", ".ps1"):
                    sign(file)
        payload = {f.relative_to(stage).as_posix(): digest(f)
                   for f in sorted(stage.rglob("*")) if f.is_file()}
        # Vendored notices may carry a normalized Unix epoch, earlier than ZIP permits.
        archive = stage.with_suffix(".zip")
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, strict_timestamps=False) as bundle:
            for file in sorted(stage.rglob("*")):
                if file.is_file():
                    bundle.write(file, file.relative_to(tmp))
        command = subprocess.list2cmdline([*signing_command(), "-Uninstaller", "-Path"]) if args.sign else None
        setup = installer(stage, command)
        if args.sign:
            sign(setup)
        hashes = {file.name: digest(file) for file in (setup, archive)}
        manifest = stage.parent / f"{PREFIX}-manifest.json"
        manifest.write_text(json.dumps({
            "version": VERSION, "target": args.target,
            "signature": "authenticode" if args.sign else "unsigned",
            "publisher_thumbprint": os.getenv("INKFLOW_SIGN_THUMBPRINT") if args.sign else None,
            "sha256": hashes, "payload": payload,
        }, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        sums = stage.parent / f"{PREFIX}-SHA256.txt"
        sums.write_text("".join(f"{value}  {name}\n" for name, value in hashes.items()),
                        encoding="ascii", newline="\n")
        verify = [sys.executable, "-B", str(HERE / "release/verify.py"), tmp]
        if args.sign:
            verify.extend(["--publisher", os.environ["INKFLOW_SIGN_THUMBPRINT"]])
        subprocess.run(verify, check=True)
        for artifact in (setup, archive, manifest, sums):
            artifact.replace(out / artifact.name)
            print(out / artifact.name)
        print(sums.name, hashes)


if __name__ == "__main__":
    main()
