use tsuzuri::check::CheckedModule;
use tsuzuri::{analyze, analyze_modules, llvm};

fn module(source: &str) -> CheckedModule {
    analyze_modules(&[("Main.tz", source)])
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message))
}

/// The IR of both targets must be deterministic with deduplicated declarations.
fn ir(module: &CheckedModule, entry: llvm::Entry, wasm: bool) -> String {
    let ir = llvm::emit_target(module, entry, wasm).unwrap();
    assert_eq!(ir, llvm::emit_target(module, entry, wasm).unwrap());
    assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
    ir
}

/// The text of the function whose definition starts with `header`.
fn function<'a>(ir: &'a str, header: &str) -> &'a str {
    let start = ir.find(header).unwrap_or_else(|| panic!("no {header}"));
    let rest = &ir[start..];
    &rest[..rest.find("\n}\n").unwrap()]
}

#[test]
fn reserves_os_module_names() {
    for name in [
        "File", "Dir", "Path", "Env", "Time", "Random", "Os", "Process",
    ] {
        let path = format!("{name}.tz");
        let error = analyze_modules(&[("Main.tz", "0"), (&path, "def f :: i64\nfn f = 1")])
            .expect_err(name);
        assert_eq!(error.code, "E1011", "{name}: {}", error.message);
        assert!(
            error.message.contains("reserved for the standard library"),
            "{}",
            error.message
        );
    }
}

#[test]
fn os_primitives_are_private_to_std() {
    for name in [
        "Os.__read",
        "Os.__args",
        "Os.__write",
        "Os.__random",
        "Os.__clock",
        "Os.__sleep",
        "Os.__open",
        "Os.__handle",
        "Os.__read_into",
        "Os.__write_slice",
        "Os.__close",
        "Os.__spawn",
    ] {
        let error = analyze(&format!("let call = {name}\n0")).expect_err(name);
        assert_eq!(error.code, "E1022", "{name}: {}", error.message);
        assert!(
            error
                .message
                .contains("operating-system primitives are private"),
            "{}",
            error.message
        );
    }
}

