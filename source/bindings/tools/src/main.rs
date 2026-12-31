// Offline source inventory. No upstream source is executed by this scanner.
use quote::ToTokens;
use serde_json::{Value, json};
use std::{collections::BTreeMap, env, fs, path::PathBuf};
use syn::{
    FnArg, ImplItem, Item, Pat, Token, Visibility,
    parse::{Parse, ParseStream},
};

struct Atoms(Vec<String>);
impl Parse for Atoms {
    fn parse(s: ParseStream) -> syn::Result<Self> {
        let mut names = Vec::new();
        while !s.is_empty() {
            let _: syn::Ident = s.parse()?;
            let _: Token![=] = s.parse()?;
            names.push(s.parse::<syn::LitStr>()?.value());
            let _: Token![,] = s.parse()?;
        }
        Ok(Self(names))
    }
}
fn spelling(v: &impl ToTokens) -> String {
    v.to_token_stream().to_string()
}
fn signature(sig: &syn::Signature, attrs: &[syn::Attribute], file: &str) -> Value {
    let args: Vec<Value> = sig
        .inputs
        .iter()
        .filter_map(|v| match v {
            FnArg::Receiver(_) => None,
            FnArg::Typed(t) => {
                let name = match &*t.pat {
                    Pat::Ident(id) => id.ident.to_string(),
                    _ => spelling(&t.pat),
                };
                Some(json!([name, spelling(&t.ty)]))
            }
        })
        .collect();
    let attrs: Vec<_> = attrs
        .iter()
        .filter(|a| {
            a.path().is_ident("cfg")
                || a.path().is_ident("cfg_attr")
                || a.path().is_ident("deprecated")
                || a.path().is_ident("doc") && spelling(a).starts_with("# [doc (hidden")
        })
        .map(spelling)
        .collect();
    json!({"file":file,"signature":spelling(sig),"receiver":sig.receiver().map(spelling),
        "out":spelling(&sig.output),"args":args,"attrs":attrs})
}
fn main() {
    let root =
        PathBuf::from(env::args_os().nth(1).expect("pass the Rune checkout root")).join("crates");
    let mut items = BTreeMap::new();
    let mut enums = BTreeMap::new();
    let mut atoms = Vec::new();
    let mut files = vec![
        "rune-text/src/measure/widths.rs".to_string(),
        "rune-psychoscript/src/ui/atoms.rs".to_string(),
    ];
    for entry in fs::read_dir(root.join("rune-shape/src")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(format!(
                "rune-shape/src/{}",
                path.file_name().unwrap().to_str().unwrap()
            ));
        }
    }
    files.sort();
    for filename in files {
        let file = filename.as_str();
        let tree = syn::parse_file(&fs::read_to_string(root.join(file)).unwrap()).unwrap();
        for it in tree.items {
            match it {
                Item::Impl(i) if i.trait_.is_none() => {
                    let ty = spelling(&i.self_ty);
                    if !matches!(ty.as_str(), "Path" | "Shape") {
                        continue;
                    }
                    for f in i.items {
                        if let ImplItem::Fn(m) = f
                            && matches!(m.vis, Visibility::Public(_))
                        {
                            let key = format!("{}::{}", ty, m.sig.ident);
                            let mut attrs = i.attrs.clone();
                            attrs.extend(m.attrs.iter().cloned());
                            assert!(items.insert(key, signature(&m.sig, &attrs, file)).is_none());
                        }
                    }
                }
                Item::Enum(e) if matches!(e.ident.to_string().as_str(), "LineCap" | "FillRule") => {
                    let variants: Vec<_> = e
                        .variants
                        .iter()
                        .map(|v| {
                            assert!(
                                matches!(v.fields, syn::Fields::Unit) && v.discriminant.is_none()
                            );
                            v.ident.to_string()
                        })
                        .collect();
                    enums.insert(e.ident.to_string(), variants);
                }
                Item::Fn(f)
                    if file.contains("rune-text/")
                        && f.sig.ident == "measure"
                        && matches!(f.vis, Visibility::Public(_)) =>
                {
                    items.insert(
                        "rune_text::measure".to_string(),
                        signature(&f.sig, &f.attrs, file),
                    );
                }
                Item::Macro(m) if m.mac.path.is_ident("atoms") => {
                    atoms = m.mac.parse_body::<Atoms>().unwrap().0;
                }
                _ => {}
            }
        }
    }
    assert!(!atoms.is_empty() && enums.len() == 2 && items.contains_key("rune_text::measure"));
    println!(
        "{}",
        serde_json::to_string_pretty(
            &json!({"methods":items,"enums":enums,"builtin_fields":atoms})
        )
        .unwrap()
    );
}
