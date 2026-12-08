use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use tsuzuri::bindgen::{BindgenCommand, MARKER, parse_command};
use tsuzuri::bindgen_winmd::{
    WinmdGenError, WinmdHeaderInfo, generate_winmd, validate_namespace_segments,
};
use tsuzuri::cache::Sha256;
use tsuzuri::winmd::{AttrParent, IUNKNOWN_IID, Metadata, SigType};

const FIXTURE_WINMD: &[u8] = include_bytes!("fixtures/winmd/Fixture.winmd");
const FIXTURE_API: &str = include_str!("fixtures/winmd/api.txt");
const FIXTURE_SHA256: &str = "abe05064e236e0bc91615f09b4bfdec65300455db0890f856f1f27599af273fb";

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("tsuzuri-w27-{label}-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn header_info() -> WinmdHeaderInfo<'static> {
    WinmdHeaderInfo {
        winmd_name: "Fixture.winmd",
        winmd_sha256: FIXTURE_SHA256,
        api_name: "api.txt",
        api_sha256: "0000000000000000000000000000000000000000000000000000000000000000",
    }
}

#[test]
fn reads_the_fixture_tables() {
    let mut hash = Sha256::new();
    hash.update(FIXTURE_WINMD);
    assert_eq!(hash.hex(), FIXTURE_SHA256);

    let md = Metadata::read(FIXTURE_WINMD).expect("valid Fixture.winmd");
    // Independent counts verified against System.Reflection.Metadata on Fixture.winmd.
    assert_eq!(md.type_defs.len(), 55);
    assert_eq!(md.method_defs.len(), 60);
    assert_eq!(md.fields.len(), 57);
    assert_eq!(md.params.len(), 88);
    assert_eq!(md.impl_maps.len(), 27);
    assert_eq!(md.class_layouts.len(), 6);
    assert_eq!(md.interface_impls.len(), 7);
}

#[test]
fn decodes_signatures_and_attributes() {
    let md = Metadata::read(FIXTURE_WINMD).unwrap();

    // Check GetWindowTextW signature & NativeArrayInfo(CountParamIndex = 2).
    let apis_row = md
        .find_type_def_by_full_name("Windows.Win32.UI.WindowsAndMessaging.Apis")
        .expect("Apis TypeDef");
    let get_window_text = md
        .type_def_method_range(apis_row)
        .unwrap()
        .find(|&row| md.string(md.method_def(row).unwrap().name).unwrap() == "GetWindowTextW")
        .expect("GetWindowTextW");
    let sig = md
        .decode_method_sig(md.method_def(get_window_text).unwrap().signature)
        .unwrap();
    assert_eq!(sig.ret, SigType::I4);
    assert_eq!(sig.params.len(), 3);
    let param2 = md
        .method_def_param_range(get_window_text)
        .unwrap()
        .find(|&p| md.param(p).unwrap().sequence == 2)
        .expect("param 2");
    let attrs = md.custom_attributes_for(AttrParent::param(param2)).unwrap();
    let arr = attrs
        .iter()
        .find(|a| a.name == "NativeArrayInfoAttribute")
        .expect("NativeArrayInfoAttribute");
    assert_eq!(
        arr.named_arg("CountParamIndex").and_then(|v| v.as_i64()),
        Some(2)
    );

    // Check HINSTANCE RAIIFree("FreeLibrary") and InvalidHandleValue(0).
    let hinst = md
        .find_type_def_by_full_name("Windows.Win32.Foundation.HINSTANCE")
        .expect("HINSTANCE");
    let hattrs = md
        .custom_attributes_for(AttrParent::type_def(hinst))
        .unwrap();
    assert_eq!(
        hattrs
            .iter()
            .find(|a| a.name == "RAIIFreeAttribute")
            .and_then(|a| a.fixed.first())
            .and_then(|v| v.as_str()),
        Some("FreeLibrary")
    );
    assert_eq!(
        hattrs
            .iter()
            .find(|a| a.name == "InvalidHandleValueAttribute")
            .and_then(|a| a.fixed.first())
            .and_then(|v| v.as_i64()),
        Some(0)
    );

    // Check IUnknown and ISample Guid attributes.
    let iunk = md
        .find_type_def_by_full_name("Windows.Win32.System.Com.IUnknown")
        .expect("IUnknown");
    let iunk_guid = md
        .custom_attributes_for(AttrParent::type_def(iunk))
        .unwrap()
        .iter()
        .find(|a| a.name == "GuidAttribute")
        .and_then(|a| a.guid_string());
    assert_eq!(iunk_guid.as_deref(), Some(IUNKNOWN_IID));

    let isample = md
        .find_type_def_by_full_name("Windows.Win32.System.Com.ISample")
        .expect("ISample");
    let isample_guid = md
        .custom_attributes_for(AttrParent::type_def(isample))
        .unwrap()
        .iter()
        .find(|a| a.name == "GuidAttribute")
        .and_then(|a| a.guid_string());
    assert_eq!(
        isample_guid.as_deref(),
        Some("11111111-2222-3333-4444-555555555555")
    );

    // Check AliasedCall EntryPoint in ImplMap.
    let aliased = md
        .type_def_method_range(apis_row)
        .unwrap()
        .find(|&row| md.string(md.method_def(row).unwrap().name).unwrap() == "AliasedCall")
        .expect("AliasedCall");
    let imp = md.impl_map_for_method(aliased).expect("ImplMap");
    assert_eq!(md.string(imp.import_name).unwrap(), "RealEntrySymbol");
}

