"""Build once and promote the exact signed release files. No side effects on import."""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tarfile
from windows.release.version import versions, parse_tag

ROOT = Path(__file__).resolve().parents[1]
VERSION = versions()["version"]
TAG = "v" + VERSION
CHANNEL = "beta" if parse_tag(TAG)[1] else "latest"
LINUX = f"InkFlow-{VERSION}-Ubuntu26.04-x86_64.tar.gz"
WIN = f"InkFlow-{VERSION}-Windows11-x64"
EXE = WIN + "-Setup.exe"
FILES = (LINUX, EXE, "release.json", "release.json.sig", "SHA256SUMS")


def require(ok, why):
    if not ok:
        raise SystemExit(why)


def digest(p, algo="sha256"):
    with p.open("rb") as f:
        return hashlib.file_digest(f, algo).hexdigest()


def run(*args, **kwargs):
    return subprocess.check_output(args, text=True, **kwargs).strip()


def version_check(tag):
    require(tag == TAG, "Tag must exactly match workspace.package.version")
    print(VERSION)


def pack(out, manifest, key, commit):
    # Input is a PEM Ed25519 key held only for the duration of this process.
    raw = out / "release.json"
    raw.write_bytes(
        json.dumps(
            dict(
                schema=1,
                version=VERSION,
                channel=CHANNEL,
                commit=commit,
                assets=manifest,
            ),
            sort_keys=True,
            separators=(",", ":"),
        ).encode()
    )
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        secret = folder / "key"
        secret.write_bytes(key)
        secret.chmod(0o600)
        pub = subprocess.check_output(
            ["openssl", "pkey", "-in", secret, "-pubout", "-outform", "DER"]
        )
        require(
            len(pub) == 44
            and base64.b64encode(pub[-32:]).decode()
            == os.environ["INKFLOW_RELEASE_KEY"],
            "Signing key does not match compiled key",
        )
        run(
            "openssl",
            "pkeyutl",
            "-sign",
            "-rawin",
            "-inkey",
            secret,
            "-in",
            raw,
            "-out",
            out / "release.json.sig",
        )
        secret.unlink()
        package = folder / "npm"
        shutil.copytree(ROOT / "npm", package)
        (package / "release.pub").write_bytes(pub)
        for path in [raw, out / "release.json.sig", ROOT / "LICENSE"]:
            shutil.copyfile(path, package / path.name)
        meta = json.loads((package / "package.json").read_text())
        meta.pop("private")
        meta.update(version=VERSION)
        (package / "package.json").write_text(json.dumps(meta))
        info = json.loads(
            run(
                "npm",
                "pack",
                "--json",
                "--ignore-scripts",
                "--pack-destination",
                out,
                cwd=package,
            )
        )[0]
        require(
            {entry["path"] for entry in info["files"]}
            == {
                "package.json",
                "bin/inkflow.js",
                "LICENSE",
                "release.pub",
                "release.json",
                "release.json.sig",
            },
            "Unexpected npm contents",
        )
        (out / info["filename"]).rename(out / "launcher.tgz")


def bundle(out, commit):
    from windows.release.verify import verify

    win = verify(out)
    if os.getenv("GITHUB_ACTIONS") == "true":
        require(
            win["target"] == "x86_64-pc-windows-msvc", "Official builds require MSVC"
        )
    require(win["version"] == VERSION, "Wrong Windows build")
    publisher = win["publisher_thumbprint"]
    require(
        CHANNEL == "beta" or (publisher and win["signature"] == "authenticode"),
        "Stable requires a signed Setup",
    )
    with tarfile.open(out / LINUX) as tf:
        prefix = LINUX[:-7] + "/"
        names = set(tf.getnames())
        for n in (
            "lib/inkflow-cli",
            "lib/inkflow-ibus",
            "lib/inkflow-panel",
            "lib/libinkflow.so",
            "lib/glibc-hwcaps/x86-64-v3/libinkflow_core.so",
            "skills/inkflow/SKILL.md",
            "sdk/plugin/README.md",
            "SHA256SUMS",
        ):
            require(prefix + n in names, "Incomplete Linux package: " + n)
        for name in ("phonetic", "terms", "radical", "english", "emoji", "traditional"):
            rel = "resources/lexicon/" + name + ".lex"
            require(
                hashlib.file_digest(tf.extractfile(prefix + rel), "sha256").hexdigest()
                == win["payload"][rel],
                "Dictionary mismatch: " + name,
            )
    assets = {}
    for platform, name in (("linux", LINUX), ("windows", EXE)):
        p = out / name
        assets[platform] = dict(
            file=name,
            arch="x86_64",
            size=p.stat().st_size,
            sha256=digest(p),
            publisher=publisher if platform == "windows" else None,
        )
    pack(out, assets, os.environ.pop("INKFLOW_SIGNING_PEM").encode(), commit)
    (out / "SHA256SUMS").write_text(
        "".join(f"{digest(out / n)}  {n}\n" for n in FILES[:-1])
    )
    (out / "candidate.sha256").write_text(
        "".join(f"{digest(out / n)}  {n}\n" for n in (*FILES, "launcher.tgz"))
    )
    print("Candidate:", digest(out / "candidate.sha256"))


