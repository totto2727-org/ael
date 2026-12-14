use std::path::Path;

use ael_ast::model::ExternalImport;
use ael_ast::{
    ImportRef, LanguageId, RepoFileKind, SymbolIndex, SymbolKind, classify_repo_path,
    extract_labels, extract_symbols,
};
use ael_testkit::TestRepo;

#[test]
fn haskell_extracts_symbols_visibility_labels_and_resolves_imports() {
    let repo = TestRepo::new();
    repo.write(
        "src/App/Auth.hs",
        r#"module App.Auth
  ( UserId(..)
  , Role(..)
  , Token
  , Authorizer(..)
  , verify
  ) where

import Data.Map (Map)
import qualified App.Crypto as Crypto

-- | Public newtype wrapper
newtype UserId = UserId Int

data Role = Admin | Member

type Token = String

class Authorizer a where
  authorize :: a -> Bool

instance Authorizer Role where
  authorize Admin = True
  authorize Member = False

-- @ael-label auth.verify
verify :: UserId -> Token -> Bool
verify (UserId 0) _ = False
verify (UserId _) tok =
  let ignored = "-- @ael-label not-a-label"
  in not (null tok) && not (null ignored)

{- @ael-label auth.helper -}
internalHelper :: Int -> Int
internalHelper x = x + 1
"#,
    )
    .write(
        "src/App/Crypto.hs",
        r#"module App.Crypto (hashToken) where

hashToken :: String -> String
hashToken s = s
"#,
    )
    .write(
        "test/App/AuthSpec.hs",
        r#"module App.AuthSpec (spec) where

spec :: IO ()
spec = pure ()
"#,
    );

    let auth_path = Path::new("src/App/Auth.hs");
    assert_eq!(LanguageId::from_path(auth_path), Some(LanguageId::Haskell));
    assert_eq!(
        classify_repo_path("test/App/AuthSpec.hs"),
        RepoFileKind::Test(LanguageId::Haskell)
    );

    let index = SymbolIndex::build(repo.root(), &[]);
    let spans = index.file("src/App/Auth.hs");

    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Module && s.qualified == "App::Auth")
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Struct && s.name == "UserId" && s.is_public())
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Enum && s.name == "Role" && s.is_public())
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::TypeAlias && s.name == "Token" && s.is_public())
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Trait && s.name == "Authorizer" && s.is_public())
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Class && s.qualified == "Authorizer::Role")
    );

    // Multi-equation function deduplicates to a single symbol and carries its type signature.
    let verify_spans: Vec<_> = spans.iter().filter(|s| s.name == "verify").collect();
    assert_eq!(verify_spans.len(), 1);
    assert_eq!(verify_spans[0].kind(), SymbolKind::Function);
    assert!(verify_spans[0].is_public());
    assert_eq!(
        verify_spans[0].signature(),
        Some("verify :: UserId -> Token -> Bool")
    );

    // Unexported helper is indexed with is_public = false.
    let helper = spans
        .iter()
        .find(|s| s.name == "internalHelper")
        .expect("internalHelper indexed");
    assert!(!helper.is_public());

    // Labels from both `--` and `{- -}` comments are extracted, while strings are ignored.
    let labels = index.file_labels("src/App/Auth.hs");
    let tags: Vec<&str> = labels.iter().map(|l| l.tag.as_str()).collect();
    assert_eq!(tags, vec!["auth.verify", "auth.helper"]);
    assert!(labels.iter().all(|l| l.scope_hash.is_some()));

    // Internal import resolves to src/App/Crypto.hs; external import is classified as ExternalImport.
    let crypto_imp = spans
        .iter()
        .find(|s| {
            matches!(
                s.import_ref(),
                Some(ImportRef::HaskellModule { module, package: None }) if module == "App.Crypto"
            )
        })
        .expect("App.Crypto import");
    let crypto_res = index.resolve_import(crypto_imp);
    assert_eq!(
        crypto_res
            .files
            .iter()
            .map(|t| t.file.as_str())
            .collect::<Vec<_>>(),
        vec!["src/App/Crypto.hs"]
    );
    assert!(crypto_res.external.is_empty());

    let map_imp = spans
        .iter()
        .find(|s| {
            matches!(
                s.import_ref(),
                Some(ImportRef::HaskellModule { module, package: None }) if module == "Data.Map"
            )
        })
        .expect("Data.Map import");
    let map_res = index.resolve_import(map_imp);
    assert!(map_res.files.is_empty());
    assert_eq!(
        map_res.external[0].import,
        ExternalImport::HaskellModule("Data.Map".into())
    );
}

