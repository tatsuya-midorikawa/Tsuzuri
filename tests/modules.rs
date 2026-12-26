use tsuzuri::check::{Type, TypedExprKind};
use tsuzuri::{analyze_modules, llvm};

const POINT: &str = "
record Point { x: f64, y: f64 }

fn distance(point: Point) -> f64 {
    sqrt(point.x * point.x + point.y * point.y)
}

export fn hypotenuse(x: f64, y: f64) -> f64 {
    distance(Point { x: x, y: y })
}
";

#[test]
fn loads_and_protects_local_package_graphs() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    use tsuzuri::{check::ModuleOrigin, driver::Project};
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-packages-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let write_package = |name: &str, dependencies: &str, file: &str, source: &str| {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(
            root.join(name).join("Tsuzuri.toml"),
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n[dependencies]\n{dependencies}"
            ),
        )
        .unwrap();
        fs::write(root.join(name).join(file), source).unwrap();
    };
    write_package(
        "app",
        "geometry-core = { path = \"../geometry-core\" }\nother = { path = \"../other\" }",
        "Main.tz",
        "def main :: unit -> i32 = \\() -> (GeometryCore::Point.value() + Other::Library.value()) as i32",
    );
    write_package(
        "geometry-core",
        "",
        "Point.tz",
        "def value :: i64\nfn value = Maybe.get (Maybe.Some 42)\nprivate def hidden :: i64\nfn hidden = 0",
    );
    fs::write(
        root.join("geometry-core/Main.tz"),
        "def main :: i64\nfn main = 99",
    )
    .unwrap();
    write_package(
        "other",
        "geometry-core = { path = \"../geometry-core\" }",
        "Library.tz",
        "def value :: i64\nfn value = GeometryCore::Main.main() - 99",
    );
    let app = root.join("app");
    let project = Project::load(&app).unwrap();
    let module = project.analyze().unwrap();
    assert_eq!(
        module.functions[module.entry.unwrap()].qualified_name(),
        "Main.main"
    );
    assert_eq!(project.manifests.len(), 3);
    assert_eq!(
        project
            .sources
            .iter()
            .filter(|source| source.origin == ModuleOrigin::User)
            .count(),
        4
    );
    assert!(
        project
            .sources
            .iter()
            .any(|source| source.name == "GeometryCore.Point"
                && source.package.as_ref().unwrap().name == "geometry-core")
    );
    let overlays = std::collections::BTreeMap::from([(
        root.join("geometry-core/Point.tz"),
        "def value :: i64\nfn value = false".to_owned(),
    )]);
    assert_eq!(
        Project::load_with_overlays(&app, &overlays)
            .unwrap()
            .analyze()
            .unwrap_err()
            .code,
        "E1003"
    );
    for wasm in [false, true] {
        assert_eq!(
            llvm::emit_target(&module, llvm::Entry::Console, wasm).unwrap(),
            llvm::emit_target(&project.analyze().unwrap(), llvm::Entry::Console, wasm).unwrap()
        );
    }
    for file in [
        "geometry-core/Point.tz",
        "geometry-core/Tsuzuri.toml",
        "app/Tsuzuri.toml",
    ] {
        let before = fs::read(root.join(file)).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args([
                "build",
                app.to_str().unwrap(),
                "--emit",
                "llvm",
                "-o",
                root.join(file).to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("E2003"));
        assert_eq!(fs::read(root.join(file)).unwrap(), before);
    }
    fs::write(app.join("Main.tz"), "GeometryCore::Point.hidden()").unwrap();
    assert_eq!(
        Project::load(&app).unwrap().analyze().unwrap_err().code,
        "E1022"
    );
    fs::write(app.join("Main.tz"), "0").unwrap();
    fs::write(
        root.join("geometry-core/Point.tz"),
        "def broken :: i64\nfn broken = false",
    )
    .unwrap();
    let project = Project::load(&app).unwrap();
    assert_eq!(
        project.source_for(&project.analyze().unwrap_err()).path,
        fs::canonicalize(root.join("geometry-core/Point.tz")).unwrap()
    );
    write_package(
        "geometry-core",
        "app = { path = \"../app\" }",
        "Point.tz",
        "",
    );
    let error = Project::load(&app).unwrap_err();
    assert_eq!(error.diagnostic.code, "E1011");
    assert!(error.diagnostic.message.contains("cyclic"));
    write_package("geometry-core", "", "Point.tz", "");
    fs::create_dir(root.join("duplicate")).unwrap();
    fs::copy(
        root.join("geometry-core/Tsuzuri.toml"),
        root.join("duplicate/Tsuzuri.toml"),
    )
    .unwrap();
    write_package(
        "other",
        "geometry-core = { path = \"../duplicate\" }",
        "Library.tz",
        "",
    );
    assert_eq!(Project::load(&app).unwrap_err().diagnostic.code, "E1011");
    write_package("other", "", "Library.tz", "");
    fs::create_dir(app.join("GeometryCore")).unwrap();
    fs::write(app.join("GeometryCore/Local.tz"), "").unwrap();
    assert_eq!(Project::load(&app).unwrap_err().diagnostic.code, "E1011");
    fs::remove_dir_all(app.join("GeometryCore")).unwrap();
    fs::create_dir(app.join("Local")).unwrap();
    fs::write(
        app.join("Local/Tsuzuri.toml"),
        "[package]\nname = \"local\"\nversion = \"1\"\n",
    )
    .unwrap();
    fs::write(app.join("Local/Value.tz"), "def value :: i64\nfn value = 7").unwrap();
    write_package(
        "app",
        "local = { path = \"Local\" }",
        "Main.tz",
        "Local::Value.value()",
    );
    let project = Project::load(&app).unwrap();
    project.analyze().unwrap();
    assert_eq!(
        project
            .sources
            .iter()
            .filter(|source| source.name == "Local.Value")
            .count(),
        1
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("geometry-core"), root.join("link")).unwrap();
        write_package(
            "app",
            "geometry-core = { path = \"../link\" }",
            "Main.tz",
            "0",
        );
        assert_eq!(Project::load(&app).unwrap_err().diagnostic.code, "E1011");
        fs::remove_file(root.join("link")).unwrap();
        fs::remove_file(app.join("Tsuzuri.toml")).unwrap();
        std::os::unix::fs::symlink(
            root.join("geometry-core/Tsuzuri.toml"),
            app.join("Tsuzuri.toml"),
        )
        .unwrap();
        assert_eq!(Project::load(&app).unwrap_err().diagnostic.code, "E1011");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn package_namespaces_name_root_and_dependency_modules() {
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    use tsuzuri::driver::Project;
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-namespaces-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write(
        "app/Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nnamespace = \"Acme::App\"\n[dependencies]\nacme-tools = { path = \"../tools\" }\n",
    );
    write(
        "tools/Tsuzuri.toml",
        "[package]\nname = \"acme-tools\"\nversion = \"0.1.0\"\nnamespace = \"Acme::Tools\"\n",
    );
    write("tools/Text.tz", "def width :: i64 -> i64 = \\x -> x * 10\n");
    write(
        "app/Shapes/Square.tz",
        "def side :: i64 -> i64 = \\x -> x\n",
    );
    write(
        "app/Main.tz",
        "namespace Acme::App\n\nusing Acme::Tools\n\ndef main :: unit -> i32 = \\() -> (Text.width 1 + Acme::Tools::Text.width 2 + Shapes::Square.side 3 + Acme::App::Shapes::Square.side 4) as i32\n",
    );
    let project = Project::load(&root.join("app")).unwrap();
    let module = project.analyze().unwrap();
    // Files of the package namespace keep their path names inside the compiler.
    assert_eq!(
        module.functions[module.entry.unwrap()].qualified_name(),
        "Main.main"
    );
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    for symbol in [
        "@tz.fn.Main.main(i8",
        "@tz.fn.Acme.Tools.Text.width(",
        "@tz.fn.Shapes.Square.side(",
    ] {
        assert!(ir.contains(symbol), "{symbol}");
    }
    // A root directory may not reuse a dependency namespace.
    write("app/Acme/Tools/Extra.tz", "");
    let error = Project::load(&root.join("app")).unwrap_err();
    assert_eq!(error.diagnostic.code, "E1011");
    assert!(error.diagnostic.message.contains("dependency namespace"));
    fs::remove_dir_all(root.join("app/Acme")).unwrap();
    // A folder without a manifest uses its name as the package namespace.
    write(
        "plain-dir/Main.tz",
        "namespace PlainDir\n\ndef main :: unit -> i32 = \\() -> (Util.one ()) as i32\n",
    );
    write("plain-dir/Util.tz", "def one :: unit -> i64 = \\_ -> 1\n");
    let module = Project::load(&root.join("plain-dir"))
        .unwrap()
        .analyze()
        .unwrap();
    assert_eq!(
        module.functions[module.entry.unwrap()].qualified_name(),
        "Main.main"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn gd87_duplicate_internal_module_key_reports_duplicate_module() {
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    use tsuzuri::driver::Project;

    let base = std::env::temp_dir().join(format!(
        "tsuzuri-gd87-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let case = |name: &str, files: &[(&str, &str)]| {
        let dir = base.join(name);
        for (path, text) in files {
            let full = dir.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        Project::load(&dir).unwrap().analyze()
    };
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nnamespace = \"App\"\n";

    // Repro 4, reversed order (Alpha before Geometry), and explicit App::Geometry.
    for (name, files, expected_source_suffix) in [
        (
            "repro4",
            vec![
                ("Tsuzuri.toml", manifest),
                (
                    "Geometry/Point.tz",
                    "def which :: unit -> i64 = \\() -> 1\n",
                ),
                (
                    "Other/Point.tz",
                    "namespace Geometry\ndef which :: unit -> i64 = \\() -> 2\n",
                ),
                ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
            ],
            "Other/Point.tz",
        ),
        (
            "reversed",
            vec![
                ("Tsuzuri.toml", manifest),
                (
                    "Alpha/Point.tz",
                    "namespace Geometry\ndef which :: unit -> i64 = \\() -> 2\n",
                ),
                (
                    "Geometry/Point.tz",
                    "def which :: unit -> i64 = \\() -> 1\n",
                ),
                ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
            ],
            "Alpha/Point.tz",
        ),
        (
            "explicit",
            vec![
                ("Tsuzuri.toml", manifest),
                (
                    "X/Point.tz",
                    "namespace App::Geometry\ndef which :: unit -> i64 = \\() -> 1\n",
                ),
                (
                    "Y/Point.tz",
                    "namespace Geometry\ndef which :: unit -> i64 = \\() -> 2\n",
                ),
                ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
            ],
            "Y/Point.tz",
        ),
    ] {
        let project = {
            let dir = base.join(name);
            for (path, text) in &files {
                let full = dir.join(path);
                fs::create_dir_all(full.parent().unwrap()).unwrap();
                fs::write(full, text).unwrap();
            }
            Project::load(&dir).unwrap()
        };
        let err = project.analyze().expect_err(name);
        assert_eq!(err.code, "E1011", "{name}: {}", err.message);
        assert_eq!(err.kind, Some("duplicate_module"), "{name}: {:?}", err.kind);
        assert!(
            err.message.contains("Geometry::Point")
                && err.message.contains("App::Geometry::Point")
                && err.message.contains("internal name 'Geometry.Point'"),
            "{name}: {}",
            err.message
        );
        let src_idx = err.span.source.expect("source index");
        let src_path = project.sources[src_idx]
            .path
            .to_string_lossy()
            .replace('\\', "/");
        assert!(
            src_path.ends_with(expected_source_suffix),
            "{name}: expected {expected_source_suffix}, got {src_path}"
        );
        let src_text = &project.sources[src_idx].text;
        assert_eq!(
            &src_text[err.span.start..err.span.end],
            "Geometry",
            "{name}: span {:?}",
            err.span
        );
    }

    // Exact full-name duplicate still reports the existing message.
    let dup = case(
        "full_dup",
        &[
            ("Tsuzuri.toml", manifest),
            (
                "X/Point.tz",
                "namespace App::Geometry\ndef which :: unit -> i64 = \\() -> 1\n",
            ),
            (
                "Y/Point.tz",
                "namespace App::Geometry\ndef which :: unit -> i64 = \\() -> 2\n",
            ),
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
        ],
    )
    .expect_err("full dup");
    assert_eq!(dup.code, "E1011");
    assert_eq!(dup.kind, Some("duplicate_module"));
    assert!(
        dup.message
            .contains("module 'App::Geometry::Point' is declared by more than one file"),
        "{}",
        dup.message
    );

    // Lowercase filename still reports invalid_module_name.
    let bad = case(
        "bad_name",
        &[
            ("Tsuzuri.toml", manifest),
            ("point.tz", "def which :: unit -> i64 = \\() -> 1\n"),
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
        ],
    )
    .expect_err("bad name");
    assert_eq!(bad.code, "E1011");
    assert_eq!(bad.kind, Some("invalid_module_name"));

    // Distinct namespace still succeeds.
    case(
        "distinct_ns",
        &[
            ("Tsuzuri.toml", manifest),
            ("Geometry/Point.tz", "def which :: unit -> i64 = \\() -> 1\n"),
            ("Other/Point.tz", "namespace Shapes\ndef which :: unit -> i64 = \\() -> 2\n"),
            ("Main.tz", "def main :: unit -> i32 = \\() -> (App::Geometry::Point.which () + Shapes::Point.which ()) as i32\n"),
        ],
    )
    .unwrap();

    fs::remove_dir_all(base).unwrap();
}

#[test]
fn module_paths_map_to_bounded_dotted_names() {
    let module = analyze_modules(&[("Geometry/Point.tz", "fn value() -> i64 { 42 }")]).unwrap();
    assert!(
        module
            .functions
            .iter()
            .any(|function| function.qualified_name() == "Geometry.Point.value")
    );
    for path in [
        "../Point.tz",
        "/Point.tz",
        "Geometry.Point.tz",
        "Bad-Name/Point.tz",
        "Geometry/fn/Point.tz",
        "Geometry/_/Point.tz",
        "Maybe/Point.tz",
    ] {
        assert_eq!(
            analyze_modules(&[(path, "fn value() -> i64 { 42 }")])
                .unwrap_err()
                .code,
            "E1011",
            "{path}"
        );
    }
    // `Task` names nothing since TZ12, so it is a folder name like any other.
    analyze_modules(&[("Geometry/Task/Point.tz", "fn value() -> i64 { 42 }")]).unwrap();
    let deep = format!("{}Point.tz", "Nested/".repeat(16));
    assert_eq!(analyze_modules(&[(&deep, "")]).unwrap_err().code, "E1017");
    let long = format!("{}.tz", "A".repeat(256));
    assert_eq!(analyze_modules(&[(&long, "")]).unwrap_err().code, "E1017");
    assert_eq!(
        analyze_modules(&[("Geometry/Point.tz", ""), ("Geometry/Point.tt", "")])
            .unwrap_err()
            .code,
        "E1011"
    );
}

#[test]
fn hierarchical_names_resolve_functions_types_cases_classes_and_builders() {
    let main = "def use_point :: Geometry::Point -> i64\nfn use_point point = Geometry::Traits.Score.score (&point)\n\
        let point = Geometry::Point { x: 40 }\n\
        let value = Geometry::Builder { return use_point point }\n\
        let extra = match Geometry::Point.Payload value with | Geometry::Point.Value.Payload inner -> inner\n\
        let checked = match extra with | Geometry::Patterns.Even -> extra | _ -> 0\n\
        Geometry::Point.distance (Geometry::Point { x: checked }) + Geometry::Point.Offset";
    let module = analyze_modules(&[
        ("Geometry/Point.tz", "record Point { x: i64 }\nunion Value = Payload of i64\nconst Offset: i64 = 2\nfn distance(point: Point) -> i64 { point.x }\ninstance Geometry::Traits.Score<Point> { fn score point = point.x }"),
        ("Geometry/Traits.tt", "class Score<'a> { def score :: &'a -> i64 }"),
        ("Geometry/Builder.tc", "def Return :: 'a -> 'a\nfn Return value = value"),
        ("Geometry/Patterns.tz", "def (|Even|_|) :: i64 -> bool\nfn (|Even|_|) value = value % 2 == 0"),
        ("Main.tz", main),
    ]).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Console, wasm).unwrap();
        assert!(ir.contains("@tz.fn.Geometry.Point.distance"));
        assert!(ir.contains("%tz.record.Geometry.Point.Point"));
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Console, wasm).unwrap()
        );
    }
    let shadowed = "record Inner { distance: i64 -> i64 }\nrecord Outer { Point: Inner }\nlet Geometry = Outer { Point: Inner { distance: \\value -> value + 1 } }\nGeometry.Point.distance 41";
    analyze_modules(&[
        (
            "Geometry/Point.tz",
            "fn distance(value: i64) -> i64 { value }",
        ),
        ("Main.tz", shadowed),
    ])
    .unwrap();
    for (declaration, expression, code) in [
        (
            "fn value() -> i64 { 1 }",
            "Geometry::Point.missing()",
            "E1002",
        ),
        (
            "private def value :: i64\nfn value = 1",
            "Geometry::Point.value()",
            "E1022",
        ),
        // A namespace and a module are joined by `::`, not `.`.
        ("fn value() -> i64 { 1 }", "Geometry.Point.value()", "E1002"),
    ] {
        assert_eq!(
            analyze_modules(&[("Geometry/Point.tz", declaration), ("Main.tz", expression)])
                .unwrap_err()
                .code,
            code
        );
    }
    // Diagnostics write a type's namespaces with `::`, as source code does.
    let error = analyze_modules(&[
        ("Geometry/Point.tz", "record Point { x: i64 }"),
        ("Main.tz", "def p :: Geometry::Point = 1"),
    ])
    .unwrap_err();
    assert_eq!(
        error.message, "expected Geometry::Point, found i32",
        "{}",
        error.message
    );
    // Extern types too; the instance methods generated for them still resolve.
    let device = "extern type Handle\nextern def open :: unit -> Handle\ninstance Display<Handle> {\n    fn display _value = \"handle\"\n}\n";
    let error = analyze_modules(&[
        ("Geometry/Device.tz", device),
        ("Main.tz", "def bad :: i64 = Geometry::Device.open ()"),
    ])
    .unwrap_err();
    assert_eq!(
        error.message, "expected i64, found Geometry::Device.Handle",
        "{}",
        error.message
    );
}

#[test]
fn recursively_loads_sources_and_preserves_explicit_project_roots() {
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    use tsuzuri::{check::ModuleOrigin, driver::Project};
    let directory = std::env::temp_dir().join(format!(
        "tsuzuri-hierarchy-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(directory.join("Geometry")).unwrap();
    fs::create_dir_all(directory.join(".hidden")).unwrap();
    fs::write(directory.join("Main.tz"), "Geometry::Point.value()").unwrap();
    fs::write(
        directory.join("Geometry/Point.tz"),
        "fn value() -> i64 { 42 }",
    )
    .unwrap();
    fs::write(
        directory.join("Geometry/Main.tz"),
        "fn main() -> i64 { 99 }",
    )
    .unwrap();
    fs::write(directory.join(".hidden/Bad.tz"), "bad syntax").unwrap();
    let project = Project::load(&directory).unwrap();
    project.analyze().unwrap();
    let users: Vec<_> = project
        .sources
        .iter()
        .filter(|source| source.origin == ModuleOrigin::User)
        .map(|source| source.name.as_str())
        .collect();
    assert_eq!(users, ["Geometry.Main", "Geometry.Point", "Main"]);
    assert_eq!(
        project.sources[1].relative_path,
        std::path::Path::new("Geometry/Point.tz")
    );
    let nested = Project::load(&directory.join("Geometry/Point.tz")).unwrap();
    assert!(nested.sources.iter().any(|source| source.name == "Point"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(directory.join("Main.tz"), directory.join("Link.tz")).unwrap();
        assert_eq!(
            Project::load(&directory).unwrap_err().diagnostic.code,
            "E1011"
        );
        fs::remove_file(directory.join("Link.tz")).unwrap();
        std::os::unix::fs::symlink(&directory, directory.join("Loop")).unwrap();
        assert_eq!(
            Project::load(&directory).unwrap_err().diagnostic.code,
            "E1011"
        );
        fs::remove_file(directory.join("Loop")).unwrap();
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn source_discovery_enforces_file_directory_and_depth_limits() {
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    use tsuzuri::driver::Project;
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-module-limits-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("Main.tz"), "0").unwrap();
    let mut path = root.clone();
    for _ in 0..15 {
        path.push("Nested");
        fs::create_dir(&path).unwrap();
    }
    fs::write(path.join("Value.tz"), "").unwrap();
    Project::load(&root).unwrap().analyze().unwrap();
    fs::create_dir(path.join("TooDeep")).unwrap();
    assert_eq!(Project::load(&root).unwrap_err().diagnostic.code, "E1017");
    fs::remove_dir_all(root.join("Nested")).unwrap();
    for index in 0..4095 {
        fs::write(root.join(format!("Value{index}.tz")), "").unwrap();
    }
    assert_eq!(
        Project::load(&root)
            .unwrap()
            .sources
            .iter()
            .filter(|source| source.origin == tsuzuri::check::ModuleOrigin::User)
            .count(),
        4096
    );
    fs::write(root.join("TooMany.tz"), "").unwrap();
    assert_eq!(Project::load(&root).unwrap_err().diagnostic.code, "E1017");
    fs::remove_file(root.join("TooMany.tz")).unwrap();
    for index in 0..4095 {
        fs::remove_file(root.join(format!("Value{index}.tz"))).unwrap();
    }
    for index in 0..1023 {
        fs::create_dir(root.join(format!("Directory{index}"))).unwrap();
    }
    Project::load(&root).unwrap();
    fs::create_dir(root.join("TooMany")).unwrap();
    assert_eq!(Project::load(&root).unwrap_err().diagnostic.code, "E1017");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn accepts_the_point_example_with_top_level_bindings() {
    let module = analyze_modules(&[
        ("Point", POINT),
        (
            "Main",
            "let p = Point { x: 10.0, y: 20.5}\nlet d = Point.distance(p)",
        ),
    ])
    .unwrap();
    let entry = &module.functions[module.entry.unwrap()];
    assert_eq!(entry.signature.result, Type::Unit);
    assert_eq!(module.records[0].name, "Point.Point");
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert!(ir.contains("call fastcc double @tz.fn.Point.distance"));
    assert!(ir.contains("call fastcc i8 @tz.fn.Main.$entry()"));
    assert!(ir.contains("define double @tz_hypotenuse"));
    assert!(!ir.contains("@tz_distance("));
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Console).unwrap());
}

#[test]
fn resolves_qualified_function_values_pipelines_and_lexical_shadowing() {
    let module = analyze_modules(&[
        (
            "Main",
            "record Callback { distance: fn(Point) -> f64 }
             fn apply(f: fn(Point) -> f64, p: Point) -> f64 { p |> f }
             fn answer() -> f64 {
                 let p: Point = Point { x: 3.0, y: 4.0 };
                 let f = Point.distance;
                 let Point = Callback { distance: f };
                 apply(Point.distance, p)
             }
             answer()",
        ),
        ("Point", POINT),
    ])
    .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert!(ir.contains("@tz.fn.Point.distance"));
    assert!(ir.contains("getelementptr inbounds %tz.record.Main.Callback"));
}

#[test]
fn keeps_same_named_functions_and_records_in_separate_modules() {
    let module = analyze_modules(&[
        (
            "Left",
            "record Value { x: i64 }
             fn value(v: Value) -> i64 { v.x }
             fn make() -> Value { Value { x: 20 } }",
        ),
        (
            "Right",
            "record Value { x: i64 }
             fn value(v: Value) -> i64 { v.x + 1 }
             fn make() -> Value { Value { x: 21 } }",
        ),
        (
            "Main",
            "fn answer() -> i64 {
                 let left: Left.Value = Left.make();
                 let right = Right.Value { x: 21 };
                 Left.value(left) + Right.value(right)
             }
             answer()",
        ),
    ])
    .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    for symbol in [
        "%tz.record.Left.Value = type",
        "%tz.record.Right.Value = type",
        "@tz.fn.Left.value",
        "@tz.fn.Right.value",
    ] {
        assert!(ir.contains(symbol), "{symbol}");
    }
    let error = analyze_modules(&[
        ("Left", "record Value { x: i64 }"),
        ("Right", "record Value { x: i64 }"),
        ("Main", "fn f(value: Value) -> i64 { value.x }"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1004");
    assert!(error.message.contains("ambiguous"));
    assert!(error.message.contains("Left.Value"));
    assert!(error.message.contains("Right.Value"));
    assert_eq!(error.span.source, Some(2));

    let error = analyze_modules(&[
        ("Left", "record Value { x: i64 }"),
        ("Right", "record Value { x: i64 }"),
        ("Main", "fn f(value: Left.Value) -> Right.Value { value }"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1003");
    assert!(
        error
            .message
            .contains("expected Right.Value, found Left.Value")
    );
}

#[test]
fn resolves_cross_module_recursion_and_qualified_self_tail_calls() {
    let module = analyze_modules(&[
        (
            "Even",
            "fn rec accepts(n: i64) -> bool { if n == 0 { true } else { Odd.accepts(n - 1) } }",
        ),
        (
            "Odd",
            "fn rec accepts(n: i64) -> bool { if n == 0 { false } else { Even.accepts(n - 1) } }",
        ),
        (
            "Loop",
            "fn rec sum(n: i64, a: [i64]) -> i64 {
                 let value = a[n & 1];
                 if n == 0 { value } else { Loop.sum(n - 1, [value + 1, value]) }
             }
             fn rec down(n: i64) -> i64 { if n == 0 { 0 } else { n - 1 |> Loop.down } }",
        ),
        ("Main", "Even.accepts(100)"),
    ])
    .unwrap();
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert!(ir.contains("call fastcc i1 @tz.fn.Odd.accepts"));
    assert!(ir.contains("call fastcc i1 @tz.fn.Even.accepts"));
    for name in ["sum", "down"] {
        let body = ir
            .split(&format!("define internal fastcc i64 @tz.fn.Loop.{name}("))
            .nth(1)
            .unwrap()
            .split("\n}")
            .next()
            .unwrap();
        assert!(!body.contains(&format!("call fastcc i64 @tz.fn.Loop.{name}")));
    }
    let sum = ir.split("@tz.fn.Loop.sum(").nth(1).unwrap();
    assert!(sum.find("alloca").unwrap() < sum.find("br label %loop").unwrap());
}

#[test]
fn rejects_unqualified_foreign_functions_and_missing_members() {
    for source in [
        "fn answer() -> f64 { distance(Point { x: 3.0, y: 4.0 }) }",
        "fn answer() -> f64 { Point.missing() }",
        "fn answer() -> f64 { Missing.distance() }",
        "fn answer() -> f64 { Point.sqrt(4.0) }",
    ] {
        let error = analyze_modules(&[("Point", POINT), ("Main", source)]).unwrap_err();
        assert_eq!(error.code, "E1002", "{source}: {}", error.message);
        assert_eq!(error.span.source, Some(1));
    }
}

#[test]
fn validates_module_names_and_preserves_unique_export_abi() {
    for name in [
        "",
        "_",
        "fn",
        "Bad-Name",
        "Nested.Module",
        "日本語",
        "module",
        "main",
        "lower",
    ] {
        let error = analyze_modules(&[(name, "fn value() -> i64 { 1 }")]).unwrap_err();
        assert_eq!(error.code, "E1011", "{name}");
    }
    assert!(
        analyze_modules(&[("lower", "")])
            .unwrap_err()
            .message
            .contains("for example to 'Lower'")
    );
    assert_eq!(
        analyze_modules(&[("Same", ""), ("Same", "")])
            .unwrap_err()
            .code,
        "E1011"
    );
    for source in [
        "module Nested {}",
        "namespace Nested {}",
        "module Main",
        "def x :: i64 = 1\nnamespace Nested",
        "def x :: i64 = 1\nusing Nested",
        "using Nested\nnamespace Nested",
        "namespace Nested\nusing Nested Other",
        "namespace\nNested",
        "namespace Nested\n.Inner",
        "namespace Nested.\nInner",
        "namespace Nested\nusing\nOther",
        "namespace Nested.Inner",
        "namespace Nested::\nInner",
        "namespace Nested :: Inner",
        "namespace Nested::Inner::",
        "using Nested.Inner",
        "namespace Nested\nusing Nested ::Inner",
    ] {
        assert_eq!(
            analyze_modules(&[("Main", source)]).unwrap_err().code,
            "E0002",
            "{source}"
        );
    }
    for source in ["namespace Nested.Inner", "using Nested.Inner"] {
        let error = analyze_modules(&[("Main", source)]).unwrap_err();
        assert!(
            error.message.contains("with '::'"),
            "{source}: {}",
            error.message
        );
    }
    let error = analyze_modules(&[
        ("A", "export fn value() -> i64 { 1 }"),
        ("B", "export fn value() -> i64 { 2 }"),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1001");
    assert_eq!(error.span.source, Some(1));
    assert!(error.message.contains("tz_value"));
    assert!(
        analyze_modules(&[
            ("Module", "fn value() -> i64 { 42 }"),
            ("Main", "let module = 1\nlet namespace = 2\nlet using = 3\nmodule + namespace + using + Module.value()"),
        ])
        .is_ok()
    );
}

#[test]
fn uses_only_main_as_the_application_entry_point() {
    // Only Main.tz's `main` is the entry point; another module's `main` is an ordinary function.
    let module = analyze_modules(&[
        ("Other", "fn main() -> bool { true }"),
        ("Main", "def main :: unit -> i32 = \\() -> 42"),
    ])
    .unwrap();
    let entry = &module.functions[module.entry.unwrap()];
    assert_eq!(entry.qualified_name(), "Main.main");
    assert_eq!(entry.signature.parameters, [Type::Unit]);
    assert_eq!(entry.signature.result, Type::I32);
    // The value of `main` is the exit code, and nothing is printed.
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert!(ir.contains("define i32 @main() {"), "{ir}");
    assert!(
        ir.contains("%code = call fastcc i32 @tz.fn.Main.main(i8 0)"),
        "{ir}"
    );
    assert!(!ir.contains("@tz.console.write"), "{ir}");
    // `Array<string>` and `[string]` are one type; that `main` receives the command-line arguments.
    for source in [
        "def main :: Array<string> -> i32 = \\args -> args.length as i32",
        "def main :: [string] -> i32 = \\args -> args.length as i32",
    ] {
        let module = analyze_modules(&[("Main", source)]).unwrap();
        let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
        for line in [
            "define i32 @main(i32 %argc, ptr %argv) {",
            "call void @tsuzuri_arguments(i32 %argc, ptr %argv, ptr %slot)",
            "%code = call fastcc i32 @tz.fn.Main.main(%tz.array %arguments)",
        ] {
            assert!(ir.contains(line), "{line}\n{ir}");
        }
        // A native library passes no arguments; a WASM module asks its host when it has one.
        let library = llvm::emit(&module, llvm::Entry::Library).unwrap();
        assert!(
            library.contains("define i32 @tsuzuri_main() {"),
            "{library}"
        );
        assert!(!library.contains("@tsuzuri_arguments"), "{library}");
        let wasm = llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
        assert!(
            wasm.contains("define weak void @tsuzuri_arguments("),
            "{wasm}"
        );
        assert!(wasm.contains("define i32 @tsuzuri_main() {"), "{wasm}");
    }

    let library = analyze_modules(&[("Other", "fn main() -> i64 { 42 }")]).unwrap();
    assert_eq!(
        llvm::emit(&library, llvm::Entry::Console).unwrap_err().code,
        "E2004"
    );
    for sources in [
        vec![("Other", "let x = 42")],
        vec![(
            "Main",
            "def main :: unit -> i32 = \\() -> 1\nlet value = 42",
        )],
    ] {
        assert_eq!(analyze_modules(&sources).unwrap_err().code, "E2004");
    }
    // Any other `main` of Main.tz is an error where it is declared.
    for source in [
        "fn main() -> i64 { 42 }",
        "fn main(x: i64) -> i64 { x }",
        "record R {} fn main() -> R { R {} }",
        "def main :: i32 = 42",
        "def main :: i32 = \\() -> 42",
        "def main :: IO<unit> = IO.pure ()",
        "def main :: IO<i32> = IO.pure 0i32",
        "def main :: unit -> i64 = \\() -> 0",
        "def main :: unit -> unit = \\() -> ()",
        "def main :: i64 -> i32 = \\_ -> 0",
        "def main :: Array<i64> -> i32 = \\_ -> 0",
    ] {
        let error = analyze_modules(&[("Main", source)]).unwrap_err();
        assert_eq!(error.code, "E2004", "{source}: {}", error.message);
        assert!(
            error
                .message
                .contains("'def main :: unit -> i32' or 'def main :: Array<string> -> i32'"),
            "{source}: {}",
            error.message
        );
    }
    let error = analyze_modules(&[("Main", "fn main = 42")]).unwrap_err();
    assert_eq!(error.code, "E0002");
    assert!(
        error.message.contains("'def main :: unit -> i32'"),
        "{}",
        error.message
    );
    // Top-level code shows any other value through `Display`, or drops it.
    for (source, shown) in [("[1, 2]", Type::String), ("record R {}\nR {}", Type::Unit)] {
        let module = analyze_modules(&[("Main", source)]).unwrap();
        assert_eq!(
            module.functions[module.entry.unwrap()].signature.result,
            shown
        );
        llvm::emit(&module, llvm::Entry::Console).unwrap();
    }
}

#[test]
fn array_types_are_also_spelled_array_of_t() {
    // `Array<T>` and `std::Array<T>` are `[T]`, and the name belongs to the standard library.
    let module = analyze_modules(&[(
        "Main",
        "def total :: Array<i64> -> i64 = \\values -> values.length\nlet values: std::Array<i64> = [1, 2]\nlet same: [i64] = values\nlet nested: Array<Array<string>> = [[\"a\"], []]\ntotal same + nested.length",
    )])
    .unwrap();
    let total = module
        .functions
        .iter()
        .find(|function| function.name == "total")
        .unwrap();
    assert_eq!(
        total.signature.parameters,
        [Type::Array(Box::new(Type::I64))]
    );
    llvm::emit(&module, llvm::Entry::Console).unwrap();
    for source in [
        "record Array { x: i64 }",
        "union Array = A | B",
        "union Shape = Array | Other",
        "type Array = i64",
    ] {
        let error = analyze_modules(&[("Main", &format!("{source}\n0"))]).unwrap_err();
        assert_eq!(error.code, "E1001", "{source}: {}", error.message);
    }
}

const NS_SHAPE: &str = "namespace Sample\n\nunion Shape =\n    | Circle of f64\n    | Rect of f64 * f64\n\nunion Maybe<'a> = None | Some of 'a\n\ndef area :: Shape -> f64 = \\shape ->\n    match shape with\n    | Circle r -> r * r * 3.0\n    | Rect (w, h) -> w * h\n";
const NS_POINT: &str = "namespace Sample\n\nrecord Point { x: f64, y: f64 }\n\ndef sum :: Point -> f64 = \\point -> point.x + point.y\n";

#[test]
fn namespaces_qualify_modules_and_module_named_types() {
    let main = "namespace Sample\n\nlet p = Sample::Point { x: 1.0, y: 2.0 }\nlet q: Point = Point { x: 3.0, y: 4.0 }\nlet maybe: Sample::Shape.Maybe<i64> = Sample::Shape.Some 1\nlet other: Sample::Shape.Maybe<i64> = Sample::Shape.Maybe.Some 2\nSample::Shape.area (Sample::Shape.Rect (3.0, 4.0)) + Shape.area (Rect (1.0, 2.0)) + Sample::Point.sum p + Point.sum q\n";
    // The bare `Point` follows the namespace order, so `Other::Point` does not make it ambiguous.
    let other = "namespace Other\n\nrecord Point { x: f64, y: f64 }\n";
    let module = analyze_modules(&[
        ("Shape", NS_SHAPE),
        ("Point", NS_POINT),
        ("Other/Point", other),
        ("Main", main),
    ])
    .unwrap();
    let entry = &module.functions[module.entry.unwrap()];
    assert_eq!(entry.qualified_name(), "Sample.Main.$entry");
    assert_eq!(entry.signature.result, Type::F64);
    assert!(
        llvm::emit(&module, llvm::Entry::Console)
            .unwrap()
            .contains("@tz.fn.Sample.Main.$entry()")
    );
    // A namespace holds only modules, a module-named type has the module's
    // name and does not repeat it, and `.` does not join a namespace to its modules.
    for (source, code, hint) in [
        (
            "def answer :: f64 = \\() -> Sample.area (Sample::Shape.Rect (1.0, 1.0))",
            "E1002",
            "'Sample' is a namespace; write '::'",
        ),
        (
            "def p :: Sample::Point.Point.Point -> f64 = \\p -> p.x",
            "E1004",
            "",
        ),
        (
            "def p :: Sample::Point.Point -> f64 = \\p -> p.x",
            "E1004",
            "'Sample::Point.Point' repeats the module name; the record 'Point' shares its module's name, so write 'Sample::Point'",
        ),
        (
            "def answer :: f64 = \\() -> (Point.Point { x: 1.0, y: 2.0 }).x",
            "E1004",
            "so write 'Point'",
        ),
        (
            "def answer :: f64 = \\() ->\n    match Point { x: 1.0, y: 2.0 } with\n    | Sample::Point.Point { x = x, y = _ } -> x",
            "E1004",
            "so write 'Sample::Point'",
        ),
        (
            "def answer :: f64 = \\() -> Sample::Shape.Shape.area (Sample::Shape.Rect (1.0, 1.0))",
            "E1004",
            "the union 'Shape' shares its module's name, so write 'Sample::Shape.area'",
        ),
        (
            "def answer :: f64 = \\() -> Shape.area (Shape.Shape.Rect (1.0, 1.0))",
            "E1004",
            "so write 'Shape.Rect'",
        ),
        (
            "def answer :: f64 = \\() ->\n    match Shape.Rect (1.0, 1.0) with\n    | Sample::Shape.Shape.Rect (w, _) -> w\n    | _ -> 0.0",
            "E1004",
            "so write 'Sample::Shape.Rect'",
        ),
        (
            "def p :: Maybe.Maybe<i64> -> i64 = \\p -> 0",
            "E1004",
            "so write 'Maybe'",
        ),
        (
            "def p :: i64 = Sample::Point { x: 1.0, y: 2.0 }",
            "E1003",
            "expected i64, found Sample::Point",
        ),
        (
            "def p :: i64 = Sample::Shape.Rect (1.0, 1.0)",
            "E1003",
            "expected i64, found Sample::Shape",
        ),
        (
            "def p :: i64 = Sample::Shape.Maybe.Some 1",
            "E1003",
            "found Sample::Shape.Maybe<",
        ),
        // A missing case that the file cannot name plainly is spelled from its namespace.
        (
            "union Local = Rect\n\ndef answer :: f64 = \\() ->\n    match Sample::Shape.Circle 1.0 with\n    | Sample::Shape.Circle r -> r",
            "E1021",
            "missing: Sample::Shape.Rect",
        ),
        (
            "def answer :: f64 = \\() -> Missing::Shape.area (Sample::Shape.Rect (1.0, 1.0))",
            "E1002",
            "",
        ),
        (
            "def answer :: f64 = \\() -> Sample.Shape.area (Sample::Shape.Rect (1.0, 1.0))",
            "E1002",
            "as in 'Sample::Shape'",
        ),
        (
            "def p :: Sample.Point -> f64 = \\p -> p.x",
            "E1004",
            "as in 'Sample::Point'",
        ),
    ] {
        let main = format!("namespace Sample\n\n{source}\n");
        let error = analyze_modules(&[("Shape", NS_SHAPE), ("Point", NS_POINT), ("Main", &main)])
            .unwrap_err();
        assert_eq!(error.code, code, "{source}: {}", error.message);
        assert!(error.message.contains(hint), "{source}: {}", error.message);
    }
    // Inner namespaces see the enclosing ones; outer namespaces qualify inner modules.
    let inner = "namespace Sample::Codebase\n\ndef twice :: f64 -> f64 = \\x -> Shape.area (Rect (x, 2.0))\n";
    let main = "namespace Sample\n\ndef answer :: f64 = \\() -> Codebase::Foo.twice 1.0 + Sample::Codebase::Foo.twice 2.0\n";
    analyze_modules(&[("Shape", NS_SHAPE), ("Foo", inner), ("Main", main)]).unwrap();
    // A dotted nested namespace gets the same `::` hint.
    let dotted = "namespace Sample\n\ndef answer :: f64 = \\() -> Sample.Codebase.Foo.twice 1.0\n";
    let error =
        analyze_modules(&[("Shape", NS_SHAPE), ("Foo", inner), ("Main", dotted)]).unwrap_err();
    assert_eq!(error.code, "E1002", "{}", error.message);
    assert!(
        error.message.contains("'Sample::Codebase' is a namespace")
            && error.message.contains("as in 'Sample::Codebase::Foo'"),
        "{}",
        error.message
    );
    // A bare CR also ends a header line.
    analyze_modules(&[
        ("Helper", "namespace lower::tools\r\rdef one :: i64 = 1\r"),
        (
            "Main",
            "namespace App\rusing lower::tools\r\rdef answer :: i64 = \\() -> Helper.one()\r",
        ),
    ])
    .unwrap();
    // The same full name from two files.
    let error = analyze_modules(&[
        ("Shape", NS_SHAPE),
        ("Other/Shape", NS_SHAPE),
        (
            "Main",
            "namespace Sample\n\ndef answer :: f64 = \\() -> 0.0\n",
        ),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1011");
    assert!(
        error.message.contains("'Sample::Shape'"),
        "{}",
        error.message
    );
    assert_eq!(error.span.source, Some(1));
}

#[test]
fn a_bare_module_name_names_its_type_before_other_modules_types() {
    // `Result` is the full name of the std union; another module's `Result` is qualified.
    let main = "def ok :: Result<i64, string> = Result.Ok 1\ndef check :: Checks.Result = Checks.Result { valid: true }\n";
    analyze_modules(&[
        ("Checks.tz", "record Result { valid: bool }\n"),
        ("Main.tz", main),
    ])
    .unwrap();
    // A module's own declaration still comes first.
    let error = analyze_modules(&[(
        "Main.tz",
        "record Result { valid: bool }\ndef ok :: Result<i64, string> = Result.Ok 1\n",
    )])
    .unwrap_err();
    assert_eq!(error.code, "E1004", "{}", error.message);
    assert!(
        error
            .message
            .contains("type 'Result' takes no type arguments"),
        "{}",
        error.message
    );
}

#[test]
fn the_standard_library_is_the_implicit_std_namespace() {
    // A file's own declarations come before the implicit `std`, which `std::`
    // names explicitly, including builtin module functions and types.
    let module = analyze_modules(&[(
        "Main.tz",
        "record Result { value: i64 }
def checked :: std::Result<i64, string> -> i64 = \\result ->
    match result with
    | std::Result.Ok value -> value
    | std::Result.Error _ -> 0
let local = Result { value: 2 }
let work: std::Owned.Function<unit, i64> = std::Owned.function (\\() -> 3)
let values: std::Vec<i64> = std::Vec.empty()
let sum = std::Int.checked_add 1 2 |> std::Maybe.or 0
let next = std::Maybe.get (std::Maybe.map (\\n -> n + 1) (Maybe.Some 0))
checked (std::Result.Ok 40) + local.value + std::Owned.call (ref work) () + values.length + sum + next",
    )])
    .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    llvm::emit(&module, llvm::Entry::Console).unwrap();
    analyze_modules(&[("Main.tz", "using std\nMaybe.or 0 (Some 5)")]).unwrap();
    // The requester's union hides the std module of the same name in a case
    // path; other modules still see the std case.
    analyze_modules(&[
        (
            "Main.tz",
            "union Maybe = None | Some of i64\nlet own: Maybe = Maybe.Some 4\nlet standard: std::Maybe<i64> = std::Maybe.Some 5\nlet other: std::Maybe<i64> = Other.value()\n0",
        ),
        ("Other.tz", "def value :: Maybe<i64> = Maybe.Some 1\n"),
    ])
    .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    // E20: no hint where `std::Mutex` is a module of a namespace `std` of the program.
    for (module, call) in [("Mutex", "Mutex.create 1"), ("Routine", "Routine.yield ()")] {
        let main = format!("namespace App\n\nunion {module} = Idle | Busy\nlet x = {call}\n0");
        let nested = "namespace App::std\n\ndef create :: i64 -> i64\nfn create n = n\n\ndef yield :: unit -> unit\nfn yield _unit = ()\n";
        let path = format!("App/std/{module}.tz");
        let error = analyze_modules(&[("Main.tz", &main), (&path, nested)]).unwrap_err();
        assert_eq!(error.code, "E1002", "{main}\n{}", error.message);
        assert!(
            !error.message.contains("std::"),
            "{main}\n{}",
            error.message
        );
    }
    // E20: a private builtin gets no hint.
    let error = analyze_modules(&[(
        "Main.tz",
        "union Channel = Open | Closed\nlet x = Channel.__release 1\n0",
    )])
    .unwrap_err();
    assert_eq!(
        error.message,
        "union 'Main.Channel' has no case '__release'"
    );
    // E20: a builtin of a std module written with `std::` is the builtin beside the requester's
    // own union of the module's name, as a std function (`std::Path.join`) already was.
    for source in [
        "union DataChannel = Open | Closed\nlet pair: (std::DataChannel.Sender<i64> * std::DataChannel.Receiver<i64>) = std::DataChannel.bounded 3\n0",
        "union DataChannel = Open | Closed\ndef f :: ref std::DataChannel.Sender<i64> -> i64\nfn f sender = {\n    let _other = std::DataChannel.clone_sender sender;\n    0\n}\n0",
        "union Channel = Open | Closed\nlet ch: std::Channel<i64> = std::Channel.make 1\n0",
        "union Mutex = Locked | Free\nlet m = std::Mutex.create 1\n0",
        "union Atomic = Low | High\nlet a = std::Atomic.create 1\n0",
        "union Path = Here | There\nlet p = std::Path.join \"a\" \"b\"\n0",
    ] {
        analyze_modules(&[("Main.tz", source)])
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    }
    for (source, code, message) in [
        // The bare name is still the requester's union, with a hint at the builtin (E20), also
        // for a builtin module without a std file, and none for a private builtin.
        (
            "union Mutex = Locked | Free\nlet m = Mutex.create 1\n0",
            "E1002",
            "union 'Main.Mutex' has no case 'create'; write 'std::Mutex.create' for the standard library's function",
        ),
        (
            "union Routine = Idle | Busy\nlet x = Routine.yield ()\n0",
            "E1002",
            "union 'Main.Routine' has no case 'yield'; write 'std::Routine.yield' for the standard library's function",
        ),
        // A case of the requester's own union is written bare: with `std::` it is the std module.
        (
            "union Maybe = None | Some of i64 | Other\nlet x = std::Maybe.Other\n0",
            "E1002",
            "module 'std::Maybe' has no function or union case 'Other'",
        ),
        (
            "union Maybe = None | Some of i64\nlet x: std::Maybe<i64> = Maybe.Some 4\n0",
            "E1003",
            "",
        ),
        (
            "union Maybe = Nothing | Just of i64\nlet x = Maybe.Some 4\n0",
            "E1002",
            "union 'Main.Maybe' has no case 'Some'; write 'std::Maybe.Some' for the standard library's case",
        ),
        (
            "namespace std\n0",
            "E1011",
            "module 'std::Main' is in the namespace 'std', which is reserved for the standard library",
        ),
        (
            "namespace std::Tools\n0",
            "E1011",
            "module 'std::Tools::Main' is in the namespace 'std'",
        ),
        (
            "std.Maybe.Some 1",
            "E1002",
            "write '::' between a namespace",
        ),
        (
            "std::Maybe.Maybe.Some 1",
            "E1004",
            "so write 'std::Maybe.Some'",
        ),
        (
            "let x: std::Maybe.Maybe<i64> = None\n0",
            "E1004",
            "so write 'std::Maybe'",
        ),
        ("std::Missing.f 1", "E1002", ""),
    ] {
        let error = analyze_modules(&[("Main.tz", source)]).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
        assert!(
            error.message.contains(message),
            "{source}\n{}",
            error.message
        );
    }
    // A directory named `std` would put its modules in the std namespace.
    let error =
        analyze_modules(&[("Main.tz", "0"), ("std/Helper.tz", "def f :: i64 = 1\n")]).unwrap_err();
    assert_eq!(error.code, "E1011", "{}", error.message);
    assert!(
        error
            .message
            .contains("module 'std::Helper' is in the namespace 'std'"),
        "{}",
        error.message
    );
}

#[test]
fn gd87_dotted_member_path_does_not_collide_with_subdirectory_module() {
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    use tsuzuri::driver::{Backend, Project, Target, TestOptions, run_tests};

    let run_mod_test = |files: &[(&str, &str)]| {
        let module = analyze_modules(files).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        for target in [Target::Native, Target::Wasm32] {
            let report = run_tests(
                &module,
                &TestOptions {
                    target,
                    optimization: 0,
                    backend: Backend::Llvm,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{target:?}: {}", e.message));
            assert!(
                report.results[0].failure.is_none(),
                "{target:?}: {:?}",
                report.results[0]
            );
        }
    };
    let assert_mod_err = |files: &[(&str, &str)], code: &str, needle: &str| {
        let err = analyze_modules(files).expect_err(needle);
        assert_eq!(err.code, code, "{}", err.message);
        assert!(err.message.contains(needle), "{}", err.message);
    };

    // Repro 1 (native + wasm32) and V5 (private A::B.f does not shadow A.B.f).
    let a_tt = "class B<'v> {\n    def f :: ref 'v -> i64\n}\n";
    let ab_tz = "def f :: ref i64 -> i64 = \\x -> 7000 + deref x\n";
    run_mod_test(&[
        ("A.tt", a_tt),
        ("A/B.tz", ab_tz),
        (
            "Main.tz",
            "instance A.B<i64> {\n    fn f x = deref x + 1\n}\ntest \"r1\" =\n    let n: i64 = 5\n    assert (A.B.f ref n == 6 && A::B.f ref n == 7005)\n",
        ),
    ]);
    run_mod_test(&[
        ("A.tt", a_tt),
        (
            "A/B.tz",
            "private def f :: ref i64 -> i64 = \\x -> 7000 + deref x\n",
        ),
        (
            "Main.tz",
            "instance A.B<i64> {\n    fn f x = deref x + 1\n}\ntest \"v5\" =\n    let n: i64 = 5\n    assert (A.B.f ref n == 6)\n",
        ),
    ]);

    // Repro 2, Repro 3, V3, V4, A3.
    let traits_tt = "class Describe<'v> {\n    def describe :: ref 'v -> i64\n}\n";
    let lib_tools_tz = "union Kind = Hammer | Saw\n";
    run_mod_test(&[
        ("Traits.tt", traits_tt),
        ("Lib.tz", "union Tools = Nail | Hammer\n"),
        ("Lib/Tools.tz", lib_tools_tz),
        (
            "Main.tz",
            "instance Traits.Describe<Lib.Tools> {\n    fn describe tool =\n        match deref tool with\n        | Lib.Nail -> 10\n        | Lib.Hammer -> 11\n}\ninstance Traits.Describe<Lib::Tools.Kind> {\n    fn describe kind =\n        match deref kind with\n        | Lib::Tools.Hammer -> 20\n        | Lib::Tools.Saw -> 21\n}\ntest \"r2\" =\n    let a: Lib.Tools = Lib.Tools.Hammer\n    let b = Lib::Tools.Hammer\n    let ok_pat = match a with | Lib.Tools.Hammer -> true | _ -> false\n    assert (ok_pat && Traits.Describe.describe ref a == 11 && Traits.Describe.describe ref b == 20)\n",
        ),
    ]);
    run_mod_test(&[
        ("Lib.tz", "union Tools = Nail | Hammer deriving (Eq)\n"),
        ("Lib/Tools.tz", lib_tools_tz),
        (
            "Main.tz",
            "test \"r3\" = assert ((Lib.Hammer == Lib.Nail) == false)\n",
        ),
    ]);
    run_mod_test(&[
        ("Lib.tz", "union Tools = Nail | Hammer deriving (Eq)\n"),
        ("Lib/Tools.tz", "private union Kind = Hammer | Saw\n"),
        (
            "Main.tz",
            "test \"v4\" = assert ((Lib.Hammer == Lib.Nail) == false)\n",
        ),
    ]);
    run_mod_test(&[
        ("Lib.tz", "union Tools = Nail | Hammer\n"),
        ("Lib/Tools.tz", lib_tools_tz),
        (
            "Lib/Use.tz",
            "def pick :: unit -> i64 = \\() -> match Tools.Hammer with | Tools.Hammer -> 20 | _ -> 0\n",
        ),
        ("Main.tz", "test \"a3\" = assert (Lib::Use.pick () == 20)\n"),
    ]);

    // V1 and A5.
    run_mod_test(&[
        (
            "A.tz",
            "record P { x: i64 }\nconst ORIGIN: P = P { x: 3 }\n",
        ),
        ("A/ORIGIN.tz", "const x: i64 = 99\nconst y: i64 = 99\n"),
        (
            "Main.tz",
            "test \"v1_a5\" = assert (A.ORIGIN.x == 3 && A::ORIGIN.y == 99)\n",
        ),
    ]);

    // A2 and A4.
    run_mod_test(&[
        ("Choice.tz", "union K = Some2 | None2\n"),
        (
            "Main.tz",
            "union Choice = Some2 | Other\ntest \"a2\" = assert (match Main.Choice.Some2 with | Main.Choice.Some2 -> true | _ -> false)\n",
        ),
    ]);
    run_mod_test(&[
        ("A.tz", "def other :: unit -> i64 = \\() -> 1\n"),
        (
            "A/B.tz",
            "record T { v: i64 } deriving (Eq, Ord)\nunion U = P of i64 | Q deriving (Eq, Ord)\n",
        ),
        (
            "Main.tz",
            "test \"a4\" = assert (A::B.T { v: 1 } == A::B.T { v: 1 } && A::B.P 1 < A::B.Q)\n",
        ),
    ]);

    // V6, V7 (with `A::B` hint), V8, V9.
    assert_mod_err(
        &[
            ("Lib.tz", "union Tools = Hammer | Nail\n"),
            ("Lib/Tools.tz", "union Kind = Saw | Drill\n"),
            (
                "Main.tz",
                "let a = Lib::Tools.Hammer\nmatch a with | Lib.Hammer -> 1 | Lib.Nail -> 2\n",
            ),
        ],
        "E1002",
        "module 'Lib::Tools' has no function or union case 'Hammer'",
    );
    let a_other = "def other :: unit -> i64 = \\() -> 1\n";
    let ab_items = "const SIZE: i64 = 4\ndef (|Even|_|) :: i64 -> bool\nfn (|Even|_|) n = n % 2 == 0\nrecord T { v: i64 }\nunion U = P of i64 | Q\ndef f :: i64 -> i64 = \\x -> 7000 + x\n";
    assert_mod_err(
        &[
            ("A.tz", a_other),
            ("A/B.tz", ab_items),
            ("Main.tz", "let _ = A.B.f 5\n"),
        ],
        "E1002",
        "join namespaces and modules with '::', as in 'A::B'",
    );
    assert_mod_err(
        &[
            ("A.tz", a_other),
            ("A/B.tz", ab_items),
            ("Main.tz", "let _ = A.B.T { v: 3 }\n"),
        ],
        "E1004",
        "",
    );
    assert_mod_err(
        &[
            ("A.tz", a_other),
            ("A/B.tz", ab_items),
            ("Main.tz", "let _ = A.B.P 4\n"),
        ],
        "E1002",
        "",
    );
    assert_mod_err(
        &[
            ("A.tz", a_other),
            ("A/B.tz", ab_items),
            ("Main.tz", "let _: A.B.T = A::B.T { v: 3 }\n"),
        ],
        "E1004",
        "",
    );
    assert_mod_err(
        &[
            ("A.tz", a_other),
            (
                "Sub/B.tz",
                "namespace A\ndef f :: i64 -> i64 = \\x -> 7000 + x\n",
            ),
            ("Main.tz", "let _ = A.B.f 5\n"),
        ],
        "E1002",
        "A::B",
    );
    assert_mod_err(
        &[
            ("A.tz", a_other),
            ("A/B.tz", ab_items),
            ("Main.tz", "let _: [i64; A.B.SIZE] = [1, 2, 3, 4]\n"),
        ],
        "E1002",
        "",
    );
    assert_mod_err(
        &[
            ("A.tz", a_other),
            ("A/B.tt", "class C<'a> { def m :: ref 'a -> i64 }\n"),
            ("Main.tz", "instance A.B.C<i64> { fn m _ = 0 }\n"),
        ],
        "E1016",
        "",
    );
    assert_mod_err(
        &[
            ("A.tz", a_other),
            ("A/B.tz", ab_items),
            ("Main.tz", "let _ = match 2 with | A.B.Even -> 1 | _ -> 0\n"),
        ],
        "E1020",
        "",
    );

    // V2 and A1 with explicit `Proj::` default namespace via Tsuzuri.toml.
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-gd87-proj-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let write = |rel: &str, text: &str| {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    write(
        "v2/Tsuzuri.toml",
        "[package]\nname = \"proj\"\nversion = \"0.1.0\"\nnamespace = \"Proj\"\n",
    );
    write("v2/A.tt", a_tt);
    write("v2/A/B.tz", ab_tz);
    write(
        "v2/Main.tz",
        "instance A.B<i64> {\n    fn f x = deref x + 1\n}\ntest \"v2\" =\n    let n: i64 = 5\n    assert (Proj::A.B.f ref n == 6)\n",
    );
    let proj_v2 = Project::load(&root.join("v2")).unwrap().analyze().unwrap();
    let r = run_tests(&proj_v2, &TestOptions::default()).unwrap();
    assert!(r.results[0].failure.is_none(), "{:?}", r.results[0]);

    write(
        "a1/Tsuzuri.toml",
        "[package]\nname = \"proj\"\nversion = \"0.1.0\"\nnamespace = \"Proj\"\n",
    );
    write("a1/Lib.tz", "union Tools = Nail | Hammer\n");
    write("a1/Lib/Tools.tz", "union Kind = Mallet | Saw\n");
    write(
        "a1/Main.tz",
        "test \"a1\" =\n    let h = Lib.Tools.Hammer\n    let n = Proj::Lib.Tools.Nail\n    let r1 = match h with | Lib.Tools.Hammer -> 1 | _ -> 0\n    let r2 = match n with | Proj::Lib.Tools.Nail -> 2 | _ -> 0\n    assert (r1 == 1 && r2 == 2)\n",
    );
    let proj_a1 = Project::load(&root.join("a1")).unwrap().analyze().unwrap();
    let r = run_tests(&proj_a1, &TestOptions::default()).unwrap();
    assert!(r.results[0].failure.is_none(), "{:?}", r.results[0]);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_bare_union_case_beside_a_module_of_the_unions_name_is_the_own_case_in_any_directory() {
    // E21: where the module `Tools` has no case `Hammer`, the bare `Tools.Hammer` is the case of
    // the requester's own `union Tools`, whether the module is in the root or in a subdirectory.
    let helper = "def helper :: unit -> i64 = \\() -> 1\n";
    let kind = "union Kind = Hammer | Nail\n";
    let own = "union Tools = Hammer | Saw\n\n";
    let accepted = "def pick :: unit -> Tools = \\() -> Tools.Hammer\n\ndef answer :: i64 = \\() ->\n    match pick () with\n    | Tools.Hammer -> Tools.helper ()\n    | Tools.Saw -> 2\n";
    for (tools, tools_header, user, user_header, qualified) in [
        // Keys without a `.`: no namespace is declared.
        ("Tools.tz", "", "Main.tz", "", None),
        // A namespace declared outside the default one is part of the key, as a directory is.
        (
            "Tools.tz",
            "namespace App\n\n",
            "Main.tz",
            "namespace App\n\n",
            Some("App::Tools"),
        ),
        (
            "Lib/Tools.tz",
            "namespace Lib\n\n",
            "Main.tz",
            "namespace App\nusing Lib\n\n",
            Some("Lib::Tools"),
        ),
        (
            "Lib/Deep/Tools.tz",
            "namespace Lib::Deep\n\n",
            "Main.tz",
            "namespace App\nusing Lib::Deep\n\n",
            Some("Lib::Deep::Tools"),
        ),
        // The requester is in a subdirectory too.
        (
            "Lib/Tools.tz",
            "namespace Lib\n\n",
            "Sub/User.tz",
            "namespace App::Sub\nusing Lib\n\n",
            Some("Lib::Tools"),
        ),
    ] {
        let check = |declarations: &str, body: &str| {
            analyze_modules(&[
                (tools, &format!("{tools_header}{declarations}")),
                (user, &format!("{user_header}{own}{body}")),
            ])
        };
        let module = check(helper, accepted)
            .unwrap_or_else(|error| panic!("{tools}: {}: {}", error.code, error.message));
        llvm::emit(&module, llvm::Entry::Library).unwrap();
        // The module's own case still comes first, and the other cases stay the own union's.
        let own_and_module =
            "def nail :: Tools.Kind = \\() -> Tools.Hammer\ndef saw :: Tools = \\() -> Tools.Saw\n";
        check(&format!("{kind}{helper}"), own_and_module)
            .unwrap_or_else(|error| panic!("{tools}: {}: {}", error.code, error.message));
        // The module's active pattern is found where the own union has no case of the name.
        let even = "def (|Even|_|) :: i64 -> bool\nfn (|Even|_|) value = value % 2 == 0\n";
        let recognized = "def parity :: i64 -> i64 = \\n ->\n    match n with\n    | Tools.Even -> 0\n    | _ -> 1\n";
        check(even, recognized)
            .unwrap_or_else(|error| panic!("{tools}: {}: {}", error.code, error.message));
        let qualified =
            qualified.map(|module| format!("def pick :: Tools = \\() -> {module}.Hammer\n"));
        for (declarations, body, code, message) in [
            (
                format!("{kind}{helper}"),
                "def pick :: Tools = \\() -> Tools.Hammer\n",
                "E1003",
                "",
            ),
            (
                helper.to_owned(),
                "def pick :: Tools = \\() -> Tools.Missing\n",
                "E1002",
                "has no case 'Missing'",
            ),
        ]
        .into_iter()
        // With its namespace the path names the module only (E20).
        .chain(qualified.as_deref().map(|body| {
            (
                helper.to_owned(),
                body,
                "E1002",
                "has no function or union case 'Hammer'",
            )
        })) {
            let error = check(&declarations, body).expect_err(body);
            assert_eq!(error.code, code, "{tools}: {body}\n{}", error.message);
            assert!(
                error.message.contains(message),
                "{tools}: {body}\n{}",
                error.message
            );
        }
    }
    // The leading segments of a subdirectory module's key are not a module that the bare path
    // wrote: `Tools.Hammer` is not the case of the `union Tools` of the root module `Lib`.
    let sources = |main: &str| {
        [
            (
                "Lib.tz".to_owned(),
                "namespace App\n\nunion Tools = Hammer | Nail\n".to_owned(),
            ),
            (
                "Lib/Tools.tz".to_owned(),
                format!("namespace Lib\n\n{helper}"),
            ),
            (
                "Main.tz".to_owned(),
                format!("namespace App\nusing Lib\n\n{main}"),
            ),
        ]
    };
    let check = |main: &str| {
        let sources = sources(main);
        let pairs: Vec<_> = sources
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        analyze_modules(&pairs)
    };
    let error = check("def pick :: Lib.Tools = \\() -> Tools.Hammer\n").unwrap_err();
    assert_eq!(error.code, "E1002", "{}", error.message);
    assert!(
        error
            .message
            .contains("module 'Tools' has no function or union case 'Hammer'"),
        "{}",
        error.message
    );
    for main in [
        "def pick :: Lib.Tools = \\() -> Lib.Tools.Hammer\n".to_owned(),
        format!("{own}def pick :: Tools = \\() -> Tools.Hammer\n"),
    ] {
        check(&main).unwrap_or_else(|error| panic!("{main}\n{}: {}", error.code, error.message));
    }
}

#[test]
fn using_imports_the_modules_of_a_namespace() {
    let features = "namespace Sample::Features\n\ndef scale :: i64 -> i64 = \\x -> x * 2\n";
    let other = "namespace Other\n\ndef scale :: i64 -> i64 = \\x -> x * 3\n";
    let own = "namespace Sample\n\ndef scale :: i64 -> i64 = \\x -> x * 5\n";
    let main = |usings: &str, body: &str| {
        format!("namespace Sample\n{usings}\ndef answer :: i64 = \\() -> {body}\n")
    };
    let entry_calls = |module: &tsuzuri::check::CheckedModule| -> String {
        let ir = llvm::emit(module, llvm::Entry::Library).unwrap();
        let body = ir.split("@tz.fn.Sample.Main.answer()").nth(1).unwrap();
        body[..body.find("\n}").unwrap()].to_owned()
    };
    let module = analyze_modules(&[
        ("Features/Math", features),
        ("Main", &main("using Sample::Features\n", "Math.scale 21")),
    ])
    .unwrap();
    assert!(entry_calls(&module).contains("@tz.fn.Sample.Features.Math.scale("));
    // `using` resolves relative to the file's namespace, and closer modules win.
    let module = analyze_modules(&[
        ("Features/Math", features),
        ("Math", own),
        ("Main", &main("using Features\n", "Math.scale 21")),
    ])
    .unwrap();
    assert!(entry_calls(&module).contains("@tz.fn.Sample.Math.scale("));
    // Two imported modules with one name are ambiguous until qualified.
    let sources = |body: &str| {
        [
            ("Features/Math".to_owned(), features.to_owned()),
            ("Other/Math".to_owned(), other.to_owned()),
            (
                "Main".to_owned(),
                main("using Sample::Features\nusing Other\n", body),
            ),
        ]
    };
    let ambiguous = sources("Math.scale 21");
    let pairs: Vec<_> = ambiguous
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let error = analyze_modules(&pairs).unwrap_err();
    assert_eq!(error.code, "E1004");
    assert!(
        error
            .message
            .contains("'Sample::Features::Math', 'Other::Math'"),
        "{}",
        error.message
    );
    let qualified = sources("Other::Math.scale 21 + Features::Math.scale 1");
    let pairs: Vec<_> = qualified
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    analyze_modules(&pairs).unwrap();
    for (usings, needle) in [
        ("using Nowhere\n", "names no namespace"),
        (
            "using Sample::Features::Math\n",
            "is a module, not a namespace",
        ),
        (
            "using Features\nusing Sample::Features\n",
            "duplicate using 'Sample::Features'",
        ),
    ] {
        let error = analyze_modules(&[("Features/Math", features), ("Main", &main(usings, "0"))])
            .unwrap_err();
        assert_eq!(error.code, "E1011", "{usings}");
        assert!(
            error.message.contains(needle),
            "{usings}: {}",
            error.message
        );
    }
    // A bare type name is also a module name, which two imports make
    // ambiguous unless the file declares the type itself.
    let point = "namespace A\n\nrecord Point { x: i64 }\n";
    let main = |own: &str| {
        format!(
            "namespace Sample\nusing A\nusing B\n\n{own}def answer :: i64 = \\() ->\n    let p: Point = Point {{ x: 1 }}\n    p.x\n"
        )
    };
    for other in [
        "namespace B\n\nrecord Point { x: i64 }\n",
        "namespace B\n\ndef origin :: i64 = 0\n",
    ] {
        let error = analyze_modules(&[("A/Point", point), ("B/Point", other), ("Main", &main(""))])
            .unwrap_err();
        assert_eq!(error.code, "E1004", "{other}: {}", error.message);
        assert!(
            error.message.contains("'A::Point', 'B::Point'"),
            "{}",
            error.message
        );
        let own = main("record Point { x: i64 }\n\n");
        analyze_modules(&[("A/Point", point), ("B/Point", other), ("Main", &own)]).unwrap();
    }
}

#[test]
fn unit_lambda_definitions_take_no_parameters() {
    for source in [
        "def answer :: i32 = \\() ->\n    let x = 40\n    x + 2\n",
        "def answer :: i32 = \\() -> 42\n",
    ] {
        let module = analyze_modules(&[("Main", source)]).unwrap();
        let answer = module
            .functions
            .iter()
            .find(|function| function.name == "answer")
            .unwrap();
        assert!(answer.parameters.is_empty(), "{source}");
        assert_eq!(answer.signature.result, Type::I32, "{source}");
    }
}

#[test]
fn supports_entry_bindings_with_newlines_or_semicolons_and_a_final_result() {
    for source in [
        "let x = 40\nlet x = x + 2\nx",
        "let x = 40; let x = x + 2; x",
        "let x: i64 = 40\r\nlet y = x + 2\r\ny",
        "let x = 40 // comment\nlet y = x + 2 // comment\n y",
        "let x = 40\n(x + 2)",
        "let x = 40\n-x",
        "let x = 40 +\n2\nx",
        "let x = (40\n+ 2)\nx",
        "let x = if true {\n40\n} else {\n0\n}\nx + 2",
        "fn f() -> i64 { 42 }\nlet g = f\n{ g() }",
        "fn f() -> i64 { 42 }\nlet g = Main.f\n{ g() }",
    ] {
        let module = analyze_modules(&[("Main", source)]).unwrap();
        let entry = &module.functions[module.entry.unwrap()];
        // An unannotated literal is an `i32`; an `i64` annotation or function fixes `i64`.
        assert!(
            matches!(entry.signature.result, Type::Integer(32 | 64, true)),
            "{source}"
        );
        assert!(matches!(entry.body.kind, TypedExprKind::Block { .. }));
    }
    for source in [
        "let x = 1 let y = 2",
        "fn f() -> i64 { let x = 1\nx }",
        "let x = 1\nfn f() -> i64 { x }",
    ] {
        assert_eq!(
            analyze_modules(&[("Main", source)]).unwrap_err().code,
            "E0002",
            "{source}"
        );
    }
}

#[test]
fn keeps_source_identity_for_lexing_parsing_types_and_recursive_layouts() {
    for (source, code) in [
        ("fn value() -> i64 { ` }", "E0001"),
        ("fn value() -> i64 {", "E0002"),
        ("fn value() -> i64 { true }", "E1003"),
        ("record R { r: R }", "E1010"),
    ] {
        let error = analyze_modules(&[("Main", "42"), ("Other", source)]).unwrap_err();
        assert_eq!(error.code, code);
        assert_eq!(error.span.source, Some(1));
        assert!(error.span.end <= source.len());
    }
    let error =
        analyze_modules(&[("A", "record R { r: B.R }"), ("B", "record R { r: A.R }")]).unwrap_err();
    assert_eq!(error.code, "E1010");
}

#[test]
fn gd83_dotted_lookup_does_not_shadow_root_or_std_with_nested_module() {
    // Repro 2: `Vault.Num` in both `Shop.tz` and `Cafe.tz` resolves to root `Vault.tz` (`i64`).
    let repro2 = analyze_modules(&[
        ("Vault.tz", "type Num = i64\n"),
        ("Shop/Vault.tz", "private type Num = i8\n"),
        (
            "Shop.tz",
            "def cut :: i64 -> i64 = \\n -> (n as Vault.Num) as i64\n",
        ),
        (
            "Cafe.tz",
            "def cut :: i64 -> i64 = \\n -> (n as Vault.Num) as i64\n",
        ),
        (
            "Main.tz",
            "test \"repro2\" =\n    Test.is_true (Shop.cut 300 == 300 && Cafe.cut 300 == 300)\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("repro2: {}: {}", e.code, e.message));
    let report = tsuzuri::driver::run_tests(
        &repro2,
        &tsuzuri::driver::TestOptions {
            target: tsuzuri::driver::Target::Native,
            optimization: 0,
            ..Default::default()
        },
    )
    .unwrap_or_else(|e| panic!("repro2 run: {}: {}", e.code, e.message));
    assert_eq!(report.results.len(), 1);
    assert!(
        report.results[0].failure.is_none(),
        "{:?}",
        report.results[0].failure
    );

    // Repro 3: `Vault.Even` active pattern resolves to root `Vault.tz` in both `Shop.tz` and `Cafe.tz`.
    let repro3 = analyze_modules(&[
        (
            "Vault.tz",
            "def (|Even|_|) :: i64 -> bool = \\n -> n % 2 == 0\n",
        ),
        (
            "Shop/Vault.tz",
            "private def (|Even|_|) :: i64 -> bool = \\n -> n % 2 != 0\n",
        ),
        (
            "Shop.tz",
            "def kind :: i64 -> string = \\n ->\n    match n with\n    | Vault.Even -> \"even\"\n    | _ -> \"odd\"\n",
        ),
        (
            "Cafe.tz",
            "def kind :: i64 -> string = \\n ->\n    match n with\n    | Vault.Even -> \"even\"\n    | _ -> \"odd\"\n",
        ),
        (
            "Main.tz",
            "test \"repro3\" =\n    Test.is_true (Shop.kind 4 == \"even\" && Cafe.kind 4 == \"even\")\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("repro3: {}: {}", e.code, e.message));
    let report = tsuzuri::driver::run_tests(&repro3, &tsuzuri::driver::TestOptions::default())
        .unwrap_or_else(|e| panic!("repro3 run: {}: {}", e.code, e.message));
    assert_eq!(report.results.len(), 1);
    assert!(
        report.results[0].failure.is_none(),
        "{:?}",
        report.results[0].failure
    );

    // Repro 4: `instance Rank.Order<Item>` in `Shop.tz` registers on root `Rank.tt`.
    let class_src = "class Order<'a> {\n    def rank :: ref 'a -> i64\n}\n";
    let repro4 = analyze_modules(&[
        ("Rank.tt", class_src),
        ("Shop/Rank.tt", class_src),
        (
            "Shop.tz",
            "record Item { w: i64 }\ninstance Rank.Order<Item> {\n    fn rank i = i.w + 100\n}\n",
        ),
        (
            "Main.tz",
            "test \"repro4\" =\n    let i = Shop.Item { w: 5 }\n    Test.is_true (Rank.Order.rank (ref i) == 105)\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("repro4: {}: {}", e.code, e.message));
    let report = tsuzuri::driver::run_tests(&repro4, &tsuzuri::driver::TestOptions::default())
        .unwrap_or_else(|e| panic!("repro4 run: {}: {}", e.code, e.message));
    assert_eq!(report.results.len(), 1);
    assert!(
        report.results[0].failure.is_none(),
        "{:?}",
        report.results[0].failure
    );

    // V8: Root `Vault.Coin` is not shadowed by `Shop/Vault.tz`'s private `Coin`.
    let v8 = analyze_modules(&[
        (
            "Vault.tz",
            "record Coin { n: i64 }\ndef value :: Coin -> i64 = \\c -> c.n * 10\n",
        ),
        ("Shop/Vault.tz", "private record Coin { n: i64 }\n"),
        (
            "Shop.tz",
            "def total :: unit -> i64 = \\() -> Vault.value (Vault.Coin { n: 3 })\n",
        ),
        (
            "Main.tz",
            "test \"v8\" =\n    Test.is_true (Shop.total () == 30)\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("v8: {}: {}", e.code, e.message));
    let report = tsuzuri::driver::run_tests(&v8, &tsuzuri::driver::TestOptions::default())
        .unwrap_or_else(|e| panic!("v8 run: {}: {}", e.code, e.message));
    assert!(
        report.results[0].failure.is_none(),
        "{:?}",
        report.results[0].failure
    );

    // V9: Std `Os.Error` is not shadowed by `Shop/Os.tz`'s `Error`.
    let v9 = analyze_modules(&[
        ("Shop/Os.tz", "record Error { code: i32 }\n"),
        (
            "Shop.tz",
            "def make_err :: unit -> Os.Error = \\() -> Os.Error { kind: Os.NotFound, code: 2i32 }\n",
        ),
        (
            "Main.tz",
            "test \"v9\" =\n    let e = Shop.make_err ()\n    Test.is_true (Os.message (ref e) == \"not found (os error 2)\")\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("v9: {}: {}", e.code, e.message));
    let report = tsuzuri::driver::run_tests(&v9, &tsuzuri::driver::TestOptions::default())
        .unwrap_or_else(|e| panic!("v9 run: {}: {}", e.code, e.message));
    assert!(
        report.results[0].failure.is_none(),
        "{:?}",
        report.results[0].failure
    );

    // V10: `Shop.Num` in `Shop.tz` resolves to `Shop.tz`'s own `Num`, not `Shop/Shop.tz`'s `private Num`.
    let v10 = analyze_modules(&[
        ("Shop/Shop.tz", "private type Num = i8\n"),
        (
            "Shop.tz",
            "type Num = i64\ndef cut :: i64 -> i64 = \\n -> (n as Shop.Num) as i64\n",
        ),
        (
            "Main.tz",
            "test \"v10\" =\n    Test.is_true (Shop.cut 300 == 300)\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("v10: {}: {}", e.code, e.message));
    let report = tsuzuri::driver::run_tests(&v10, &tsuzuri::driver::TestOptions::default())
        .unwrap_or_else(|e| panic!("v10 run: {}: {}", e.code, e.message));
    assert!(
        report.results[0].failure.is_none(),
        "{:?}",
        report.results[0].failure
    );

    // A1, A2, A3: valid own bare names, explicit qualified names, `using Shop`, and sibling access.
    analyze_modules(&[
        (
            "Shop/Vault.tz",
            "record Secret { code: i64 }\ndef (|Even|_|) :: i64 -> bool = \\n -> n % 2 == 0\n",
        ),
        (
            "Shop/Shelf.tz",
            "def read :: Vault.Secret -> i64 = \\s -> s.code\n",
        ),
        (
            "Shop.tz",
            "using Shop\n\
             private record Secret { code: i64 }\n\
             private union Tag = On | Off\n\
             private type Num = i64\n\
             private def (|Even|_|) :: i64 -> bool = \\n -> n % 2 == 0\n\
             def check_all :: i64 -> i64 = \\n ->\n\
                 let own_s = Secret { code: n }\n\
                 let pub_s = Shop::Vault.Secret { code: own_s.code }\n\
                 let via_using: Vault.Secret = pub_s\n\
                 let _t = On\n\
                 let _x: Num = via_using.code\n\
                 match _x with\n\
                 | Even -> Shop::Shelf.read via_using\n\
                 | _ -> 0\n",
        ),
        ("Main.tz", "Shop.check_all 2\n"),
    ])
    .unwrap_or_else(|e| panic!("A1-A3: {}: {}", e.code, e.message));
}
