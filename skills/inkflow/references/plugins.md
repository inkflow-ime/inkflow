# 功能插件

## 管理已有插件

从 `project list` 的 `data.plugins.items` 按 ID 查找，检查 enabled、blocked 和 error。基础安装可能没有插件。缺失时先确认可信来源，不编造安装包地址。

- 开关用 `project select`。例如已安装 sounds，开启的预览请求为 `{"kind":"plugin","id":"sounds","enabled":true,"revision":"<目录版本>"}`。停用改 false。状态已满足则无需写入。
- 应用覆盖用 `project bind` 的 plugin_id、application、enabled、revision。用 `project read` 的 bindings 查覆盖。参数用 `config read` 传 group=plugin 和 key=插件 ID，再按声明单独 `config apply` 提交 plugin 和顶层 revision。
- **目录版本**取 `project list → data.plugins.revision` 或插件 `project read → data.revision`。提交返回 `revision_scope=plugins` 时，下一次目录修改直接使用该次提交的 `data.revision`，包括停用后卸载。不要复用停用前的版本，不用作品 version、logicVersion 或方案目录版本。规则优先级另取 `project order` 的 revision。

## 创作和更新

从 `project sdk` 取 `{"kind":"plugin","part":"example"}`，把 data 作为完整 project.json。ID 为 1–48 个小写英文字母、数字或下划线，例如 nihao_greeting。用 input 处理候选和上屏，events 订阅通知，actions 承接编辑，writer 处理文稿。异步任务、原生程序和网络按需查 guide。

1. 用 `project check` 传 `{"kind":"plugin","path":"./myplugin"}`。输入规则可用下方合成请求对照启用前后。
2. 已装项目从 `project read` 的 `data.plugin` 开始，保留 ID、未改字段、视图 assets.reuse 和资源声明。不得把整个读响应当源码。
3. 用 `project apply` 提交顶层 plugins 数组和目录 revision。数组元素是完整项目对象。仅在需要启用时加 activate，不与方案、主题混发。批内依赖先放提供者，使用 SDK 声明的 batch 引用。
4. 重新读取目标，确认逻辑和启用状态。试打已安装版本时将下例的 plugin_paths 替换为 `"plugin_ids":["实际 ID"]`，检查 `data.steps[-1].candidates` 与 commit。显式选取插件试打不能证明全局已启用。

```json
{"id":"quanpin","text":"nihao","plugin_paths":["./myplugin"]}
```

事件型功能按 `input simulate --schema` 选择单个插件与一个已订阅的合成 event。按需授权 execute、tasks、native、network。音效 audition 只验证提议派发，不能确认用户听见。写作插件可用 `draft suggest` 的 text 和 plugin_paths 在合成草稿上验证。
