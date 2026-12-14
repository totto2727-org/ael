//! MoonBit (`*.mbt`) Tree-sitter query adapter and manifest-aware package resolver.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query, QueryCursor, StreamingIterator, Tree};

use crate::index::ImportResolveCtx;
use crate::langs::LanguageSpec;
use crate::model::{DeclKind, ImportRef, LanguageId, SymbolSpan};
use crate::paths::{dir_of, normalize_repo_path};
use crate::query::{
    DeclSpec, SpanBuilder, brace_or_semi_signature, compile_query, find_first_descendant_text,
    normalize_whitespace, parse_tree, path_is_test_or_bench, path_module_parts, strip_quotes,
};

const SYMBOLS_SCM: &str = include_str!("../../queries/moonbit/symbols.scm");
static QUERY: OnceLock<Query> = OnceLock::new();

/// Parsed `moon.mod.json` metadata for mapping module-prefixed package paths to repo directories.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MoonModManifest {
    pub name: String,
    pub source: Option<String>,
}

impl MoonModManifest {
    pub(crate) fn parse(source: &str) -> Option<Self> {
        let val: serde_json::Value = serde_json::from_str(source).ok()?;
        let name = val
            .get("name")?
            .as_str()?
            .trim()
            .trim_matches('/')
            .to_owned();
        if name.is_empty() {
            return None;
        }
        let src_dir = val
            .get("source")
            .and_then(serde_json::Value::as_str)
            .map(|s| normalize_repo_path(s).trim_matches('/').to_owned())
            .filter(|s| !s.is_empty() && s != ".");
        Some(Self {
            name,
            source: src_dir,
        })
    }
}

/// One import entry in `moon.pkg.json` or `moon.pkg`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MoonPkgImport {
    pub path: String,
    pub alias: Option<String>,
}

impl MoonPkgImport {
    fn effective_alias(&self) -> &str {
        self.alias
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.path.rsplit('/').next().unwrap_or(&self.path))
    }
}

/// Parsed `moon.pkg.json` / `moon.pkg` import table for one MoonBit package directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MoonPkgManifest {
    pub imports: Vec<MoonPkgImport>,
}

impl MoonPkgManifest {
    pub(crate) fn parse_json(source: &str) -> Self {
        let mut imports = Vec::new();
        let Ok(val) = serde_json::from_str::<serde_json::Value>(source) else {
            return Self { imports };
        };
        if let Some(arr) = val.get("import").and_then(serde_json::Value::as_array) {
            for item in arr {
                if let Some(path) = item.as_str() {
                    let clean = path.trim().trim_matches('/').to_owned();
                    if !clean.is_empty() {
                        imports.push(MoonPkgImport {
                            path: clean,
                            alias: None,
                        });
                    }
                } else if let Some(obj) = item.as_object()
                    && let Some(path) = obj.get("path").and_then(serde_json::Value::as_str)
                {
                    let clean = path.trim().trim_matches('/').to_owned();
                    if !clean.is_empty() {
                        let alias = obj
                            .get("alias")
                            .and_then(serde_json::Value::as_str)
                            .map(|s| s.trim().trim_start_matches('@').to_owned())
                            .filter(|s| !s.is_empty());
                        imports.push(MoonPkgImport { path: clean, alias });
                    }
                }
            }
        }
        Self { imports }
    }

    pub(crate) fn parse_pkg(source: &str) -> Self {
        let mut imports = Vec::new();
        let lang: Language = tree_sitter_moonbit::LANGUAGE.into();
        let Some(tree) = parse_tree(&lang, source) else {
            return Self { imports };
        };
        let src = source.as_bytes();
        let mut stack = vec![tree.root_node()];
        while let Some(node) = stack.pop() {
            if node.kind() == "import_declaration" {
                // Skip `import { ... } for "test"` / `for "wbtest"` declarations.
                let is_test_only = {
                    let mut c = node.walk();
                    node.named_children(&mut c).any(|ch| {
                        ch.kind() == "package_import_for_clause"
                            && ch
                                .utf8_text(src)
                                .is_ok_and(|t| t.contains("test") || t.contains("wbtest"))
                    })
                };
                if is_test_only {
                    continue;
                }
                let mut c = node.walk();
                for ch in node.named_children(&mut c) {
                    if ch.kind() == "import_item"
                        && let Some(path_raw) = ch
                            .child_by_field_name("path")
                            .and_then(|n| n.utf8_text(src).ok())
                    {
                        let path = strip_quotes(path_raw).trim().trim_matches('/').to_owned();
                        if !path.is_empty() {
                            let alias = ch
                                .child_by_field_name("alias")
                                .and_then(|n| n.utf8_text(src).ok())
                                .map(|s| s.trim().trim_start_matches('@').to_owned())
                                .filter(|s| !s.is_empty());
                            imports.push(MoonPkgImport { path, alias });
                        }
                    }
                }
                continue;
            }
            let mut c = node.walk();
            for ch in node.named_children(&mut c) {
                stack.push(ch);
            }
        }
        Self { imports }
    }

