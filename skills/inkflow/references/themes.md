# Rune 主题

1. 读 `project sdk` 的 `{"kind":"ui","part":"example"}`，把返回的 `data["example.tsx.txt"]` 保存为 `main.tsx`。用 overview 和 guide 核对 API、布局和素材。按当前 SDK 建 `manifest.json` 和入口文件，清单的 entry 要和文件名一致。例如 API 5 可用 `{"api":5,"name":"薄荷","entry":"main.tsx"}`，按内容调整宽高。
2. 用实际可用宽度和文字测量布局，保留高亮、长候选、翻页和窄屏可用性。点击用 `ime.select(c)` 提交原候选，不能用视觉顺序猜编号。改候选内容交给插件。
3. 对本地目录用 `project check`，再对可信源码用 `project preview`。两者都可传 `{"kind":"ui","path":"./mytheme"}`。预览已装主题改用 `{"kind":"ui","id":"workshop"}`。**path 是输入，和 id 二选一**。
4. 将成功响应的 `data.png_base64` 解码到新 PNG 文件。有视觉能力就查看图片，检查遮挡、截断、可读性和选中态。CPU 缩略图不证明 GPU 特效、鼠标操作或真实窗口定位已生效。`panel_sandbox` 时检查宿主是否支持嵌套沙箱，不关闭隔离，不据此断定源码错误。

## 发布或修改

- 新建时将清单解析成 `ui.manifest`，所有脚本及着色器按文件名放进 `ui.files`，按需附 `ui.assets`。只在要求切换时加顶层 `activate:true`。提交后记录 `data.id`。
- 原地更新先 `project read` 传 `{"kind":"ui","id":"实际 ID"}`，省略 id 读取当前主题。个人作品用返回的 `data.theme_id` 和 `data.revision`。随包作品先创建个人副本。历史 `version` 不是写入版本。
- 单独更新时，取回读结果的 manifest、files、assets、theme_id、revision 放入 **ui 内部**，修改所需内容，完整交给 `project apply`。省略顶层 revision、activate 和 shortcuts。不要传 versions 等回读元数据。保留原素材引用，导出独立源码需要实际素材时用 `include_assets:true`。
- 另行切换用 `project select` 传 `{"kind":"ui","id":"实际 ID"}`。回读 ID、版本、目标文件及 `project list` 的 `data.ui.active`。核对安装后的渲染用 id 预览。
