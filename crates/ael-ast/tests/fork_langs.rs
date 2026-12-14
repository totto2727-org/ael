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
        .find(|s| s.import_ref() == Some(&ImportRef::HaskellModule("App.Crypto".into())))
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
        .find(|s| s.import_ref() == Some(&ImportRef::HaskellModule("Data.Map".into())))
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
