//! MoonBit (`*.mbt`) Tree-sitter query adapter and package-reference resolver.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query, QueryCursor, StreamingIterator, Tree};

use crate::index::ImportResolveCtx;
use crate::langs::LanguageSpec;
use crate::model::{DeclKind, ImportRef, LanguageId, SymbolSpan};
use crate::paths::dir_of;
use crate::query::{
    DeclSpec, SpanBuilder, brace_or_semi_signature, compile_query, find_first_descendant_text,
    normalize_whitespace, path_is_test_or_bench, path_module_parts, strip_quotes,
};

const SYMBOLS_SCM: &str = include_str!("../../queries/moonbit/symbols.scm");
static QUERY: OnceLock<Query> = OnceLock::new();

/// Tree-sitter language adapter for MoonBit sources (`*.mbt`).
#[derive(Debug, Default, Clone, Copy)]
pub struct MoonBitLang;

impl MoonBitLang {
    fn query(&self) -> &'static Query {
        QUERY.get_or_init(|| compile_query(&tree_sitter_moonbit::LANGUAGE.into(), SYMBOLS_SCM))
    }
}

impl LanguageSpec for MoonBitLang {
    fn language_id(&self) -> LanguageId {
        LanguageId::MoonBit
    }

    fn ts_language(&self, _path: &Path) -> Language {
        tree_sitter_moonbit::LANGUAGE.into()
    }

    fn comment_node_kinds(&self) -> &'static [&'static str] {
        &["comment", "block_comment"]
    }

    fn extract_symbols_from_tree(&self, path: &Path, source: &str, tree: &Tree) -> Vec<SymbolSpan> {
        let module = path_module_parts(path, &["mbt"]).join("::");
        let mut out = SpanBuilder::new(path, module, source);
        let path_is_test = path_is_test_or_bench(path);

        let query = self.query();
        let src = source.as_bytes();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(query, tree.root_node(), src);

        let mut seen_packages: BTreeSet<String> = BTreeSet::new();
        let mut anon_test_idx = 0usize;

        while let Some(m) = matches.next() {
            for cap in m.captures() {
                let tag = query.capture_names()[cap.index as usize];
                let node = cap.node;

                if tag == "pkg_ref" {
                    if let Ok(raw) = node.utf8_text(src) {
                        let pkg = raw.trim().trim_start_matches('@').to_owned();
                        if !pkg.is_empty() && seen_packages.insert(pkg.clone()) {
                            out.push_import(
                                node,
                                raw.trim().to_owned(),
                                ImportRef::MoonBitPackage(pkg),
                            );
                        }
                    }
                    continue;
                }

                if !is_top_level(node) {
                    continue;
                }

                let is_pub = has_pub_visibility(node, src);

                match tag {
                    "function" => {
                        let Some(raw_id) =
                            find_first_descendant_text(node, "function_identifier", src)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        else {
                            continue;
                        };
                        let (kind, name, qualified) =
                            if let Some((ty, method)) = raw_id.rsplit_once("::") {
                                (
                                    DeclKind::Method,
                                    method.trim(),
                                    format!("{}::{}", ty.trim(), method.trim()),
                                )
                            } else {
                                (DeclKind::Function, raw_id, raw_id.to_owned())
                            };
                        let body = find_child_by_kind(node, "block_expression");
                        let sig = brace_or_semi_signature(node, src, body);
                        out.push_decl(
                            DeclSpec::new(node, kind, name)
                                .qualified(qualified)
                                .public(is_pub)
                                .test(path_is_test)
                                .signature(sig),
                        );
                    }
                    "struct" => {
                        let Some(name) = first_direct_ident(node, src) else {
                            continue;
                        };
                        let sig = header_before_brace(node, src);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Struct, name)
                                .public(is_pub)
                                .signature(sig),
                        );
                    }
                    "enum" => {
                        let Some(name) = first_direct_ident(node, src) else {
                            continue;
                        };
                        let sig = header_before_brace(node, src);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Enum, name)
                                .public(is_pub)
                                .signature(sig),
                        );
                    }
                    "trait" => {
                        let Some(name) = first_direct_ident(node, src) else {
                            continue;
                        };
                        let sig = header_before_brace(node, src);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Trait, name)
                                .public(is_pub)
                                .signature(sig),
                        );
                    }
                    "type_alias" => {
                        let Some(name) = first_type_name(node, src) else {
                            continue;
                        };
                        let sig = header_before_brace(node, src)
                            .or_else(|| node.utf8_text(src).ok().map(normalize_whitespace));
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::TypeAlias, name)
                                .public(is_pub)
                                .signature(sig),
                        );
                    }
                    "function_alias" => {
                        let Some(name) = first_direct_ident(node, src) else {
                            continue;
                        };
                        let sig = node.utf8_text(src).ok().map(normalize_whitespace);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Function, name)
                                .public(is_pub)
                                .signature(sig),
                        );
                    }
                    "impl" => {
                        let Some((name, qualified)) = extract_impl_names(node, src) else {
                            continue;
                        };
                        let body = find_child_by_kind(node, "block_expression");
                        let sig = brace_or_semi_signature(node, src, body);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Method, name)
                                .qualified(qualified)
                                .public(is_pub)
                                .signature(sig),
                        );
                    }
                    "value" => {
                        let Some(name) = first_direct_ident(node, src) else {
                            continue;
                        };
                        let sig = header_before_eq(node, src);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Static, name)
                                .public(is_pub)
                                .signature(sig),
                        );
                    }
                    "const" => {
                        let Some(name) = first_direct_ident(node, src) else {
                            continue;
                        };
                        let sig = header_before_eq(node, src);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Const, name)
                                .public(is_pub)
                                .signature(sig),
                        );
                    }
                    "test" => {
                        let raw_name = find_first_descendant_text(node, "string_literal", src)
                            .map(strip_quotes)
                            .map(normalize_test_name)
                            .filter(|s| !s.is_empty());
                        let name = raw_name.unwrap_or_else(|| {
                            anon_test_idx += 1;
                            format!("test_{anon_test_idx}")
                        });
                        let body = find_child_by_kind(node, "block_expression");
                        let sig = brace_or_semi_signature(node, src, body);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Function, &name)
                                .public(false)
                                .test(true)
                                .signature(sig),
                        );
                    }
                    _ => {}
                }
            }
        }

        out.finish()
    }

    fn resolve_import(&self, ctx: &ImportResolveCtx<'_>, import: &ImportRef) -> Vec<String> {
        let ImportRef::MoonBitPackage(pkg) = import else {
            return Vec::new();
        };
        let pkg = pkg.trim_matches('/');
        if pkg.is_empty() {
            return Vec::new();
        }
        let suffix = format!("/{pkg}");

        let mut matches = Vec::new();
        for file in ctx.index.parsed_files() {
            if !file.ends_with(".mbt") || path_is_test_or_bench(Path::new(file)) {
                continue;
            }
            let dir = dir_of(file);
            if dir == pkg || dir.ends_with(&suffix) {
                matches.push(file.to_owned());
            }
        }
        matches
    }
}

