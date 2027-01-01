# Linux 构建

[安装与卸载](../../docs/INSTALL.md) · [故障排查](../../docs/TROUBLESHOOTING.md)

Linux 发布包根目录包含[许可声明](../../NOTICE.md)和对应源码。

## 从源码重新构建

GitHub 的 **Download ZIP** 只提供源码。首次构建会联网下载 OpenCC、雾凇拼音词库、Rune 和编译依赖。

```bash
sudo apt install git curl build-essential binutils pkg-config libasound2-dev libxkbcommon-dev libxcb1-dev libfcitx5core-dev fcitx5-modules-dev libibus-1.0-dev
command -v rustup >/dev/null || sudo apt install rustup

git clone https://github.com/inkflow-ime/inkflow.git
cd inkflow
rust=$(python3 -c 'import json; print(json.load(open("source/pins.json"))["rust"])')
rustup toolchain install "$rust" --profile minimal --component rustfmt
bash build.sh
```

从仓库根目录执行。Python 3.12+，需 C++20 和 util-linux。局部开发构建可跳过 IBus。完整发布包缺少任一前端时停止。

| 命令 | 输出 |
| --- | --- |
| `bash build.sh` | 完整构建，更新 `build/linux/lib/` 和资源，生成 `build/dist/InkFlow-<版本>-Ubuntu26.04-x86_64.tar.gz` |
| `bash source/linux/build.sh plugin` | 输入核心、引擎接入、插件宿主和前端 |
| `bash source/linux/build.sh ui` | 面板和 CLI |
| `bash source/linux/build.sh voice` | 仅构建可选语音 ZIP |

局部编译只更新 `build/linux/stage/`。完整构建后可用 `build/linux/lib/inkflow-panel --check workshop` 试排主题。安装包在解压目录内提供 `lib/`、`resources/` 和安装脚本。

## 构建缓存

缓存默认在 `${XDG_CACHE_HOME:-$HOME/.cache}/inkflow-build`。用 `INKFLOW_BUILD_CACHE` 指定绝对路径，`INKFLOW_JOBS` 控制并发。可选的 `bash source/linux/cache.sh install` 安装 Kache 和 cargo-sweep。用 `status` 查看状态、`plan` 预览、`prune` 回收。

## 仓库构建与绑定维护

`source/engine.py` 优先读取仓库 `.cache/archives/` 中的 转换表、词库和语音资源，缺少时查找统一缓存中的 `archives/`，再按需下载并校验。[pins.json](../pins.json) 记录了文件名和校验值。`source/prepare.py` 复用统一缓存中的 `sources/`。若要首次离线准备 Rune 和 PsychoScript，请把 `rune.tar.gz` 和 `psychoscript.tar.gz` 一起放到仓库的 `.cache/archives/`。

工具链、系统依赖、Cargo 依赖及上述资源备齐后，可运行 `CARGO_NET_OFFLINE=true bash build.sh`。该变量只控制 Cargo 联网，缺少的外部资源仍可能由 Python 脚本下载。

以下命令从仓库根目录执行。生成器依赖 [固定版本的 Rust](../pins.json) 工具链中的 rustfmt。检查不会修改已提交的 SDK 文件。

```bash
(
  source source/linux/cache.sh
  inkflow_lock_cache
  inkflow_prepare
  python3 source/bindings/generate.py --scan source/rune --check
)
```

扫描工具将 Rune 的当前接口与 `source/bindings/spec/upstream.json` 对比。核对接口和 `spec/policy.json` 的导出范围后，运行 `python3 source/bindings/generate.py` 更新 Rust 绘图绑定、TS 类型、示例和[绘图接口表](../bindings/generated/API.md)。候选词宿主节点由 `ui/src/join.rs` 实现，类型放在 `spec/jsx.in` 中。可独立修改输入法主题，无需运行生成器。

## 更新桌面程序、CLI

安装目录默认为 `${XDG_DATA_HOME:-$HOME/.local/share}/inkflow`。CLI 和输入法工作进程各自加载程序文件，升级后的生效时机不同。

| 入口 | 从安装目录加载 | 更新后何时生效 |
| --- | --- | --- |
| Fcitx5 | `lib/libinkflow.so`、`lib/libinkflow_core.so`（安装时按加载器能力选择通用版或 x86-64-v3） | Fcitx5 重启后重新加载。面板由 Fcitx5 按需启动，插件进程由后台客户端管理 |
| CLI | `inkflow` 指向 `lib/inkflow-cli` | 下一次执行命令时加载。安装目录之外能否直接使用 `inkflow` 取决于本机 PATH |
