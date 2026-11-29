//! M16: the signing keys of `[macos]`, the arguments of `codesign`, the conflict of an ad-hoc signature
//! with the hardened runtime, what `tsuzuri notarize` reads from codesign and notarytool, and the runtime's
//! memory mappings. Everything but the last test runs on every host; that one drives
//! `submit_and_staple` with a fake `notarytool` and `stapler` on macOS, where `ditto` is.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use tsuzuri::app_bundle::{
    DISABLE_LIBRARY_VALIDATION, SignPlan, codesign_args, path_argument, signing_conflict,
};
// The tests of the code inside frameworks build their layouts with symbolic links (Unix only).
#[cfg(unix)]
use tsuzuri::app_bundle::{NestedCodeError, nested_code};
use tsuzuri::diagnostic_kinds::DiagnosticKind;
use tsuzuri::notarize::{MAX_ISSUES, Missing, issues, readiness, submission, unsuitable};
use tsuzuri::package::{MACOS_TIMESTAMP_NEEDS_IDENTITY, MacosSettings, parse_manifest};
use tsuzuri::plist::{Dictionary, Key, Value};

const PACKAGE: &str = "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n";

fn macos(section: &str) -> Result<MacosSettings, tsuzuri::diagnostic::Diagnostic> {
    parse_manifest(&format!("{PACKAGE}[macos]\n{section}\n"), 4).map(|manifest| manifest.macos)
}

#[test]
fn macos_signing_keys_parse() {
    let all = macos(
        "bundle_id = \"dev.example.probe\"\nsign_identity = \"Developer ID Application: Example Corp (ABCDE12345)\"\nentitlements = \"app.entitlements\"\nhardened_runtime = true\ntimestamp = true",
    )
    .unwrap();
    assert_eq!(
        all.sign_identity.as_deref(),
        Some("Developer ID Application: Example Corp (ABCDE12345)")
    );
    assert_eq!(
        all.entitlements.as_deref(),
        Some(Path::new("app.entitlements"))
    );
    assert_eq!(all.hardened_runtime, Some(true));
    assert_eq!(all.timestamp, Some(true));
    // Left out, they stay unset: nothing is filled in from the identity (D5).
    let none = macos("bundle_id = \"dev.example.probe\"").unwrap();
    assert_eq!(
        (
            none.sign_identity,
            none.entitlements,
            none.hardened_runtime,
            none.timestamp
        ),
        (None, None, None, None)
    );
    for good in [
        "sign_identity = \"-\"",
        "sign_identity = \"0123456789ABCDEF0123456789ABCDEF01234567\"",
        "sign_identity = \"Name with \\\"quotes\\\" and (parentheses)\"",
        "hardened_runtime = false",
        "timestamp = false",
        "timestamp = false\nsign_identity = \"-\"",
        "sign_identity = \"-\"\nhardened_runtime = true\nentitlements = \"a/b.plist\"",
        // The order of the keys does not matter: the check runs after the section.
        "timestamp = true\nsign_identity = \"Developer ID Application: X (Y)\"",
    ] {
        macos(good).unwrap_or_else(|error| panic!("{good}: {}", error.message));
    }
    const IDENTITY: &str = "sign_identity must be nonempty and must not contain control characters";
    const PATHS: &str = "macos paths must be nonempty relative paths";
    for (text, message, at) in [
        ("sign_identity = \"\"", IDENTITY, "\"\""),
        ("sign_identity = \"a\\tb\"", IDENTITY, "\"a\\tb\""),
        ("entitlements = \"\"", PATHS, "\"\""),
        (
            "entitlements = \"/etc/app.entitlements\"",
            PATHS,
            "\"/etc/app.entitlements\"",
        ),
        ("entitlements = \"a/..\"", PATHS, "\"a/..\""),
        (
            "hardened_runtime = \"true\"",
            "hardened_runtime must be true or false",
            "\"",
        ),
        (
            "hardened_runtime = 1",
            "hardened_runtime must be true or false",
            "1",
        ),
        ("timestamp = yes", "timestamp must be true or false", "y"),
        ("timestamp = true", MACOS_TIMESTAMP_NEEDS_IDENTITY, "true"),
        (
            "timestamp = true\nsign_identity = \"-\"",
            MACOS_TIMESTAMP_NEEDS_IDENTITY,
            "true",
        ),
        (
            "sign_identity = \"-\"\ntimestamp = true",
            MACOS_TIMESTAMP_NEEDS_IDENTITY,
            "true",
        ),
    ] {
        let source = format!("{PACKAGE}[macos]\n{text}\n");
        let error = parse_manifest(&source, 4).unwrap_err();
        assert_eq!(error.code, "E0002", "{text}: {}", error.message);
        assert_eq!(error.kind, Some("invalid_macos_setting"), "{text}");
        assert_eq!(error.message, message, "{text}");
        assert_eq!(error.span.source, Some(4), "{text}");
        assert_eq!(&source[error.span.start..error.span.end], at, "{text}");
    }
    let unknown = macos("signing_identity = \"-\"").unwrap_err();
    assert_eq!(unknown.kind, Some("unknown_manifest_key"));
    assert_eq!(
        unknown.message,
        "unknown macos key; expected min_version, bundle_id, name, version, build, icon, resources, embed, info_plist, category, ui_element, sign_identity, entitlements, hardened_runtime, or timestamp"
    );
    let repeated = macos("hardened_runtime = true\nhardened_runtime = true").unwrap_err();
    assert_eq!(repeated.kind, Some("duplicate_manifest_key"));
}