    pub(crate) fn resolve_alias(&self, alias: &str) -> Option<&str> {
        self.imports
            .iter()
            .find(|imp| imp.effective_alias() == alias || imp.path == alias)
            .map(|imp| imp.path.as_str())
    }
}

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
                        let sig = header_before_child_kinds(node, src, &["{", "block_expression"]);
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
                        let sig = header_before_child_kinds(node, src, &["{", "block_expression"]);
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
                        let sig = header_before_child_kinds(node, src, &["{", "block_expression"]);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Trait, name)
                                .public(is_pub)
                                .signature(sig),
                        );
                    }
                    "type_alias" => {
                        let sig = header_before_child_kinds(node, src, &["{", "block_expression"])
                            .or_else(|| node.utf8_text(src).ok().map(normalize_whitespace));
                        let names = if node.kind() == "type_alias_definition" {
                            extract_alias_names(
                                node,
                                src,
                                "type_alias_targets",
                                "type_alias_target",
                            )
                        } else {
                            first_direct_ident(node, src).into_iter().collect()
                        };
                        for name in names {
                            out.push_decl(
                                DeclSpec::new(node, DeclKind::TypeAlias, name)
                                    .public(is_pub)
                                    .signature(sig.clone()),
                            );
                        }
                    }
                    "trait_alias" => {
                        let sig = node.utf8_text(src).ok().map(normalize_whitespace);
                        let names = extract_alias_names(
                            node,
                            src,
                            "trait_alias_targets",
                            "trait_alias_target",
                        );
                        for name in names {
                            out.push_decl(
                                DeclSpec::new(node, DeclKind::TypeAlias, name)
                                    .public(is_pub)
                                    .signature(sig.clone()),
                            );
                        }
                    }
                    "function_alias" => {
                        let sig = node.utf8_text(src).ok().map(normalize_whitespace);
                        let names = extract_alias_names(
                            node,
                            src,
                            "function_alias_targets",
                            "function_alias_target",
                        );
                        for name in names {
                            out.push_decl(
                                DeclSpec::new(node, DeclKind::Function, name)
                                    .public(is_pub)
                                    .signature(sig.clone()),
                            );
                        }
                    }
                    "using" => {
                        let sig = node.utf8_text(src).ok().map(normalize_whitespace);
                        for (kind, name) in extract_using_names(node, src) {
                            out.push_decl(
                                DeclSpec::new(node, kind, name)
                                    .public(is_pub)
                                    .signature(sig.clone()),
                            );
                        }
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
                        let sig = header_before_child_kinds(node, src, &["="]);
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
                        let sig = header_before_child_kinds(node, src, &["="]);
                        out.push_decl(
                            DeclSpec::new(node, DeclKind::Const, name)
                                .public(is_pub)
                                .signature(sig),
                        );
                    }
                    "test" => {
                        // Only accept a direct `string_literal` child appearing before `block_expression`
                        // (ignoring `attributes` like `#skip("...")` and body string literals).
                        let raw_name = direct_test_title(node, src)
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
        let from_dir = norm_pkg_dir(dir_of(ctx.from_file));

        // 1. If a `moon.pkg.json` or `moon.pkg` manifest exists for the importer's package,
        //    resolve `@alias` through the manifest and `moon.mod.json` (never guessing).
        if let Some(pkg_manifest) = ctx.index.moon_pkg_for(from_dir) {
            let Some(full_path) = pkg_manifest.resolve_alias(pkg) else {
                return Vec::new();
            };
            if let Some((mod_dir, mod_manifest)) = ctx.index.moon_mod_for(ctx.from_file) {
                let target_dir = if full_path == mod_manifest.name {
                    join_dir(mod_dir, mod_manifest.source.as_deref().unwrap_or(""))
                } else if let Some(sub) = full_path
                    .strip_prefix(&mod_manifest.name)
                    .and_then(|rest| rest.strip_prefix('/'))
                {
                    let base = join_dir(mod_dir, mod_manifest.source.as_deref().unwrap_or(""));
                    join_dir(&base, sub)
                } else {
                    // External module (e.g. `moonbitlang/core/json`).
                    return Vec::new();
                };
                if norm_pkg_dir(&target_dir) == from_dir {
                    return Vec::new();
                }
                return mbt_files_in_dir(ctx, &target_dir);
            }
            // Package manifest exists without `moon.mod.json`: match full path suffix only if
            // it differs from `from_dir`.
            return mbt_files_matching_suffix(ctx, full_path, from_dir);
        }

        // 2. Manifest-less fallback: match directory suffix, strictly excluding `from_dir`.
        mbt_files_matching_suffix(ctx, pkg, from_dir)
    }
}

