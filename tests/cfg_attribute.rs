//! E32: the `@cfg(...)` attribute of top-level declarations. Every branch is parsed, formatted and
//! audited; the analysis of a target leaves out the declarations whose predicate does not hold for
//! it, with their attributes, before names are resolved. The expectations name their targets, so
//! they do not depend on the machine that runs the tests.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use tsuzuri::SourceInput;
use tsuzuri::check::{CheckedModule, ModuleOrigin};
use tsuzuri::diagnostic::DiagnosticSet;
use tsuzuri::syntax::{CfgDeclaration, CfgPredicate, Edition, Program};
use tsuzuri::target::{Platform, PlatformScope, Target, TargetProfile, Triple};
use tsuzuri::{formatter, llvm, parser};

const MAC: Triple = Triple::Aarch64AppleDarwin;
const WINDOWS: Triple = Triple::X86_64WindowsMsvc;
const LINUX: Triple = Triple::X86_64LinuxGnu;

fn native(triple: Triple) -> TargetProfile {
    TargetProfile::from_target(Target::Native, Some(triple))
}

fn wasm32() -> TargetProfile {
    TargetProfile::from_target(Target::Wasm32, None)
}

/// The analysis of the modules `sources` (`(path, text)`) and the std modules that they name, for
/// `target`.
fn analyze_modules_for(
    target: TargetProfile,
    sources: &[(&str, &str)],
) -> Result<CheckedModule, DiagnosticSet> {
    let std = tsuzuri::stdlib::sources_for(sources.iter().map(|(_, text)| *text));
    let input = |path, text, origin| SourceInput {
        path,
        text,
        origin,
        namespace: "",
        edition: Edition::LATEST,
        package: None,
        scope: None,
        orphan_as_dependency: false,
        target,
    };
    let inputs: Vec<_> = sources
        .iter()
        .map(|(path, text)| input(path, text, ModuleOrigin::User))
        .chain(
            std.iter()
                .map(|(path, text)| input(path, text, ModuleOrigin::Std)),
        )
        .collect();
    tsuzuri::analyze_inputs_all(&inputs)
}

fn analyze_for(target: TargetProfile, source: &str) -> Result<CheckedModule, DiagnosticSet> {
    analyze_modules_for(target, &[("Main.tz", source)])
}

fn accepts(target: TargetProfile, source: &str) -> CheckedModule {
    analyze_for(target, source).unwrap_or_else(|errors| {
        let first = errors.first().unwrap();
        panic!("{target:?}\n{source}\n{}: {}", first.code, first.message)
    })
}

/// The first diagnostic of `source` for `target`, which must be `code` of `kind`.
fn rejects(target: TargetProfile, source: &str, code: &str, kind: &str) -> String {
    let errors = analyze_for(target, source).expect_err(source);
    let first = errors.first().unwrap();
    assert_eq!(
        (first.code, first.kind),
        (code, Some(kind)),
        "{target:?}\n{source}\n{}",
        first.message
    );
    first.message.clone()
}

/// The IR of `module` for `triple`, which is the same twice.
fn emit(module: &CheckedModule, triple: Triple) -> String {
    let _scope = PlatformScope::enter(Platform::new(Some(triple)));
    let ir = llvm::emit(module, llvm::Entry::Library)
        .unwrap_or_else(|error| panic!("{triple:?}: {}: {}", error.code, error.message));
    assert_eq!(ir, llvm::emit(module, llvm::Entry::Library).unwrap());
    ir
}

fn parse(source: &str) -> Program {
    parser::parse_with_source(source, 0, Edition::LATEST)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message))
}

/// The predicate of the only `@cfg` of `source`'s only conditioned declaration.
fn predicate(source: &str) -> CfgPredicate {
    let program = parse(source);
    let [attribute] = program.cfg_attributes.as_slice() else {
        panic!("{source}: {:?}", program.cfg_attributes);
    };
    let [predicate] = attribute.predicates.as_slice() else {
        panic!("{source}: {attribute:?}");
    };
    predicate.clone()
}

/// The profiles of the targets, by the name of their cache key.
fn profiles() -> Vec<(&'static str, TargetProfile)> {
    vec![
        ("macos-aarch64", native(MAC)),
        ("linux-aarch64", native(Triple::Aarch64LinuxGnu)),
        ("linux-x86_64", native(LINUX)),
        ("windows-aarch64", native(Triple::Aarch64WindowsMsvc)),
        ("windows-x86_64", native(WINDOWS)),
        ("wasm32", wasm32()),
        ("wasm64", TargetProfile::from_target(Target::Wasm64, None)),
    ]
}

#[test]
fn predicates_hold_for_the_targets_that_they_name() {
    const ALL: &[&str] = &[
        "macos-aarch64",
        "linux-aarch64",
        "linux-x86_64",
        "windows-aarch64",
        "windows-x86_64",
        "wasm32",
        "wasm64",
    ];
    // Written from the table of the targets: WebAssembly has no operating system.
    let cases: &[(&str, &[&str])] = &[
        ("os = \"macos\"", &["macos-aarch64"]),
        ("os = \"linux\"", &["linux-aarch64", "linux-x86_64"]),
        ("os = \"windows\"", &["windows-aarch64", "windows-x86_64"]),
        (
            "arch = \"aarch64\"",
            &["macos-aarch64", "linux-aarch64", "windows-aarch64"],
        ),
        ("arch = \"x86_64\"", &["linux-x86_64", "windows-x86_64"]),
        ("arch = \"wasm32\"", &["wasm32"]),
        ("arch = \"wasm64\"", &["wasm64"]),
        (
            "family = \"unix\"",
            &["macos-aarch64", "linux-aarch64", "linux-x86_64"],
        ),
        (
            "family = \"windows\"",
            &["windows-aarch64", "windows-x86_64"],
        ),
        ("family = \"wasm\"", &["wasm32", "wasm64"]),
        ("all()", ALL),
        ("any()", &[]),
        (
            "not(os = \"windows\")",
            &[
                "macos-aarch64",
                "linux-aarch64",
                "linux-x86_64",
                "wasm32",
                "wasm64",
            ],
        ),
        (
            "all(family = \"unix\", arch = \"aarch64\")",
            &["macos-aarch64", "linux-aarch64"],
        ),
        (
            "any(os = \"macos\", arch = \"wasm32\")",
            &["macos-aarch64", "wasm32"],
        ),
        (
            "not(any(os = \"macos\", os = \"windows\", os = \"linux\"))",
            &["wasm32", "wasm64"],
        ),
        (
            "all(not(family = \"wasm\"), any(arch = \"x86_64\", os = \"macos\",),)",
            &["macos-aarch64", "linux-x86_64", "windows-x86_64"],
        ),
        (
            "not(not(family = \"windows\"),)",
            &["windows-aarch64", "windows-x86_64"],
        ),
    ];
    for (condition, expected) in cases {
        let predicate = predicate(&format!("@cfg({condition})\ndef f :: i64 = 1\n"));
        let holds: Vec<_> = profiles()
            .into_iter()
            .filter(|(_, profile)| predicate.eval(*profile))
            .map(|(name, _)| name)
            .collect();
        assert_eq!(holds, *expected, "{condition}");
    }
    // Several `@cfg` of one declaration: every one must hold.
    for (name, profile) in profiles() {
        let mut program = parse(
            "@cfg(family = \"unix\")\n@trusted\n@cfg(arch = \"x86_64\")\nextern \"getpid\" def pid :: unit -> i32\n",
        );
        program.filter_cfg(profile);
        assert_eq!(
            program.externs.len(),
            usize::from(name == "linux-x86_64"),
            "{name}"
        );
    }
}