#[test]
fn moonbit_extracts_symbols_tests_labels_and_resolves_packages() {
    let repo = TestRepo::new();
    repo.write(
        "src/auth/token.mbt",
        r#"pub struct Token {
  raw : String
}

pub fn make_token(raw : String) -> Token {
  { raw, }
}
"#,
    )
    .write(
        "src/app/service.mbt",
        r#"/// Public constant
pub const MAX_RETRIES : Int = 3

let default_timeout : Int = 30

pub struct Session {
  token : @auth.Token
}

pub enum Status {
  Active
  Revoked
}

pub trait Verifier {
  check(Self) -> Bool
}

pub type SessionId = String

pub impl Verifier for Session with check(self) {
  let _ = @json.parse(self.token.raw)
  true
}

// @ael-label session.start
pub fn Session::start(raw : String) -> Session {
  let _fake = "// @ael-label ignored-string"
  { token: @auth.make_token(raw) }
}

pub fn run() -> Bool {
  let s = Session::start("abc")
  s.check()
}

test "session starts active" {
  assert_true!(run())
}
"#,
    )
    .write(
        "src/app/service_wbtest.mbt",
        r#"test "whitebox helper" {
  assert_eq!(default_timeout, 30)
}
"#,
    );

    assert_eq!(
        LanguageId::from_path(Path::new("src/app/service.mbt")),
        Some(LanguageId::MoonBit)
    );
    assert_eq!(
        classify_repo_path("src/app/service_wbtest.mbt"),
        RepoFileKind::Test(LanguageId::MoonBit)
    );

    let index = SymbolIndex::build(repo.root(), &[]);
    let spans = index.file("src/app/service.mbt");

    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Const && s.name == "MAX_RETRIES" && s.is_public())
    );
    assert!(
        spans.iter().any(|s| s.kind() == SymbolKind::Static
            && s.name == "default_timeout"
            && !s.is_public())
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Struct && s.name == "Session" && s.is_public())
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Enum && s.name == "Status" && s.is_public())
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Trait && s.name == "Verifier" && s.is_public())
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::TypeAlias && s.name == "SessionId" && s.is_public())
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Method && s.qualified == "Session::check")
    );
    assert!(spans.iter().any(|s| s.kind() == SymbolKind::Method
        && s.qualified == "Session::start"
        && s.is_public()));
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Function && s.name == "run" && s.is_public())
    );
    assert!(spans.iter().any(|s| s.kind() == SymbolKind::Function
        && s.name == "session_starts_active"
        && s.is_test()));

    let labels = index.file_labels("src/app/service.mbt");
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].tag, "session.start");
    assert!(labels[0].scope_hash.is_some());

    let auth_imp = spans
        .iter()
        .find(|s| s.import_ref() == Some(&ImportRef::MoonBitPackage("auth".into())))
        .expect("@auth package ref");
    let auth_res = index.resolve_import(auth_imp);
    assert_eq!(
        auth_res
            .files
            .iter()
            .map(|t| t.file.as_str())
            .collect::<Vec<_>>(),
        vec!["src/auth/token.mbt"]
    );

    let json_imp = spans
        .iter()
        .find(|s| s.import_ref() == Some(&ImportRef::MoonBitPackage("json".into())))
        .expect("@json external package ref");
    let json_res = index.resolve_import(json_imp);
    assert!(json_res.files.is_empty());
    assert_eq!(
        json_res.external[0].import,
        ExternalImport::MoonBitPackage("json".into())
    );
}

