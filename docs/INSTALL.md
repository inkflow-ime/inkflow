# 安装、更新与卸载

从[发布页](https://github.com/inkflow-ime/inkflow/releases)选择对应平台的安装包。GitHub 的 Source code 需要[自行构建](../source/README.md)。Linux 安装命令在完整解压的目录内以普通用户执行。先保存工作，Fcitx5 安装器会重启输入框架。

新装默认使用全拼和工坊主题，不预装功能插件或语音运行库。需要时由 Agent [单独安装](AI.md#独立作品)。设置和扩展由外部 Agent 通过 [CLI](AI.md) 管理。

## 两种安装入口

- 直接下载 `InkFlow-<版本>-Ubuntu26.04-x86_64.tar.gz` 或 `InkFlow-<版本>-Windows11-x64-Setup.exe`。核对同一发布页的 `SHA256SUMS`，确认来源和 Windows 签名状态。未签名 beta 仅用于预览。
- npm 发布后，有 Node.js 22.14+ 的机器也可用下列命令。启动器下载同一份 GitHub 文件，校验签名清单、长度和摘要后启动系统安装器。日常输入和本机 CLI 无需 Node。

```sh
npx --yes @inkflow-ime/cli@beta install
npx --yes @inkflow-ime/cli@beta runtime status
npx --yes @inkflow-ime/cli@beta update --check
npx --yes @inkflow-ime/cli@beta update
npx --yes @inkflow-ime/cli@beta uninstall
```

IBus 初装在 `install` 后加 `--ibus`。npm 的 `--yes` 仅同意运行启动器。稳定版发布后用 `@latest`。指定 `@完整版本` 时只与该版本比较。`install` 和 `update` 支持 `--file 本地完整包路径`，文件必须与该版本匹配。清除 npm 缓存不会卸载输入法。

## Fcitx5

Ubuntu 26.04 x86_64，GNOME Shell 50 Wayland。

```sh
sudo apt install fcitx5 fcitx5-config-qt fcitx5-frontend-gtk4 \
  python3-gi libsnappy1v5 libunwind8 liblzma5 libxkbcommon0 libasound2t64 pulseaudio-utils fonts-noto-cjk bubblewrap util-linux
bash install.sh
```

首次使用 Fcitx5，先启动框架并用 `fcitx5-configtool` 添加常用键盘。安装后注销再登录，从输入法菜单选择 InkFlow。输入 `nihao`，按空格确认“你好”。

## IBus

与 Fcitx5 版二选一。安装包需包含 `lib/inkflow-ibus`。

```sh
sudo apt install ibus ibus-gtk4 python3-gi libxkbcommon0 libasound2t64 pulseaudio-utils fonts-noto-cjk bubblewrap util-linux
bash install.sh --ibus
```

注销再登录，在系统键盘设置的中文输入源中添加 InkFlow。使用系统候选窗和键盘选词，不支持 Rune 候选窗、鼠标选词或上屏后重选。

## Windows

Windows 11 x64 先添加中文（简体，中国）语言。以普通用户启动 Setup，在系统提示时授权。安装到 `%ProgramFiles%\InkFlow`，从开始菜单启动，按 Win + 空格选择 [InkFlow](../source/windows/README.md#安装与启动)。若取消或提示应用占用，关闭相关应用后重试。

## 更新

重新运行完整安装包即可更新或修复，保持原输入框架，拒绝降级。先[备份](GUIDE.md#备份)个人档案。陌生安装和不兼容的档案需要手动处理。锁定词典的方案需先更新方案或提供匹配资源。安装被中断时，保留备份并重跑完整安装器。

本机 CLI 在 Linux 的 `${XDG_DATA_HOME:-$HOME/.local/share}/inkflow/inkflow` 或 Windows 的 `%ProgramFiles%\InkFlow\InkFlow-CLI.exe`。`updates status` 查看策略、调度状态和候选版本。`updates check` 检查本机所在渠道，`updates install` 预览后由用户确认。写操作遵循 [CLI 提交规则](AI.md#程序更新)。

| 策略 | 后台行为 |
| --- | --- |
| `off` | 关闭定时检查 |
| `notify` | 只提醒 |
| `download`（默认） | 自动下载，确认后安装 |
| `auto` | 安全空闲时尝试安装。输入框架或应用占用时延期。Windows 需要签名版本和单独授权 |

每日由 systemd 用户定时器或 Windows 任务计划程序唤起短任务。`scheduled=false` 时请检查调度器和权限，重新应用策略，或手动更新。忽略提醒和重启不会批准安装。

| 平台 | 需备份的用户档案 |
| --- | --- |
| Linux | `${XDG_DATA_HOME:-$HOME/.local/share}` 下的 `inkflow-studio`（配置、作品、凭据）和 `inkflow-user`（学习数据）。另存旧安装目录里自行修改的主题和服务配置 |
| Windows | `%LOCALAPPDATA%\InkFlow` 下的 `studio` 和 `user` |

### Linux 全新安装

卸载会保留个人数据。若要恢复出厂配置，先[卸载](#卸载)并关闭旧管理进程，再把上表两个目录移到仅本人可读的备份位置，最后从新包安装。无需删除其他输入法或重置 Fcitx5 的 profile。安装后用 `runtime status` 核对配置可读，用 `project list` 核对当前方案、主题和已安装插件。

## 卸载

- Linux 先切换到其他输入法。IBus 用户还需移除输入源。执行解压目录的 `bash uninstall.sh`，然后注销再登录。原目录已删除时执行 `bash "${XDG_DATA_HOME:-$HOME/.local/share}/inkflow/uninstall.sh"`。
- Windows 先关闭使用输入法的应用并退出托盘，从“设置 → 应用 → 已安装的应用”卸载。
- 若安装过语音组件，先停用依赖它的作品并通过 CLI 移除组件。保留个人档案，重装前可单独备份。
