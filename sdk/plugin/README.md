# InkFlow 功能插件 SDK

插件可提供命令、事件、编辑动作、输入与写作规则。底层算法由[输入方案](../scheme/README.md)选择，候选界面由 [Rune](../ui/README.md) 绘制。

插件项目的 `id` 只能用 1–48 个小写英文字母、数字或下划线，规则为 `^[a-z0-9_]{1,48}$`。例如用 `nihao_greeting`，不能用 `nihao-greeting`。

## 选择插件入口

| 需要做什么 | 项目声明 | 运行方式与结果去向 |
| --- | --- | --- |
| 处理按键、生成候选、合并后排序和改写上屏 | [`input`](#输入与写作规则) | 输入会话运行规则，耗时操作交给后台任务。用户在本地启用 |
| 修改选区、续写或生成多个版本 | [`writer` 与 `writer_job`](#草稿与外部选区) | 编辑器提供本次授权的内容并确认写回。使用服务需显式指定项目 |
| 响应输入事件 | [`events`](#事件订阅与独立窗口) | 常驻实例接收分类通知。上屏事件提供字符数，不提供正文 |
| 用快捷键执行工具 | [`channels.commands`](#本地公开命令) | 常驻实例处理命令，不接收编辑目标 |
| 生成文字、展示草稿并请求上屏 | [`actions`](#快捷动作与草稿) | 键盘触发时使用私有进程。平台复核原输入框后才能写入 |
| 与其他插件交换通知、状态或调用结果 | [`channels`](#插件实时协作) | 通过订阅进程分发。可调用公开命令或声明了 `callable: true` 的动作，结果返回发起者 |
| 复用另一个项目的异步处理逻辑 | [`imports` 与 `exports`](#跨插件异步任务) | 按提供方的逻辑版本调用具名任务，传入字符串并接收一次结果 |

同一个动作可以有两种调用方式。键盘触发时，脚本收到原输入框的能力快照。其他插件调用时，动作在订阅进程的工作线程中执行，`target` 为 `null`。即使返回 `commit` 或 `review`，文字也只交给调用方。两种方式不能同时占用同一项目的同名动作。

## CLI

命令为 `inkflow 组 操作 --input -`。stdin 传一个 JSON 对象，成功读取 data，失败读取 stderr 的 error.code。用 `--schema` 查看字段。用 `project sdk` 的 `{"kind":"plugin"}` 发现示例。
## 原生程序

普通项目可增加 workers，非必需。已有 HTTP 或 WebSocket 服务直接走 services 或 sockets。只能通过 SDK 调用的库由独立适配程序加载，各平台使用对应构建产物。

~~~json
{
  "workers": {
    "processor": {
      "mode": "session",
      "targets": {
        "linux-x86_64": {"entry":"bin/processor","files":{"bin/processor":"app_linux","lib/libmodel.so":"model_linux"}},
        "windows-x86_64": {"entry":"processor.exe","files":{"processor.exe":"app_windows","model.dll":"model_windows"}}
      }
    }
  }
}
~~~

文件表从相对路径映射到 resources 的 ID。入口必须在表内，依赖查找路径由产物自身配置。使用当前 capabilities.native.target，缺少匹配平台时报告 worker_platform。路径每段只使用英文字母、数字、点、下划线、加减号，禁止越界和重复。每次启动在私有临时目录还原文件，Linux 只给声明的入口执行权限。不会自动运行安装脚本、启动 shell 或继承所有环境变量。程序不能依赖系统 PATH 来寻找自己的运行库。

**原生程序执行。** 启用插件后，首次运行和更新程序都无需批准。原生程序以当前系统账户运行，独立进程不提供沙箱。只应启用来源可靠的项目。列出项目、检查包和准备发布均不启动程序。使用 `project list` 的 `plugins.items[].runtime.native` 或 `project read` 的 `native` 查看当前平台、入口及错误信息。`bundled` 引用平台提供的程序。例如 `asr` 需另装语音包。

**一次执行。** 将 mode 写为 exec。在 jobs 异步脚本里传字符串数组和可选二进制，返回 code 和 stdout、stderr 两个字节数组，每路至多 4 MiB。在声明了 workers 的插件任务和后台候选任务中使用 job.native。不要从界面脚本直接启动程序。

~~~js
const r = await job.native.exec("converter", {args:["--raw"], stdin:audio.bytes})
if (r.code !== 0) throw new Error("conversion failed")
return new TextDecoder().decode(r.stdout)
~~~

**常驻会话。** mode 为 session。第一次 open 拉起子进程，当前实例后续任务复用它。进程随所属实例退出，close 主动结束该实例上这个程序的会话。请求按序执行，任务取消使未完成的调用失效。程序可通过通知主动回传事件。跨项目导出任务只返回执行结果。实时协作也不转交原生句柄。

~~~js
const engine = await job.native.open("processor")
const result = await engine.call("transform", {format:"float32"}, audio.bytes)
return result
~~~

- 双方使用 UTF-8，每行一个 JSON-RPC 2.0 控制对象，程序每次写完立即 flush，stdout 禁止混入日志。宿主请求带整数 id 和 bytes。读完换行后精确读取 bytes 个原始字节，再读下一行。没有二进制时 bytes 为 0。参数与消息行上限 1 MiB，调用附带的数据至多 64 MiB。结果使用 JSON，图像流走外部画面。
- 首条请求为 initialize，params 为 {"protocol":1}。返回 {"jsonrpc":"2.0","id":0,"result":{"protocol":1}}。后续响应带原请求 id 和 result 或 error。不要占用 $open、$close、$exec、$path。一次交换限时 12 秒，脚本任务总时限 15 秒，常驻会话可以跨多个任务。只处理单次任务的工具使用 exec。
- 不含 id 的通知 {"jsonrpc":"2.0","method":"progress","params":{"value":0.5}} 交给入口事件 native.event，带 name、method、params。native.ready、native.called、native.failed 分别表示握手成功、首次调用成功和程序故障。任务本身沿用 job.done 和 job.failed。
- 通过 await job.native.path("resource_id") 获取已校验资源文件路径。大模型无需传入 VM。可选听写作品的 local.ts 和[可选语音程序](../../source/voice/src/asr.rs)展示如何发送采样和结束流。更换供应商无需修改设备进程。

### 外部画面

在所属插件的独立窗口或任务视图中写 `<imeSurface worker="processor" output="main" fit="contain" w={240} h={160}/>`。output 默认为 main，fit 可选 contain、cover、stretch。图像和输入分开，点击、拖动与布局用 Rune。纯主题、静态校验、没有会话的视图只占位。独立窗口内多个组件可引用同一输出。

有视图的项目在启动会话时向程序提供 INKFLOW_SURFACES 目录。每个输出选用下列一种方式。尺寸 1 至 16384，面积至多 32 Mi 像素。output 只用小写字母、数字、下划线，最长 48 字符。视图绑定后读取 main.capabilities.json 选择通道。Linux 的 dma_buf.formats 每项为 fourcc 和十进制字符串 modifier，发送前按无符号 64 位整数解析。Windows 的 d3d12.luid 标识适配器。缺少对应能力时不要提交该类型纹理。

- **BGRA 字节帧**。写入临时文件并原子替换 main.frame。头部是小端 u64 帧号、u32 宽、u32 高，随后是紧密排列的 BGRA8。帧号变化才消费，旧帧可以被覆盖。Linux 优先使用 /dev/shm。实际合成与透明度取决于 Rune 和图形后端。
- **Linux DMA-BUF**。等 main.sock 出现后以 Unix 数据报发送 JSON，字段为 id、width、height、fourcc、modifier、offset、stride。SCM_RIGHTS 携带单平面 DMA-BUF 文件描述符和可选的完成栅栏描述符。需要显式 DRM modifier，不能发送 DRM_FORMAT_MOD_INVALID。发送前绑定同目录 main.release 接收小端 u64 的帧号，收到后才复用缓冲。至少双缓冲。视图关闭时放弃旧通道，重建时重新连接。依赖 Vulkan 设备、格式和 modifier 支持。
- **Windows D3D12**。用目录末段、输出名组成前缀 inkflow-目录末段-main。创建三个具名共享 BGRA 纹理，名称为前缀加 -0、-1、-2。就绪及释放栅栏用前缀加 -ready 和 -done。正帧号对 3 取余选槽，生产者发出对应就绪值后只写 16 字节头。复用前核对释放值，未被消费的帧不能假设已经绘制。
- 从 diagnostics_read 的插件实例 surfaces 读取 bound、received、drawn 或导入错误。用 runtime.native.items 中的 surfaceKey 对应程序。drawn 表示 Rune 完成绘制，不能证明系统已合成到可见桌面。

## 修改已安装的插件

首次写入取 `project list` 的 `data.plugins.revision`。每次插件目录提交成功后，下一次操作用提交返回的 `data.revision`（`revision_scope=plugins`）。停用后卸载也要换用新版本。发生冲突时重新查询目录，核对状态后重新预览。

`project read` 传 kind=plugin 和 id。`project apply` 传完整 plugins 数组、revision 和可选 activate。省略 mode 先预览，核对执行范围后附 mode=commit 和 preview_id 提交。`project select` 管启停，`project bind` 管应用覆盖。`config read` 传 group=plugin、key=插件 ID，`config apply` 单独提交 plugin 及插件目录版本。

## 项目源码

`project read` 默认把每个插件视图的素材表表示为 `"assets":{"reuse":"摘要"}`。仅改代码时，保留这个对象，连同项目其他字段一起交给 `project apply`。发布时会核对目录版本、插件 ID、视图名称和素材摘要。删除该字段代表该视图不再声明素材，不能用来表示沿用。

复制到新 ID、修改图片或保存独立源码时，用 `project read({kind:"plugin",id:"pet",include_assets:true})` 或 `inkflow project read --kind plugin --id pet --include-assets true` 取完整素材表。表中 `resource:` 项仍引用项目资源。跨设备分享用 `project package` 导出，资源能否随包取决于各自的分发声明。

下面的完整项目按 F8 生成一份可编辑草稿，无需录音、模型、服务或视图。

```json
{
  "id": "greeting",
  "name": "问候草稿",
  "entry": "main.ts",
  "actions": {"hello": {"trigger": "press", "key": "F8", "title": "写问候"}},
  "files": {"main.ts": "export default e => e.type === 'action' && e.edge === 'press' ? {edit:'review',text:'你好！'} : {}"}
}
```

- 项目、动作、选项、服务和任务 ID 使用 1 至 48 位小写英文字母、数字或下划线。files 是项目相对路径到源码的映射，入口为 JS 或 TS 模块，可相对导入其他模块。默认导出同步事件函数，返回对象或不返回值。耗时工作放入 jobs。
- settings 存项目默认参数。options 以选项 ID 为键，每项声明 title、type、default。可用 boolean、带 minimum 和 maximum 的 integer、带 enum 和可选 labels 的 string、device。听写选项和音效项目可供参考。
- 事件函数收到 type、合并后的 settings 和上次保存的 state。返回 `{state:{...}}` 替换整个状态对象。订阅实例与各快捷动作分别存储，内存变量仅在本实例内共享。订阅状态约每半秒写盘，正常停用时保存，强行结束可能丢失最近的更新。目录中的源码不包含状态、用户覆盖和凭据。
- 短回调使用 PsychoScript LiveSession，预算为 100 ms、200 万步、16 MiB 堆，返回 JSON 最多 64 KiB。耗时处理交给[异步任务](#异步任务)。

## 动作、模式和作用域

[提纲示例](examples/outline.json)用 Ctrl + Shift + O 开始独立输入，用 Ctrl + Shift + L 切换标题建议。声明放在项目顶层。

```json
{
  "extension": {
    "modes": {"titles":{"title":"标题建议","default":true,"lifetime":"focus"}},
    "actions": {
      "start":{"title":"输入提纲","key":"Control+Shift+O","prefix":";"},
      "titles":{"title":"切换标题建议","key":"Control+Shift+L","toggle":"titles"}
    }
  },
  "input": [{"op":"provide","scope":{"modes":{"titles":true}},"when":{"raw.prefix":";","tail.not":""},"format":["# ",{"field":"tail"}]}]
}
```

- 每个项目至多 64 个扩展动作、16 个布尔模式。局部 ID 使用 1 至 48 个小写字母、数字或下划线。改标题保留 ID。插件扩展动作选用 `prefix` 初始原码或 `toggle` 本项目模式。切换动作不得限定模式。编辑任务沿用顶层 `actions`。为已声明的公开命令在 `extension.commands.<名称>` 设置 key 或 scope，命令没有编辑权。
- `focus` 到失焦，`application` 在同一应用跨框共享，未知应用只到失焦，`runtime` 在同一输入服务中共享。值仅存内存。快捷键允许覆盖、清空和恢复默认。用户显式绑定优先，其次为当前方案、插件、引擎默认键。同级重叠拒绝发布，互斥条件可共用。组合编辑由方案的 edit 动作处理，插件命令不获得编辑权。
- 单条输入规则、动作、命令和 `extension.initial` 中的 `{"chars":"ABC","scope":{…}}` 可使用 scope。字段之间取交集。`app`、`scheme`、`capability` 各为可选的非空字符串数组，组内匹配任一值。scheme 使用实际方案 ID。`no_learning` 只能用这些静态条件。
- `modes` 中的条件须全部满足。可用本项目局部名或公开的 `scheme.<ID>.<模式>`。未知值也不匹配 false。离线草稿跳过依赖实时模式的步骤，缺少输入上下文的跨插件调用不能启动受限动作。
- 按有效规则的最大需求采集一次前文。每个任务按自己的 `beforeCursor` 字符数裁剪，当前页不匹配就不交付。开启后从下一次组合采集，关闭或撤权即停止使用。

## 输入与写作规则

项目顶层 `input` 数组声明贡献。安装后在本地启用，按应用覆盖。普通事件不提供正文。启用前请检查 `input`、任务源码、资源和服务。`predict`、`rank` 和具名 `prefer` 能读取匹配页的候选正文和原码。声明 `beforeCursor` 还可读取光标前文。`rewrite` 能读取匹配的待提交文字。插件可以把收到的数据交给原生程序或声明的网络服务。管理工具不能代为启用新增敏感规则。原生程序以当前系统账户运行。

每项使用 `op`、`scope`、`from`、`to`、`code`、`when`、`format`、`order` 中适合该环节的字段。每项目最多 64 项，同一应用合计至多 128 项，其中 `suggest`、`predict`、`rank`、`offer`、writer、writer_job、rewrite 和具名 prefer 共用 8 项上限。单个字面字段最多 256 个 UTF-8 字节，from、to、code 不能含控制字符。只在后台或编辑器命令里执行脚本。

| 操作 | 匹配与结果 |
| --- | --- |
| temporary | 空闲时用 from 中的任一字符进入临时输入，支持移动、删除、翻页、选词和取消。lookup 声明资源与查找方式、项目内词表或公开方案，ends 声明结束字符，suffix 指定附加文本 |
| map、pass、consume、emit | from 为一个非空白、非控制 Unicode 字符。分别映射为另一个键、放行、消费、输出 to。组合中的 emit 须限定 code 或条件。等优先级的重叠接管会阻止发布 |
| recode | 按下 from 且 code 匹配原码时，用 to 整段改码 |
| lexeme | 将原码 from、文本 to、整数 weight（-100 到 100）加入搜索，可与其他词条组句 |
| button | from 是按钮标题，to 是本项目任务。匹配时显示在当前页，按 F1 至 F8 或点击执行。任务接收当前预览文本，返回文本供确认 |
| provide、suggest | provide 给首页添加 to 或格式化结果。suggest 要求 code 完全匹配，任务的 input 是原码，返回一个字符串 |
| predict、offer | 后台生成结构化建议。predict 可在每个组合页运行。offer 在前端发起的聚焦或投递通知后运行，用户选择才上屏 |
| rank | 生成任务结束后，对合并并应用静态规则的候选按 ID 排序。示例见[长词优先](examples/longer.json) |
| view、annotate | view 设置状态文字，annotate 修改候选注释 |
| hide、pin、swap、replace、accept | 按 from 或 when 匹配。依次为隐藏、置顶、与 to 互换、替换整项、保留显示并指定提交正文。后两种成为插件项，不能删除或学习原词 |
| review、expand、cancel | 选中时先预览再确认、展开或取消组合。review 需再次选择同项，Esc 退出预览 |
| commit、block、confirm | 对准备写出的文字执行替换、拒绝或要求确认。confirm 每页展示 512 个字符，上下键或翻页键查看全文，空格、1、回车或选择确认，Esc 取消。外部任务终态、Fcitx5 延后补符号也使用确认页。任务写回前复核原目标和一次性许可。直通键、草稿补字不做上屏变换 |
| rewrite | 匹配 when 后后台运行 to 指定的任务，input 为当前待上屏文字，返回新字符串。脚本前后按同一规则顺序处理，最终必须由用户确认。见[信件称呼校对](examples/letter.json) |
| no_learning、prefer | 前者在打开引擎前禁用学习。后者仅在用户开启学习、同一焦点与学习域、收到有效投递回执后生效。不指定 to 时，将上次同码同来源、显示和提交内容相同的项提前。指定 to 时，由本项目任务决定排序 |
| document、reject_document、writer | 逐步替换选区子串、命中时拒绝、运行本地创作脚本。可读取本次授权的片段、上下文和本项目材料 |
| writer_job | 使用项目服务执行器的创作步骤。需在本次工作流中明确授权该项目 |

**本地条件。** code 完全匹配原码。when 最多 6 个条件，同时成立才执行。`.is` 和 `.prefix` 可传 1 至 16 个字符串组成的数组，匹配其中任意一项。字段名后可加 `.prefix`、`.suffix`、`.contains`、`.not` 或默认的 `.is`。按键可读 composing、shift、repeat 布尔值、physical 物理键码整数和 text 键字符。默认匹配未按 Shift 的按键。物理键码取平台值，未知时不匹配。IBus 没有可靠重复标记，不能匹配 repeat。组合可读 raw 和去掉第一个字符的 tail。候选可读 text、note、provider。view 的 text 是当前状态。上屏与文档只读 text。format 代替 to，按顺序拼接 1 到 12 个字符串或字段引用，可用于 emit、provide、view、annotate、replace、accept、commit。输入和候选输出上限 256 字节，上屏改写输出上限 56000 字节，仍受目标传输上限约束。

```json
[
  {"op":"map","from":"g","to":"h","code":"ni"},
  {"op":"provide","when":{"raw.prefix":";","tail.not":""},"format":["# ",{"field":"tail"}]},
  {"op":"commit","when":{"text.suffix":"好"},"format":[{"field":"text"},"！"]}
]
```

**异步上屏。** rewrite 必须声明 when。实际输入、任务终态、直接提交和配对闭符号可进入改写。试打、预编辑和草稿补字不启动脚本。脚本输出最多 56000 字节。返回空串、超限或执行失败时保留上一步文字供确认。显式拒绝用 block。等待时暂存后续文字键，最多 4096 个，退格优先删除暂存尾字。确认或取消后继续处理后续文字，目标失效时丢弃队列。插件停用或目标变化会使未完成的确认失效。

**临时方案。** 用 `"lookup":{"resource":"english","lookup":"spell"}` 声明拼写查找，拆字可用 `"lookup":{"resource":"radical","lookup":"exact"}`。引用已安装且声明 `allow_temporary:true` 的方案用 `"lookup":{"scheme":"方案ID"}`。退出后恢复原方案。

**项目内词表。** 临时输入的 `lookup` 可用 `{"lookup":"exact","entries":{"Qa":["示例"]}}`。lookup 支持 exact 精确查询或 spell 英文字母纠错。每个项目词表最多 4096 个编码，每码最多 32 项。词表随项目校验，不加载外部程序。

**选词反馈。** [本次输入偏好](examples/recall.json)用 `{"op":"prefer","to":"rank"}` 注册异步排序任务。上次选中的原项在当前同码基础页有唯一匹配时，任务收到本次 predict 输入和一个 selected 编号。可以用 changes 改动排序与注释。任务收不到历史正文或其他应用的记录。匹配不唯一、没有回执、无痕、试打、停用再启用或失去焦点时不会沿用之前的选择。

predict 和 rank 可指定 `pool`（1 到 128）请求首屏之外的候选。rank 设置 `"compact":true` 时，items 只含 id、text 和消费终点 end，适合大候选池。默认保留分段等完整信息。predict 可返回 `{"items":[{"text":"示例","span":[0,2],"weight":5}]}`。span 是当前原码的 UTF-8 字节区间，左闭右开，局部建议参与组句。items 中的 boundaries 是原码字节边界，parts 按段提供 span、source 和 reading。独立结果可以没有分段。

**排序依据。** rank 可设置 `"evidence":true`，与 compact 独立。每项增加 provider、分段数 segments、引擎分数 score 和 match。未评分、替换文字或脚本直接生成的项可为 null 分。分数越大越优，仅适合同次请求中同方案、同消费区间的候选。match 按优先级取 correction、completion、abbreviation、fuzzy、exact（含等价拼写）、other。候选编号和选词权限不变。

rank 可设置 `"debounceMs":5`（0～100，缺省 0）。在后台等待指定毫秒后启动。组合变化时取消旧请求，等待也计入本轮时限。连续输入时可减少无效的模型调用。

**合并排序。** rank 使用与 predict 相同的请求字段，items 包含该次合并的各来源候选。返回 `{"order":[2,0],"status":"长词优先"}` 可将编号 2 和 0 的项移到最前，其余保持相对次序。status 可省略。重复或越界的编号使本次结果失效。所有排序任务共用同一份候选编号。按规则顺序采纳尚未使用的编号，固定项保留位置。生成和排序共用 800 毫秒，超时丢弃未交付结果。翻页、移动高亮、选词或换码会取消本轮请求。排序保留引擎引用和实际提交值，点击、按数字、空格均按可见项处理。

**光标前文。** `predict`、`rank` 和指定任务的 `prefer` 可在单条规则上声明 `beforeCursor`，取值为 1 至 256 的整数，单位为 Unicode 码点。新增或更改读取范围后须在本地确认启用。前端在开始组合时按当前应用已启用规则的最大需求读取一次。每条规则只收到自己申请长度以内的末尾文字，未声明的规则没有该字段。组合中不追加预编辑文字。无痕或敏感输入不运行这些任务。有选区、应用未提供可用前文或缺少有效光标时，申请方收到空字符串。不要记录原码、前文或候选。

**原生候选任务。** [离线神经重排示例](examples/neural/README.md)使用独立程序和可替换权重，默认关闭前文。 `suggest`、`predict`、`rank`、具名 `prefer` 和 `offer` 的 jobs 可使用本项目声明的 [workers](#原生程序)，支持 `job.native.open`、`exec` 与 `path`。同一活动输入实例内按项目和程序名复用常驻进程。候选任务仅使用请求与响应，不接收窗口或通知事件。换键时丢弃过期结果，已发出的请求会读完响应再处理新请求。切换焦点、进入无痕、输入实例被回收或检测到授权失效时释放进程。建议让程序在初始化时加载资源，避免每个按键都读取大文件。

例如声明 `{"op":"rank","to":"sort","beforeCursor":48}`，在 `jobs.sort` 对应的脚本中调用名为 `processor` 的常驻程序。这里的 `sort` 方法由插件自行定义，返回本次请求的候选 ID 数组。

```js
const { raw, items, beforeCursor } = JSON.parse(input)
const processor = await job.native.open("processor")
const order = await processor.call("sort", { raw, items, beforeCursor })
return { order }
```

**后台候选。** to 引用本项目 jobs 的名字。predict 的 `JSON.parse(input)` 包含 raw、caret、offset、items、compositionVersion、canRecode、continuation。每个基础项具有仅本次请求有效的 id、text、note、provider。offer 只接收 event，值为 focus 或 delivered。任务最多运行 15 秒，输入至多 64 KiB，结构化结果至多 32 KiB。返回 items、changes、status 任意组合。以下为 predict 任务体。

```js
const { raw, items } = JSON.parse(input)
const match = items.find(c => c.text === "你好")
return {
  items: [{text:"标题", note:raw, commit:"## " + raw}],
  changes: match ? [{id:match.id, op:"pin"}] : []
}
```

items 最多 32 条，text 必填，note 和 commit 可省略。changes 供 predict 与具名 prefer，最多 64 条，按基础项 id 依次执行 pin、hide、annotate、replace 或 accept。后三者需要 to。字段非空、不含控制字符、最多 256 字节。越界 ID、未知字段、超限或错误结果使该次贡献失效。换页、换框、停用或开始选择会使未完成结果失效。结果没有编辑权。参见[提纲与段落](examples/outline.json)、[问候与署名](examples/phrases.json)、[输入校对](examples/proofreader.json)、[标点与称呼](examples/typography.json)和[保留原码](examples/spelling.json)。

先合并提供者，再顺序执行转换。按用户优先级、规则 order、项目 ID 和声明次序处理，较小值在前。优先级和 order 范围均为 -1000 至 1000，默认 0。相同输入的异步重算从原始页开始。示例见 [用词](examples/wording.json)、[校对](examples/review.json)、[异步建议](examples/assistant.json)和[书信用语](examples/salutation.json)。[选择回复](examples/phrasing.json) 使用动作返回 `{edit:"review", text, alternatives:[...]}`。可附 8 条非空备选，连同首条和分隔符合计至多 8192 字节。PgUp、PgDn 切换，修改文字后退出备选，组合中优先翻引擎页。回车确认，Esc 取消。调用其他插件动作不会取得输入框。

### 本地安装与启用

用 `project check` 传 kind=plugin 和 path 检查目录或 ZIP。源码用 `project apply` 发布，ZIP 用 `project package` 的 import 操作导入。已有插件用 [`project select` 启停](../../docs/AI.md#启停插件)，修改参数见[打字音效示例](../../docs/CUSTOMIZATION.md#打字音效)。

`project order` 查询快照版本，`project priority` 传 id、priority、revision 改变顺序。用 `input simulate` 指定合成输入和 plugins、plugin_paths 或 plugin_ids。异步任务须显式传 execute 与 tasks。

### 草稿与外部选区

草稿操作都接收 JSON。首次 `draft save` 传 `{"id":"memo","revision":"new","text":"初稿段落。"}`，后续使用 `draft open` 的 revision。`draft suggest` 指定 id、revision、start、end，范围为 UTF-8 字节，左闭右开。确认后 `draft accept` 或 `draft reject` 附相同的范围、版本、receipt 和 choice。接受不重跑脚本。

writer 的 to 指向项目 jobs 中的脚本。每次在新的本地 PsychoScript 环境执行，传入上一有效步骤的文本 input 和本次命令的 context，不提供网络、原生程序、资源或编辑器句柄。限 250 ms、100 万步、8 MiB 堆、128 KiB 结果。可返回 text、note、alternatives、reject。显式拒绝会停止整次建议。异常或非法输出只跳过该步，见 skipped。每个片段至多 64 KiB，单条说明至多 2048 字节。

[修订与排版](examples/editor.json)可与[提纲与段落](examples/outline.json)一起使用。建议的 options 可指定 instruction、choice 和 workflow。例如 `{"contextBytes":2048,"workflow":{"providers":["numbering"],"jobs":["numbering"],"materials":{"numbering":"经过"}}}`。
- 顶层可设 instruction、choice。contextBytes 为选区前后各取的最大字节数，默认 0，上限 32768，按 UTF-8 边界截取。也可在 workflow 中直接传 before 和 after。脚本通过 context 读取 before、after、instruction、operation、event 和本项目的 material。
- providers 指定项目与顺序，默认按已启用规则串联。materials 只给指定项目。只有同时列在 providers 和 jobs 中的项目能执行 writer_job。该步骤通过 `JSON.parse(input)` 读取 `{input,context}`，可使用项目资源和网络服务，结果结构与 writer 相同，单次最多等待 15 秒。仅向可信项目授权。
- `independent: true` 让最多 7 个具名项目分别从原文开始，依次生成完整版本。用 `draft accept` 传 choice=2 直接接受已预览的第 2 个结果。普通串联模式仍须先预览所选分支。

**Vim。** 主动加载 [inkflow.vim](../editor/inkflow.vim)。字符或整行选区退出可视模式后执行 `:InkFlowSuggest`，串联备选用 `:InkFlowSuggest 1` 重新预览。执行 `:InkFlowAccept` 或 `:InkFlowReject`。独立版本可用 `:InkFlowAccept 2`。命令可附写作要求。`:InkFlowContinue 会议提纲` 在光标字符后请求插入，默认带入此前最多 2048 个字符。设置 `b:inkflow_context_chars` 为 0 可关闭，上限 8192。

```vim
let b:inkflow_workflow = {'providers':['editor','outline'], 'independent':v:true}
InkFlowWatch
```

监听只对当前缓冲区开启，必须指定 providers。空闲时对有变化的缓冲区触发 change，保存前触发 before_save，手动请求为 manual。监听发送完整缓冲区，最多 64 KiB。结果只供预览，不自动写入或拦截保存。服务任务和空闲检查需要支持 job 的 Vim。用 `:InkFlowWatch!` 关闭。移动光标、切换窗口、改动缓冲区或只读时拒绝过期编辑。其他编辑器需提供各自的授权和写回能力。

## 事件订阅与独立窗口

每个输入宿主可启动一个订阅进程。持有当前用户作用域锁的进程负责处理请求，其他进程待机。多个订阅项目共用进程，各自拥有脚本实例、状态和队列。队列满时可能丢事件，适合做交互反馈，不能保证精确计数。

`project sdk({kind:"plugin"})` 返回 `capabilities.nativeWindows`。传 `part:"types"` 取 `windowTypes`，传 `part:"native"` 取完整原生窗口示例。把 Rune 项目放在 `views.window`，在其 manifest.windows 中声明主窗和附窗。插件的业务脚本通过快照驱动视图，视图用 `@inkflow` 的 `window` 和 `windowEvent` 操作本项目的原生窗口。无需为每种窗口单独安装插件。发布继续用 `project apply`，只更新窗口时保留其余插件源码。

例如 `{"surface":"tools","width":300,"height":160,"transparent":true,"borderless":true,"openInactive":true,"alwaysOnTop":true}`。根节点不要填满不透明背景。用 `<imeWindowRegion mode="drag">` 提供原生拖动区。Wayland 的 `inputRegions` 可指定接收指针的局部矩形。GNOME 扩展代办的操作通过 `window("tools","state").desktop` 返回结果，禁止激活仅在 Windows 上有硬保证。见 [原生窗口配置与操作](../ui/README.md#原生窗口配置)。

events 填写事件名数组。启用时收到 activate，正常停止时收到 deactivate。输入事件携带 application 和 sequence。订阅者没有编辑权。

| 事件 | 数据 |
| --- | --- |
| key.handled | category 为 typing、delete、select、commit、enter 或 enter_commit |
| mode.changed | category 为 english 或 chinese |
| input.delivery | request 为会话中的请求编号，target 为 input。status 为 delivered、blocked、cancelled、failed、partial 或 unknown。只报告前端可确认的投递状态，事件可能丢失，不能证明应用已保存 |
| input.committed | count 为平台提交文字的 Unicode 标量数。草稿里的补字不计入 |
| focus.changed | 焦点变化通知 |
| composition.changed | version 为组合版本标识 |
| candidates.changed | page 为页标识，selected 为选中位置，count 为页内数量 |

作品返回 `{play:{pack:"paw",sample:"typing",volume:50}}`。pack 是 resources 中的 sound_bank 名称，每件作品最多 32 份。使用 32 kHz、单声道、16 位小端 PCM WAV，44 字节标准头。常规库按打字 8 段、删除 2 段、翻选、提交、中文、英文各一段排列，每段 3072 帧。可增加同名加 _enter 后缀的 17920 帧回车样本。事件不带按键原值或上屏正文。

打字鲸鱼用 views.window 携带普通 Rune 项目，manifest.windows 定义窗口。返回 `{window:{total:5}}` 打开窗口并发送快照，后续返回相同字段更新，null 关闭。视图从 @inkflow 导入 message 和 post，`message.Connect(body => JSON.parse(body))` 接收序列化数据，`post("audition")` 发回 window.message 事件，入口从 body 读取字符串。窗口不能直接向编辑器写字。

## 快捷动作与草稿

actions 中的 trigger 支持 press（按一次）、hold（按住到松开）、toggle（再次触发结束）。单独修饰键只用于 hold 和 toggle。动作收到 `{type:"action",edge:"press",name,trigger,application,target}`。结束时若尚未决定结果会收到 edge 为 release 的事件。press 立即结束按键阶段，异步工作可以继续。

### 键盘编辑任务的生命周期

1. **待命。** 有可用编辑绑定时，后台预先启动私有进程并检查入口。此时不会调用动作或启动设备。
2. **受理。** 进程未就绪、动作忙或输入框缺少必需能力时，前端放行快捷键。受理后即使进程断开，也不会重放按键。
3. **执行。** 后台接收松键、确认和取消信号，管理超时及进程回收。连续预览只保留最新一条，草稿和最终结果分别保存。
4. **交付。** 进程回收后即可释放动作的独占资格。最终提交结果从产生时起最多保留 30 秒，只能交付一次。换框、启动新编辑任务或停用项目会让旧结果失效。重新启用项目不会恢复旧结果。

### 判断当前输入框的能力

通过 `project sdk({kind:"plugin"})` 查看 `capabilities.frontend`、`features`、`views.task` 和 `target`。管理端的 `target.current` 是 `unknown`。只有动作真正触发时，原生入口才知道当前输入框提供的条件。

| 动作事件字段 | 取值和用法 |
| --- | --- |
| `e.target` | 键盘触发的动作在按下和松开时收到启动快照。其他插件发起的具名调用收到 `null`，结果返回调用方 |
| `e.target.view` | `rune` 表示启动时允许请求自定义任务视图，`auxiliary` 表示使用系统辅助文字。两者都能接收 `overlay` |
| `e.target.preedit` | 布尔值，表示能否请求编辑器行内预编辑。未提供该能力时请选用浮层 |
| `e.target.position` | `verified` 表示启动时取得并核对了位置，`unknown` 表示客户端没有给出可核对的位置。两者都不会把选区、坐标或编辑权限交给脚本 |

快照不保证稍后能写入。焦点、编辑权限和已知位置由平台在交付前再次核对。未提供位置的客户端仍可在连续焦点下插入，无法检测同一输入框内所有光标变化。

```ts
export default e => {
  if (e.type !== "action") return
  if (e.edge === "release") return {edit:"commit", text:"完成"}
  if (!e.target) return {edit:"commit", text:"调用结果"}
  if (e.target.view === "rune") return {view:"task", overlay:"准备中"}
  return {overlay:"准备中"}
}
```

上例需要提供 `views.task`。仅能使用自定义视图的项目可声明 `requires:["task_view"]`，支持系统文字的项目可声明 `optional:["task_view"]`。受理前先检查必需的任务视图和预编辑能力。如果受理后检查失败，或脚本请求不可用的非空行内预编辑，工作进程在项目诊断中记录 `target_unavailable` 并结束任务。独立窗口的能力单独查询 `nativeWindows`。

### 选择文字显示位置

编辑任务可以分别更新浮层和输入框。省略字段会保留该处上一条内容，传空字符串只清空该处。任务结束或取消后两处一起清除。

| 入口返回值 | 显示效果 |
| --- | --- |
| `{overlay:"正在处理"}` | 只更新浮层，不创建编辑器预编辑 |
| `{preedit:"临时文字"}` | 只更新输入框的预编辑，不提交 |
| `{overlay:"译文",preedit:"原文"}` | 在两处显示不同内容。传入相同字符串即可同时显示同一份文字 |
| `{preedit:"",overlay:"已就绪"}` | 清除预编辑，保留浮层提示 |
| `{edit:"commit",text:result}` | 动作结束且焦点有效时提交一次最终结果 |

返回 `view:"task"` 可选用 `views.task` 的 Rune 界面。此时 `s.task` 为真，`s.items` 为空，`s.overlay` 提供浮层文字，`s.level` 提供电平，`s.status` 提供确认提示。只更新 `level` 不会改动文字。自定义界面需要自己绘制 `s.overlay`。Fcitx5 和 Windows 支持 Rune 视图。未选用自绘视图时使用平台浮层，IBus 使用辅助文本。浮层内容不会自动写进输入框。

例如听写入口把中间结果放进 `overlay`，松开后用 `edit:"commit"` 提交最终结果。`text` 只用于终态提交和确认草稿。通过 CLI 或 CLI 查看 `capabilities.features` 中的 `overlay`、`preedit` 和 `task_view`。每个文本字段最多 8192 个 UTF-8 字节，不允许控制字符。

### 草稿和录音
- 返回 `{edit:"review",text,hint}` 打开草稿，或用 commit 直接上屏、cancel 放弃。上屏和确认等到动作结束才执行。左右键移动、退格或 Delete 删除。中文模式使用当前引擎补字，完成组词后按回车确认，Esc 放弃。失焦、取消、停用或替换项目时丢弃未提交结果。
- 仅在需要设备时返回 `{capture:{device:"auto",cue:true,mute:false,audio:{format:"wav",sampleRate:16000}}}`。仅需电平时省略 audio。收到 audio.level（level）、audio.block（index、format、samples、sampleRate）、audio.end。以 默认听写 为例，识别结果由任务返回。设备独占。

## 异步任务

声明 `jobs: {recognize:"recognize.ts"}`，异步文件内容是函数体。入口返回 `{job:{name:"recognize",input:"asr"}}`，任务结束后收到 job.done（name、body）或 job.failed（name、reason）。字符串结果原样传回，其他 JSON 值序列化。订阅实例的普通任务可被新任务替换。尚未回复的命令持有任务时，另一个命令不能抢占它，调用方收到 `action_busy`。请求取消或超时后不再投递对应任务结果。输入事件启动的任务随焦点失效，窗口消息启动的任务随窗口关闭或重载失效。编辑实例同一时刻只接受一个任务。音频字节只供相应任务使用。

## 读取和编码音频

在 capture 对象中声明 `audio: {format:"wav", sampleRate:16000}`。省略 audio 或设为 null 时不额外缓存录音。省略 sampleRate 时沿用设备采样率，指定时接受 8000 至 192000 Hz 整数。宿主在分块之前连续重采样。在 audio.block 事件返回 job，对应脚本可以直接使用全局对象 `audio`。

| 字段 | 含义 |
| --- | --- |
| `bytes` | PsychoScript 原生 Uint8Array，可切片、读取、重新组装 |
| `format` | wav 为带文件头的 PCM16 WAV，pcm16 为有符号 16 位小端裸数据，float32 为小端 32 位浮点裸数据 |
| `sampleRate`、`channels` | 实际输出采样率和声道数，当前为单声道 |
| `samples`、`durationMs` | 当前段的采样点数和时长，不含文件头 |
| `index` | 从 0 开始的块号，整段为 0 |

直接使用 PsychoScript 的 `audio.bytes.toBase64()`、`audio.bytes.toBase64({alphabet:"base64url", omitPadding:true})`、`audio.bytes.toHex()` 和 `Uint8Array.fromBase64(...)`。float32 可用 `new Float32Array(audio.bytes.buffer)` 读取采样。自定义二进制协议可以用 TextEncoder 编码文本头，再用 Uint8Array 的 set、subarray 组包。宿主没有内置 MP3、Opus 编码器。

## 接入本地或云端 HTTP 服务

从已安装的听写作品用 project read 读取完整源码。录音需要单独安装语音包，作品应在 requires 声明 capture。

```json
{"asr":{"url":"https://example.invalid/transcribe","method":"POST","timeout_ms":15000}}
```

服务和脚本使用不同 ID。用 `connection describe` 查 plugin 与 service，`connection apply` 先预览目标，提交时附 headers。凭据绑定本机安装身份和精确地址。`connection remove` 撤销。

听写插件的 `jobs.recognize` 指向 recognize.ts，可用 project read 读取。它直接发送二进制并从响应中取 text。若服务需要 JSON，在该文件写入这样的函数体，按服务协议调整模型名、字段和返回路径。

```ts
const body = JSON.stringify({
  model: "your-model",
  audio: audio.bytes.toBase64(),
  sample_rate: audio.sampleRate
})
const response = await http(input, body, "application/json")
return (await response.json()).text
```

若服务需要 WAV 数据 URL，选择 wav 并把上述 audio 值改为 `"data:audio/wav;base64," + audio.bytes.toBase64()`。如果服务返回纯文本，使用 `return await response.text()`。用 project apply 发布修改后的完整项目。

`http(serviceId, body, contentType?)` 支持字符串、Uint8Array、其他 TypedArray、ArrayBuffer、DataView。POST、PUT、PATCH 优先使用第三个参数，其次使用服务声明的 content_type，默认文本为 application/json，二进制为 application/octet-stream。GET 只接受不超过 64 KiB 的文本，放入查询参数 q。编辑任务的异步脚本调用 `preview("正在处理")` 时，入口收到 `job.progress` 事件（含 name、index、body）。入口返回 `{overlay:e.body}` 或 `{preedit:e.body}` 决定进度显示位置，也可忽略。

## 分块处理

若服务能独立处理每块音频，设置 `capture.audio = {format:"pcm16",sampleRate:16000,chunks:{ms:500}}`。在每次 audio.block 事件返回 job，按 job.done 的 index 汇总结果，等 audio.end 再提交。需要连续双向会话时直接使用下文的 WebSocket 通道。

录音最长 120 秒。整段或每块编码后最多 48 MiB。带音频的脚本每次 HTTP 请求体最多 64 MiB，其他脚本最多 64 KiB。Base64 约会增加三分之一体积，PsychoScript 单个 ASCII 字符串上限为 16 MiB，长录音应优先直传二进制、降低采样率或分块。每个异步任务最多 8 次请求、共 15 秒，单个响应最多 64 KiB，脚本结果最多 56000 字节。松键后整项处理最长 25 秒。显示正文与提示按单行 UTF-8 传递，每条最多 8192 字节。

## 本地公开命令

只想通过快捷键打开工具窗口时，在项目里声明 `"channels":{"commands":["open"]}` 并提供 `views.window`。无需声明 `actions` 或订阅按键。入口可以这样处理请求。

~~~ts
export default e => {
  if (e.type === "action.call" && e.name === "open") {
    return {window: {page: "home"}, reply: {request: e.request, value: true}}
  }
}
~~~

普通命令默认无键位。可通过已授权的 `config apply` 用 `plugin.keys.open` 设置。清除覆盖使用 `null`。命令名和编辑动作名不能重复。按住、切换和单独的修饰键仍留给编辑手势。

本机快捷键传入 `from: "$user"` 和 `input: null`。命令没有编辑目标，不接收当前文本。需要参数的命令可返回 `{reply:{request:e.request,error:"input_required"}}`。其他拒绝原因统一报告 `command_rejected`。每次调用用 `request` 关联结果，脚本返回的值只交给插件调用者。CLI 管理声明和绑定，不能远程触发命令。

当目录对象不可读时，项目列表的 `plugins.error` 说明原因。单项损坏时查看 `items[].error` 和 `blocked`。目录修订包含持久引用、开关、个人覆盖和各作用范围的启用代次。停用后再启用或撤销时，旧任务不会恢复。诊断和缓存变化不会引起版本冲突。编辑动作还要核对已声明的原生程序、动作存档与实例锁。公开命令仍可独立就绪。修复对象后可在本地重新检查，避免重复执行原请求。

## 插件实时协作

打字鲸鱼是可单独安装的示例。听写插件分享录音状态和音量事件，鲸鱼据此改变表情和声波。点击鲸鱼桌上的显示器，鲸鱼会调用音效插件的试听动作。

用 `project list` 查看插件的 `channels` 和 `actions`，用 `project read` 查看具体实现。用 `project sdk({kind:"plugin"})` 检查 capabilities.channels。CLI 使用对应的 project 子命令。把下列字段放进各自的完整 plugin，回调放进对应入口文件。发布后插件直接协作，关闭 AI 连接不影响运行。

例如，计数器 `counter` 公开一个事件、一项状态和一个动作。顶层 events 仍用于订阅输入法事件。channels.events 列出插件自己发出的事件。

~~~json
{"events":["key.handled"],"channels":{"events":["milestone"],"states":["total"],"commands":["reset"]}}
~~~

~~~ts
let total = 0
export default e => {
  if (e.type === "activate") return {share:{total}}
  if (e.type === "key.handled") {
    total += 1
    if (total % 100 === 0) return {share:{total},emit:{name:"milestone",value:total}}
    return {share:{total}}
  }
  if (e.type === "action.call" && e.name === "reset") {
    total = 0
    return {share:{total},reply:{request:e.request,value:total}}
  }
}
~~~

另一个插件 `board` 订阅它，并把清零操作接到自己的快捷动作上。示例将 key 留空，使用前为 clear 绑定快捷键。示例用私有 state 记录结果，实际项目也可以直接更新 Rune 视图。

~~~json
{"channels":{"listen":[{"plugin":"counter","event":"milestone"},{"plugin":"counter","state":"total"}]},"actions":{"clear":{"trigger":"press","key":""}}}
~~~

~~~ts
export default e => {
  if (e.type === "plugin.state") return {state:{...e.state,total:e.value}}
  if (e.type === "plugin.event") return {state:{...e.state,last:e.value}}
  if (e.type === "action" && e.edge === "press")
    return {invoke:{id:"clear",plugin:"counter",action:"reset",input:null}}
  if (["action.done", "action.failed", "channel.failed"].includes(e.type)) return {edit:"cancel"}
}
~~~

- **声明与发现**　名称使用 1 至 48 个小写英文字母、数字或下划线。每组最多 128 项，不能重复。listen 每项指定一个来源和一个 event 或 state。listen、commands 或顶层 events 非空时启动常驻实例。只有快捷动作需要发起调用时也要声明 `channels:{}`。两端可分开安装，按当前应用的启用范围连接。
- **通知**　emit 只投递给当时在线的订阅者。plugin.event 和 plugin.state 均携带 from、scope、name、value。scope 为常驻实例 events 或快捷动作 action-动作名。队列满时可能丢事件，示例计数适合交互反馈。
- **状态**　share 只更新给出的公开项。按来源、实例和名称保存最新值，重复值不通知，新订阅者自动收到快照。null 撤销该项，实例退出或切换应用也会清除并通知。私有 state 的保存规则不变，插件自行决定是否持久化收到的内容。
- **常驻动作**　invoke 发起异步请求。id 在当前实例未完成的调用中唯一。目标收到 action.call，含 request、from、name、input。可立即 reply，也可留存 request，等异步任务完成再回复。调用方收到 action.done 的 value 或 action.failed 的 reason，并可用 id、from、name 匹配。目标不可用时处理 dependency_disabled、action_unavailable 等错误。用 `{cancelCall:"clear"}` 取消，常驻处理方收到 action.cancelled 和 request 后应停止对应工作。
- **快捷动作**　公开已有动作时在 actions 的对应项声明 `"callable":true`，不可与 commands 重名。程序调用复用 action 的 press 和 release，press 多出 from 和 input。按住或切换型用 `{finishCall:"clear"}` 触发松开。被调动作无编辑目标，commit 或 review 的文本只返回调用方。只有原本持有编辑目标的任务可以决定上屏。
- **限制**　使用小型 JSON 值，沿用入口返回大小预算。切换焦点会撤销依赖原输入框的调用。发起方和目标在新应用中仍可用时，独立工具可以继续并返回结果。每个订阅进程最多 64 个在途调用，120 秒超时。只有持有当前用户作用域锁的宿主能发布就绪状态和接受调用，待机宿主只跟踪焦点。接管后只处理新请求。处理过慢时合并状态，过载或协议错误可收到 channel.failed。避免相互触发的循环。音频、视频和大文件继续使用已有资源、连接和原生程序接口。

## 跨插件异步任务

用 `project read({kind:"plugin",id:"formatter"})` 获取提供方的 `logicVersion`。提供方公开的是命名异步任务。它可以没有窗口、快捷键和事件订阅，任务按需执行。

```json
{
  "id":"formatter","name":"文本处理","entry":"main.ts",
  "files":{"main.ts":"export default e => ({})","upper.ts":"return input.toUpperCase()"},
  "jobs":{"capitalize":"upper.ts"},"exports":{"upper":"capitalize"}
}
```

使用方在项目里声明 `imports`。将下例中的版本替换成上一步读到的 64 位摘要。

```json
{"convert":{"plugin":"formatter","export":"upper","version":"填入 logicVersion","optional":false}}
```

入口返回 `{job:{name:"convert",input:"hello"}}`，结果由同一实例的 `job.done` 或 `job.failed` 接收。事件的 name 是 convert。结构化数据用 JSON 字符串传递。每次调用有独立的异步脚本环境，沿用提供方的资源和服务凭据，超时和取消沿用调用方的任务生命周期。调用不会传递音频、编辑权、状态对象或设备句柄。只有编辑动作能决定是否将结果上屏。

全局和每个应用分别检查必需依赖。启用使用方前先启用提供方。移除提供方前解除必需导入。升级时可将提供方和使用方一起提交。只改 views 不影响 logicVersion。提供方停用、逻辑或生效选项变更时，关闭该提供方在调用实例中的旧原生会话。可选导入缺失时调用方可继续运行，调用返回 dependency_missing、dependency_disabled、dependency_version 或 export_missing。禁止循环依赖和导入名与本地任务名冲突。

### 一起更新提供方和调用方

用 `project read` 分别取出两个项目返回的 `plugin` 对象。下例用 `provider` 和 `consumer` 表示这两份已编辑的完整源码。

~~~js
consumer.imports.convert.version = "batch"
project apply({plugins: [provider, consumer], revision})
~~~

`"batch"` 只在本次提交内引用排在前面的提供方。Store 会先替换为精确的逻辑摘要，再校验整批项目。读取和导出的项目始终包含实际摘要。没有同批更新的提供方继续用已有的 `logicVersion`。重复 ID、缺失必需依赖、版本不符或快捷键冲突会阻止整批发布。依赖问题的 `affected` 列出调用方、导入名、提供方和应用范围，空应用名表示全局。

`history undo` 一次撤销同一批项目和关联快捷键。仅改音量时只记录该选项的前后值。之后修改其他插件不影响这次撤销。如果同一字段已被改动，撤销停止，历史保留。私有存档不参与源码撤销。

## 独立作品

插件通过公开 CLI 的 project package 发布。完整 project.json 放在项目根目录，资源位于 objects/ 下，以 SHA-256 命名。安装后通过 project read 读取源码。基础安装没有预置功能插件。

## 资源和 ZIP 包

`resource import` 传 path、sha256、size，`resource fetch` 显式下载。资源声明需 type、version、source、license、redistribute 及匹配的摘要和长度。`project package` 用 build 从完整 project.json 打包，inspect 静态检查，import 预览后带插件目录 revision 提交，export 导出已安装项目。path 是文件路径，禁止转发资源单独提供。
## 持久双向连接

在项目中声明 `sockets: {stream:{url:"wss://example.invalid/asr",timeout_ms:10000,requiresConnection:true}}`。连接头沿用上文 services.json 的项目 ID 和准确 URL 匹配规则。requiresConnection 同样可用于 HTTP。开启后本机没有匹配配置会收到 connection_missing。timeout_ms 是握手和单次发送时限，范围 100 至 30000 毫秒。项目自己决定服务握手、音频编码、结束标记和终态。下面是一个自定义协议示意，服务端约定结束后只返回一次最终文本。

```ts
export default e => {
  if (e.type === "action" && e.edge === "press")
    return {socket:{open:"stream"},capture:{audio:{format:"pcm16",sampleRate:16000,chunks:{ms:200}}}}
  if (e.type === "audio.block") return {socket:{audio:true}}
  if (e.type === "audio.end") return {socket:{text:"end"}}
  if (e.type === "socket.text") return {edit:"review",text:e.body}
  if (e.type === "socket.failed" || e.type === "socket.closed") return {edit:"cancel"}
}
```

- 每个订阅实例或编辑动作各自拥有一条连接。open 发起异步握手，成功收到 socket.open。需要先发配置的协议可以在 socket.open 发送文本，服务确认后再启动 capture。握手前发送的帧进入有界队列。
- 每次回调返回一个 socket 指令。text 发送字符串，base64 发送解码后的二进制，audio 为 true 直接转发当前音频块，close 为 true 关闭连接。一个音频块只交给一个消费者。接收 socket.text 的 body 或 socket.binary 的 base64，协议自行解析。与普通 HTTP 分块任务不同，同一条连接跨越多个音频块。
- 接收消息和直传音频帧上限 1 MiB，双向队列各 8 条，脚本返回对象仍受 64 KiB 限制。发送积压触发 backpressure 并结束连接。编辑任务结束、取消或插件停用会释放连接。socket.failed 给出 reason，不会自动重发请求。每个工作进程内 HTTP 和 WebSocket 共用 8 个并发名额。

## 独立更新界面

只更新 views 时，插件保留逻辑实例、录音、异步任务和连接。独立窗口的脚本改动调用 Rune Script.reload，支持 Rune 的 saveHotState 和 loadHotState，成功后重新发送最近一份窗口快照。窗口声明、图像、着色器变化时单独重建窗口。任务视图通过平台的当前动作通道更新。发布前模块初始化或视图检查失败不会替换已发布版本。

## 运行诊断

- 状态文件只有在不存在时才初始化。`state_read`、`state_invalid`、`state_write` 分别表示读取、格式和保存错误。修复原件或权限后重新启用。脚本或状态错误不自动循环重启。临时无法取得实例锁时最多重试三次。
- `observerFailures` 按项目记录常驻实例退出原因和版本。`upstreamDropped` 是输入端队列溢出的总次数，不能归到某个插件。订阅者过载单独计数。事件可丢弃，持续值优先使用 `share`。

先用 `project read` 获取实际安装的源码和 `native.items`。其中的 `entry` 是当前平台的程序入口，平台程序由 `bundled` 标识定位。`error` 为空只表示发现阶段没有报告缺项。判断实际调用或绘制是否成功，还需要看当前实例的事件和画面状态。SDK 的 `example` 返回示例源码。


- `project sdk` 返回 capabilities.features。项目可声明 `requires:["websocket"]` 或 `optional:["task_view"]`。缺少必需接口会拒绝发布。可选项在诊断中单列。接口存在不能证明某台设备、凭据或模型能实际使用。
- `project list` 给出已安装项目、全局开关、逻辑版本、用户配置和轻量状态。`diagnostics_read` 的 plugin 部分给出应用命中、运行实例、导入状态、资源引用者和完整性、连接配置、错误归属及 guidance。深度诊断会读取并计算资源摘要。matched 为 null 表示当前没有订阅进程报告作用域。
- `diagnostics_read` 的 `panelMemorySample` 和 `plugin.items[].runtime.windowMemorySample` 分别记录候选窗和插件窗口最近一次采样。`sampledAt` 为 Unix 秒，`pid` 标识采样进程。窗口关闭后仍可能读到上次记录。事件实例在空闲回收时更新 `runtime.instances.events.scriptAllocatedBytes`。
- `scriptLiveBytes` 记录脚本存活堆大小，`scriptAllocatedBytes` 是虚拟机分配估算，`scriptHostBytes` 是脚本宿主持有的内存，`rendererBytes` 是 Rune 统计的 GPU 资源。持续动画中只取轻量指标。没有采样或后端不支持时会返回空值或省略字段。这些数值有重叠，不能相加当作进程占用。
- instances 分 events 和 action-动作名。running 由实例锁和当前阶段共同判定，currentVersion 表示诊断是否属于当前源码，phase 记录阶段，lastError 包含 code、subject、time。dropped 表示项目订阅队列溢出的事件数，viewLoads 是已成功装载的独立窗口版本次数。异常进程退出或平台强制终止时可能显示 disconnected。连接 configured 只表示本机地址匹配。服务真实结果由任务或 socket 事件报告。

## 隔离编辑

用 `draft suggest` 传入 `{"text":"初稿","plugin_paths":["./project.json"]}`，在临时目录运行指定插件。合成建议不生成可接受的正式草稿收据。
