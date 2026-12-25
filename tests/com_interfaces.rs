//! W25: `extern interface` COM vtable slot declarations, typing, ownership, `Com.*` built-ins,
//! `[out]` HRESULT unpacking, `Com.Iid<I>`, Phase 3 `@c_layout` record return & `@count`,
//! formatting, `api-diff`, audit, capabilities, and WASM / driver checks.

use tsuzuri::check::CheckedModule;
use tsuzuri::diagnostic::DiagnosticKind;
use tsuzuri::llvm::Entry;
use tsuzuri::syntax::SourceKind;
use tsuzuri::{analyze, analyze_modules};

fn check_err(source: &str) -> (String, String) {
    let err = analyze(source).expect_err("expected type error");
    (
        err.code.to_owned(),
        err.kind.expect("diagnostic kind").to_owned(),
    )
}

fn emit_native(module: &CheckedModule) -> String {
    tsuzuri::llvm::emit_target(module, Entry::Library, false).expect("native emit succeeds")
}

#[test]
fn parses_and_types_an_interface_and_chained_slots() {
    let module = analyze(
        r#"
        extern type copy Hwnd
        @trusted
        extern interface IModalWindow : Com.IUnknown "b4db1657-70d7-485e-8e3e-6fcb5a5c1802" {
            show :: Maybe<Hwnd> -> i32
        }
        @trusted
        extern interface IFileDialog : IModalWindow "42f85136-db7e-439c-85f1-e4075d135fc8" {
            s04 :: unit -> i32; s05 :: unit -> i32; s06 :: unit -> i32; s07 :: unit -> i32
            s08 :: unit -> i32; s09 :: unit -> i32; s10 :: unit -> i32; s11 :: unit -> i32
            s12 :: unit -> i32; s13 :: unit -> i32; s14 :: unit -> i32; s15 :: unit -> i32
            s16 :: unit -> i32; s17 :: unit -> i32; s18 :: unit -> i32; s19 :: unit -> i32
            s20 :: unit -> i32; s21 :: unit -> i32; s22 :: unit -> i32; s23 :: unit -> i32
            s24 :: unit -> i32; s25 :: unit -> i32; s26 :: unit -> i32
        }
        @trusted
        extern interface IFileOpenDialog : IFileDialog "d57c7288-d4ad-4768-be02-9d969532d960" {
            get_results :: unit -> Result<Com.IUnknown, i32>
            get_selected_items :: unit -> Result<Com.IUnknown, i32>
        }
        @trusted
        extern interface ICounter : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {
            add :: i32 -> i32
            count :: unit -> i64
            twin :: unit -> Result<ICounter, i32>
        }
        def use_counter :: ref ICounter -> i64 = \c ->
            ICounter.add c 1i32 |> ignore
            ICounter.count c
        def use_inherited :: ref IFileOpenDialog -> i32 = \dlg ->
            IFileOpenDialog.show dlg None
        0
        "#,
    )
    .expect("valid COM interface declarations");

    let counter = &module.com.interfaces["Main.ICounter"];
    assert_eq!(counter.slots.len(), 3);
    assert_eq!(counter.slots[0].name, "add");
    assert_eq!(counter.slots[0].index, 3);
    assert_eq!(counter.slots[1].name, "count");
    assert_eq!(counter.slots[1].index, 4);
    assert_eq!(counter.slots[2].name, "twin");
    assert_eq!(counter.slots[2].index, 5);

    let open_dlg = &module.com.interfaces["Main.IFileOpenDialog"];
    assert_eq!(open_dlg.slots.len(), 1 + 23 + 2);
    assert_eq!(open_dlg.slots[24].name, "get_results");
    assert_eq!(open_dlg.slots[24].index, 27);
    assert_eq!(open_dlg.slots[25].name, "get_selected_items");
    assert_eq!(open_dlg.slots[25].index, 28);

    // Exact little-endian GUID bytes for `42f85136-db7e-439c-85f1-e4075d135fc8`.
    let file_dlg = &module.com.interfaces["Main.IFileDialog"];
    assert_eq!(
        file_dlg.iid,
        [
            0x36, 0x51, 0xf8, 0x42, 0x7e, 0xdb, 0x9c, 0x43, 0x85, 0xf1, 0xe4, 0x07, 0x5d, 0x13,
            0x5f, 0xc8
        ]
    );

    let add_fn = module
        .functions
        .iter()
        .find(|f| f.name == "$com$Main$ICounter$add")
        .expect("synthesized ICounter.add");
    let params: Vec<String> = add_fn
        .signature
        .parameters
        .iter()
        .map(|ty| ty.display(&module.types()))
        .collect();
    assert_eq!(params, vec!["ref Main.ICounter", "i32"]);
    assert_eq!(add_fn.signature.result.display(&module.types()), "i32");
}

