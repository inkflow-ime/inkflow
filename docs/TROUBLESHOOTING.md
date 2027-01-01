# 故障排查

| 现象 | 先检查 |
| --- | --- |
| 找不到 InkFlow | 安装后注销再登录。Fcitx5 用 `fcitx5-configtool` 检查当前组，IBus 用 `ibus list-engine` 检查注册 |
| 闲置后短暂出现系统候选窗 | Rune 候选窗隐藏并闲置 30 秒后释放绘制资源。Fcitx5 等待 Rune 就绪时可直接按空格或数字选词 |
| 一直显示系统候选窗 | IBus 只用系统窗。Fcitx5 检查渲染方式、GNOME 扩展和应用光标定位 |
| 更新后输入拼音没有候选 | 确认处于中文模式，当前应用选用全拼或双拼。若提示词典损坏或版本不匹配，用同一份[完整安装包](INSTALL.md#更新)重新安装 |
| 打字没有声音 | 先[安装](AI.md#独立作品)并[启用 sounds](AI.md#启停插件)，再[读取当前参数](CUSTOMIZATION.md#打字音效)，检查 `volume`、`typing` 和 `typing_volume`。仅个别应用无声时检查应用覆盖，隔离试听也无声时检查系统输出设备 |
| 主题修改没生效 | 结束组词再试。同一主题加载失败可能保留上次可用版本。检查入口文件、资源和 [API 版本](../sdk/ui/README.md) |
| 某个应用输入异常 | 先用 [diagnostics application](CUSTOMIZATION.md#确认应用标识) 查看实际标识，再用 `config resolve` 核对应用规则、方案绑定和输入框类型。密码框放行，终端默认透传 |
| 按键未生效 | 用 config resolve 指定应用、chord、composing 和 candidates，核对选项、模式、覆盖来源与系统保留键。合成试打不能判断桌面是否实际送键 |
| 插件无响应 | 检查启用范围、快捷键冲突和所需权限。外部操作重试前先确认是否已执行 |
| 配置读取失败 | 用 `runtime status` 查看 configuration，先[备份档案并核对格式](INSTALL.md#更新) |
| 更新后仍显示旧接口 | 核对实际调用路径、`--version` 和 `--help`。同一版本号可能对应不同构建，当前 CLI 有九组命令 |
| Linux 桌面仍有旧设置图标 | 退出旧设置进程。检查桌面快捷方式的 `Exec`，若指向已移除的 `inkflow/start.sh`，可移走该快捷方式 |
| GNOME 扩展版本未更新 | 替换扩展文件后需注销并重新登录。只重启 Fcitx5 不会刷新 GNOME Shell 已加载的扩展 |

Fcitx5 输入几次后，可通过 `inkflow diagnostics read` 查看诊断。按键耗时和候选窗回执分别计时，都不含物理屏幕刷新。

[反馈问题](https://github.com/inkflow-ime/inkflow/issues)时注明版本、平台、应用、引擎、主题和最短复现步骤。请用合成文本，勿附私人文稿、按键记录或完整配置。
