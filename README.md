<p align="center"><img src="app/assets/inkflow.svg" width="72" alt=""></p>

# InkFlow

<!-- downloads:start -->
[![下载 Windows 11 x64 安装包（EXE）](https://img.shields.io/badge/Windows_11-%E4%B8%8B%E8%BD%BD_EXE-0078D4?style=for-the-badge)](https://github.com/inkflow-ime/inkflow/releases/download/v0.1.0-beta.1/InkFlow-0.1.0-beta.1-Windows11-x64-Setup.exe)
[![下载 Ubuntu 26.04 x86_64 安装包（tar.gz）](https://img.shields.io/badge/Ubuntu_26.04-%E4%B8%8B%E8%BD%BD_tar.gz-E95420?style=for-the-badge&logo=ubuntu&logoColor=white)](https://github.com/inkflow-ime/inkflow/releases/download/v0.1.0-beta.1/InkFlow-0.1.0-beta.1-Ubuntu26.04-x86_64.tar.gz)

[v0.1.0-beta.1](https://github.com/inkflow-ime/inkflow/releases/tag/v0.1.0-beta.1) · [全部版本](https://github.com/inkflow-ime/inkflow/releases) · [安装指南](docs/INSTALL.md)
<!-- downloads:end -->

InkFlow 是一款可编程的中文输入法，支持离线全拼、五种双拼和独立安装的码表与转写方案。外部 Agent 可通过 CLI 创建和管理方案、主题与插件。

基础包包含输入引擎、基础词典、Rune 面板、11 款主题、插件宿主和 CLI。默认使用全拼和工坊主题。功能插件、语音和额外模型[按需安装](docs/AI.md#独立作品)。

![工坊、山眠、蛾月和末班车候选窗](docs/assets/collection.png)

## 开始使用

请先确认系统要求，再选择下载安装包或使用 npx 安装。

- **Ubuntu 26.04 x86_64** · 推荐 [Fcitx5](docs/INSTALL.md#fcitx5)，也可选 [IBus 预览版](docs/INSTALL.md#ibus)。
- **[Windows 11 x64](docs/INSTALL.md#windows)** · 安装包未签名，尚未完成实机验收。

| 操作 | [GitHub Release](https://github.com/inkflow-ime/inkflow/releases) | [npx](https://www.npmjs.com/package/@inkflow-ime/cli)（Node.js 22.14+） |
| --- | --- | --- |
| 安装 | Ubuntu 解压后运行 `bash install.sh`，Windows 双击 Setup.exe | `npx --yes @inkflow-ime/cli@beta install` |
| 更新 | 下载新版安装包，再次运行安装程序 | `npx --yes @inkflow-ime/cli@beta update` |
| 卸载 | Ubuntu 在解压目录运行 `bash uninstall.sh`，Windows 在“已安装的应用”中卸载 | `npx --yes @inkflow-ime/cli@beta uninstall` |

两种方式可混用。IBus 初装需追加 `--ibus`。默认自动下载更新，确认后安装。卸载保留个人数据。

[安装指南](docs/INSTALL.md) · [日常使用](docs/GUIDE.md) · [个性化](docs/CUSTOMIZATION.md) · [Agent Skill](skills/inkflow/SKILL.md) · [Agent CLI](docs/AI.md) · [排查问题](docs/TROUBLESHOOTING.md)

## 自定义输入

[功能插件](https://github.com/inkflow-ime/inkflow-plugins) · [Rune 主题](https://github.com/inkflow-ime/inkflow-themes)

| 想做什么 | 从哪里开始 |
| --- | --- |
| 编译读音词典、直接码表和辅助映射 | [静态词典](sdk/scheme/README.md#静态词典) |
| 自定义编码、音节移动、辅码筛选或组词评分 | [输入方案](sdk/scheme/README.md) |
| 跨方案调整候选、改写上屏文字或播放打字音效 | [功能插件](sdk/plugin/README.md) |
| 用本地模型给已有候选重新排序 | [可选重排插件](sdk/plugin/examples/neural/README.md) |
| 改变候选窗布局、动画和点击行为 | [Rune 主题](sdk/ui/README.md) |
| 制作、试打、安装和管理作品 | [Agent CLI](docs/AI.md#仓库外制作) |

例如，默认 Tab 展开候选。自定义方案可以在组词时用 Tab 选中一个音节，再用后续字母筛选同音字。[查看按键规则](docs/CUSTOMIZATION.md#快捷键)。

- 安装音效插件后让 Agent [开启打字音效](docs/AI.md#启停插件)，再按喜好[选择音色和音量](docs/CUSTOMIZATION.md#打字音效)。
- 给写作软件单独启用人物词库，保留其他应用的候选顺序。
- 让 Agent [查明某个应用中的快捷键归属](docs/AI.md#按键路由)，再决定是否改绑。

引擎、主题和插件可能接触输入内容，原生程序以当前账户运行。只安装可信项目。

> 本项目采用先进的 AI 编程完成，成功将人工智能的水平拉低至作者本人。如果你觉得这个项目是 AI 垃圾，相信我，一切责任都在作者身上。

[扩展开发](sdk/README.md) · [运行架构](docs/ARCHITECTURE.md) · [源码构建](source/README.md) · [评测](evals/README.md) · [参与开发](CONTRIBUTING.md)

[MPL-2.0](LICENSE) · [插件和主题采用 MIT，SDK 及第三方许可见声明](NOTICE.md)
