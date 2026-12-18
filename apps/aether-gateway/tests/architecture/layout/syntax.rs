//! Inspect declarations independently of feature selection and ignore mentions
//! of module paths in comments, documentation and literal test fixtures.

use std::path::PathBuf;
use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Ident, Item, Meta, Token};

#[derive(Default)]
pub(super) struct Source {
    pub children: Vec<PathBuf>,
    pub errors: Vec<String>,
    inline: PathBuf,
}

pub(super) fn inspect(source: &str) -> syn::Result<Source> {
    let mut result = Source::default();
    result.visit_file(&syn::parse_file(source)?);
    Ok(result)
}

pub(super) fn lower_case(name: &str, separator: char) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.split(separator).all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

fn redirects(meta: &Meta) -> bool {
    if meta.path().is_ident("path") {
        return true;
    }
    let Meta::List(list) = meta else { return false };
    // The first argument of cfg_attr is a predicate, the rest are attributes.
    list.path.is_ident("cfg_attr")
        && list
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .is_ok_and(|items| items.iter().skip(1).any(redirects))
}

impl Source {
    fn snake_case(&mut self, ident: &Ident) {
        let name = ident.unraw().to_string();
        if !lower_case(name.trim_start_matches('_'), '_') {
            self.errors.push(format!("expected snake_case for {name}"));
        }
    }
}

impl<'a> Visit<'a> for Source {
    fn visit_item_mod(&mut self, module: &'a syn::ItemMod) {
        self.snake_case(&module.ident);
        if module.attrs.iter().any(|attr| redirects(&attr.meta)) {
            self.errors
                .push(format!("path redirect for module {}", module.ident));
        }
        self.inline.push(module.ident.unraw().to_string());
        if module.content.is_none() {
            self.children.push(self.inline.clone());
        } else {
            visit::visit_item_mod(self, module);
        }
        self.inline.pop();
    }

    fn visit_macro(&mut self, invocation: &'a syn::Macro) {
        if invocation
            .path
            .segments
            .last()
            .is_some_and(|s| s.ident == "include")
        {
            self.errors
                .push("load Rust sources with mod instead of include!".into());
        }
    }

    fn visit_signature(&mut self, signature: &'a syn::Signature) {
        self.snake_case(&signature.ident);
        visit::visit_signature(self, signature);
    }

    // Foreign declarations must match the spelling exported by their library.
    fn visit_foreign_item_fn(&mut self, _: &'a syn::ForeignItemFn) {}

    fn visit_item(&mut self, item: &'a Item) {
        let constant = match item {
            Item::Const(item) => Some(&item.ident),
            Item::Static(item) => Some(&item.ident),
            _ => None,
        };
        if let Some(ident) = constant {
            let name = ident.unraw().to_string();
            let trimmed = name.trim_start_matches('_');
            if name != "_"
                && (trimmed != trimmed.to_ascii_uppercase()
                    || !lower_case(&trimmed.to_ascii_lowercase(), '_'))
            {
                self.errors
                    .push(format!("expected UPPER_SNAKE_CASE for {name}"));
            }
        }
        let ty = match item {
            Item::Struct(item) => Some(&item.ident),
            Item::Enum(item) => Some(&item.ident),
            Item::Trait(item) => Some(&item.ident),
            Item::Type(item) => Some(&item.ident),
            Item::Union(item) => Some(&item.ident),
            _ => None,
        };
        if let Some(ident) = ty {
            let name = ident.unraw().to_string();
            if !name.starts_with(|c: char| c.is_ascii_uppercase())
                || !name.bytes().all(|c| c.is_ascii_alphanumeric())
            {
                self.errors
                    .push(format!("expected UpperCamelCase for {name}"));
            }
        }
        visit::visit_item(self, item);
    }
}

#[test]
fn only_real_source_redirects_are_rejected() {
    let source = inspect(
        r##"
        // #[path = "example.rs"]
        const EXAMPLE: &str = r#"include!("sample.rs");"#;
        const SCRIPT: &str = include_str!("job.lua");
        const DATA: &[u8] = include_bytes!("test.bin");
        #[cfg_attr(test, allow(dead_code))]
        mod details {
            pub(super) mod r#type;
        }
        #[cfg(test)]
        pub(crate) mod tests;
    "##,
    )
    .unwrap();
    assert!(source.errors.is_empty(), "{:?}", source.errors);
    assert_eq!(
        source.children,
        [PathBuf::from("details/type"), PathBuf::from("tests")]
    );
    for invalid in [
        r#"#[path="old.rs"] mod old;"#,
        r#"#[cfg_attr(test, path = "legacy.rs")] mod implementation;"#,
        r#"#[cfg_attr(unix, cfg_attr(test, path="legacy.rs"))] mod example;"#,
        r#"mod tests { include! ("fixture.rs"); }"#,
        r#"fn example() { let _ = std::include!("inline.rs"); }"#,
    ] {
        assert!(!inspect(invalid).unwrap().errors.is_empty(), "{invalid}");
    }
}

#[test]
fn declarations_follow_rust_case_conventions() {
    let source = inspect(
        "mod Tests {} struct invalid_type; trait T { fn mixedCase(); } const wrongName: u8 = 0;",
    )
    .unwrap();
    assert_eq!(source.errors.len(), 4);
    assert!(
        inspect("struct Http2; impl Http2 { fn read_frame(&self) {} }")
            .unwrap()
            .errors
            .is_empty()
    );
    for name in ["", "UpperCase", "two__words", "bad_", "bad-name"] {
        assert!(!lower_case(name, '_'), "{name}");
    }
}

#[test]
fn foreign_declarations_preserve_the_linked_symbol() {
    let source =
        inspect(r#"unsafe extern "system" { fn MoveFileExW(); } fn BadName() {}"#).unwrap();
    assert_eq!(source.errors, ["expected snake_case for BadName"]);
}
