"""One Windows release tag determines the package and PE versions."""
import json
from pathlib import Path
import re

VERSION_FILE = Path(__file__).resolve().parents[1] / "version.json"
NUMBER = r"(?:0|[1-9][0-9]*)"
IDENTIFIERS = r"[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*"
TAG = re.compile(rf"v({NUMBER}\.{NUMBER}\.{NUMBER})(?:-({IDENTIFIERS}))?(?:\+{IDENTIFIERS})?")


def parse_tag(tag):
    match = TAG.fullmatch(tag)
    if not match:
        raise ValueError(f"Expected a version tag such as v1.2.3 or v1.2.3-rc.1, got {tag!r}")
    core, suffix = match.groups()
    parts = suffix.split(".") if suffix else []
    if any(p.isdigit() and len(p) > 1 and p.startswith("0") for p in parts):
        raise ValueError("Numeric prerelease identifiers cannot have leading zeros")
    revision = parts[-1] if parts and parts[-1].isdigit() else "0"
    file_version = f"{core}.{revision}"
    if any(int(n) > 65535 for n in file_version.split(".")):
        raise ValueError("Windows file version components must be in 0..65535")
    return {"version": tag[1:], "fileVersion": file_version}, bool(suffix)


def versions():
    tag = "v" + json.loads(VERSION_FILE.read_text(encoding="utf-8"))["version"]
    return parse_tag(tag)[0]


if __name__ == "__main__":
    print(json.dumps(versions()))
