"""Read the workspace version without mutating a checkout."""

import json
from pathlib import Path
import re
import tomllib

SOURCE = Path(__file__).resolve().parents[2]
NUMBER = r"(0|[1-9][0-9]{0,4})"
TAG = re.compile(rf"v{NUMBER}\.{NUMBER}\.{NUMBER}(?:-beta\.([1-9][0-9]{{0,4}}))?")


def parse_tag(tag):
    match = TAG.fullmatch(tag)
    if not match:
        raise ValueError("Expected vX.Y.Z or vX.Y.Z-beta.N")
    parts = [int(n) for n in match.groups()[:3]]
    beta = match[4]
    if max(parts) > 65535 or (beta and int(beta) >= 65535):
        raise ValueError("Version exceeds PE limits")
    return {
        "version": tag[1:],
        "fileVersion": ".".join(map(str, [*parts, beta or 65535])),
    }, bool(beta)


def versions():
    return parse_tag(
        "v"
        + tomllib.loads((SOURCE / "Cargo.toml").read_text("utf8"))["workspace"][
            "package"
        ]["version"]
    )[0]


if __name__ == "__main__":
    print(json.dumps(versions()))
