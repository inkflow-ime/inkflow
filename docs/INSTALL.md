# 安装与卸载

从[发布页](https://github.com/inkflow-ime/inkflow/releases)选择对应平台的安装包。GitHub 的 Source code 需要[自行构建](../source/README.md)。Linux 安装命令在完整解压的目录内以普通用户执行。先保存工作，Fcitx5 安装器会重启输入框架。

新装默认使用全拼和工坊主题，不预装功能插件或语音运行库。需要时由 Agent [单独安装](AI.md#独立作品)。设置和扩展由外部 Agent 通过 [CLI](AI.md) 管理。

升级前先导出旧作品。旧版依赖宿主内嵌音效的项目需要另行取得含样本的版本。缺少匹配资源时请保留原安装。

当前源码使用方案 API 2 和 INKLEX03。核心、CLI 和随包词典要一起更新。有旧个人方案时，安装预检会阻止升级。先在原版本导出并备份方案源码、原始词表和授权材料，按[方案 SDK](../sdk/scheme/README.md)重建。确认能恢复后再用原版本解除绑定和移除旧方案。不要直接覆盖词典或删除用户目录。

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

Windows 11 x64 需安装中文（简体，中国）语言。管理员运行 `InkFlow-Windows11-x64-Setup.exe`，普通用户从开始菜单启动 InkFlow，按 Win + 空格切换。ZIP 版、托盘和卸载见 [Windows 指南](../source/windows/README.md#安装与启动)。

## 更新

更新前用原版[导出配置和个人作品](GUIDE.md#备份)，另行备份完整用户档案。使用完整安装包更新，保持输入核心、词典和 CLI 版本一致。已有插件目录会保留原开关。

| 平台 | 需备份的用户档案 |
| --- | --- |
| Linux | `${XDG_DATA_HOME:-$HOME/.local/share}` 下的 `inkflow-studio`（配置、作品、凭据）和 `inkflow-user`（学习数据）。另存旧安装目录里自行修改的主题和服务配置 |
| Windows | `%LOCALAPPDATA%\InkFlow` 下的 `studio` 和 `user` |

当前配置备份格式为 `inkflow-settings-11`。快捷键只保存显式覆盖。旧 bindings.json 无法区分默认值和显式选择，升级预检会拒绝该档案。用原版本导出并保留原档案，在新档案中通过 config apply 重新声明需要的快捷键。旧版 `english` 改为 `passthrough`，模式值改为 `process` 和 `passthrough`。缺少安装身份的旧方案目录也不兼容。旧数据不自动迁移。预检失败时保留原档案，勿单独修改 `runtime.conf`。

### Linux 全新安装

卸载会保留个人数据。若要恢复出厂配置，先[卸载](#卸载)并关闭旧管理进程，再把上表两个目录移到仅本人可读的备份位置，最后从新包安装。无需删除其他输入法或重置 Fcitx5 的 profile。安装后用 `runtime status` 核对配置可读，用 `project list` 核对当前方案、主题和已安装插件。

## 卸载

- Linux 先切换到其他输入法。IBus 用户还需移除输入源。执行解压目录的 `bash uninstall.sh`，然后注销再登录。原目录已删除时执行 `bash "${XDG_DATA_HOME:-$HOME/.local/share}/inkflow/uninstall.sh"`。
- Windows 先关闭使用输入法的应用并退出托盘，安装程序版从系统设置卸载，ZIP 版用管理员 PowerShell 执行 `./Uninstall.ps1`。
