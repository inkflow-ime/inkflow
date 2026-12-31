# 自动生成的绘图接口和测量接口

| TypeScript 名称 | 参数 | Rust 来源 | 方式 |
|---|---|---|---|
| `path.moveTo` | `p: Point` | `Path::move_to` | 生成调用 |
| `path.lineTo` | `p: Point` | `Path::line_to` | 生成调用 |
| `path.quadTo` | `c: Point, p: Point` | `Path::quad_to` | 生成调用 |
| `path.cubicTo` | `c1: Point, c2: Point, p: Point` | `Path::cubic_to` | 生成调用 |
| `path.polygon` | `points: readonly Point[]` | `Path::polygon` | 生成调用 |
| `path.close` | `无` | `Path::close` | 生成调用 |
| `draw.stroke` | `points: readonly Point[], width: number, color: Ink` | `Shape::stroke` | 生成调用 |
| `draw.strokeWith` | `points: readonly Point[], closed: boolean, width: number, cap: LineCap, color: Ink` | `Shape::stroke_with` | 生成调用 |
| `draw.line` | `a: Point, b: Point, width: number, cap: LineCap, color: Ink` | `Shape::line` | 生成调用 |
| `draw.segment` | `a: Point, b: Point, width: number, cap: LineCap, color: Ink` | `Shape::segment` | 生成调用 |
| `draw.fill` | `points: readonly Point[], color: Ink` | `Shape::fill` | 生成调用 |
| `draw.fillCrisp` | `points: readonly Point[], color: Ink` | `Shape::fill_crisp` | 生成调用 |
| `draw.rect` | `rect: Rect, color: Ink` | `Shape::rect` | 生成调用 |
| `draw.roundedRect` | `rect: Rect, radius: number, color: Ink` | `Shape::rounded_rect` | 生成调用 |
| `draw.roundedRectCorners` | `rect: Rect, radii: Radii, color: Ink` | `Shape::rounded_rect_corners` | 生成调用 |
| `draw.strokePath` | `path: readonly PathOp[], width: number, cap: LineCap, color: Ink` | `Shape::stroke_path` | 生成调用 |
| `draw.fillPath` | `path: readonly PathOp[], color: Ink` | `Shape::fill_path` | 生成调用 |
| `draw.fillPathWith` | `path: readonly PathOp[], rule: FillRule, color: Ink` | `Shape::fill_path_with` | 生成调用 |
| `draw.fillPathCrisp` | `path: readonly PathOp[], color: Ink` | `Shape::fill_path_crisp` | 生成调用 |
| `draw.fillPathCrispWith` | `path: readonly PathOp[], rule: FillRule, color: Ink` | `Shape::fill_path_crisp_with` | 生成调用 |
| `@ime/metrics.measureText` | `text: string, size: number` | `rune_text::measure` | 手写适配，生成注册 |

## 宿主节点

`imeCanvas: BoxBase & { ops: readonly import("./graphics").DrawOp[] }`
`imePathText: BoxBase & { value: string, size: number, ink: import("./graphics").Ink, curve: readonly import("./graphics").PathOp[] }`
`imeText:BoxBase & {part:"candidate"|"number"|"preedit"|"comment",value:string,color:string,fontFamily?:string,fontSize?:number,weight?:number,tracking?:number,truncate?:boolean}`

## 扫描到且未导出的公开方法

`Path::arc`, `Path::bounds`, `Path::eq_bits`, `Path::from_svg`, `Path::hash_bits`, `Path::is_empty`, `Path::length`, `Path::new`, `Path::retained_bytes`, `Path::rotated`, `Path::sample_at`, `Path::transformed_sampler`, `Shape::clear`, `Shape::drawn`, `Shape::fill_area`, `Shape::fill_area_crisp`, `Shape::fill_diagram_path`, `Shape::fill_diagram_path_at`, `Shape::fill_diagram_path_with_budget`, `Shape::fill_svg`, `Shape::fill_svg_crisp`, `Shape::fill_svg_crisp_with`, `Shape::fill_svg_with`, `Shape::gradient`, `Shape::gradients`, `Shape::hidden`, `Shape::is_empty`, `Shape::new`, `Shape::overlaps`, `Shape::push_gradient`, `Shape::retained_bytes`, `Shape::stroke_path_styled`, `Shape::stroke_styled`, `Shape::stroke_svg`, `Shape::stroke_svg_styled`, `Shape::triangles`, `Shape::trimmed`, `Shape::view_box`, `Shape::with_capacity`, `Shape::with_fixed_arity`
