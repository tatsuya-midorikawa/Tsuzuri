//! M23 Phase 2: weak references to Objective-C objects (`ObjC.Weak<C>`, `ObjC.weak`,
//! `ObjC.load`, `ObjC.dup_weak`).
//!
//! The expected shapes are written by hand from clang's lowering of `__weak` (ticket section
//! 現状 6: `objc_initWeak`, `objc_loadWeakRetained`, `objc_copyWeak`, `objc_destroyWeak`) and from
//! the ticket's specification 8: the location is a heap box of 8 bytes that never moves, so no
//! `objc_moveWeak`. `tests/objc_weak.mjs` runs the references against libobjc on a Mac.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use tsuzuri::check::CheckedModule;
use tsuzuri::check::effects::{self, Effect, EffectSet};
use tsuzuri::diagnostic::{Diagnostic, DiagnosticKind};
use tsuzuri::target::{Platform, PlatformScope, Triple};
use tsuzuri::{analyze, llvm};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_tsuzuri")
}

fn temp_project(label: &str, files: &[(&str, &str)]) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-m23-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).unwrap();
    for (path, text) in files {
        fs::write(root.join(path), text).unwrap();
    }
    root
}

fn accepts(source: &str) -> CheckedModule {
    analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message))
}

fn check_err(source: &str) -> Diagnostic {
    analyze(source).expect_err(source)
}

fn rejects(source: &str, kind: DiagnosticKind) {
    let error = check_err(source);
    assert_eq!(
        error.kind,
        Some(kind.id()),
        "{source}\n{}: {}",
        error.code,
        error.message
    );
    assert_eq!(error.code, kind.code(), "{source}");
}

fn apple(module: &CheckedModule, entry: llvm::Entry) -> String {
    let _guard = PlatformScope::enter(Platform::new(Some(Triple::Aarch64AppleDarwin)));
    let ir = llvm::emit(module, entry).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    // The IR is deterministic.
    assert_eq!(ir, llvm::emit(module, entry).unwrap());
    assert!(
        llvm::duplicate_declarations(&ir).is_empty(),
        "{:?}",
        llvm::duplicate_declarations(&ir)
    );
    ir
}

/// The lines of the definition whose `define` line contains `name`, without the braces.
fn body<'a>(ir: &'a str, name: &str) -> Vec<&'a str> {
    let mut lines = ir.lines().skip_while(|line| {
        !(line.starts_with("define ") && line.contains(name) && line.ends_with('{'))
    });
    assert!(lines.next().is_some(), "no definition of {name}\n{ir}");
    lines.take_while(|line| *line != "}").collect()
}

/// The position of the first line of `lines` that contains `needle`.
fn at(lines: &[&str], needle: &str) -> usize {
    lines
        .iter()
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle}\n{}", lines.join("\n")))
}

const CLASSES: &str = "\
@trusted
extern class NSObject : ObjC.Object

@trusted
extern class NSResponder : NSObject

@trusted
extern class NSWindow : NSResponder

@trusted
extern class sync TzShared : NSObject

@trusted
extern \"tzweak_make\" def make :: unit -> NSWindow

@trusted
extern \"tzweak_make_shared\" def make_shared :: unit -> TzShared
";

fn with_classes(rest: &str) -> String {
    format!("{CLASSES}\n{rest}")
}

