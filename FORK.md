# Fork Differences (`totto2727-org/ael`)

This repository is an upstream-first fork of [`0xff-ai/ael`](https://github.com/0xff-ai/ael).

- **Upstream repository:** `https://github.com/0xff-ai/ael`
- **Base comparison revision:** `origin/main` at fork creation (`7c1908b` — check `git merge-base upstream/main HEAD` when syncing)

## Retained Differences

### 1. Additional Language Parsers: FSL, Haskell, and MoonBit

- **Purpose:** Enable AEL symbol anchoring, `@ael-label` critical-section tracking, import resolution, and `ael check` / `ael lock` verification for `.fsl` (FSL 4/5), `.hs` (Haskell), and `.mbt` (MoonBit) repositories used across `totto2727-org`.
- **Affected areas:**
  - `Cargo.toml`, `crates/ael-ast/Cargo.toml`, `crates/ael-ast/src/build.rs`
  - `crates/ael-ast/vendor/tree-sitter-fsl/` (bundled Tree-sitter grammar and generated `parser.c` for FSL, kept under `vendor/` so AEL does not index generated C/JS as production sources)
  - `crates/ael-ast/queries/{fsl,haskell,moonbit}/symbols.scm`
  - `crates/ael-ast/src/langs/{fsl,haskell,moonbit}.rs`, `crates/ael-ast/src/langs/mod.rs`
  - `crates/ael-ast/src/{lib,model,paths,query,index}.rs`
  - `crates/ael-engine/src/{bound,ignore,scan}.rs`, `crates/ael-engine/src/drift/tiers.rs`
  - `crates/ael-ast/tests/{fork_langs,properties}.rs`, `crates/ael-engine/tests/fork_langs_integration.rs`
- **Operational impact:**
  - Adds `tree-sitter-haskell = "0.24.1"` and `tree-sitter-moonbit = "0.1.0"` (both on `tree-sitter-language = "0.1"`, ABI-compatible with `tree-sitter = "0.27"`) plus a bundled pure-C Tree-sitter grammar for FSL compiled via `cc` in `crates/ael-ast/src/build.rs`.
  - Preserves the 6-crate workspace architecture and `ael-wasm` pure-Rust WASI boundary (no C grammars added to `ael-wasm`).
  - Existing 5 upstream languages (Rust, C, TypeScript/JS, Go, Python) and existing `.ael/` specs/locks remain intentionally untouched (including `.ael/system.k`'s `component.tree_sitter` package list) to minimize merge conflicts during upstream syncs.

### 2. GitHub Actions Runner Label in `.github/workflows/ci.yml`

- **Purpose:** Upstream uses a private `instabox-medium` runner label unavailable in `totto2727-org/ael`.
- **Affected areas:** `.github/workflows/ci.yml` (`runs-on: ubuntu-latest`).
- **Operational impact:** Allows standard GitHub-hosted Ubuntu runners to execute the full CI pipeline on fork pull requests.

## Syncing with Upstream

1. `git fetch upstream`
2. Rebase or merge `upstream/main` onto the fork branch.
3. Re-run `cargo test`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, and `ael check`.
4. If upstream adds native support for any of FSL, Haskell, or MoonBit, drop the corresponding fork adapter in favor of upstream.