fn is_top_level(node: Node<'_>) -> bool {
    node.parent()
        .is_some_and(|parent| parent.kind() == "structure")
}

fn has_pub_visibility(node: Node<'_>, src: &[u8]) -> bool {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "visibility" {
            return child
                .utf8_text(src)
                .is_ok_and(|t| t.trim_start().starts_with("pub"));
        }
        if child.utf8_text(src).is_ok_and(|t| t == "pub") {
            return true;
        }
    }
    false
}

fn find_child_by_kind<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).find(|c| c.kind() == kind)
}

fn first_direct_ident<'a>(node: Node<'_>, src: &'a [u8]) -> Option<&'a str> {
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if matches!(
            child.kind(),
            "identifier" | "lowercase_identifier" | "uppercase_identifier" | "type_identifier"
        ) && let Ok(text) = child.utf8_text(src)
        {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn first_type_name<'a>(node: Node<'_>, src: &'a [u8]) -> Option<&'a str> {
    first_direct_ident(node, src).or_else(|| {
        find_first_descendant_text(node, "identifier", src)
            .or_else(|| find_first_descendant_text(node, "lowercase_identifier", src))
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn extract_impl_names<'a>(node: Node<'_>, src: &'a [u8]) -> Option<(&'a str, String)> {
    let mut trait_name: Option<&str> = None;
    let mut for_type: Option<&str> = None;
    let mut method_name: Option<&str> = None;
    let mut saw_for = false;
    let mut saw_with = false;

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        let text = child.utf8_text(src).ok().map(str::trim).unwrap_or("");
        if text == "for" {
            saw_for = true;
            continue;
        }
        if text == "with" {
            saw_with = true;
            continue;
        }
        if !child.is_named() {
            continue;
        }
        if saw_with {
            if method_name.is_none()
                && matches!(
                    child.kind(),
                    "lowercase_identifier" | "identifier" | "function_identifier"
                )
            {
                method_name = Some(text);
            }
        } else if saw_for {
            if for_type.is_none() {
                for_type = find_first_descendant_text(child, "identifier", src)
                    .or_else(|| find_first_descendant_text(child, "type_identifier", src))
                    .or(Some(text));
            }
        } else if trait_name.is_none()
            && matches!(
                child.kind(),
                "type_name" | "qualified_type_identifier" | "identifier"
            )
        {
            trait_name = Some(text);
        }
    }

    let method = method_name?;
    let qualified = match (for_type, trait_name) {
        (Some(ty), _) => format!("{ty}::{method}"),
        (None, Some(tr)) => format!("{tr}::{method}"),
        (None, None) => method.to_owned(),
    };
    Some((method, qualified))
}

fn header_before_brace(node: Node<'_>, src: &[u8]) -> Option<String> {
    let text = node.utf8_text(src).ok()?;
    let head = text.split('{').next().unwrap_or(text);
    let cleaned = normalize_whitespace(head);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn header_before_eq(node: Node<'_>, src: &[u8]) -> Option<String> {
    let text = node.utf8_text(src).ok()?;
    let head = text.split('=').next().unwrap_or(text);
    let cleaned = normalize_whitespace(head);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn normalize_test_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_underscore = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}
