# 双平台发布

[工作流](../../../.github/workflows/release.yml)从 [Cargo.toml](../../Cargo.toml) 的 workspace.package.version 读取唯一产品版本。`vX.Y.Z-beta.N` 对应 beta，`vX.Y.Z` 对应 latest。Windows 文件版本第四段依次为 N、65535。主线、PR 和普通手动运行只构建。手动选择 voice 只构建独立语音包，`voice-v<语音版本>` 单独发布。

## 首次配置

1. 限制产品和语音标签创建权限，只允许经审查且属于 main 的提交。为 `windows-signing`、`manifest-signing`、`release`、`npm` 环境设置审批、允许的引用及禁止自审。`build` 环境不放密钥。仅在专用受限签名机上注册 `inkflow-signing` 标签。
2. 离线生成专用 Ed25519 密钥。GitHub 仓库变量 `INKFLOW_RELEASE_KEY` 存原始 32 字节公钥的 Base64，`manifest-signing` 的 `INKFLOW_SIGNING_PEM` 存对应私钥 PEM。保管好私钥，已安装 CLI 仅信任内置公钥。PR 临时密钥不能用于公开发布。
3. Windows 证书保存在签名机证书存储。设置 `WINDOWS_SIGNING=enabled`、`INKFLOW_SIGN_THUMBPRINT` 和 `INKFLOW_TIMESTAMP_URL`。签名机需安装 MSVC、Windows SDK、NSIS 和项目工具链。稳定版缺签名时阻断，未签名 beta 禁止自动安装。
4. 确认 npm 组织和 `@inkflow-ime/cli` 的发布权限，配置 GitHub Actions 可信发布者，限定 `inkflow-ime/inkflow`、`release.yml` 和 `npm` 环境。首次发布前确认该包已具备可信发布条件，禁止在仓库中放长期令牌。

## 构建和放行

- 两端只构建一次。Windows 先运行 `./build.ps1 -Sign` 或预览构建，再用 `python -B source/windows/release/verify.py build/dist` 复核。Windows 11 安装后运行 `./source/windows/release/Accept.ps1 -Directory build/dist`，签名版追加 `-Thumbprint`。另查 UAC 取消、跨账户、双位宽打字和卸载。
- 标签运行汇总两端安装包，核对词典、签署 release.json、打包 npm。核准 **candidate** 运行编号及 candidate.sha256 文件自身的 SHA-256，完成[验收](../../../tasks/distribution.md)后再批准 release。GitHub 草稿回读通过后公开，最后批准 npm。正式放行前保持审批挂起。
- 仅续发时在 main 手动运行，`resume` 填原标签运行编号，`candidate` 填已核准的 64 位摘要。保留期 30 天。缺件、同版本不同摘要、标签变化或渠道已前进时停止，禁止覆盖。已发布版本出现问题时撤回并发布更高版本。
