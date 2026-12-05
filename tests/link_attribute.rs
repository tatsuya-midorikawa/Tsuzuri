//! W17: per-`extern` `@link("name")` system libraries and Windows `dllimport`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use tsuzuri::diagnostic::DiagnosticKind;
use tsuzuri::driver::LinkInputs;
use tsuzuri::syntax::SourceKind;
use tsuzuri::target::{Platform, PlatformScope, Triple};
use tsuzuri::{analyze, formatter, llvm};

fn check_err(source: &str) -> tsuzuri::diagnostic::Diagnostic {
    analyze(source).expect_err(source)
}

#[test]
fn link_attribute_parses_and_checks_names() {
    let ok = "\
@link(\"user32\")
extern \"MessageBeep\" def beep :: i32u -> i32

@trusted @link(\"gdi32\")
extern \"GdiFlush\" def flush_one :: unit -> bool

@link(\"gdi32\")
@trusted
extern \"env\" \"GdiSetBatchLimit\" def set_batch :: i32u -> i32u

def main :: unit -> i32 = \\() -> 0i32
";
    let module = analyze(ok).expect("valid @link declarations must pass check");
    assert_eq!(
        module
            .link_libraries
            .get("MessageBeep")
            .map(|s| s.iter().map(String::as_str).collect::<Vec<_>>()),
        Some(vec!["user32"])
    );
    assert_eq!(
        module
            .link_libraries
            .get("GdiFlush")
            .map(|s| s.iter().map(String::as_str).collect::<Vec<_>>()),
        Some(vec!["gdi32"])
    );
    assert_eq!(
        module
            .link_libraries
            .get("GdiSetBatchLimit")
            .map(|s| s.iter().map(String::as_str).collect::<Vec<_>>()),
        Some(vec!["gdi32"])
    );
    // Formatter preserves `@link(...)` byte-for-byte.
    let formatted = formatter::format_source("Main.tz", ok, SourceKind::Code)
        .expect("format ok")
        .formatted;
    assert_eq!(formatted, ok);

    // M22 interaction: `@link` on the line right after a bodyless extern starts the next declaration.
    let consecutive = "\
extern \"abs\" def c_abs :: i32 -> i32
@link(\"gdi32\")
extern \"GdiFlush\" def gdi_flush :: unit -> bool
def main :: unit -> i32 = \\() -> c_abs 0i32
";
    assert!(analyze(consecutive).is_ok());

    // Syntax errors (`E0002` `link_attribute_syntax`).
    for bad_syntax in [
        "@link\nextern \"f\" def f :: unit -> i32\n0\n",
        "@link()\nextern \"f\" def f :: unit -> i32\n0\n",
        "@link(user32)\nextern \"f\" def f :: unit -> i32\n0\n",
        "@link(\"a\", \"b\")\nextern \"f\" def f :: unit -> i32\n0\n",
    ] {
        let err = check_err(bad_syntax);
        assert_eq!(err.code, "E0002", "{bad_syntax}: {err:?}");
        assert_eq!(
            err.kind,
            Some(DiagnosticKind::LinkAttributeSyntax.id()),
            "{bad_syntax}: {err:?}"
        );
    }

    // Invalid library names (`E1008` `link_invalid_name`).
    for bad_name in [
        "\"libuser32\"",
        "\"user32.lib\"",
        "\"../x\"",
        "\"C:/x\"",
        "\"\"",
    ] {
        let src = format!("@link({bad_name})\nextern \"f\" def f :: unit -> i32\n0\n");
        let err = check_err(&src);
        assert_eq!(err.code, "E1008", "{src}: {err:?}");
        assert_eq!(
            err.kind,
            Some(DiagnosticKind::LinkInvalidName.id()),
            "{src}: {err:?}"
        );
    }

    // Misplaced `@link` (`E0002` `misplaced_link_attribute`).
    for misplaced in [
        "@link(\"m\")\ndef f :: i32 -> i32 = \\x -> x\n0\n",
        "@link(\"m\")\nexport def f :: i32 -> i32 = \\x -> x\n",
        "@link(\"m\")\nextern type H\n0\n",
        "record P { x: i32 }\n@link(\"m\")\nextern view def r :: i64 -> P\n0\n",
    ] {
        let err = check_err(misplaced);
        assert_eq!(err.code, "E0002", "{misplaced}: {err:?}");
        assert_eq!(
            err.kind,
            Some(DiagnosticKind::MisplacedLinkAttribute.id()),
            "{misplaced}: {err:?}"
        );
    }

    // Implicit `tsuzuri_host_` symbol (`E1008` `link_needs_symbol`).
    let no_sym = check_err("@link(\"user32\")\nextern def host_fn :: unit -> i32\n0\n");
    assert_eq!(no_sym.code, "E1008");
    assert_eq!(no_sym.kind, Some(DiagnosticKind::LinkNeedsSymbol.id()));

    // Duplicate `@link` (`E1008` `link_repeated`).
    let dup =
        check_err("@link(\"user32\")\n@link(\"gdi32\")\nextern \"f\" def f :: unit -> i32\n0\n");
    assert_eq!(dup.code, "E1008");
    assert_eq!(dup.kind, Some(DiagnosticKind::LinkRepeated.id()));
}

#[test]
fn dllimport_follows_the_symbol() {
    let source = "\
@link(\"gdi32\")
extern \"GdiFlush\" def flush_a :: unit -> i32
extern \"GdiFlush\" def flush_b :: unit -> bool
extern \"PlainHost\" def plain :: unit -> i32

export def run_all :: i32 -> i32 = \\n ->
    let a = flush_a ()
    let b = if flush_b () then 1i32 else 0i32
    n + a + b + plain ()
";
    let module = analyze(source).unwrap();

    for platform in [
        Platform::new(Some(Triple::X86_64WindowsMsvc)),
        Platform::new(Some(Triple::Aarch64WindowsMsvc)),
        Platform::new(Some(Triple::X86_64WindowsGnu)),
    ] {
        let _guard = PlatformScope::enter(platform);
        let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
        assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
        let gdi_decls: Vec<&str> = ir
            .lines()
            .filter(|line| line.starts_with("declare ") && line.contains("@GdiFlush("))
            .collect();
        assert_eq!(gdi_decls, vec!["declare dllimport i32 @GdiFlush()"], "{ir}");
        assert!(
            ir.lines().any(|line| line == "declare i32 @PlainHost()"),
            "{ir}"
        );
    }

    {
        let _guard = PlatformScope::enter(Platform::new(Some(Triple::X86_64LinuxGnu)));
        let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
        assert!(
            ir.lines().any(|line| line == "declare i32 @GdiFlush()"),
            "{ir}"
        );
        assert!(!ir.contains("dllimport"), "{ir}");
    }
}

#[test]
fn wasm_rejects_reached_link_externs() {
    let unreached = "\
@link(\"gdi32\")
extern \"GdiFlush\" def gdi_flush :: unit -> bool

export def add_one :: i32 -> i32 = \\x -> x + 1i32
";
    let m_unreached = analyze(unreached).unwrap();
    assert!(llvm::emit_target(&m_unreached, llvm::Entry::Library, true).is_ok());

    let reached = "\
@link(\"gdi32\")
extern \"GdiFlush\" def gdi_flush :: unit -> bool

export def call_flush :: i32 -> i32 = \\x -> if gdi_flush () then x else 0i32
";
    let m_reached = analyze(reached).unwrap();
    let err = llvm::emit_target(&m_reached, llvm::Entry::Library, true).unwrap_err();
    assert_eq!(err.code, "E2000");
    assert_eq!(err.kind, Some(DiagnosticKind::LinkAttributeWasm.id()));
    assert!(err.message.contains("@link(\"gdi32\")"), "{}", err.message);
}

#[test]
fn only_reached_symbols_add_libraries() {
    let source = "\
@link(\"gdi32\")
extern \"GdiFlush\" def gdi_flush :: unit -> bool
@link(\"no_such_library\")
extern \"NeverCalled\" def never_called :: unit -> i32

def main :: unit -> i32 = \\() -> if gdi_flush () then 7i32 else 8i32
";
    let module = analyze(source).unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert_eq!(
        tsuzuri::driver::system_libraries(&module, &ir, &LinkInputs::default()),
        vec!["gdi32".to_owned()]
    );
    // Combining `-l gdi32` with `@link("gdi32")` deduplicates without error.
    let explicit = LinkInputs {
        libraries: vec!["gdi32".into()],
        ..LinkInputs::default()
    };
    explicit.check_shape().unwrap();
    assert!(tsuzuri::driver::system_libraries(&module, &ir, &explicit).is_empty());
}

#[test]
fn link_attribute_keeps_the_build_cache() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root: PathBuf =
        std::env::temp_dir().join(format!("tsuzuri-w17-cache-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let src = root.join("Main.tz");
    fs::write(
        &src,
        "@trusted @link(\"m\")\nextern \"cos\" def c_cos :: f64 -> f64\ndef main :: unit -> i32 = \\() -> if c_cos 0.0 > 0.5 then 0i32 else 1i32\n",
    )
    .unwrap();
    let cache_dir = root.join("cache");
    let log_file = root.join("clang.log");

    // Build a tiny cross-platform fake clang binary using rustc so it runs identically on Unix and Windows.
    let fake_src = root.join("fake_clang.rs");
    let fake_bin = root.join(if cfg!(windows) {
        "fake-clang.exe"
    } else {
        "fake-clang"
    });
    fs::write(
        &fake_src,
        r#"
use std::io::Write;
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("clang version 22.0.0-fake");
        return;
    }
    if let Ok(log) = std::env::var("FAKE_CLANG_LOG") {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log).unwrap();
        writeln!(f, "clang {}", args.join(" ")).unwrap();
    }
    if let Some(pos) = args.iter().position(|a| a == "-o") {
        if let Some(out) = args.get(pos + 1) {
            std::fs::write(out, b"fake-binary").unwrap();
        }
    }
}
"#,
    )
    .unwrap();
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let compiled = Command::new(rustc)
        .arg(&fake_src)
        .arg("-o")
        .arg(&fake_bin)
        .output()
        .expect("compile fake clang with rustc");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let out_exe = root.join(if cfg!(windows) { "app.exe" } else { "app" });
    let run_build = || {
        let out = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args([
                "build",
                src.to_str().unwrap(),
                "-o",
                out_exe.to_str().unwrap(),
            ])
            .env("TSUZURI_CLANG", &fake_bin)
            .env("TSUZURI_CACHE_DIR", &cache_dir)
            .env("FAKE_CLANG_LOG", &log_file)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        fs::read_to_string(&log_file)
            .unwrap_or_default()
            .lines()
            .count()
    };

    let first_calls = run_build();
    assert!(first_calls >= 1);
    let log_text = fs::read_to_string(&log_file).unwrap();
    assert!(log_text.contains("-lm"), "expected -lm in: {log_text}");
    // Second build must hit the build cache (0 additional clang invocations).
    let second_calls = run_build();
    assert_eq!(second_calls, first_calls, "expected cache hit:\n{log_text}");

    let _ = fs::remove_dir_all(root);
}

#[test]
fn framework_link_attribute_parses_and_checks_names() {
    let ok = "\
extern type copy CFString

@trusted @link(framework = \"AppKit\")
extern \"NSApplicationLoad\" def app_load :: unit -> unit

@trusted @link(framework = \"Foundation\")
extern \"NSDefaultRunLoopMode\" view def run_loop_mode :: unit -> CFString

def main :: unit -> i32 = \\() -> 0i32
";
    let module = analyze(ok).expect("valid @link(framework = ...) declarations must check");
    assert_eq!(
        module
            .link_frameworks
            .get("NSApplicationLoad")
            .map(|s| s.iter().map(String::as_str).collect::<Vec<_>>()),
        Some(vec!["AppKit"])
    );
    assert_eq!(
        module
            .link_frameworks
            .get("NSDefaultRunLoopMode")
            .map(|s| s.iter().map(String::as_str).collect::<Vec<_>>()),
        Some(vec!["Foundation"])
    );
    let formatted = formatter::format_source("Main.tz", ok, SourceKind::Code)
        .expect("format ok")
        .formatted;
    assert_eq!(formatted, ok);

    for bad_syntax in [
        "@link(framework)\nextern \"f\" def f :: unit -> i32\n0\n",
        "@link(framework = AppKit)\nextern \"f\" def f :: unit -> i32\n0\n",
        "@link(frameworks = \"AppKit\")\nextern \"f\" def f :: unit -> i32\n0\n",
    ] {
        let err = check_err(bad_syntax);
        assert_eq!(err.code, "E0002", "{bad_syntax}: {err:?}");
        assert_eq!(
            err.kind,
            Some(DiagnosticKind::LinkAttributeSyntax.id()),
            "{bad_syntax}: {err:?}"
        );
    }

    for bad_name in ["\"AppKit.framework\"", "\"../AppKit\"", "\"\""] {
        let src = format!("@link(framework = {bad_name})\nextern \"f\" def f :: unit -> i32\n0\n");
        let err = check_err(&src);
        assert_eq!(err.code, "E1008", "{src}: {err:?}");
        assert_eq!(
            err.kind,
            Some(DiagnosticKind::LinkInvalidName.id()),
            "{src}: {err:?}"
        );
    }
}

#[test]
fn only_reached_symbols_add_frameworks_and_macos_only() {
    let source = "\
extern type copy CFString

@trusted @link(framework = \"AppKit\")
extern \"NSApplicationLoad\" def app_load :: unit -> unit

@trusted @link(framework = \"Metal\")
extern \"MTLCreateSystemDefaultDevice\" def mtl_dev :: unit -> i64

@trusted @link(framework = \"Foundation\")
extern \"NSDefaultRunLoopMode\" view def run_loop_mode :: unit -> CFString

@trusted
extern \"CFStringGetLength\" def cf_len :: CFString -> i64

def main :: unit -> i32 = \\() ->
    app_load ()
    cf_len (run_loop_mode ()) as i32
";
    let module = analyze(source).unwrap();
    {
        let _guard = PlatformScope::enter(Platform::new(Some(Triple::Aarch64AppleDarwin)));
        let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
        assert_eq!(
            tsuzuri::driver::system_frameworks(&module, &ir, &LinkInputs::default()),
            vec!["AppKit".to_owned(), "Foundation".to_owned()]
        );
        let explicit = LinkInputs {
            frameworks: vec!["AppKit".into()],
            ..LinkInputs::default()
        };
        assert_eq!(
            tsuzuri::driver::system_frameworks(&module, &ir, &explicit),
            vec!["Foundation".to_owned()]
        );
    }

    // Wasm rejects reached `@link(framework = ...)`, while unreached succeeds.
    let unreached = "\
@trusted @link(framework = \"AppKit\")
extern \"NSApplicationLoad\" def app_load :: unit -> unit
export def ok :: i32 -> i32 = \\x -> x + 1i32
";
    let m_unreached = analyze(unreached).unwrap();
    assert!(llvm::emit_target(&m_unreached, llvm::Entry::Library, true).is_ok());

    let reached_wasm = "\
@trusted @link(framework = \"AppKit\")
extern \"NSApplicationLoad\" def app_load :: unit -> unit
export def bad :: i32 -> i32 = \\x -> { app_load (); x }
";
    let m_reached = analyze(reached_wasm).unwrap();
    let wasm_err = llvm::emit_target(&m_reached, llvm::Entry::Library, true).unwrap_err();
    assert_eq!(wasm_err.code, "E2000");
    assert_eq!(wasm_err.kind, Some(DiagnosticKind::LinkAttributeWasm.id()));

    // Non-Mach-O native build rejects reached `@link(framework = ...)` with `link_framework_target`.
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root: PathBuf = std::env::temp_dir().join(format!(
        "tsuzuri-m20-fwtarget-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&root).unwrap();
    let src_file = root.join("Main.tz");
    fs::write(
        &src_file,
        "@trusted @link(framework = \"AppKit\")\nextern \"NSApplicationLoad\" def app_load :: unit -> unit\ndef main :: unit -> i32 = \\() -> { app_load (); 0i32 }\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args([
            "build",
            "--json",
            "--target",
            "x86_64-unknown-linux-gnu",
            src_file.to_str().unwrap(),
            "-o",
            root.join("app").to_str().unwrap(),
        ])
        .env("TSUZURI_CACHE_DIR", "")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("\"kind\":\"link_framework_target\""),
        "{stderr}"
    );
    let _ = fs::remove_dir_all(root);
}

/// M24: classes for the `@link` tests. `NSView` has a runtime name of its own; `MTLThing` may be
/// missing at run time; `NSObject` is libobjc's.
const LINKED_CLASSES: &str = "\
@trusted @link(\"objc\")
extern class NSObject : ObjC.Object

@trusted @link(framework = \"AppKit\")
extern class NSWindow : NSObject {
    class alloc :: unit -> Self
}

@trusted @link(framework = \"AppKit\")
extern \"NSView\" class View : NSObject

@trusted @weak @link(framework = \"Metal\")
extern class MTLThing : NSObject

@trusted
extern \"make\" def make :: unit -> NSObject
";

fn set(names: Option<&std::collections::BTreeSet<String>>) -> Vec<&str> {
    names.map_or_else(Vec::new, |names| names.iter().map(String::as_str).collect())
}

#[test]
fn extern_class_link_attribute_names_the_class_object() {
    let source = format!("{LINKED_CLASSES}\ndef main :: unit -> i32 = \\() -> 0i32\n");
    let module = analyze(&source).expect("@link before an extern class must check");
    assert_eq!(
        set(module.link_libraries.get("OBJC_CLASS_$_NSObject")),
        ["objc"]
    );
    assert_eq!(
        set(module.link_frameworks.get("OBJC_CLASS_$_NSWindow")),
        ["AppKit"]
    );
    assert_eq!(
        set(module.link_frameworks.get("OBJC_CLASS_$_NSView")),
        ["AppKit"]
    );
    assert_eq!(
        set(module.link_frameworks.get("OBJC_CLASS_$_MTLThing")),
        ["Metal"]
    );
    assert!(!module.link_frameworks.contains_key("OBJC_CLASS_$_View"));
    let formatted = formatter::format_source("Main.tz", &source, SourceKind::Code)
        .expect("format ok")
        .formatted;
    assert_eq!(formatted, source);

    // `@link` names nothing for the linker before these declarations (`E0002`).
    for misplaced in [
        "@trusted\nextern class NSObject : ObjC.Object\n@link(framework = \"AppKit\")\nextern class export TzView : NSObject\n0\n",
        "@trusted\nextern class NSObject : ObjC.Object\n@link(framework = \"AppKit\")\nextern category TzExtras : NSObject {\n    ping :: unit -> unit\n}\n0\n",
        "@link(framework = \"AppKit\")\nextern protocol TzDelegate {\n    ping :: unit -> unit\n}\n0\n",
    ] {
        let err = check_err(misplaced);
        assert_eq!(err.code, "E0002", "{misplaced}: {err:?}");
        assert_eq!(
            err.kind,
            Some(DiagnosticKind::MisplacedLinkAttribute.id()),
            "{misplaced}: {err:?}"
        );
    }
    for (bad, kind) in [
        (
            "@link(framework = \"AppKit.framework\")\nextern class NSWindow : ObjC.Object\n0\n",
            DiagnosticKind::LinkInvalidName,
        ),
        (
            "@link(\"libobjc\")\nextern class NSObject : ObjC.Object\n0\n",
            DiagnosticKind::LinkInvalidName,
        ),
        (
            "@link(\"objc\")\n@link(framework = \"Foundation\")\nextern class NSObject : ObjC.Object\n0\n",
            DiagnosticKind::LinkRepeated,
        ),
    ] {
        let err = check_err(bad);
        assert_eq!(err.code, "E1008", "{bad}: {err:?}");
        assert_eq!(err.kind, Some(kind.id()), "{bad}: {err:?}");
    }
}

#[test]
fn only_reached_classes_add_their_frameworks() {
    // `NSWindow.alloc` reads the class object of NSWindow; the downcast to the weak MTLThing reads
    // its class object too. NSObject and View are only types here.
    let source = format!(
        "{LINKED_CLASSES}
def main :: unit -> i32 = \\() ->
    let window = NSWindow.alloc ()
    let object = make ()
    let thing: Maybe<MTLThing> = ObjC.downcast (ref object)
    match thing with
    | Maybe.Some _ -> 1i32
    | Maybe.None -> 0i32
"
    );
    let module = analyze(&source).unwrap();
    {
        let _guard = PlatformScope::enter(Platform::new(Some(Triple::Aarch64AppleDarwin)));
        let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
        assert!(
            ir.contains("@\"OBJC_CLASS_$_NSWindow\" = external global"),
            "{ir}"
        );
        assert!(
            ir.contains("@\"OBJC_CLASS_$_MTLThing\" = extern_weak global"),
            "{ir}"
        );
        assert_eq!(
            tsuzuri::driver::system_frameworks(&module, &ir, &LinkInputs::default()),
            vec!["AppKit".to_owned(), "Metal".to_owned()]
        );
        // NSObject's class object is not read, so its `@link("objc")` adds nothing.
        assert!(tsuzuri::driver::system_libraries(&module, &ir, &LinkInputs::default()).is_empty());
        let explicit = LinkInputs {
            frameworks: vec!["AppKit".into()],
            ..LinkInputs::default()
        };
        assert_eq!(
            tsuzuri::driver::system_frameworks(&module, &ir, &explicit),
            vec!["Metal".to_owned()]
        );
    }
    // Declarations alone link nothing and change no output of a target without Objective-C.
    let unreached =
        format!("{LINKED_CLASSES}\nexport def add_one :: i32 -> i32 = \\x -> x + 1i32\n");
    let plain = "export def add_one :: i32 -> i32 = \\x -> x + 1i32\n";
    let unreached_module = analyze(&unreached).unwrap();
    assert_eq!(
        llvm::emit_target(&unreached_module, llvm::Entry::Library, true).unwrap(),
        llvm::emit_target(&analyze(plain).unwrap(), llvm::Entry::Library, true).unwrap()
    );
    // A reached class is a use of Objective-C, which WebAssembly and another native target refuse
    // before any link input (M01).
    let wasm_err = llvm::emit_target(&module, llvm::Entry::Console, true).unwrap_err();
    assert_eq!(
        wasm_err.kind,
        Some(DiagnosticKind::AbiNativeOnly.id()),
        "{wasm_err:?}"
    );
    let _guard = PlatformScope::enter(Platform::new(Some(Triple::X86_64LinuxGnu)));
    let linux_err = llvm::emit(&module, llvm::Entry::Console).unwrap_err();
    assert_eq!(
        linux_err.kind,
        Some(DiagnosticKind::AbiAppleOnly.id()),
        "{linux_err:?}"
    );
}

#[test]
fn audit_reports_the_link_of_an_extern_class() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root: PathBuf =
        std::env::temp_dir().join(format!("tsuzuri-m24-audit-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("Tsuzuri.toml"),
        "[package]\nname = \"m24audit\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        root.join("Main.tz"),
        format!("{LINKED_CLASSES}\ndef main :: unit -> i32 = \\() -> 0i32\n"),
    )
    .unwrap();
    let text = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["audit", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        text.status.success(),
        "{}",
        String::from_utf8_lossy(&text.stderr)
    );
    let text = String::from_utf8_lossy(&text.stdout);
    for row in [
        "    NSObject -> \"OBJC_CLASS_$_NSObject\"  Main.tz:2:14  trusted  link objc\n",
        "    NSWindow -> \"OBJC_CLASS_$_NSWindow\"  Main.tz:5:14  trusted  link framework AppKit\n",
        "    View -> \"OBJC_CLASS_$_NSView\"  Main.tz:10:23  trusted  link framework AppKit\n",
        "    MTLThing -> \"OBJC_CLASS_$_MTLThing\"  Main.tz:13:14  trusted  link framework Metal  weak\n",
        "    make -> \"make\"  Main.tz:16:19  trusted\n",
    ] {
        assert!(text.contains(row), "{row}{text}");
    }
    let json = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["audit", root.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(json.status.success());
    let json = String::from_utf8_lossy(&json.stdout);
    for row in [
        "\"name\":\"NSObject\",\"symbol\":\"OBJC_CLASS_$_NSObject\",\"path\":\"Main.tz\",\"line\":2,\"column\":14,\"trusted\":true,\"properties\":[],\"used\":0,\"link\":\"objc\"}",
        "\"name\":\"NSWindow\",\"symbol\":\"OBJC_CLASS_$_NSWindow\",\"path\":\"Main.tz\",\"line\":5,\"column\":14,\"trusted\":true,\"properties\":[],\"used\":0,\"framework\":\"AppKit\"}",
        "\"name\":\"MTLThing\",\"symbol\":\"OBJC_CLASS_$_MTLThing\",\"path\":\"Main.tz\",\"line\":13,\"column\":14,\"trusted\":true,\"properties\":[],\"used\":0,\"framework\":\"Metal\",\"weak\":true}",
    ] {
        assert!(json.contains(row), "{row}\n{json}");
    }
    let _ = fs::remove_dir_all(root);
}
