# InkFlow 开发规范

适用于整个仓库，默认用中文沟通。

## 协作与范围

- 先看 `git status --short`，保留已有修改和未跟踪文件。读相关源码与文档，沿调用链确认行为在哪一层生效。修复前先复现或定位触发条件。
- 提问、举例、分析和评审默认只读。发现需求或原方案有问题，动手前用通俗语言说明影响、依据和建议。目标明确就继续，只有关键取舍需要用户决定时才询问。
- 新功能先对照[运行架构](docs/ARCHITECTURE.md#基座与扩展的职责)说明归属和复用方式，区分设想与现有接口。优先用方案、插件或主题，基座只补通用能力。职责错位时在任务范围内修正，不顺手重构、格式化或升级依赖。
- **禁止兼容层、旧入口、别名、双读双写、自动迁移和旧行为回退。** 改公共接口、协议或配置前查全读写方，同步更新调用方、默认值和文档。不得擅自删除或覆盖用户数据。
- 优先复用已有实现和依赖。新增依赖说明必要性，核对许可、平台和打包成本。沿用模块风格，Rust 用 snake_case 和 UpperCamelCase，TSX 用小驼峰，保留外部协议命名。

## 宣传与演示

禁止把传统输入法已有的简单功能（如全拼、双拼、简拼、常规选词和快捷短语）作为卖点。宣传片、文案和参赛材料应聚焦 InkFlow 的可编程能力，展示用户如何通过 Agent 定制、预览、安装和验证自己的作品。基础操作只用于验证定制结果。

面向普通用户的宣传片只展示需求、作品预览、启用结果和实际使用效果，省略 Agent 写代码、执行命令和处理安装参数的细节。

## 模块职责

按[源码导航](source/README.md)定位。日常输入在本机完成，退出 CLI 后，输入、选词、主题和已启用的本地插件仍应可用。

| 层 | 职责与入口 |
| --- | --- |
| 平台 | Linux Fcitx5、IBus 经 C ABI 调用核心，Windows TSF 经管道连接 Host 调用 Rust。平台负责系统按键、焦点、光标、窗口、实际写入和安装。 |
| 基座 | `source/core/` 接入平台、配置、学习存储与任务。共享按键适配见 `actions.h`，路由规则见 `source/engine/routing.h`。 |
| 统一输入引擎 | `source/engine/src/` 管理模式、组合、候选、分页、选词和上屏计划。[方案](sdk/scheme/README.md)可提供数据、布局、选项和受限算法，校验见 `source/project-data/src/schemes.rs`，装配见 `algorithms.rs`。 |
| 功能插件 | [插件 SDK](sdk/plugin/README.md)定义输入与创作规则。会话执行同步规则，`source/plugin-client/` 管进程和任务生命周期，`source/plugins/` 执行脚本，`source/services/` 处理异步服务。 |
| 界面 | [Rune SDK](sdk/ui/README.md)与 `source/ui/` 负责布局、绘制和交互。主题按候选 ID 发出操作。 |
| 桌面管理 | `source/desktop/src/` 中 CLI 使用 Operations，通过 Store 校验、写入和发布。 |

## 输入与隐私

- 按键试探不得推进组词。逐键路径禁止同步联网、全量扫词库、重复初始化或等待绘制。渲染失败时保留键盘选词和平台回退。
- 重排、去重和分页后保留候选身份与选词映射。点击前校验焦点、上下文和页令牌，丢弃过期操作。事件订阅不授予编辑权，异步写回前由平台复核原输入框、编辑权限及可验证的光标位置。
- 改共享规则核对三个前端。改 C ABI 对照 `source/core/input.h`、`src/bridge.rs` 和两个 Linux 调用方。跨事件先复制 InkFrame 借用字符串，范围按 UTF-8 字节计算。改 Windows 管道核对 `source/windows/ipc/` 两端，保留用户限制、会话隔离和消息校验，反馈连接不得创建编辑会话。
- 保留密码框、只读框和无痕保护。日志、截图样例和诊断不得含真实按键、拼音、候选、周边文本、个人词条或学习记录。CLI 不暴露实时输入或学习记录，词库与短语仅按授权读写和导出。

## 配置与发布

- 新选项从 `source/desktop/src/registry.json` 查到 `lib.rs` 的 REG、DEFAULT，核对 `frontend.rs` 平台支持、发布和实际消费方。默认快捷键见 `app/shortcuts.conf`。全局方案用 `settings.scheme`，空串直通，应用绑定优先。
- 保留 Store 持锁读取、版本冲突检查、写入错误处理、中断恢复和通知。`publication.rs` 发布 `runtime.conf`，`input.conf` 仅供隔离试打。短语按打开时快照逐编码比对，冲突保留草稿。
- [Agent CLI](docs/AI.md) 使用当前账户权限。操作真实配置先读 `config describe`，只写用户要求的内容。支持 mode 的操作默认预览，提交用 mode=commit，按返回要求带 preview_id 和 revision。
- 配置补丁保留未提交项，独立词库按名称替换，短语按编码修改，完整备份导入整组替换。插件选项用 plugin 单独提交，带插件目录版本。
- 修改已安装项目先用 `project list`、`project sdk`（scheme、ui、plugin）、`project read` 核对内容和版本，再用 `project apply` 提交完整项目。方案用目录 revision，插件单独发布，插件及选项用 plugins.revision 作顶层 revision。新增敏感输入规则由用户在本地启用。
- 只加载可信项目，原生程序以当前账户运行。保留路径、入口、平台和资源校验。基础安装不含功能插件，独立作品经公开 CLI 打包。修改仓库不会更新已安装项目。

## 主题与资源

- 先读[界面 SDK](sdk/ui/README.md)和相近主题。主题位于 `themes/<id>/`，API 以[协议](source/bindings/spec/protocol.json)为准。按实测文字布局，用 `ime.select(c)` 选词，不能依赖展示顺序或标签。一次指针事件最多发一个编辑命令。
- 同主题热更新失败可沿用上次成功版本，切换 ID 失败回退内置素笺，禁止向旧主题传递新输入。随包主题核对 `source/themes.txt` 和 `source/engine.py` 的资源复制逻辑。
- 改共享绑定先改 `source/bindings/spec/`，再运行 `python3 source/bindings/generate.py`，不要手改生成文件。普通主题无需生成绑定。修改嵌入的 SDK 需重编渲染器。
- 依赖见 `source/pins.json` 和 Cargo 锁文件。不要改共享 Rune、PsychoScript 副本，字体扩展在 `source/rune-fonts/`。词典由 `source/engine/prepare_lexicon.py` 准备上游数据，`source/lexicon/` 编译，升级时同步构建核心和词典，整体替换资源目录，禁止就地改写已映射的 `*.lex`。

## 验证与构建

- 仅做直接相关的必要验证，纯文档只核对文本。默认不新增或扩写测试、临时脚本、语料、依赖或 CI，不把测试、环境准备或依赖安装隐式绑定到开发或构建命令。保留已有测试与运行时校验。
- 专项测试、完整回归、跨平台验证、完整构建、打包和发布验收分别按用户明确要求执行。手动验证用合成输入和隔离目录。未经要求不替换在用输入法、不重启桌面服务、不注册系统组件。
- [Linux](source/linux/README.md) 局部编译只更新 `build/linux/stage/`，完整构建更新 `build/linux/lib/` 和 `build/dist/`。验证局部面板时隔离放置新 `lib/inkflow-panel` 和 `themes/<id>/`。另见 [Windows 构建](source/windows/README.md)。不提交产物、缓存或个人数据。
- 交付说明验证范围和限制。编译、交叉编译、Wine 和实机结果分开报告。旧产物或跳过的检查不得算通过。性能报告注明环境，区分引擎、绘制和实际显示延迟。
