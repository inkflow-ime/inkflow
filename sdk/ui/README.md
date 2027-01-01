# InkFlow Rune 项目 · API 5

界面是 Rune 应用。PsychoScript 执行 JS、JSX、TS 或 TSX 模块，Rune 负责布局、文字、动画、事件、窗口和渲染。可直接使用 `@rune/ui` 和 `@inkflow`，也可按需导入随包的绘图助手。CLI 退出后已发布项目继续工作。

先读 `config describe.runtime`。Fcitx5 配合 GNOME 扩展、Windows TSF 配合 InkFlow 渲染器支持候选窗。IBus 使用系统候选窗。独立工具窗口由单独的 Rune 进程运行，启动方式见下文。

## 第一个主题

`themes/<id>/manifest.json` 必须提供 api、name 和 entry。入口文件名由作者指定。候选窗默认视口为 1152 × 64，字号 18，字重 500，左侧跟随插入点。

```json
{"api":5,"name":"墨绿列表","entry":"list.tsx","width":440,"height":236,"fontSize":17,"weight":500,"maxChars":30,"fps":0}
```

将下面的代码保存到 `list.tsx`。示例使用可选的 theme 函数，把候选、注释和方案动作放在同一列表里。

```tsx
import {theme,ime} from "../../sdk/sdk"

export default theme(s => {
  const w = Math.min(440, s.maxWidth)
  return <box w={w} h={s.height}>
    <imeFrame frameWidth={w}/>
    <imeRegion w={w} h={s.height}>
      <col key="results" w={w} h={s.height} pad={6} gap={3} radius={12}
           fill="#172432" scrollY clip>
        <imeText part="preedit" value={s.preedit} color="#D1E6F5" truncate/>
        {s.items.map(c =>
          <col key={c.id} px={12} py={6} radius={8}
               fill={c.selected ? "#255E6A" : "#172432"} hover="#286971"
               pressScale={0.98} onPress={() => ime.select(c)}>
            <row gap={8} align="center">
              <imeText part="number" value={String(c.ordinal)} color="#9DDFD6"/>
              <imeText part="candidate" value={c.label} color="#FFFFFF" truncate/>
            </row>
            {c.comment && <imeText part="comment" value={c.comment} color="#9DDFD6" truncate/>}
          </col>
        )}
        {s.actions.map(a =>
          <box key={a.id} pad={6} onPress={() => ime.dispatch(a.id)}>
            <text color="#A5D3FF">{a.label}</text>
          </box>
        )}
      </col>
    </imeRegion>
  </box>
})
```

## 四类文字与自带字体

候选窗中的拼音、候选词、序号和注释分别通过 `imeText` 的 `part` 选择样式。上面的例子可由 CLI 调用 `project sdk({"kind":"ui","part":"example"})` 获取。清单示例可搭配这份源码使用。

```json
{
  "api": 5, "name": "字样", "entry": "list.tsx", "width": 440, "height": 320,
  "fontFamily": "Noto Serif CJK SC, SimSun", "fontSize": 20, "weight": 500,
  "preeditStyle": {"fontFamily":"Noto Sans, Segoe UI", "fontSize":16, "tracking":0.5},
  "numberStyle": {"fontFamily":"DejaVu Sans Mono, Consolas", "fontSize":13},
  "commentStyle": {"fontSize":13, "weight":400}
}
```

| part | 清单字段 | 默认字号和字重 |
| --- | --- | --- |
| candidate | 清单顶层的字体字段 | 18 / 500 |
| preedit | preeditStyle | 16 / 400 |
| number | numberStyle | 12 / 600 |
| comment | commentStyle | 12 / 400 |

每组支持 `fontFamily`（系统字体名、逗号分隔的字体列表或 `asset:文件名`）、`fontSize`（整数 1 到 512）、`weight`（整数 300 到 800）和 `tracking`（−1 到 4）。`imeText` 是单行文字节点，必填 `part`、字符串 `value` 和 `color`，可用 `truncate` 省略超宽文字。上述四个样式字段也可以直接写在节点上覆盖该处样式。普通 `<text>` 由 Rune 控制，不读取这四组主题样式。把旧主题中的对应节点改成 `imeText`，包括列表展开或滚动时的分支。