#[test]
fn every_kind_of_top_level_declaration_takes_cfg() {
    let source = "\
@cfg(os = \"macos\")
using Gfx::Cocoa
@cfg(os = \"windows\")
using Gfx::Win32

@cfg(os = \"macos\")
const Limit: i64 = 1
@cfg(os = \"macos\")
const def twice :: i64 -> i64 = \\x -> x * 2
@cfg(os = \"macos\")
def plain :: i64 = 1
@cfg(os = \"macos\")
pure def clean :: i64 -> i64 = \\x -> x
@cfg(os = \"macos\")
export def exported :: i64 -> i64 = \\x -> x
@cpu [\"avx2\"]
@cfg(arch = \"x86_64\")
def vectorized :: i64 -> i64 = \\x -> x
@cfg(os = \"macos\")
def rec even :: i64 -> bool = \\n -> if n == 0 then true else odd (n - 1)
and odd :: i64 -> bool = \\n -> if n == 0 then false else even (n - 1)
@cfg(os = \"macos\")
@literal def Answer :: i64 = 42
@cfg(os = \"macos\")
type Alias = i64
@cfg(os = \"macos\")
record Point { x: i64 }
@cfg(os = \"macos\")
union Shape = Dot | Circle of i64
@cfg(os = \"macos\")
instance Eq<Shape> {
    fn eq left right = true
}
@cfg(os = \"macos\")
extern \"getpid\" def pid :: unit -> i32
@cfg(os = \"macos\")
extern view def read_point :: ExternAddr -> Point
@cfg(os = \"macos\")
extern \"_dispatch_main_q\" address def main_queue :: unit -> ExternAddr
@cfg(os = \"macos\")
extern type Handle
@cfg(os = \"windows\")
extern interface IFoo : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {}
@cfg(os = \"macos\")
@link(framework = \"AppKit\")
extern class NSApplication : ObjC.Object
@cfg(os = \"macos\")
extern category Extras : NSApplication {
    \"extraValue\" extra :: unit -> i64
}
@cfg(os = \"macos\")
extern protocol Delegate : ObjC.Object
@cfg(os = \"macos\")
test \"twice\" = twice 2 == 4
@cfg(os = \"macos\")
bench \"plain\" = \\iterations -> iterations
";
    let program = parse(source);
    let declarations: Vec<_> = program
        .cfg_attributes
        .iter()
        .map(|attribute| attribute.declaration)
        .collect();
    use CfgDeclaration::*;
    // The functions come last: a function under `@cfg` is made at the end of the parse.
    assert_eq!(
        declarations,
        [
            Using(0),
            Using(1),
            Constant(0),
            Constant(1),
            TypeAlias(0),
            Record(0),
            Union(0),
            Instance(0),
            Extern(0),
            Extern(1),
            Extern(2),
            ExternType(0),
            ExternInterface(0),
            ExternClass(0),
            ExternCategory(0),
            ExternProtocol(0),
            Test(0),
            Bench(0),
            Function(0),
            Function(1),
            Function(2),
            Function(3),
            Function(4),
            Function(5),
            Function(6),
        ]
    );
    let names: Vec<_> = program
        .functions
        .iter()
        .map(|function| function.name.text.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "twice",
            "plain",
            "clean",
            "exported",
            "vectorized",
            "even",
            "odd"
        ]
    );
    // A class of a `.tt` file and the operations of a `.tc` builder are top-level declarations.
    let class =
        parse("@cfg(os = \"macos\")\nclass Sized<'a> {\n    def size :: ref 'a -> i64\n}\n");
    assert_eq!(class.cfg_attributes[0].declaration, Class(0));
    let builder = parse(
        "@cfg(os = \"macos\")\ndef Return :: own i64 -> i64 = \\value -> value\n@cfg(os = \"macos\")\ndef Bind :: own i64 -> own (i64 -> i64) -> i64 = \\value next -> next value\n",
    );
    assert_eq!(builder.cfg_attributes.len(), 2);
    // Every declaration of the source is gone for a target that the conditions do not name, and so
    // are the attributes that name them.
    let mut linux = program.clone();
    let removed = linux.filter_cfg(native(Triple::Aarch64LinuxGnu));
    assert!(linux.cfg_attributes.is_empty());
    assert!(
        linux.usings.is_empty()
            && linux.constants.is_empty()
            && linux.functions.is_empty()
            && linux.records.is_empty()
            && linux.unions.is_empty()
            && linux.instances.is_empty()
            && linux.externs.is_empty()
            && linux.extern_types.is_empty()
            && linux.extern_interfaces.is_empty()
            && linux.extern_classes.is_empty()
            && linux.extern_categories.is_empty()
            && linux.extern_protocols.is_empty()
            && linux.tests.is_empty()
            && linux.benches.is_empty()
            && linux.links.is_empty()
            && linux.cpu_attributes.is_empty(),
        "{linux:?}"
    );
    assert_eq!((removed.externs.len(), removed.links.len()), (3, 1));
    // For macOS everything but the Windows `using`, the Windows interface and the x86-64 function
    // stays, without its `@cfg`.
    let mut mac = program.clone();
    mac.filter_cfg(native(MAC));
    assert!(mac.cfg_attributes.is_empty());
    assert_eq!(mac.usings.len(), 1);
    assert_eq!(mac.usings[0].path.text, "Gfx::Cocoa");
    assert!(mac.extern_interfaces.is_empty());
    assert!(mac.cpu_attributes.is_empty());
    assert_eq!(mac.functions.len(), 6);
    assert_eq!(mac.links.len(), 1);
    // A program without `@cfg` does not change.
    let plain = "def f :: i64 = 1\nrecord R { x: i64 }\n";
    let mut program = parse(plain);
    let before = format!("{program:?}");
    let removed = program.filter_cfg(native(WINDOWS));
    assert_eq!(format!("{program:?}"), before);
    assert!(removed.functions.is_empty() && removed.records.is_empty());
}

#[test]
fn same_names_under_exclusive_conditions_check_and_emit_for_each_target() {
    let backend = |namespace: &str, code: i64| {
        format!("namespace Gfx::{namespace}\n\ndef code :: unit -> i64 = \\() -> {code}\n")
    };
    let (cocoa, win32, gtk) = (backend("Cocoa", 1), backend("Win32", 2), backend("Gtk", 3));
    let main = "\
@cfg(os = \"macos\")
using Gfx::Cocoa
@cfg(os = \"windows\")
using Gfx::Win32
@cfg(os = \"linux\")
using Gfx::Gtk

@cfg(os = \"macos\")
record Handle { mac: i64 }
@cfg(os = \"windows\")
record Handle { win: i32 }
@cfg(os = \"linux\")
record Handle { linux: i16 }

@cfg(os = \"macos\")
type Native = i64
@cfg(not(os = \"macos\"))
type Native = i32

@cfg(os = \"macos\")
extern \"getpid\" def process_id :: unit -> i32
@cfg(os = \"windows\")
extern \"GetCurrentProcessId\" def process_id :: unit -> i32u
@cfg(os = \"linux\")
extern \"syscall_getpid\" def process_id :: unit -> i32

@cfg(os = \"macos\")
def make :: unit -> Handle = \\() -> Handle { mac: Backend.code () }
@cfg(os = \"windows\")
def make :: unit -> Handle = \\() -> Handle { win: Backend.code () as i32 }
@cfg(os = \"linux\")
def make :: unit -> Handle = \\() -> Handle { linux: Backend.code () as i16 }

export def answer :: i64 -> i64 = \\x ->
    let handle = make ()
    let native: Native = 7
    (process_id ()) as i64 * 0 + (native as i64) + x
";
    let sources = [
        ("Main.tz", main),
        ("Cocoa/Backend.tz", cocoa.as_str()),
        ("Win32/Backend.tz", win32.as_str()),
        ("Gtk/Backend.tz", gtk.as_str()),
    ];
    for (triple, symbol, field) in [
        (MAC, "@getpid", "mac"),
        (WINDOWS, "@GetCurrentProcessId", "win"),
        (LINUX, "@syscall_getpid", "linux"),
    ] {
        let module = analyze_modules_for(native(triple), &sources)
            .unwrap_or_else(|errors| panic!("{triple:?}: {:?}", errors.first()));
        let handles: Vec<_> = module
            .records
            .iter()
            .filter(|record| record.name == "Main.Handle")
            .map(|record| record.fields[0].0.as_str())
            .collect();
        assert_eq!(handles, [field], "{triple:?}");
        let ir = emit(&module, triple);
        for other in ["@getpid", "@GetCurrentProcessId", "@syscall_getpid"] {
            assert_eq!(ir.contains(other), other == symbol, "{triple:?} {other}");
        }
    }
    // WebAssembly is none of the three operating systems.
    let errors = analyze_modules_for(wasm32(), &sources).expect_err("no make for wasm32");
    assert_eq!(errors.first().unwrap().code, "E1002");
}

#[test]
fn the_link_of_a_declaration_left_out_goes_with_it() {
    let source = "\
@cfg(os = \"macos\")
@link(framework = \"AppKit\")
@trusted
extern \"NSBeep\" def beep :: unit -> unit
@cfg(not(os = \"macos\"))
def beep :: unit -> unit = \\() -> ()

export def ring :: i64 -> i64 = \\x -> {
    beep ();
    x
}
";
    let mac = accepts(native(MAC), source);
    assert_eq!(
        format!("{:?}", mac.link_frameworks),
        "{\"NSBeep\": {\"AppKit\"}}"
    );
    assert!(emit(&mac, MAC).contains("@NSBeep"));
    for (name, target) in [
        ("windows", native(WINDOWS)),
        ("linux", native(LINUX)),
        ("wasm32", wasm32()),
    ] {
        let module = accepts(target, source);
        assert!(module.link_frameworks.is_empty(), "{name}");
        assert!(module.link_libraries.is_empty(), "{name}");
    }
    let windows = accepts(native(WINDOWS), source);
    assert!(!emit(&windows, WINDOWS).contains("NSBeep"));
    // The Objective-C class of macOS and the COM interface of Windows in one file: each target
    // emits its own.
    let both = "\
@cfg(os = \"macos\")
@link(framework = \"AppKit\")
@trusted
extern class NSApplication : ObjC.Object {
    class \"sharedApplication\" shared :: unit -> NSApplication
}
@cfg(os = \"windows\")
@trusted
extern interface IFoo : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {
    count :: unit -> i32
}
@cfg(os = \"macos\")
export def touch :: i64 -> i64 = \\x -> {
    let app = NSApplication.shared ();
    x
}
@cfg(os = \"windows\")
export def touch :: i64 -> i64 = \\x -> x
";
    let mac = accepts(native(MAC), both);
    assert!(emit(&mac, MAC).contains("sharedApplication"));
    let windows = accepts(native(WINDOWS), both);
    let ir = emit(&windows, WINDOWS);
    assert!(!ir.contains("sharedApplication") && !ir.contains("AppKit"));
}

#[test]
fn keys_and_values_are_checked_in_every_branch() {
    // macOS is no target of these conditions, and each is rejected all the same.
    for (condition, kind, fragment) in [
        (
            "os = \"win32\"",
            "unknown_cfg_target_value",
            "unknown os 'win32'",
        ),
        (
            "os = \"darwin\"",
            "unknown_cfg_target_value",
            "unknown os 'darwin'",
        ),
        (
            "all(os = \"linux\", arch = \"arm64\")",
            "unknown_cfg_target_value",
            "unknown arch 'arm64'",
        ),
        (
            "family = \"posix\"",
            "unknown_cfg_target_value",
            "unknown family 'posix'",
        ),
        (
            "os = $\"win{1}\"",
            "unknown_cfg_target_value",
            "as a string literal",
        ),
        (
            "os = \"windows\"B",
            "unknown_cfg_target_value",
            "as a string literal",
        ),
        (
            "target_os = \"windows\"",
            "cfg_attribute_syntax",
            "unknown '@cfg' key 'target_os'",
        ),
        ("os == \"windows\"", "cfg_attribute_syntax", "expected '='"),
        ("os = windows", "cfg_attribute_syntax", "expected a string"),
        (
            "not()",
            "cfg_attribute_syntax",
            "'not' takes exactly one condition",
        ),
        (
            "not(os = \"linux\", os = \"windows\")",
            "cfg_attribute_syntax",
            "'not' takes exactly one condition",
        ),
        ("any", "cfg_attribute_syntax", "expected '('"),
        (
            "all(os = \"linux\" os = \"windows\")",
            "cfg_attribute_syntax",
            "expected ',' or ')'",
        ),
        ("1", "cfg_attribute_syntax", "expected a '@cfg' condition"),
    ] {
        let message = rejects(
            native(MAC),
            &format!("@cfg({condition})\ndef f :: i64 = 1\n"),
            "E0002",
            kind,
        );
        assert!(message.contains(fragment), "{condition}: {message}");
    }
    let message = rejects(
        native(MAC),
        "@cfg os = \"macos\"\ndef f :: i64 = 1\n",
        "E0002",
        "cfg_attribute_syntax",
    );
    assert!(message.contains("in parentheses"), "{message}");
    // A `$"..."` without holes is a plain string.
    assert!(predicate("@cfg(os = $\"macos\")\ndef f :: i64 = 1\n").eval(native(MAC)));
}

#[test]
fn the_nesting_and_the_length_of_a_condition_are_limited() {
    // `os = "macos"` is 1 deep and each `not` one deeper: 15 of them make 16, the limit.
    let nested = |depth: usize| {
        format!(
            "@cfg({}os = \"macos\"{})\ndef f :: i64 = 1\n",
            "not(".repeat(depth - 1),
            ")".repeat(depth - 1)
        )
    };
    accepts(native(WINDOWS), &nested(16));
    // An odd number of `not` around `os = "macos"`.
    assert!(!predicate(&nested(16)).eval(native(MAC)));
    assert!(predicate(&nested(16)).eval(native(WINDOWS)));
    let message = rejects(native(WINDOWS), &nested(17), "E1017", "cfg_predicate_limit");
    assert!(message.contains("16"), "{message}");
    // An empty `all()` is a predicate too.
    let empty = format!(
        "@cfg({}all(){})\ndef f :: i64 = 1\n",
        "any(".repeat(16),
        ")".repeat(16)
    );
    rejects(native(WINDOWS), &empty, "E1017", "cfg_predicate_limit");
    let listed = |count: usize| {
        let items = vec!["os = \"linux\""; count].join(", ");
        format!("@cfg(any({items}))\ndef f :: i64 = 1\n")
    };
    accepts(native(LINUX), &listed(64));
    let message = rejects(native(LINUX), &listed(65), "E1017", "cfg_predicate_limit");
    assert!(message.contains("64"), "{message}");
}

#[test]
fn cfg_is_rejected_where_no_top_level_declaration_follows() {
    for (source, place) in [
        (
            "@cfg(os = \"macos\")\nnamespace App\n",
            "a namespace declaration",
        ),
        (
            "def f :: i64 = 1\n@cfg(os = \"macos\")\n",
            "must be followed by the declaration",
        ),
        (
            "record R {\n    @cfg(os = \"macos\")\n    x: i64\n}\n",
            "a record field",
        ),
        (
            "union U =\n    | A\n    | @cfg(os = \"macos\") B\n",
            "a union case",
        ),
        (
            "union U =\n    | A\n    @cfg(os = \"macos\")\n    | B\n",
            "a union case",
        ),
        (
            "def f :: i64 -> i64 = \\x ->\n    @cfg(os = \"macos\")\n    let y = x\n    y\n",
            "a statement or expression",
        ),
        (
            "def f :: i64 -> i64 = \\x -> @cfg(os = \"macos\") x\n",
            "a statement or expression",
        ),
        (
            "@cfg(os = \"macos\")\nlet x = 1\nx\n",
            "a statement or expression",
        ),
        (
            "class Sized<'a> {\n    @cfg(os = \"macos\")\n    def size :: ref 'a -> i64\n}\n",
            "a member of a class",
        ),
        (
            "union U = A | B\ninstance Eq<U> {\n    @cfg(os = \"macos\")\n    fn eq left right = true\n}\n",
            "a method of an instance",
        ),
        (
            "@trusted\nextern class NSWindow : ObjC.Object {\n    @cfg(os = \"macos\")\n    \"title\" title :: unit -> i64\n}\n",
            "a member of an extern class",
        ),
        (
            "@trusted\nextern class NSWindow : ObjC.Object\n@trusted\nextern category Extras : NSWindow {\n    @cfg(os = \"macos\")\n    \"title\" title :: unit -> i64\n}\n",
            "a member of an extern category",
        ),
        (
            "extern protocol Delegate : ObjC.Object {\n    @cfg(os = \"macos\")\n    \"ping\" ping :: unit -> i64\n}\n",
            "a member of an extern protocol",
        ),
        (
            "@trusted\nextern interface IFoo : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {\n    @cfg(os = \"windows\")\n    count :: unit -> i32\n}\n",
            "a method of an extern interface",
        ),
        (
            "@cfg(os = \"macos\")\ndef f :: i64\nfn f = 1\n",
            "without its body",
        ),
        (
            "def f :: i64\n@cfg(os = \"macos\")\nfn f = 1\n",
            "an implementation after 'fn'",
        ),
        (
            "def f :: i64 -> i64\n@cfg(os = \"macos\")\nlet f = \\x -> x\n",
            "a 'let' implementation",
        ),
        (
            "@cfg(os = \"macos\")\nfn f() -> i64 { 1 }\n",
            "an implementation after 'fn'",
        ),
        (
            "@cfg(os = \"macos\")\ndef rec even :: i64 -> bool = \\n -> n == 0 || odd (n - 1)\n@cfg(os = \"macos\")\nand odd :: i64 -> bool = \\n -> n != 0 && even (n - 1)\n",
            "an 'and' declaration",
        ),
        (
            "@cfg(os = \"macos\")\ndef rec even :: i64 -> bool = \\n -> n == 0 || odd (n - 1)\nand odd n = n != 0 && even (n - 1)\n",
            "are declared with their bodies",
        ),
    ] {
        let message = rejects(native(MAC), source, "E0002", "misplaced_cfg_attribute");
        assert!(message.contains(place), "{source}\n{message}");
    }
    // A `.tc` builder alias takes no attribute.
    let errors = analyze_modules_for(
        native(MAC),
        &[("Choice.tc", "@cfg(os = \"macos\")\n@alias choice\ndef Return :: own i64 -> i64 = \\value -> value\n")],
    )
    .expect_err("an alias");
    assert_eq!(
        errors.first().unwrap().kind,
        Some("misplaced_cfg_attribute")
    );
    // The doc comment of a declaration comes before its attributes, `@cfg` too.
    rejects(
        native(MAC),
        "@cfg(os = \"macos\")\n/// The answer.\ndef f :: i64 = 1\n",
        "E0002",
        "misplaced_doc_comment",
    );
    accepts(
        native(MAC),
        "/// The answer.\n@cfg(os = \"macos\")\n@inline\ndef f :: i64 = 1\n",
    );
    // Before a `using` only `@cfg` is read; another attribute keeps its own diagnostic.
    rejects(
        native(MAC),
        "@cfg(os = \"macos\")\n@trusted\nusing Std\n",
        "E1037",
        "trusted_wrong_target",
    );
}

#[test]
fn the_words_of_the_conditions_stay_identifiers() {
    let source = "\
record Machine { os: string, arch: string, family: string }
def cfg :: i64 = 1
def all :: i64 -> i64 = \\any -> any
def total :: unit -> i64 = \\() ->
    let cfg = 1
    let os = 2
    let arch = 3
    let family = \"a\"
    let not = 5
    cfg + os + arch + family.length + not + all 6
";
    for target in [native(MAC), native(WINDOWS), wasm32()] {
        accepts(target, source);
    }
}

#[test]
fn fmt_formats_every_branch_and_keeps_it() {
    let source = "\
@cfg( os=\"macos\" )
def tag :: unit -> i64 = \\() -> 1
@cfg(all(family=\"unix\",arch = \"aarch64\",))
@cfg(any( os = \"linux\" ,not(os=\"windows\")))
def  other :: unit -> i64 = \\() ->   2
@cfg(os = \"windows\")
@trusted
extern \"GetCurrentProcessId\"  def pid :: unit -> i32u
@cfg(os = \"macos\")
record  Point { x: i64 }
@cfg(os = \"linux\")
test \"tag\" = tag () == 1
";
    let expected = "\
@cfg(os = \"macos\")
def tag :: unit -> i64 = \\() -> 1
@cfg(all(family = \"unix\", arch = \"aarch64\",))
@cfg(any(os = \"linux\", not(os = \"windows\")))
def other :: unit -> i64 = \\() -> 2
@cfg(os = \"windows\")
@trusted
extern \"GetCurrentProcessId\" def pid :: unit -> i32u
@cfg(os = \"macos\")
record Point { x: i64 }
@cfg(os = \"linux\")
test \"tag\" = tag () == 1
";
    let formatted = formatter::format_source("Main.tz", source, tsuzuri::syntax::SourceKind::Code)
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    assert!(formatted.changed);
    assert_eq!(formatted.formatted, expected);
    let again =
        formatter::format_source("Main.tz", expected, tsuzuri::syntax::SourceKind::Code).unwrap();
    assert!(!again.changed);
    assert_eq!(again.formatted, expected);
    // The formatter checks the trees of every branch before and after.
    assert_eq!(
        formatter::ast_fingerprint(parse(source)),
        formatter::ast_fingerprint(parse(expected))
    );
    assert_ne!(
        formatter::ast_fingerprint(parse(expected)),
        formatter::ast_fingerprint(parse(
            &expected.replace("os = \"macos\")\nrecord", "os = \"linux\")\nrecord")
        ))
    );
}

#[test]
fn an_active_declaration_is_checked_as_one_without_cfg() {
    let checked = |source: &str| {
        for (target, active) in [(native(MAC), true), (native(WINDOWS), false)] {
            let conditional = format!("@cfg(os = \"macos\")\n{source}");
            let result = analyze_for(target, &conditional);
            match (result, analyze_for(target, source)) {
                (Ok(_), Ok(_)) => panic!("{source} checks"),
                (Err(with), Err(without)) if active => {
                    let (with, without) = (with.first().unwrap(), without.first().unwrap());
                    assert_eq!(
                        (with.code, with.kind),
                        (without.code, without.kind),
                        "{source}"
                    );
                }
                (Ok(_), Err(_)) if !active => {}
                (result, _) => panic!(
                    "{target:?}: {source}: {:?}",
                    result.err().map(|set| set.first())
                ),
            }
        }
    };
    // Purity, ownership and an effect attribute.
    checked("pure def f :: i64 -> i64 = \\n -> { Debug.print (ref n); n }\n");
    checked("def f :: own string -> i64 = \\s ->\n    let t = s\n    s.length + t.length\n");
    checked("@no_alloc\ndef f :: unit -> string = \\() -> strdup \"x\"\n");
}

#[test]
fn names_meet_only_among_the_declarations_of_one_target() {
    let source = "\
@cfg(os = \"macos\")
def tag :: unit -> i64 = \\() -> 1
@cfg(family = \"unix\")
def tag :: unit -> i64 = \\() -> 2
";
    // Both hold for macOS, one for Linux, none for Windows.
    rejects(native(MAC), source, "E1001", "duplicate_name");
    accepts(native(LINUX), source);
    accepts(native(WINDOWS), source);
    let unconditional = "def tag :: i64 = 1\n@cfg(os = \"windows\")\ndef tag :: i64 = 2\n";
    rejects(native(WINDOWS), unconditional, "E1001", "duplicate_name");
    accepts(native(MAC), unconditional);
    // An extern and a function of the same name meet in the same way.
    let mixed = "@cfg(os = \"windows\")\nextern \"Sleep\" def pause :: i32u -> unit\ndef pause :: i32u -> unit = \\_ -> ()\n";
    rejects(native(WINDOWS), mixed, "E1001", "duplicate_name");
    accepts(native(LINUX), mixed);
    // Declarations without `@cfg` keep the checks of the parser.
    rejects(
        native(MAC),
        "def tag :: i64 = 1\ndef tag :: i64 = 2\n",
        "E1001",
        "duplicate_function_signature",
    );
    // An active pattern is named as its source writes it, not by the names that the parser makes.
    for (name, declaration) in [
        (
            "(|Even|Odd|)",
            "def (|Even|Odd|) :: i64 -> 'T = \\value -> if value % 2 == 0 then Even else Odd",
        ),
        (
            "(|Even|_|)",
            "def (|Even|_|) :: i64 -> Maybe<unit> = \\value -> if value % 2 == 0 then Maybe.Some () else Maybe.None",
        ),
        (
            "(|Small|)",
            "def (|Small|) :: i64 -> i64 = \\value -> value",
        ),
    ] {
        let twice = format!(
            "@cfg(os = \"macos\")\n{declaration}\n@cfg(family = \"unix\")\n{declaration}\n"
        );
        let message = rejects(native(MAC), &twice, "E1001", "duplicate_name");
        assert_eq!(message, format!("duplicate or reserved name '{name}'"));
        accepts(native(LINUX), &twice);
    }
}

/// D5: the `@cfg` of a `rec` group stays with its members when a declaration of the other kind
/// (an implementation after `fn`, a signature) comes between them.
#[test]
fn a_rec_group_keeps_its_cfg_across_other_declarations() {
    let source = "\
def helper :: i64 -> i64
@cfg(os = \"macos\")
def rec even :: i64 -> bool = \\n -> n == 0 || odd (n - 1)
fn helper x = x
and odd :: i64 -> bool = \\n -> n != 0 && even (n - 1)

export def twice :: i64 -> i64 = \\x -> helper x * 2
";
    for (target, kept) in [(native(MAC), true), (native(WINDOWS), false)] {
        let module = accepts(target, source);
        for name in ["even", "odd"] {
            let found = module
                .functions
                .iter()
                .any(|function| function.name == name);
            assert_eq!(found, kept, "{target:?} {name}");
        }
    }
    // An implementation after `and` belongs to the group across a signature, and is refused.
    let untyped = "\
def odd :: i64 -> bool
@cfg(os = \"macos\")
def rec even :: i64 -> bool = \\n -> n == 0 || odd (n - 1)
def helper :: i64 -> i64
and odd n = n != 0 && even (n - 1)
fn helper x = x
";
    for target in [native(MAC), native(WINDOWS)] {
        let message = rejects(target, untyped, "E0002", "misplaced_cfg_attribute");
        assert!(message.contains("declared with their bodies"), "{message}");
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "cfg-attribute-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn write(&self, relative: &str, text: &str) {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn tsuzuri(&self, arguments: &[&str]) -> (Option<i32>, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(arguments)
            .current_dir(&self.0)
            .env("TSUZURI_CACHE_DIR", self.0.join("cache"))
            .env("TSUZURI_KG", "0")
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const APP: &str = "\
@cfg(os = \"macos\")
def code :: unit -> i64 = \\() -> 1
@cfg(os = \"windows\")
def code :: unit -> i64 = \\() -> 2
@cfg(os = \"linux\")
def code :: unit -> i64 = \\() -> 3
@cfg(family = \"wasm\")
def code :: unit -> i64 = \\() -> 4

@cfg(os = \"windows\")
extern \"GetCurrentProcessId\" def process_id :: unit -> i32u
@cfg(os = \"windows\")
def checked_pid :: unit -> i64 = \\() -> (process_id ()) as i64 * 0
@cfg(not(os = \"windows\"))
def checked_pid :: unit -> i64 = \\() -> 0

export def answer :: i64 = code () * 10 + checked_pid ()

answer()
";

#[test]
fn check_build_and_run_take_the_declarations_of_their_target() {
    let scratch = Scratch::new("commands");
    scratch.write("Main.tz", APP);
    for target in [
        "aarch64-apple-darwin",
        "x86_64-pc-windows-msvc",
        "x86_64-unknown-linux-gnu",
        "wasm32",
    ] {
        for _ in 0..2 {
            let (status, _, stderr) = scratch.tsuzuri(&["check", ".", "--target", target]);
            assert_eq!(status, Some(0), "{target}: {stderr}");
        }
    }
    for (target, own, other) in [
        ("x86_64-pc-windows-msvc", "ret i64 2", "ret i64 1"),
        ("aarch64-apple-darwin", "ret i64 1", "ret i64 2"),
    ] {
        let output = format!("{target}.ll");
        let (status, _, stderr) = scratch.tsuzuri(&[
            "build", ".", "--emit", "llvm", "--target", target, "-o", &output,
        ]);
        assert_eq!(status, Some(0), "{target}: {stderr}");
        let ir = std::fs::read_to_string(scratch.0.join(output)).unwrap();
        assert!(ir.contains(own) && !ir.contains(other), "{target}");
        // The extern of Windows is declared only where its declaration is.
        assert_eq!(
            ir.contains("GetCurrentProcessId"),
            target.contains("windows"),
            "{target}"
        );
    }
    // The code of this machine.
    let code = if cfg!(target_os = "macos") {
        1
    } else if cfg!(windows) {
        2
    } else {
        3
    };
    for optimization in ["-O0", "-O3"] {
        let (status, stdout, stderr) = scratch.tsuzuri(&["run", ".", optimization]);
        assert_eq!(
            (status, stdout),
            (Some(0), format!("{}\n", code * 10)),
            "{stderr}"
        );
    }
}

#[test]
fn test_runs_the_tests_of_its_target() {
    let scratch = Scratch::new("tests");
    scratch.write(
        "Main.tz",
        "\
@cfg(os = \"macos\")
def code :: i64 = 1
@cfg(not(os = \"macos\"))
def code :: i64 = 2

@cfg(os = \"macos\")
test \"macos\" = assert (code() == 1)
@cfg(not(os = \"macos\"))
test \"other\" = assert (code() == 2)
@cfg(not(any(os = \"macos\", os = \"windows\", os = \"linux\")))
test \"no machine of the tests\" = assert false
",
    );
    let (status, stdout, stderr) = scratch.tsuzuri(&["test", "."]);
    assert_eq!(status, Some(0), "{stdout}{stderr}");
    let own = if cfg!(target_os = "macos") {
        "macos"
    } else {
        "other"
    };
    assert!(
        stdout.contains(&format!("Main {own}\n")) && stdout.contains("1 passed; 0 failed"),
        "{stdout}"
    );
}

#[test]
fn audit_reports_the_extern_declarations_that_cfg_leaves_out() {
    let scratch = Scratch::new("audit");
    scratch.write("Main.tz", APP);
    let (status, stdout, stderr) = scratch.tsuzuri(&[
        "audit",
        ".",
        "--target",
        "aarch64-apple-darwin",
        "--json",
        "--deny-warnings",
    ]);
    assert_eq!(status, Some(1), "{stdout}{stderr}");
    let rows: Vec<_> = stdout
        .lines()
        .filter(|line| line.contains("\"type\":\"extern\""))
        .collect();
    assert_eq!(rows.len(), 1, "{stdout}");
    assert!(
        rows[0].contains("\"name\":\"process_id\"") && rows[0].contains("\"inactive\":true"),
        "{stdout}"
    );
    assert!(stderr.contains("\"code\":\"W1010\""), "{stderr}");
    assert!(
        stderr.contains("extern function 'process_id' is left out by '@cfg' on this target and not marked '@trusted'"),
        "{stderr}"
    );
    // For Windows the declaration is in the analysis, which sees its use.
    let (status, stdout, stderr) = scratch.tsuzuri(&[
        "audit",
        ".",
        "--target",
        "x86_64-pc-windows-msvc",
        "--json",
        "--deny-warnings",
    ]);
    assert_eq!(status, Some(1), "{stdout}{stderr}");
    assert!(
        stdout.contains("\"name\":\"process_id\"") && !stdout.contains("\"inactive\":true"),
        "{stdout}"
    );
    assert!(
        stderr.contains("is used but not marked '@trusted'"),
        "{stderr}"
    );
    // With `@trusted` the declaration of another target is reviewed.
    scratch.write(
        "Main.tz",
        &APP.replace(
            "@cfg(os = \"windows\")\nextern",
            "@cfg(os = \"windows\")\n@trusted\nextern",
        ),
    );
    for target in ["aarch64-apple-darwin", "x86_64-pc-windows-msvc"] {
        let (status, stdout, stderr) =
            scratch.tsuzuri(&["audit", ".", "--target", target, "--deny-warnings"]);
        assert_eq!(status, Some(0), "{target}: {stdout}{stderr}");
    }
}

#[test]
fn doc_and_api_diff_read_the_declarations_of_the_target() {
    let scratch = Scratch::new("api");
    scratch.write(
        "Tsuzuri.toml",
        "[package]\nname = \"gfx\"\nversion = \"0.1.0\"\n",
    );
    let open = |name: &str, os: &str| {
        format!("/// Opens a window.\n@cfg(os = \"{os}\")\ndef {name} :: unit -> i64 = \\() -> 1\n")
    };
    scratch.write(
        "Window.tz",
        &[
            open("open_mac", "macos"),
            open("open_win", "windows"),
            open("open_linux", "linux"),
        ]
        .concat(),
    );
    let api = |triple| {
        let project = tsuzuri::driver::Project::load_for_target(
            &scratch.0,
            tsuzuri::driver::AnalysisKind::Docs,
            native(triple),
            tsuzuri::parallel::Parallelism::library(),
        )
        .unwrap_or_else(|error| panic!("{}", error.diagnostic.message));
        tsuzuri::api_diff::api(&project).unwrap()
    };
    let report = tsuzuri::api_diff::compare(&api(MAC), &api(WINDOWS));
    let text = report.render_text();
    assert_eq!((report.breaking(), report.non_breaking()), (1, 1), "{text}");
    assert!(
        text.contains("open_mac") && text.contains("open_win") && !text.contains("open_linux"),
        "{text}"
    );
    let same = tsuzuri::api_diff::compare(&api(LINUX), &api(LINUX));
    assert_eq!((same.breaking(), same.non_breaking()), (0, 0));
    // `tsuzuri doc` documents the declarations of this machine.
    let own = if cfg!(target_os = "macos") {
        "open_mac"
    } else if cfg!(windows) {
        "open_win"
    } else {
        "open_linux"
    };
    let (status, _, stderr) = scratch.tsuzuri(&["doc", ".", "-o", "docs"]);
    assert_eq!(status, Some(0), "{stderr}");
    let mut text = String::new();
    for entry in std::fs::read_dir(scratch.0.join("docs")).unwrap() {
        text += &std::fs::read_to_string(entry.unwrap().path()).unwrap_or_default();
    }
    for name in ["open_mac", "open_win", "open_linux"] {
        assert_eq!(text.contains(name), name == own, "{name}: {text}");
    }
}

/// `tsuzuri test --doc` takes the examples of the declarations of its target only.
#[test]
fn doc_examples_are_those_of_the_target() {
    let scratch = Scratch::new("doctest");
    scratch.write(
        "Tsuzuri.toml",
        "[package]\nname = \"gfx\"\nversion = \"0.1.0\"\n",
    );
    let code = |os: &str| {
        format!(
            "/// ```tsuzuri\n/// let _x = Window.code()\n/// ```\n@cfg(os = \"{os}\")\ndef code :: i64 = 1\n"
        )
    };
    scratch.write(
        "Window.tz",
        &[code("macos"), code("windows"), code("linux")].concat(),
    );
    let (status, stdout, stderr) = scratch.tsuzuri(&["test", "--doc", ".", "--list", "--json"]);
    assert_eq!(status, Some(0), "{stderr}");
    let line = if cfg!(target_os = "macos") {
        1
    } else if cfg!(windows) {
        6
    } else {
        11
    };
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    assert!(stdout.contains(&format!("\"line\":{line},")), "{stdout}");
}

/// D6: the caches are split by target where a source has the word `cfg`, with no letter, digit
/// or `_` just before or after it: `load_cfg` is no such word, and `@/* a comment */cfg(...)` is
/// an `@cfg`.
#[test]
fn only_the_word_cfg_splits_the_caches_by_target() {
    let scratch = Scratch::new("cache-word");
    let target = native(WINDOWS);
    let commented = "@/* a comment */cfg(os = \"windows\")\ndef code :: i64 = 1\ncode()\n";
    for (text, split) in [
        ("def load_cfg :: i64 = 1\nload_cfg()\n", false),
        (commented, true),
    ] {
        scratch.write("Main.tz", text);
        let project = tsuzuri::driver::Project::load_for_target(
            &scratch.0,
            tsuzuri::driver::AnalysisKind::Program,
            target,
            tsuzuri::parallel::Parallelism::library(),
        )
        .unwrap_or_else(|error| panic!("{}", error.diagnostic.message));
        assert_eq!(project.cache_target, split.then_some(target), "{text}");
    }
    assert!(predicate(commented).eval(target));
    assert!(!predicate(commented).eval(native(MAC)));
}

/// The knowledge graph that a build for another target wrote is not fresh for the `kg` commands
/// of this machine, which build it again: one source set holds the declarations of every target.
/// No machine of the tests is `wasm`.
#[test]
fn a_graph_written_for_another_target_is_rebuilt_for_this_machine() {
    let scratch = Scratch::new("kg-target");
    scratch.write(
        "Tsuzuri.toml",
        "[package]\nname = \"kgcase\"\nversion = \"0.1.0\"\n",
    );
    let flip = |condition: &str, a: &str, b: &str| {
        format!(
            "@cfg({condition})\ndef flip :: U -> U = \\value ->\n    match value with\n    | A -> {a}\n    | B -> {b}\n"
        )
    };
    scratch.write(
        "Main.tz",
        &format!(
            "union U = A | B\n\n{}{}\ndef main :: unit -> i32 = \\() ->\n    let _x = flip A\n    0\n",
            flip("family = \"wasm\"", "A", "B"),
            flip("not(family = \"wasm\")", "B", "A")
        ),
    );
    // The node of `flip`: the declaration of wasm is on line 4, that of this machine on line 9.
    let flip_node = || {
        let nodes = std::fs::read_to_string(scratch.0.join("target/tz/kg/nodes.jsonl")).unwrap();
        let node = nodes
            .lines()
            .find(|line| line.contains("\"name\":\"flip\""));
        node.unwrap().to_owned()
    };
    let (status, _, stderr) = scratch.tsuzuri(&[
        "build", ".", "--target", "wasm32", "--emit", "llvm", "--kg", "-o", "out.ll",
    ]);
    assert_eq!(status, Some(0), "{stderr}");
    assert!(flip_node().contains("\"line\":4,"), "{}", flip_node());
    let diagram = ["kg", "diagram", "transitions", "Main.U"];
    let (status, _, stderr) = scratch.tsuzuri(&[&diagram[..], &["--no-refresh"]].concat());
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains("E2009") && stderr.contains("stale"),
        "{stderr}"
    );
    let (status, stdout, stderr) = scratch.tsuzuri(&diagram);
    assert_eq!(status, Some(0), "{stderr}");
    assert!(
        stdout.contains("s1 --> s2 : flip") && stdout.contains("s2 --> s1 : flip"),
        "{stdout}"
    );
    assert!(flip_node().contains("\"line\":9,"), "{}", flip_node());
}

/// Copilot review of PR #339: the class of a category that `@cfg` leaves out is looked up among
/// every extern class of its source, those that the target keeps included, so the audit names
/// the class object by its runtime name.
#[test]
fn audit_names_the_runtime_class_of_a_category_left_out() {
    let scratch = Scratch::new("audit-category");
    scratch.write(
        "Main.tz",
        "\
@trusted
extern \"NSWindow\" class Window : ObjC.Object
@cfg(os = \"macos\")
extern category Extras : Window {
    \"title\" title :: unit -> i64
}

0
",
    );
    let (status, stdout, stderr) = scratch.tsuzuri(&[
        "audit",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--json",
    ]);
    assert_eq!(status, Some(0), "{stdout}{stderr}");
    let row = stdout
        .lines()
        .find(|line| line.contains("\"name\":\"Extras\""))
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(row.contains("OBJC_CLASS_$_NSWindow"), "{row}");
}

/// Copilot review of PR #339: the active pattern that a target keeps is that of its own
/// declaration, so its diagnostics and the cases of the union of a multi-case pattern point into
/// the declaration of the target, not into one that `@cfg` left out.
#[test]
fn an_active_pattern_keeps_the_spans_of_its_own_declaration() {
    let partial = "\
@cfg(os = \"macos\")
def (|Even|_|) :: i64 -> bool = \\value -> value % 2 == 0
@cfg(os = \"windows\")
def (|Even|_|) :: i64 -> i64 = \\value -> value
";
    accepts(native(MAC), partial);
    let errors = analyze_for(native(WINDOWS), partial).expect_err("an i64 recognizer");
    let first = errors.first().unwrap();
    assert_eq!(
        first.kind,
        Some("active_recognizer_result"),
        "{}",
        first.message
    );
    let windows = partial.find("@cfg(os = \"windows\")").unwrap();
    assert!(first.span.start > windows, "{:?}", first.span);
    let multi = "\
@cfg(os = \"macos\")
def (|Small|Large|) :: i64 -> 'T = \\value -> if value < 10 then Small else Large
@cfg(os = \"windows\")
def (|Small|Large|) :: i64 -> 'T = \\value -> if value < 100 then Small else Large
";
    let windows = multi.find("@cfg(os = \"windows\")").unwrap();
    let mut program = parse(multi);
    program.filter_cfg(native(WINDOWS));
    let [pattern] = program.active_patterns.as_slice() else {
        panic!("{:?}", program.active_patterns);
    };
    assert!(
        pattern.cases.iter().all(|case| case.span.start > windows),
        "{pattern:?}"
    );
    let [union] = program.unions.as_slice() else {
        panic!("{:?}", program.unions);
    };
    assert!(
        union
            .cases
            .iter()
            .all(|case| case.name.span.start > windows),
        "{union:?}"
    );
    accepts(native(WINDOWS), multi);
}

/// Copilot review of PR #339 (round 2): the class of a category that `@cfg` leaves out is
/// resolved as the checker resolves it, also when another module declares it and the category
/// names it qualified (`Foundation.Text`, as bindgen writes it): the audit names the class
/// object by the runtime name of that class.
#[test]
fn audit_resolves_the_qualified_class_of_a_category_left_out() {
    let scratch = Scratch::new("audit-category-qualified");
    scratch.write(
        "Foundation.tz",
        "@trusted\nextern \"NSMutableText\" class Text : ObjC.Object\n",
    );
    scratch.write(
        "Main.tz",
        "\
@cfg(os = \"macos\")
extern category Drawing : Foundation.Text {
    \"drawAtX:\" draw_at_x :: f64 -> unit
}

0
",
    );
    let (status, stdout, stderr) = scratch.tsuzuri(&[
        "audit",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--json",
    ]);
    assert_eq!(status, Some(0), "{stdout}{stderr}");
    let row = stdout
        .lines()
        .find(|line| line.contains("\"name\":\"Drawing\""))
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(row.contains("OBJC_CLASS_$_NSMutableText"), "{row}");
}

/// Copilot review of PR #339 (round 3): the class of a category left out by `@cfg` is resolved
/// in the namespace of its module, as the checker resolves written module paths, both by a
/// module name (`Foundation.Text`) and by a namespace path (`Acme::UI::Foundation.Text`).
#[test]
fn audit_resolves_the_class_of_a_category_in_a_namespace() {
    let scratch = Scratch::new("audit-category-namespace");
    scratch.write(
        "Foundation.tz",
        "namespace Acme::UI\n\n@trusted\nextern \"NSMutableText\" class Text : ObjC.Object\n",
    );
    scratch.write(
        "Main.tz",
        "\
namespace Acme::UI

@cfg(os = \"macos\")
extern category Drawing : Foundation.Text {
    \"drawAtX:\" draw_at_x :: f64 -> unit
}
@cfg(os = \"macos\")
extern category Painting : Acme::UI::Foundation.Text {
    \"paintAtX:\" paint_at_x :: f64 -> unit
}

def main :: unit -> i32 = \\() -> 0
",
    );
    let (status, stdout, stderr) = scratch.tsuzuri(&[
        "audit",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--json",
    ]);
    assert_eq!(status, Some(0), "{stdout}{stderr}");
    for category in ["Drawing", "Painting"] {
        let row = stdout
            .lines()
            .find(|line| line.contains(&format!("\"name\":\"{category}\"")))
            .unwrap_or_else(|| panic!("{stdout}"));
        assert!(row.contains("OBJC_CLASS_$_NSMutableText"), "{row}");
    }
}

/// E37 Item 1: `E1001` (`duplicate_name`) carries `first defined here` for overlapping `@cfg`
/// functions (plus a note stating both conditions hold for the target), unions, type aliases, and
/// classes.
#[test]
fn duplicate_declarations_include_first_defined_here_and_cfg_notes() {
    let check_dup = |label: &str, files: &[(&str, &str)], name: &str, expect_cfg_note: bool| {
        let scratch = Scratch::new(&format!("e37-dup-{label}"));
        for (path, text) in files {
            scratch.write(path, text);
        }
        let (status, _, stderr) = scratch.tsuzuri(&[
            "check",
            ".",
            "--target",
            "x86_64-unknown-linux-gnu",
            "--no-kg",
            "--json",
        ]);
        assert_eq!(status, Some(1), "{label}: {stderr}");
        let entries: Vec<serde_json::Value> = stderr
            .lines()
            .filter(|line| line.starts_with('{'))
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let dup = entries
            .iter()
            .find(|entry| {
                entry["code"] == "E1001"
                    && entry["message"]
                        .as_str()
                        .is_some_and(|m| m.contains(&format!("'{name}'")))
            })
            .unwrap_or_else(|| panic!("{label}: no E1001 for {name}: {stderr}"));
        let related = dup["related"].as_array().unwrap();
        assert!(
            related
                .iter()
                .any(|item| item["role"] == "first_defined_here"
                    && item["message"] == "first defined here"),
            "{label}: {dup}"
        );
        if expect_cfg_note {
            assert!(
                related
                    .iter()
                    .any(|item| item["message"].as_str().is_some_and(|m| m.contains(
                        "both @cfg(family = \"unix\") and @cfg(not(family = \"wasm\")) hold for "
                    ))),
                "{label}: {dup}"
            );
        }
    };
    check_dup(
        "fn-cfg",
        &[(
            "Main.tz",
            "@cfg(family = \"unix\")\ndef f :: i64 -> i64 = \\x -> x\n@cfg(not(family = \"wasm\"))\ndef f :: i64 -> i64 = \\x -> x + 1\ndef main :: unit -> i32 = \\() -> 0\n",
        )],
        "f",
        true,
    );
    check_dup(
        "union",
        &[(
            "Main.tz",
            "union U = U1\nunion U = U2\ndef main :: unit -> i32 = \\() -> 0\n",
        )],
        "U",
        false,
    );
    check_dup(
        "alias",
        &[(
            "Main.tz",
            "record T { a: i64 }\ntype T = i64\ndef main :: unit -> i32 = \\() -> 0\n",
        )],
        "T",
        false,
    );
    check_dup(
        "class",
        &[
            (
                "C.tt",
                "class Dup<'a> { def m :: 'a -> i64 }\nclass Dup<'a> { def n :: 'a -> i64 }\n",
            ),
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
        ],
        "Dup",
        false,
    );
}

/// E37 Item 2: referencing a function or type excluded by `@cfg` on the active target reports
/// `E1002`/`E1004` with help naming the condition and target, a `declared_here` span, and no fix.
#[test]
fn missing_name_hints_at_excluded_cfg_declaration() {
    let scratch = Scratch::new("e37-cfg-hint");
    scratch.write(
        "Main.tz",
        "\
@cfg(os = \"windows\")
def only_win :: i64 -> i64 = \\x -> x
@cfg(os = \"windows\")
record WinRect { w: i64 }
def width :: WinRect -> i64 = \\r -> r.w
def main :: unit -> i32 = \\() -> only_win 1 as i32
",
    );
    let (status, _, stderr) = scratch.tsuzuri(&[
        "check",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--no-kg",
        "--json",
    ]);
    assert_eq!(status, Some(1), "{stderr}");
    let entries: Vec<serde_json::Value> = stderr
        .lines()
        .filter(|line| line.starts_with('{'))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let fn_err = entries
        .iter()
        .find(|e| {
            e["code"] == "E1002"
                && e["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("only_win"))
        })
        .unwrap_or_else(|| panic!("{stderr}"));
    assert!(
        fn_err["help"].as_str().is_some_and(|h| {
            h.contains("'only_win' is declared under @cfg(os = \"windows\"), which does not hold for linux-x86_64")
        }),
        "{fn_err}"
    );
    assert!(
        fn_err
            .get("fixes")
            .is_none_or(|f| f.as_array().is_some_and(Vec::is_empty)),
        "{fn_err}"
    );
    assert!(
        fn_err["related"]
            .as_array()
            .is_some_and(|r| r.iter().any(|item| item["role"] == "declared_here")),
        "{fn_err}"
    );
    let ty_err = entries
        .iter()
        .find(|e| {
            e["code"] == "E1004" && e["message"].as_str().is_some_and(|m| m.contains("WinRect"))
        })
        .unwrap_or_else(|| panic!("{stderr}"));
    assert!(
        ty_err["help"].as_str().is_some_and(|h| {
            h.contains("'WinRect' is declared under @cfg(os = \"windows\"), which does not hold for linux-x86_64")
        }),
        "{ty_err}"
    );
    assert!(
        ty_err
            .get("fixes")
            .is_none_or(|f| f.as_array().is_some_and(Vec::is_empty)),
        "{ty_err}"
    );
    assert!(
        ty_err["related"]
            .as_array()
            .is_some_and(|r| r.iter().any(|item| item["role"] == "declared_here")),
        "{ty_err}"
    );
}

/// E37 Item 3: `uses_anonymous_unions` drops to `false` when only excluded `@cfg` declarations
/// contain `(A | B)` or `:? T`, and IR matches the program without those declarations.
#[test]
fn filter_cfg_clears_uses_anonymous_unions_and_matches_ir() {
    let with_cfg = "\
@cfg(os = \"windows\")
def g :: (i64 | string) -> i64 = \\v ->
    match v with
    | :? i64 as n -> n
    | :? string -> 0
def main :: unit -> i32 = \\() -> 0
";
    let without_cfg = "def main :: unit -> i32 = \\() -> 0\n";
    let mut program = tsuzuri::parser::parse_with_source(with_cfg, 0, Edition::LATEST).unwrap();
    assert!(program.uses_anonymous_unions);
    program.filter_cfg(TargetProfile::from_target(
        Target::Native,
        Some(Triple::X86_64LinuxGnu),
    ));
    assert!(!program.uses_anonymous_unions);

    let scratch = Scratch::new("e37-anon-ir");
    scratch.write("a/Main.tz", with_cfg);
    scratch.write("b/Main.tz", without_cfg);
    let emit = |dir: &str| {
        let out = scratch.0.join(format!("{dir}.ll"));
        let (status, _, stderr) = scratch.tsuzuri(&[
            "build",
            dir,
            "--target",
            "x86_64-unknown-linux-gnu",
            "--emit",
            "llvm",
            "-O3",
            "-o",
            out.to_str().unwrap(),
        ]);
        assert_eq!(status, Some(0), "{dir}: {stderr}");
        std::fs::read_to_string(out).unwrap()
    };
    assert_eq!(emit("a"), emit("b"));
}

/// E37 Item 4: `@cfg` functions are spliced into `program.functions` in source order so LLVM IR
/// emits `a` before `b`.
#[test]
fn cfg_functions_emit_in_source_order() {
    let scratch = Scratch::new("e37-cfg-order");
    scratch.write(
        "Main.tz",
        "\
@cfg(os = \"linux\")
export def a :: i64 -> i64 = \\x -> x + 1
export def b :: i64 -> i64 = \\x -> x + 2
def main :: unit -> i32 = \\() -> (a 1 + b 1) as i32
",
    );
    let out = scratch.0.join("order.ll");
    let (status, _, stderr) = scratch.tsuzuri(&[
        "build",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--emit",
        "llvm",
        "-O0",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert_eq!(status, Some(0), "{stderr}");
    let ir = std::fs::read_to_string(out).unwrap();
    let pos_a = ir
        .find("define i64 @tz_a(")
        .unwrap_or_else(|| panic!("{ir}"));
    let pos_b = ir
        .find("define i64 @tz_b(")
        .unwrap_or_else(|| panic!("{ir}"));
    assert!(pos_a < pos_b, "expected a ({pos_a}) before b ({pos_b})");
}

/// E37 Item 5 (D2): non-canonical syntax (`E0004`) inside an excluded `@cfg` declaration is still
/// reported on every target.
#[test]
fn noncanonical_syntax_in_excluded_cfg_is_reported() {
    let scratch = Scratch::new("e37-e0004-cfg");
    scratch.write(
        "Main.tz",
        "\
@cfg(os = \"windows\")
def h :: i64 -> i64 = \\y ->
    let add = x -> x + y
    add 1
def main :: unit -> i32 = \\() -> 0
",
    );
    let (status, _, stderr) = scratch.tsuzuri(&[
        "check",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--no-kg",
    ]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(stderr.contains("error[E0004]"), "{stderr}");
}

/// E37 Item 6 (D4): `audit` resolves an excluded `extern category`'s class using `using` headers
/// evaluated under `TargetProfile::ALL` profiles where `[sources]` selects the file and the
/// category's `@cfg` holds.
#[test]
fn audit_resolves_excluded_category_using_cfg_under_matching_target() {
    // Case A: `[sources]` selects `MacOS/Drawing.tz` on macOS only, with `@cfg(os = "macos") using`.
    let scratch = Scratch::new("e37-audit-cat-sources");
    scratch.write(
        "Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[sources]\ncommon = [\"Kit\"]\nmacos = [\"MacOS\"]\n",
    );
    scratch.write(
        "Kit/Foundation.tz",
        "namespace Acme::UI\n\n@trusted\nextern \"NSMutableText\" class Text : ObjC.Object\n",
    );
    scratch.write(
        "MacOS/Drawing.tz",
        "@cfg(os = \"macos\")\nusing Acme::UI\n\nextern category Drawing : Foundation.Text {\n    \"drawAtX:\" draw_at_x :: f64 -> unit\n}\n",
    );
    scratch.write("Main.tz", "def main :: unit -> i32 = \\() -> 0\n");
    let (status, stdout, stderr) = scratch.tsuzuri(&[
        "audit",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--json",
    ]);
    assert_eq!(status, Some(0), "{stdout}{stderr}");
    let row = stdout
        .lines()
        .find(|line| line.contains("\"name\":\"Drawing\""))
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(row.contains("OBJC_CLASS_$_NSMutableText"), "{row}");

    // Case B: single file without manifest, `@cfg(os = "macos") using` + `@cfg(os = "macos") extern category`.
    let scratch = Scratch::new("e37-audit-cat-cfg");
    scratch.write(
        "Foundation.tz",
        "namespace Acme::UI\n\n@trusted\nextern \"NSMutableText\" class Text : ObjC.Object\n",
    );
    scratch.write(
        "Main.tz",
        "\
@cfg(os = \"macos\")
using Acme::UI

@cfg(os = \"macos\")
extern category Drawing : Foundation.Text {
    \"drawAtX:\" draw_at_x :: f64 -> unit
}

def main :: unit -> i32 = \\() -> 0
",
    );
    let (status, stdout, stderr) = scratch.tsuzuri(&[
        "audit",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--json",
    ]);
    assert_eq!(status, Some(0), "{stdout}{stderr}");
    let row = stdout
        .lines()
        .find(|line| line.contains("\"name\":\"Drawing\""))
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(row.contains("OBJC_CLASS_$_NSMutableText"), "{row}");

    // Case C (cross-lane E37 #6 + GA37): library directory with `[sources]` and no `Main.tz`.
    let scratch = Scratch::new("e37-audit-cat-lib-no-main");
    scratch.write(
        "Tsuzuri.toml",
        "[package]\nname = \"lib\"\nversion = \"0.1.0\"\n\n[sources]\ncommon = [\"Kit\"]\nmacos = [\"MacOS\"]\n",
    );
    scratch.write(
        "Kit/Foundation.tz",
        "namespace Acme::UI\n\n@trusted\nextern \"NSMutableText\" class Text : ObjC.Object\n",
    );
    scratch.write(
        "MacOS/Drawing.tz",
        "@cfg(os = \"macos\")\nusing Acme::UI\n\nextern category Drawing : Foundation.Text {\n    \"drawAtX:\" draw_at_x :: f64 -> unit\n}\n",
    );
    let (status, stdout, stderr) = scratch.tsuzuri(&[
        "audit",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--json",
    ]);
    assert_eq!(status, Some(0), "{stdout}{stderr}");
    let row = stdout
        .lines()
        .find(|line| line.contains("\"name\":\"Drawing\""))
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(row.contains("OBJC_CLASS_$_NSMutableText"), "{row}");
}

/// E37 Item 3: `has_anonymous_unions` scans function/signature constraints, superclass
/// constraints, and instance `extra_args` before clearing `uses_anonymous_unions`.
#[test]
fn filter_cfg_keeps_uses_anonymous_unions_in_constraints_and_instances() {
    let fn_constraint = "\
@cfg(os = \"windows\")
def unused_win :: i64 -> i64 = \\x -> x
def take_iter :: Iterator<'it, (i64 | string)> => own 'it -> i64 = \\it -> 0
def main :: unit -> i32 = \\() -> 0
";
    let mut parsed = tsuzuri::parser::parse_with_source(fn_constraint, 0, Edition::LATEST).unwrap();
    parsed.filter_cfg(native(LINUX));
    assert!(parsed.uses_anonymous_unions);

    let instance_extra = "\
@cfg(os = \"windows\")
def unused_win :: i64 -> i64 = \\x -> x
record Empty { n: i64 }
instance Iterator<Empty, (i64 | string)> {
    fn next s = Maybe.None
}
def main :: unit -> i32 = \\() -> 0
";
    let mut parsed_inst =
        tsuzuri::parser::parse_with_source(instance_extra, 0, Edition::LATEST).unwrap();
    parsed_inst.filter_cfg(native(LINUX));
    assert!(parsed_inst.uses_anonymous_unions);

    let scratch = Scratch::new("e37-anon-constraint");
    scratch.write("Main.tz", fn_constraint);
    let (status, _, stderr) = scratch.tsuzuri(&[
        "check",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--no-kg",
    ]);
    assert_eq!(status, Some(0), "{stderr}");
}

/// E37 Item 4: source order is preserved when mixing plain `def`, `@cfg def`, and direct `fn`.
#[test]
fn cfg_functions_keep_source_order_with_direct_fn() {
    let scratch = Scratch::new("e37-cfg-order-direct-fn");
    scratch.write(
        "Main.tz",
        "\
export def b :: i64 -> i64 = \\x -> x + 2
@cfg(os = \"linux\")
export def a :: i64 -> i64 = \\x -> x + 1
export fn c(x: i64) -> i64 {
    x + 3
}
def main :: unit -> i32 = \\() -> (a 1 + b 1 + c 1) as i32
",
    );
    let out = scratch.0.join("order.ll");
    let (status, _, stderr) = scratch.tsuzuri(&[
        "build",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--emit",
        "llvm",
        "-O0",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert_eq!(status, Some(0), "{stderr}");
    let ir = std::fs::read_to_string(out).unwrap();
    let pos_b = ir
        .find("define i64 @tz_b(")
        .unwrap_or_else(|| panic!("{ir}"));
    let pos_a = ir
        .find("define i64 @tz_a(")
        .unwrap_or_else(|| panic!("{ir}"));
    let pos_c = ir
        .find("define i64 @tz_c(")
        .unwrap_or_else(|| panic!("{ir}"));
    assert!(
        pos_b < pos_a && pos_a < pos_c,
        "expected b ({pos_b}) < a ({pos_a}) < c ({pos_c})"
    );
}

/// E37 Item 2: warm dependency-summary reduced analysis keeps excluded-`@cfg` condition help and
/// `declared_here` metadata.
#[test]
fn reduced_check_preserves_excluded_cfg_hint() {
    let scratch = Scratch::new("e37-cfg-reduced-hint");
    scratch.write(
        "sdk/Tsuzuri.toml",
        "[package]\nname = \"sdk\"\nversion = \"0.1.0\"\n",
    );
    scratch.write(
        "sdk/Lib.tz",
        "def used :: i64 -> i64 = \\x -> x + 1\ndef unused :: i64 -> i64 = \\x -> x + 2\n",
    );
    scratch.write(
        "app/Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nsdk = { path = \"../sdk\" }\n",
    );
    scratch.write(
        "app/Main.tz",
        "\
@cfg(os = \"windows\")
record WinRect { w: i64 }
def main :: unit -> i32 = \\() -> (Sdk::Lib.used 1) as i32
",
    );
    let (status, _, stderr) = scratch.tsuzuri(&[
        "check",
        "app",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--no-kg",
    ]);
    assert_eq!(status, Some(0), "{stderr}");

    scratch.write(
        "app/Main.tz",
        "\
@cfg(os = \"windows\")
record WinRect { w: i64 }
def main :: unit -> i32 = \\() -> {
    let _f: WinRect -> i64 = \\r -> 0;
    (Sdk::Lib.used 1) as i32
}
",
    );
    let (status, _, stderr) = scratch.tsuzuri(&[
        "check",
        "app",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--no-kg",
        "--json",
    ]);
    assert_eq!(status, Some(1), "{stderr}");
    let entries: Vec<serde_json::Value> = stderr
        .lines()
        .filter(|line| line.starts_with('{'))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let ty_err = entries
        .iter()
        .find(|e| {
            e["code"] == "E1004" && e["message"].as_str().is_some_and(|m| m.contains("WinRect"))
        })
        .unwrap_or_else(|| panic!("{stderr}"));
    assert!(
        ty_err["help"].as_str().is_some_and(|h| {
            h.contains("'WinRect' is declared under @cfg(os = \"windows\"), which does not hold for linux-x86_64")
        }),
        "{ty_err}"
    );
    assert!(
        ty_err["related"]
            .as_array()
            .is_some_and(|r| r.iter().any(|item| item["role"] == "declared_here")),
        "{ty_err}"
    );
}

/// E37 Round 2: auditing Linux filters candidate `extern class` declarations by each profile's
/// `[sources]` selection and `@cfg` conditions so a Windows-only class declared earlier does not
/// shadow a macOS-only class for a macOS-only category.
#[test]
fn audit_filters_runtime_class_by_profile_and_cfg() {
    let scratch = Scratch::new("e37-audit-class-profile-cfg");
    scratch.write(
        "Foundation.tz",
        "\
namespace Acme::UI

@cfg(os = \"windows\")
@trusted
extern \"WinText\" class Text : ObjC.Object

@cfg(os = \"macos\")
@trusted
extern \"MacText\" class Text : ObjC.Object
",
    );
    scratch.write(
        "Main.tz",
        "\
@cfg(os = \"macos\")
using Acme::UI

@cfg(os = \"macos\")
extern category Drawing : Foundation.Text {
    \"drawAtX:\" draw_at_x :: f64 -> unit
}

def main :: unit -> i32 = \\() -> 0
",
    );
    let (status, stdout, stderr) = scratch.tsuzuri(&[
        "audit",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--json",
    ]);
    assert_eq!(status, Some(0), "{stdout}{stderr}");
    let row = stdout
        .lines()
        .find(|line| line.contains("\"name\":\"Drawing\""))
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(
        row.contains("OBJC_CLASS_$_MacText") && !row.contains("WinText"),
        "{row}"
    );
}

/// E37 Round 3: qualified `Platform.only_win` emits excluded-`@cfg` condition help and
/// `declared_here` with no fixes on `UnknownModuleMember`.
#[test]
fn qualified_missing_member_hints_at_excluded_cfg_declaration() {
    let scratch = Scratch::new("e37-cfg-qualified-hint");
    scratch.write(
        "Platform.tz",
        "@cfg(os = \"windows\")\ndef only_win :: i64 -> i64 = \\x -> x\ndef other :: i64 -> i64 = \\x -> x\n",
    );
    scratch.write(
        "Main.tz",
        "def main :: unit -> i32 = \\() -> (Platform.only_win 1) as i32\n",
    );
    let (status, _, stderr) = scratch.tsuzuri(&[
        "check",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--no-kg",
        "--json",
    ]);
    assert_eq!(status, Some(1), "{stderr}");
    let err: serde_json::Value = stderr
        .lines()
        .filter(|line| line.starts_with('{'))
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .find(|e| {
            e["code"] == "E1002"
                && e["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("only_win"))
        })
        .unwrap_or_else(|| panic!("{stderr}"));
    assert!(
        err["help"].as_str().is_some_and(|h| h.contains(
            "'Platform.only_win' is declared under @cfg(os = \"windows\"), which does not hold for linux-x86_64"
        )),
        "{err}"
    );
    assert!(
        err.get("fixes")
            .is_none_or(|f| f.as_array().is_some_and(Vec::is_empty)),
        "{err}"
    );
    assert!(
        err["related"]
            .as_array()
            .is_some_and(|r| r.iter().any(|item| item["role"] == "declared_here")),
        "{err}"
    );
}

/// E37 Round 3: a private excluded declaration in another module must not override typo
/// suggestions or clear fixes for an unqualified call in `Main`.
#[test]
fn private_excluded_cfg_in_other_module_does_not_override_typo_hint() {
    let scratch = Scratch::new("e37-cfg-private-hint");
    scratch.write(
        "Other.tz",
        "@cfg(os = \"windows\")\nprivate def only_win :: i64 -> i64 = \\x -> x\n",
    );
    scratch.write(
        "Main.tz",
        "def only_wins :: i64 -> i64 = \\x -> x\ndef main :: unit -> i32 = \\() -> (only_win 1) as i32\n",
    );
    let (status, _, stderr) = scratch.tsuzuri(&[
        "check",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--no-kg",
        "--json",
    ]);
    assert_eq!(status, Some(1), "{stderr}");
    let err: serde_json::Value = stderr
        .lines()
        .filter(|line| line.starts_with('{'))
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .find(|e| {
            e["code"] == "E1002"
                && e["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("only_win"))
        })
        .unwrap_or_else(|| panic!("{stderr}"));
    assert!(
        err["help"]
            .as_str()
            .is_some_and(|h| h.contains("only_wins") && !h.contains("@cfg")),
        "{err}"
    );
    assert!(
        err["fixes"].as_array().is_some_and(|f| !f.is_empty()),
        "{err}"
    );
}

/// E37 Round 3: profile-specific module lookup excludes files filtered out by `[sources]` so a
/// Windows-only `Local::Foundation` does not shadow an imported macOS-only
/// `Acme::UI::Foundation` during Linux `audit`.
#[test]
fn audit_filters_excluded_sources_before_profile_module_lookup() {
    let scratch = Scratch::new("e37-audit-sources-shadow");
    scratch.write(
        "Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[sources]\ncommon = [\"Common\"]\nwindows = [\"Win\"]\nmacos = [\"Mac\"]\n",
    );
    scratch.write(
        "Win/Foundation.tz",
        "namespace Local\n\n@trusted\nextern \"WinText\" class Text : ObjC.Object\n",
    );
    scratch.write(
        "Mac/Foundation.tz",
        "namespace Acme::UI\n\n@trusted\nextern \"MacText\" class Text : ObjC.Object\n",
    );
    scratch.write(
        "Common/Main.tz",
        "\
namespace Local

@cfg(os = \"macos\")
using Acme::UI

@cfg(os = \"macos\")
extern category Drawing : Foundation.Text {
    \"drawAtX:\" draw_at_x :: f64 -> unit
}

def main :: unit -> i32 = \\() -> 0
",
    );
    let (status, stdout, stderr) = scratch.tsuzuri(&[
        "audit",
        ".",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--json",
    ]);
    assert_eq!(status, Some(0), "{stdout}{stderr}");
    let row = stdout
        .lines()
        .find(|line| line.contains("\"name\":\"Drawing\""))
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(
        row.contains("OBJC_CLASS_$_MacText") && !row.contains("WinText"),
        "{row}"
    );
}
