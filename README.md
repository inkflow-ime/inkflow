<div align="center">

<img src="app/assets/inkflow.svg" width="88" alt="">

# InkFlow

**你的输入法，由你定义。**

InkFlow 是一款开源、可编程的中文输入法。<br>
用自然语言告诉 AI Agent 你的想法，定制输入规则、候选窗和插件。

<!-- downloads:start -->
[![下载 Windows 11 x64 安装包（EXE）](https://img.shields.io/badge/Windows_11-%E4%B8%8B%E8%BD%BD_EXE-0078D4?style=for-the-badge)](https://github.com/inkflow-ime/inkflow/releases/download/v0.1.0-beta.1/InkFlow-0.1.0-beta.1-Windows11-x64-Setup.exe)
[![下载 Ubuntu 26.04 x86_64 安装包（tar.gz）](https://img.shields.io/badge/Ubuntu_26.04-%E4%B8%8B%E8%BD%BD_tar.gz-E95420?style=for-the-badge&logo=ubuntu&logoColor=white)](https://github.com/inkflow-ime/inkflow/releases/download/v0.1.0-beta.1/InkFlow-0.1.0-beta.1-Ubuntu26.04-x86_64.tar.gz)

[v0.1.0-beta.1](https://github.com/inkflow-ime/inkflow/releases/tag/v0.1.0-beta.1) · [全部版本](https://github.com/inkflow-ime/inkflow/releases) · [安装指南](docs/INSTALL.md)
<!-- downloads:end -->

[开始定制](#开始使用) · [主题作品](https://github.com/inkflow-ime/inkflow-themes) · [功能插件](https://github.com/inkflow-ime/inkflow-plugins) · [开发文档](sdk/README.md)

</div>

> **Beta 提醒**　Windows 11 x64 安装包尚未签名，也尚未完成实机验收。

![执笔 · 左手八键定制流程示意，从提出需求、预览键位到安装启用和试打「你好」](docs/assets/inkflow.gif)

*定制流程示意动画。查看[静态键位图](docs/assets/leftpen.png)。*

## 如果输入法可以随你设计

### 01　把山水画放进候选窗

> 帮我做一个水墨风格的候选窗。远处有山和落日，几只鸟飞过，选中的字用朱红色标出来。先让我看看效果。

![工坊、山眠、蛾月和末班车四款主题，同一组候选分别排成键帽、山水画、蝶翼和列车时刻表](docs/assets/collection.png)

图中的「山眠」把候选字排在山脚下，「末班车」则把它们竖排成一张时刻表。你可以从 [11 款内置主题](https://github.com/inkflow-ime/inkflow-themes)中挑一款，让 Agent 按你的想法改布局、动画和点击行为。

### 02　右手握鼠标，左手打中文

> 把拼音字母分到左手够得到的八个键上。给我看看键位分组，再用「你好」试打。

[执笔 · 左手八键](docs/assets/leftpen.zip)把 26 个字母分配给 `Q W E R` 和 `A S D F`。对照[键位图](docs/assets/leftpen.png)，`ni` 对应 `S E`，`hao` 对应 `E Q S`。按[安装指南](docs/AI.md#从-zip-安装输入方案)启用方案后，依次按下 `S E E Q S`，看看候选中有没有「你好」。

### 03　养一只陪你敲键盘的桌宠

> 我打字时让鲸鱼娘跟着敲键盘，连打时加快动作，停下来久了就让她趴着睡觉。

<p align="center"><img src="docs/assets/whale.gif" width="144" alt="鲸鱼娘动作示意，依次展示敲键、连打和入睡"></p>

[打字鲸鱼](https://github.com/inkflow-ime/inkflow-plugins/tree/main/pet)是独立插件。她住在透明窗口里，换了候选窗主题也能继续陪你打字。

## 开始使用

1. **安装 InkFlow。** 按[安装指南](docs/INSTALL.md)选择系统。Ubuntu 26.04 x86_64 推荐 [Fcitx5](docs/INSTALL.md#fcitx5)，也可试用 [IBus](docs/INSTALL.md#ibus)。[Windows 11 x64](docs/INSTALL.md#windows) 仍待实机验收。
2. **连接外部 Agent。** 如果客户端支持 Skill，将整个 [skills/inkflow](skills/inkflow) 目录放入客户端的技能目录，重新加载。详见 [Agent 配置](docs/AI.md#agent-skill)。
3. **先看预览。** 把下面这段话发给 Agent，拿到预览图后，可以继续调整字号、颜色和间距。
4. **确认后再安装启用。** 打开文本编辑器，输入一段拼音，检查候选窗的颜色和选中效果是否符合预期。

> 用 InkFlow 做一款薄荷绿的候选窗，选中的字用深绿色底、白色字。先给我看预览图，等我确认后再安装并启用。

基础包随附 11 款主题和 CLI。功能插件、语音包和额外模型可[按需安装](docs/AI.md#独立作品)。

<details>
<summary>安装、更新与卸载命令（含 npx）</summary>

| 操作 | [GitHub Release](https://github.com/inkflow-ime/inkflow/releases) | [npx](https://www.npmjs.com/package/@inkflow-ime/cli)（Node.js 22.14+） |
| --- | --- | --- |
| 安装 | Ubuntu 解压后运行 `bash install.sh`，Windows 双击 Setup.exe | `npx --yes @inkflow-ime/cli@beta install` |
| 更新 | 下载新版安装包，再次运行安装程序 | `npx --yes @inkflow-ime/cli@beta update` |
| 卸载 | Ubuntu 在解压目录运行 `bash uninstall.sh`，Windows 在“已安装的应用”中卸载 | `npx --yes @inkflow-ime/cli@beta uninstall` |

两种方式可混用。IBus 初装需追加 `--ibus`。默认自动下载更新，确认后安装。卸载保留个人数据。

</details>

[日常使用](docs/GUIDE.md) · [个性化](docs/CUSTOMIZATION.md) · [排查问题](docs/TROUBLESHOOTING.md)

## 隐私与安全

日常输入在本机完成。外部 Agent 如何处理你提供的内容，取决于所用服务和配置。引擎、主题和插件可能接触输入内容，原生程序以当前账户权限运行。只安装可信来源的作品。

## 为创作者和开发者准备

| 想做什么 | 从哪里开始 |
| --- | --- |
| 编译读音词典、直接码表和辅助映射 | [静态词典](sdk/scheme/README.md#静态词典) |
| 自定义编码、音节移动、辅码筛选或组词评分 | [输入方案](sdk/scheme/README.md) |
| 跨方案调整候选、改写上屏文字或播放打字音效 | [功能插件](sdk/plugin/README.md) |
| 用本地模型给已有候选重新排序 | [可选重排插件](sdk/plugin/examples/neural/README.md) |
| 改变候选窗布局、动画和点击行为 | [Rune 主题](sdk/ui/README.md) |
| 制作、试打、安装和管理作品 | [Agent CLI](docs/AI.md#仓库外制作) |

[扩展开发](sdk/README.md) · [Agent Skill](skills/inkflow/SKILL.md) · [运行架构](docs/ARCHITECTURE.md) · [源码构建](source/README.md) · [评测](evals/README.md)

## 参与共建

**你希望自己的输入法还能做什么？** 欢迎[分享想法或作品](https://github.com/inkflow-ime/inkflow/issues)，也可以从[贡献指南](CONTRIBUTING.md)开始参与开发。

<details>
<summary>开发故事 · 作者的话</summary>

> 本项目采用先进的 AI 编程完成，成功将人工智能的水平拉低至作者本人。如果你觉得这个项目是 AI 垃圾，相信我，一切责任都在作者身上。

</details>

[MPL-2.0](LICENSE) · [插件和主题采用 MIT，SDK 及第三方许可见声明](NOTICE.md)