#[test]
fn fsl_extracts_declarations_labels_imports_and_rejects_repo_escape() {
    let repo = TestRepo::new();
    repo.write(
        "specs/cart.fsl",
        r#"fsl 5

@requirement("REQ-CART-001", "Cart stock never goes negative")
spec ShoppingCart {
  const MAX_QTY = 5
  type Qty = 0..5
  enum Phase { Open, CheckedOut }
  struct LineItem { qty: Qty }

  def is_open(p: Phase) = p == Open

  state {
    phase: Phase,
    count: Qty
  }

  init {
    phase = Open
    count = 0
  }

  // @ael-label cart.add
  action add_item() {
    requires phase == Open and count < 5
    count = count + 1
  }

  /* @ael-label cart.inv */
  invariant NonNegative {
    count >= 0
  }

  scenario HappyPath "Adds one item" {
    add_item
    then count == 1
  }
}
"#,
    )
    .write(
        "specs/system.fsl",
        r#"fsl 5

compose OrderSystem {
  use ShoppingCart as cart from "cart.fsl"
  use Outside as ext from "../../escape.fsl"

  state { linked: Bool }
  init { linked = false }

  action link() = cart.add_item() {
    linked = true
  }

  invariant LinkedSafe { linked == true or linked == false }
}
"#,
    );

    let index = SymbolIndex::build(repo.root(), &[]);
    let cart_spans = index.file("specs/cart.fsl");

    assert!(
        cart_spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Class && s.name == "ShoppingCart")
    );
    assert!(
        cart_spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Const && s.qualified == "ShoppingCart::MAX_QTY")
    );
    assert!(
        cart_spans
            .iter()
            .any(|s| s.kind() == SymbolKind::TypeAlias && s.qualified == "ShoppingCart::Qty")
    );
    assert!(
        cart_spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Enum && s.qualified == "ShoppingCart::Phase")
    );
    assert!(
        cart_spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Struct && s.qualified == "ShoppingCart::LineItem")
    );
    assert!(
        cart_spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Method && s.qualified == "ShoppingCart::is_open")
    );
    assert!(
        cart_spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Static && s.qualified == "ShoppingCart::count")
    );
    assert!(
        cart_spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Method && s.qualified == "ShoppingCart::init")
    );
    assert!(
        cart_spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Method && s.qualified == "ShoppingCart::add_item")
    );
    assert!(
        cart_spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Method && s.qualified == "ShoppingCart::NonNegative")
    );
    assert!(cart_spans.iter().any(|s| {
        s.kind() == SymbolKind::Method && s.qualified == "ShoppingCart::HappyPath" && s.is_test()
    }));

    let labels = index.file_labels("specs/cart.fsl");
    let tags: Vec<&str> = labels.iter().map(|l| l.tag.as_str()).collect();
    assert_eq!(tags, vec!["cart.add", "cart.inv"]);
    assert!(labels.iter().all(|l| l.scope_hash.is_some()));

    // Comments inside strings are never scanned as labels.
    let string_only = extract_labels(
        Path::new("specs/str.fsl"),
        "spec S {\n  @requirement(\"R1\", \"// @ael-label fake\")\n  action a() { }\n}\n",
    );
    assert!(string_only.is_empty());

    // Compose imports resolve local relative paths and reject repo-escaping paths.
    let sys_spans = index.file("specs/system.fsl");
    let local_imp = sys_spans
        .iter()
        .find(|s| {
            matches!(
                s.import_ref(),
                Some(ImportRef::FslFile { raw, .. }) if raw == "cart.fsl"
            )
        })
        .expect("cart.fsl import");
    let local_res = index.resolve_import(local_imp);
    assert_eq!(
        local_res
            .files
            .iter()
            .map(|t| t.file.as_str())
            .collect::<Vec<_>>(),
        vec!["specs/cart.fsl"]
    );

    let escape_imp = sys_spans
        .iter()
        .find(|s| {
            matches!(
                s.import_ref(),
                Some(ImportRef::FslFile { raw, normalized: None }) if raw == "../../escape.fsl"
            )
        })
        .expect("escaping import should have normalized = None");
    let escape_res = index.resolve_import(escape_imp);
    assert!(escape_res.files.is_empty());

    // Body hash ignores comment edits but detects semantic token edits.
    let v1 = extract_symbols(
        Path::new("specs/a.fsl"),
        "spec A { action inc() { // comment\n x = x + 1 } }",
    );
    let v2 = extract_symbols(
        Path::new("specs/a.fsl"),
        "spec A { action inc() { /* other */\n x = x + 1 } }",
    );
    let v3 = extract_symbols(
        Path::new("specs/a.fsl"),
        "spec A { action inc() { x = x + 2 } }",
    );
    let h1 = v1.iter().find(|s| s.name == "inc").unwrap().body_hash();
    let h2 = v2.iter().find(|s| s.name == "inc").unwrap().body_hash();
    let h3 = v3.iter().find(|s| s.name == "inc").unwrap().body_hash();
    assert_eq!(h1, h2);
    assert_ne!(h1, h3);
}

