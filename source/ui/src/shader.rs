//! Bind a project WGSL file to a Rune subtree. Rune owns the GPU pipeline and cache.
use rune::{ElementShader, Pixels, ShaderPending, ShaderSpec};
use rune_psychoscript::{HostNode, Prop};
use std::{collections::BTreeMap, sync::Arc};

pub(crate) type Sources = BTreeMap<String, Arc<str>>;
pub(crate) type Images = BTreeMap<String, Pixels>;

pub(crate) fn node(sources: &Sources, images: &Images, cpu: bool) -> Result<HostNode, String> {
    let mut programs = BTreeMap::new();
    for (name, source) in sources {
        // Use the same prelude as Rune's pipeline even when publishing without a GPU.
        let prelude = rune::ELEMENT_SHADER_PRELUDE_WGSL;
        let module =
            rune_wgsl::parse_and_validate(&format!("{prelude}\n{source}")).map_err(|e| {
                let line = e
                    .span
                    .map(|s| s.line.saturating_sub(prelude.split('\n').count() as u32))
                    .unwrap_or_default();
                format!("E_WGSL {name}:{line} {}", e.message)
            })?;
        let mut entries = BTreeMap::new();
        for entry in module.entry_points() {
            if entry.stage == rune_wgsl::WgslStage::Fragment {
                entries.insert(
                    entry.name.clone(),
                    ShaderSpec::with_entry_point(source.clone(), entry.name.clone()),
                );
            }
        }
        if entries.is_empty() {
            return Err(format!("E_WGSL_FRAGMENT {name}"));
        }
        programs.insert(name.clone(), entries);
    }
    let textures = if programs.is_empty() {
        Images::new()
    } else {
        images.clone()
    };
    Ok(HostNode::new("imeShader", move |a| {
        let file = a.string("shader").ok_or("E_SHADER_FILE")?;
        let entry = a.string("entryPoint").unwrap_or("fs_main");
        let spec = programs
            .get(file)
            .and_then(|m| m.get(entry))
            .ok_or_else(|| format!("E_SHADER_ENTRY {file} {entry}"))?;
        let pending = match a.string("pending") {
            None | Some("unshaded") => ShaderPending::Unshaded,
            Some("hidden") => ShaderPending::Hidden,
            _ => return Err("E_SHADER_PENDING".into()),
        };
        let mut shader = ElementShader::new(spec)
            .clock(a.flag("clock"))
            .pending(pending);
        if let Some(prop) = a.get("uniforms") {
            let Prop::Data(values) = prop else {
                return Err("E_SHADER_UNIFORMS".into());
            };
            let values = crate::list(values)?;
            if values.len() > rune::MAX_SHADER_UNIFORM_FLOATS {
                return Err("E_SHADER_UNIFORMS".into());
            }
            for v in values {
                let value = v
                    .as_f64()
                    .map(|n| n as f32)
                    .filter(|n| n.is_finite())
                    .ok_or("E_SHADER_FLOAT")?;
                shader = shader.uniform_f32(value);
            }
        }
        if let Some(prop) = a.get("textures") {
            let Prop::Data(names) = prop else {
                return Err("E_SHADER_TEXTURES".into());
            };
            let names = crate::list(names)?;
            if names.len() > rune::MAX_SHADER_TEXTURES {
                return Err("E_SHADER_TEXTURES".into());
            }
            for name in names {
                let key = name
                    .as_str()
                    .or_else(|| name.get("asset").as_str())
                    .ok_or("E_SHADER_TEXTURE")?;
                let pixels = textures
                    .get(key)
                    .ok_or_else(|| format!("E_SHADER_TEXTURE {key}"))?;
                shader = match name.get("fit").as_str() {
                    None | Some("stretch") => shader.texture(pixels),
                    Some("fit") => shader.texture_fit(pixels, rune::SurfaceFit::Fit),
                    Some("fill") => shader.texture_fit(pixels, rune::SurfaceFit::Fill),
                    _ => return Err("E_SHADER_TEXTURE_FIT".into()),
                };
            }
        }
        let el = crate::container(a, rune::el());
        Ok(if cpu { el } else { el.shader(shader) })
    })
    .props(|key| {
        matches!(
            key,
            "shader" | "entryPoint" | "clock" | "pending" | "uniforms" | "textures"
        )
    }))
}