#[test]
fn accepts_weak_references_in_values() {
    accepts(&with_classes(
        "\
record Controller { window: ObjC.Weak<NSWindow>, others: Vec<ObjC.Weak<NSWindow>> }

def alive :: ref ObjC.Weak<NSWindow> -> bool = \\weak ->
    let loaded = ObjC.load weak
    Maybe.is_some (ref loaded)

def keep :: own ObjC.Weak<NSWindow> -> Maybe<ObjC.Weak<NSWindow>> = \\weak -> Maybe.Some weak

export def run :: i64 = \\() ->
    let window = make ()
    let weak = ObjC.weak (ref window)
    let copy = ObjC.dup_weak (ref weak)
    // A weak reference to a base class: the class comes from the expected type.
    let base: ObjC.Weak<NSResponder> = ObjC.weak (ObjC.upcast (ref window))
    let mut others: Vec<ObjC.Weak<NSWindow>> = Vec.empty()
    Vec.push_mut copy (ref mut others)
    let controller = Controller { window: weak, others: others }
    let kept = keep (ObjC.dup_weak (ref controller.window))
    let pair = (ObjC.dup_weak (ref controller.window), 1)
    let anchored = Anchor.create (ObjC.dup_weak (ref controller.window))
    if alive (ref controller.window) && Maybe.is_some (ref kept) && Maybe.is_some (ref (ObjC.load (ref base))) then 1 else 0
",
    ));
}