#[test]
fn rejects_truncated_and_corrupted_input() {
    // Every prefix shorter than the full file must fail cleanly without panicking.
    for len in 0..FIXTURE_WINMD.len() {
        let truncated = &FIXTURE_WINMD[..len];
        let _ = Metadata::read(truncated);
    }
    // Corrupt PE header and BSJB signature.
    assert!(Metadata::read(b"not a pe file").is_err());
    let mut bad_bsjb = FIXTURE_WINMD.to_vec();
    let bsjb_pos = bad_bsjb
        .windows(4)
        .position(|w| w == b"BSJB")
        .expect("BSJB marker");
    bad_bsjb[bsjb_pos] = b'X';
    assert!(Metadata::read(&bad_bsjb).is_err());

    // Resolve the actual `#~` table stream offset from the BSJB metadata root and stream header,
    // then corrupt real row counts (`0x7FFF_FFFF` and `u32::MAX`) and assert clean Err rejection
    // without OOM or integer overflow.
    let bsjb_pos = FIXTURE_WINMD
        .windows(4)
        .position(|w| w == b"BSJB")
        .expect("BSJB marker");
    let tilde_name_pos = FIXTURE_WINMD[bsjb_pos..]
        .windows(4)
        .position(|w| w == b"#~\0\0")
        .expect("#~ stream header")
        + bsjb_pos;
    let stream_rel_offset = u32::from_le_bytes(
        FIXTURE_WINMD[tilde_name_pos - 8..tilde_name_pos - 4]
            .try_into()
            .unwrap(),
    ) as usize;
    let tilde_stream_pos = bsjb_pos + stream_rel_offset;
    for corrupt_count in [0x7FFF_FFFFu32, u32::MAX] {
        let mut bad_rows = FIXTURE_WINMD.to_vec();
        // `#~` table row counts begin 24 bytes after the stream start (after Valid + Sorted u64s).
        bad_rows[tilde_stream_pos + 24..tilde_stream_pos + 28]
            .copy_from_slice(&corrupt_count.to_le_bytes());
        assert!(
            Metadata::read(&bad_rows).is_err(),
            "corrupted row count 0x{corrupt_count:x} must be rejected"
        );
    }

    // Corrupt a `SupportedArchitectureAttribute` custom-attribute blob (length 8 -> length 3,
    // truncating its fixed `Architecture` argument) and confirm the reader returns `Err` instead
    // of silently dropping the attribute.
    let blob_name_pos = FIXTURE_WINMD[bsjb_pos..]
        .windows(6)
        .position(|w| w == b"#Blob\0")
        .expect("#Blob stream header")
        + bsjb_pos;
    let blob_rel_offset = u32::from_le_bytes(
        FIXTURE_WINMD[blob_name_pos - 8..blob_name_pos - 4]
            .try_into()
            .unwrap(),
    ) as usize;
    let blob_size = u32::from_le_bytes(
        FIXTURE_WINMD[blob_name_pos - 4..blob_name_pos]
            .try_into()
            .unwrap(),
    ) as usize;
    let blob_start = bsjb_pos + blob_rel_offset;
    let arch_blob = [0x08u8, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00];
    let rel_hit = FIXTURE_WINMD[blob_start..blob_start + blob_size]
        .windows(arch_blob.len())
        .position(|w| w == arch_blob)
        .expect("SupportedArchitecture(X64) blob in #Blob");
    let mut bad_attr = FIXTURE_WINMD.to_vec();
    bad_attr[blob_start + rel_hit] = 0x03; // prolog + 1 truncated byte
    let bad_md = Metadata::read(&bad_attr).expect("metadata tables still parse");
    assert!(
        generate_winmd(&bad_md, "ARCH_ONLY\n", &header_info()).is_err(),
        "truncated SupportedArchitectureAttribute blob must return an error"
    );

    // Unoptimized `#-` metadata stream (which permits FieldPtr/MethodPtr/ParamPtr indirection)
    // must be rejected cleanly instead of silently ignoring indirection tables.
    let mut unopt = FIXTURE_WINMD.to_vec();
    unopt[tilde_name_pos + 1] = b'-';
    assert!(
        Metadata::read(&unopt).is_err(),
        "unoptimized #- metadata stream must be rejected"
    );
}

