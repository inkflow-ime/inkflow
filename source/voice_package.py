"""Create the optional offline voice runtime from pinned platform outputs."""
import hashlib
import json
from pathlib import Path
import sys
import tomllib
import zipfile

root = Path(__file__).resolve().parents[1]
platform, binaries = sys.argv[1:]
version = tomllib.loads((root / "source/voice/Cargo.toml").read_text("utf8"))["package"]["version"]
build = root / "build" / platform
win = platform == "windows"
workers = "workers" if win else "lib/workers"
output = root / "build/dist" / f"InkFlow-{version}-{platform}-x86_64-Voice.zip"
output.parent.mkdir(exist_ok=True)
files = {}
for tool in ("Voice", "Worker-asr"):
    name = "InkFlow-" + tool + ".exe" if win else "inkflow-" + tool.lower()
    files[f"{workers}/{name}"] = Path(binaries) / name.lower()
for lib in (["sherpa-onnx-c-api.dll", "onnxruntime.dll", "onnxruntime_providers_shared.dll"]
            if win else ["libsherpa-onnx-c-api.so", "libonnxruntime.so"]):
    files[f"{workers}/{lib}"] = build / "voice" / lib
for folder, names in [("voice", ["encoder.int8.onnx", "decoder.onnx", "joiner.int8.onnx", "tokens.txt", "bpe.vocab"]),
                      ("licenses/voice", ["README.md", "X-ASR-Apache-2.0.txt", "ort-1.28.2-notices", "ort-LICENSE", "sherpa-LICENSE"])]:
    for name in names:
        path = f"resources/{folder}/{name}"
        files[path] = build / path
files["resources/licenses/voice/sherpa-deps.txt"] = root / "licenses/sherpa-deps.txt"
manifest = dict(version=version, api=1, arch="x86_64", platform=platform, files={})
tmp = output.with_suffix(".tmp")
with zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as archive:
    for name, src in sorted(files.items()):
        data = src.read_bytes()
        manifest["files"][name] = dict(size=len(data), sha256=hashlib.sha256(data).hexdigest())
        archive.writestr(zipfile.ZipInfo(name), data, zipfile.ZIP_DEFLATED)
    archive.writestr(zipfile.ZipInfo("voice.json"), json.dumps(manifest, sort_keys=True))
tmp.replace(output)
with output.open("rb") as stream:
    print(output, output.stat().st_size, hashlib.file_digest(stream, "sha256").hexdigest())
