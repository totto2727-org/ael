//! Haskell (`*.hs`) Tree-sitter query adapter and module import resolver.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query, QueryCursor, StreamingIterator, Tree};

use crate::index::ImportResolveCtx;
use crate::langs::LanguageSpec;
use crate::model::{DeclKind, ImportRef, LanguageId, SymbolSpan};
use crate::query::{
    DeclSpec, SpanBuilder, compile_query, normalize_whitespace, path_is_test_or_bench,
    path_module_parts,
};

const SYMBOLS_SCM: &str = include_str!("../../queries/haskell/symbols.scm");
static QUERY: OnceLock<Query> = OnceLock::new();

/// Tree-sitter language adapter for Haskell sources (`*.hs`).
#[derive(Debug, Default, Clone, Copy)]
pub struct HaskellLang;

impl HaskellLang {
    fn query(&self) -> &'static Query {
        QUERY.get_or_init(|| compile_query(&tree_sitter_haskell::LANGUAGE.into(), SYMBOLS_SCM))
    }
}

impl LanguageSpec for HaskellLang {
    fn language_id(&self) -> LanguageId {
        LanguageId::Haskell
    }

    fn ts_language(&self, _path: &Path) -> Language {
        tree_sitter_haskell::LANGUAGE.into()
    }

    fn comment_node_kinds(&self) -> &'static [&'static str] {
        &["comment", "haddock"]
    }

    fn extract_symbols_from_tree(&self, path: &Path, source: &str, tree: &Tree) -> Vec<SymbolSpan> {
        let src = source.as_bytes();
        let (module_path, explicit_exports) = extract_header_info(tree.root_node(), src, path);
        let mut out = SpanBuilder::new(path, module_path.clone(), source);
        let path_is_test = path_is_test_or_bench(path);

        let query = self.query();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(query, tree.root_node(), src);

        let mut signatures: BTreeMap<String, String> = BTreeMap::new();
        let mut emitted_bindings: BTreeSet<String> = BTreeSet::new();
        let mut decl_matches: Vec<(&str, Node<'_>, Option<Node<'_>>)> = Vec::new();

        while let Some(m) = matches.next() {
            let mut item_node: Option<(&str, Node<'_>)> = None;
            let mut name_node: Option<Node<'_>> = None;
            let mut module_node: Option<Node<'_>> = None;
            let mut import_node: Option<Node<'_>> = None;

            for cap in m.captures() {
                let cap_name = query.capture_names()[cap.index as usize];
                match cap_name {
                    "name" => name_node = Some(cap.node),
                    "module_name" => module_node = Some(cap.node),
                    "import_module" => import_node = Some(cap.node),
                    other => item_node = Some((other, cap.node)),
                }
            }

            let Some((tag, node)) = item_node else {
                continue;
            };

            match tag {
                "header" => {
                    if let Some(mnode) = module_node
                        && let Ok(raw_mod) = mnode.utf8_text(src)
                    {
                        let mod_name = raw_mod.trim();
                        let qualified = mod_name.replace('.', "::");
                        let short = mod_name.rsplit('.').next().unwrap_or(mod_name);
                        out.push_module(node, qualified.clone(), short, qualified, true);
                    }
                }
                "import" => {
                    if let Some(inode) = import_node
                        && let Ok(raw_mod) = inode.utf8_text(src)
                    {
                        let target = raw_mod.trim().to_owned();
                        if !target.is_empty() {
                            out.push_import(node, target.clone(), ImportRef::HaskellModule(target));
                        }
                    }
                }
                "signature" if is_top_level_decl(node) => {
                    if let Ok(sig_text) = node.utf8_text(src) {
                        let normalized = normalize_whitespace(sig_text);
                        for name in signature_names(node, src) {
                            signatures.entry(name).or_insert_with(|| normalized.clone());
                        }
                    }
                }
                _ if is_top_level_decl(node) => {
                    decl_matches.push((tag, node, name_node));
                }
                _ => {}
            }
        }

        let is_exported = |name: &str| -> bool {
            explicit_exports
                .as_ref()
                .is_none_or(|exports| exports.contains(name))
        };

        for (tag, node, name_node) in decl_matches {
            match tag {
                "function" | "bind" => {
                    let Some(name) = name_node
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    // Multiple pattern-matching equations for the same function share one symbol.
                    if !emitted_bindings.insert(name.to_owned()) {
                        continue;
                    }
                    let sig = signatures
                        .get(name)
                        .cloned()
                        .or_else(|| first_line_signature(node, src));
                    let is_test = path_is_test
                        && (name == "spec"
                            || name.starts_with("test_")
                            || name.starts_with("prop_"));
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Function, name)
                            .public(is_exported(name))
                            .test(is_test)
                            .signature(sig),
                    );
                }
                "data_type" => {
                    let Some(name) = name_node
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let sig = header_before_token(node, src, &["=", "where"]);
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Enum, name)
                            .public(is_exported(name))
                            .signature(sig),
                    );
                }
                "newtype" => {
                    let Some(name) = name_node
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let sig = header_before_token(node, src, &["=", "where"]);
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Struct, name)
                            .public(is_exported(name))
                            .signature(sig),
                    );
                }
                "type_synonym" => {
                    let Some(name) = name_node
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let sig = node.utf8_text(src).ok().map(normalize_whitespace);
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::TypeAlias, name)
                            .public(is_exported(name))
                            .signature(sig),
                    );
                }
                "class" => {
                    let Some(name) = name_node
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let sig = header_before_token(node, src, &["where"]);
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Trait, name)
                            .public(is_exported(name))
                            .signature(sig),
                    );
                }
                "instance" => {
                    let Some(class_name) = name_node
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let head_type = node
                        .child_by_field_name("patterns")
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(normalize_whitespace)
                        .unwrap_or_default();
                    let qualified = if head_type.is_empty() {
                        class_name.to_owned()
                    } else {
                        format!("{class_name}::{head_type}")
                    };
                    let sig = header_before_token(node, src, &["where"]);
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Class, class_name)
                            .qualified(qualified)
                            .public(true)
                            .signature(sig),
                    );
                }
                _ => {}
            }
        }

        out.finish()
    }

    fn resolve_import(&self, ctx: &ImportResolveCtx<'_>, import: &ImportRef) -> Vec<String> {
        let ImportRef::HaskellModule(module) = import else {
            return Vec::new();
        };
        let rel_path = format!("{}.hs", module.replace('.', "/"));
        let suffix = format!("/{rel_path}");

        let mut matches = Vec::new();
        for file in ctx.index.parsed_files() {
            if file == rel_path || file.ends_with(&suffix) {
                matches.push(file.to_owned());
            }
        }
        matches
    }
}