#[test]
fn haskell_regression_multiclause_hash_label_scope_imports_signatures_and_self_reexport() {
    // [C1] + [C2]: label above signature hashes body, and 2nd clause edit changes both body_hash and label scope_hash.
    let v1 = r#"module Auth (verify) where

-- @ael-label hs.verify
verify :: Int -> Bool
verify 0 = False
verify n = n > 0
"#;
    let v2 = r#"module Auth (verify) where

-- @ael-label hs.verify
verify :: Int -> Bool
verify 0 = False
verify n = n > 10
"#;
    let syms1 = extract_symbols(Path::new("src/Auth.hs"), v1);
    let syms2 = extract_symbols(Path::new("src/Auth.hs"), v2);
    let f1 = syms1.iter().find(|s| s.name == "verify").unwrap();
    let f2 = syms2.iter().find(|s| s.name == "verify").unwrap();
    assert_eq!(f1.start_line(), 4);
    assert_eq!(f1.end_line(), 6);
    assert_ne!(f1.body_hash(), f2.body_hash());

    let lbl1 = extract_labels(Path::new("src/Auth.hs"), v1);
    let lbl2 = extract_labels(Path::new("src/Auth.hs"), v2);
    assert_ne!(lbl1[0].scope_hash, lbl2[0].scope_hash);

    // [M7] + [m2]: AST boundary signatures do not truncate on `where` inside identifiers,
    // and `module SelfExp (module SelfExp) where` exports all declarations.
    let self_exp = r#"module SelfExp (module SelfExp) where

data Somewhere = Here | There

class Anywhere a where
  go :: a -> Int
"#;
    let se_syms = extract_symbols(Path::new("src/SelfExp.hs"), self_exp);
    let somewhere = se_syms.iter().find(|s| s.name == "Somewhere").unwrap();
    assert!(somewhere.is_public());
    assert_eq!(somewhere.signature(), Some("data Somewhere"));
    let anywhere = se_syms.iter().find(|s| s.name == "Anywhere").unwrap();
    assert!(anywhere.is_public());
    assert_eq!(anywhere.signature(), Some("class Anywhere a"));

    // [M4]: explicit module header prevents external `Data.Map` from matching `src/MyApp/Data/Map.hs`,
    // and GHC PackageImports `import "containers" App.Crypto` stays external.
    let repo = TestRepo::new();
    repo.write(
        "src/MyApp/Data/Map.hs",
        "module MyApp.Data.Map (empty) where\nempty :: Int\nempty = 0\n",
    )
    .write(
        "src/App/Crypto.hs",
        "module App.Crypto (hash) where\nhash :: Int\nhash = 1\n",
    )
    .write(
        "src/App/Main.hs",
        r#"module App.Main (run) where
import Data.Map
import "containers" App.Crypto
run :: Int
run = 1
"#,
    );
    let index = SymbolIndex::build(repo.root(), &[]);
    let main_spans = index.file("src/App/Main.hs");
    let map_imp = main_spans
        .iter()
        .find(|s| matches!(s.import_ref(), Some(ImportRef::HaskellModule { module, .. }) if module == "Data.Map"))
        .unwrap();
    let map_res = index.resolve_import(map_imp);
    assert!(
        map_res.files.is_empty(),
        "external Data.Map must not match MyApp.Data.Map: {:?}",
        map_res.files
    );
    let pkg_imp = main_spans
        .iter()
        .find(|s| matches!(s.import_ref(), Some(ImportRef::HaskellModule { package: Some(p), .. }) if p == "containers"))
        .unwrap();
    assert!(index.resolve_import(pkg_imp).files.is_empty());
}

