# 个性化

## 引擎与方案

用 `project select` 指定 kind=scheme、id 和目录 revision 选择全拼或双拼。双拼支持小鹤、自然码、微软、首道和智能 ABC。用 `project list` 查看方案，空方案 ID 直通。应用单独绑定的方案优先。

通过[个人方案](../sdk/scheme/README.md)定义键位、独立码表、转写、评分和方案参数。跨方案功能由插件提供。

## 快捷键

下列是分别传给 `config apply` 的预览请求。每次只改需要的动作。

| 目的 | 请求 |
| --- | --- |
| 组词时按 Tab 向前移动一个音节 | `{"shortcuts":{"syllable_left":"Tab"}}` |
| 清除上述改绑，并指定 Tab 优先展开候选 | `{"shortcuts":{"syllable_left":null,"expand":"Tab"}}` |
| 让当前方案重新决定 Tab 的用途 | `{"shortcuts":{"syllable_left":null,"expand":null}}` |
| 禁用展开动作的快捷键，允许其他动作使用 Tab | `{"shortcuts":{"expand":""}}` |

显式指定默认键仍算用户覆盖。只修改某个方案声明的动作时，用 `scheme.方案ID.动作名`。两项用户设置争用同一个键时，在同一次请求里清除旧覆盖并设置新键。[检查冲突和提交预览](AI.md#按键路由)。

## 词库、短语与应用

- 用 [Agent CLI](AI.md) 的 `config dictionary` 导入词库，用 `config apply` 修改短语。
- 词包可指定 `scheme` 限定到一个方案，按原码精确匹配。未指定时也可匹配规范读音。编码允许数字、分号和 Unicode，禁止空白及控制字符。
- 把小说人物词库限定到写作软件。若规则未生效，检查应用识别结果和该应用绑定的方案。
- 给常用地址、签名设置快捷短语。保存时若同一编码已被其他窗口改动，先核对冲突。

### 确认应用标识

运行下面的命令，在 5 秒内切到目标应用，点进普通文本框，让 InkFlow 保持激活。命令只查询一次，不需要输入文字。

```bash
printf '%s' '{"delay_ms":5000}' | inkflow diagnostics application --input -
```

Windows PowerShell 使用 `'{"delay_ms":5000}' | .\InkFlow-CLI.exe diagnostics application --input -`。

用返回的 `data.application` 调用 `config resolve` 核对配置。例如返回 `obsidian` 时，可用 `project bind` 给它绑定主题 `moth`。同一应用的多个窗口共享应用绑定。不同发行包可能提供不同标识，按实际返回值绑定。

Linux 的 Fcitx5 和独立 IBus 优先使用客户端标识。客户端只报告代理名或工具包名时，GNOME Shell 50 通过扩展提供窗口类，KDE Plasma 6 通过可选 KWin 脚本提供窗口类，X11 可从焦点窗口及其父窗口取得 WM_CLASS。原生 Wayland 会话不会查询 Xwayland 的旧焦点。没有有效标识时使用全局配置。独立 IBus 使用系统候选窗，应用识别仍可用于方案、词库和插件。

Windows TSF 使用进程文件名，移除末尾的 `.exe`。所有平台将 ASCII 大写转为小写。诊断命令不返回窗口标题、路径、按键或输入内容。

## 切换主题

用 `project package` 的 ui-import 导入主题。Fcitx5 可切换自动、CPU、GPU 或系统候选窗，结束组词后生效。IBus 只使用系统候选窗。

![白昼、夜航、浮岛和页边](assets/simple.png)

![凝露和深海](assets/water.png)

[主题源码](../themes/) · [日冕导入示例](../sdk/ui/eclipse.json) · [制作主题](../sdk/ui/README.md)

## 插件

通过 [`project select`](AI.md#启停插件) 启停[已安装项目](AI.md#独立作品)。应用单独设置的开关优先于全局开关。普通命令不会写入输入框。编辑任务只向启动时的输入框交付，切换焦点后旧结果失效。

试用[书信用语](../sdk/plugin/examples/salutation.json)可在输入 `ni` 时加入“您”。[长词优先](../sdk/plugin/examples/longer.json)可对合并后的候选重排。参见[本地安装与启用](../sdk/plugin/README.md#本地安装与启用)。

### 打字音效

[启用 `sounds`](AI.md#启停插件) 后，默认音效为轻雨 · Rainy 75（`paw`），总音量 50%，敲击音量 75%。也可选静电容（`wood`）、青轴（`mechanical`）、薄键（`laptop`）或打字机（`typewriter`）。

敲击、退格、翻选、上屏和中英文切换分别对应 `typing`、`delete`、`select`、`commit` 和 `switch`。每类可单独开关，音量字段加 `_volume`。实际音量为总音量乘以分项比例，四舍五入取整。

用 `config read` 传 `{"group":"plugin","key":"sounds"}`，查看 `data.settings` 当前值和 `data.options` 可选范围。下面的 `config apply` 请求仅预览切换为打字机、总音量 40% 的效果。确认后用同一请求附加 `mode=commit` 和 `preview_id` 提交，再读回核对。

```json
{"revision":"<config read 返回的 data.revision>","plugin":{"id":"sounds","options":{"pack":"typewriter","volume":40}}}
```

若用户要求试听，用 `input simulate` 传 `{"plugin_ids":["sounds"],"event":{"type":"key.handled","category":"typing"},"execute":true,"audition":true}`。隔离试听使用项目默认参数。要确认个人音色和音量，请在普通输入框实际打字。
