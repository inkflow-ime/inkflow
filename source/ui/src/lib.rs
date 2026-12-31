//! InkFlow host nodes and generated Rune drawing bindings.
//! Drawing budgets apply to individual canvases.
use rune::{Color, El, TextStyle, canvas};
use rune_psychoscript::{Data, DirectArgs, HostCtx, HostNode, NodeArgs, Prop, ScriptOptions, Val};
use rune_shape::{FillRule, LineCap, Path, Shape};
include!("generated.rs");

#[derive(Default)]
struct Budget {
    points: usize,
    verbs: usize,
}
fn list(v: &Data) -> Result<&[Data], String> {
    if let Data::List(items) = v {
        Ok(items)
    } else {
        Err("E_ARRAY".into())
    }
}
fn arity(cmd: &[Data], n: usize) -> Result<(), String> {
    if cmd.len() == n {
        Ok(())
    } else {
        Err("E_ARITY".into())
    }
}
fn command(cmd: &[Data]) -> Result<&str, String> {
    cmd.first()
        .and_then(Data::as_str)
        .ok_or_else(|| "E_OPCODE".into())
}
fn boolean(v: &Data, _: &mut Budget) -> Result<bool, String> {
    v.as_bool().ok_or_else(|| "E_BOOL".into())
}
fn ink(v: &Data, _: &mut Budget) -> Result<Color, String> {
    v.as_str()
        .filter(|s| matches!(s.len(), 7 | 9))
        .and_then(rune::hex)
        .ok_or_else(|| "E_COLOR".into())
}
fn number(v: &Data) -> Result<f32, String> {
    let n = v.as_f64().ok_or("E_NUMBER")?;
    if n.is_finite() && n.abs() <= COORD as f64 {
        Ok(n as f32)
    } else {
        Err("E_RANGE".into())
    }
}
fn radius(v: &Data, _: &mut Budget) -> Result<f32, String> {
    let n = number(v)?;
    if n >= 0.0 {
        Ok(n)
    } else {
        Err("E_RADIUS".into())
    }
}
fn stroke_width(v: &Data, _: &mut Budget) -> Result<f32, String> {
    let n = number(v)?;
    if n > 0.0 && n <= STROKE as f32 {
        Ok(n)
    } else {
        Err("E_STROKE".into())
    }
}
fn point(v: &Data, b: &mut Budget) -> Result<[f32; 2], String> {
    let p = list(v)?;
    arity(p, 2)?;
    b.points += 1;
    if b.points > POINTS {
        return Err("E_POINTS".into());
    }
    Ok([number(&p[0])?, number(&p[1])?])
}
fn rect(v: &Data, _: &mut Budget) -> Result<[f32; 4], String> {
    let r = list(v)?;
    arity(r, 4)?;
    let vals = [
        number(&r[0])?,
        number(&r[1])?,
        number(&r[2])?,
        number(&r[3])?,
    ];
    if vals[2] < 0.0 || vals[3] < 0.0 {
        return Err("E_RECT_SIZE".into());
    }
    Ok(vals)
}
fn radii(v: &Data, b: &mut Budget) -> Result<[f32; 4], String> {
    let r = list(v)?;
    arity(r, 4)?;
    Ok([
        radius(&r[0], b)?,
        radius(&r[1], b)?,
        radius(&r[2], b)?,
        radius(&r[3], b)?,
    ])
}
fn points(v: &Data, b: &mut Budget, min: usize) -> Result<Vec<[f32; 2]>, String> {
    let seq = list(v)?;
    if seq.len() < min || seq.len() > POINTS - b.points {
        return Err("E_POINTS".into());
    }
    seq.iter().map(|p| point(p, b)).collect()
}
fn polyline(v: &Data, b: &mut Budget) -> Result<Vec<[f32; 2]>, String> {
    points(v, b, 2)
}
fn polygon(v: &Data, b: &mut Budget) -> Result<Vec<[f32; 2]>, String> {
    points(v, b, 3)
}
fn path(v: &Data, b: &mut Budget) -> Result<Path, String> {
    let items = list(v)?;
    if items.is_empty() || items.len() > VERBS - b.verbs {
        return Err("E_VERBS".into());
    }
    b.verbs += items.len();
    let mut out = Path::new();
    for (i, item) in items.iter().enumerate() {
        let cmd = list(item)?;
        if i == 0 && !matches!(command(cmd)?, "moveTo" | "polygon") {
            return Err("E_PATH_START".into());
        }
        out = apply_path(out, cmd, b).map_err(|e| format!("{e} path[{i}]"))?;
    }
    Ok(out)
}
fn build_shape(data: &Data) -> Result<Shape, String> {
    let ops = list(data)?;
    if ops.len() > OPERATIONS {
        return Err("E_OPERATIONS".into());
    }
    let mut out = Shape::new();
    let mut budget = Budget::default();
    for (i, op) in ops.iter().enumerate() {
        out = apply_draw(out, list(op)?, &mut budget).map_err(|e| format!("{e} ops[{i}]"))?;
    }
    Ok(out)
}
fn container(a: &mut NodeArgs, mut el: El) -> El {
    for child in std::mem::take(&mut a.children) {
        el = el.child(child);
    }
    el = a.on_press(el, "onPress");
    el = a.on_hover(el, "onHover");
    el = a.on_drag(el, "onDrag");
    el = a.on_scroll(el, "onScroll");
    el = a.on_link(el, "onLink");
    a.on_middle_press(el, "onMiddlePress")
}