#[test]
fn generates_the_fixture_modules_and_type_checks() {
    let md = Metadata::read(FIXTURE_WINMD).unwrap();
    let generated = generate_winmd(&md, FIXTURE_API, &header_info()).expect("generate");

    // Four namespaces produce four deterministic module paths, with `Com` escaped to `Com_`.
    let keys: Vec<&str> = generated.files.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        vec![
            "Foundation.tz",
            "Graphics/Gdi.tz",
            "System/Com_.tz",
            "UI/WindowsAndMessaging.tz",
        ]
    );

    let foundation = &generated.files["Foundation.tz"];
    assert!(foundation.starts_with(MARKER));
    assert!(foundation.contains("extern type copy HINSTANCE"));
    assert!(foundation.contains("record OwnedHINSTANCE { handle: HINSTANCE }"));
    assert!(foundation.contains("instance Drop<OwnedHINSTANCE>"));
    assert!(foundation.contains("extern type copy HWND"));
    assert!(foundation.contains("@c_layout\nrecord POINT { x: i32, y: i32 }"));
    assert!(foundation.contains("@link(\"kernel32\")\n@last_error\nextern \"FreeLibrary\" def free_library :: HINSTANCE -> i32 * i32u"));
    assert!(
        !foundation
            .lines()
            .any(|line| !line.starts_with("//") && line.contains("@trusted"))
    );

    let gdi = &generated.files["Graphics/Gdi.tz"];
    assert!(gdi.contains("extern type local HDC"));
    assert!(gdi.contains("@c_layout\nrecord MINIFONT { height: i32, face_name: [i16u; 8] }"));

    let com = &generated.files["System/Com_.tz"];
    assert!(!com.contains("extern interface IUnknown"));
    assert!(
        com.contains(
            "const CLSID_SampleCoclass: string = \"99999999-8888-7777-6666-555555555555\""
        )
    );
    assert!(com.contains(
        "extern interface ISample : Com.IUnknown \"11111111-2222-3333-4444-555555555555\" {"
    ));
    assert!(com.contains("    get_value :: ref mut i32 -> i32"));
    assert!(com.contains("    get_name :: unit -> Result<ZString, i32>"));
    assert!(com.contains("    open_child :: unit -> Result<ISample, i32>"));
    assert!(com.contains("    bind_object :: Com.Iid<Com.IUnknown> -> Result<Com.IUnknown, i32>"));
    assert!(com.contains(
        "extern interface ISampleChild : ISample \"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee\" {"
    ));
    assert!(com.contains("    get_value_2 :: ref mut i32 -> i32"));

    let wm = &generated.files["UI/WindowsAndMessaging.tz"];
    assert!(wm.contains("const WM_CLOSE: i32u = 16i32u"));
    assert!(wm.contains("const WM_DESTROY: i32u = 2i32u"));
    assert!(wm.contains("const SW_HIDE: i32u = 0i32u"));
    assert!(wm.contains("const SW_SHOW: i32u = 5i32u"));
    assert!(wm.contains("@c_layout(pack = 2)\nrecord PACKEDHEADER { kind: i16u, size: i32u }"));
    assert!(wm.contains(
        "@c_layout\nrecord NMHDR { hwnd_from: Maybe<Foundation.HWND>, id_from: i64u, code: i32u }"
    ));
    assert!(wm.contains("extern view def read_nmhdr :: ExternAddr -> NMHDR"));
    assert!(wm.contains("extern view def write_nmhdr :: ExternAddr -> ref NMHDR -> unit"));
    assert!(wm.contains("record WNDCLASSEXW { cb_size: i32u, lpfn_wnd_proc: FnPtr<(Foundation.HWND -> i32u -> i64u -> i64 -> i64)>, h_instance: Maybe<Foundation.HINSTANCE>, lpsz_class_name: Maybe<ref ZString> }"));
    assert!(
        wm.contains("@link(\"user32\")\nextern \"RealEntrySymbol\" def aliased_call :: i32 -> i32")
    );
    assert!(wm.contains("@link(\"user32\")\nextern \"PtInRect\" def pt_in_rect :: ref Foundation.RECT -> Foundation.POINT -> i32"));
    assert!(wm.contains("@link(\"user32\")\n@last_error\n@count(2, i32)\nextern \"GetWindowTextW\" def get_window_text_w :: Foundation.HWND -> ref mut [i16u] -> i32 * i32u"));
    assert!(wm.contains("@link(\"kernel32\")\n@last_error\nextern \"GetModuleHandleW\" def get_module_handle_w :: Maybe<ref ZString> -> Maybe<Foundation.HINSTANCE> * i32u"));
    assert!(wm.contains(
        "@link(\"user32\")\n@count(1, i32)\nextern \"SumSlice\" def sum_slice :: ref [i32] -> i32"
    ));

    // Verify expected W2002 skipped items and reasons.
    let skipped_map: BTreeMap<&str, &str> = generated
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(
        skipped_map.get("GetWindowTextA").copied(),
        Some("ANSI variant; use the W function")
    );
    assert_eq!(
        skipped_map.get("CreateFileW").copied(),
        Some("invalid handle value -1 is not representable")
    );
    assert_eq!(
        skipped_map.get("RawPtrApi").copied(),
        Some("pointer without a length")
    );
    assert_eq!(
        skipped_map.get("SAMPLE_TEXT").copied(),
        Some("string constant")
    );
    assert_eq!(
        skipped_map.get("SAMPLE_UNION").copied(),
        Some("union (no union layout in Tsuzuri)")
    );
    assert_eq!(
        skipped_map.get("ARCH_ONLY").copied(),
        Some("architecture-specific layout")
    );

    // Every generated module must type-check together inside a real Tsuzuri project.
    let project_dir = scratch_dir("typecheck");
    let win32_dir = project_dir.join("Win32");
    for (rel, text) in &generated.files {
        let path = win32_dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
    }
    fs::write(
        project_dir.join("Main.tz"),
        "def main :: unit -> i32 = \\() ->\n    let _ = Win32::UI::WindowsAndMessaging.WM_CLOSE\n    let _ = Win32::System::Com_.CLSID_SampleCoclass\n    0i32\n",
    )
    .unwrap();
    let project = tsuzuri::driver::Project::load(&project_dir).expect("load project");
    let result = project.analyze();
    let _ = fs::remove_dir_all(&project_dir);
    if let Err(err) = result {
        panic!(
            "generated Win32 modules failed type check: [{}] {}",
            err.code, err.message
        );
    }
}

