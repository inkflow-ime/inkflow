# 设置和诊断

## 修改配置

先取 `config describe` 的相关字段、允许值和前端能力，用 `config read` 读取目标 group。只提交差异。例如将每页候选数改为 7，`config apply` 预览用 `{"settings":{"count":7}}`，确认后在同一请求加入 mode 和 preview_id 提交，最后读回 settings。已经满足时不要重复写入。

- 快捷键先查 routing、shortcut_defaults 和 shortcuts 的显式覆盖。用 `config resolve` 传 `{"application":"editor","chord":"Tab","composing":true,"candidates":true}`，看 data.routing 的 action、source、choices。切换场景核对优先级。binding_conflict 时检查双方生效范围。null 恢复声明，空串禁用动作。
- 用 `diagnostics application` 查询实际应用标识。可传 `{"delay_ms":5000}` 留出切换窗口的时间，只查询一次。若 application 为 null，检查 source，不要用代理名猜测绑定。用 `config resolve` 确认有效值。用 `project bind` 改某应用方案或主题时取方案目录版本，先查原绑定，保留另一字段。两者都省略会清除绑定。插件绑定单独提交。
- 快捷短语按编码改，独立词库按名称整体替换。导入文件用 `config dictionary` 的 new、append 或 replace。范围用 `config scope-test` 合成试打。若配置预览返回范围 revision，将它与 preview_id 一起带回提交。
- `config import` 替换整个配置备份的六组数据。不要用它修改单项。清空学习或插件状态的 `config clear` 不可撤销。只在用户要求时操作指定对象。

## 连接与写作

`connection describe` 核对插件、服务与目的地址。直接配置时预览只传 plugin 和 service，提交才通过私密 stdin 附 headers。不要把密钥写入会话、命令参数或日志。若调用环境无法安全传密钥，让用户在可信环境提供。使用私有 backup 时不要再传 headers。

草稿按需 `draft open`，保留 revision。选区范围按 UTF-8 字节计算。检查 suggest 返回的收据和目标，再按用户意图 accept 或 reject。草稿变动后重新读取并生成建议。

## 排查

- `runtime status` 看安装、配置、前端、语音状态。用 `diagnostics read` 查宿主与面板，再检查应用覆盖和实际启用状态。只报告必要的脱敏信息。
- dictionary_missing 或 dictionary_unavailable 先检查安装是否包含匹配的词典程序及运行依赖。不要猜测 text 与 id 冲突。dictionary_timeout 可缩短合成试打。
- `history undo` 仅撤销栈顶。先查 history list 确认目标，预览后再提交。下载、凭据和外部副作用不能靠它恢复。

## 主程序更新

先查 `updates status`。`updates check` 刷新本渠道候选，`updates install` 预览版本和摘要，取得用户确认后带对应 preview_id 提交。`updates policy` 支持 off、notify、download（默认）、auto。不得把同意下载当作同意自动安装。安装后核对 --version、runtime status 与调度状态。