#[test]
fn moonbit_regression_tests_aliases_manifests_attributes_and_composite_impl() {
    let repo = TestRepo::new();
    repo.write("moon.mod.json", r#"{ "name": "org/app", "source": "src" }"#)
        .write("src/secret/vault.mbt", "pub fn key() -> Int { 42 }\n")
        .write(
            "src/export/json/writer.mbt",
            "pub fn write() -> String { \"{}\" }\n",
        )
        .write(
            "src/front/moon.pkg.json",
            r#"{
  "import": [
    { "path": "org/app/secret", "alias": "sec" },
    "moonbitlang/core/json"
  ]
}"#,
        )
        .write(
            "src/front/app.mbt",
            r#"#cfg(target="js")
pub const BACKEND : String = "js"

pub typealias Array[Int] as Ints
pub typealias @sec.Remote as Local
pub typealias @sec.DirectType
pub fnalias @sec.key as secret_key
pub traitalias @sec.Show as LocalShow

pub impl Show for (Int, String) with output(self, logger) {
  let _ = @json.parse("{}")
  let _ = @sec.key()
}

test {
  inspect(1, content="expected")
}

#skip("flaky")
test "real name" {
  assert_true!(true)
}
"#,
        );

    let index = SymbolIndex::build(repo.root(), &[]);
    let spans = index.file("src/front/app.mbt");

    // [M7]: attribute `=` does not truncate const signature.
    let backend = spans.iter().find(|s| s.name == "BACKEND").unwrap();
    assert!(
        backend
            .signature()
            .is_some_and(|sig| sig.contains("BACKEND : String")),
        "unexpected BACKEND signature: {:?}",
        backend.signature()
    );

    // [M2]: aliases bind local names, not target types.
    for expected in ["Ints", "Local", "DirectType", "secret_key", "LocalShow"] {
        assert!(
            spans.iter().any(|s| s.name == expected),
            "expected alias `{expected}` in {:?}",
            spans.iter().map(|s| &s.name).collect::<Vec<_>>()
        );
    }
    assert!(
        !spans.iter().any(|s| s.name == "Array"),
        "typealias must not extract referenced type `Array`"
    );

    // [m3]: composite `impl` type preserves full normalized type name.
    assert!(
        spans
            .iter()
            .any(|s| s.kind() == SymbolKind::Method && s.qualified == "(Int, String)::output"),
        "expected `(Int, String)::output`, got {:?}",
        spans.iter().map(|s| &s.qualified).collect::<Vec<_>>()
    );

    // [M1]: unnamed test uses `test_1` (not `"expected"`), attributed test uses `"real_name"` (not `"flaky"`).
    assert!(spans.iter().any(|s| s.is_test() && s.name == "test_1"));
    assert!(spans.iter().any(|s| s.is_test() && s.name == "real_name"));
    assert!(
        !spans
            .iter()
            .any(|s| s.name == "expected" || s.name == "flaky")
    );

    // [M4]: manifest resolves `@sec` -> `src/secret/vault.mbt` and keeps external `@json` external.
    let sec_imp = spans
        .iter()
        .find(|s| s.import_ref() == Some(&ImportRef::MoonBitPackage("sec".into())))
        .unwrap();
    assert_eq!(
        index
            .resolve_import(sec_imp)
            .files
            .iter()
            .map(|t| t.file.as_str())
            .collect::<Vec<_>>(),
        vec!["src/secret/vault.mbt"]
    );
    let json_imp = spans
        .iter()
        .find(|s| s.import_ref() == Some(&ImportRef::MoonBitPackage("json".into())))
        .unwrap();
    assert!(
        index.resolve_import(json_imp).files.is_empty(),
        "external moonbitlang/core/json must not match src/export/json/writer.mbt"
    );
}

#[test]
fn fsl_regression_annotations_label_scope_contextual_keywords_newline_state_and_governance() {
    let v1 = r#"fsl 5

governance ReleaseGate {
  const MAX: Int = 5
  def next(x: Int): Int = step + 1
  def check(x: Int) -> Bool {
    x > 0
  }

  state {
    step: 0..5
    error: Bool = false
  }

  // @ael-label gate.step
  @requirement("REQ-1", "Advance step")
  action step() {
    step = step + 1
  }

  action process() {
    error = true
  }
}
"#;
    let v2 = v1.replace("step = step + 1", "step = step + 2");
    let syms = extract_symbols(Path::new("specs/gate.fsl"), v1);
    for expected in [
        "ReleaseGate",
        "ReleaseGate::MAX",
        "ReleaseGate::next",
        "ReleaseGate::check",
        "ReleaseGate::step",
        "ReleaseGate::error",
        "ReleaseGate::process",
    ] {
        assert!(
            syms.iter().any(|s| s.qualified == expected),
            "missing FSL symbol `{expected}` in {:?}",
            syms.iter().map(|s| &s.qualified).collect::<Vec<_>>()
        );
    }

    // [C1]: `@ael-label` above `@requirement(...)` hashes the `action` body.
    let lbl1 = extract_labels(Path::new("specs/gate.fsl"), v1);
    let lbl2 = extract_labels(Path::new("specs/gate.fsl"), &v2);
    assert_eq!(lbl1[0].tag, "gate.step");
    assert_ne!(lbl1[0].scope_hash, lbl2[0].scope_hash);
}