#[test]
fn resolves_cross_module_and_same_name_module_interfaces() {
    let sources = [
        (
            "ICounter",
            r#"
                @trusted
                extern interface ICounter : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {
                    count :: unit -> i64
                }
            "#,
        ),
        (
            "Widgets",
            r#"
                @trusted
                extern interface IPanel : Com.IUnknown "42f85136-db7e-439c-85f1-e4075d135fc8" {
                    width :: unit -> i32
                }
            "#,
        ),
        (
            "Main",
            r#"
                def check_both :: ref ICounter -> ref Widgets.IPanel -> i64 = \c -> \p ->
                    ICounter.count c + (Widgets.IPanel.width p as i64)
                def main :: unit -> i32 = \() -> 0i32
            "#,
        ),
    ];
    analyze_modules(&sources).expect("cross-module and same-name module COM interfaces resolve");
}

#[test]
fn rejects_invalid_interface_syntax_bases_and_signatures() {
    let cases: &[(&str, &str, DiagnosticKind)] = &[
        (
            r#"extern "sym" interface IFoo : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}"#,
            "E0002",
            DiagnosticKind::ExternInterfaceWithLinkName,
        ),
        (
            r#"extern interface IFoo : Com.IUnknown "{6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011}" {}"#,
            "E0002",
            DiagnosticKind::InvalidInterfaceIid,
        ),
        (
            r#"extern interface IFoo : Com.IUnknown "not-an-iid" {}"#,
            "E0002",
            DiagnosticKind::InvalidInterfaceIid,
        ),
        (
            r#"extern interface IFoo "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}"#,
            "E0002",
            DiagnosticKind::ExternInterfaceSyntax,
        ),
        (
            r#"extern interface IFoo<'a> : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}"#,
            "E0002",
            DiagnosticKind::ExternInterfaceSyntax,
        ),
        (
            r#"
            record Plain { x: i64 }
            extern interface IFoo : Plain "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}
            0
            "#,
            "E1003",
            DiagnosticKind::InterfaceBaseNotInterface,
        ),
        (
            r#"
            extern interface IA : IB "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}
            extern interface IB : IA "42f85136-db7e-439c-85f1-e4075d135fc8" {}
            0
            "#,
            "E1008",
            DiagnosticKind::ComInterfaceBaseCycle,
        ),
        (
            r#"
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {
                ping :: unit -> i32
            }
            extern interface IB : IA "42f85136-db7e-439c-85f1-e4075d135fc8" {
                ping :: unit -> i32
            }
            0
            "#,
            "E1001",
            DiagnosticKind::DuplicateInterfaceMethod,
        ),
        (
            r#"
            @trusted pure
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}
            0
            "#,
            "E1037",
            DiagnosticKind::TrustedInterfaceProperty,
        ),
        (
            r#"
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {
                take_owned :: IA -> i32
            }
            0
            "#,
            "E1008",
            DiagnosticKind::ComOwnedInterfaceArgument,
        ),
        (
            r#"
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {
                bare_out :: unit -> IA
            }
            0
            "#,
            "E1008",
            DiagnosticKind::ComInterfaceResult,
        ),
        (
            r#"
            record Plain { x: i64 }
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {
                bad_rec :: unit -> Plain
            }
            0
            "#,
            "E1008",
            DiagnosticKind::ComRecordResult,
        ),
        (
            r#"
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {
                ping :: unit -> i32
            }
            def take_fn :: unit -> i32 = \() ->
                let _ = IA.ping
                0i32
            0
            "#,
            "E1008",
            DiagnosticKind::ComMethodNotCalled,
        ),
        (
            r#"
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}
            export def bad_exp :: ref IA -> i32 = \_ -> 0i32
            0
            "#,
            "E1008",
            DiagnosticKind::ComInterfaceInExport,
        ),
        (
            r#"
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}
            @c_layout
            record BadStruct { p: IA }
            0
            "#,
            "E1008",
            DiagnosticKind::ComInterfaceField,
        ),
        (
            r#"
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}
            def unannotated :: ref IA -> i32 = \a ->
                let _ = Com.cast a
                0i32
            0
            "#,
            "E1015",
            DiagnosticKind::AmbiguousPolymorphicUse,
        ),
        (
            r#"
            record NotIface { x: i64 }
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}
            def bad_cast :: ref IA -> Result<NotIface, i32> = \a -> Com.cast a
            0
            "#,
            "E1005",
            DiagnosticKind::ComTargetNotInterface,
        ),
        (
            r#"
            def bad_iid :: Com.Iid<i64> -> i32 = \_ -> 0i32
            0
            "#,
            "E1005",
            DiagnosticKind::ComTargetNotInterface,
        ),
        (
            r#"
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}
            extern interface IB : Com.IUnknown "42f85136-db7e-439c-85f1-e4075d135fc8" {}
            extern "factory" def bad_factory :: Com.Iid<IA> -> Result<IB, i32>
            0
            "#,
            "E1008",
            DiagnosticKind::ComIidMismatch,
        ),
        (
            r#"
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}
            def dyn_clsid :: string -> Result<IA, i32> = \s -> Com.create s 1i32u
            0
            "#,
            "E1008",
            DiagnosticKind::ComClsidNotConstant,
        ),
        (
            r#"
            extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}
            def bad_clsid :: unit -> Result<IA, i32> = \() -> Com.create "bad-uuid" 1i32u
            0
            "#,
            "E1008",
            DiagnosticKind::ComInvalidClsid,
        ),
    ];
    for &(source, expected_code, expected_kind) in cases {
        let (code, kind) = check_err(source);
        assert_eq!(
            (code.as_str(), kind.as_str()),
            (expected_code, expected_kind.id()),
            "source:\n{source}"
        );
    }

    // Reserved module `Com.tz` is rejected with `E1011`.
    let err =
        analyze_modules(&[("Com", "def x :: i64 = 1\n")]).expect_err("Com.tz must be reserved");
    assert_eq!(err.code, "E1011");
}

