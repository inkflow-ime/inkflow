# InkFlow 运行架构

[使用指南](GUIDE.md) · [源码与构建](../source/README.md) · [试用清单](../evals/README.md#手动检查)

默认在本地输入。按应用配置方案、词库和插件，退出 CLI 后继续生效。焦点和写入权限由平台或编辑器核验，过期结果不能写入新位置。

## 基座与扩展的职责

全拼、双拼和码表共用一个[进程内引擎](../source/engine/src/lib.rs)。切换[方案](../sdk/scheme/README.md)会改变数据和算法组合。雾凇拼音与 OpenCC 提供构建词典的源数据，运行时无需启动 Rime。

| 需要改变的行为 | 谁负责 | 入口 |
| --- | --- | --- |
| 系统按键、焦点、光标、候选窗定位和实际写入 | Fcitx5、IBus 或 Windows TSF | [Linux](../source/linux/README.md) · [Windows](../source/windows/README.md) |
| 模式、组合、候选、分页、选词与待提交内容 | 统一输入引擎 | [会话](../source/engine/src/session.rs) · [候选](../source/engine/src/candidates.rs) |
| 拼写、召回、搜索和评分 | 方案选择内置算法或提供受限脚本 | [装配](../source/engine/src/algorithms.rs) · [解码](../source/engine/src/search.rs) · [方案格式](../sdk/scheme/README.md) |
| 跨方案处理按键、调整候选、改写上屏或提供独立功能 | 已启用的功能插件，按应用选取规则 | [插件 SDK](../sdk/plugin/README.md#输入与写作规则) |
| 显示候选、响应点击、绘制独立窗口 | 系统候选窗或 Rune。Rune 按候选 ID 发出操作 | [界面 SDK](../sdk/ui/README.md) |
| 编辑一段已有文字或续写 | 编辑器提供范围和写入权，插件生成建议 | [创作接口](../sdk/plugin/README.md#草稿与外部选区) |
| 安装、启停、设置、发布和撤销 | CLI 使用 Operations | [管理操作](../source/desktop/src/operations.rs) · [发布](../source/desktop/src/publication.rs) |

## 按键由谁处理

[配置发布](../source/desktop/src/routes.rs)按应用合并绑定。适用范围互斥的动作可以共用一个键。条件重叠时，显式用户设置、当前方案、插件和引擎默认键依次优先。同级冲突拒绝发布。

前端先检查系统限制和输入目标，再按当前组合、候选和模式选择动作。只有实际执行时才调用[方案编辑逻辑](../sdk/scheme/README.md#组合期按键)。例如 Tab 可委托引擎向前移动一个音节，方案用候选分段和自己的码表筛选，返回原候选下标。引擎保留词条引用和权限，平台确认最终写入。

方案可提供词边、调整评分或拒绝某次学习。搜索执行、学习计数、持久化和焦点校验由引擎及基座管理。安装方案不会替换整个引擎。

## 候选从哪里来

1. [拼写解析](../source/engine/src/spelling.rs)按[方案规则](../sdk/scheme/README.md#拼写规则)处理缩写、补全和容错。脚本返回的 tokens 默认替换原生解析。[检索](../source/engine/src/search.rs)按读音和原码范围查词。
2. [整句搜索](../source/engine/src/sentence.rs)组合词条并保留多条候选。方案可调整搜索范围、评分，或提供二元、三元词表。
3. [候选规则](../source/engine/src/candidates.rs)合并扩展结果。插件可以添加候选，也可以仅对已有候选排序。排序无法找回未进入候选池的答案。

[内置方案](../source/engine/schemes.json)可独立使用。[神经重排和学习排序](../sdk/plugin/examples/neural/README.md)是可选示例，权重需另行提供。离线训练使用公开语料，和本机记录个人选词偏好相互独立。

## 插件如何执行

```mermaid
flowchart TD
    Platform["Fcitx5 / IBus / Windows TSF"] -->|按键与目标| Session["输入会话"]
    Session -->|原码与已选段| Engine["进程内解析、检索与评分"]
    Engine -->|文字与消费范围| Session
    Session <-->|处理按键、候选与上屏| Rules["已发布的输入规则"]
    Session <-->|生成、排序、改写| Jobs["后台任务与服务"]
    Session -->|可见页| View["系统候选窗 / Rune"]
    View -->|选择与页令牌| Platform
    Session -->|待提交文字| Platform
    Platform -->|编辑手势与目标校验| Client["插件客户端"]
    Session -->|事件| Client
    Client --> Observe["订阅进程与公开命令"]
    Client <-->|编辑任务| Edit["私有编辑进程"]
    Client -->|一次性交付| Platform
    Editor["本地草稿 / 编辑器"] <-->|授权片段、预览和确认| Writer["创作规则与本地脚本"]
    Writer <-->|显式授权的服务任务| Jobs
```

### 从按键到上屏

1. 前端检查输入目标和隐私，转换物理按键。三端共用引擎的[本地路由](../source/engine/routing.h)判断快捷键、直通和语言切换。处理按键试探不需要等待 Host。Linux 通过 [C ABI](../source/core/input.h) 调用核心，Windows 经 [Host](../source/windows/README.md#平台边界) 调用 Rust。平台保留最终写入权。
2. [会话](../source/engine/src/session.rs)执行[路由](../source/engine/src/routing.rs)和[规则](../source/project-data/src/pipeline.rs)，将待转换的编码交给组合编辑器。方案打开时[装配](../source/engine/src/algorithms.rs)解析、召回、搜索和评分。码表和拼音可参与同一次组句，独立码表无需加载拼音词典。
3. 插件可增加词条、提供局部建议或重排候选。会话保存每段的范围、来源、读音和提交值，分页后按令牌校验选择。多个排序插件共用一份合并结果，选词和翻页会取消待处理的排序。[基座](../source/core/src/session.rs)连接配置、异步服务和学习存储。学习仅在完整投递回执后生效，按所选词的规范读音和文字归档。
4. 派发上屏前可以替换、拒绝或请求改写。后台改写需用户确认。确认或取消后继续处理等待期间暂存的文字。焦点变化会使旧操作失效。投递通知的含义以[插件 SDK](../sdk/plugin/README.md)为准，不能证明目标应用已保存文档。

### 后台功能与编辑

[插件客户端](../source/plugin-client/src/lib.rs)管理订阅和编辑进程。[订阅进程](../source/plugins/src/observe.rs)处理事件、公开命令和项目协作。事件订阅不会取得写入权限。需要向原输入框交付结果的键盘动作使用[私有编辑进程](../source/plugins/src/edit.rs)。[后台客户端](../source/plugin-client/src/edit.rs)负责任务独占、超时、撤销和回收。前端负责手势、草稿交互、核对原目标并消费一次写入资格。

可选打字音效由作品携带采样，加载时校验并预读。它只订阅按键和模式事件。[订阅进程](../source/plugins/src/observe.rs)将播放请求交给[音频线程](../source/sound/src/lib.rs)，按键处理无需等待设备打开。连续 4 秒没有播放请求时关闭音频流。

### 草稿和编辑器

[本地创作入口](../source/desktop/src/drafts.rs)处理 UTF-8 范围和预览收据。多个项目可按顺序处理同一份草稿，也能分别从原文生成备选。普通 writer 在本地运行，writer_job 需要显式指定项目和服务权限。[Vim 连接器](../sdk/editor/inkflow.vim)可主动提供选区、续写上下文或监听当前缓冲区。普通输入框不会因此开放整份文档。

## 安装与运行边界

- [静态词典](../source/lexicon/src/lib.rs)共用只读格式。构建端与 CLI 共用 Rust 编译器。方案独立绑定布局、读音、直接码表和辅助映射。个人词条和学习记录不进入编译。
- 拼音方案首次获得焦点时后台校验[词典](../source/engine/src/dictionary.rs)。输入时按需映射，英文、术语、拆字、表情和简繁转换按键查表。闲置 30 秒后，未组词的会话释放引用。最后一个使用者退出后解除映射，保留已校验的文件句柄和布局信息。
- Rune 候选窗按需启动。隐藏并闲置 30 秒后，Fcitx5 关闭绘制进程，Windows 面板释放绘制器并保留通信入口。Fcitx5 等待 Rune 就绪时先显示系统候选。独立插件窗口按自己的生命周期运行。
- [方案](../source/project-data/src/schemes.rs)可带布局、[只读码表](../source/lexicon/src/lib.rs)、选项和[算法](../source/engine/src/module.rs)。纯数据方案不启动脚本执行器。脚本由随包的 `inkflow-dict --scheme-worker` 在独立进程内执行，通过私有管道获取受限快照和本方案查表结果。超时终止执行器，迟到结果失效。raw 可直接转写，方案可声明一键多解、物理位置绑定和编辑决策，也可向原生组句提供读音、词边和权重。临时输入与默认方案共用装配和回执。组合状态、选择和投递归引擎与平台，脚本不能调用插件服务。全局只读 `settings.scheme`，应用覆盖优先，空 ID 表示直通。
- [本地导入](../source/desktop/src/scheme_package.rs)检查清单、许可和表摘要。大表按内容单独存储。Store 发布按摘要引用的方案对象、应用规则、快捷键和插件索引。[引擎资源层](../source/engine/src/resources.rs)按使用情况加载方案正文并复用词典和索引。最后一个使用者闲置后释放脚本进程、内联表和只读映射，保留主词典及最多 8 个已验证索引的句柄。已安装的本地功能可在退出 CLI 后继续使用。
- [协议定义](../source/bindings/spec/protocol.json)生成按键、面板和 Windows 管道绑定。组合编辑同时复核当前页令牌、路由版本及方案身份，空闲扩展使用路由戳。写回按独立回执核对。
