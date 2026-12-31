# Windows 11 x64 发布流程

本地和分支构建使用 [version.json](../version.json)。版本标签构建从标签生成 Windows 版本号，只修改临时构建目录中的文件。构建机使用 [Windows 指南](../README.md) 中的工具链。构建脚本不安装输入法，不上传或发布产物。

构建脚本使用两个 CMake 目录生成根目录的 x64 TIP 和 `x86/InkFlow-TIP.dll`。清单和签名覆盖两份 DLL 及共享工具。发布核验按 ZIP 内路径检查 PE 机器类型和哈希，并检查许可声明、对应源码及第三方许可文件。x64 注册共享 TSF 配置，两份 DLL 分别注册自己的 COM 视图。卸载先移除 x86 视图，再移除共享配置。

## GitHub Actions

[Windows x64 工作流](../../../.github/workflows/windows.yml) 在 PR、推送到 `main`、推送版本标签和手动运行时启动。工作流和 Windows 源码、锁文件需一同提交。首次运行可在仓库的 **Actions → Windows x64 → Run workflow** 选择 `main`，保持 `sign` 关闭。

- 默认在 GitHub 托管的 `windows-2025` 上执行 MSVC 构建、打包和制品完整性校验。
- 通过后从本次运行的 **Artifacts** 下载 `inkflow-windows-x64-preview-<提交 SHA>`。包含安装程序、ZIP、清单与校验文件，保留 14 天。分支、PR 和手动运行只生成构建产物，不发布 Release。
- 标准镜像运行 Windows Server。Windows 11 桌面验收见第 3 节。

### 通过版本标签发布

推送一个新的 `v主版本.次版本.修订号` 标签到包含此工作流的提交即可。先检查要发布的提交，再推送单个标签。以下示例会实际发布 Windows 预发布版。

```bash
git fetch origin main
git log -1 origin/main
git tag -a v0.5.0-preview.2 origin/main -m "Windows 0.5.0-preview.2"
git push origin refs/tags/v0.5.0-preview.2
```

| 标签示例 | GitHub Release | Windows 文件版本 |
| --- | --- | --- |
| `v0.5.0-preview.2`、`v0.5.0-rc.2` | Pre-release，不设为 Latest | `0.5.0.2` |
| `v0.5.0-beta` | Pre-release，不设为 Latest | `0.5.0.0` |
| `v0.5.0` | 正式版 | `0.5.0.0` |

标签使用语义化版本。预发布标识最后一段为数字时用作文件版本第四段，否则为 0。文件版本各段须在 0 到 65535 之间。`+build.1` 之类的构建元数据不改变预发布状态。

**当前标签流水线发布未签名的 MSVC 包。** 正式标签会直接创建正式 Release，仍使用当前 Preview 安装目录与文件名。自动化不提供代码签名或 Windows 11 实机验收。在完成下方正式放行检查前，请使用预发布标签。

- 只有新标签推送且 Windows 构建、打包与制品校验完成后，独立发布任务才会获得 `contents: write`。建议限制版本标签的创建权限。使用工作流自带的 GitHub 令牌，无需个人访问令牌。
- 发布任务下载本次运行的产物，核对标签指向、版本、SHA-256 和 ZIP 内文件。GitHub Releases 提供安装程序、ZIP、校验文件和清单，说明中含下载、试用与反馈入口。
- 删除或移动标签不会发版。发布只创建新 Release，不覆盖已有版本。上传中断时先检查同名草稿，确认未发布后清理残留草稿，再在原运行中重试失败任务。已发布的版本需要修复时请推送新版本标签。

### 可选的受保护签名任务

仅在可信的私有仓库中使用。公开仓库可把审核过的源码同步至独立私有发布仓库。不要把有签名权限的机器接入允许不受信任代码运行的仓库。参见 [GitHub 自托管运行器说明](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/add-runners)。