`chip` 使用清单中的候选词和序号样式。提供 `commentStyle` 后有注释的候选会附带显示注释。`c.width` 和 `c.tileHeight` 包括同一块内各段文字与间距，单段尺寸可读取 `c.textWidth/height`、`c.numberWidth/numberHeight`、`c.commentWidth/commentHeight`。使用 `collection` 的主题可通过 `preeditStyle` 启用拼音行，`s.preeditWidth` 和 `s.preeditHeight` 提供实测尺寸。请为拼音行在原有 `height` 之上增加文字高度及 10 像素留白，并为较大字号预留空间。绘制自定义列表时使用 `s.preedit` 和 `c.comment`，空注释不要占位。只显示引擎提供的内容，输入框内的文字由应用绘制。

### 通过 CLI 使用本机字体和文件

1. 调用 `project sdk({"kind":"ui","part":"fonts"})` 查询本机字体名、字重和等宽标记。缺字或系统未安装时 Rune 会寻找可用字形。跨设备需要相同字形时，可随项目提供有权使用的字体文件。
2. 调用 `project read({"kind":"ui"})` 获取当前主题。默认返回可直接传回的资源对象 `{"sha256":"…","size":12345}`，无需重复上传。需要导出时指定 `include_assets:true` 获取完整 Base64。
3. 用 `resource import` 提交 path、sha256 和 size，核对文件与引用。
4. 在 `manifest.assets` 列入 `"myfont.ttf"`，在 `ui.assets` 中加入 `"myfont.ttf": {"sha256":"…","size":12345}`，对应样式设 `"fontFamily":"asset:myfont.ttf"`。资源引用只在同一台机器上有效。直接传标准 Base64 也可以。字体集合默认选注册的第一个字体族，其他字体族可写内部名称。字体不安装到系统。
5. 用 `project preview` 渲染本地源码 `{"kind":"ui","path":"./mytheme"}` 或已安装主题 `{"kind":"ui","id":"workshop"}`。两者选一。`path` 只接受输入目录或主题包。要保存图片，解码响应的 `data.png_base64` 并写入 PNG 文件。`project apply` 传完整 ui，核对预览后附 mode=commit 和 preview_id 提交。

## 发布与管理

用 `project sdk({"kind":"ui"})` 获取接口概要、限制和可选的 `parts`。传 `part:"native"` 获取完整原生窗口示例，传 `part:"types"` 获取类型声明。用 `project read({"kind":"ui","id":"workshop"})` 取得已有项目。传入历史 `version` 可读快照，更新时仍需当前 `revision`。

`project apply` 的 `ui` 包含 `manifest`、`files` 和可选的 `assets`。files 是源码文件名到完整文本的映射，必须包含 entry。创建副本时省略 `ui.theme_id` 和 `ui.revision`，顶层设置 `activate: true` 可以同时切换候选窗。更新个人项目时传入这两个字段，保留当前选择。单独预览用 `project preview`，传 kind=ui 和 path 或 id。联合发布可再传入顶层 `scheme`、方案目录 `revision` 和 `shortcuts`。详见 [方案格式](../scheme/README.md)。

## 原生 JavaScript 与独立窗口

