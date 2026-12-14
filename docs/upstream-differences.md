# Upstream Differences (`totto2727-org/ael`)

This repository is an upstream-first fork of [`0xff-ai/ael`](https://github.com/0xff-ai/ael).

- **Upstream repository:** `https://github.com/0xff-ai/ael`
- **Upstream base commit:** `7c1908bbe11b1cd69c641b880dbc9154739f13b2`

---

## Deployment Customization

### 1. GitHub Actions Runner Label

- **Why:** Upstream `.github/workflows/ci.yml` targets a private `instabox-medium` runner label that does not exist in `totto2727-org/ael`.
- **What it affects:** `.github/workflows/ci.yml` (`runs-on: ubuntu-latest`).
- **Operational impact:** Enables standard GitHub-hosted Ubuntu runners to execute the full CI pipeline (Rust, scripts, AEL check/diff, `ael-wasm`, UI, and Playwright E2E) on fork pull requests and `main`. Other workflows (such as `pages.yml`) already guard on `github.repository == '0xff-ai/ael'` and are left unchanged.

### 2. Fork Documentation & Intentional Upstream-Sync Boundaries

- **Why:** Document retained differences from upstream in a standard location linked from the repository entry point, and avoid unnecessary merge conflicts during upstream syncs.
- **What it affects:** `docs/upstream-differences.md` and the link in `README.md`.
- **Operational impact:** Documentation-only change. Existing `.ael/` specifications and lockfiles (including `.ael/system.k`'s `component.tree_sitter` package list) are intentionally left unchanged so upstream spec updates apply cleanly.

---

## Runtime Source Changes

### 1. Additional Language Parsers: FSL, Haskell, and MoonBit

- **Why:** Enable deterministic AEL symbol anchoring, `@ael-label` critical-section hashing, import/dependency resolution, and `ael check` / `ael lock` verification for `.fsl` (FSL 4/5), `.hs` (Haskell), and `.mbt` (MoonBit) repositories in `totto2727-org`.
- **What it affects:**
  - **Build & vendored grammar:**
    - `Cargo.toml`, `crates/ael-ast/Cargo.toml`, `Cargo.lock` (`cc`, `tree-sitter-language`, `tree-sitter-haskell = "0.24.1"`, `tree-sitter-moonbit = "0.1.0"`)
    - `crates/ael-ast/src/build.rs` (C11 / MSVC / `wasm32-unknown` build script for the vendored FSL grammar)
    - `crates/ael-ast/vendor/tree-sitter-fsl/` (bundled pure-C LR(1) Tree-sitter grammar and generated `parser.c` for FSL 4/5, placed under `vendor/` so AEL excludes generated C/JS from its own source index)
  - **AST extraction, queries, and manifest-backed import resolution (`ael-ast`):**
    - `crates/ael-ast/queries/{fsl,haskell,moonbit}/symbols.scm`
    - `crates/ael-ast/src/langs/{fsl,haskell,moonbit}.rs`, `crates/ael-ast/src/langs/mod.rs`
    - `crates/ael-ast/src/{lib,model,paths,query,index}.rs` (`LanguageId`, `ImportRef`, `ExternalImport`, multi-node declaration/label hashing, `EXCLUDED_DIRS` entries `.mooncakes`/`_build`, and `moon.mod.json` / `moon.pkg.json` / `moon.pkg` manifest tracking and removal)
  - **Engine wiring (`ael-engine`):**
    - `crates/ael-engine/src/bound.rs` (`ExternalImport` matching for Haskell/MoonBit and `ImportRef::FslFile` unindexed relative fallback)
    - `crates/ael-engine/src/drift/git_drift.rs` (`has_same_moon_manifests` routing invalidation on manifest-only edits)
    - `crates/ael-engine/src/drift/tiers.rs`, `crates/ael-engine/src/ignore.rs`, `crates/ael-engine/src/scan.rs` (`*_wbtest.*` MoonBit whitebox test exclusion and sibling test detection)
  - **Tests:**
    - `crates/ael-ast/tests/{fork_langs,properties}.rs`
    - `crates/ael-engine/tests/fork_langs_integration.rs`
- **Operational impact:**
  - Extends `ael-ast` and `ael-engine` to index `.fsl`, `.hs`, and `.mbt` files alongside the 5 upstream languages (Rust, C, TypeScript/JS, Go, Python), which remain unchanged in behavior and lockfile hashes.
  - Preserves the 6-crate workspace boundary and `ael-wasm` pure-Rust `wasm32-wasip1` target (no C grammars added to `ael-wasm`).
  - `ael-ast` compiles one additional static C file (`vendor/tree-sitter-fsl/src/parser.c`) plus `tree-sitter-haskell` and `tree-sitter-moonbit` via `cc`.

---

## Syncing with Upstream

1. `git fetch upstream`
2. Rebase or merge `upstream/main` and update the **Upstream base commit** SHA above.
3. Re-run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `ael check --strict`.
4. If upstream adds native support for FSL, Haskell, or MoonBit, remove the corresponding fork adapter and update this document in the same commit.