#[test]
fn generation_is_deterministic_across_runs_and_api_order() {
    let md = Metadata::read(FIXTURE_WINMD).unwrap();
    let first = generate_winmd(&md, FIXTURE_API, &header_info()).unwrap();
    let second = generate_winmd(&md, FIXTURE_API, &header_info()).unwrap();
    assert_eq!(first, second);

    let mut reversed_lines: Vec<&str> = FIXTURE_API.lines().collect();
    reversed_lines.reverse();
    let reversed_text = reversed_lines.join("\n");
    let third = generate_winmd(&md, &reversed_text, &header_info()).unwrap();
    assert_eq!(first.files, third.files);
    assert_eq!(first.skipped, third.skipped);
}

#[test]
fn closure_expands_referenced_types_without_pulling_constants() {
    let md = Metadata::read(FIXTURE_WINMD).unwrap();
    let generated = generate_winmd(&md, "PtInRect\n", &header_info()).unwrap();
    let foundation = &generated.files["Foundation.tz"];
    assert!(foundation.contains("record POINT"));
    assert!(foundation.contains("record RECT"));
    let wm = &generated.files["UI/WindowsAndMessaging.tz"];
    assert!(wm.contains("def pt_in_rect"));
    // Constants are not pulled in automatically.
    assert!(!wm.contains("WM_CLOSE"));
    assert!(!wm.contains("WM_DESTROY"));

    let unknown = generate_winmd(&md, "NoSuchWin32Api\n", &header_info()).unwrap_err();
    assert!(matches!(unknown, WinmdGenError::UnknownApi { line: 1, .. }));
}

#[test]
fn rejects_bad_winmd_cli_arguments() {
    let os = |items: &[&str]| {
        items
            .iter()
            .map(std::ffi::OsString::from)
            .collect::<Vec<_>>()
    };
    assert!(matches!(
        parse_command(&os(&[
            "--winmd", "a.winmd", "--api", "api.txt", "-o", "out"
        ])),
        Ok(BindgenCommand::Winmd(_))
    ));
    // Missing required flags or incompatible header flags.
    for bad in [
        &["--winmd", "a.winmd", "-o", "out"][..],
        &["--winmd", "a.winmd", "--api", "api.txt"][..],
        &[
            "--winmd", "a.winmd", "--api", "api.txt", "-o", "out", "header.h",
        ][..],
        &[
            "--winmd",
            "a.winmd",
            "--api",
            "api.txt",
            "-o",
            "out",
            "--include-dir",
            "inc",
        ][..],
        &[
            "--winmd", "a.winmd", "--api", "api.txt", "-o", "out", "--buffer", "f:p:n",
        ][..],
        &[
            "--winmd",
            "a.winmd",
            "--api",
            "api.txt",
            "-o",
            "out",
            "--consume",
            "f:h",
        ][..],
        &[
            "--winmd",
            "a.winmd",
            "--api",
            "api.txt",
            "-o",
            "out",
            "--nonnull",
            "f:h",
        ][..],
        &["header.h", "--api", "api.txt", "-o", "Out.tz"][..],
    ] {
        assert!(
            parse_command(&os(bad)).is_err(),
            "expected error for {bad:?}"
        );
    }
}