#[test]
fn rejects_what_is_not_a_weak_reference_to_an_object() {
    // The type argument is an object type.
    rejects(
        &with_classes("def f :: ObjC.Weak<i64> -> i64 = \\_w -> 1\n0\n"),
        DiagnosticKind::ObjcTargetNotClass,
    );
    rejects(
        &with_classes("def f :: unit -> i64 = \\() ->\n    let w = ObjC.weak (ref 5)\n    1\n0\n"),
        DiagnosticKind::ObjcTargetNotClass,
    );
    // Inside a function type, and in a generic function specialized at a type that is not an
    // object (the first Copilot review of #160).
    rejects(
        &with_classes("def f :: (ObjC.Weak<i64> -> unit) -> unit = \\_g -> ()\n0\n"),
        DiagnosticKind::ObjcTargetNotClass,
    );
    rejects(
        &with_classes(
            "def helper :: 'a -> i64 = \\_value ->\n    let _w: Maybe<ObjC.Weak<'a>> = None\n    0\n\ndef f :: unit -> i64 = \\() -> helper 5\n\nf ()\n",
        ),
        DiagnosticKind::ObjcTargetNotClass,
    );
    // In a type argument that no field stores (the third Copilot review of #160).
    rejects(
        &with_classes("def f :: ref Anchor<ObjC.Weak<i64>> -> i64 = \\_a -> 0\n0\n"),
        DiagnosticKind::ObjcTargetNotClass,
    );
    // In the field of a generic record and the payload of a generic union at their arguments
    // (the fourth Copilot review of #160).
    rejects(
        &with_classes(
            "record Holder<'a> { weak: Maybe<ObjC.Weak<'a>> }\n\ndef f :: ref Holder<i64> -> i64 = \\_h -> 0\n0\n",
        ),
        DiagnosticKind::ObjcTargetNotClass,
    );
    rejects(
        &with_classes(
            "union Slot<'a> = Empty | Full of ObjC.Weak<'a>\n\ndef f :: ref Slot<i64> -> i64 = \\_s -> 0\n0\n",
        ),
        DiagnosticKind::ObjcTargetNotClass,
    );
    rejects(
        &with_classes(
            "record Holder<'a> { weak: Maybe<ObjC.Weak<'a>> }\n\ndef f :: ref Anchor<Holder<i64>> -> i64 = \\_a -> 0\n0\n",
        ),
        DiagnosticKind::ObjcTargetNotClass,
    );
    accepts(&with_classes(
        "record Holder<'a> { weak: Maybe<ObjC.Weak<'a>> }\n\ndef f :: ref Holder<NSWindow> -> i64 = \\_h -> 0\n0\n",
    ));
    // A recursive type that doubles its argument through a function field, which the layout
    // check does not follow, stops at the bound of a type instead of growing (the sixth Copilot
    // review of #160).
    let grow = check_err(&with_classes(
        "record Grow<'a> { next: Grow<('a * 'a)> -> unit }\n\ndef f :: ref Grow<i64> -> i64 = \\_g -> 0\n0\n",
    ));
    assert_eq!(grow.code, "E1017", "{}", grow.message);
    assert_eq!(
        grow.kind,
        Some(DiagnosticKind::PolymorphicTypeExpansionLimit.id()),
        "{}",
        grow.message
    );
    // A holder whose other fields reach more than 4096 distinct types before the weak reference
    // is still checked (the fifth Copilot review of #160: no walk stops short and accepts).
    // 700 fields of 32 bytes (below the 64 KiB of a value), each a function of six fixed arrays
    // of its own length: seven distinct types each, 4900 in all.
    let padding: String = (1..=700)
        .map(|length| {
            format!(
                "f{length}: [i8; {length}] -> [i16; {length}] -> [i32; {length}] -> [i64; {length}] -> [f32; {length}] -> [f64; {length}] -> unit, "
            )
        })
        .collect();
    rejects(
        &with_classes(&format!(
            "record Holder<'a> {{ weak: Maybe<ObjC.Weak<'a>>, {padding}last: i64 }}\n\ndef f :: ref Holder<i64> -> i64 = \\_h -> 0\n0\n"
        )),
        DiagnosticKind::ObjcTargetNotClass,
    );
    // The same generic function at an object type is a weak reference.
    accepts(&with_classes(
        "def helper :: 'a -> i64 = \\_value ->\n    let _w: Maybe<ObjC.Weak<'a>> = None\n    0\n\ndef f :: unit -> i64 = \\() ->\n    let window = make ()\n    helper window\n\nf ()\n",
    ));
    // A function value of the three functions.
    rejects(
        &with_classes(
            "def f :: unit -> i64 = \\() ->\n    let g: ref ObjC.Weak<NSWindow> -> Maybe<NSWindow> = ObjC.load\n    1\n0\n",
        ),
        DiagnosticKind::ObjcBuiltinNotCalled,
    );
    // The positions of the C ABI take no weak reference.
    for declaration in [
        "@trusted\nextern \"f\" def f :: ObjC.Weak<NSWindow> -> i64",
        "@trusted\nextern \"f\" def f :: ref ObjC.Weak<NSWindow> -> i64",
        "@trusted\nextern \"f\" def f :: unit -> ObjC.Weak<NSWindow>",
        "export def f :: ref ObjC.Weak<NSWindow> -> i64 = \\_w -> 1",
    ] {
        rejects(
            &with_classes(&format!("{declaration}\n0\n")),
            DiagnosticKind::ObjcObjectPosition,
        );
    }
    // The representation is opaque: no program reads or makes the address of a box.
    let opaque = check_err(&with_classes(
        "def f :: ref ObjC.Weak<NSWindow> -> i64 = \\w -> w.location\n0\n",
    ));
    assert_eq!(opaque.code, "E1022", "{}", opaque.message);
    let forged = check_err(&with_classes(
        "def f :: unit -> ObjC.Weak<NSWindow> = \\() -> ObjC.Weak { location: 8 }\n0\n",
    ));
    assert_eq!(forged.code, "E1022", "{}", forged.message);
    // It owns a box that its drop frees, so no reusable function value captures it.
    let captured = check_err(&with_classes(
        "\
def f :: unit -> i64 = \\() ->
    let shared = make_shared ()
    let weak = ObjC.weak (ref shared)
    let g = \\() -> Maybe.is_some (ref (ObjC.load (ref weak)))
    if g () then 1 else 0
0
",
    ));
    assert_eq!(captured.code, "E1005", "{}", captured.message);
}

#[test]
fn no_view_of_memory_makes_a_weak_reference() {
    // A view copies a record from memory; an `ObjC.Weak` in it would own a box that no
    // `ObjC.weak` made, and its drop would free that address (the second Copilot review of #160).
    for declaration in [
        "@trusted\nextern view def peek :: ExternAddr -> ObjC.Weak<NSWindow>",
        "@trusted\nextern view def poke :: ExternAddr -> ref ObjC.Weak<NSWindow> -> unit",
        "record Holder { count: i64, weak: ObjC.Weak<NSWindow> }\n@trusted\nextern view def peek :: ExternAddr -> Holder",
    ] {
        rejects(
            &with_classes(&format!("{declaration}\n0\n")),
            DiagnosticKind::ObjcObjectPosition,
        );
    }
    // A data symbol reads a view record too; M01's rule of positions refuses it first.
    for declaration in [
        "@trusted\nextern \"tzweak_global\" view def global :: unit -> ObjC.Weak<NSWindow>",
        "record Holder { count: i64, weak: ObjC.Weak<NSWindow> }\n@trusted\nextern \"tzweak_global\" view def global :: unit -> Holder",
    ] {
        rejects(
            &with_classes(&format!("{declaration}\n0\n")),
            DiagnosticKind::ObjcObjectPosition,
        );
    }
}

