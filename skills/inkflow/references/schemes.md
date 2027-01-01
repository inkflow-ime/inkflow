# 输入方案

## 从可运行示例开始

取 `project sdk` 的 `{"kind":"scheme","part":"example"}`，把 data 写为独立目录中的 manifest.json。示例使用自有读音，可先输入 ab 验证。拼写规则看 spelling，模块事件和返回值看 types，完整约束看 guide。

先选合适的 base、布局与解析方式。有限别名和简拼优先用拼写规则，码表或转写优先用数据。需要按键状态、特殊切分或自定义排序时才加算法模块，目录入口为 modules/main.js。跨方案的候选增强宜做插件。不要直接覆盖内置方案。

- `project check` 传 `{"kind":"scheme","path":"./myscheme"}`，可加 application 检查应用绑定。
- `input simulate` 传 `{"path":"./myscheme","text":"ab"}`。可带检查返回的 digest。方案来源 id、path、内联 scheme 对象、preset 四选一。
- 需要验证编辑时改用 events，不能同时传 text。例如 `{"id":"quanpin","events":["s","h","i",{"chord":"Tab"}],"trace":true}`。检查逐步 steps、路由、候选和上屏。测试删除、取消或选词时只加任务所需步骤。试打不保证操作系统送达按键。
- 自定义模块需要 execute，异步任务还需 tasks。只给可信代码必要权限。词典用 `lexicon compile` 创建新文件，再用 `lexicon inspect` 检查。遵守数据许可，保留资源摘要。不要直接覆盖运行中的词典。

## 发布

- 修改现有作品从 `project read` 的 data.source 开始，不要用历史 version 作为目录 revision。目录版从 `project list` 的 data.revision 获取。
- 自包含源码用 `project apply` 传 scheme 对象和顶层 revision。带模块或数据文件的目录优先走 scheme-build 和 scheme-import，见[发布](publishing.md)。
- 仅在用户要求时启用。切换用 `project select` 传 kind=scheme、id 和最新目录 revision。空 ID 表示直通。选项单独用 `config apply` 传 `{"scheme":{"id":"实际 ID","values":{"声明的选项":true}},"revision":"当前目录版本"}`。
- 回读 selected、effective 和目标应用绑定。对已安装方案按 id 合成试打；不要拿本地源码的结果代替。