#[test]
fn regression_r_c1_r_m2_r_m1_r_m2_manifest_removal_root_pkg_headerless_hs_and_using() {
    // [R-C1] + [R-M2]: root MoonBit package (`dir_of("lib.mbt") == "."`), subpackage importing root,
    // coexisting `moon.pkg.json` + `moon.pkg`, and `remove_file` on manifests without panic.
    let repo = TestRepo::new();
    repo.write("moon.mod.json", r#"{ "name": "org/rootpkg" }"#)
        .write(
            "moon.pkg.json",
            r#"{ "import": [{ "path": "org/rootpkg/sub", "alias": "s" }] }"#,
        )
        .write("lib.mbt", "pub fn root_fn() -> Int { @s.sub_fn() }\n")
        .write(
            "sub/moon.pkg.json",
            r#"{ "import": [{ "path": "org/rootpkg", "alias": "root" }] }"#,
        )
        .write("sub/moon.pkg", "import {\n  \"org/rootpkg\" @root,\n}\n")
        .write(
            "sub/helper.mbt",
            "pub fn sub_fn() -> Int { @root.root_fn() }\n",
        );

    let mut index = SymbolIndex::build(repo.root(), &[]);
    let root_imp = index
        .file("lib.mbt")
        .iter()
        .find(|s| s.import_ref() == Some(&ImportRef::MoonBitPackage("s".into())))
        .expect("@s import in root lib.mbt")
        .clone();
    assert_eq!(
        index
            .resolve_import(&root_imp)
            .files
            .iter()
            .map(|t| t.file.as_str())
            .collect::<Vec<_>>(),
        vec!["sub/helper.mbt"]
    );

    let sub_imp = index
        .file("sub/helper.mbt")
        .iter()
        .find(|s| s.import_ref() == Some(&ImportRef::MoonBitPackage("root".into())))
        .expect("@root import in sub/helper.mbt")
        .clone();
    assert_eq!(
        index
            .resolve_import(&sub_imp)
            .files
            .iter()
            .map(|t| t.file.as_str())
            .collect::<Vec<_>>(),
        vec!["lib.mbt"]
    );

    // Removing `sub/moon.pkg` must not panic and must keep `sub/moon.pkg.json` active.
    let before = index.clone();
    index.remove_file("sub/moon.pkg");
    assert!(!index.has_same_moon_manifests(&before));
    assert_eq!(
        index
            .resolve_import(&sub_imp)
            .files
            .iter()
            .map(|t| t.file.as_str())
            .collect::<Vec<_>>(),
        vec!["lib.mbt"]
    );
    // Removing remaining manifests must not panic.
    index.remove_file("sub/moon.pkg.json");
    index.remove_file("moon.pkg.json");
    index.remove_file("moon.mod.json");

    // [R-m1]: Headerless Haskell file resolves via path suffix fallback.
    let hs_repo = TestRepo::new();
    hs_repo
        .write("src/Util.hs", "helper :: Int -> Int\nhelper x = x + 1\n")
        .write(
            "src/Main.hs",
            "module Main (main) where\nimport Util\nmain :: Int\nmain = helper 1\n",
        );
    let hs_index = SymbolIndex::build(hs_repo.root(), &[]);
    let util_imp = hs_index
        .file("src/Main.hs")
        .iter()
        .find(|s| matches!(s.import_ref(), Some(ImportRef::HaskellModule { module, .. }) if module == "Util"))
        .expect("Util import");
    assert_eq!(
        hs_index
            .resolve_import(util_imp)
            .files
            .iter()
            .map(|t| t.file.as_str())
            .collect::<Vec<_>>(),
        vec!["src/Util.hs"]
    );

    // [R-m2]: `pub using @pkg { type Foo, trait Bar, baz }` without `as` extracts Foo, Bar, baz.
    let using_src = "pub using @pkg { type Foo, trait Bar, baz }\n";
    let using_syms = extract_symbols(Path::new("src/reexport.mbt"), using_src);
    for expected in ["Foo", "Bar", "baz"] {
        assert!(
            using_syms
                .iter()
                .any(|s| s.name == expected && s.is_public()),
            "expected `{expected}` from `pub using` in {:?}",
            using_syms.iter().map(|s| &s.name).collect::<Vec<_>>()
        );
    }
}