#[test]
fn trap_mode_return_excludes_weak_references() {
    // A trap that returns to the host frees the tracked box of a weak reference without
    // `objc_destroyWeak`; libobjc would then write through a location in freed memory when the
    // object goes (the second Copilot review of #160). The driver refuses the combination.
    for body in [
        "    let weak = ObjC.weak (ref window)\n    1\n",
        "    let weak = ObjC.weak (ref window)\n    let copy = ObjC.dup_weak (ref weak)\n    1\n",
    ] {
        let source = with_classes(&format!(
            "export def run :: i64 = \\() ->\n    let window = make ()\n{body}"
        ));
        let root = temp_project("trap-return", &[("Main.tz", &source)]);
        let output = Command::new(bin())
            .arg("build")
            .arg(&root)
            .args(["--trap-mode", "return", "--emit", "object", "--json", "-o"])
            .arg(root.join("out.o"))
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.status.success(), "{text}");
        assert!(text.contains("\"code\":\"E2000\""), "{text}");
        assert!(text.contains("\"kind\":\"option_conflict\""), "{text}");
        assert!(
            text.contains("--trap-mode return cannot be combined with ObjC.weak or ObjC.dup_weak"),
            "{text}"
        );
        let _ = fs::remove_dir_all(root);
    }
    // A program that only loads weak references makes no box, and the check does not count it.
    let module = accepts(&with_classes(
        "def alive :: ref ObjC.Weak<NSWindow> -> bool = \\weak -> Maybe.is_some (ref (ObjC.load weak))\n0\n",
    ));
    assert!(!llvm::uses_weak_references(&module));
}

#[test]
fn has_the_thread_properties_of_its_class() {
    // A weak reference to a class that is not `sync` stays on its thread, as the class does.
    let local = check_err(&with_classes(
        "\
def main :: unit -> i32 = \\() ->
    let window = make ()
    let weak = ObjC.weak (ref window)
    tzroutine {
        let _w = weak
    }
    0
",
    ));
    assert_eq!(local.code, "E1013", "{}", local.message);
    // One to a `sync` class moves to a tzroutine.
    accepts(&with_classes(
        "\
def main :: unit -> i32 = \\() ->
    let shared = make_shared ()
    let weak = ObjC.weak (ref shared)
    tzroutine {
        let loaded = ObjC.load (ref weak)
        let _alive = Maybe.is_some (ref loaded)
    }
    0
",
    ));
}

