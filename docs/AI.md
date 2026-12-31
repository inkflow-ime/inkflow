# Agent CLI

Linux 使用安装目录的 `inkflow`，默认目录为 `$XDG_DATA_HOME/inkflow`，未设置时用 `~/.local/share/inkflow`。Windows 使用安装目录的 `InkFlow-CLI.exe`。外部 Agent 直接调用 CLI，无需常驻管理服务。CLI 以当前账户权限运行。由 Agent 宿主限制命令、文件、网络和执行权限。只启用可信脚本及原生程序。日常输入无需管理进程。

## 调用

下文用 `inkflow` 代表安装目录中的可执行文件。未加入 PATH 时使用完整路径。

```sh
inkflow --version
inkflow --help
inkflow runtime status
inkflow config describe
inkflow project apply --schema
printf '%s' '{"kind":"scheme","part":"example"}' | inkflow project sdk --input -
printf '%s' '{"id":"quanpin","text":"beijing ","trace":true}' | inkflow input simulate --input -
printf '%s' '{"settings":{"count":7},"mode":"commit"}' | inkflow config apply --input -
```

每次只接收一个 UTF-8 JSON 对象，最多 8 MiB。成功返回 `{"ok":true,"data":…}`，失败非零退出，stderr 返回 `error.code` 和 `error.next`。无参可省略输入。动态选项查 `config describe` 和指定作品的 `project read`。具体字段以对应操作的 `--schema` 为准。

## 变更

支持 `mode` 的操作省略时只预览。提交用 `"mode":"commit"`。若 `preview_required` 为真，保留原请求并附 `data.preview_id`。词库范围变更还需预览返回的 `revision`。冲突后重新读取，勿盲目重试。`publication.disk` 是磁盘快照，`observed:unknown` 表示尚无实际运行证据。通知失败先读回，再选择恢复操作。预览摘要用于核对变更，无法代替用户授权。