#[test]
fn os_api_signatures_type_check() {
    module(
        "def main :: unit -> i32 = \\() ->
    let read_bytes: string -> IO<Result<[ubyte], Os.Error>> = File.read_bytes
    let read_text: string -> IO<Result<string, Os.Error>> = File.read_text
    let write_bytes: string -> [ubyte] -> IO<Result<unit, Os.Error>> = File.write_bytes
    let write_text: string -> string -> IO<Result<unit, Os.Error>> = File.write_text
    let append_text: string -> string -> IO<Result<unit, Os.Error>> = File.append_text
    let remove_file: string -> IO<Result<unit, Os.Error>> = File.remove
    let list: string -> IO<Result<[string], Os.Error>> = Dir.list
    let create: string -> IO<Result<unit, Os.Error>> = Dir.create
    let remove_dir: string -> IO<Result<unit, Os.Error>> = Dir.remove
    let join: ref string -> ref string -> string = Path.join
    let parent: ref string -> Maybe<string> = Path.parent
    let file_name: ref string -> Maybe<string> = Path.file_name
    let extension: ref string -> Maybe<string> = Path.extension
    let args: unit -> IO<Result<[string], Os.Error>> = Env.args
    let variable: string -> IO<Result<Maybe<string>, Os.Error>> = Env.var
    let current: unit -> IO<Result<string, Os.Error>> = Env.current_dir
    let monotonic: unit -> IO<Result<i64, Os.Error>> = Time.monotonic_ns
    let unix: unit -> IO<Result<i64, Os.Error>> = Time.unix_ns
    let sleep: i64 -> IO<Result<unit, Os.Error>> = Time.sleep_ms
    let bytes: i64 -> IO<Result<[ubyte], Os.Error>> = Random.bytes
    let next: unit -> IO<Result<i64u, Os.Error>> = Random.next_u64
    let pcg: i64u -> i64u -> Random.Pcg = Random.pcg
    let next_u32: Random.Pcg -> (i32u * Random.Pcg) = Random.pcg_next_u32
    let next_pcg_u64: Random.Pcg -> (i64u * Random.Pcg) = Random.pcg_next_u64
    let open: string -> File.Mode -> IO<Result<File.Handle, Os.Error>> = File.open
    let read: File.Handle -> i64 -> IO<Result<[ubyte], Os.Error>> = File.read
    let write: File.Handle -> [ubyte] -> IO<Result<unit, Os.Error>> = File.write
    let read_into: File.Handle -> ref mut [ubyte..] -> Result<i64, Os.Error> = File.read_into
    let write_slice: File.Handle -> ref [ubyte] -> Result<unit, Os.Error> = File.write_slice
    let stdin_fn: unit -> File.Handle = File.stdin
    let stdout_fn: unit -> File.Handle = File.stdout
    let stderr_fn: unit -> File.Handle = File.stderr
    let flush: File.Handle -> IO<Result<unit, Os.Error>> = File.flush
    let close: File.Handle -> IO<Result<unit, Os.Error>> = File.close
    let modes = [File.Read, File.Write, File.Append, File.CreateNew]
    let describe: string -> IO<Result<File.Metadata, Os.Error>> = File.metadata
    let describe_link: string -> IO<Result<File.Metadata, Os.Error>> = File.link_metadata
    let walk: string -> IO<Result<[string], Os.Error>> = Dir.walk
    let run: string -> [string] -> [ubyte] -> IO<Result<Process.Output, Os.Error>> = Process.run
    let kinds = [File.Regular, File.Directory, File.Symlink, File.Other]
    let decode: [ubyte] -> Result<string, Os.Error> = Os.decode
    let names: ref [ubyte] -> Result<[string], Os.Error> = Os.split_names
    let number: i64 -> ref [ubyte] -> i64 = Os.decode_i64
    let message: ref Os.Error -> string = Os.message
    let encode: ref string -> Result<utf8string, Os.Error> = Os.encode
    let status: i64 -> Os.Error = Os.error_of_status
    let seeded: unit -> IO<HashMap<i64, string>> = HashMap.randomized
    let try_seeded: unit -> IO<Result<HashMap<i64, string>, Os.Error>> = HashMap.try_randomized
    let seeded_set: unit -> IO<HashSet<string>> = HashSet.randomized
    let try_seeded_set: unit -> IO<Result<HashSet<string>, Os.Error>> = HashSet.try_randomized
    do! IO.writeln \"typed\"
    0
",
    );
}

#[test]
fn os_builtins_declare_runtime_only_when_reached() {
    let program = module(
        "def main :: unit -> i32 = \\() ->\n    let! bytes = File.read_bytes \"a\"\n    do! IO.writeln (Result.is_ok (&bytes))\n    0\n",
    );
    for wasm in [false, true] {
        let ir = ir(&program, llvm::Entry::Library, wasm);
        assert!(
            ir.contains("declare i64 @tsuzuri_os_read(ptr, i32, ptr, i64)\n"),
            "{ir}"
        );
        assert!(!ir.contains("@tsuzuri_os_write"), "{ir}");
        assert!(!ir.contains("@tsuzuri_os_args"), "{ir}");
        for line in ir.lines().filter(|line| line.contains("@tsuzuri_os_")) {
            for attribute in ["readnone", "readonly", "memory("] {
                assert!(!line.contains(attribute), "{line}");
            }
        }
    }
    // The pure parts of Path, Os, and Random.Pcg need no runtime at all.
    let pure = module(
        "export def parent_length :: i64\nfn parent_length =\n    let path = \"a/b\"\n    match Path.parent (&path) with\n    | Maybe.Some text -> text.length\n    | Maybe.None -> 0\n",
    );
    for wasm in [false, true] {
        let ir = ir(&pure, llvm::Entry::Library, wasm);
        assert!(!ir.contains("tsuzuri_os_"), "{ir}");
        assert!(!ir.contains("wasm-import-module"), "{ir}");
    }
}