#[test]
fn enforces_ownership_and_thread_confinement_on_interfaces() {
    // Move-only: using an owned interface twice is `E1012`.
    let (code, _) = check_err(
        r#"
        @trusted
        extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {}
        def consume :: own IA -> unit = \_ -> ()
        def twice :: own IA -> unit = \a ->
            consume a
            consume a
        0
        "#,
    );
    assert_eq!(code, "E1012");

    // Capturing an interface in a reusable closure is `E1005`.
    let (code, _) = check_err(
        r#"
        @trusted
        extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {
            ping :: unit -> i32
        }
        def make_fn :: own IA -> (i32 -> i32) = \a ->
            let f = \x -> IA.ping (ref a) + x
            f
        0
        "#,
    );
    assert_eq!(code, "E1005");

    // Moving an interface into `tzroutine` is `E1013`.
    let (code, _) = check_err(
        r#"
        @trusted
        extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {
            ping :: unit -> i32
        }
        def bad_spawn :: own IA -> unit = \a ->
            tzroutine { IA.ping (ref a) |> ignore }
        0
        "#,
    );
    assert_eq!(code, "E1013");

    // Spawning a `pinned` function via `Routine.go` is `E1013` (`pinned_code_spawned`).
    let (code, kind) = check_err(
        r#"
        @trusted
        extern interface IA : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {
            ping :: unit -> i32
        }
        @trusted
        extern "make_a" def make_a :: unit -> Result<IA, i32>
        def work :: unit -> unit = \() ->
            match make_a () with
            | Ok a -> IA.ping (ref a) |> ignore
            | Error _ -> ()
        def main :: unit -> i32 = \() ->
            Routine.go (Owned.function work)
            0i32
        "#,
    );
    assert_eq!(code, "E1013");
    assert_eq!(kind, DiagnosticKind::PinnedCodeSpawned.id());
}

