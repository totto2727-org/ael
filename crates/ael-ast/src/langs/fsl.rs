//! FSL (`*.fsl`) Tree-sitter query adapter and relative file import resolver.

use std::path::Path;
use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query, QueryCursor, StreamingIterator, Tree};
use tree_sitter_language::LanguageFn;

use crate::index::ImportResolveCtx;
use crate::langs::LanguageSpec;
use crate::model::{DeclKind, ImportRef, LanguageId, RepoPath, SymbolSpan};
use crate::paths::{dir_of, normalize_rel_path};
use crate::query::{
    DeclSpec, SpanBuilder, brace_or_semi_signature, compile_query, normalize_whitespace,
    path_is_test_or_bench, path_module_parts, strip_quotes,
};

unsafe extern "C" {
    fn tree_sitter_fsl() -> *const ();
}

/// Bundled Tree-sitter grammar for FSL (editions 4 and 5).
const FSL_LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_fsl) };

const SYMBOLS_SCM: &str = include_str!("../../queries/fsl/symbols.scm");
static QUERY: OnceLock<Query> = OnceLock::new();

/// Tree-sitter language adapter for FSL specifications (`*.fsl`).
#[derive(Debug, Default, Clone, Copy)]
pub struct FslLang;

impl FslLang {
    fn query(&self) -> &'static Query {
        QUERY.get_or_init(|| compile_query(&FSL_LANGUAGE.into(), SYMBOLS_SCM))
    }
}

impl LanguageSpec for FslLang {
    fn language_id(&self) -> LanguageId {
        LanguageId::Fsl
    }

    fn ts_language(&self, _path: &Path) -> Language {
        FSL_LANGUAGE.into()
    }