#[test]
fn seeded_hash_containers_need_no_runtime_but_randomized_ones_do() {
    let seeded = module(
        "export def seeded :: i64\nfn seeded =\n    let map: HashMap<i64, i64> = HashMap.insert 1 2 (HashMap.with_seed 7i64u)\n    HashMap.length (&map) + HashMap.longest_probe (&map)\n",
    );
    for wasm in [false, true] {
        let ir = ir(&seeded, llvm::Entry::Library, wasm);
        assert!(!ir.contains("tsuzuri_os_"), "{ir}");
        assert!(!ir.contains("wasm-import-module"), "{ir}");
    }
    let randomized = module(
        "def main :: unit -> i32 = \\() ->\n    let! map = HashMap.randomized ()\n    let map: HashMap<i64, i64> = map\n    do! IO.writeln (HashMap.length (&map))\n    0\n",
    );
    for wasm in [false, true] {
        let ir = ir(&randomized, llvm::Entry::Library, wasm);
        assert!(ir.contains("@tsuzuri_os_random"), "{ir}");
    }
}

#[test]
fn io_only_programs_keep_their_main() {
    for source in [
        "def main :: unit -> i32 = \\() ->\n    do! IO.writeln \"hi\"\n    0\n",
        "do! IO.writeln \"hi\"\n",
    ] {
        let program = module(source);
        let console = ir(&program, llvm::Entry::Console, false);
        assert!(!console.contains("tsuzuri_os_"), "{console}");
        assert!(!console.contains("tsuzuri_arguments"), "{console}");
        assert!(console.contains("define i32 @main() {"), "{console}");
        assert!(!console.contains("%argc"), "{console}");
    }
}

#[test]
fn args_entry_receives_argv() {
    let program = module(
        "def main :: unit -> i32 = \\() ->\n    let! args = Env.args ()\n    do! IO.writeln (Result.is_ok (&args))\n    0\n",
    );
    let console = ir(&program, llvm::Entry::Console, false);
    assert!(
        console.contains("define i32 @main(i32 %argc, ptr %argv) {"),
        "{console}"
    );
    assert!(
        console.contains("call void @tsuzuri_os_set_args(i32 %argc, ptr %argv)"),
        "{console}"
    );
    assert!(
        console.contains("declare void @tsuzuri_os_set_args(i32, ptr)\n"),
        "{console}"
    );
    assert!(!console.contains("tsuzuri_arguments"), "{console}");
    // A library host calls `tsuzuri_os_set_args` itself.
    let library = ir(&program, llvm::Entry::Library, false);
    assert!(!library.contains("define i32 @main("), "{library}");
    // `main` can take its arguments and still read `Env.args`.
    let both = module(
        "def main :: Array<string> -> i32 = \\args ->\n    let! all = Env.args ()\n    do! IO.writeln (Result.is_ok (&all))\n    args.length as i32\n",
    );
    let console = ir(&both, llvm::Entry::Console, false);
    let entry = function(&console, "define i32 @main(i32 %argc, ptr %argv) {");
    let set = entry
        .find("call void @tsuzuri_os_set_args(i32 %argc, ptr %argv)")
        .unwrap();
    let arguments = entry
        .find("call void @tsuzuri_arguments(i32 %argc, ptr %argv, ptr %slot)")
        .unwrap();
    assert!(set < arguments, "{entry}");
    assert!(
        console.contains("declare void @tsuzuri_arguments(i32, ptr, ptr)\n"),
        "{console}"
    );
}

#[test]
fn pcg_is_opaque() {
    let io = analyze("IO { work: \\() -> 42 }").unwrap_err();
    let pcg = analyze("Random.Pcg { state: 1i64u, increment: 2i64u }").unwrap_err();
    assert_eq!(io.code, "E1022");
    assert_eq!(pcg.code, io.code, "{}", pcg.message);
    for source in [
        "let generator = Random.pcg 1i64u 2i64u\ngenerator.state",
        "let generator = Random.pcg 1i64u 2i64u\n{ generator with increment = 2i64u }.state",
    ] {
        assert_eq!(analyze(source).unwrap_err().code, "E1022", "{source}");
    }
}