#[test]
fn emits_deterministic_ir_deduplicates_iids_and_preserves_non_com_baseline() {
    let com_source = r#"
        @c_layout
        record Size2F { width: f32, height: f32 }
        const CLSID_DEMO: string = "DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7"
        @trusted
        extern interface IFileDialog : Com.IUnknown "42f85136-db7e-439c-85f1-e4075d135fc8" {
            get_size :: unit -> Size2F
            @count(1, i32u)
            set_label :: ref string -> i32
        }
        @trusted
        extern "open_dlg" def open_dlg :: Com.Iid<IFileDialog> -> Result<IFileDialog, i32>
        export def probe :: i64 = 7
        def use_all :: unit -> i32 = \() ->
            let a: Result<IFileDialog, i32> = Com.create CLSID_DEMO 1i32u
            let b = open_dlg Com.iid
            match (a, b) with
            | (Ok d1, Ok d2) ->
                let c: Result<IFileDialog, i32> = Com.cast (ref d1)
                let _ = c
                let sz = IFileDialog.get_size (ref d2)
                IFileDialog.set_label (ref d2) "ok" + (sz.width as i32)
            | _ -> -1i32
        use_all ()
    "#;
    let module1 = analyze(com_source).expect("COM program analyzes");
    let module2 = analyze(com_source).expect("COM program analyzes twice");
    let ir1 = tsuzuri::llvm::emit_target(&module1, Entry::Console, false).expect("first emit");
    let ir2 = tsuzuri::llvm::emit_target(&module2, Entry::Console, false).expect("second emit");
    assert_eq!(ir1, ir2, "COM IR emission must be deterministic");

    // IID of `42f85136-db7e-439c-85f1-e4075d135fc8` appears once, with exact little-endian bytes.
    let iid_decl = "@tz.com.iid.3651f8427edb9c4385f1e4075d135fc8 = private unnamed_addr constant [16 x i8] c\"\\36\\51\\F8\\42\\7E\\DB\\9C\\43\\85\\F1\\E4\\07\\5D\\13\\5F\\C8\", align 4";
    assert_eq!(
        ir1.matches("@tz.com.iid.3651f8427edb9c4385f1e4075d135fc8 =")
            .count(),
        1,
        "expected deduplicated IID constant in:\n{ir1}"
    );
    assert!(ir1.contains(iid_decl), "missing exact IID bytes in:\n{ir1}");
    assert!(ir1.contains("%tz.com.slot.0 = load ptr, ptr"));
    assert!(ir1.contains("declare i32 @CoCreateInstance(ptr, ptr, i32, ptr, ptr)"));
    assert!(tsuzuri::llvm::uses_com_ole32(&ir1));

    // C header omits COM interfaces and COM externs completely.
    let header = tsuzuri::llvm::header(&module1);
    assert!(header.contains("int64_t tz_probe(void);"));
    assert!(!header.contains("IFileDialog"));
    assert!(!header.contains("open_dlg"));

    // Non-COM program emits zero COM symbols and `uses_com_ole32` is false.
    let plain = analyze("export def add :: i64 -> i64 -> i64 = \\a -> \\b -> a + b\n").unwrap();
    let plain_ir = emit_native(&plain);
    assert!(!plain_ir.contains("tz.com."));
    assert!(!tsuzuri::llvm::uses_com_ole32(&plain_ir));
}