/// Normalize a MoonBit package directory key so root (`"."` / `""`) uses `""` consistently.
pub(crate) fn norm_pkg_dir(dir: &str) -> &str {
    let trimmed = dir.trim_matches('/');
    if trimmed == "." { "" } else { trimmed }
}

fn join_dir(base: &str, sub: &str) -> String {
    match (norm_pkg_dir(base), norm_pkg_dir(sub)) {
        ("", "") => String::new(),
        ("", s) | (s, "") => s.to_owned(),
        (b, s) => format!("{b}/{s}"),
    }
}

fn mbt_files_in_dir(ctx: &ImportResolveCtx<'_>, target_dir: &str) -> Vec<String> {
    let target = norm_pkg_dir(target_dir);
    ctx.index
        .parsed_files()
        .filter(|file| {
            file.ends_with(".mbt")
                && !path_is_test_or_bench(Path::new(file))
                && norm_pkg_dir(dir_of(file)) == target
        })
        .map(str::to_owned)
        .collect()
}

fn mbt_files_matching_suffix(ctx: &ImportResolveCtx<'_>, pkg: &str, from_dir: &str) -> Vec<String> {
    let suffix = format!("/{pkg}");
    ctx.index
        .parsed_files()
        .filter(|file| {
            if !file.ends_with(".mbt") || path_is_test_or_bench(Path::new(file)) {
                return false;
            }
            let dir = norm_pkg_dir(dir_of(file));
            dir != from_dir && (dir == pkg || dir.ends_with(&suffix))
        })
        .map(str::to_owned)
        .collect()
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

fn direct_test_title<'a>(node: Node<'_>, src: &'a [u8]) -> Option<&'a str> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "block_expression" {
            break;
        }
        if child.kind() == "string_literal" {
            return child.utf8_text(src).ok();
        }
    }
    None
}

fn is_ident_kind(kind: &str) -> bool {
    matches!(
        kind,
        "identifier" | "lowercase_identifier" | "uppercase_identifier" | "type_identifier"
    )
}

fn first_direct_ident<'a>(node: Node<'_>, src: &'a [u8]) -> Option<&'a str> {
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if is_ident_kind(child.kind())
            && let Ok(text) = child.utf8_text(src)
        {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

/// Extract all locally bound alias names from `typealias`, `traitalias`, or `fnalias`.
fn extract_alias_names<'a>(
    node: Node<'_>,
    src: &'a [u8],
    targets_kind: &str,
    target_kind: &str,
) -> Vec<&'a str> {
    let Some(targets) = find_child_by_kind(node, targets_kind) else {
        return first_direct_ident(node, src).into_iter().collect();
    };

    // Case 1: Batch alias `@pkg.(A, B as C)` — multiple `*_alias_target` children.
    let mut batch_names = Vec::new();
    let mut cursor = targets.walk();
    for child in targets.named_children(&mut cursor) {
        if child.kind() == target_kind
            && let Some(name) = extract_single_alias_target(child, src)
        {
            batch_names.push(name);
        }
    }
    if !batch_names.is_empty() {
        return batch_names;
    }

    // Case 2: Single alias inside `*_alias_targets`:
    //   - `<rhs> as <Local>`
    //   - `<Local> = <rhs>`
    //   - `@pkg.<DotName>`
    if let Some(name) = extract_single_alias_target(targets, src) {
        return vec![name];
    }

    Vec::new()
}