#[test]
fn file_handles_are_opaque_numbers_that_actions_can_hold() {
    for source in [
        "File.Handle { id: 1 }",
        "let handle = File.Handle { id: 1 }\n0",
    ] {
        assert_eq!(analyze(source).unwrap_err().code, "E1022", "{source}");
    }
    // A handle is Copy, so one IO action can hold it and several can share it.
    module(
        "def twice :: File.Handle -> IO<unit> =
    \\handle -> IO {
        let! first = File.close handle
        let! second = File.close handle
        do! IO.writeln (Result.is_ok (&first))
        do! IO.writeln (Result.is_ok (&second))
    }
def main :: unit -> i32 = \\() ->
    let! opened = File.open \"a\" File.Read
    do! IO.writeln (Result.is_ok (&opened))
    0
",
    );
    let program = module(
        "def main :: unit -> i32 = \\() ->\n    let! opened = File.open \"a\" File.Read\n    do! IO.writeln (Result.is_ok (&opened))\n    0\n",
    );
    for wasm in [false, true] {
        let ir = ir(&program, llvm::Entry::Library, wasm);
        assert!(
            ir.contains("declare i64 @tsuzuri_os_open(i32, ptr, i64)\n"),
            "{ir}"
        );
        assert!(!ir.contains("@tsuzuri_os_close"), "{ir}");
    }
}

#[test]
fn exit_code_entry_returns_the_value() {
    // `main`'s value is the exit code.
    let main = module("def main :: unit -> i32 = \\() ->\n    do! IO.writeln \"x\"\n    3i32\n");
    assert!(llvm::exit_code_entry(&main));
    let text = ir(&main, llvm::Entry::Console, false);
    let entry = function(&text, "define i32 @main() {");
    assert!(entry.contains("ret i32 %code"), "{entry}");
    let library = ir(&main, llvm::Entry::Library, false);
    let entry = function(&library, "define i32 @tsuzuri_main()");
    assert!(entry.contains("ret i32 %code"), "{entry}");
    // So is the `i32` of top-level `IO<i32>` code.
    let coded = module("do! IO.writeln \"x\"\nreturn 3i32\n");
    assert!(llvm::exit_code_entry(&coded));
    let text = ir(&coded, llvm::Entry::Console, false);
    let entry = function(&text, "define i32 @tsuzuri_main()");
    assert!(!entry.contains("ret i32 0"), "{entry}");
    assert!(entry.contains("ret i32 %"), "{entry}");
    for source in [
        "do! IO.writeln \"x\"\nreturn 3i64\n",
        "do! IO.writeln \"x\"\n",
        "do! IO.writeln \"x\"\nreturn 3i32u\n",
    ] {
        let plain = module(source);
        assert!(!llvm::exit_code_entry(&plain), "{source}");
        let text = ir(&plain, llvm::Entry::Console, false);
        assert!(
            function(&text, "define i32 @tsuzuri_main()").contains("ret i32 0"),
            "{source}"
        );
    }
}