1. 准备隔离的 x64 Windows 签名机，使用标签 `inkflow-signing`，限制运行器组只接受受信任的发布工作流。预装第 1、2 节工具链及 PowerShell 7，确保运行账户可访问证书和交互桌面。私钥留在证书存储或密钥提供程序中。
2. 配置 [GitHub Environment](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments) `windows-signing`，限制到受保护的 `main`，设置必要审核人，并添加环境变量 `INKFLOW_SIGN_THUMBPRINT` 和 `INKFLOW_TIMESTAMP_URL`。
3. 在私有仓库的 `main` 手动运行并勾选 `sign`。预览验证通过并获得环境授权后，签名机从同一提交重新构建和签名。下载单独的 `inkflow-windows-x64-signed-<提交 SHA>`，对该签名包重新执行第 3、4 节。PR 和常规推送不进入签名任务。

## 1. 构建并核对预览包

在仓库根目录使用 64 位 PowerShell。

```powershell
./build.ps1
python -B source/windows/release/verify.py build/dist
```

构建输出包含 Setup EXE、Preview ZIP、SHA256.txt 和 manifest.json。清单记录 Windows 版本号、Rust 目标、签名模式、安装程序和 ZIP 散列，以及包内各文件的散列。未提供证书指纹时只检查一致性。发布者身份需要独立取得的证书指纹和 Windows 信任验证。

## 2. 在签名构建机生成候选包

使用当前用户 `Cert:\CurrentUser\My` 中明确指定的有效代码签名证书。私钥应由签名机或其密钥提供程序保管。将公开指纹和机构指定的 RFC 3161 时间戳服务地址设置为 `INKFLOW_SIGN_THUMBPRINT` 和 `INKFLOW_TIMESTAMP_URL`，无需传入 PFX 或口令。安装 Windows SDK 中的 [SignTool](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool)。

```powershell
./build.ps1 -Sign
$version = (Get-Content ./source/windows/version.json -Raw | ConvertFrom-Json).version
$dir = Join-Path $PWD "build/dist/signed/$version"
python -B source/windows/release/verify.py $dir --publisher $env:INKFLOW_SIGN_THUMBPRINT
```

SignTool 用指纹选择证书，文件摘要和时间戳摘要均为 SHA-256。先签暂存的 EXE、DLL、PowerShell 脚本，再由 NSIS 在嵌入卸载程序之前对其签名，最后签安装包。每次签名都检查签名状态、证书指纹和时间戳。任一步失败就中止，禁止用旧产物替代。ZIP 本身通过清单和 SHA-256 核对。

## 3. Windows 11 实机验收

将待验的四个制品一起放在可写目录。先从可信渠道核对发布者指纹，再按上节命令验证。使用干净的 Windows 11 x64 测试账户和中文简体语言环境。安装并打开 InkFlow，分别确认开启和关闭登录启动后重新登录的结果。回到普通用户会话，启动托盘，保持默认全拼，执行以下命令。验收机需要 Python 和 Windows SDK 签名工具。

```powershell
./source/windows/release/Accept.ps1 -Directory $dir -Thumbprint $env:INKFLOW_SIGN_THUMBPRINT
```

脚本比对安装目录与 ZIP，检查卸载程序签名、版本、COM 路径和进程数量。Edge、Chrome、Word、跨屏、托盘和登录体验由验收人员操作并确认。报告 `acceptance-*.json` 记录系统版本、制品散列和确认项。

## 4. 卸载、回退与放行

- 使用测试账户保存一个自定义主题和偏好。重复安装时应拒绝覆盖，已安装版本仍可使用。切到其他输入法并卸载，验证快捷方式、当前用户登录项、COM 注册和卸载项均清理，个人数据保留。确认延迟删除的 DLL 在重启后清理。
- 在可还原的环境重新安装上一份已验证的签名包，确认原配置可读，再切回候选版本复测。切换前备份 `%LOCALAPPDATA%\InkFlow`。回退时如需恢复备份，先退出服务并保留现有数据。
- 记录升级、回退结果和已知问题。确认分发许可、发布说明与最终文件散列，审核实机报告、签名和卸载结果。任一项未通过就保留预览标识。正式版本变更后应重新构建、签名和验收，不给已测制品换名充当正式版。