def validate(out, commit):
    require(
        digest(out / "candidate.sha256") == os.environ["CANDIDATE_SHA"],
        "Wrong candidate",
    )
    run("sha256sum", "-c", "candidate.sha256", cwd=out)
    m = json.loads((out / "release.json").read_bytes())
    require(
        m["commit"] == commit and m["version"] == VERSION and m["channel"] == CHANNEL,
        "Wrong source",
    )
    require(
        run("git", "rev-parse", "HEAD") == commit
        and run("git", "rev-parse", TAG + "^{commit}") == commit,
        "Tag changed",
    )
    run("git", "merge-base", "--is-ancestor", commit, "origin/main")
    with tarfile.open(out / "launcher.tgz") as tf:
        for name in ["release.json", "release.json.sig"]:
            require(
                tf.extractfile("package/" + name).read() == (out / name).read_bytes(),
                "npm manifest mismatch",
            )
        pub = tf.extractfile("package/release.pub").read()
    require(
        base64.b64encode(pub[-32:]).decode() == os.environ["INKFLOW_RELEASE_KEY"],
        "Wrong key",
    )
    with tempfile.TemporaryDirectory() as tmp:
        p = Path(tmp) / "public"
        p.write_bytes(pub)
        run(
            "openssl",
            "pkeyutl",
            "-verify",
            "-pubin",
            "-keyform",
            "DER",
            "-inkey",
            p,
            "-rawin",
            "-in",
            out / "release.json",
            "-sigfile",
            out / "release.json.sig",
        )


def promotion_check():
    releases = json.loads(
        run(
            "gh",
            "api",
            "--paginate",
            "--slurp",
            "repos/{owner}/{repo}/releases?per_page=100",
        )
    )
    current_version = list(map(int, versions()["fileVersion"].split(".")))
    for page in releases:
        for release in page:
            if release["draft"]:
                continue
            try:
                remote, beta = parse_tag(release["tag_name"])
            except ValueError:
                continue
            if beta == (CHANNEL == "beta"):
                require(
                    list(map(int, remote["fileVersion"].split("."))) <= current_version,
                    "Newer GitHub release already public",
                )
    name = "@inkflow-ime/cli"
    response = subprocess.run(
        ["npm", "view", name, "dist-tags", "--json"], capture_output=True, text=True
    )
    if response.returncode:
        require("E404" in response.stderr, "Cannot check npm registry")
        return
    current = json.loads(response.stdout).get(CHANNEL)
    if current:
        versions_before = parse_tag("v" + current)[0]["fileVersion"]
        require(
            list(map(int, versions_before.split(".")))
            <= list(map(int, versions()["fileVersion"].split("."))),
            "Refusing to move a channel backwards",
        )


def download_links(text):
    start, end = "<!-- downloads:start -->", "<!-- downloads:end -->"
    require(text.count(start) == text.count(end) == 1, "Expected one README download section")
    before, _, tail = text.partition(start)
    block, marker, after = tail.partition(end)
    root = "https://github.com/inkflow-ime/inkflow/releases"
    tags = re.findall(re.escape(root) + r"/tag/([^)]+)\)", block)
    require(marker and len(tags) == 1, "Invalid README release link")
    old = tags[0]

    def order(tag):
        return tuple(map(int, parse_tag(tag)[0]["fileVersion"].split(".")))

    if order(old) > order(TAG):
        return text
    for suffix, name in ((".exe", EXE), (".tar.gz", LINUX)):
        pattern = re.escape(f"{root}/download/{old}/") + r"[^/)\s]+" + re.escape(suffix) + r"(?=\))"
        block, count = re.subn(pattern, f"{root}/download/{TAG}/{name}", block)
        require(count == 1, f"Expected one README download for {suffix}")
    block = block.replace(f"[{old}]({root}/tag/{old})", f"[{TAG}]({root}/tag/{TAG})")
    require(f"[{TAG}]({root}/tag/{TAG})" in block, "Invalid README version label")
    return before + start + block + end + after