功能插件可用[公开命令](../plugin/README.md#本地公开命令)打开 `views.window`，无需订阅输入事件。更新插件窗口脚本后，宿主会丢弃旧版本尚未交付的服务结果和窗口消息。新版界面从最近一份窗口数据恢复显示，持久业务状态由插件维护。

[原生示例](../native.json) 可作为 `ui` 整体发布。入口为 `main.js`。下面是最小候选窗。可直接使用 Rune 的模块和组件。候选窗必须导出 render，按钮和候选点击可按需添加。

```js
const ui = require("@rune/ui")
const {frame} = require("@inkflow")
let line = ""
frame.Connect(s => { line = s.items.map(c => c.text).join("  ") })
module.exports = { render() { return ui.text(line, {size:18}) } }
```

在 manifest 中声明 windows，每项包含 `surface`、`width`、`height` 和可选的 `title`。第一项为主窗，其他项登记为共享状态的附窗。每个 surface 对应入口导出的同名函数，名称唯一，保留 main。运行 `project launch({"id":"作品 ID"})`，或在本地使用 `inkflow-panel --app ID`，Windows 程序名为 `InkFlow-Panel.exe`。返回 PID 只说明进程已启动。独立进程使用启动时全局方案的服务，和候选窗各自持有脚本状态。

| @inkflow 接口 | 使用时机 |
| --- | --- |
| `frame.Connect(fn)` | 候选窗每次绘制前，含合成预览 |
| `input.Connect(fn)` | 实际输入页变化时接收快照。根据 sequence、raw 或业务条件去重 |
| `close.Connect(fn)` | 候选窗清空时释放脚本状态 |
| `key.Connect(fn)` | 独立窗口接收自身的 Rune 按键事件，包含 window、key、shift、ctrl、alt、logo |
| `window(surface, action, ...args)` | 操作同一 Rune 项目已声明的主窗或附窗，参数见下文和 [类型声明](../types.d.ts) |
| `windowEvent.Connect(fn)` | 窗口焦点或可见性改变时收到 `{window,type:"focus"或"visibility",value:boolean}` |
| `call(id, body)` | 以 Promise 调用方案声明的服务或 PsychoScript 脚本 |


### 原生窗口配置

独立 UI 项目使用 `ui.manifest.windows`，功能插件使用 `views.window.manifest.windows`。两者都用 [NativeWindow](../types.d.ts) 声明。下例是一块可拖动的悬浮工具面板。

```json
{
  "surface":"tools","title":"工具","width":300,"height":160,
  "transparent":true,"borderless":true,"resizable":false,
  "alwaysOnTop":true,"openInactive":true,"noActivate":true,
  "position":[80,100],"inputRegions":[[12,12,276,136]]
}
```

```tsx
import {window} from "@inkflow"
export default {
  render: () => <box/>,
  tools: () => <box w={300} h={160} center>
    <col w={276} h={136} fill="#18493F" radius={16}>
      <imeWindowRegion mode="drag" w={276} h={60} center>
        <text color="#FFFFFF">拖动工具面板</text>
      </imeWindowRegion>
      <box w={276} h={60} center onPress={()=>window("tools","center")}>
        <text color="#FFFFFF">居中</text>
      </box>
    </col>
  </box>
}
```

| 字段 | 行为 |
| --- | --- |
| `transparent`、`borderless`、`opacity` | 透明合成、无系统装饰、0～1 的不透明度。透明窗口需要让根元素留出未填充的区域。Linux 上不透明度应用于 Rune 内容层 |
| `position`、`centered` | 二选一。前者为桌面逻辑坐标 [x,y]，允许负数。后者在窗口所在屏幕居中 |
| `minSize`、`maxSize`、`aspectRatio`、`resizable`、`resizeAnchor` | 尺寸约束和宽高比都用 [宽,高]。最小值 [0,0] 可解除 Rune 默认下限。锚点由支持该能力的后端应用 |
| `physicalSize` | [宽,高] 物理像素，覆盖初始逻辑尺寸 |
| `visible`、`keepRunning` | 默认显示。需要隐藏后重新打开的附窗可用 `visible:false,keepRunning:true` 并由主窗调用 open。关闭没有保留的窗会销毁实例 |
| `clickThrough`、`inputRegions` | 整窗穿透会禁用本窗指针交互。Wayland 可改为指定表面局部逻辑矩形 [x,y,宽,高] 的数组，仅矩形内接收指针。空数组全穿透。两者不能同时启用。不会按透明像素自动生成轮廓 |
| `openInactive`、`noActivate` | 前者请求打开时不激活。后者还会禁止脚本 focus，并在 Windows 使用 WS_EX_NOACTIVATE。Wayland 的桌面焦点策略仍然有效 |
| `alwaysOnTop`、`skipTaskbar` | 请求置顶或从窗口列表隐藏，桌面有最终决定权 |
| `toolWindow`、`undecoratedShadow` | Windows 工具窗口和无边框阴影 |
| `colorScheme`、`backdrop` | system、light、dark。背景材质支持 none、Windows 的 mica、micaAlt、acrylic，以及有相应协议的 Wayland 合成器上的 blur |

### 脚本控制

用 surface 名调用 `window`。窗口必须属于本项目。在窗口创建后的事件中使用原生操作，预览和候选面板没有这些句柄。后端无法提供的状态允许为空。

- `window("tools","state")` 读取就绪、焦点、大小、位置、比例等。`displays` 返回 Rune 可枚举的显示器及物理像素范围。
- `open/show/hide/close/focus/center` 不带参数。设置标题用 `title` 加字符串。设置透明度用 `opacity` 加数值。
- `window("tools","position",80,100)` 移动，`resize` 或 `resizeInstant` 加宽、高。`sizeLimits` 接受最小宽高和可选最大宽高，`aspectRatio` 接受宽高，省略参数清除约束。可用 `resizeAnchor`、`colorScheme`、`backdrop` 设置枚举值。
- `minimized/maximized/fullscreen/transparent/borderless/resizable/alwaysOnTop/clickThrough` 接受布尔值。`inputRegions` 接受矩形数组，传 null 恢复整窗接收。运行时改区域会解除整窗穿透，改整窗穿透也会清掉旧区域。
- 优先用 `imeWindowRegion` 声明原生拖动区。mode 支持 drag、titlebar、threshold、client 和八个缩放方向 n、s、e、w、nw、ne、sw、se。也可在有效按下事件内调用 `drag` 或 `dragResize` 加方向。Wayland 需要当前按下事件的序列号。不要用定时器模拟拖动。
- GNOME Wayland 的位置、居中、置顶和窗口列表请求交给第 7 版 GNOME 扩展。异步结果通过 `window("tools","state").desktop` 读取。未发请求时为 null，随后为 pending、applied、constrained 或 unavailable。返回的是最近请求的桌面反馈，不会跟踪用户之后的移动。其他 Wayland 桌面没有这个 GNOME 接口。原生拖动和输入区域无需 GNOME 扩展。

本地编辑时保存源码即可触发正在使用的候选窗热更新。通过 project launch 单独启动的 UI 作品在重新启动后读取新版本。功能插件的 views.window 可独立热更新，使用 @inkflow 的 message.Connect 接收快照，post 发送字符串给所属插件。脚本更新保留业务任务，原生窗口规格、图像或着色器变化时重建窗口。详见[插件 SDK](../plugin/README.md)。内置示例见[工坊](../../themes/workshop/index.tsx)。

## 视图、布局和交互

- 入口 `theme((frame, ui) => ...)` 的第二个回调参数提供 Rune 的视图环境。直接使用 `row`、`col`、`box`、`spacer`、`text`、`rich`、`virtualList` 和 `@rune/ui`。属性和事件类型见 [types.d.ts](../types.d.ts)。需要保留滚动位置和动画状态的控件使用稳定的 key。
- 在可交互的区域外包一层 `<imeRegion w={...} h={...}>`。它为平台标记鼠标区域，区内各个子控件的事件由 Rune 分发。支持 `onPress`、`onHover`、`onDrag`、`onMiddlePress`、`onScroll`，区域还提供 `onSecondary`。滚动容器使用 `scrollX` 或 `scrollY`。区域外可以透明穿透。系统按键仍由输入法 接收。
- 默认使用清单宽高。可放一个 `<imeFrame frameWidth={w} frameHeight={h}/>` 裁出左上角的实际显示范围，不能超出清单视口。高度可省略。候选允许隐藏、重复展示、分组、只显示高亮项或替换为其他视图。不要依赖可见顺序提交候选。
- `surface(name)` 切换到同一脚本的另一个 Rune 视图。默认视图名为 `render`。名称用英文字母、数字、下划线，最多 128 字节。窗口关闭后回到默认视图。

```tsx
import {theme, surface, ime} from "../../sdk/sdk"
export default theme(s =>
  <imeRegion w={s.maxWidth} h={s.height} fill="#17342E" onPress={()=>surface("detail")}>
    <text color="#FFFFFF">{s.preedit}</text>
  </imeRegion>, {
  detail: s => <imeRegion w={s.maxWidth} h={s.height} fill="#17342E" onSecondary={()=>surface("render")}>
    <col>
      <text color="#FFFFFF" onPress={()=>surface("render")}>返回</text>
      {s.items.filter(c=>c.selected).map(c=>
        <text key={c.id} color="#FFFFFF" onPress={()=>ime.select(c)}>{c.text}</text>)}
    </col>
  </imeRegion>
})
```

## 数据与操作

在[插件任务浮层](../plugin/README.md#选择文字显示位置)中，`task` 为 true，`items` 为空，`overlay` 提供插件发给浮层的文字或待确认的草稿，`status` 提供编辑提示，`level` 是 0 至 100 的电平。编辑器预编辑由插件独立发送。任务视图的服务来自所属插件。

`composing` 表示组合仍在继续，即便原码为空。候选的 `source` 是字符串，选词仍用当前页 ID。

`Frame` 的完整字段见 [sdk.tsx](../sdk.tsx)。`language` 和 `direction`（auto、ltr、rtl）提供语言和排版提示。`raw` 是当前编码，`preedit` 是预编辑文本，`caret`、`rawCaret` 和 `selection` 使用 UTF-8 字节偏移。绘制预编辑选区使用 `displaySelection` 的两个显示偏移 [锚点, 光标]，顺序保留选择方向。`commitPreview` 可能为空。`status` 和 `pending` 表示方案状态与服务进度。`page` 从 1 开始，结合 `hasPrev` 和 `hasNext` 绘制翻页按钮。`activity`、`seconds`、`platform` 可用于调整交互。

`selectKeys` 和候选的 `selectLabel` 来自当前引擎，未定义时为空。compositionVersion 标识本次组合内容版本，翻页、异步重排和移动高亮可以只改变 sequence。canRecode 表示能否整段改码，continuation 是引擎保留的续码键。点击仍须使用当前页候选对象。`expanded` 是用户切换的展开状态。`items` 包含候选原文 `text`、按清单省略显示的 `label`、注释 `comment`、来源 `source`、高亮状态 `selected` 和测量结果。`ordinal` 从 1 开始，`id` 只对当前页有效。`actions` 是当前页的插件按钮，含 `id`、`label`、`key` 和测量值。最多八项，对应 F1 至 F8。主题可自行提供任意数量的交互控件。

从 `../../sdk/sdk` 导入 `ime`。每次实际指针事件最多发出一个编辑命令。主题没有当前输入方案的服务权限。功能插件的视图只能在项目授权范围内调用自身服务。

| 操作 | 用途 |
| --- | --- |
| `ime.select(c)` | 按当前页 ID 选中可见候选。原项按引擎引用选词，插件项使用自己的提交内容 |
| `ime.commit(text)` | 请求提交非空文本并结束组合。仍会经过上屏规则，可能被拒绝或需要确认 |
| `ime.page("next")`、`ime.page("prev")` | 请求翻页 |
| `ime.cancel()` | 取消组合 |
| `ime.dispatch(name)` | 传入当前页 actions 中的 id，调用对应插件按钮。正文由输入会话提供 |

需要后台生成候选时，用[功能插件](../plugin/README.md)提供异步建议。请勿在渲染函数中发请求。

## 绘图和动画

使用 `art`、`draw`、`path` 或 `imePathText` 绘制自定义图形，接口见 [绘图绑定](../../source/bindings/generated/API.md)。`chip` 适合用同一条路径绘制异形标签并定义鼠标区域，`pager(s,width)` 是可选的翻页按钮。使用 `pager` 时在 `s.maxWidth` 内预留 `pagerWidth(s)`，传给 `pager` 的宽度只包含正文。

`collection(view)` 只为可选的拼音行预留高度。所有页面都交给 view，主题自行读取 `s.expanded`、候选实测尺寸和可用空间。拼音行挤占候选文字空间时省略。需要自行安排拼音行时用 `theme`。

插画放不下时可以返回自定义布局，或像[工坊](../../themes/workshop/index.tsx)一样调用 `candidateStrip(s,style)`。它按需留出翻页区，候选区可横向滚动。style 指定 background、selected、hover、text、active、secondary 和 radius。

将静态 PNG 放入 `assets/`，在清单中列出文件名，如 `"assets":["idle.png","blink.png"]`。用 `sticker(name,x,y,w,h,opacity)` 放置图片，或用 `animation(s.seconds,names,fps,x,y,w,h,loop)` 切换帧。CLI 的 `ui.assets` 用文件名映射到资源对象或标准 Base64，无数据 URI 前缀。源码模块放在入口同一目录，用相对路径导入。

在清单中可选填 `"commitFrames":["heart-0.png","heart-1.png"]`。每张图也要在 `assets` 声明，固定为 64 × 64 像素，最多 8 张，计入原贴图限额。整段上屏后系统立即移除候选和点击区域，在原面板右上角向左留 10 像素，逐张显示 65 毫秒。仅使用已缓存的图像，不向脚本传递上屏文本。需要已显示的 Rune 候选页、至少 74 × 64 的面板及足够的帧缓冲空间。取消、失焦和新输入会收起动画。Linux 强制静态模式不播放，升级后请重新登录以加载新版 GNOME 扩展。

## 自定义 GPU 着色器

候选窗和独立窗口都能用 `imeShader` 给一个组件及其子树添加 Rune 的 WGSL 片元着色器。用 [微光示例](../shader.json) 作为 `project apply` 的 `ui` 参数即可发布。示例把动效放在背景层，文字和选词按钮保持清晰。

1. 调用 `project sdk(kind="ui",part="shader")`。返回的 `shader_example` 是完整项目，`shader_prelude` 是当前 Rune 自动注入的 WGSL 声明和函数。不要把它再复制进着色器。
2. 在 `ui.files` 中同时提交脚本和纯文本 `.wgsl` 文件。文件都放在项目根目录。清单的 `entry` 指向脚本。修改已有作品时用 `project read` 读取完整源码和版本，保留其余文件和资源。
3. 在 JSX 或 TSX 中写 `<imeShader shader="glow.wgsl" clock uniforms={[0.16]} w={240} h={56} fill="#102B35"/>`。JS 或 TS 可调用 `ui.imeShader({shader:"glow.wgsl", clock:true, uniforms:[0.16], w:240, h:56}, [child])`，其中 `ui` 来自 `@rune/ui`。候选窗的指针区域仍由 `imeRegion` 或候选标签定义。

下面的片元函数给已有内容添加随时间移动的青色光带。

```wgsl
@fragment
fn fs_main(p: RuneShaderIn) -> @location(0) vec4<f32> {
    let base = rune_sample_srgb(p.uv);
    let phase = p.uv.x * 6.28 + p.uv.y * 1.4 - u_rune.time * 1.7;
    let glow = (0.5 + 0.5 * cos(phase)) * rune_param(0u);
    let rgb = base.rgb + vec3<f32>(0.12, 0.92, 0.78) * glow;
    return rune_from_srgb(vec4<f32>(rgb, base.a));
}
```

| 属性 | Rune 行为 |
| --- | --- |
| `shader`、`entryPoint` | 引用文件名，默认入口为 `fs_main`。同一个文件可包含多个 `@fragment` 入口 |
| `uniforms` | 最多 64 个有限的 f32 数值。通过 `rune_param(0u)` 等按下标读取，可按当前选词和交互状态更新 |
| `textures` | 最多 4 张已声明的 PNG。用 `["noise.png", {asset:"wave.png",fit:"fill"}]` 绑定，再用 `rune_tex0(uv)`、`rune_tex1(uv)` 采样。默认拉伸，另可用 `fit` 完整显示或 `fill` 铺满裁剪 |
| `clock` | 默认关闭。开启后 Rune 更新 `u_rune.time` 并请求重绘，无需脚本定时器 |
| `pending` | GPU 管线编译期间默认 `"unshaded"` 显示原始内容。`"hidden"` 暂时隐藏整个子树 |

`rune_sample(uv)` 读到预乘透明度的子树像素。直接处理 sRGB 颜色时搭配 `rune_sample_srgb` 和 `rune_from_srgb`。着色器改变像素，布局和点击区域仍由 Rune 元素决定。

含 WGSL 的项目在候选窗自动模式下请求 GPU。强制 CPU 时保留原始内容。发布会用 Rune 的 WGSL 编译器检查源码并报告文件和行号，具体设备上的管线由 Rune 在绘制时编译。可选的 `project preview` 返回 CPU 缩略图，`shader_effects:false` 表示图中没有 GPU 效果。实际效果请在 GPU 候选窗或独立窗口查看。

## 当前宿主预算

| 项目 | 范围 |
| --- | --- |
| 每页候选 | 1 至 32，IBus 最多 16 |
| 视口 | 宽 1 至 4096，省略时为 1152。高 1 至 2160。实际可见范围还受屏幕工作区约束 |
| 清单字体 | `fontSize` 1 至 512，`weight` 300 至 800，`maxChars` 可设为正整数，省略时按宽度测量。另可指定 `fontFamily` 和 `tracking` |
| 定位 | `center` 选择居中或左侧跟随插入点。`layout:"row"` 须同时声明 `rowCost`，由宿主分配横排文字宽度 |
| 刷新 | `fps` 0 至 240。0 不要求连续刷新，Rune 动画与脚本仍可请求重绘。GPU 特效可声明 `requiresGpu:true` |
| 主题源码 | 清单 64 KiB。JS、JSX、TS、TSX 和 WGSL 的文件名与源码合计 2 MiB，不设文件数量和单文件配额。导入包最多 104 MiB |
| 字体 | .ttf、.otf、.ttc、.woff2，文件合计及解压后合计各不超过 64 MiB。资源名仅允许 1 到 48 个英文字母、数字、下划线或短横线，另加小写扩展名 |
| 图片 | 不设张数，PNG 文件合计 8 MiB，单边最多 4096 像素，解码合计 16777216 像素 |
| 窗口命中 | 平台最多接收 1200 条区域。普通列表用一个 `imeRegion` 包住，内部由 Rune 命中 |

### 横排候选宽度

在清单中按逻辑像素声明布局开销。以蛾月为例：

```json
{
  "layout": "row",
  "rowCost": { "fixed": 149, "item": 24, "gap": 0, "pager": 68 }
}
```

四项均为必填非负整数（0 至 65535）。`fixed` 是左右边距和装饰的总宽，`item` 是每个候选在 `c.width` 之外的留白，`gap` 是相邻两项之间的间距，`pager` 是有上一页或下一页时增加的宽度。可伸缩的留白填最小值。自由布局省略 `rowCost`。

宿主先扣除固定宽度、每项留白、相邻间距和翻页增量，再扣除实测序号、可见注释及标签内部间距。剩余宽度优先留给靠前的候选，缩短显示文字不影响选词上屏。若连省略号和固定内容也放不下，主题仍需提供滚动等溢出处理。

## 外部程序画面

功能插件的 Rune 视图可通过 `<imeSurface worker="processor" output="main" w={240} h={160}/>` 连接所属会话。项目通过原生任务启动程序，节点只负责显示和 Rune 布局，不执行程序。参见[通道、同步和支持范围](../plugin/README.md#外部画面)。
