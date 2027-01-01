# 打包、安装和移除

已有源码直接修改请按作品指南走 project apply。分发文件和导入安装包用 `project package`，下表是 operation 的值。

| 作品 | 构建 | 检查 | 导入 | revision 来源 |
|---|---|---|---|---|
| 插件 | build | inspect | import | data.plugins.revision |
| 方案 | scheme-build | scheme-inspect | scheme-import | data.revision |
| 主题 | ui-build | ui-inspect | ui-import | 首装省略，更新取 project read 的 data.revision |
| 预设 | preset-build | preset-inspect | preset-import | 首装省略，更新取 data.presets 对应项 |

版本默认来自 project list。构建传 source 输入目录和 path 新输出文件。检查和导入只传包路径 path 及相应选项，不附 source 或 id。主题包是 JSON，插件和方案包是 ZIP。源仓库里的插件若只有 bundle.json 和分散脚本，先按发布说明组装完整项目，不能直接把目录压缩冒充安装包。

1. 检查来源、许可、声明权限、平台、版本和独立取得的摘要。资源外置时先 resource verify，缺失时用已获授权的本地文件 resource import。resource fetch 会联网。检查通过不等于可以执行原生代码。
2. 导入先预览。例如 `{"operation":"import","path":"/path/plugin.zip","revision":"当前插件目录版本"}`。有可信发布信息时按 schema 填 release。只在用户要求启用时加 activate。不要伪造来源或把凭据放入 URL。
3. 更新关联发行包先读 origins，核对本地 ID 和 modified。用对应 import、release、update 和当前 revision，省略 activate。用户未同意舍弃本地修改时不得设置 replace_modified。提交后回读目标；reused 表示复用已有版本。
4. 多件静态组合可用 preset.json，包含 api=1、id、license 及需要的 scheme、plugins、ui、settings、packs。查看 preserved，确认已保留用户更改。

## 卸载

先核对 ID、激活状态、应用绑定和依赖。移除当前主题或方案前先切回用户指定或测试前记录的选择，不能擅自改其他应用。插件如先停用，用**停用提交返回的 data.revision** 继续。主题用待删主题自身的 revision。切换或解除绑定后重新核对版本。

向 `project remove` 传 kind、id、revision，预览核对后提交，再用 project list 确认。若删除受阻，说明引用方。不要自行加 discard_edits、删除共享资源或清空历史。测试只清理本次创建且获准移除的作品。

语音运行包由 `voice install` 和 `voice remove` 单独管理。核实平台、来源及 SHA-256 后，只有获得明确原生执行授权才使用 trust_native。卸载前结束录音并处理依赖它的插件和应用绑定。
