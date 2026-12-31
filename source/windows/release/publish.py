"""Version and publish the Windows files produced by this Actions run."""
import argparse
import json
import os
from pathlib import Path
import subprocess

from verify import EXE, PREFIX, ZIP, verify

from version import VERSION_FILE, parse_tag, versions

ASSETS = (EXE, ZIP, f"{PREFIX}-SHA256.txt", f"{PREFIX}-manifest.json")
def release_command(root, tag, repo, run_id):
    version, prerelease = parse_tag(tag)
    manifest = verify(root)
    if (manifest["version"] != version["version"]
            or manifest["target"] != "x86_64-pc-windows-msvc" or manifest["signature"] != "unsigned"):
        raise ValueError("Expected the unsigned MSVC package for this tag")
    import hashlib
    import zipfile
    voice, = root.glob("InkFlow-*-windows-x86_64-Voice.zip")
    with zipfile.ZipFile(voice) as archive:
        info = json.loads(archive.read("voice.json"))
        required = {"workers/" + n for n in ("InkFlow-Voice.exe", "InkFlow-Worker-asr.exe",
                    "sherpa-onnx-c-api.dll", "onnxruntime.dll", "onnxruntime_providers_shared.dll")}
        required.update("resources/voice/" + n for n in ("encoder.int8.onnx", "decoder.onnx",
                        "joiner.int8.onnx", "tokens.txt", "bpe.vocab"))
        required.update("resources/licenses/voice/" + n for n in ("README.md", "X-ASR-Apache-2.0.txt",
                        "ort-1.28.2-notices", "ort-LICENSE", "sherpa-LICENSE", "sherpa-deps.txt"))
        if (info["platform"] != "windows" or set(info["files"]) != required
                or len(archive.namelist()) != len(required) + 1
                or set(archive.namelist()) != required | {"voice.json"}):
            raise ValueError("Invalid Windows voice package")
        for name, meta in info["files"].items():
            with archive.open(name) as f:
                if hashlib.file_digest(f,"sha256").hexdigest() != meta["sha256"]:
                    raise ValueError(name)
    with voice.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    url = f"https://github.com/{repo}"
    kind = "预发布版" if prerelease else "正式版"
    notes = f"""**[下载 Windows 11 x64 安装包]({url}/releases/download/{tag}/{EXE})**

本次构建**未签名**，Windows 可能提示发布者未知。建议先在可还原的环境中测试。
[构建与打包]({url}/actions/runs/{run_id}) 在 Windows Server 上执行，Windows 11 真实应用中的输入体验仍需实机验证。

1. 确认已添加中文（简体，中国）语言，先卸载旧版 InkFlow。
2. 以管理员权限运行 `{EXE}`，安装后从开始菜单打开 InkFlow。
3. 按 **Win + 空格** 切换输入法，在记事本中输入 `nihao` 并按空格，检查能否提交“你好”。

可选未签名语音包 {voice.name} 的 SHA-256 为 {digest}。

安装包 SHA-256 为 `{manifest["sha256"][EXE]}`。

[安装与测试指南]({url}/blob/{tag}/source/windows/README.md) · [反馈问题]({url}/issues)
"""
    command = ["gh", "release", "create", tag, "--repo", repo, "--verify-tag",
               "--title", f"InkFlow {version['version']} · Windows 11 x64 {kind}", "--notes", notes]
    if prerelease:
        command.extend(["--prerelease", "--latest=false"])
    return command + [str(root / name) for name in ASSETS] + [str(voice)]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=("prepare", "check", "publish"))
    parser.add_argument("directory", nargs="?", type=Path)
    args = parser.parse_args()
    tag_push = os.getenv("GITHUB_EVENT_NAME") == "push" and os.getenv("GITHUB_REF_TYPE") == "tag"
    if tag_push:
        tag = os.environ["GITHUB_REF_NAME"]
    elif args.action == "check":
        tag = "v" + versions()["version"]
    else:
        parser.error("Only a tag push can set the build version or publish a release")
    if args.action == "prepare":
        version, _ = parse_tag(tag)
        VERSION_FILE.write_text(json.dumps({"version": version["version"]}, indent=2) + "\n", encoding="utf-8")
        print(version)
        return
    if not args.directory:
        parser.error("A package directory is required")
    repo = os.environ["GITHUB_REPOSITORY"]
    command = release_command(args.directory, tag, repo, os.environ["GITHUB_RUN_ID"])
    if args.action == "check":
        print(command[command.index("--notes") + 1])
        return
    # Resolve lightweight and annotated tags to the commit before publishing.
    commit = subprocess.check_output(
        ["gh", "api", f"repos/{repo}/commits/refs/tags/{tag}", "--jq", ".sha"], text=True)
    if commit.strip() != os.environ["GITHUB_SHA"]:
        raise RuntimeError("The tag no longer points to the build commit")
    subprocess.run(command, check=True)


if __name__ == "__main__":
    main()
