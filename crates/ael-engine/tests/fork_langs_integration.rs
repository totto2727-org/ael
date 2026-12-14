use ael_engine::{CheckOptions, CheckOutcome, CheckReport, Engine, EngineConfig};
use ael_model::{AgentDiagnostic, Rule, Severity};
use ael_testkit::TestRepo;

fn accepted_strict_opts() -> CheckOptions {
    CheckOptions {
        strict: true,
        yes: true,
        ..CheckOptions::default()
    }
}

fn diagnostics(report: &CheckReport) -> &[AgentDiagnostic] {
    match &report.outcome {
        CheckOutcome::Evaluated(eval) => &eval.diagnostics,
        CheckOutcome::ReadonlySpecBlocked { diagnostics } => diagnostics,
    }
}

#[test]
fn ael_lock_and_check_detect_symbols_labels_forbids_and_drift_across_fsl_haskell_moonbit() {
    let repo = TestRepo::new();
    repo.with_kcl_mod("polyglot", &[])
        .spec(
            "system.k",
            r#"import ael
import ael.impl
import ael.ref

ael.Component("specs") {
    title = "FSL Specs"
    statement = "Formal specifications."
    forbids = [ref.component("hs_core")]
}

ael.Component("hs_core") {
    title = "Haskell Core"
    statement = "Pure Haskell logic."
}

ael.Component("mbt_core") {
    title = "MoonBit Core"
    statement = "MoonBit runtime logic."
}

ael.Operation(ref.component("specs"), "add_item") {
    title = "Add item"
    statement = "Adds an item to the cart model."
}

ael.Operation(ref.component("hs_core"), "verify") {
    title = "Verify token"
    statement = "Verifies user tokens."
}

ael.Operation(ref.component("mbt_core"), "start_session") {
    title = "Start session"
    statement = "Starts a session."
}

impl.Bind(ref.component("specs")) {
    owns = [impl.glob("specs/**")]
}

impl.Bind(ref.component("hs_core")) {
    owns = [impl.glob("hs/**")]
}

impl.Bind(ref.component("mbt_core")) {
    owns = [impl.glob("mbt/**")]
}

impl.Bind(ref.component("specs").operation("add_item")) {
    code = [
        impl.symbol("ShoppingCart::add_item", file = "specs/cart.fsl")
        impl.label("cart.add")
    ]
}

impl.Bind(ref.component("hs_core").operation("verify")) {
    code = [
        impl.symbol("verify", file = "hs/Auth.hs")
        impl.label("hs.verify")
    ]
}

impl.Bind(ref.component("mbt_core").operation("start_session")) {
    code = [
        impl.symbol("Session::start", file = "mbt/session.mbt")
        impl.label("mbt.start")
    ]
}
"#,
        )
        .write(
            "specs/cart.fsl",
            r#"fsl 5

spec ShoppingCart {
  state { count: 0..5 }
  init { count = 0 }

  // @ael-label cart.add
  action add_item() {
    requires count < 5
    count = count + 1
  }
}
"#,
        )
        .write(
            "hs/Auth.hs",
            r#"module Auth (verify) where

-- @ael-label hs.verify
verify :: String -> Bool
verify s = not (null s)
"#,
        )
        .write(
            "mbt/session.mbt",
            r#"pub struct Session {
  active : Bool
}

// @ael-label mbt.start
pub fn Session::start() -> Session {
  { active: true }
}
"#,
        );

    let mut engine = Engine::new(EngineConfig::new(repo.root())).expect("engine");

    // 1. `ael lock` succeeds and writes `.ael/ael.lock` covering all 3 languages.
    let lock_res = engine.lock().expect("lock succeeds across fsl/hs/mbt");
    assert!(
        lock_res.signatures >= 3,
        "expected >= 3 locked signatures, got {}",
        lock_res.signatures
    );
    assert!(
        lock_res.labels >= 3,
        "expected >= 3 locked labels, got {}",
        lock_res.labels
    );

    // 2. `ael check --strict --yes` is completely clean right after lock.
    let clean = engine
        .check(&accepted_strict_opts())
        .expect("check succeeds");
    let clean_errors: Vec<_> = diagnostics(&clean)
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert!(
        clean_errors.is_empty(),
        "expected no errors after lock, got: {clean_errors:?}"
    );

    // 3. Mutate the labeled FSL action body -> triggers drift/label-modified.
    repo.write(
        "specs/cart.fsl",
        r#"fsl 5

spec ShoppingCart {
  state { count: 0..5 }
  init { count = 0 }

  // @ael-label cart.add
  action add_item() {
    requires count < 4
    count = count + 2
  }
}
"#,
    );
    let fsl_drift = engine
        .check(&accepted_strict_opts())
        .expect("check after fsl edit");
    assert!(
        diagnostics(&fsl_drift)
            .iter()
            .any(|d| d.rule == Rule::DriftLabelModified),
        "expected drift/label-modified on FSL edit, got: {:?}",
        diagnostics(&fsl_drift)
    );

    // 4. Mutate Haskell signature -> triggers drift/signature-changed or drift/label-modified.
    repo.write(
        "hs/Auth.hs",
        r#"module Auth (verify) where

-- @ael-label hs.verify
verify :: String -> Int -> Bool
verify s _ = not (null s)
"#,
    );
    let hs_drift = engine
        .check(&accepted_strict_opts())
        .expect("check after hs signature edit");
    assert!(
        diagnostics(&hs_drift).iter().any(|d| matches!(
            d.rule,
            Rule::DriftSignatureChanged | Rule::DriftLabelModified
        )),
        "expected drift on Haskell edit, got: {:?}",
        diagnostics(&hs_drift)
    );

    // 5. Mutate MoonBit labeled body -> triggers drift/label-modified.
    repo.write(
        "mbt/session.mbt",
        r#"pub struct Session {
  active : Bool
}

