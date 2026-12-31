# 源码与构建

在仓库根目录执行。构建不会安装或注册输入法。

| 平台 | 入口 | 说明 |
| --- | --- | --- |
| Linux x86_64 | `bash build.sh` | [依赖、局部编译和缓存](linux/README.md#从源码重新构建) |
| Windows 11 x64 | `./build.ps1` | [MSVC 构建](windows/README.md#从源码构建) · [签名与验收](https://github.com/inkflow-ime/inkflow/blob/main/source/windows/release/README.md) |

中间产物在 `build/linux/` 和 `build/windows/`，安装包在 `build/dist/`。Linux 版本取自 [Cargo.toml](Cargo.toml)，Windows 取自版本标签或 `windows/version.json`。

## 模块

| 入口 | 职责 |
| --- | --- |
| [Linux](linux/) · [Windows](windows/README.md) | 系统输入、焦点、光标、实际写入和安装 |
| [基座](core/src/session.rs) · [学习](core/src/learning.rs) | 平台接口、配置、任务和存储 |
| [统一引擎](engine/src/lib.rs) · [方案](../sdk/scheme/README.md) | 组合、选词、上屏计划、内置算法与受限方案脚本 |
| [项目数据](project-data/) · [插件客户端](plugin-client/) · [宿主](plugins/) · [服务](services/) | 项目声明、进程与任务生命周期、脚本执行、异步服务 |
| [界面](ui/) · [字体](rune-fonts/) | Rune 面板、窗口、渲染和字体扩展 |
| [音效](sound/) · [语音](voice/README.md) | 播放、录音和本地识别 |
| [桌面管理](desktop/) | CLI、配置管理和项目发布 |
| [共享协议](bindings/spec/) | C、Rust、TypeScript 和 GNOME 绑定的生成输入 |

改协议后运行 `python3 source/bindings/generate.py`，不要手改生成文件。详见[运行架构](../docs/ARCHITECTURE.md)。

## 随包资源

[依赖清单](pins.json)固定工具链、Rune、PsychoScript、词库和模型。[准备程序](prepare.py)连接共享源码缓存，[资源脚本](engine.py)准备各平台的 `resources/`。

- `lexicon/` 由 [prepare_lexicon.py](engine/prepare_lexicon.py) 从雾凇拼音和 OpenCC 的锁定归档生成。[Rust 编译器](lexicon/src/compiler.rs) 与 CLI 共用，主表用 `INKLEX03`，布局和缩写独立写入 `layouts.json`（版本 1）。升级时须同步构建核心与词典，整体替换资源目录，禁止就地改写已映射的 `*.lex`。
- [主题清单](themes.txt)首项为工坊。插件宿主独立编译，功能插件用公开 CLI 单独发布。
- 语音包单独构建，Linux 用 `bash source/linux/build.sh voice`，Windows 用 `./build.ps1 -Voice`。产物在 build/dist，包含录音和识别程序、模型、动态库及许可。

发布时保留[许可声明](../NOTICE.md)和对应源码。Linux 源码在发布包根目录，Windows 在 `licenses/InkFlow-source.zip`。打包按目标平台从 Cargo 锁定依赖收集许可，缺少文本时停止。升级预编译库或资源需重新核对上游授权及内嵌依赖。

## 配置与 CLI

CLI 使用 [Operations](desktop/src/operations.rs)。[发布逻辑](desktop/src/publication.rs)维护 `runtime.conf` 和版本化对象。用户配置需经校验和冲突检查，勿直接编辑运行快照。

Linux 配置目录为 `${XDG_DATA_HOME:-$HOME/.local/share}/inkflow-studio`，Windows 为 `%LOCALAPPDATA%\InkFlow\studio`。管理入口、预览和撤销见 [Agent CLI](../docs/AI.md)。