#[test]
fn formats_diffs_and_audits_extern_interfaces() {
    let unformatted = "@trusted\nextern interface   ICounter:Com.IUnknown   \"6f1d8a2e-4c1b-4f7e-9d38-2B5A7C90E011\"{\n@count(1,i32u)\nwrite_text::ref string->i32\n}\ndef main :: unit -> i32 = \\() -> 0i32\n";
    let formatted = tsuzuri::formatter::format_source("Main.tz", unformatted, SourceKind::Code)
        .expect("formatter accepts extern interface")
        .formatted;
    assert!(formatted.contains(
        "extern interface ICounter : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2B5A7C90E011\" {"
    ));
    let reformatted = tsuzuri::formatter::format_source("Main.tz", &formatted, SourceKind::Code)
        .expect("formatter is idempotent")
        .formatted;
    assert_eq!(formatted, reformatted);

    // `api-diff`: appending a method at the end is compatible; inserting before an existing method is breaking.
    let tmp = std::env::temp_dir().join(format!("tz-com-apidiff-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let old_dir = tmp.join("old");
    let app_dir = tmp.join("app");
    let ins_dir = tmp.join("ins");
    for (dir, body) in [
        (
            &old_dir,
            "extern interface ICounter : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {\n    a :: unit -> i32\n}\n",
        ),
        (
            &app_dir,
            "extern interface ICounter : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {\n    a :: unit -> i32\n    b :: unit -> i32\n}\n",
        ),
        (
            &ins_dir,
            "extern interface ICounter : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {\n    b :: unit -> i32\n    a :: unit -> i32\n}\n",
        ),
    ] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("Main.tz"), body).unwrap();
    }
    let old_api =
        tsuzuri::api_diff::api(&tsuzuri::driver::Project::load(&old_dir).unwrap()).unwrap();
    let app_api =
        tsuzuri::api_diff::api(&tsuzuri::driver::Project::load(&app_dir).unwrap()).unwrap();
    let ins_api =
        tsuzuri::api_diff::api(&tsuzuri::driver::Project::load(&ins_dir).unwrap()).unwrap();
    let base_old_dir = tmp.join("base-old");
    let base_app_dir = tmp.join("base-app");
    for (dir, body) in [
        (
            &base_old_dir,
            "extern interface IBase : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {\n    a :: unit -> i32\n}\nextern interface IDerived : IBase \"7a2e9b3f-5d2c-4a8e-8e49-3c6b8d01f122\" {\n    b :: unit -> i32\n}\n",
        ),
        (
            &base_app_dir,
            "extern interface IBase : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {\n    a :: unit -> i32\n    c :: unit -> i32\n}\nextern interface IDerived : IBase \"7a2e9b3f-5d2c-4a8e-8e49-3c6b8d01f122\" {\n    b :: unit -> i32\n}\n",
        ),
    ] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("Main.tz"), body).unwrap();
    }
    let base_old_api =
        tsuzuri::api_diff::api(&tsuzuri::driver::Project::load(&base_old_dir).unwrap()).unwrap();
    let base_app_api =
        tsuzuri::api_diff::api(&tsuzuri::driver::Project::load(&base_app_dir).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&tmp);
    let diff_app = tsuzuri::api_diff::compare(&old_api, &app_api);
    assert_eq!(
        diff_app.breaking(),
        0,
        "appending COM method at end of leaf interface must be compatible: {}",
        diff_app.render_text()
    );
    assert_eq!(diff_app.non_breaking(), 1);
    let diff_ins = tsuzuri::api_diff::compare(&old_api, &ins_api);
    assert!(
        diff_ins.breaking() > 0,
        "inserting COM method before existing method must be breaking"
    );
    let diff_base_app = tsuzuri::api_diff::compare(&base_old_api, &base_app_api);
    assert!(
        diff_base_app.breaking() >= 2,
        "appending to base COM interface with public descendant shifts derived slots and must be breaking: {}",
        diff_base_app.render_text()
    );

    // Enclosing namespace (`Acme::Ui::Derived` -> `Base.IBase` in `Acme::Base`) and qualified same-name
    // module (`Acme::ISame`) resolve parent slots in syntax-only `api-diff`, and `effective_api` compares
    // resolved type aliases on COM interface method signatures.
    let tmp_eff = std::env::temp_dir().join(format!("tz-com-eff-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_eff);
    let eff_v1 = tmp_eff.join("v1");
    let eff_v2_same = tmp_eff.join("v2-same");
    let eff_v3_break = tmp_eff.join("v3-break");
    let manifest = "[package]\nname = \"acme\"\nversion = \"0.1.0\"\nnamespace = \"Acme\"\n";
    for (dir, base_extra, alias_rhs, method_ty) in [
        (&eff_v1, "", "i32", "Word"),
        (&eff_v2_same, "", "i32", "i32"),
        (&eff_v3_break, "    extra :: unit -> i32\n", "i64", "Word"),
    ] {
        std::fs::create_dir_all(dir.join("Ui")).unwrap();
        std::fs::write(dir.join("Tsuzuri.toml"), manifest).unwrap();
        std::fs::write(
            dir.join("Base.tz"),
            format!(
                "type Word = {alias_rhs}\nextern interface IBase : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {{\n    a :: {method_ty} -> i32\n{base_extra}}}\n"
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("ISame.tz"),
            format!(
                "extern interface ISame : Com.IUnknown \"8b3fa040-6e3d-4b9f-9f5a-4d7c9e120233\" {{\n    s :: unit -> i32\n{base_extra}}}\n"
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("Ui/Derived.tz"),
            "extern interface IDerived : Base.IBase \"7a2e9b3f-5d2c-4a8e-8e49-3c6b8d01f122\" {\n    b :: unit -> i32\n}\nextern interface ISameChild : Acme::ISame \"9c4fb151-7f4e-4ca0-806b-5e8daf231344\" {\n    c :: unit -> i32\n}\n",
        )
        .unwrap();
    }
    let syn1 =
        tsuzuri::api_diff::api(&tsuzuri::driver::Project::load_for_docs(&eff_v1).unwrap()).unwrap();
    let syn3 =
        tsuzuri::api_diff::api(&tsuzuri::driver::Project::load_for_docs(&eff_v3_break).unwrap())
            .unwrap();
    let syn_diff = tsuzuri::api_diff::compare(&syn1, &syn3);
    let syn_text = syn_diff.render_text();
    assert!(
        syn_text.contains("Acme::Ui::Derived.IDerived.b")
            && syn_text.contains("Acme::Ui::Derived.ISameChild.c"),
        "enclosing-namespace and qualified same-name COM bases must shift derived slots: {syn_text}"
    );
    let eff1 = tsuzuri::api_diff::effective_api(
        &tsuzuri::driver::Project::load_for_docs(&eff_v1).unwrap(),
    )
    .unwrap();
    let eff2 = tsuzuri::api_diff::effective_api(
        &tsuzuri::driver::Project::load_for_docs(&eff_v2_same).unwrap(),
    )
    .unwrap();
    let eff3 = tsuzuri::api_diff::effective_api(
        &tsuzuri::driver::Project::load_for_docs(&eff_v3_break).unwrap(),
    )
    .unwrap();
    let _ = std::fs::remove_dir_all(&tmp_eff);
    assert_eq!(
        tsuzuri::api_diff::compare(&eff1, &eff2).breaking(),
        0,
        "replacing alias `Word` with concrete `i32` must be compatible in --effective mode"
    );
    assert!(
        tsuzuri::api_diff::compare(&eff1, &eff3)
            .render_text()
            .contains("Acme::Base.IBase.a"),
        "changing `type Word = i32` to `i64` must report COM method `IBase.a` as breaking in --effective mode"
    );

    // Darwin `objc_boundary` + `com_out` (`Result<Result<Com.IUnknown, i32>, ObjC.Exception>`) joins
    // cleanly without calling the host twice or leaving an undefined branch target.
    {
        let _darwin = tsuzuri::target::PlatformScope::enter(tsuzuri::target::Platform::new(Some(
            tsuzuri::target::Triple::Aarch64AppleDarwin,
        )));
        let darwin_src = r#"
            @trusted
            extern "host_make_unk_objc" def make_unk_objc :: unit -> Result<Result<Com.IUnknown, i32>, ObjC.Exception>
            export def probe_objc_com :: i32
            fn probe_objc_com =
                match make_unk_objc () with
                | Ok (Ok _u) -> 1i32
                | Ok (Error hr) -> hr
                | Error _ex -> -99i32
        "#;
        let checked_darwin = analyze(darwin_src).expect("Darwin objc_boundary + com_out analyzes");
        let darwin_ir = tsuzuri::llvm::emit(&checked_darwin, tsuzuri::llvm::Entry::Library)
            .expect("Darwin objc_boundary + com_out emits IR");
        let calls = darwin_ir.matches("@host_make_unk_objc(").count();
        assert_eq!(
            calls, 2,
            "expected exactly 1 declare + 1 call in boundary helper (no duplicate direct call): {darwin_ir}"
        );
        let mut child = std::process::Command::new("clang")
            .args([
                "--target=aarch64-apple-darwin",
                "-Wno-override-module",
                "-x",
                "ir",
                "-c",
                "-",
                "-o",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            ])
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("clang spawns");
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(darwin_ir.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "clang rejected Darwin objc_boundary + com_out IR:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Semantic index records parameter and result type references in `extern interface` methods.
    let sem_src = "@c_layout\nrecord Point { x: i32, y: i32 }\n@trusted\nextern interface IPainter : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {\n    draw :: Point -> i32\n}\n";
    let (_, sem_idx) = tsuzuri::analyze_modules_with_semantics(&[("Main", sem_src)])
        .expect("semantic analysis succeeds");
    let point_def = sem_idx
        .definitions
        .iter()
        .position(|d| d.name == "Point")
        .expect("Point definition indexed");
    let point_in_draw = sem_src.find("draw :: Point").unwrap() + "draw :: ".len();
    assert!(
        sem_idx
            .occurrences(point_def)
            .iter()
            .any(|occ| occ.span.start == point_in_draw),
        "COM method parameter type `Point` must be indexed as an occurrence in SemanticIndex"
    );

    // Untrusted `extern interface` emits `W1010` (`untrusted_extern`) when used and appears in audit report.
    let untrusted_src = r#"
        extern interface ICounter : Com.IUnknown "6F1D8A2E-4C1B-4F7E-9D38-2B5A7C90E011" {
            count :: unit -> i64
        }
        @trusted
        extern "make_c" def make_c :: unit -> Result<ICounter, i32>
        def main :: unit -> i32 = \() ->
            match make_c () with
            | Ok c -> ICounter.count (ref c) as i32
            | Error e -> e
    "#;
    let checked = analyze(untrusted_src).expect("analyzes");
    let sources = vec![tsuzuri::capabilities::SourceInfo {
        name: "Main".into(),
        std: false,
        package: None,
        path: "Main.tz".into(),
    }];
    let analysis = tsuzuri::capabilities::analyze(&checked, &sources).expect("audit analysis");
    let warnings = tsuzuri::capabilities::untrusted_externs(&analysis, false);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, "W1010");
    assert!(warnings[0].message.contains("extern interface 'ICounter'"));
    let report =
        tsuzuri::capabilities::Report::new(None, "app", &analysis, &sources, &[untrusted_src]);
    let iface_row = report
        .externs
        .iter()
        .find(|row| row.name == "ICounter")
        .expect("audit row for ICounter");
    assert_eq!(iface_row.symbol, "{6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011}");
    assert_eq!(iface_row.used, 2);
}

#[test]
fn gd26_com_clone_and_cast_of_temporaries_emit_addref_then_release() {
    let header = r#"
extern interface ICounter : Com.IUnknown "7d3a11c0-5b0e-4f4d-9a61-0c3b2a190001" {
    value :: unit -> i32
}
record Box { it: ICounter }
def value_impl :: ref ICounter -> i64 -> i32 = \_self token -> token as i32
def make :: i64 -> ICounter = \n -> Com.object n (ICounter.Methods { value: FnPtr.of value_impl })
def box_ :: i64 -> Box = \n -> Box { it: make n }
"#;
    let cases = [
        (
            "clone_bare",
            "let copy = Com.clone (make 7)\n    ICounter.value (ref copy)",
        ),
        (
            "clone_ref",
            "let copy = Com.clone (ref (make 7))\n    ICounter.value (ref copy)",
        ),
        (
            "clone_nested",
            "let first = make 7\n    let copy = Com.clone (Com.clone (ref first))\n    ICounter.value (ref copy)",
        ),
        (
            "clone_field",
            "let copy = Com.clone (ref (box_ 7).it)\n    ICounter.value (ref copy)",
        ),
        (
            "clone_if",
            "let copy = Com.clone (if args.length < 9 then make 7 else make 8)\n    ICounter.value (ref copy)",
        ),
        (
            "cast_bare",
            "let r: Result<Com.IUnknown, i32> = Com.cast (make 7)\n    if Result.is_ok (ref r) then 7i32 else 0i32",
        ),
        (
            "cast_ref",
            "let r: Result<Com.IUnknown, i32> = Com.cast (ref (make 7))\n    if Result.is_ok (ref r) then 7i32 else 0i32",
        ),
    ];
    for (name, body) in cases {
        let source = format!("{header}def main :: Array<string> -> i32 = \\args ->\n    {body}\n");
        let module =
            analyze(&source).unwrap_or_else(|e| panic!("{name}: {}: {}", e.code, e.message));
        let _plat = tsuzuri::target::PlatformScope::enter(tsuzuri::target::Platform::new(Some(
            tsuzuri::target::Triple::X86_64WindowsMsvc,
        )));
        let ir = tsuzuri::llvm::emit(&module, tsuzuri::llvm::Entry::Console)
            .unwrap_or_else(|e| panic!("{name}: {}: {}", e.code, e.message));
        if name.starts_with("clone_") {
            // Slot 1 is AddRef; slot 2 is Release of the temporary.
            let addref = ir
                .find(", i64 1")
                .unwrap_or_else(|| panic!("{name}: missing AddRef slot 1:\n{ir}"));
            let release = ir[addref..]
                .find(", i64 2")
                .unwrap_or_else(|| panic!("{name}: missing Release slot 2 after AddRef:\n{ir}"));
            assert!(release > 0, "{name}");
        } else {
            assert!(
                ir.contains(", i64 0"),
                "{name}: missing QueryInterface slot 0:\n{ir}"
            );
            assert!(
                ir.contains(", i64 2"),
                "{name}: missing Release slot 2:\n{ir}"
            );
        }
    }
}