#[test]
fn file_buffer_io_declares_direct_runtime_primitives_and_preserves_borrow_safety() {
    let program = module(
        "@no_alloc\ndef copy_once :: File.Handle -> File.Handle -> ref mut [ubyte..] -> Result<i64, Os.Error>\n\
         fn copy_once input output buf =\n\
         \x20   match File.read_into input buf with\n\
         \x20   | Result.Error error -> Result.Error error\n\
         \x20   | Result.Ok n ->\n\
         \x20       if n == 0 then Result.Ok 0\n\
         \x20       else\n\
         \x20           match File.write_slice output (ref buf[0 ..< n]) with\n\
         \x20           | Result.Ok _ -> Result.Ok n\n\
         \x20           | Result.Error error -> Result.Error error\n\
         def main :: unit -> i32 = \\() ->\n\
         \x20   let mut buf = [0ubyte, 0ubyte, 0ubyte, 0ubyte]\n\
         \x20   let _ = copy_once (File.stdin ()) (File.stdout ()) (ref mut buf)\n\
         \x20   0\n",
    );
    for wasm in [false, true] {
        let text = ir(&program, llvm::Entry::Library, wasm);
        assert!(
            text.contains("declare i64 @tsuzuri_os_read_into(i64, ptr, i64)\n"),
            "{text}"
        );
        assert!(
            text.contains("declare i64 @tsuzuri_os_write_slice(i64, ptr, i64)\n"),
            "{text}"
        );
        assert!(!text.contains("@tsuzuri_os_handle"), "{text}");
    }

    // Borrow safety: an exclusive slice of a local buffer cannot be captured in an unexecuted IO thunk.
    let escape_mut = analyze(
        "def bad :: File.Handle -> IO<Result<i64, Os.Error>>\n\
         fn bad handle =\n\
         \x20   let mut buf = [0ubyte, 0ubyte, 0ubyte, 0ubyte]\n\
         \x20   let view = ref mut buf\n\
         \x20   IO { return File.read_into handle view }\n\
         0\n",
    )
    .expect_err("ref mut [ubyte..] must not escape inside an IO thunk");
    assert_eq!(escape_mut.code, "E1005", "{}", escape_mut.message);

    // Borrow safety: a shared slice of a local buffer cannot escape its owning block in an IO thunk.
    let escape_ref = analyze(
        "def bad :: File.Handle -> IO<Result<unit, Os.Error>>\n\
         fn bad handle =\n\
         \x20   let buf = [1ubyte, 2ubyte, 3ubyte, 4ubyte]\n\
         \x20   let view = ref buf\n\
         \x20   IO { return File.write_slice handle view }\n\
         0\n",
    )
    .expect_err("ref [ubyte] must not escape its owning block inside an IO thunk");
    assert_eq!(escape_ref.code, "E1013", "{}", escape_ref.message);

    // Pure functions cannot call File.read_into or File.write_slice.
    let impure_read = analyze(
        "pure def bad :: File.Handle -> i64\n\
         fn bad handle =\n\
         \x20   let mut buf = [0ubyte]\n\
         \x20   match File.read_into handle (ref mut buf) with\n\
         \x20   | Result.Ok n -> n\n\
         \x20   | Result.Error _ -> 0\n\
         0\n",
    )
    .expect_err("File.read_into must be rejected in pure def");
    assert_eq!(impure_read.code, "E1029", "{}", impure_read.message);

    let impure_write = analyze(
        "pure def bad :: File.Handle -> i64\n\
         fn bad handle =\n\
         \x20   let buf = [1ubyte]\n\
         \x20   match File.write_slice handle (ref buf) with\n\
         \x20   | Result.Ok _ -> 1\n\
         \x20   | Result.Error _ -> 0\n\
         0\n",
    )
    .expect_err("File.write_slice must be rejected in pure def");
    assert_eq!(impure_write.code, "E1029", "{}", impure_write.message);
}

/// G79: a `File.close` of a handle that another call is using does not hand its descriptor number (Windows: its
/// `HANDLE` value) to a file opened meanwhile. `tests/os_runtime.c` compiles `src/runtime/os.c` with the system's
/// read and write replaced, so that the close and the open happen between the resolution of the handle and the
/// system call, and then lets two threads meet by chance.
#[test]
fn a_close_during_a_read_or_write_does_not_reach_another_file() {
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-os-runtime-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    let executable = root.join(format!("os-runtime{}", std::env::consts::EXE_SUFFIX));
    let built = Command::new(&clang)
        .args(["-Wall", "-Wextra", "-O1", "-g"])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/os_runtime.c"))
        .arg(if cfg!(windows) {
            "-lbcrypt"
        } else {
            "-pthread"
        })
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let run = Command::new(&executable).arg(&root).output().unwrap();
    assert!(
        run.status.success(),
        "{:?}\n{}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim_end(),
        "os_runtime: passed"
    );
    std::fs::remove_dir_all(root).unwrap();
}
