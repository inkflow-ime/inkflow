# 安装、更新与卸载

先按[平台要求](#平台准备与启用)准备环境，再选 [GitHub Release](#github-release) 或 [npx](#npx)。两者使用同一套安装包，可交替使用。日常输入无需 Node.js。

## GitHub Release

在[发布页](https://github.com/inkflow-ime/inkflow/releases)的 **Assets** 中下载安装包，按同页 `SHA256SUMS` 核对文件。Source code 仅供[源码构建](../source/README.md)。

| 平台 | 安装包 | 安装方式 |
| --- | --- | --- |
| [Ubuntu 26.04 x86_64](#fcitx5) | `InkFlow-<版本>-Ubuntu26.04-x86_64.tar.gz` | 完整解压，在解压目录运行 `bash install.sh`。选用 [IBus](#ibus) 时运行 `bash install.sh --ibus` |
| [Windows 11 x64](#windows) | `InkFlow-<版本>-Windows11-x64-Setup.exe` | 双击安装包，按系统提示授权。当前预览版未签名 |

## npx

需要 Node.js 22.14+。[启动器](https://www.npmjs.com/package/@inkflow-ime/cli)会校验签名清单和安装包，`--yes` 仅同意运行启动器。

选用 Ubuntu IBus 版时，在下列命令末尾加 `--ibus`。

```sh
npx --yes @inkflow-ime/cli@beta install
```

`@beta` 跟随预览版。固定版本可改用 `@0.1.0-beta.1`，检查更新时也只与该版本比较。已有对应版本的完整安装包时，可在 `install` 或 `update` 后加 `--file "文件路径"`。

## 平台准备与启用

Ubuntu 任选一种输入框架。除安装系统依赖外，均以普通用户运行。Fcitx5 安装器会重启输入框架，请先保存工作。

### Fcitx5

Ubuntu 26.04 x86_64。Rune 候选窗需要 GNOME Shell 50 Wayland 和 InkFlow 扩展。其他桌面可使用系统候选窗。

```sh
sudo apt install fcitx5 fcitx5-config-qt fcitx5-frontend-gtk4 \
  python3-gi libsnappy1v5 libunwind8 liblzma5 libxkbcommon0 libasound2t64 pulseaudio-utils fonts-noto-cjk bubblewrap util-linux
```

安装 InkFlow 前，先启动 Fcitx5 5.1.19 或更高版本，用 `fcitx5-configtool` 添加常用键盘。安装后注销再登录，从输入法菜单选择 InkFlow。输入 `nihao`，按空格确认“你好”。

### IBus

预览版使用系统候选窗和键盘选词，不支持 Rune 候选窗、鼠标选词或上屏后重选。

```sh
sudo apt install ibus ibus-gtk4 python3-gi libxkbcommon0 libasound2t64 pulseaudio-utils fonts-noto-cjk bubblewrap util-linux
```

安装后注销再登录，在系统键盘设置的中文输入源中添加 InkFlow。

## Linux 应用识别

安装器根据当前桌面部署焦点识别组件。GNOME Shell 50 下，Fcitx5 和独立 IBus 都使用 InkFlow 扩展，更新后注销再登录。KDE Plasma 6 下，在系统设置的 KWin 脚本中启用 **InkFlow Application Focus**，再切换到目标窗口。重启输入法后切换一次窗口以刷新标识。脚本按窗口激活事件向本机输入法发送窗口序号和窗口类名。X11 下无需额外脚本。

用 [diagnostics application](CUSTOMIZATION.md#确认应用标识) 检查。桌面扩展只补充应用识别，独立 IBus 仍使用系统候选窗。

### Windows

Windows 11 x64 先添加中文（简体，中国）语言。以普通用户启动安装，按提示授权。安装到 `%ProgramFiles%\InkFlow`，从开始菜单启动，按 Win + 空格选择 [InkFlow](../source/windows/README.md#安装与启动)。若取消或提示应用占用，关闭相关应用后重试。

## 更新

先[备份](GUIDE.md#备份)个人档案。更新保留原输入框架，无需卸载，不支持降级。

- **GitHub Release** · 下载新版，按[原步骤](#github-release)重新安装。
- **npx** · 用 `npx --yes @inkflow-ime/cli@beta update --check` 检查版本，用 `npx --yes @inkflow-ime/cli@beta update` 更新。

方案锁定词典时，先更新方案或提供匹配资源。安装中断时保留备份，重新运行完整安装包。

### 自动更新

每日由 systemd 用户定时器或 Windows 任务计划程序检查。用 [CLI](AI.md#程序更新) 查看或更改策略。若 `updates status` 显示 `scheduled=false`，请检查调度器和权限，或手动更新。

| 策略 | 后台行为 |
| --- | --- |
| `off` | 关闭定时检查 |
| `notify` | 只提醒 |
| `download`（默认） | 自动下载，确认后安装 |
| `auto` | 安全空闲时尝试安装。输入框架或应用占用时延期。Windows 需要签名版本和单独授权 |

### 个人档案

| 平台 | 需备份的用户档案 |
| --- | --- |
| Linux | `${XDG_DATA_HOME:-$HOME/.local/share}` 下的 `inkflow-studio`（配置、作品、凭据）和 `inkflow-user`（学习数据）。另存旧安装目录里自行修改的主题和服务配置 |
| Windows | `%LOCALAPPDATA%\InkFlow` 下的 `studio` 和 `user` |

Ubuntu 恢复出厂配置时，先[卸载](#卸载)并关闭旧管理进程，把上表两个目录移到仅本人可读的备份位置，再重新安装。

## 卸载

先切换到其他输入法。IBus 用户先移除 InkFlow 输入源，Windows 用户关闭相关应用并退出托盘。若装过语音组件，先停用依赖它的作品并通过 CLI 移除组件。

- **npx** · 运行 `npx --yes @inkflow-ime/cli@beta uninstall`。
- **Ubuntu 手动卸载** · 在解压目录运行 `bash uninstall.sh`。若已删除解压目录，运行 `bash "${XDG_DATA_HOME:-$HOME/.local/share}/inkflow/uninstall.sh"`。
- **Windows 手动卸载** · 在“设置 → 应用 → 已安装的应用”中卸载 InkFlow。

卸载保留个人档案。Ubuntu 用户卸载后请注销再登录。