fn strings(arguments: &[OsString]) -> Vec<&str> {
    arguments
        .iter()
        .map(|argument| argument.to_str().unwrap())
        .collect()
}

#[test]
fn codesign_args_follow_the_plan() {
    let bundle = Path::new("/tmp/out/Probe.app");
    let nested = Path::new("/tmp/out/Probe.app/Contents/Frameworks/libfoo.dylib");
    // Ad hoc: M15's arguments, for the bundle and for the code inside it.
    let ad_hoc = SignPlan::ad_hoc();
    assert_eq!(
        strings(&codesign_args(&ad_hoc, bundle, true)),
        ["--force", "--sign", "-", "/tmp/out/Probe.app"]
    );
    assert_eq!(
        strings(&codesign_args(&ad_hoc, nested, false)),
        ["--force", "--sign", "-", nested.to_str().unwrap()]
    );
    // The plan of a manifest without signing keys is that ad-hoc plan.
    let settings = MacosSettings::default();
    assert_eq!(SignPlan::of(&settings, Path::new("/p")), ad_hoc);
    // A Developer ID with everything: one argument for the identity, whatever it holds; the entitlements
    // only on the bundle.
    let settings = MacosSettings {
        sign_identity: Some("Developer ID Application: Example \"Corp\" (ABCDE12345)".into()),
        entitlements: Some(PathBuf::from("signing/app.entitlements")),
        hardened_runtime: Some(true),
        timestamp: Some(true),
        ..MacosSettings::default()
    };
    let plan = SignPlan::of(&settings, Path::new("/projects/probe"));
    // The entitlements are the manifest's path under the package root (joined with the host's separator).
    let entitlements = Path::new("/projects/probe").join("signing/app.entitlements");
    assert_eq!(
        plan,
        SignPlan {
            identity: "Developer ID Application: Example \"Corp\" (ABCDE12345)".into(),
            entitlements: Some(entitlements.clone()),
            hardened_runtime: true,
            timestamp: true,
        }
    );
    assert_eq!(
        strings(&codesign_args(&plan, bundle, true)),
        [
            "--force",
            "--sign",
            "Developer ID Application: Example \"Corp\" (ABCDE12345)",
            "--options",
            "runtime",
            "--timestamp",
            "--entitlements",
            entitlements.to_str().unwrap(),
            "/tmp/out/Probe.app",
        ]
    );
    assert_eq!(
        strings(&codesign_args(&plan, nested, false)),
        [
            "--force",
            "--sign",
            "Developer ID Application: Example \"Corp\" (ABCDE12345)",
            "--options",
            "runtime",
            "--timestamp",
            nested.to_str().unwrap(),
        ]
    );
    // The hardened runtime alone stays ad hoc and adds only its option (G1).
    let runtime = SignPlan {
        hardened_runtime: true,
        ..SignPlan::ad_hoc()
    };
    assert_eq!(
        strings(&codesign_args(&runtime, bundle, true)),
        [
            "--force",
            "--sign",
            "-",
            "--options",
            "runtime",
            "/tmp/out/Probe.app"
        ]
    );
    assert!(
        !codesign_args(&plan, bundle, true)
            .iter()
            .any(|argument| argument == "--deep")
    );
    // A Developer ID without `timestamp = true` turns the timestamp off explicitly: what codesign does
    // without either option depends on the system and the identity.
    let untimestamped = SignPlan {
        timestamp: false,
        entitlements: None,
        ..plan.clone()
    };
    assert_eq!(
        strings(&codesign_args(&untimestamped, nested, false)),
        [
            "--force",
            "--sign",
            "Developer ID Application: Example \"Corp\" (ABCDE12345)",
            "--options",
            "runtime",
            "--timestamp=none",
            nested.to_str().unwrap(),
        ]
    );
    let plain_identity = SignPlan {
        identity: "ABCDEF0123456789ABCDEF0123456789ABCDEF01".into(),
        ..SignPlan::ad_hoc()
    };
    assert_eq!(
        strings(&codesign_args(&plain_identity, bundle, true)),
        [
            "--force",
            "--sign",
            "ABCDEF0123456789ABCDEF0123456789ABCDEF01",
            "--timestamp=none",
            "/tmp/out/Probe.app"
        ]
    );
    // No path reaches codesign as an option: a relative one that starts with `-` gets `./`.
    let dashed = SignPlan {
        entitlements: Some(PathBuf::from("-app.entitlements")),
        ..SignPlan::ad_hoc()
    };
    let arguments = codesign_args(&dashed, Path::new("-Probe.app"), true);
    let arguments = strings(&arguments);
    assert_eq!(arguments[..3], ["--force", "--sign", "-"]);
    assert_eq!(arguments[3], "--entitlements");
    assert_eq!(
        Path::new(arguments[4]),
        Path::new(".").join("-app.entitlements")
    );
    assert_eq!(Path::new(arguments[5]), Path::new(".").join("-Probe.app"));
    assert_eq!(
        path_argument(Path::new("Probe.app")),
        OsStr::new("Probe.app")
    );
    assert_eq!(path_argument(Path::new("a/-b.app")), OsStr::new("a/-b.app"));
}