    fn comment_node_kinds(&self) -> &'static [&'static str] {
        &["comment", "block_comment"]
    }

    fn extract_symbols_from_tree(&self, path: &Path, source: &str, tree: &Tree) -> Vec<SymbolSpan> {
        let module = path_module_parts(path, &["fsl"]).join("::");
        let mut out = SpanBuilder::new(path, module, source);
        let path_is_test = path_is_test_or_bench(path);

        let query = self.query();
        let src = source.as_bytes();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(query, tree.root_node(), src);

        while let Some(m) = matches.next() {
            let mut item_node: Option<(&str, Node<'_>)> = None;
            let mut name_node: Option<Node<'_>> = None;
            let mut path_node: Option<Node<'_>> = None;

            for cap in m.captures() {
                let cap_name = query.capture_names()[cap.index as usize];
                match cap_name {
                    "name" => name_node = Some(cap.node),
                    "path" => path_node = Some(cap.node),
                    other => item_node = Some((other, cap.node)),
                }
            }

            let Some((tag, node)) = item_node else {
                continue;
            };

            match tag {
                "spec" | "container" => {
                    let Some(name) = name_node.and_then(|n| n.utf8_text(src).ok()) else {
                        continue;
                    };
                    let qualified = qualify_with_enclosing(node, name, src);
                    let sig = brace_or_semi_signature(node, src, node.child_by_field_name("body"));
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Class, name)
                            .qualified(qualified)
                            .public(true)
                            .signature(sig),
                    );
                }
                "type_alias" => {
                    let Some(name) = name_node.and_then(|n| n.utf8_text(src).ok()) else {
                        continue;
                    };
                    let qualified = qualify_with_enclosing(node, name, src);
                    let sig = node.utf8_text(src).ok().map(normalize_whitespace);
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::TypeAlias, name)
                            .qualified(qualified)
                            .public(true)
                            .signature(sig),
                    );
                }
                "enum" => {
                    let Some(name) = name_node.and_then(|n| n.utf8_text(src).ok()) else {
                        continue;
                    };
                    let qualified = qualify_with_enclosing(node, name, src);
                    let sig = brace_or_semi_signature(node, src, node.child_by_field_name("body"));
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Enum, name)
                            .qualified(qualified)
                            .public(true)
                            .signature(sig),
                    );
                }
                "struct" => {
                    let Some(name) = name_node.and_then(|n| n.utf8_text(src).ok()) else {
                        continue;
                    };
                    let qualified = qualify_with_enclosing(node, name, src);
                    let sig = brace_or_semi_signature(node, src, node.child_by_field_name("body"));
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Struct, name)
                            .qualified(qualified)
                            .public(true)
                            .signature(sig),
                    );
                }
                "const" => {
                    let Some(name) = name_node.and_then(|n| n.utf8_text(src).ok()) else {
                        continue;
                    };
                    let qualified = qualify_with_enclosing(node, name, src);
                    let sig = header_before_child_token(node, src, &["="])
                        .or_else(|| node.utf8_text(src).ok().map(normalize_whitespace));
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Const, name)
                            .qualified(qualified)
                            .public(true)
                            .signature(sig),
                    );
                }
                "def" => {
                    let Some(name) = name_node.and_then(|n| n.utf8_text(src).ok()) else {
                        continue;
                    };
                    let containers = enclosing_containers(node, src);
                    let kind = if containers.is_empty() {
                        DeclKind::Function
                    } else {
                        DeclKind::Method
                    };
                    let qualified = join_qualified(&containers, name);
                    let sig = if let Some(body) = node.child_by_field_name("body") {
                        brace_or_semi_signature(node, src, Some(body))
                    } else {
                        header_before_child_token(node, src, &["="])
                    };
                    out.push_decl(
                        DeclSpec::new(node, kind, name)
                            .qualified(qualified)
                            .public(true)
                            .test(path_is_test)
                            .signature(sig),
                    );
                }
                "state_field" => {
                    let Some(name) = name_node.and_then(|n| n.utf8_text(src).ok()) else {
                        continue;
                    };
                    let qualified = qualify_with_enclosing(node, name, src);
                    let sig = node.utf8_text(src).ok().map(normalize_whitespace);
                    out.push_decl(
                        DeclSpec::new(node, DeclKind::Static, name)
                            .qualified(qualified)
                            .public(true)
                            .signature(sig),
                    );
                }
                "init" => {
                    let containers = enclosing_containers(node, src);
                    let kind = if containers.is_empty() {
                        DeclKind::Function
                    } else {
                        DeclKind::Method
                    };
                    let qualified = join_qualified(&containers, "init");
                    let sig = brace_or_semi_signature(node, src, node.child_by_field_name("body"));
                    out.push_decl(
                        DeclSpec::new(node, kind, "init")
                            .qualified(qualified)
                            .public(true)
                            .signature(sig),
                    );
                }
                "action" => {
                    let Some(name) = name_node.and_then(|n| n.utf8_text(src).ok()) else {
                        continue;
                    };
                    let containers = enclosing_containers(node, src);
                    let kind = if containers.is_empty() {
                        DeclKind::Function
                    } else {
                        DeclKind::Method
                    };
                    let qualified = join_qualified(&containers, name);
                    let sig = brace_or_semi_signature(node, src, node.child_by_field_name("body"));
                    out.push_decl(
                        DeclSpec::new(node, kind, name)
                            .qualified(qualified)
                            .public(true)
                            .test(path_is_test)
                            .signature(sig),
                    );
                }
                "property" => {
                    let Some(name) = name_node.and_then(|n| n.utf8_text(src).ok()) else {
                        continue;
                    };
                    let keyword = node
                        .child_by_field_name("keyword")
                        .and_then(|n| n.utf8_text(src).ok())
                        .unwrap_or("");
                    let is_test = path_is_test || matches!(keyword, "scenario" | "forbidden");
                    let containers = enclosing_containers(node, src);
                    let kind = if containers.is_empty() {
                        DeclKind::Function
                    } else {
                        DeclKind::Method
                    };
                    let qualified = join_qualified(&containers, name);
                    let sig = brace_or_semi_signature(node, src, node.child_by_field_name("body"));
                    out.push_decl(
                        DeclSpec::new(node, kind, name)
                            .qualified(qualified)
                            .public(true)
                            .test(is_test)
                            .signature(sig),
                    );
                }
                "entity" => {
                    let Some(name) = name_node.and_then(|n| n.utf8_text(src).ok()) else {
                        continue;
                    };
                    let keyword = node
                        .child_by_field_name("keyword")
                        .and_then(|n| n.utf8_text(src).ok())
                        .unwrap_or("");
                    let kind = if keyword == "number" {
                        DeclKind::TypeAlias
                    } else {
                        DeclKind::Struct
                    };
                    let qualified = qualify_with_enclosing(node, name, src);
                    let sig = brace_or_semi_signature(node, src, node.child_by_field_name("body"));
                    out.push_decl(
                        DeclSpec::new(node, kind, name)
                            .qualified(qualified)
                            .public(true)
                            .signature(sig),
                    );
                }
                "domain_item" => {
                    let Some(name) = name_node.and_then(|n| n.utf8_text(src).ok()) else {
                        continue;
                    };
                    let keyword = node
                        .child_by_field_name("keyword")
                        .and_then(|n| n.utf8_text(src).ok())
                        .unwrap_or("");
                    let containers = enclosing_containers(node, src);
                    let kind = if keyword == "resource" {
                        DeclKind::Static
                    } else if containers.is_empty() {
                        DeclKind::Function
                    } else {
                        DeclKind::Method
                    };
                    let qualified = join_qualified(&containers, name);
                    let sig = brace_or_semi_signature(node, src, node.child_by_field_name("body"));
                    out.push_decl(
                        DeclSpec::new(node, kind, name)
                            .qualified(qualified)
                            .public(true)
                            .test(path_is_test)
                            .signature(sig),
                    );
                }
                "import" => {
                    let Some(raw) = path_node
                        .and_then(|n| n.utf8_text(src).ok())
                        .map(strip_quotes)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let from_dir = dir_of(out.file().as_str());
                    let normalized = normalize_rel_path(from_dir, raw)
                        .as_deref()
                        .map(RepoPath::new);
                    out.push_import(
                        node,
                        raw.to_string(),
                        ImportRef::FslFile {
                            raw: raw.to_string(),
                            normalized,
                        },
                    );
                }
                _ => {}
            }
        }

        out.finish()
    }

    fn resolve_import(&self, ctx: &ImportResolveCtx<'_>, import: &ImportRef) -> Vec<String> {
        let ImportRef::FslFile { normalized, .. } = import else {
            return Vec::new();
        };
        let Some(norm) = normalized else {
            return Vec::new();
        };
        let target = norm.as_str();
        if ctx.index.contains_file(target) {
            return vec![target.to_owned()];
        }
        if !target.ends_with(".fsl") {
            let with_ext = format!("{target}.fsl");
            if ctx.index.contains_file(&with_ext) {
                return vec![with_ext];
            }
        }
        Vec::new()
    }
}