fn is_top_level_decl(node: Node<'_>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    matches!(parent.kind(), "declarations" | "haskell")
        && parent
            .parent()
            .is_none_or(|grand| grand.kind() == "haskell")
}

fn extract_header_info(
    root: Node<'_>,
    src: &[u8],
    path: &Path,
) -> (String, Option<BTreeSet<String>>) {
    let fallback = path_module_parts(path, &["hs"]).join("::");
    let mut cursor = root.walk();
    for child in root.named_children(&mut cursor) {
        if child.kind() != "header" {
            continue;
        }
        let module_path = child
            .child_by_field_name("module")
            .and_then(|n| n.utf8_text(src).ok())
            .map(|s| s.trim().replace('.', "::"))
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback);

        let exports = child.child_by_field_name("exports").map(|exp_node| {
            let mut names = BTreeSet::new();
            let mut stack = vec![exp_node];
            while let Some(cur) = stack.pop() {
                if matches!(cur.kind(), "variable" | "name" | "constructor" | "type")
                    && let Ok(text) = cur.utf8_text(src)
                {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        names.insert(trimmed.to_owned());
                    }
                }
                let mut c = cur.walk();
                for ch in cur.named_children(&mut c) {
                    stack.push(ch);
                }
            }
            names
        });

        return (module_path, exports);
    }
    (fallback, None)
}

fn signature_names(node: Node<'_>, src: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(name) = node
        .child_by_field_name("name")
        .and_then(|n| n.utf8_text(src).ok())
    {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_owned());
        }
    }
    if let Some(names) = node.child_by_field_name("names") {
        let mut cursor = names.walk();
        for child in names.named_children(&mut cursor) {
            if let Ok(text) = child.utf8_text(src) {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_owned());
                }
            }
        }
    }
    out
}

fn first_line_signature(node: Node<'_>, src: &[u8]) -> Option<String> {
    let text = node.utf8_text(src).ok()?;
    let line = text.lines().next()?;
    let head = line.split('=').next().unwrap_or(line);
    let cleaned = normalize_whitespace(head);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn header_before_token(node: Node<'_>, src: &[u8], stop_tokens: &[&str]) -> Option<String> {
    let text = node.utf8_text(src).ok()?;
    let mut cut = text.len();
    for tok in stop_tokens {
        if let Some(pos) = text.find(tok) {
            cut = cut.min(pos);
        }
    }
    let cleaned = normalize_whitespace(&text[..cut]);
    (!cleaned.is_empty()).then_some(cleaned)
}
