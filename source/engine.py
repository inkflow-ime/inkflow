"""Prepare pinned lexicon and offline voice resources or collect Rust notices."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request

from build_paths import CACHE as BUILD_CACHE, LOCAL_ARCHIVES, PINS as BUILD, ROOT

CACHE = BUILD_CACHE / "archives"


def archive(name, digest, url):
    CACHE.mkdir(parents=True, exist_ok=True)
    local = LOCAL_ARCHIVES / name
    if local.is_file():
        verify(local, digest)
        return local
    cached = CACHE / name
    if not cached.is_file():
        print("Fetching", url, flush=True)
        with tempfile.TemporaryDirectory(dir=CACHE) as tmp:
            staging = Path(tmp) / name
            with (
                urllib.request.urlopen(url, timeout=180) as stream,
                staging.open("wb") as out,
            ):
                shutil.copyfileobj(stream, out)
            verify(staging, digest)
            staging.replace(cached)
    else:
        verify(cached, digest)
    return cached


def verify(path, digest):
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != digest:
            raise SystemExit(f"SHA-256 mismatch for {path}")


def prepare_voice(platform):
    """Stage only the CPU C API, model files and redistributable notices."""
    CACHE.mkdir(parents=True, exist_ok=True)
    spec = BUILD["voice"]
    build = ROOT / "build" / platform / "voice"
    model = ROOT / "build" / platform / "resources/voice"
    notices = ROOT / "build" / platform / "resources/licenses/voice"
    for path in (build, model, notices):
        path.mkdir(parents=True, exist_ok=True)
    vocab = ROOT / "source/voice/bpe.vocab"
    verify(vocab, spec["vocab_sha256"])
    shutil.copyfile(vocab, model / "bpe.vocab")
    for name, (path, sha) in spec["files"].items():
        src = archive("voice-" + name, sha, "https://raw.githubusercontent.com/" + path)
        folder = build if name == "c-api.h" else notices
        shutil.copyfile(src, folder / name)
    shutil.copyfile(ROOT / "source/voice/README.md", notices / "README.md")
    shutil.copyfile(ROOT / "sdk/LICENSE", notices / "X-ASR-Apache-2.0.txt")
    release = "https://github.com/k2-fsa/sherpa-onnx/releases/download"
    target, digest = spec["runtime"][platform]
    version = "v" + spec["sherpa"]
    runtime = f"sherpa-onnx-{version}-{target}-no-tts-lib.tar.bz2"
    libs = (["sherpa-onnx-c-api.dll", "sherpa-onnx-c-api.lib", "onnxruntime.dll",
             "onnxruntime_providers_shared.dll"] if platform == "windows"
            else ["libsherpa-onnx-c-api.so", "libonnxruntime.so"])
    for tag, name, sha, folder, prefix, files in [
        (version, runtime, digest, build, "lib/", libs),
        ("asr-models", spec["model"], spec["sha256"], model, "",
         ["encoder.int8.onnx", "decoder.onnx", "joiner.int8.onnx", "tokens.txt"]),
    ]:
        src = archive(name, sha, f"{release}/{tag}/{name}")
        base = name.removesuffix(".tar.bz2") + "/" + prefix
        wanted = {base + filename: folder / filename for filename in files}
        with tarfile.open(src, "r|bz2") as tar:
            for member in tar:
                if member.name in wanted and member.isfile():
                    with tar.extractfile(member) as data, wanted.pop(member.name).open("wb") as out:
                        shutil.copyfileobj(data, out)
        if wanted:
            raise RuntimeError(f"Missing voice assets in {name}: {list(wanted)}")


def copy_themes(dest):
    """Ship only stock themes, their source modules and declared assets."""
    (dest / "themes").mkdir(exist_ok=True)
    shutil.copyfile(ROOT / "themes/LICENSE", dest / "themes/LICENSE")
    for name in (ROOT / "source/themes.txt").read_text("utf8").splitlines():
        src = ROOT / "themes" / name
        out = dest / "themes" / name
        out.mkdir(parents=True)
        manifest = src / "manifest.json"
        shutil.copyfile(manifest, out / manifest.name)
        for module in src.iterdir():
            if module.suffix in (".js", ".jsx", ".ts", ".tsx", ".wgsl") and not module.name.endswith(".d.ts"):
                shutil.copyfile(module, out / module.name)
        for image in json.loads(manifest.read_text("utf8")).get("assets", []):
            if Path(image).name != image or not image.endswith(".png"):
                raise ValueError("Invalid theme asset")
            (out / "assets").mkdir(exist_ok=True)
            shutil.copyfile(src / "assets" / image, out / "assets" / image)


def copy_public(dest):
    copy_themes(dest)
    for rel in ("sdk", "skills/inkflow"):
        src = ROOT / rel
        for path in src.rglob("*"):
            if any(x in ("node_modules", "target", "__pycache__") or x.startswith(".") for x in path.relative_to(src).parts):
                continue
            if path.is_symlink():
                raise ValueError(f"Unsafe source: {path}")
            if path.is_file() and (path.name == "LICENSE" or path.suffix in {".json", ".lock", ".md", ".py", ".rs", ".toml", ".ts", ".tsx", ".tsv", ".txt", ".vim", ".yaml"}):
                output = dest / path.relative_to(ROOT)
                output.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, output)


def main():
    CACHE.mkdir(parents=True, exist_ok=True)
    platform = "windows" if os.name=="nt" else "linux"
    if json.loads((ROOT/"source/engine/schemes.json").read_text("utf8"))["layouts"]:
        subprocess.run([sys.executable,"-B",str(ROOT/"source/engine/prepare_lexicon.py"),
                    str(ROOT/"build"/platform/"resources/lexicon")],check=True)



def notices(dest, target="x86_64-unknown-linux-gnu", windows=False):
    """Use the locked native dependency graph, not a prebuilt library's credits."""
    def packages(manifest, *features):
        graph = json.loads(subprocess.check_output([
            "cargo", "+" + BUILD["rust"], "metadata", *features, "--format-version", "1",
            "--locked", "--offline", "--filter-platform", target,
            "--manifest-path", str(ROOT / manifest),
        ]))
        return {p["id"]: p for p in graph["packages"] if p["id"] not in graph["workspace_members"]}

    deps = packages("source/Cargo.toml")
    if windows:
        deps.update(packages("source/windows/Cargo.toml", "--features", "panel"))
    dest.mkdir(parents=True)
    index = []
    for package in deps.values():
        name, version = package["name"], package["version"]
        if not package["source"] and name.startswith("inkflow-"):
            continue
        source = Path(package["manifest_path"]).parent
        url = (
            f"https://crates.io/crates/{name}/{version}"
            if package["source"]
            else "see source/pins.json or installed licenses/pins.json"
        )
        index.append(f"{name} {version}   {package['license']}   {url}")
        folder = dest / f"{name}-{version}"
        folder.mkdir()
        for item in source.rglob("*"):
            if item.name.lower().startswith(
                ("license", "copying", "notice", "copyright", "third_party", "unlicense", "ofl")
            ) and item.is_file():
                output = folder / item.relative_to(source)
                output.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(item, output)
        if package["license_file"]:
            item = source / package["license_file"]
            shutil.copy2(item, folder / item.name)
        if not package["source"]:
            if name.startswith("psychoscript"):
                project = "PsychoScript"
            elif name.startswith("rune") or name == "procwatch":
                project = "Rune"
            else:
                raise ValueError(f"Unknown local dependency: {name}")
            shutil.copy2(ROOT / f"licenses/renderer/{project}-LICENSE", folder)
        if not any(item.is_file() for item in folder.iterdir()):
            # These crate archives omit the text provided by their upstream project.
            if (name, version) == ("yaml-rust2", "0.10.4"):
                notice = ROOT / "sdk/LICENSE"
            else:
                project = "oxc" if name.startswith("oxc_") else name
                notice = ROOT / f"licenses/rust-extra/{project}-{version}.txt"
            shutil.copy2(notice, folder / "LICENSE")
    (dest / "SOURCE.txt").write_text(
        "InkFlow | Rust packages, licenses and corresponding source\n"
        "Target metadata includes build dependencies. Rune font changes: source/rune-fonts/.\n"
        "See licenses/renderer for font notices. self_cell and yaml-rust2: Apache-2.0.\n\n"
        + "\n".join(sorted(index))
        + "\n",
        encoding="utf-8",
    )


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--notices":
        notices(Path(sys.argv[2]))
    else:
        main()