/// The code inside an embedded framework is listed deepest first; the framework's own executable, the
/// symbolic links and the files that are not Mach-O are not. (Unix only: the layout needs the links.)
#[cfg(unix)]
#[test]
fn nested_code_is_listed_deepest_first() {
    use std::fs;
    let root = std::env::temp_dir().join(format!("tsuzuri-m16-nested-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let outer = root.join("Outer.framework");
    let mach_o = [0xcfu8, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1];
    let write = |relative: &str, bytes: &[u8]| {
        let path = outer.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    };
    write("Versions/A/Outer", &mach_o);
    write("Versions/A/Resources/Info.plist", b"<plist/>");
    write(
        "Versions/A/Resources/Images.bundle/Contents/Resources/a.png",
        b"png",
    );
    write("Versions/A/Libraries/libhelper.dylib", &mach_o);
    write("Versions/A/Libraries/notes.txt", b"notes");
    // A Java class file starts with 0xCAFEBABE like a fat Mach-O file: it is a resource, not code.
    write(
        "Versions/A/Resources/Java/Main.class",
        &[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 52, 0, 0x1d],
    );
    write(
        "Versions/A/Libraries/libfat.dylib",
        &[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 2, 0, 0],
    );
    write(
        "Versions/A/Frameworks/Inner.framework/Versions/B/Inner",
        &mach_o,
    );
    write(
        "Versions/A/Frameworks/Inner.framework/Versions/B/Helpers/tool",
        &mach_o,
    );
    write("Versions/A/Frameworks/Shallow.framework/Shallow", &mach_o);
    {
        std::os::unix::fs::symlink("A", outer.join("Versions/Current")).unwrap();
        std::os::unix::fs::symlink(
            "B",
            outer.join("Versions/A/Frameworks/Inner.framework/Versions/Current"),
        )
        .unwrap();
        std::os::unix::fs::symlink("Versions/Current/Outer", outer.join("Outer")).unwrap();
        std::os::unix::fs::symlink(
            "Versions/A/Libraries/libhelper.dylib",
            outer.join("libhelper.dylib"),
        )
        .unwrap();
    }
    let listed: Vec<String> = nested_code(&outer)
        .unwrap()
        .iter()
        .map(|path| path.to_str().unwrap().replace('\\', "/"))
        .collect();
    assert_eq!(
        listed,
        [
            "Versions/A/Frameworks/Inner.framework/Versions/B/Helpers/tool",
            "Versions/A/Frameworks/Inner.framework",
            "Versions/A/Frameworks/Shallow.framework",
            "Versions/A/Libraries/libfat.dylib",
            "Versions/A/Libraries/libhelper.dylib",
        ]
    );
    // A framework without nested code: nothing more than M15 signed.
    assert!(
        nested_code(&outer.join("Versions/A/Frameworks/Shallow.framework"))
            .unwrap()
            .is_empty()
    );
    // An application with code inside a framework is refused; one without code is a resource.
    write(
        "Versions/A/Helpers/Empty.app/Contents/Info.plist",
        b"<plist/>",
    );
    assert!(nested_code(&outer).is_ok());
    write(
        "Versions/A/Helpers/Updater.app/Contents/MacOS/Updater",
        &mach_o,
    );
    match nested_code(&outer) {
        Err(NestedCodeError::UnsupportedBundle(path)) => {
            assert_eq!(path, Path::new("Versions/A/Helpers/Updater.app"))
        }
        other => panic!("{other:?}"),
    }
    fs::remove_dir_all(outer.join("Versions/A/Helpers/Updater.app")).unwrap();
    // A plug-in whose executable sits at its root is refused too: only a framework's own executable is
    // left out of the list.
    write("Versions/A/PlugIns/Plugin.bundle/Plugin", &mach_o);
    match nested_code(&outer) {
        Err(NestedCodeError::UnsupportedBundle(path)) => {
            assert_eq!(path, Path::new("Versions/A/PlugIns/Plugin.bundle"))
        }
        other => panic!("{other:?}"),
    }
    fs::remove_dir_all(&root).unwrap();
}

/// A framework with two versions is refused, embedded or nested: codesign signs only the current
/// version, and an app that embeds such a framework fails verification whatever is signed.
#[cfg(unix)]
#[test]
fn nested_code_refuses_a_second_version() {
    use std::fs;
    let root = std::env::temp_dir().join(format!("tsuzuri-m16-versions-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let two = root.join("Two.framework");
    let mach_o = [0xcfu8, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1];
    for version in ["A", "B"] {
        fs::create_dir_all(two.join("Versions").join(version)).unwrap();
        fs::write(two.join("Versions").join(version).join("Two"), mach_o).unwrap();
    }
    std::os::unix::fs::symlink("B", two.join("Versions/Current")).unwrap();
    std::os::unix::fs::symlink("Versions/Current/Two", two.join("Two")).unwrap();
    match nested_code(&two) {
        Err(NestedCodeError::ExtraVersion(path)) => assert_eq!(path, Path::new("Versions/A")),
        other => panic!("{other:?}"),
    }
    // Inside another framework too.
    let outer = root.join("Outer.framework");
    fs::create_dir_all(outer.join("Versions/A/Frameworks")).unwrap();
    fs::write(outer.join("Versions/A/Outer"), mach_o).unwrap();
    std::os::unix::fs::symlink("A", outer.join("Versions/Current")).unwrap();
    fs::rename(&two, outer.join("Versions/A/Frameworks/Two.framework")).unwrap();
    match nested_code(&outer) {
        Err(NestedCodeError::ExtraVersion(path)) => assert_eq!(
            path,
            Path::new("Versions/A/Frameworks/Two.framework/Versions/A")
        ),
        other => panic!("{other:?}"),
    }
    // With the other version gone, the framework is accepted and has no code to sign before it.
    fs::remove_dir_all(outer.join("Versions/A/Frameworks/Two.framework/Versions/A")).unwrap();
    assert_eq!(
        nested_code(&outer).unwrap(),
        [Path::new("Versions/A/Frameworks/Two.framework")]
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn signing_conflict_is_reported() {
    let names = [OsStr::new("libfoo.dylib"), OsStr::new("Bar.framework")];
    let hardened = SignPlan {
        hardened_runtime: true,
        ..SignPlan::ad_hoc()
    };
    let error = signing_conflict(&hardened, &names, None).unwrap_err();
    assert_eq!(error.code, "E2000");
    assert_eq!(error.kind, Some(DiagnosticKind::MacosSigningConflict.id()));
    assert_eq!(
        error.message,
        "an ad-hoc signature with hardened_runtime cannot load the embedded 'libfoo.dylib': dyld requires the same Team ID; sign with a Developer ID or add com.apple.security.cs.disable-library-validation to the entitlements"
    );
    let entitlements = |value: Value| -> Dictionary {
        [(Key::new(DISABLE_LIBRARY_VALIDATION), value)]
            .into_iter()
            .collect()
    };
    // Entitlements that do not turn library validation off do not help.
    let network: Dictionary = [(
        Key::new("com.apple.security.network.client"),
        Value::Bool(true),
    )]
    .into_iter()
    .collect();
    assert!(signing_conflict(&hardened, &names, Some(&network)).is_err());
    assert!(signing_conflict(&hardened, &names, Some(&entitlements(Value::Bool(false)))).is_err());
    assert!(
        signing_conflict(
            &hardened,
            &names,
            Some(&entitlements(Value::string("true")))
        )
        .is_err()
    );
    // What passes: the entitlement, nothing embedded, no hardened runtime, or a Developer ID.
    signing_conflict(&hardened, &names, Some(&entitlements(Value::Bool(true)))).unwrap();
    signing_conflict(&hardened, &[], None).unwrap();
    signing_conflict(&SignPlan::ad_hoc(), &names, None).unwrap();
    let developer_id = SignPlan {
        identity: "Developer ID Application: Example Corp (ABCDE12345)".into(),
        ..hardened.clone()
    };
    signing_conflict(&developer_id, &names, None).unwrap();
}

/// `codesign -dv --verbose=4` of an ad-hoc bundle (the output of M15 on macOS 27.2, shortened).
const AD_HOC: &str = "Executable=/tmp/out/Probe.app/Contents/MacOS/Probe
Identifier=dev.example.probe
Format=app bundle with Mach-O thin (arm64)
CodeDirectory v=20400 size=513 flags=0x2(adhoc) hashes=13+3 location=embedded
Hash type=sha256 size=32
CDHash=fd00fbd18b7269eb51b7614f53cde49bd7c3e8ca
Signature=adhoc
Info.plist entries=11
TeamIdentifier=not set
Sealed Resources version=2 rules=13 files=1
Internal requirements count=0 size=12
";

/// The same with `--options runtime` (the output of `codesign --force --sign - --options runtime`).
const AD_HOC_RUNTIME: &str = "Executable=/tmp/lvapp.hr
Identifier=lvapp-555549445fd9c8d0d5dc363bb93c15b1c1a0fac7
Format=Mach-O thin (arm64)
CodeDirectory v=20500 size=303 flags=0x10002(adhoc,runtime) hashes=3+2 location=embedded
Signature=adhoc
Info.plist=not bound
TeamIdentifier=not set
Runtime Version=27.2.0
Sealed Resources=none
";

/// A Developer ID signature with the hardened runtime and without a secure timestamp. Made from the form
/// of Apple's documentation; not checked against the output of a real Developer ID.
const DEVELOPER_ID_UNTIMESTAMPED: &str = "Executable=/tmp/out/Probe.app/Contents/MacOS/Probe
Identifier=dev.example.probe
Format=app bundle with Mach-O thin (arm64)
CodeDirectory v=20500 size=601 flags=0x10000(runtime) hashes=13+7 location=embedded
Signature size=9046
Authority=Developer ID Application: Example Corp (ABCDE12345)
Authority=Developer ID Certification Authority
Authority=Apple Root CA
Signed Time=29 Nov 2026 at 10:00:00
Info.plist entries=11
TeamIdentifier=ABCDE12345
Runtime Version=27.2.0
";

/// What notarization needs (made from Apple's documentation; not checked against a real signature).
const READY: &str = "Executable=/tmp/out/Probe.app/Contents/MacOS/Probe
Identifier=dev.example.probe
Format=app bundle with Mach-O thin (arm64)
CodeDirectory v=20500 size=601 flags=0x10000(runtime) hashes=13+7 location=embedded
Signature size=9046
Authority=Developer ID Application: Example Corp (ABCDE12345)
Authority=Developer ID Certification Authority
Authority=Apple Root CA
Timestamp=29 Nov 2026 at 10:00:00
Info.plist entries=11
TeamIdentifier=ABCDE12345
Runtime Version=27.2.0
";

/// An Apple Development certificate is not a Developer ID.
const APPLE_DEVELOPMENT: &str =
    "CodeDirectory v=20500 size=601 flags=0x10000(runtime) hashes=13+7 location=embedded
Authority=Apple Development: someone@example.com (XYZ1234567)
Authority=Apple Worldwide Developer Relations Certification Authority
Timestamp=29 Nov 2026 at 10:00:00
";

#[test]
fn notarize_readiness_reads_codesign_output() {
    use Missing::{DeveloperId, HardenedRuntime, Timestamp};
    assert_eq!(readiness(AD_HOC), [DeveloperId, HardenedRuntime, Timestamp]);
    assert_eq!(readiness(AD_HOC_RUNTIME), [DeveloperId, Timestamp]);
    assert_eq!(readiness(DEVELOPER_ID_UNTIMESTAMPED), [Timestamp]);
    assert_eq!(readiness(READY), []);
    assert_eq!(readiness(APPLE_DEVELOPMENT), [DeveloperId]);
    // `runtime` must be one of the flags, not a part of one, and `Runtime Version=` alone is not the flag.
    assert_eq!(
        readiness(&READY.replace("flags=0x10000(runtime)", "flags=0x0(none)")),
        [HardenedRuntime]
    );
    assert_eq!(
        readiness(&READY.replace("(runtime)", "(noruntime)")),
        [HardenedRuntime]
    );
    assert_eq!(readiness(""), [DeveloperId, HardenedRuntime, Timestamp]);
    // The error lists only what is missing.
    let all = unsuitable("Probe.app", &[DeveloperId, HardenedRuntime, Timestamp]);
    assert_eq!(all.code, "E2000");
    assert_eq!(
        all.kind,
        Some(DiagnosticKind::NotarizeSignatureUnsuitable.id())
    );
    assert_eq!(
        all.message,
        "'Probe.app' is not ready for notarization: it needs a Developer ID Application signature, the hardened runtime and a secure timestamp; set [macos] sign_identity, hardened_runtime = true and timestamp = true, then build it again with --emit app"
    );
    assert_eq!(
        unsuitable("Probe.app", &[Timestamp]).message,
        "'Probe.app' is not ready for notarization: it needs a secure timestamp; set [macos] timestamp = true, then build it again with --emit app"
    );
    assert_eq!(
        unsuitable("Probe.app", &[DeveloperId, Timestamp]).message,
        "'Probe.app' is not ready for notarization: it needs a Developer ID Application signature and a secure timestamp; set [macos] sign_identity and timestamp = true, then build it again with --emit app"
    );
}

#[test]
fn notarize_parses_submission() {
    assert_eq!(
        submission(
            r#"{"id":"2efe2717-52ef-43a5-96dc-0797e4ca1041","status":"Accepted","message":"Processing complete"}"#
        ),
        Ok((
            "2efe2717-52ef-43a5-96dc-0797e4ca1041".to_owned(),
            "Accepted".to_owned()
        ))
    );
    assert_eq!(
        submission("\n{\"id\": \"a\", \"status\": \"Invalid\"}\n"),
        Ok(("a".to_owned(), "Invalid".to_owned()))
    );
    assert!(submission("").is_err());
    assert!(submission("Error: No Keychain password item found for profile: x").is_err());
    assert!(submission(r#"{"id":"a"}"#).is_err());
    assert!(submission(r#"{"id":1,"status":"Accepted"}"#).is_err());
    assert!(submission(r#"{"id":"a","status":"Accepted""#).is_err());

    let log = r#"{"jobId":"a","status":"Invalid","issues":[
        {"severity":"error","code":null,"path":"Probe.zip/Probe.app/Contents/MacOS/Probe","message":"The signature does not include a secure timestamp.","docUrl":"https://developer.apple.com/","architecture":"arm64"},
        {"severity":"error","message":"The executable does not have the hardened runtime enabled."},
        {"code":7}
    ]}"#;
    assert_eq!(
        issues(log),
        [
            "error: The signature does not include a secure timestamp. (Probe.zip/Probe.app/Contents/MacOS/Probe)",
            "error: The executable does not have the hardened runtime enabled.",
            "issue: {\"code\":7}",
        ]
    );
    assert!(issues(r#"{"issues":null}"#).is_empty());
    assert!(issues(r#"{"issues":[]}"#).is_empty());
    assert!(issues("not json").is_empty());
    let many = format!(
        "{{\"issues\":[{}]}}",
        (0..25)
            .map(|n| format!("{{\"severity\":\"error\",\"message\":\"issue {n}\"}}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    let listed = issues(&many);
    assert_eq!(listed.len(), MAX_ISSUES + 1);
    assert_eq!(listed[0], "error: issue 0");
    assert_eq!(listed[MAX_ISSUES - 1], "error: issue 19");
    assert_eq!(listed[MAX_ISSUES], "and 5 more");
}

/// The C runtime maps no executable memory, and has no JIT: the hardened runtime needs no
/// `allow-jit` or `allow-unsigned-executable-memory` entitlement for it. A change that adds one has to
/// change this test and the record of M16 (platforms.md) with it.
#[test]
fn runtime_has_no_executable_mappings() {
    fn walk(directory: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, found);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "c" || extension == "h" || extension == "m")
            {
                found.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/runtime"),
        &mut files,
    );
    assert!(files.len() > 10, "{files:?}");
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for token in ["PROT_EXEC", "MAP_JIT", "pthread_jit_write_protect_np"] {
            assert!(!text.contains(token), "{} uses {token}", file.display());
        }
    }
}

#[cfg(target_os = "macos")]
mod fake_tools {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use tsuzuri::notarize::{NotarizeTools, Tool, submit_and_staple};

    /// A directory with a bundle to notarize and the fake tools, removed when dropped.
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Scratch {
        let directory =
            std::env::temp_dir().join(format!("tsuzuri-m16-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(directory.join("out/Probe.app/Contents/MacOS")).unwrap();
        fs::write(
            directory.join("out/Probe.app/Contents/Info.plist"),
            "<plist version=\"1.0\"><dict/></plist>\n",
        )
        .unwrap();
        fs::write(
            directory.join("out/Probe.app/Contents/MacOS/Probe"),
            "#!/bin/sh\n",
        )
        .unwrap();
        Scratch(fs::canonicalize(directory).unwrap())
    }

    /// A shell script that appends its arguments to `log` and then runs `body`.
    fn script(path: &Path, log: &Path, body: &str) -> Tool {
        fs::write(
            path,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n{body}\n",
                log.display()
            ),
        )
        .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        Tool {
            program: path.as_os_str().to_owned(),
            prefix: Vec::new(),
        }
    }

    fn lines(path: &Path) -> Vec<String> {
        fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// What `.tsuzuri-*` directories are left beside the bundle.
    fn leftovers(directory: &Path) -> Vec<String> {
        fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".tsuzuri-"))
            .collect()
    }

    const SUBMITTED: &str = "submit) unzip -Z1 \"$2\" | sort >> \"$(dirname \"$0\")/zip.txt\"";

    #[test]
    fn notarize_submits_and_staples_with_fake_tools() {
        let scratch = scratch("tools");
        let root = &scratch.0;
        let app = root.join("out/Probe.app");
        let notary_log = root.join("notarytool.txt");
        let stapler_log = root.join("stapler.txt");
        let stapler_ok = script(&root.join("stapler"), &stapler_log, "exit 0");

        // N2: an error of the credentials is text on standard error, with nothing on standard output.
        let credentials = NotarizeTools {
            notarytool: script(
                &root.join("notarytool-credentials"),
                &notary_log,
                "echo 'Error: No Keychain password item found for profile: missing' >&2\necho >&2\necho \"Run 'notarytool store-credentials' to create another credential profile.\" >&2\nexit 69",
            ),
            stapler: stapler_ok.clone(),
        };
        let error = submit_and_staple(&app, "missing", &credentials).unwrap_err();
        assert_eq!(error.code, "E2002");
        assert_eq!(error.kind, Some("external_tool_failed"));
        assert!(
            error
                .message
                .contains("No Keychain password item found for profile: missing"),
            "{}",
            error.message
        );
        assert!(error.message.contains("69"), "{}", error.message);
        assert!(lines(&stapler_log).is_empty(), "stapler is not called");
        assert!(leftovers(&root.join("out")).is_empty());
        let zip = |profile: &str| {
            format!(
                "submit {}/out/.tsuzuri-ZIP/Probe.zip --keychain-profile {profile} --wait --output-format json",
                root.display()
            )
        };
        let calls: Vec<String> = lines(&notary_log)
            .into_iter()
            .map(|line| {
                let start = line.find(".tsuzuri-").unwrap_or(0);
                let end = line[start..].find('/').map_or(line.len(), |at| start + at);
                format!("{}.tsuzuri-ZIP{}", &line[..start], &line[end..])
            })
            .collect();
        assert_eq!(calls, [zip("missing")]);

        // N3: a rejected submission, whatever the exit code, lists the issues of its log.
        for code in [0, 1] {
            fs::remove_file(&notary_log).unwrap();
            let rejected = NotarizeTools {
                notarytool: script(
                    &root.join(format!("notarytool-invalid-{code}")),
                    &notary_log,
                    &format!(
                        "case \"$1\" in\n{SUBMITTED}\n  printf '%s' '{{\"id\":\"sub-1\",\"status\":\"Invalid\",\"message\":\"Processing complete\"}}'\n  exit {code};;\nlog) printf '%s' '{{\"issues\":[{{\"severity\":\"error\",\"path\":\"Probe.zip/Probe.app/Contents/MacOS/Probe\",\"message\":\"The signature does not include a secure timestamp.\"}}]}}';;\nesac"
                    ),
                ),
                stapler: stapler_ok.clone(),
            };
            let error = submit_and_staple(&app, "release", &rejected).unwrap_err();
            assert_eq!(error.code, "E2002");
            assert_eq!(error.kind, Some("notarization_rejected"));
            assert_eq!(
                error.message.lines().take(2).collect::<Vec<_>>(),
                [
                    "notarization of 'Probe.app' ended with status Invalid (submission sub-1)",
                    "error: The signature does not include a secure timestamp. (Probe.zip/Probe.app/Contents/MacOS/Probe)",
                ]
            );
            assert!(
                error
                    .message
                    .ends_with("log sub-1 --keychain-profile release' prints the whole log")
            );
            assert_eq!(
                lines(&notary_log).last().map(String::as_str),
                Some("log sub-1 --keychain-profile release")
            );
            assert!(lines(&stapler_log).is_empty(), "stapler is not called");
            assert!(leftovers(&root.join("out")).is_empty());
        }
        // The zip held the bundle under its own name (`--keepParent`).
        let listed = lines(&root.join("zip.txt"));
        assert!(
            listed.contains(&"Probe.app/Contents/Info.plist".to_owned()),
            "{listed:?}"
        );
        assert!(
            listed.contains(&"Probe.app/Contents/MacOS/Probe".to_owned()),
            "{listed:?}"
        );

        // N4: accepted, then stapled and validated in that order.
        let accepted = script(
            &root.join("notarytool-accepted"),
            &notary_log,
            "case \"$1\" in\nsubmit) printf '%s' '{\"id\":\"sub-2\",\"status\":\"Accepted\",\"message\":\"Processing complete\"}';;\nesac",
        );
        let tools = NotarizeTools {
            notarytool: accepted.clone(),
            stapler: stapler_ok,
        };
        assert_eq!(
            submit_and_staple(&app, "release", &tools).unwrap(),
            "notarized 'Probe.app' (submission sub-2); the ticket is stapled"
        );
        let app_text = app.display().to_string();
        assert_eq!(
            lines(&stapler_log),
            [format!("staple {app_text}"), format!("validate {app_text}")]
        );
        assert!(leftovers(&root.join("out")).is_empty());
        // A stapler that fails is a failing tool.
        let failing = NotarizeTools {
            notarytool: accepted,
            stapler: script(
                &root.join("stapler-failing"),
                &stapler_log,
                "echo 'Probe.app does not have a ticket stapled to it.' >&2\nexit 65",
            ),
        };
        let error = submit_and_staple(&app, "release", &failing).unwrap_err();
        assert_eq!(error.kind, Some("external_tool_failed"));
        assert!(
            error.message.contains("does not have a ticket stapled"),
            "{}",
            error.message
        );
        assert!(leftovers(&root.join("out")).is_empty());
        // A notarytool that cannot be run at all.
        let missing = NotarizeTools {
            notarytool: Tool {
                program: root.join("no-such-notarytool").into_os_string(),
                prefix: Vec::new(),
            },
            stapler: script(&root.join("stapler-unused"), &stapler_log, "exit 0"),
        };
        let error = submit_and_staple(&app, "release", &missing).unwrap_err();
        assert_eq!(error.kind, Some("external_tool_not_runnable"));
        assert!(leftovers(&root.join("out")).is_empty());
    }
}