#[test]
fn lowers_to_a_box_that_libobjc_registers() {
    let ir = apple(
        &accepts(&with_classes(
            "\
export def run :: i64 = \\() ->
    let window = make ()
    let weak = ObjC.weak (ref window)
    let copy = ObjC.dup_weak (ref weak)
    let loaded = ObjC.load (ref copy)
    if Maybe.is_some (ref loaded) then 1 else 0
",
        )),
        llvm::Entry::Library,
    );
    let weak = body(&ir, "@tz.fn.$builtin.ObjC.weak.");
    let alloc = at(&weak, "call nonnull ptr @tz.alloc(i64 8)");
    assert!(
        weak[alloc + 1].contains("call ptr @objc_initWeak(ptr "),
        "{}",
        weak.join("\n")
    );
    let copy = body(&ir, "@tz.fn.$builtin.ObjC.dup_weak.");
    let alloc = at(&copy, "call nonnull ptr @tz.alloc(i64 8)");
    assert!(
        copy[alloc + 1].contains("call void @objc_copyWeak(ptr "),
        "{}",
        copy.join("\n")
    );
    let load = body(&ir, "@tz.fn.$builtin.ObjC.load.");
    at(&load, "call ptr @objc_loadWeakRetained(ptr ");
    // The drop: a moved-out value (zero) has no box; any other unregisters and frees its box.
    let run = body(&ir, "@tz.fn.Main.run(");
    let call = at(&run, "call void @objc_destroyWeak(ptr ");
    assert!(run[call - 2].ends_with(":"), "{}", run.join("\n"));
    assert!(
        run[call - 1].contains("inttoptr i64 "),
        "{}",
        run.join("\n")
    );
    assert!(
        run[call + 1].contains("call void @tz.free(ptr "),
        "{}",
        run.join("\n")
    );
    assert!(
        run[..call].iter().any(|line| line.contains("icmp ne i64 ")),
        "{}",
        run.join("\n")
    );
    for declaration in [
        "declare ptr @objc_initWeak(ptr, ptr)",
        "declare ptr @objc_loadWeakRetained(ptr)",
        "declare void @objc_copyWeak(ptr, ptr)",
        "declare void @objc_destroyWeak(ptr)",
    ] {
        assert_eq!(
            ir.lines().filter(|line| *line == declaration).count(),
            1,
            "{declaration}"
        );
    }
    // The box never moves, the load is retained, and no store replaces a location in place.
    for absent in ["@objc_moveWeak", "@objc_storeWeak", "@objc_loadWeak("] {
        assert!(!ir.contains(absent), "{absent}");
    }
    assert!(llvm::uses_objc(&ir));
}

#[test]
fn only_an_apple_target_reaches_a_weak_reference() {
    let module = accepts(&with_classes(
        "\
export def run :: i64 = \\() ->
    let window = make ()
    let weak = ObjC.weak (ref window)
    if Maybe.is_some (ref (ObjC.load (ref weak))) then 1 else 0
",
    ));
    // A value that only ever holds `None` still drops through `objc_destroyWeak`: the third
    // Copilot review of #160.
    let drop_only = accepts(
        "export def run :: i64 = \\() ->\n    let _w: Maybe<ObjC.Weak<ObjC.Object>> = None\n    1\n",
    );
    for module in [&module, &drop_only] {
        let wasm = llvm::emit_target(module, llvm::Entry::Library, true).unwrap_err();
        assert_eq!(wasm.kind, Some(DiagnosticKind::AbiNativeOnly.id()));
        for triple in [Triple::X86_64LinuxGnu, Triple::Aarch64LinuxGnu] {
            let _guard = PlatformScope::enter(Platform::new(Some(triple)));
            let other = llvm::emit(module, llvm::Entry::Library).unwrap_err();
            assert_eq!(other.kind, Some(DiagnosticKind::AbiAppleOnly.id()));
        }
    }
    // On an Apple target the same program builds.
    apple(&drop_only, llvm::Entry::Library);
}

