//! Haskell (`*.hs`) Tree-sitter query adapter and module import resolver.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query, QueryCursor, StreamingIterator, Tree};

use crate::index::ImportResolveCtx;
use crate::langs::LanguageSpec;
use crate::model::{DeclKind, ImportRef, LanguageId, SymbolKind, SymbolSpan};
use crate::query::{
    DeclSpec, SpanBuilder, compile_query, find_first_descendant_text, normalize_whitespace,
    path_is_test_or_bench, path_module_parts, strip_quotes,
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
        let mut out = SpanBuilder::new(path, module_path, source);
        let path_is_test = path_is_test_or_bench(path);

        let query = self.query();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(query, tree.root_node(), src);

        let mut signatures: BTreeMap<String, (Node<'_>, String)> = BTreeMap::new();
        let mut binding_order: Vec<String> = Vec::new();
        let mut binding_clauses: BTreeMap<String, Vec<Node<'_>>> = BTreeMap::new();
        let mut other_decls: Vec<(&str, Node<'_>, Option<Node<'_>>)> = Vec::new();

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
                            let package = node
                                .child_by_field_name("package")
                                .and_then(|n| n.utf8_text(src).ok())
                                .map(strip_quotes)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned);
                            out.push_import(
                                node,
                                target.clone(),
                                ImportRef::HaskellModule {
                                    module: target,
                                    package,
                                },
                            );
                        }
                    }
                }
                "signature" if is_top_level_decl(node) => {
                    if let Ok(sig_text) = node.utf8_text(src) {
                        let normalized = normalize_whitespace(sig_text);
                        for name in signature_names(node, src) {
                            signatures
                                .entry(name)
                                .or_insert_with(|| (node, normalized.clone()));
                        }
                    }
                }
                "function" | "bind" if is_top_level_decl(node) => {
                    if let Some(name) = name_node
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let key = name.to_owned();
                        if !binding_clauses.contains_key(&key) {
                            binding_order.push(key.clone());
                        }
                        binding_clauses.entry(key).or_default().push(node);
                    }
                }
                _ if is_top_level_decl(node) => {
                    other_decls.push((tag, node, name_node));
                }
                _ => {}
            }
        }

        let is_exported = |name: &str| -> bool {
            explicit_exports
                .as_ref()
                .is_none_or(|exports| exports.contains(name))
        };

        // Emit grouped multi-clause functions/bindings with unioned LineSpan and full-clause body_hash.
        for name in binding_order {
            let Some(clauses) = binding_clauses.get(&name) else {
                continue;
            };
            let first = clauses[0];
            let mut nodes = Vec::with_capacity(clauses.len() + 1);
            let sig = if let Some((sig_node, sig_text)) = signatures.get(&name) {
                nodes.push(*sig_node);
                Some(sig_text.clone())
            } else {
                header_before_ast_boundary(first, src, &["=", "match", "where"])
            };
            nodes.extend_from_slice(clauses);

            let is_test = path_is_test && is_haskell_test_name(&name);
            out.push_decl_nodes(
                DeclSpec::new(first, DeclKind::Function, &name)
                    .public(is_exported(&name))
                    .test(is_test)
                    .signature(sig),
                &nodes,
            );
        }

        for (tag, node, name_node) in other_decls {
            match tag {
                "data_type" | "data_family" => {
                    let Some(name) = name_node
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let sig = header_before_ast_boundary(
                        node,
                        src,
                        &["=", "where", "constructors", "deriving"],
                    );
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
                    let sig = header_before_ast_boundary(
                        node,
                        src,
                        &["=", "where", "constructor", "constructors", "deriving"],
                    );
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Struct, name)
                            .public(is_exported(name))
                            .signature(sig),
                    );
                }
                "type_synonym" | "type_family" => {
                    let Some(name) = name_node
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let sig = if tag == "type_family" {
                        header_before_ast_boundary(node, src, &["where", "closed_family"])
                    } else {
                        node.utf8_text(src).ok().map(normalize_whitespace)
                    };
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
                    let sig = header_before_ast_boundary(
                        node,
                        src,
                        &["where", "class_declarations", "declarations"],
                    );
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
                    let sig = header_before_ast_boundary(
                        node,
                        src,
                        &["where", "instance_declarations", "declarations"],
                    );
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Class, class_name)
                            .qualified(qualified)
                            .public(true)
                            .signature(sig),
                    );
                }
                "foreign_import" => {
                    if let Some(sig_node) = node.child_by_field_name("signature")
                        && let Some(name) = signature_names(sig_node, src).into_iter().next()
                    {
                        let sig = node.utf8_text(src).ok().map(normalize_whitespace);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Function, &name)
                                .public(is_exported(&name))
                                .signature(sig),
                        );
                    }
                }
                "pattern_synonym" => {
                    if let Some(name) = find_first_descendant_text(node, "constructor", src)
                        .or_else(|| find_first_descendant_text(node, "name", src))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let sig = header_before_ast_boundary(node, src, &["=", "<-", "where"]);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Function, name)
                                .public(is_exported(name))
                                .signature(sig),
                        );
                    }
                }
                _ => {}
            }
        }

        out.finish()
    }

    fn resolve_import(&self, ctx: &ImportResolveCtx<'_>, import: &ImportRef) -> Vec<String> {
        let ImportRef::HaskellModule { module, package } = import else {
            return Vec::new();
        };
        // GHC PackageImports (`import "containers" Data.Map`) targeting another package are external.
        if let Some(pkg) = package.as_deref()
            && pkg != "this"
        {
            return Vec::new();
        }

        let expected_qualified = module.replace('.', "::");
        let rel_path = format!("{}.hs", module.replace('.', "/"));
        let suffix = format!("/{rel_path}");

        let mut matches = Vec::new();
        for file in ctx.index.parsed_files() {
            if file == ctx.from_file
                || !file.ends_with(".hs")
                || path_is_test_or_bench(Path::new(file))
            {
                continue;
            }
            let declared_module = ctx
                .index
                .file(file)
                .iter()
                .find(|s| s.kind() == SymbolKind::Module && s.is_public())
                .map(|s| s.qualified.as_str());

            let matched = match declared_module {
                // Explicit `module Foo.Bar where`: require exact qualified module match.
                Some(declared) => declared == expected_qualified,
                // Headerless file: fall back to module path suffix match.
                None => file == rel_path || file.ends_with(&suffix),
            };
            if matched {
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

fn is_haskell_test_name(name: &str) -> bool {
    matches!(name, "spec" | "tests")
        || name.starts_with("test_")
        || name.starts_with("prop_")
        || name.starts_with("hprop_")
        || name.starts_with("unit_")
        || (name.starts_with("test") && name.as_bytes().get(4).is_some_and(u8::is_ascii_uppercase))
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
        let raw_module = child
            .child_by_field_name("module")
            .and_then(|n| n.utf8_text(src).ok())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let module_path = raw_module.map(|s| s.replace('.', "::")).unwrap_or(fallback);

        let exports = child.child_by_field_name("exports").and_then(|exp_node| {
            let mut names = BTreeSet::new();
            let mut stack = vec![exp_node];
            while let Some(cur) = stack.pop() {
                // `module Foo (module Foo) where` re-exports all top-level declarations in Foo.
                if cur.kind() == "module_export"
                    && let Some(exported_mod) = cur
                        .child_by_field_name("module")
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(str::trim)
                    && raw_module == Some(exported_mod)
                {
                    return None;
                }
                if matches!(
                    cur.kind(),
                    "variable" | "name" | "constructor" | "type" | "prefix_id" | "operator"
                ) && let Ok(text) = cur.utf8_text(src)
                {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        names.insert(trimmed.to_owned());
                        let unwrapped =
                            trimmed.trim_start_matches('(').trim_end_matches(')').trim();
                        if !unwrapped.is_empty() {
                            names.insert(unwrapped.to_owned());
                        }
                    }
                }
                let mut c = cur.walk();
                for ch in cur.named_children(&mut c) {
                    stack.push(ch);
                }
            }
            Some(names)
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

/// Slice a declaration header up to the first direct AST child whose node kind is in `stop_kinds`.
fn header_before_ast_boundary(node: Node<'_>, src: &[u8], stop_kinds: &[&str]) -> Option<String> {
    let mut cursor = node.walk();
    let end = node
        .children(&mut cursor)
        .find(|child| stop_kinds.contains(&child.kind()))
        .map_or(node.end_byte(), |child| child.start_byte());
    let slice = std::str::from_utf8(&src[node.start_byte()..end]).ok()?;
    let cleaned = normalize_whitespace(slice);
    (!cleaned.is_empty()).then_some(cleaned)
}