fn leaf(a: &NodeArgs) -> Result<(), String> {
    if a.content().is_some() || !a.children.is_empty() {
        Err("E_LEAF".into())
    } else {
        Ok(())
    }
}
fn field<'a>(a: &'a NodeArgs, key: &str) -> Result<&'a Data, String> {
    if let Some(Prop::Data(v)) = a.get(key) {
        Ok(v)
    } else {
        Err(format!("E_DATA {key}"))
    }
}
fn read_drawing(a: &NodeArgs, key: &str) -> Result<Shape, String> {
    build_shape(field(a, key)?)
}
fn read_literal(a: &NodeArgs, key: &str) -> Result<String, String> {
    a.string(key)
        .filter(|s| s.len() <= TEXT_BYTES && !s.contains(['\n', '\r']))
        .map(str::to_owned)
        .ok_or_else(|| format!("E_TEXT {key}"))
}
fn read_font_size(a: &NodeArgs, key: &str) -> Result<f32, String> {
    a.number(key)
        .filter(|n| (1.0..=FONT_MAX as f64).contains(n))
        .map(|n| n as f32)
        .ok_or_else(|| format!("E_SIZE {key}"))
}
fn read_paint(a: &NodeArgs, key: &str) -> Result<Color, String> {
    a.string(key)
        .filter(|s| matches!(s.len(), 7 | 9))
        .and_then(rune::hex)
        .ok_or_else(|| format!("E_COLOR {key}"))
}
fn read_curve(a: &NodeArgs, key: &str) -> Result<Path, String> {
    path(field(a, key)?, &mut Budget::default())
}
fn paint_canvas(shape: Shape) -> Result<El, String> {
    Ok(canvas(shape))
}
fn path_text(value: String, size: f32, ink: Color, curve: Path) -> Result<El, String> {
    let track = rune::TextPath::new(curve)
        .anchor(rune::TextAnchor::Middle)
        .start_offset_frac(0.5);
    Ok(rune::text(value)
        .font(TextStyle::new(size, 400.0))
        .color(ink)
        .text_path(track))
}
// The default text style is deliberately narrow. Real IME labels should be
// measured by scoped ID with exactly the same style as their native renderer.
fn measure_text(ctx: &mut HostCtx<'_>, args: DirectArgs<'_>) -> Result<Val, Val> {
    let text = ctx
        .with_str(args.get(0), |s| {
            (s.len() <= TEXT_BYTES).then(|| s.to_owned())
        })
        .flatten()
        .ok_or_else(|| ctx.type_error("E_TEXT"))?;
    let size = args
        .get(1)
        .as_f64()
        .filter(|n| (1.0..=FONT_MAX as f64).contains(n))
        .ok_or_else(|| ctx.type_error("E_SIZE"))?;
    let (w, h) = rune_text::measure(&text, &[], TextStyle::new(size as f32, 400.0), None);
    let out = ctx.new_object(2);
    ctx.obj_set_str(out, "width", Val::num(w as f64));
    ctx.obj_set_str(out, "height", Val::num(h as f64));
    Ok(out)
}

mod memory;
pub mod application;
pub mod assets;
mod interaction;
mod frames;
mod windows;
pub mod join;
mod shader;
pub mod surface;
pub mod theme;
mod typography;
