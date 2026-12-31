# 扩展开发

除单独标注许可的文件和项目外，InkFlow 自有 SDK 和示例使用 [Apache-2.0](LICENSE)。独立扩展可自行选用许可，引用他人代码或资源须遵循原许可。

| 目标 | 接口 | 示例 |
| --- | --- | --- |
| 组合布局、词库、搜索和评分 | [输入方案](scheme/README.md) | [码表示例](scheme/table.tsv) |
| 组词时移动光标、按段筛选候选 | [方案编辑动作](scheme/README.md#组合期按键) | [按键试打](../docs/AI.md#按键路由) |
| 调整候选、上屏或文稿 | [功能插件](plugin/README.md) | [规则重排](plugin/examples/longer.json) · [模型重排](plugin/examples/neural/README.md) · [续写](plugin/examples/numbering.json) |
| 绘制候选窗和独立窗口 | [Rune](ui/README.md) | [青瓷](celadon/index.tsx) · [着色器](shader.json) |
| 连接编辑器选区 | [草稿与外部选区](plugin/README.md#草稿与外部选区) | [Vim](editor/inkflow.vim) |

界面项目从 `../../sdk/sdk` 导入助手。[类型声明](types.d.ts)和[绘图绑定](graphics.ts)由协议生成。安装后用 `project sdk` 查询当前版本支持的能力。