#[test]
fn cli_protects_hand_written_files_and_prunes_stale_generated_files() {
    let dir = scratch_dir("cli");
    let winmd_path = dir.join("Fixture.winmd");
    let api_path = dir.join("api.txt");
    let out_dir = dir.join("Win32");
    fs::write(&winmd_path, FIXTURE_WINMD).unwrap();
    fs::write(&api_path, FIXTURE_API).unwrap();

    let exe = Path::new(env!("CARGO_BIN_EXE_tsuzuri"));

    // 1. Hand-written file without MARKER blocks overwriting with E2003.
    fs::create_dir_all(&out_dir).unwrap();
    let hand_written = out_dir.join("Foundation.tz");
    fs::write(&hand_written, "// hand-written code\ndef x :: i64 = 1\n").unwrap();
    let blocked = Command::new(exe)
        .args([
            "bindgen",
            "--winmd",
            winmd_path.to_str().unwrap(),
            "--api",
            api_path.to_str().unwrap(),
            "-o",
            out_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!blocked.status.success());
    let stderr = String::from_utf8_lossy(&blocked.stderr);
    assert!(stderr.contains("E2003"), "expected E2003, got:\n{stderr}");
    // Hand-written file remains untouched.
    assert_eq!(
        fs::read_to_string(&hand_written).unwrap(),
        "// hand-written code\ndef x :: i64 = 1\n"
    );

    // 2. Remove hand-written file and run bindgen; all 4 modules are created.
    fs::remove_file(&hand_written).unwrap();
    let ok = Command::new(exe)
        .args([
            "bindgen",
            "--winmd",
            winmd_path.to_str().unwrap(),
            "--api",
            api_path.to_str().unwrap(),
            "-o",
            out_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "bindgen failed:\n{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert!(out_dir.join("Foundation.tz").is_file());
    assert!(out_dir.join("Graphics").join("Gdi.tz").is_file());
    assert!(out_dir.join("System").join("Com_.tz").is_file());
    assert!(out_dir.join("UI").join("WindowsAndMessaging.tz").is_file());

    // 3. Narrow the API list to PtInRect only: stale generated files (Gdi.tz, Com_.tz) are removed,
    //    while unrelated hand-written files in the same directory are preserved.
    let helper = out_dir.join("CustomHelper.tz");
    fs::write(&helper, "// user helper\ndef helper :: i64 = 7\n").unwrap();
    fs::write(&api_path, "PtInRect\n").unwrap();
    let narrowed = Command::new(exe)
        .args([
            "bindgen",
            "--winmd",
            winmd_path.to_str().unwrap(),
            "--api",
            api_path.to_str().unwrap(),
            "-o",
            out_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(narrowed.status.success());
    assert!(out_dir.join("Foundation.tz").is_file());
    assert!(out_dir.join("UI").join("WindowsAndMessaging.tz").is_file());
    assert!(!out_dir.join("Graphics").join("Gdi.tz").exists());
    assert!(!out_dir.join("System").join("Com_.tz").exists());
    assert!(helper.is_file());

    // 4. Case-insensitive alias preservation: an existing marked lowercase `foundation.tz` must
    //    survive regeneration on case-insensitive filesystems (Windows / macOS) without being pruned.
    let ci_dir = dir.join("Win32Case");
    fs::create_dir_all(&ci_dir).unwrap();
    let lower_file = ci_dir.join("foundation.tz");
    fs::write(&lower_file, format!("{MARKER}\n// stale copy\n")).unwrap();
    let ci_run = Command::new(exe)
        .args([
            "bindgen",
            "--winmd",
            winmd_path.to_str().unwrap(),
            "--api",
            api_path.to_str().unwrap(),
            "-o",
            ci_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        ci_run.status.success(),
        "case-alias bindgen failed:\n{}",
        String::from_utf8_lossy(&ci_run.stderr)
    );
    assert!(
        ci_dir.join("Foundation.tz").is_file(),
        "Foundation.tz must exist after updating a lowercase alias"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rejects_unsafe_namespaces_collisions_explicit_sizes_and_unmapped_arrays() {
    // Path traversal / Windows drive injection in metadata namespaces is rejected.
    for bad in [
        "Windows.Win32.C:\\victim\\Injected",
        "Windows.Win32...Escape",
        "Windows.Win32.A/B",
        "Windows.Win32.A:B",
    ] {
        assert!(
            matches!(
                validate_namespace_segments(bad),
                Err(WinmdGenError::Unreadable(_))
            ),
            "expected Unreadable for namespace '{bad}'"
        );
    }

    let md = Metadata::read(FIXTURE_WINMD).unwrap();
    // Foreign attribute namespace (`Other.ConstAttribute`), explicit ClassSize, unsupported
    // packing size (>16), overlong fixed buffer (>1024), unhandled NativeArrayInfo (`CountConst`),
    // COM array parameters, COM method-level SupportedArchitecture, COM [In, Out] parameters,
    // handle-returning callbacks, reserved/prefixed entry points, and invalid @link library names
    // must all be skipped safely; thread-local handles borrow on non-consuming calls and consume
    // on release calls.
    let edge_api = concat!(
        "ForeignConstPwstr\n",
        "FixedCountArrayApi\n",
        "EXPLICIT_SIZE_STRUCT\n",
        "PACK32_STRUCT\n",
        "HUGE_ARRAY_STRUCT\n",
        "IArrayMethod\n",
        "IArchMethod\n",
        "IInOutMethod\n",
        "IDcReader\n",
        "HANDLE_RET_CB\n",
        "UseHandleRetCb\n",
        "InjectedLinkLib\n",
        "ReservedEntryApi\n",
        "PrefixEntryApi\n",
        "GetDeviceCaps\n",
        "ReleaseDC\n",
        "DeleteDC\n",
    );
    let generated = generate_winmd(&md, edge_api, &header_info()).expect("generate edge cases");
    let skipped: BTreeMap<&str, &str> = generated
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(
        skipped.get("ForeignConstPwstr").copied(),
        Some("pointer without a length")
    );
    assert_eq!(
        skipped.get("FixedCountArrayApi").copied(),
        Some("unsupported NativeArrayInfo array parameter")
    );
    assert_eq!(
        skipped.get("EXPLICIT_SIZE_STRUCT").copied(),
        Some("explicit class size layout is not supported")
    );
    assert_eq!(
        skipped.get("PACK32_STRUCT").copied(),
        Some("unsupported struct packing size")
    );
    // A45 raised the fixed-array limit to 64 KiB, so `ushort items[1025]` (2,050 B) is emitted.
    assert!(
        !skipped.contains_key("HUGE_ARRAY_STRUCT"),
        "expected HUGE_ARRAY_STRUCT (2,050 B <= 64 KiB) to be emitted under A45, got {skipped:?}"
    );
    assert!(
        generated
            .files
            .values()
            .any(|text| text.contains("items: [i16u; 1025]")),
        "expected items: [i16u; 1025] in generated output"
    );
    assert!(
        skipped
            .get("IArrayMethod")
            .is_some_and(|r| r.contains("array parameter")),
        "expected IArrayMethod to be skipped, got {skipped:?}"
    );
    assert!(
        skipped
            .get("IArchMethod")
            .is_some_and(|r| r.contains("architecture-specific layout")),
        "expected IArchMethod to be skipped, got {skipped:?}"
    );
    assert!(
        skipped.contains_key("IInOutMethod"),
        "expected IInOutMethod ([In, Out] ref ISample) to be skipped, got {skipped:?}"
    );
    assert_eq!(
        skipped.get("HANDLE_RET_CB").copied(),
        Some("handle return in callback is not supported")
    );
    assert_eq!(
        skipped.get("InjectedLinkLib").copied(),
        Some("invalid import library name")
    );
    assert_eq!(
        skipped.get("ReservedEntryApi").copied(),
        Some("symbol is reserved by the Tsuzuri runtime")
    );
    assert_eq!(
        skipped.get("PrefixEntryApi").copied(),
        Some("symbol uses the reserved tz_, tsuzuri, or __ prefix")
    );
    for text in generated.files.values() {
        assert!(!text.contains("def foreign_const_pwstr"));
        assert!(!text.contains("def fixed_count_array_api"));
        assert!(!text.contains("record EXPLICITSIZESTRUCT"));
        assert!(!text.contains("record PACK32STRUCT"));
        assert!(!text.contains("extern interface IArrayMethod"));
        assert!(!text.contains("extern interface IArchMethod"));
        assert!(!text.contains("extern interface IInOutMethod"));
        assert!(!text.contains("type HANDLE_RET_CB"));
        assert!(!text.contains("def use_handle_ret_cb"));
        assert!(!text.contains("def injected_link_lib"));
        assert!(!text.contains("def reserved_entry_api"));
        assert!(!text.contains("def prefix_entry_api"));
        assert!(
            text.lines()
                .filter(|line| !line.starts_with("//"))
                .all(|line| !line.contains("@trusted") && !line.contains(".dll"))
        );
    }

    // Thread-local handles borrow (`ref Graphics::Gdi.HDC`) on non-consuming APIs and COM
    // methods, and consume (`Graphics::Gdi.HDC`) on release APIs (`ReleaseDC`, `DeleteDC`).
    let edge_mod = &generated.files["EdgeCases.tz"];
    assert!(
        edge_mod.contains(
            "extern \"GetDeviceCaps\" def get_device_caps :: ref Graphics::Gdi.HDC -> i32 -> i32"
        ),
        "expected borrowed HDC in GetDeviceCaps:\n{edge_mod}"
    );
    assert!(
        edge_mod.contains("extern \"ReleaseDC\" def release_dc :: Maybe<Foundation.HWND> -> Graphics::Gdi.HDC -> i32"),
        "expected consuming HDC in ReleaseDC:\n{edge_mod}"
    );
    assert!(
        edge_mod.contains("extern \"DeleteDC\" def delete_dc :: Graphics::Gdi.HDC -> i32"),
        "expected consuming HDC in DeleteDC:\n{edge_mod}"
    );
    let com_mod = &generated.files["System/Com_.tz"];
    assert!(
        com_mod.contains("    probe :: ref Graphics::Gdi.HDC -> i32"),
        "expected borrowed HDC in COM method IDcReader.probe:\n{com_mod}"
    );

    // Every emitted edge-case module must type-check together, including calling GetDeviceCaps
    // twice on a borrowed `HDC` before consuming it via `ReleaseDC`.
    let project_dir = scratch_dir("edge_typecheck");
    let win32_dir = project_dir.join("Win32");
    for (rel, text) in &generated.files {
        let path = win32_dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
    }
    fs::write(
        project_dir.join("Main.tz"),
        "def use_dc :: Win32::Graphics::Gdi.HDC -> i32 = \\hdc ->\n    let a = Win32::EdgeCases.get_device_caps (ref hdc) 8i32\n    let b = Win32::EdgeCases.get_device_caps (ref hdc) 12i32\n    let _ = Win32::EdgeCases.release_dc Maybe.None hdc\n    a + b\n\ndef main :: unit -> i32 = \\() -> 0i32\n",
    )
    .unwrap();
    let project = tsuzuri::driver::Project::load(&project_dir).expect("load edge project");
    let result = project.analyze();
    let _ = fs::remove_dir_all(&project_dir);
    if let Err(err) = result {
        panic!(
            "edge-case Win32 modules failed type check: [{}] {}",
            err.code, err.message
        );
    }

    // Distinct namespaces normalizing to the same module path (`FooBar` vs `Foo_Bar`) are rejected.
    let collide = generate_winmd(&md, "COLLIDE_A\nCOLLIDE_B\n", &header_info()).unwrap_err();
    assert!(
        matches!(collide, WinmdGenError::AmbiguousModule(_)),
        "expected AmbiguousModule, got {collide:?}"
    );
}

#[test]
fn trusted_dependency_suppresses_w1010_and_rejects_transitive_trusted() {
    let dir = scratch_dir("trusted_dep");
    let app = dir.join("app");
    let trusted_dep = dir.join("trusted_dep");
    let plain_dep = dir.join("plain_dep");
    let leaf_dep = dir.join("leaf_dep");
    for p in [&app, &trusted_dep, &plain_dep, &leaf_dep] {
        fs::create_dir_all(p).unwrap();
    }

    // Leaf dependency declares an untrusted extern function.
    fs::write(
        leaf_dep.join("Tsuzuri.toml"),
        "[package]\nname = \"leaf-dep\"\nversion = \"0.1.0\"\nnamespace = \"LeafDep\"\n",
    )
    .unwrap();
    fs::write(
        leaf_dep.join("Api.tz"),
        "extern \"leaf_fn\" def leaf_fn :: i32 -> i32\ndef call_leaf :: i32 -> i32 = \\x -> leaf_fn x\n",
    )
    .unwrap();

    // Direct dependency 1 (marked trusted = true by root): untrusted extern def, extern view, and extern interface.
    fs::write(
        trusted_dep.join("Tsuzuri.toml"),
        "[package]\nname = \"trusted-dep\"\nversion = \"0.1.0\"\nnamespace = \"TrustedDep\"\n\n[dependencies]\nleaf-dep = { path = \"../leaf_dep\" }\n",
    )
    .unwrap();
    fs::write(
        trusted_dep.join("Api.tz"),
        "@c_layout\nrecord Boxed { x: i32 }\nextern \"dep_fn\" def dep_fn :: i32 -> i32\nextern view def read_boxed :: ExternAddr -> Boxed\nextern interface IDep : Com.IUnknown \"11111111-2222-3333-4444-555555555555\" {\n    ping :: unit -> i32\n}\ndef call_dep :: i32 -> i32 = \\x -> dep_fn x + LeafDep::Api.call_leaf x\ndef use_view :: ExternAddr -> i32 = \\addr -> (read_boxed addr).x\ndef use_iface :: unit -> i32 = \\() ->\n    match Com.create \"11111111-2222-3333-4444-555555555555\" 1i32u with\n    | Result.Ok (i: IDep) -> IDep.ping (ref i)\n    | Result.Error hr -> hr\n",
    )
    .unwrap();

    // Direct dependency 2 (NOT marked trusted): untrusted extern def.
    fs::write(
        plain_dep.join("Tsuzuri.toml"),
        "[package]\nname = \"plain-dep\"\nversion = \"0.1.0\"\nnamespace = \"PlainDep\"\n",
    )
    .unwrap();
    fs::write(
        plain_dep.join("Api.tz"),
        "extern \"plain_fn\" def plain_fn :: i32 -> i32\ndef call_plain :: i32 -> i32 = \\x -> plain_fn x\n",
    )
    .unwrap();

    // Root package marks trusted_dep with `trusted = true`, leaves plain_dep unmarked, and also has its own untrusted extern.
    fs::write(
        app.join("Tsuzuri.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\ntrusted-dep = { path = \"../trusted_dep\", trusted = true }\nplain-dep = { path = \"../plain_dep\" }\n",
    )
    .unwrap();
    fs::write(
        app.join("Main.tz"),
        "extern \"root_fn\" def root_fn :: i32 -> i32\ndef main :: unit -> i32 = \\() ->\n    let a = TrustedDep::Api.call_dep 1i32\n    let b = PlainDep::Api.call_plain 2i32\n    let c = match ExternAddr.of_i64 16i64 with | Maybe.Some addr -> TrustedDep::Api.use_view addr | Maybe.None -> 0i32\n    let d = TrustedDep::Api.use_iface ()\n    a + b + c + d + root_fn 3i32\n",
    )
    .unwrap();

    let exe = Path::new(env!("CARGO_BIN_EXE_tsuzuri"));

    // 1. `tsuzuri audit` text report: trusted-dep externs show `trusted (dependency)` and emit no W1010;
    //    root, plain-dep, and transitive leaf-dep remain untrusted (3 W1010 warnings).
    let audit_text = Command::new(exe)
        .args(["audit", app.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        audit_text.status.success(),
        "audit failed:\n{}",
        String::from_utf8_lossy(&audit_text.stderr)
    );
    let stdout = String::from_utf8_lossy(&audit_text.stdout);
    let stderr = String::from_utf8_lossy(&audit_text.stderr);
    assert!(
        stdout.contains("dep_fn") && stdout.contains("trusted (dependency)"),
        "expected 'trusted (dependency)' in text report:\n{stdout}"
    );
    assert!(
        stdout.contains("summary: used=ffi denied=0 untrusted_externs=3"),
        "expected untrusted_externs=3:\n{stdout}"
    );
    assert!(!stderr.contains("extern function 'dep_fn'"));
    assert!(stderr.contains("extern function 'root_fn'"));
    assert!(stderr.contains("extern function 'plain_fn'"));
    assert!(stderr.contains("extern function 'leaf_fn'"));

    // 2. `tsuzuri audit --json`: trusted-dep rows have `"trusted":"dependency"`, others `false`.
    let audit_json = Command::new(exe)
        .args(["audit", "--json", app.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(audit_json.status.success());
    let json_out = String::from_utf8_lossy(&audit_json.stdout);
    assert!(
        json_out.contains("\"name\":\"dep_fn\"") && json_out.contains("\"trusted\":\"dependency\""),
        "expected '\"trusted\":\"dependency\"' in JSON:\n{json_out}"
    );
    assert!(
        json_out.contains("\"name\":\"read_boxed\"")
            && json_out.contains("\"trusted\":\"dependency\""),
        "expected extern view trusted by dependency in JSON:\n{json_out}"
    );
    assert!(
        json_out.contains("\"name\":\"IDep\"") && json_out.contains("\"trusted\":\"dependency\""),
        "expected extern interface trusted by dependency in JSON:\n{json_out}"
    );
    assert!(
        json_out.contains("\"untrusted_externs\":3"),
        "expected untrusted_externs=3 in JSON:\n{json_out}"
    );

    // 3. `--warn untrusted-extern` still checks only root declarations (unchanged).
    let check_warn = Command::new(exe)
        .args(["check", "--warn", "untrusted-extern", app.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(check_warn.status.success());
    let warn_err = String::from_utf8_lossy(&check_warn.stderr);
    assert!(warn_err.contains("root_fn"));
    assert!(!warn_err.contains("dep_fn"));
    assert!(!warn_err.contains("plain_fn"));

    // 4. A non-root dependency setting `trusted = true` is rejected with E2000.
    fs::write(
        trusted_dep.join("Tsuzuri.toml"),
        "[package]\nname = \"trusted-dep\"\nversion = \"0.1.0\"\nnamespace = \"TrustedDep\"\n\n[dependencies]\nleaf-dep = { path = \"../leaf_dep\", trusted = true }\n",
    )
    .unwrap();
    let rejected = Command::new(exe)
        .args(["check", app.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    let rej_err = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        rej_err.contains("E2000") && rej_err.contains("trusted = true"),
        "expected E2000 for transitive trusted = true, got:\n{rej_err}"
    );

    // 5. Git and registry dependencies also accept `trusted = true` in manifest parsing.
    let manifest_text = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nwin32 = { git = \"https://example.org/win32.git\", rev = \"0123456789abcdef0123456789abcdef01234567\", trusted = true, capabilities = [\"ffi\"] }\nreg = { version = \"1.0.0\", trusted = true }\n";
    let parsed = tsuzuri::package::parse_manifest(manifest_text, 0).expect("parse manifest");
    assert!(parsed.dependencies["win32"].trusted);
    assert!(parsed.dependencies["reg"].trusted);

    let _ = fs::remove_dir_all(&dir);
}