| 命令组 | 用法 |
| --- | --- |
| config | read 指定 group，resolve 查应用，apply 改指定字段。export 和 import 处理设置、快捷键、应用、独立词库、范围与短语六组数据，导入整体替换 |
| project | list 查版本，sdk 的 kind 选 scheme、plugin、ui。read 读取单件源码。check 静态检查，preview 显式渲染。apply 发布，select 切换方案、界面或启停插件，bind 绑定应用，share 管理偏好共享，order 和 priority 管排序，remove 移除 |
| input | simulate 指定 id、scheme、path 或 preset 之一。只用合成输入。plugins、plugin_ids、plugin_paths 指定参与者。算法需 execute，异步任务还需 tasks，原生与网络分别需 native、network。priorities 可临时指定各插件顺序，数值小的先执行。event 限定一个插件，audition=true 可派发其音效提议 |
| lexicon | compile 读取本地文件，生成新词典并返回资源描述。inspect 校验成品。两者均不安装，见[方案 SDK](../sdk/scheme/README.md#静态词典) |
| resource | import 传 path、sha256、size，fetch 用 url。list、inspect、verify 检查资源。remove 仅处理已登记且无引用的对象 |
| connection | list、describe、check 离线查看。apply 预览仅传 plugin、service，提交再通过 stdin 给 headers，或指定私有 backup。remove 撤销。修改 WebSocket 后重连 |
| draft | open、save、suggest、accept、reject 使用草稿版本、UTF-8 字节范围和预览收据 |
| history | list 查看摘要，undo 预览并撤销栈顶变更。下载、凭据及外部副作用不在撤销范围内 |
| diagnostics | read 查看脱敏诊断 |
| runtime | status 查询安装及能力。Fcitx5 可 reload 或 restart 面板。retry 重试插件 |

`config resolve` 传 `application`，可选 `field` 为 text、terminal、address、number、private。Windows 可补 class 和 title。`config dictionary` 传 path、name、action，分别用 new、append、replace 新建、追加或替换。`config clear` 的 target 选 learning、modes 或 plugin。modes 可限定 application，plugin 需 plugin 和 scope（events 或 action-动作名）。清理无法撤销。

`runtime status` 的 configuration 若为 invalid_settings、invalid_programs 或 invalid_snapshot，先保留原档案并核对版本，参见[升级说明](INSTALL.md#更新)。旧版档案不会自动迁移。

## 启停插件

以已安装的打字音效为例。以下 JSON 是传给各操作 `--input -` 的请求体，尖括号内容需替换成上一步的返回值。

1. 用 `project list` 在 `data.plugins.items` 中按 `id` 找到 `sounds`，已启用就停止。记录 `data.plugins.revision`。
2. 向 `project select` 提交 `{"kind":"plugin","id":"sounds","enabled":true,"revision":"<插件目录版本>"}` 预览。核对目标和影响范围。
3. 再向 `project select` 提交 `{"kind":"plugin","id":"sounds","enabled":true,"revision":"<同一版本>","mode":"commit","preview_id":"<data.preview_id>"}`。
4. 重新读取 `project list`，确认 `id` 为 `sounds` 的条目中 `enabled` 为 true。`publication.notification` 为 sent 只表示已发送通知，实际听感由用户确认。

停用时改为 `"enabled":false`，重新读取版本并预览。应用单独绑定的开关优先。调音量等参数用 [`config apply`](CUSTOMIZATION.md#打字音效)，无需重新发布插件。

## 仓库外制作

1. 用 `project sdk` 获取指南、示例和类型。方案目录用 `manifest.json`，插件用完整 `project.json`，界面用清单、入口和素材。用 `project check` 检查目录，`input simulate` 或 `project preview` 显式验证。传入检查返回的 digest 可拒绝变动的方案或界面。
2. 跨设备分发用 [project package](#独立作品)。方案与插件为 ZIP，界面为 JSON。
3. 单件发布使用 `project apply`。方案传 scheme 和目录 revision，插件传 plugins 数组和插件目录 revision，界面传 ui。个人主题原地更新还需 ui.theme_id 和 ui.revision。
4. 静态组合使用 `preset.json`，必填 api=1、id、license，可含 scheme、plugins、ui、settings、packs。仅使用可分发内容，外部对象按摘要单独导入。用 preset-build、preset-inspect、preset-import，或直接把对象交给 `project apply` 的 preset。activate 控制初次启用。更新与移除使用 `project list` 中 presets 对应的版本。核对 preserved，移除时保留正在使用或已经单独改动的作品。

### 从 ZIP 安装输入方案

1. 用 `project package` 传 `{"operation":"scheme-inspect","path":"<ZIP 绝对路径>"}`，核对 ID、许可和算法。静态检查不读用户目录。若 missing 非空，用 resource verify 核对本机对象，缺失时用 resource import 登记合法副本，再预览导入。只启用可信来源。
2. 读 `project list` 的 `data.revision`。向 `project package` 传 `{"operation":"scheme-import","path":"<同一路径>","activate":true,"revision":"<目录版本>"}`。按[变更流程](#变更)预览并提交。
3. 再读 `project list` 核对 `selected`，用 `project read` 查选项。激活方案不会自动打开默认关闭的选项。若方案声明了布尔选项 `auto_aux`，用 `config apply` 单独提交 `{"scheme":{"id":"<方案 ID>","values":{"auto_aux":true}},"revision":"<新目录版本>"}`。
4. 用 `input simulate` 验证合成输入，再检查目标应用的绑定。切回全拼用 `project select`，传 `kind=scheme`、`id=quanpin` 和最新目录版本。切换会保留已安装方案。

## 按键路由

`config describe` 查 routing 与 shortcut_defaults，`config read` 传 `{"group":"shortcuts"}` 只返回显式覆盖。值为 null 恢复声明，空串禁用该动作绑定。系统及输入保护优先。可用项按用户、当前方案、插件、引擎默认顺序处理，同层重叠返回 binding_conflict。条件互斥时可以共用。

```sh
printf '%s' '{"application":"editor","chord":"Tab","composing":true,"candidates":true}' | inkflow config resolve --input -
printf '%s' '{"id":"quanpin","shortcuts":{"syllable_left":"Tab"},"events":["s","h","i",{"chord":"Tab"}]}' | inkflow input simulate --input -
```

在 `config resolve` 的 `data.routing` 中，`action` 和 `source` 表示选中的动作及来源，`choices` 列出各动作的取舍原因。遇到 `binding_conflict`，根据冲突双方、应用和作用范围[调整绑定](CUSTOMIZATION.md#快捷键)，重新预览。

resolve 使用声明的模式默认值，可传 modes 覆盖限定名布尔值。simulate 可传临时 values、shortcuts。chord 与 key、position、select 和显式 flags 互斥，逐步读取合成会话。route 为所选动作及候选来源，platform_only 表示不执行平台操作。试打无法证明系统实际送达按键。方案的 project check 可加 application 预检目标应用的绑定。

## 独立作品

基础包不含功能插件。无需安装输入法即可用发布版 CLI 运行 `project package` 的 build 和 inspect。插件目录包含完整 project.json 及 objects/ 下以 SHA-256 命名的资源。主题用 ui-build，方案用 scheme-build，预设用 preset-build。输出必须是新文件。可选的 external 数组列出另行交付的资源摘要。禁转发资源始终外置。静态检查只看附件，缺少的外置对象由目标机通过 resource verify、resource import 或经授权的 resource fetch 补齐。

按作者、作品 ID 和固定标签找附件，核对发布者、权限、平台、大小及独立取得的 SHA-256。以下示例使用本地文件。对同一个请求先预览，再带 preview_id 提交。插件 revision 取 project list 返回的 plugins.revision。

```json
{
  "operation": "import",
  "path": "/absolute/path/sounds.zip",
  "revision": "<目录版本>",
  "release": {
    "source": "example.org/author/works",
    "upstream_id": "sounds",
    "version": "1.0.0",
    "tag": "sounds/v1.0.0",
    "sha256": "<附件摘要>"
  }
}
```

- 从 project list 的 origins 查询来源、版本、本地 ID 和 modified。来源由安装方提供，不能证明作者身份。不要填凭据或临时下载链接。无 release 的本地作品不自动关联来源。
- 同件更新使用对应 import 操作，增加 update 字段指定本地 ID，使用当前 revision。主题需使用首次返回的 studio ID。更新时省略 activate。若有本地编辑，先导出保存，确认替换后才传 replace_modified。重复安装返回 reused，切换由 project select 完成。
- 删除用 project remove，主动放弃本地编辑才传 discard_edits。移除后可以用 resource list 查看已登记对象。resource remove 预览列出阻塞引用，历史仍需的对象不能删除。

## 语音运行包

runtime status 的 voice 报告 absent、incomplete、incompatible 或 ready。录音与本地识别共用同版本的平台 ZIP，不自动下载。对未签名程序先核实来源。用 voice install 传 path、sha256 及显式的 trust_native，再按预览结果提交。更新用同一操作。安装程序不会启动听写或配置云端连接。再按需安装并启用可信听写插件。

先结束录音、停用使用语音的所有全局和应用级绑定，再通过 voice remove 预览并提交。Windows 仅系统目录操作需管理员权限。中断后用同一受信任附件重新提交以恢复。平台重装前先保留可恢复的旧安装介质及语音包，独立卸载语音，重新安装后再按需恢复。