def update_readme():
    # Read main, not the tagged checkout. The blob SHA guards concurrent edits.
    path = "repos/{owner}/{repo}/contents/README.md"
    current = json.loads(run("gh", "api", path + "?ref=main"))
    text = base64.b64decode(current["content"]).decode("utf8")
    updated = download_links(text)
    if updated != text:
        payload = dict(
            branch="main",
            sha=current["sha"],
            message=f"docs: update InkFlow downloads to {TAG}",
            content=base64.b64encode(updated.encode("utf8")).decode("ascii"),
        )
        run("gh", "api", "--method", "PUT", path, "--input", "-", input=json.dumps(payload))


def github(out):
    promotion_check()
    result = subprocess.run(
        ["gh", "release", "view", TAG, "--json", "isDraft,isPrerelease,assets"],
        capture_output=True,
        text=True,
    )
    if result.returncode:
        run(
            "gh",
            "release",
            "create",
            TAG,
            "--verify-tag",
            "--draft",
            "--title",
            f"InkFlow {VERSION}",
            "--notes",
            f"Ubuntu 26.04 x64 / Windows 11 x64. [Installation, updates and removal](https://github.com/inkflow-ime/inkflow/blob/{TAG}/docs/INSTALL.md). Verify SHA256SUMS. Windows publisher: "
            + str(
                json.loads((out / "release.json").read_text())["assets"]["windows"][
                    "publisher"
                ]
                or "unsigned preview"
            ),
            *(["--prerelease"] if CHANNEL == "beta" else []),
        )
        state = dict(isDraft=True, assets=[])
    else:
        state = json.loads(result.stdout)
        require(state["isPrerelease"] == (CHANNEL == "beta"), "Wrong release channel")
    existing = {item["name"] for item in state["assets"]}
    require(existing.issubset(FILES), "Unexpected assets")
    for name in FILES:
        if name not in existing:
            require(state["isDraft"], "Refusing to change a published release")
            run("gh", "release", "upload", TAG, out / name)
    for draft in (True, False):
        with tempfile.TemporaryDirectory() as tmp:
            run("gh", "release", "download", TAG, "--dir", tmp)
            for name in FILES:
                require(
                    digest(Path(tmp) / name) == digest(out / name),
                    "Remote asset mismatch",
                )
        if draft and state["isDraft"]:
            run(
                "gh",
                "release",
                "edit",
                TAG,
                "--draft=false",
                "--latest=" + ("false" if CHANNEL == "beta" else "true"),
            )
        else:
            break
    update_readme()


def npm(out):
    promotion_check()
    # A delayed or resumed job must not publish a launcher for a withdrawn release.
    release = json.loads(
        run("gh", "release", "view", TAG, "--json", "isDraft,isPrerelease,assets")
    )
    require(
        not release["isDraft"] and release["isPrerelease"] == (CHANNEL == "beta"),
        "Release not public",
    )
    require(
        {a["name"] for a in release["assets"]} == set(FILES), "Unexpected public assets"
    )
    with tempfile.TemporaryDirectory() as tmp:
        run("gh", "release", "download", TAG, "--dir", tmp)
        for name in FILES:
            require(
                digest(Path(tmp) / name) == digest(out / name), "Remote asset mismatch"
            )
    spec = "@inkflow-ime/cli@" + VERSION
    integrity = (
        "sha512-"
        + base64.b64encode(
            bytes.fromhex(digest(out / "launcher.tgz", "sha512"))
        ).decode()
    )
    result = subprocess.run(
        ["npm", "view", spec, "dist.integrity"], capture_output=True, text=True
    )
    if result.returncode:
        require("E404" in result.stderr, "Registry unavailable")
        run(
            "npm",
            "publish",
            out / "launcher.tgz",
            "--access",
            "public",
            "--tag",
            CHANNEL,
            "--ignore-scripts",
        )
    else:
        require(result.stdout.strip() == integrity, "Conflicting published version")
        if run("npm", "view", "@inkflow-ime/cli", "dist-tags." + CHANNEL) != VERSION:
            run("npm", "dist-tag", "add", spec, CHANNEL)
    require(
        run("npm", "view", spec, "dist.integrity") == integrity
        and run("npm", "view", "@inkflow-ime/cli", "dist-tags." + CHANNEL) == VERSION,
        "Verify npm publication",
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("operation", choices=["version", "bundle", "github", "npm"])
    parser.add_argument("--dir", type=Path, default=ROOT / "build/dist")
    args = parser.parse_args()
    version_check(os.environ.get("RELEASE_TAG") or TAG)
    if args.operation != "version":
        sha = os.environ["RELEASE_SHA"]
        out = args.dir.resolve()
        if args.operation == "bundle":
            bundle(out, sha)
        else:
            require(
                os.getenv("GITHUB_ACTIONS") == "true"
                and os.getenv("GITHUB_REPOSITORY") == "inkflow-ime/inkflow",
                "Protected Actions only",
            )
            validate(out, sha)
            {"github": github, "npm": npm}[args.operation](out)