// @ael-label mbt.start
pub fn Session::start() -> Session {
  { active: false }
}
"#,
    );
    let mbt_drift = engine
        .check(&accepted_strict_opts())
        .expect("check after mbt edit");
    assert!(
        diagnostics(&mbt_drift)
            .iter()
            .any(|d| d.rule == Rule::DriftLabelModified
                && d.loc
                    .as_ref()
                    .is_some_and(|loc| loc.file.as_os_str() == "mbt/session.mbt")),
        "expected drift/label-modified on MoonBit edit, got: {:?}",
        diagnostics(&mbt_drift)
    );
}

#[test]
fn ael_check_enforces_forbidden_imports_across_fsl_haskell_and_moonbit() {
    let repo = TestRepo::new();
    repo.with_kcl_mod("forbids_test", &[])
        .spec(
            "system.k",
            r#"import ael
import ael.impl
import ael.ref

ael.Component("front") {
    title = "Front"
    statement = "Front-end modules."
    forbids = [ref.component("secret")]
}

ael.Component("secret") {
    title = "Secret"
    statement = "Restricted internal modules."
}

impl.Bind(ref.component("front")) {
    owns = [impl.glob("front/**")]
}

impl.Bind(ref.component("secret")) {
    owns = [impl.glob("secret/**")]
}
"#,
        )
        .write(
            "secret/vault.fsl",
            "fsl 5\nspec Vault { state { x: 0..1 } init { x = 0 } }\n",
        )
        .write(
            "front/app.fsl",
            "fsl 5\ncompose App {\n  use Vault as v from \"../secret/vault.fsl\"\n}\n",
        )
        .write(
            "secret/Vault.hs",
            "module Vault (key) where\nkey :: Int\nkey = 1\n",
        )
        .write(
            "front/App.hs",
            "module App (main) where\nimport Vault\nmain :: Int\nmain = key\n",
        )
        .write("secret/vault.mbt", "pub fn key() -> Int { 1 }\n")
        .write("front/app.mbt", "pub fn run() -> Int { @secret.key() }\n");

    let mut engine = Engine::new(EngineConfig::new(repo.root())).expect("engine");
    let report = engine
        .check(&accepted_strict_opts())
        .expect("check succeeds");
    let forbidden_files: Vec<String> = diagnostics(&report)
        .iter()
        .filter(|d| d.rule == Rule::ArchForbiddenDep)
        .filter_map(|d| {
            d.loc
                .as_ref()
                .map(|loc| loc.file.to_string_lossy().into_owned())
        })
        .collect();

    assert!(
        forbidden_files.iter().any(|f| f == "front/app.fsl"),
        "expected arch/forbidden-dep on front/app.fsl, got {forbidden_files:?}"
    );
    assert!(
        forbidden_files.iter().any(|f| f == "front/App.hs"),
        "expected arch/forbidden-dep on front/App.hs, got {forbidden_files:?}"
    );
    assert!(
        forbidden_files.iter().any(|f| f == "front/app.mbt"),
        "expected arch/forbidden-dep on front/app.mbt, got {forbidden_files:?}"
    );
}