fn enclosing_containers<'a>(node: Node<'_>, src: &'a [u8]) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut cur = node.parent();
    while let Some(parent) = cur {
        if matches!(parent.kind(), "spec_declaration" | "container_declaration")
            && let Some(name) = parent
                .child_by_field_name("name")
                .and_then(|n| n.utf8_text(src).ok())
        {
            parts.push(name);
        }
        cur = parent.parent();
    }
    parts.reverse();
    parts
}

fn join_qualified(containers: &[&str], name: &str) -> String {
    if containers.is_empty() {
        name.to_owned()
    } else {
        format!("{}::{name}", containers.join("::"))
    }
}

fn qualify_with_enclosing(node: Node<'_>, name: &str, src: &[u8]) -> String {
    let containers = enclosing_containers(node, src);
    join_qualified(&containers, name)
}

fn header_before_child_token(node: Node<'_>, src: &[u8], stop_kinds: &[&str]) -> Option<String> {
    let mut cursor = node.walk();
    let end = node
        .children(&mut cursor)
        .find(|child| stop_kinds.contains(&child.kind()))
        .map_or(node.end_byte(), |child| child.start_byte());
    let slice = std::str::from_utf8(&src[node.start_byte()..end]).ok()?;
    let cleaned = normalize_whitespace(slice);
    (!cleaned.is_empty()).then_some(cleaned)
}