#[test]
fn has_the_effect_extern_and_needs_ffi() {
    let module = accepts(&with_classes(
        "\
def make_weak :: ref NSWindow -> ObjC.Weak<NSWindow> = \\window -> ObjC.weak window

def read :: ref ObjC.Weak<NSWindow> -> bool = \\weak -> Maybe.is_some (ref (ObjC.load weak))
0
",
    ));
    let summary = effects::summarize(
        &module,
        effects::Options::new(effects::Scope::All, EffectSet::ALL),
    )
    .unwrap();
    let effects_of = |name: &str| {
        let id = module
            .functions
            .iter()
            .position(|function| function.name == name)
            .unwrap();
        summary.summary(id).effects
    };
    let made = effects_of("make_weak");
    assert!(made.contains(Effect::Extern));
    assert!(made.contains(Effect::Alloc));
    let read = effects_of("read");
    assert!(read.contains(Effect::Extern));
    let impure = check_err(&with_classes(
        "pure def f :: ref NSWindow -> bool = \\w -> Maybe.is_some (ref (ObjC.load (ref (ObjC.weak w))))\n0\n",
    ));
    assert_eq!(impure.code, "E1029", "{}", impure.message);
    let root = temp_project(
        "ffi",
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"weak\"\nversion = \"0.1.0\"\n\n[capabilities]\nallow = []\n",
            ),
            (
                "Main.tz",
                &with_classes(
                    "def main :: unit -> i32 = \\() ->\n    let window = make ()\n    let weak = ObjC.weak (ref window)\n    0\n",
                ),
            ),
        ],
    );
    let output = Command::new(bin())
        .arg("check")
        .arg(&root)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("'ObjC.weak'"), "{text}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_program_without_weak_references_loads_no_code_of_them() {
    // `std/ObjC.tz` is loaded by every program that names `ObjC`; one that makes no weak
    // reference emits nothing of it.
    let ir = apple(
        &accepts(&with_classes(
            "export def run :: i64 = \\() ->\n    let window = make ()\n    let other = ObjC.retain (ref window)\n    1\n",
        )),
        llvm::Entry::Library,
    );
    for absent in ["Weak", "objc_initWeak", "objc_destroyWeak"] {
        assert!(!ir.contains(absent), "{absent}\n{ir}");
    }
}

#[test]
fn pr57_large_record_with_objc_weak_and_block_drops_and_zeroes() {
    // PR57 Bug 7: a record that goes by pointer (it needs a drop and has more than 64 B, PR64) and
    // that `drop_slot_by_field` and `zero_slot_fields` handle, containing `ObjC.Weak` and
    // `ObjC.Block`, must NOT recurse into their scalar fields; they must emit
    // `objc_destroyWeak`, `_Block_release`, and zeroinitializer stores on move. Only one path moves
    // `b`, and both reach its drop, so the plan of the drops (PR62) keeps the stores.
    let source = with_classes(
        "
record BigObjC {
    weak: ObjC.Weak<NSWindow>,
    blk: ObjC.Block<(unit -> unit)>,
    pad: [i64; 64],
    p0: i64
}

def nop :: i64 -> unit = \\_t -> ()

def drop_big :: own BigObjC -> i64 = \\b -> b.p0

def move_big :: own BigObjC -> bool -> i64 = \\b take ->
    let taken = if take then drop_big b else 0
    taken + 1

export def entry :: i64 = \\() ->
    let window = make ()
    let big = BigObjC {
        weak: ObjC.weak (ref window),
        blk: ObjC.block nop 0,
        pad: FixedArray.init (\\_ -> 0),
        p0: 1
    }
    move_big big true
",
    );
    let ir = apple(&accepts(&source), llvm::Entry::Library);
    let drop_start = ir
        .find("define internal fastcc i64 @tz.fn.Main.drop_big(")
        .expect("drop_big emitted");
    let drop_body = &ir[drop_start..drop_start + ir[drop_start..].find("\n}\n").unwrap()];
    assert!(
        drop_body.contains("objc_destroyWeak"),
        "drop_slot_by_field must release ObjC.Weak:\n{drop_body}"
    );
    assert!(
        drop_body.contains("_Block_release"),
        "drop_slot_by_field must release ObjC.Block:\n{drop_body}"
    );
    let move_start = ir
        .find("define internal fastcc i64 @tz.fn.Main.move_big(")
        .expect("move_big emitted");
    let move_body = &ir[move_start..move_start + ir[move_start..].find("\n}\n").unwrap()];
    assert!(
        move_body.contains("ObjC.Weak") && move_body.contains("zeroinitializer"),
        "zero_slot_fields must zero ObjC.Weak on conditional move:\n{move_body}"
    );
    assert!(
        move_body.contains("ObjC.Block") && move_body.contains("zeroinitializer"),
        "zero_slot_fields must zero ObjC.Block on conditional move:\n{move_body}"
    );
}