fn extract_single_alias_target<'a>(node: Node<'_>, src: &'a [u8]) -> Option<&'a str> {
    let mut cursor = node.walk();
    let children: Vec<Node<'_>> = node.children(&mut cursor).collect();

    // `... as <Local>`
    if let Some(as_pos) = children
        .iter()
        .position(|c| !c.is_named() && c.utf8_text(src).ok().map(str::trim) == Some("as"))
    {
        for child in &children[as_pos + 1..] {
            if is_ident_kind(child.kind())
                && let Ok(text) = child.utf8_text(src)
            {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed);
                }
            }
        }
    }

    // `<Local> = ...`
    if let Some(eq_pos) = children
        .iter()
        .position(|c| !c.is_named() && c.utf8_text(src).ok().map(str::trim) == Some("="))
    {
        for child in &children[..eq_pos] {
            if is_ident_kind(child.kind())
                && let Ok(text) = child.utf8_text(src)
            {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed);
                }
            }
        }
    }

    // `@pkg.Foo` / `@pkg.bar` (`dot_identifier` / `dot_lowercase_identifier`)
    for child in &children {
        if matches!(child.kind(), "dot_identifier" | "dot_lowercase_identifier")
            && let Ok(text) = child.utf8_text(src)
        {
            let trimmed = text.trim().trim_start_matches('.');
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }

    // Fallback: direct identifier child (e.g. `A` inside `@pkg.(A, B as C)`) or
    // `qualified_type_identifier` (e.g. `type Foo` / `trait Bar` inside `using @pkg { ... }`).
    for child in &children {
        if is_ident_kind(child.kind())
            && let Ok(text) = child.utf8_text(src)
        {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
        if child.kind() == "qualified_type_identifier" {
            if let Some(dot) = find_first_descendant_text(*child, "dot_identifier", src)
                .map(|s| s.trim().trim_start_matches('.'))
                .filter(|s| !s.is_empty())
            {
                return Some(dot);
            }
            if let Some(ident) = find_first_descendant_text(*child, "identifier", src)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(ident);
            }
        }
    }

    None
}

/// Extract locally bound names from `using @pkg { type Foo, trait Bar, fn baz, qux }`.
fn extract_using_names<'a>(node: Node<'_>, src: &'a [u8]) -> Vec<(DeclKind, &'a str)> {
    let mut out = Vec::new();
    let Some(targets) = find_child_by_kind(node, "using_targets") else {
        return out;
    };
    let mut cursor = targets.walk();
    for child in targets.named_children(&mut cursor) {
        if child.kind() != "using_target" {
            continue;
        }
        let kind = {
            let mut c = child.walk();
            let first_kw = child
                .children(&mut c)
                .find(|t| !t.is_named())
                .and_then(|t| t.utf8_text(src).ok())
                .map(str::trim);
            match first_kw {
                Some("type" | "trait") => DeclKind::TypeAlias,
                _ => DeclKind::Function,
            }
        };
        if let Some(name) = extract_single_alias_target(child, src) {
            out.push((kind, name));
        }
    }
    out
}

fn extract_impl_names<'a>(node: Node<'_>, src: &'a [u8]) -> Option<(&'a str, String)> {
    let mut trait_name: Option<String> = None;
    let mut for_type: Option<String> = None;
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
                let normalized = normalize_whitespace(text);
                if !normalized.is_empty() {
                    for_type = Some(normalized);
                }
            }
        } else if trait_name.is_none()
            && matches!(
                child.kind(),
                "type_name" | "qualified_type_identifier" | "identifier"
            )
        {
            let normalized = normalize_whitespace(text);
            if !normalized.is_empty() {
                trait_name = Some(normalized);
            }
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

/// Slice a declaration header up to the first direct AST child whose node kind is in `stop_kinds`.
fn header_before_child_kinds(node: Node<'_>, src: &[u8], stop_kinds: &[&str]) -> Option<String> {
    let mut cursor = node.walk();
    let end = node
        .children(&mut cursor)
        .find(|child| stop_kinds.contains(&child.kind()))
        .map_or(node.end_byte(), |child| child.start_byte());
    let slice = std::str::from_utf8(&src[node.start_byte()..end]).ok()?;
    let cleaned = normalize_whitespace(slice);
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
