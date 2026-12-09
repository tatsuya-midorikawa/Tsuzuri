use tsuzuri::check::CheckedModule;
use tsuzuri::{analyze, analyze_modules, bindings, llvm};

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

#[test]
fn reserves_net_module() {
    let error = analyze_modules(&[("Main.tz", "0"), ("Net.tz", "def f :: i64\nfn f = 1")])
        .expect_err("Net.tz");
    assert_eq!(error.code, "E1011", "{}", error.message);
    assert!(
        error.message.contains("reserved for the standard library"),
        "{}",
        error.message
    );
}

#[test]
fn resolve_leaves_address_text_to_the_strict_parser() {
    use std::path::Path;
    use std::process::Command;
    // A host that a system's resolver would read as an address in its own way ("127.1", "0x7f000001", "010.0.0.1",
    // "fe80::1%lo0") is decided by the strict parser alone, so the answer is the same on every system, and nothing
    // here asks a resolver or needs a network. tests/fixtures/net_resolve resolves a corpus that is all address text:
    // its first twelve hosts are what the strict parser reads, and every other one is InvalidInput.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/net_resolve");
    let corpus = std::fs::read_to_string(fixture.join("Corpus.tz")).unwrap();
    let hosts = corpus
        .lines()
        .filter(|line| line.starts_with("\t\""))
        .count();
    for needed in [
        "\"127.1\"",
        "\"0x7f.1\"",
        "\"0x7f000001\"",
        "\"2130706433\"",
        "\"1.2.3\"",
        "\"0177.0.0.1\"",
        "\"010.0.0.1\"",
        "\"0\"",
        "\"0x0\"",
        "\"4294967296\"",
        "\"fe80::1%lo0\"",
        // The spellings that a resolver which maps international names to ASCII (Node.js's does) reads as 127.0.0.1.
        "\"\\uff11\\uff12\\uff17\\uff0e\\uff10\\uff0e\\uff10\\uff0e\\uff11\"",
        "\"127\\u30020\\u30020\\u30021\"",
        "\"127\\uff610\\uff610\\uff611\"",
        "\"127.0.0.1\\u00ad\"",
        "\"127.0.0.1\\u200b\"",
        "\"\\uff10x7f000001\"",
        "\"127.0.0.\\uff11\"",
        "\"\\u00e9xample.com\"",
    ] {
        assert!(corpus.contains(needed), "the corpus has {needed}");
    }
    let root = std::env::temp_dir().join(format!("tsuzuri-net-resolve-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    for optimization in ["-O0", "-O3"] {
        let executable = root.join(format!(
            "resolve{optimization}{}",
            std::env::consts::EXE_SUFFIX
        ));
        let built = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .arg("build")
            .arg(&fixture)
            .arg(optimization)
            .arg("--no-cache")
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let run = Command::new(&executable).output().unwrap();
        assert!(run.status.success());
        let output = String::from_utf8(run.stdout).unwrap();
        let lines: Vec<&str> = output.lines().collect();
        assert_eq!(lines.len(), hosts, "{optimization}\n{output}");
        assert_eq!(
            lines[..12],
            [
                "1: 127.0.0.1:80",
                "1: 0.0.0.0:80",
                "1: 255.255.255.255:80",
                "1: 192.0.2.7:80",
                "1: [::1]:80",
                "1: [::]:80",
                "1: [2001:db8::1]:80",
                "1: [2001:db8::1]:80",
                "1: [::ffff:c000:201]:80",
                "1: [1:2:3:4:5:6:7:8]:80",
                "1: [::1]:80",
                "1: [fe80::1]:80",
            ],
            "{optimization}"
        );
        for (index, line) in lines.iter().enumerate().skip(12) {
            assert_eq!(
                *line, "Unclassified InvalidInput 0",
                "host {index} of the corpus at {optimization}"
            );
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn addresses_and_handles_are_opaque_copies() {
    // The records are not built outside the module, so no address holds a port that is not a port.
    for source in [
        "Net.Address { v6: false, high: 0i64u, low: 1i64u, port: 70000 }",
        "Net.TcpStream { id: 1, local: Net.Address { v6: false, high: 0i64u, low: 1i64u, port: 1 }, peer: Net.Address { v6: false, high: 0i64u, low: 1i64u, port: 1 } }",
        "Net.TcpListener { id: 1 }",
        "Net.UdpSocket { id: 1 }",
        "Net.UnixStream { id: 1 }",
        "Net.UnixListener { id: 1 }",
    ] {
        assert_eq!(analyze(source).unwrap_err().code, "E1022", "{source}");
    }
    for source in [
        "let address = Net.parse_ip 1 (ref \"::1\")\nlet shown = Maybe.get address\nshown.port",
        "let address = Net.parse_ip 1 (ref \"::1\")\nlet shown = Maybe.get address\n{ shown with port = 70000 }.high",
    ] {
        assert_eq!(analyze(source).unwrap_err().code, "E1022", "{source}");
    }
    // An address and a handle are Copy: one action holds them and several share them.
    module(
        "def twice :: Net.TcpStream -> IO<unit> =
    \\stream -> IO {
        let! first = Net.close stream
        let! second = Net.close stream
        do! IO.writeln (Result.is_ok (&first))
        do! IO.writeln (Result.is_ok (&second))
    }
def both :: Net.Address -> i64
fn both address = Net.port address + Net.port address
def listener :: Net.TcpListener -> Net.Address
fn listener value = Net.local_addr value
def again :: Net.UdpSocket -> (Net.Address * Net.Address)
fn again socket = (Net.udp_local_addr socket, Net.udp_local_addr socket)
",
    );
    // Addresses compare and hash, and print like the text that makes them.
    module(
        "def same :: Net.Address -> Net.Address -> bool
fn same left right = left == right
def key :: Net.Address -> i64u
fn key address = Hash.hash (&address)
def show :: Net.Address -> string
fn show address = to_string address
",
    );
}

#[test]
fn net_primitives_are_private_to_std() {
    for name in [
        "Net.__resolve",
        "Net.__open",
        "Net.__accept",
        "Net.__read",
        "Net.__read_into",
        "Net.__write",
        "Net.__open_ctx",
        "Net.__accept_ctx",
        "Net.__read_ctx",
        "Net.__read_into_ctx",
        "Net.__write_ctx",
        "Net.__write_vectored",
        "Net.__write_vectored_ctx",
        "Net.__open_unix",
        "Net.__open_unix_ctx",
        "Net.__accept_unix",
        "Net.__accept_unix_ctx",
        "Net.__send_file",
        "Net.__close",
        "Net.__option",
        "Net.__classify",
    ] {
        let error = analyze(&format!("let call = {name}\n0")).expect_err(name);
        assert_eq!(error.code, "E1022", "{name}: {}", error.message);
        assert!(
            error
                .message
                .contains("network primitives are private to the standard Net module"),
            "{}",
            error.message
        );
    }
    let error = analyze("Net.__close 0i32 3").unwrap_err();
    assert_eq!(error.code, "E1022", "{}", error.message);
}

#[test]
fn net_glue_adds_the_sockets_and_leaves_other_glue_alone() {
    let plain = module("export def answer :: i64\nfn answer = 42\n");
    assert!(!llvm::reaches_net(&plain));
    for flavor in [bindings::JsFlavor::Single, bindings::JsFlavor::Jspi] {
        let glue = bindings::javascript_for(&plain, flavor);
        assert!(!glue.contains("netImports"), "{flavor:?}");
        assert!(!glue.contains("tsuzuri_net"), "{flavor:?}");
        assert!(!glue.contains("NODE_NET"), "{flavor:?}");
    }
    // The glue of --wasm-feature net, for a module that reaches a socket: the Node modules, the table flags, the import
    // check, and the imports.
    let sockets = module(SOCKET_EXPORT);
    assert!(llvm::reaches_net(&sockets));
    let glue = bindings::javascript_with_net(&sockets);
    for part in [
        "const NODE_NET = TABLE.net === true",
        "\"net\":true",
        "\"hostAbi\":true",
        "function netImports(owner) {",
        "if (namespace === \"tsuzuri_net\" && kind === \"function\" && TABLE.net === true) continue;",
        "if (TABLE.net === true) object.tsuzuri_net = netImports(owner);",
        "a browser has no raw TCP or UDP",
    ] {
        assert!(glue.contains(part), "{part}");
    }
    assert_eq!(glue, bindings::javascript_with_net(&sockets));
    // The sockets sit inside the runtime's `bind`, after the imports of an instance and before the instance of a call.
    let imports = glue.find("function importObject(owner)").unwrap();
    let sockets = glue.find("function netImports(owner)").unwrap();
    assert!(imports < sockets && sockets < glue.find("function current()").unwrap());
}

/// An export that opens a socket.
const SOCKET_EXPORT: &str = "export def probe :: i64 -> i64
fn probe port =
    let address = Maybe.get (Net.parse_ip port (ref \"127.0.0.1\"))
    let! connected = Net.connect address Maybe.None
    if Result.is_ok (ref connected) then 1 else 0
";

#[test]
fn reaching_a_socket_is_decided_on_the_module_as_the_ir_does() {
    // The bindings are made without IR and the `.wasm` from IR; both ask whether the module has `tsuzuri_net` imports (and so
    // the allocator exports that deliver their bytes), and they must agree: a module whose glue wants exports that the
    // `.wasm` lacks does not load.
    let programs = [
        ("export def answer :: i64\nfn answer = 42\n", false),
        (
            "export def probe :: i64 -> i64
fn probe port = match Net.parse_ip port (ref \"127.0.0.1\") with
    | Maybe.Some address -> Net.port address
    | Maybe.None -> 0 - 1
",
            false,
        ),
        (SOCKET_EXPORT, true),
        // A public function that no export calls is still compiled into the library, and so is what it reaches.
        (
            "export def answer :: i64
fn answer = 42
def helper :: Net.Address -> IO<bool>
fn helper address = IO.map (\\opened -> Result.is_ok (ref opened)) (Net.connect address Maybe.None)
",
            true,
        ),
        // A private one that nothing calls is not.
        (
            "export def answer :: i64
fn answer = 42
private def helper :: Net.Address -> IO<bool>
fn helper address = IO.map (\\opened -> Result.is_ok (ref opened)) (Net.connect address Maybe.None)
",
            false,
        ),
        // The classifier of an error is a primitive of the host too.
        (
            "export def kind :: i64 -> i64
fn kind code = match Net.error_kind (Os.Error { kind: Os.Other, code: code as i32 }) with
    | Net.TimedOut -> 1
    | _ -> 0
",
            true,
        ),
        (
            "export def lookup :: i64 -> i64
fn lookup port =
    let! found = Net.resolve \"localhost\" port
    match found with
    | Result.Ok addresses -> addresses.length
    | Result.Error _ -> 0
",
            true,
        ),
    ];
    for (source, expected) in programs {
        let checked = module(source);
        let text = ir(&checked, llvm::Entry::Library, true);
        assert_eq!(llvm::reaches_net(&checked), expected, "{source}");
        assert_eq!(llvm::uses_net(&text), expected, "{source}\n{text}");
    }
}

#[test]
fn net_bindings_follow_the_sockets_that_a_module_reaches() {
    use std::process::Command;
    // `--wasm-feature net` on a module without sockets gives the glue of `--wasm-feature jspi` alone, byte for byte, and
    // a module with sockets the glue that implements them.
    let root = std::env::temp_dir().join(format!("tsuzuri-net-bindings-{}", std::process::id()));
    let build = |directory: &std::path::Path, features: &[&str]| {
        let output = directory.join("glue.mjs");
        let built = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", "--target", "wasm32"])
            .arg(directory)
            .args(features)
            .args(["--emit", "bindings-js", "--no-cache", "-o"])
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        std::fs::read_to_string(output).unwrap()
    };
    let plain = root.join("plain");
    let sockets = root.join("sockets");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::create_dir_all(&sockets).unwrap();
    std::fs::write(
        plain.join("Main.tz"),
        "export def answer :: i64\nfn answer = Net.port (Maybe.get (Net.parse_ip 7 (ref \"127.0.0.1\")))\n",
    )
    .unwrap();
    std::fs::write(sockets.join("Main.tz"), SOCKET_EXPORT).unwrap();
    let jspi = ["--wasm-feature", "jspi"];
    let both = ["--wasm-feature", "jspi", "--wasm-feature", "net"];
    let without = build(&plain, &both);
    assert_eq!(without, build(&plain, &jspi));
    assert!(!without.contains("netImports") && !without.contains("NODE_NET"));
    let with = build(&sockets, &both);
    assert_ne!(with, build(&sockets, &jspi));
    assert!(with.contains("function netImports(owner) {") && with.contains("\"net\":true"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn wasm_tries_once_through_plain_imports_and_native_does_not() {
    // The waiting import of WebAssembly is a JSPI import, which suspends the stack. A read or an accept with a timeout of 0
    // goes to a plain `try_` import on WebAssembly, chosen at run time by the timeout; natively one function does both, and
    // the IR has no `try_`. The std `Net` never passes 0 (`wait_of` makes a timeout -1 or 1 to 2147483647), so the plain
    // import is only a branch of the IR, which an optimizer may remove where it sees the timeout.
    let program = module(
        "def main :: unit -> i32 = \\() ->
    let address = Maybe.get (Net.parse_address (ref \"127.0.0.1:9\"))
    let! bound = Net.bind address
    match bound with
    | Result.Error _ -> 1
    | Result.Ok listener ->
        let! waiting = Net.accept listener Maybe.None
        let! blocking = Net.accept listener (Maybe.Some 5)
        do! IO.writeln (Result.is_ok (ref waiting) && Result.is_ok (ref blocking))
        0
",
    );
    let wasm = ir(&program, llvm::Entry::Library, true);
    for part in [
        "declare i64 @tsuzuri_net_accept(ptr, i64, i64)\n",
        "declare i64 @tsuzuri_net_try_accept(ptr, i64)\n",
        "call i64 @tsuzuri_net_try_accept(ptr ",
        "call i64 @tsuzuri_net_accept(ptr ",
        "icmp eq i64 %arg1, 0",
        "phi i64 [ ",
    ] {
        assert!(wasm.contains(part), "{part}\n{wasm}");
    }
    let native = ir(&program, llvm::Entry::Library, false);
    assert!(native.contains("declare i64 @tsuzuri_net_accept(ptr, i64, i64)\n"));
    assert!(!native.contains("try_accept"), "{native}");
}

#[test]
fn net_declarations_are_not_imports_by_default() {
    // Only `--wasm-feature net` makes the declarations imports (the driver); the emitted IR has none.
    let program = module(
        "def main :: unit -> i32 = \\() ->
    let address = Maybe.get (Net.parse_address (ref \"127.0.0.1:9\"))
    let! opened = Net.connect address Maybe.None
    do! IO.writeln (Result.is_ok (ref opened))
    0
",
    );
    let wasm = ir(&program, llvm::Entry::Library, true);
    assert!(wasm.contains("declare i64 @tsuzuri_net_open("), "{wasm}");
    assert!(!wasm.contains("tsuzuri_net\""), "{wasm}");
}

#[test]
fn types_the_phase_one_api() {
    module(
        "def main :: unit -> i32 = \\() ->
    let parse: ref string -> Maybe<Net.Address> = Net.parse_address
    let parse_ip: i64 -> ref string -> Maybe<Net.Address> = Net.parse_ip
    let text: Net.Address -> string = Net.address_text
    let ip: Net.Address -> string = Net.ip_text
    let port: Net.Address -> i64 = Net.port
    let v6: Net.Address -> bool = Net.is_ipv6
    let kind: Os.Error -> Net.ErrorKind = Net.error_kind
    let resolve: string -> i64 -> IO<Result<[Net.Address], Os.Error>> = Net.resolve
    let connect: Net.Address -> Maybe<i64> -> IO<Result<Net.TcpStream, Os.Error>> = Net.connect
    let read: Net.TcpStream -> i64 -> Maybe<i64> -> IO<Result<[ubyte], Os.Error>> = Net.read
    let read_into: Net.TcpStream -> ref mut [ubyte..] -> Maybe<i64> -> Result<i64, Os.Error> = Net.read_into
    let write: Net.TcpStream -> [ubyte] -> Maybe<i64> -> IO<Result<unit, Os.Error>> = Net.write
    let write_slice: Net.TcpStream -> ref [ubyte] -> Maybe<i64> -> Result<unit, Os.Error> = Net.write_slice
    let set_nodelay: Net.TcpStream -> bool -> IO<Result<unit, Os.Error>> = Net.set_nodelay
    let nodelay: Net.TcpStream -> IO<Result<bool, Os.Error>> = Net.nodelay
    let set_keepalive: Net.TcpStream -> Maybe<i64> -> IO<Result<unit, Os.Error>> = Net.set_keepalive
    let def_listen: Net.ListenOptions = Net.default_listen_options()
    let bind_with: Net.ListenOptions -> Net.Address -> IO<Result<Net.TcpListener, Os.Error>> = Net.bind_with
    let connect_ctx: Net.Address -> ref Context -> Result<Net.TcpStream, Os.Error> = Net.connect_ctx
    let accept_ctx: Net.TcpListener -> ref Context -> Result<Net.TcpStream, Os.Error> = Net.accept_ctx
    let read_ctx: Net.TcpStream -> i64 -> ref Context -> Result<[ubyte], Os.Error> = Net.read_ctx
    let read_into_ctx: Net.TcpStream -> ref mut [ubyte..] -> ref Context -> Result<i64, Os.Error> = Net.read_into_ctx
    let write_ctx: Net.TcpStream -> [ubyte] -> ref Context -> Result<unit, Os.Error> = Net.write_ctx
    let write_slice_ctx: Net.TcpStream -> ref [ubyte] -> ref Context -> Result<unit, Os.Error> = Net.write_slice_ctx
    let write_vectored: Net.TcpStream -> ref [ref [ubyte]] -> Maybe<i64> -> Result<unit, Os.Error> = Net.write_vectored
    let write_vectored_ctx: Net.TcpStream -> ref [ref [ubyte]] -> ref Context -> Result<unit, Os.Error> = Net.write_vectored_ctx
    let send_file: Net.TcpStream -> File.Handle -> i64 -> i64 -> Maybe<i64> -> Result<i64, Os.Error> = Net.send_file
    let send_file_unix: Net.UnixStream -> File.Handle -> i64 -> i64 -> Maybe<i64> -> Result<i64, Os.Error> = Net.send_file_unix
    let _ = (send_file, send_file_unix)
    let connect_unix: string -> Maybe<i64> -> IO<Result<Net.UnixStream, Os.Error>> = Net.connect_unix
    let connect_unix_ctx: ref string -> ref Context -> Result<Net.UnixStream, Os.Error> = Net.connect_unix_ctx
    let bind_unix: string -> IO<Result<Net.UnixListener, Os.Error>> = Net.bind_unix
    let bind_unix_with: i64 -> string -> IO<Result<Net.UnixListener, Os.Error>> = Net.bind_unix_with
    let accept_unix: Net.UnixListener -> Maybe<i64> -> IO<Result<Net.UnixStream, Os.Error>> = Net.accept_unix
    let accept_unix_ctx: Net.UnixListener -> ref Context -> Result<Net.UnixStream, Os.Error> = Net.accept_unix_ctx
    let read_unix: Net.UnixStream -> i64 -> Maybe<i64> -> IO<Result<[ubyte], Os.Error>> = Net.read_unix
    let read_into_unix: Net.UnixStream -> ref mut [ubyte..] -> Maybe<i64> -> Result<i64, Os.Error> = Net.read_into_unix
    let write_unix: Net.UnixStream -> [ubyte] -> Maybe<i64> -> IO<Result<unit, Os.Error>> = Net.write_unix
    let write_slice_unix: Net.UnixStream -> ref [ubyte] -> Maybe<i64> -> Result<unit, Os.Error> = Net.write_slice_unix
    let write_vectored_unix: Net.UnixStream -> ref [ref [ubyte]] -> Maybe<i64> -> Result<unit, Os.Error> = Net.write_vectored_unix
    let shutdown_unix: Net.UnixStream -> Net.Shutdown -> IO<Result<unit, Os.Error>> = Net.shutdown_unix
    let close_unix: Net.UnixStream -> IO<Result<unit, Os.Error>> = Net.close_unix
    let close_unix_listener: Net.UnixListener -> IO<Result<unit, Os.Error>> = Net.close_unix_listener
    let _ = (write_vectored, write_vectored_ctx, connect_unix, connect_unix_ctx, bind_unix, bind_unix_with, accept_unix, accept_unix_ctx, read_unix, read_into_unix, write_unix, write_slice_unix, write_vectored_unix, shutdown_unix, close_unix, close_unix_listener)
    let recv_from_ctx: Net.UdpSocket -> i64 -> ref Context -> Result<([ubyte] * Net.Address), Os.Error> = Net.recv_from_ctx
    let _ = (def_listen, set_keepalive, bind_with, connect_ctx, accept_ctx, read_ctx, read_into_ctx, write_ctx, write_slice_ctx, recv_from_ctx)
    let shutdown: Net.TcpStream -> Net.Shutdown -> IO<Result<unit, Os.Error>> = Net.shutdown
    let close: Net.TcpStream -> IO<Result<unit, Os.Error>> = Net.close
    let local: Net.TcpStream -> Net.Address = Net.stream_local_addr
    let peer: Net.TcpStream -> Net.Address = Net.peer_addr
    let bind: Net.Address -> IO<Result<Net.TcpListener, Os.Error>> = Net.bind
    let accept: Net.TcpListener -> Maybe<i64> -> IO<Result<Net.TcpStream, Os.Error>> = Net.accept
    let bound: Net.TcpListener -> Net.Address = Net.local_addr
    let close_listener: Net.TcpListener -> IO<Result<unit, Os.Error>> = Net.close_listener
    let bind_udp: Net.Address -> IO<Result<Net.UdpSocket, Os.Error>> = Net.bind_udp
    let send_to: Net.UdpSocket -> [ubyte] -> Net.Address -> IO<Result<unit, Os.Error>> = Net.send_to
    let recv_from: Net.UdpSocket -> i64 -> Maybe<i64> -> IO<Result<([ubyte] * Net.Address), Os.Error>> = Net.recv_from
    let udp_bound: Net.UdpSocket -> Net.Address = Net.udp_local_addr
    let close_udp: Net.UdpSocket -> IO<Result<unit, Os.Error>> = Net.close_udp
    let sides = [Net.Read, Net.Write, Net.Both]
    do! IO.writeln \"typed\"
    0
",
    );
    // The bracket helpers take the action as a function of the handle.
    module(
        "def serve :: Net.TcpStream -> IO<i64>
fn serve stream = IO.pure (Net.port (Net.peer_addr stream))
def main :: unit -> i32 = \\() ->
    let with_connection: Net.Address -> Maybe<i64> -> (Net.TcpStream -> IO<i64>) -> IO<Result<i64, Os.Error>> = Net.with_connection
    let with_accepted: Net.TcpListener -> Maybe<i64> -> (Net.TcpStream -> IO<i64>) -> IO<Result<i64, Os.Error>> = Net.with_accepted
    let with_listener: Net.Address -> (Net.TcpListener -> IO<i64>) -> IO<Result<i64, Os.Error>> = Net.with_listener
    let with_udp: Net.Address -> (Net.UdpSocket -> IO<i64>) -> IO<Result<i64, Os.Error>> = Net.with_udp
    let address = Maybe.get (Net.parse_address (ref \"127.0.0.1:1\"))
    let! connected = with_connection address (Maybe.Some 5) serve
    let! listened = with_listener address (\\listener -> IO.pure (Net.port (Net.local_addr listener)))
    let! udp = with_udp address (\\socket -> IO.pure (Net.port (Net.udp_local_addr socket)))
    do! IO.writeln (Result.is_ok (&connected))
    do! IO.writeln (Result.is_ok (&listened))
    do! IO.writeln (Result.is_ok (&udp))
    let _accepting = with_accepted
    0
",
    );
}

#[test]
fn error_kind_match_is_exhaustive() {
    let all = "def label :: Net.ErrorKind -> i64
fn label kind =
    match kind with
    | Net.TimedOut -> 1
    | Net.ConnectionRefused -> 2
    | Net.ConnectionReset -> 3
    | Net.AddressInUse -> 4
    | Net.AddressNotAvailable -> 5
    | Net.Unreachable -> 6
    | Net.Unclassified -> 7
";
    module(all);
    let missing = all.replace("    | Net.Unclassified -> 7\n", "");
    let error = analyze_modules(&[("Main.tz", &missing)]).unwrap_err();
    assert_eq!(error.code, "E1021", "{}", error.message);
}

#[test]
fn declares_only_reached_net_builtins() {
    // The address functions are pure Tsuzuri: no runtime on any target.
    let pure = module(
        "export def port_of :: i64\nfn port_of =\n    let text = \"[::1]:8080\"\n    match Net.parse_address (&text) with\n    | Maybe.Some address -> Net.port address + String.length (&Net.address_text address)\n    | Maybe.None -> 0\n",
    );
    for wasm in [false, true] {
        let ir = ir(&pure, llvm::Entry::Library, wasm);
        assert!(!ir.contains("tsuzuri_net_"), "{ir}");
        assert!(!ir.contains("tsuzuri_os_"), "{ir}");
        assert!(!ir.contains("wasm-import-module"), "{ir}");
    }
    // Only the primitives that a program reaches are declared, and Net needs no operating-system runtime.
    let only_close = module(
        "export def closer :: i64\nfn closer =\n    let action = Net.close_listener\n    0\n",
    );
    for wasm in [false, true] {
        let ir = ir(&only_close, llvm::Entry::Library, wasm);
        assert!(!ir.contains("@tsuzuri_net_open"), "{ir}");
        assert!(!ir.contains("tsuzuri_os_"), "{ir}");
    }
    let connecting = module(
        "def main :: unit -> i32 = \\() ->\n    let address = Maybe.get (Net.parse_address (&\"127.0.0.1:9\"))\n    let! opened = Net.connect address Maybe.None\n    do! IO.writeln (Result.is_ok (&opened))\n    0\n",
    );
    for wasm in [false, true] {
        let ir = ir(&connecting, llvm::Entry::Library, wasm);
        assert!(
            ir.contains("declare i64 @tsuzuri_net_open(ptr, i32, i64, i64, i64, i64)\n"),
            "{ir}"
        );
        assert!(!ir.contains("@tsuzuri_net_accept"), "{ir}");
        assert!(!ir.contains("tsuzuri_os_"), "{ir}");
    }
}

#[test]
fn net_declarations_are_effectful() {
    let program = module(
        "def main :: unit -> i32 = \\() ->
    let address = Maybe.get (Net.parse_address (&\"127.0.0.1:9\"))
    let! opened = Net.connect address Maybe.None
    match opened with
    | Result.Error error -> do! IO.writeln (Net.error_kind error)
    | Result.Ok stream ->
        let! written = Net.write stream [1ubyte] Maybe.None
        let! received = Net.read stream 10 Maybe.None
        let! shut = Net.shutdown stream Net.Both
        let! closed = Net.close stream
        do! IO.writeln (Result.is_ok (&written))
        do! IO.writeln (Result.is_ok (&received))
        do! IO.writeln (Result.is_ok (&shut))
        do! IO.writeln (Result.is_ok (&closed))
    let! listener = Net.bind address
    match listener with
    | Result.Ok bound ->
        let! accepted = Net.accept bound Maybe.None
        do! IO.writeln (Result.is_ok (&accepted))
    | Result.Error _ -> do! IO.writeln \"x\"
    let! resolved = Net.resolve \"localhost\" 1
    do! IO.writeln (Result.is_ok (&resolved))
    0
",
    );
    for wasm in [false, true] {
        let ir = ir(&program, llvm::Entry::Library, wasm);
        let declared: Vec<_> = ir
            .lines()
            .filter(|line| line.contains("@tsuzuri_net_") && line.starts_with("declare "))
            .collect();
        // WebAssembly adds the plain `try_accept` and `try_read` beside the waiting ones.
        assert_eq!(declared.len(), if wasm { 9 } else { 7 }, "{declared:?}");
        for line in declared {
            for attribute in ["readnone", "readonly", "memory(", "wasm-import"] {
                assert!(!line.contains(attribute), "{line}");
            }
        }
    }
}

#[test]
fn brackets_close_the_handle_they_open() {
    let program = module(
        "def serve :: Net.TcpStream -> IO<i64>
fn serve stream = IO.pure 1
def main :: unit -> i32 = \\() ->
    let address = Maybe.get (Net.parse_address (&\"127.0.0.1:9\"))
    let! used = Net.with_connection address (Maybe.Some 5) serve
    do! IO.writeln (Result.is_ok (&used))
    0
",
    );
    let ir = ir(&program, llvm::Entry::Library, false);
    assert!(ir.contains("declare i64 @tsuzuri_net_open("), "{ir}");
    assert!(
        ir.contains("declare i64 @tsuzuri_net_close(i32, i64)\n"),
        "{ir}"
    );
}

#[test]
fn net_is_opt_in_and_costs_other_programs_nothing() {
    // A program that does not name Net neither loads it nor emits anything of it.
    let plain = module("def main :: unit -> i32 = \\() ->\n    do! IO.writeln 42\n    0\n");
    for wasm in [false, true] {
        let ir = ir(&plain, llvm::Entry::Library, wasm);
        assert!(!ir.contains("Net"), "{ir}");
        assert!(!ir.contains("tsuzuri_net_"), "{ir}");
    }
    // The module is reached through its name only.
    let error = analyze("let kind: ErrorKind = Net.Unclassified\n0").unwrap_err();
    assert!(
        matches!(error.code, "E1002" | "E1004" | "E1003"),
        "{}: {}",
        error.code,
        error.message
    );
}

#[test]
fn sync_io_fast_path_multi_chunk_and_concurrent_close() {
    use std::process::Command;

    let root = std::env::temp_dir().join(format!("tsuzuri-net-pr11-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let main_source = r#"def is_invalid :: Os.Error -> bool = \e ->
    match e.kind with
    | Os.InvalidInput -> true
    | _ -> false

def open_pair :: unit -> IO<(Net.TcpStream * Net.TcpStream)> = \() -> IO {
    let bind_addr = Maybe.get (Net.parse_address "127.0.0.1:0")
    let! bound = Net.bind bind_addr
    let listener = Result.get bound
    let target = Net.local_addr listener
    let! c_res = Net.connect target (Maybe.Some 5000)
    let client = Result.get c_res
    let! s_res = Net.accept listener (Maybe.Some 5000)
    let server = Result.get s_res
    let! _ = Net.close_listener listener
    return (client, server)
}

def main :: [string] -> i32 = \args ->
    // 1. Multi-chunk socket table growth (> 256 concurrent sockets across chunk 0 and chunk 1)
    let any_udp = Maybe.get (Net.parse_address "127.0.0.1:0")
    let msg = Utf8String.to_bytes u8"chunk1"
    if args.length == 0 then
        let mut sockets: Vec<Net.UdpSocket> = Vec.with_capacity 280
        for _i in 0 .. 279 do
            let! opened = Net.bind_udp any_udp
            Vec.push_mut (Result.get opened) (ref mut sockets)
        let first_sock = sockets[0]
        let last_sock = sockets[279]
        let! sent_udp = Net.send_to first_sock msg (Net.udp_local_addr last_sock)
        assert (Result.is_ok (ref sent_udp))
        let! got_udp = Net.recv_from last_sock 64 (Maybe.Some 5000)
        match got_udp with
        | Result.Ok (bytes, _from) -> assert (bytes.length == 6)
        | Result.Error _ -> assert false
        for k in 0 .. 279 do
            let! closed = Net.close_udp sockets[k]
            assert (Result.is_ok (ref closed))
        // Stale handles in both chunk 0 and chunk 1 fail with InvalidInput (EBADF)
        let! stale0 = Net.recv_from first_sock 16 (Maybe.Some 5000)
        let! stale1 = Net.recv_from last_sock 16 (Maybe.Some 5000)
        match (stale0, stale1) with
        | (Result.Error e0, Result.Error e1) ->
            assert (is_invalid e0)
            assert (is_invalid e1)
        | _ -> assert false

    // 2. Zero / negative / short timeout semantics + immediate completion recovery
    let! (c0, s0) = open_pair ()
    let! zero_r = Net.read s0 4 (Maybe.Some 0)
    let! neg_r = Net.read s0 4 (Maybe.Some (-1))
    let! zero_w = Net.write c0 msg (Maybe.Some 0)
    let! neg_w = Net.write c0 msg (Maybe.Some (-5))
    match (zero_r, neg_r, zero_w, neg_w) with
    | (Result.Error a, Result.Error b, Result.Error c, Result.Error d) ->
        assert (is_invalid a)
        assert (is_invalid b)
        assert (is_invalid c)
        assert (is_invalid d)
    | _ -> assert false
    let! timed = Net.read s0 4 (Maybe.Some 25)
    match timed with
    | Result.Error err -> assert (Net.error_kind err == Net.TimedOut)
    | Result.Ok _ -> assert false
    let! ok_w = Net.write c0 msg (Maybe.Some 5000)
    assert (Result.is_ok (ref ok_w))
    let! ok_r = Net.read s0 6 (Maybe.Some 5000)
    assert (Result.get ok_r == msg)
    let! _ = Net.close c0
    let! _ = Net.close s0

    // 3. Concurrent tzroutine read/write across independent sockets + concurrent close wakeup
    let! (ca, sa) = open_pair ()
    let! (cb, sb) = open_pair ()
    let! (cc, sc) = open_pair ()
    let (close_ready_tx, close_ready_rx) = DataChannel.bounded 1
    let wg = WaitGroup.create ()
    for pair in [(ca, sa), (cb, sb)] do
        let (cw, sw) = pair
        let frame = msg
        WaitGroup.go (ref wg) (Owned.function (\() ->
            for _round in 0 .. 99 do
                let! w = Net.write cw frame (Maybe.Some 5000)
                assert (Result.is_ok (ref w))
                let! r = Net.read sw 6 (Maybe.Some 5000)
                assert ((Result.get r).length == 6)))
    WaitGroup.go (ref wg) (Owned.function (\() ->
        let _ = DataChannel.send (ref close_ready_tx) 1i64
        let! woken = Net.read sc 16 (Maybe.Some 5000)
        match woken with
        | Result.Error err -> assert (is_invalid err)
        | Result.Ok _ -> assert false))
    let _ = DataChannel.recv (ref close_ready_rx)
    let! _ = Time.sleep_ms 15
    let! closed_sc = Net.close sc
    assert (Result.is_ok (ref closed_sc))
    WaitGroup.wait (ref wg)
    let! _ = Net.close ca
    let! _ = Net.close sa
    let! _ = Net.close cb
    let! _ = Net.close sb
    let! _ = Net.close cc
    do! IO.writeln "pr11-ok"
    0
"#;
    let project = root.join("app");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("Main.tz"), main_source).unwrap();
    for opt in ["-O0", "-O3"] {
        let exe = root.join(format!("pr11{opt}{}", std::env::consts::EXE_SUFFIX));
        let built = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", project.to_str().unwrap(), opt, "--no-cache", "-o"])
            .arg(&exe)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        #[cfg(unix)]
        let ran = Command::new("/bin/sh")
            .args([
                "-c",
                "ulimit -n 2048 2>/dev/null || ulimit -n \"$(ulimit -Hn)\" 2>/dev/null || true; cur=$(ulimit -n); if [ \"$cur\" != \"unlimited\" ] && [ \"$cur\" -lt 340 ]; then exec \"$1\" skip-chunks; fi; exec \"$1\"",
                "--",
            ])
            .arg(&exe)
            .env("TSUZURI_MAXPROCS", "4")
            .output()
            .unwrap();
        #[cfg(not(unix))]
        let ran = Command::new(&exe)
            .env("TSUZURI_MAXPROCS", "4")
            .output()
            .unwrap();
        assert!(
            ran.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout).replace("\r\n", "\n"),
            "pr11-ok\n",
            "{opt}"
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn e22_buffer_io_and_nodelay_ir_and_borrow_safety() {
    // Reaching only `read_into`, `write_slice`, `set_nodelay`, or `nodelay` marks `reaches_net`
    // and emits effectful declarations without `readnone`/`readonly`/`memory(`.
    let probe = module(
        "@no_alloc
def transfer :: Net.TcpStream -> ref mut [ubyte..] -> ref [ubyte] -> i64
fn transfer stream dst src =
    let _w = Net.write_slice stream src (Maybe.Some 5000)
    match Net.read_into stream dst (Maybe.Some 5000) with
    | Result.Ok n -> n
    | Result.Error _ -> -1

def main :: unit -> i32 = \\() ->
    let address = Maybe.get (Net.parse_address (&\"127.0.0.1:9\"))
    let! opened = Net.connect address Maybe.None
    match opened with
    | Result.Error _ -> 0
    | Result.Ok stream ->
        let! _ = Net.set_nodelay stream true
        let! _ = Net.nodelay stream
        let mut buf = [0ubyte, 0ubyte, 0ubyte, 0ubyte]
        let payload = [1ubyte, 2ubyte]
        let _n = transfer stream (ref mut buf[0..]) (ref payload)
        0
",
    );
    assert!(llvm::reaches_net(&probe));
    for wasm in [false, true] {
        let text = ir(&probe, llvm::Entry::Library, wasm);
        assert!(
            text.contains("declare i64 @tsuzuri_net_read_into(i64, ptr, i64, i64)\n"),
            "{text}"
        );
        assert!(
            text.contains("declare i64 @tsuzuri_net_option(i32, i64, i64)\n"),
            "{text}"
        );
        assert!(
            text.contains(
                "declare i64 @tsuzuri_net_write(i32, i64, ptr, i64, i64, i64, i64, i64)\n"
            ),
            "{text}"
        );
        for line in text
            .lines()
            .filter(|line| line.contains("@tsuzuri_net_") && line.starts_with("declare "))
        {
            for attribute in ["readnone", "readonly", "memory(", "wasm-import"] {
                assert!(!line.contains(attribute), "{line}");
            }
        }
    }

    // Only `Net.nodelay` / `Net.set_nodelay` / `Net.read_into` / `Net.write_slice` each trigger `reaches_net`.
    for snippet in [
        "export def answer :: i64\nfn answer = 42\ndef f :: Net.TcpStream -> IO<Result<bool, Os.Error>>\nfn f s = Net.nodelay s\n",
        "export def answer :: i64\nfn answer = 42\ndef f :: Net.TcpStream -> IO<Result<unit, Os.Error>>\nfn f s = Net.set_nodelay s true\n",
        "export def answer :: i64\nfn answer = 42\ndef f :: Net.TcpStream -> ref mut [ubyte..] -> Result<i64, Os.Error>\nfn f s b = Net.read_into s b Maybe.None\n",
        "export def answer :: i64\nfn answer = 42\ndef f :: Net.TcpStream -> ref [ubyte] -> Result<unit, Os.Error>\nfn f s b = Net.write_slice s b Maybe.None\n",
    ] {
        let checked = module(snippet);
        let text = ir(&checked, llvm::Entry::Library, true);
        assert!(llvm::reaches_net(&checked), "{snippet}");
        assert!(llvm::uses_net(&text), "{snippet}\n{text}");
    }

    // Borrow safety (E22 mandatory): attempting to escape a local array slice inside an unexecuted
    // `IO` thunk or partial application must be rejected statically (`E1005` `Capture` constraint
    // for exclusive `ref mut` captures; `E1013` ownership/borrow escape for local slices).
    for (expected_code, bad) in [
        // Capturing an exclusive slice `ref mut [ubyte..]` in an `IO` thunk -> E1005 Capture
        (
            "E1005",
            "def escape :: Net.TcpStream -> IO<Result<i64, Os.Error>>
fn escape stream =
    let mut buf = [0ubyte, 0ubyte, 0ubyte, 0ubyte]
    let slice = ref mut buf[0..]
    IO { return Net.read_into stream slice Maybe.None }
",
        ),
        // Mutably borrowing an outer local inside an `IO` thunk -> E1014 (captures are immutable)
        (
            "E1014",
            "def escape :: Net.TcpStream -> IO<Result<i64, Os.Error>>
fn escape stream =
    let mut buf = [0ubyte, 0ubyte, 0ubyte, 0ubyte]
    IO { return Net.read_into stream (ref mut buf[0..]) Maybe.None }
",
        ),
        // Partially applying `Net.read_into` with a local exclusive slice -> E1005 Capture
        (
            "E1005",
            "def escape :: Net.TcpStream -> Maybe<i64> -> Result<i64, Os.Error>
fn escape stream =
    let mut buf = [0ubyte, 0ubyte]
    Net.read_into stream (ref mut buf[0..])
",
        ),
        // Capturing a shared slice `ref [ubyte]` of a local array in an escaping `IO` thunk -> E1013
        (
            "E1013",
            "def escape :: Net.TcpStream -> IO<Result<unit, Os.Error>>
fn escape stream =
    let buf = [1ubyte, 2ubyte, 3ubyte]
    let slice = ref buf[0..]
    IO { return Net.write_slice stream slice Maybe.None }
",
        ),
        // Partially applying `Net.write_slice` with a local shared slice -> E1013
        (
            "E1013",
            "def escape :: Net.TcpStream -> Maybe<i64> -> Result<unit, Os.Error>
fn escape stream =
    let buf = [1ubyte, 2ubyte, 3ubyte]
    Net.write_slice stream (ref buf[0..])
",
        ),
    ] {
        let err = analyze_modules(&[("Main.tz", bad)]).expect_err(bad);
        assert_eq!(err.code, expected_code, "{bad}\n{}", err.message);
    }
}

#[test]
fn e22_zero_alloc_read_into_write_slice_and_nodelay() {
    use std::process::Command;

    let root = std::env::temp_dir().join(format!("tsuzuri-net-e22-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let main_source = r#"def is_invalid :: Os.Error -> bool = \e ->
    match e.kind with
    | Os.InvalidInput -> true
    | _ -> false

def open_pair :: unit -> IO<(Net.TcpStream * Net.TcpStream)> = \() -> IO {
    let bind_addr = Maybe.get (Net.parse_address "127.0.0.1:0")
    let! bound = Net.bind bind_addr
    let listener = Result.get bound
    let target = Net.local_addr listener
    let! c_res = Net.connect target (Maybe.Some 5000)
    let client = Result.get c_res
    let! s_res = Net.accept listener (Maybe.Some 5000)
    let server = Result.get s_res
    let! _ = Net.close_listener listener
    return (client, server)
}

def main :: unit -> i32 = \() ->
    let! (client, server) = open_pair ()

    // 1. TCP_NODELAY get / set round-trip
    let! nd_on = Net.set_nodelay client true
    assert (Result.is_ok (ref nd_on))
    let! nd_v1 = Net.nodelay client
    assert (Result.get nd_v1 == true)
    let! nd_off = Net.set_nodelay client false
    assert (Result.is_ok (ref nd_off))
    let! nd_v2 = Net.nodelay client
    assert (Result.get nd_v2 == false)
    let! nd_on2 = Net.set_nodelay client true
    assert (Result.is_ok (ref nd_on2))
    let! nd_v3 = Net.nodelay client
    assert (Result.get nd_v3 == true)
    let! nd_srv = Net.set_nodelay server true
    assert (Result.is_ok (ref nd_srv))
    let! nd_srv_v = Net.nodelay server
    assert (Result.get nd_srv_v == true)

    // 2. 1,000 ping-pong rounds reusing one fixed send buffer and one fixed receive buffer: 0 allocations
    let send_buf = Array.init 64 (\i -> ((i * 7 + 3) % 256) as ubyte)
    let mut recv_buf = Array.init 64 (\_ -> 0ubyte)
    let start = Alloc.snapshot ()
    let mut round = 0
    while round < 1000 do
        let w = Net.write_slice client (ref send_buf[0..<64]) (Maybe.Some 5000)
        assert (Result.is_ok (ref w))
        let mut got = 0
        while got < 64 do
            match Net.read_into server (ref mut recv_buf[got..<64]) (Maybe.Some 5000) with
            | Result.Ok n ->
                assert (n > 0)
                got = got + n
            | Result.Error _ -> assert false
        assert (recv_buf[0] == send_buf[0] && recv_buf[63] == send_buf[63])
        let w2 = Net.write_slice server (ref recv_buf[0..<64]) (Maybe.Some 5000)
        assert (Result.is_ok (ref w2))
        let mut got2 = 0
        while got2 < 64 do
            match Net.read_into client (ref mut recv_buf[got2..<64]) (Maybe.Some 5000) with
            | Result.Ok n ->
                assert (n > 0)
                got2 = got2 + n
            | Result.Error _ -> assert false
        assert (recv_buf[0] == send_buf[0] && recv_buf[63] == send_buf[63])
        round = round + 1
    let used = Alloc.since start
    assert (used.allocs == 0 && used.bytes == 0)

    // 3. Empty slices: Ok 0 / Ok () immediately without blocking even when no data is pending
    match Net.read_into server (ref mut recv_buf[0..<0]) (Maybe.Some 5000) with
    | Result.Ok n -> assert (n == 0)
    | Result.Error _ -> assert false
    assert (Result.is_ok (ref (Net.write_slice client (ref send_buf[0..<0]) (Maybe.Some 5000))))

    // 4. Chunked sub-slice reads and exact content verification
    let payload = Array.init 100 (\i -> ((i * 13 + 5) % 256) as ubyte)
    let mut dst = Array.init 100 (\_ -> 0ubyte)
    assert (Result.is_ok (ref (Net.write_slice client (ref payload) (Maybe.Some 5000))))
    let mut off = 0
    while off < 100 do
        let stop = if off + 37 < 100 then off + 37 else 100
        match Net.read_into server (ref mut dst[off..<stop]) (Maybe.Some 5000) with
        | Result.Ok n ->
            assert (n > 0 && n <= stop - off)
            off = off + n
        | Result.Error _ -> assert false
    let mut idx = 0
    while idx < 100 do
        assert (dst[idx] == payload[idx])
        idx = idx + 1

    // 5. Invalid timeouts (0, -1, 2147483648) return InvalidInput (code 0)
    for bad_ms in [0, -1, 2147483648] do
        match Net.read_into server (ref mut recv_buf[0..]) (Maybe.Some bad_ms) with
        | Result.Error e -> assert (is_invalid e && e.code == 0i32)
        | Result.Ok _ -> assert false
        match Net.write_slice client (ref send_buf) (Maybe.Some bad_ms) with
        | Result.Error e -> assert (is_invalid e && e.code == 0i32)
        | Result.Ok _ -> assert false

    // 6. Timeout leaves stream usable afterwards
    match Net.read_into server (ref mut recv_buf[0..]) (Maybe.Some 25) with
    | Result.Error e -> assert (Net.error_kind e == Net.TimedOut)
    | Result.Ok _ -> assert false
    assert (Result.is_ok (ref (Net.write_slice client (ref send_buf[0..<4]) (Maybe.Some 5000))))
    let mut after_to = 0
    while after_to < 4 do
        match Net.read_into server (ref mut recv_buf[after_to..<4]) (Maybe.Some 5000) with
        | Result.Ok n ->
            assert (n > 0)
            after_to = after_to + n
        | Result.Error _ -> assert false
    assert (recv_buf[0] == send_buf[0] && recv_buf[3] == send_buf[3])

    // 7. EOF via half-close returns Ok 0
    let! _sh = Net.shutdown client Net.Write
    match Net.read_into server (ref mut recv_buf[0..]) (Maybe.Some 5000) with
    | Result.Ok n -> assert (n == 0)
    | Result.Error _ -> assert false

    // 8. Closed handle returns InvalidInput (EBADF) for all new APIs (including empty slice)
    let! _cl_c = Net.close client
    let! _cl_s = Net.close server
    match Net.read_into server (ref mut recv_buf[0..]) (Maybe.Some 100) with
    | Result.Error e -> assert (is_invalid e && e.code != 0i32)
    | Result.Ok _ -> assert false
    match Net.read_into server (ref mut recv_buf[0..<0]) (Maybe.Some 100) with
    | Result.Error e -> assert (is_invalid e && e.code != 0i32)
    | Result.Ok _ -> assert false
    match Net.write_slice client (ref send_buf) (Maybe.Some 100) with
    | Result.Error e -> assert (is_invalid e && e.code != 0i32)
    | Result.Ok _ -> assert false
    let! nd_dead_set = Net.set_nodelay client true
    match nd_dead_set with
    | Result.Error e -> assert (is_invalid e && e.code != 0i32)
    | Result.Ok _ -> assert false
    let! nd_dead_get = Net.nodelay client
    match nd_dead_get with
    | Result.Error e -> assert (is_invalid e && e.code != 0i32)
    | Result.Ok _ -> assert false

    // 9. Concurrent close wakes a tzroutine blocked in Net.read_into (TZ08)
    let! (c2, s2) = open_pair ()
    let (ready_tx, ready_rx) = DataChannel.bounded 1
    let wg = WaitGroup.create ()
    WaitGroup.go (ref wg) (Owned.function (\() ->
        let mut tz_buf = Array.init 16 (\_ -> 0ubyte)
        let _ = DataChannel.send (ref ready_tx) 1i64
        match Net.read_into s2 (ref mut tz_buf[0..]) (Maybe.Some 5000) with
        | Result.Error e -> assert (is_invalid e && e.code != 0i32)
        | Result.Ok _ -> assert false))
    let _ = DataChannel.recv (ref ready_rx)
    let! _ = Time.sleep_ms 15
    let! _cl_s2 = Net.close s2
    WaitGroup.wait (ref wg)
    let! _cl_c2 = Net.close c2

    do! IO.writeln $"e22-ok allocs={used.allocs} bytes={used.bytes}"
    0
"#;
    let project = root.join("app");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("Main.tz"), main_source).unwrap();
    for opt in ["-O0", "-O3"] {
        let exe = root.join(format!("e22{opt}{}", std::env::consts::EXE_SUFFIX));
        let built = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args([
                "build",
                project.to_str().unwrap(),
                opt,
                "--allocator",
                "counting",
                "--no-cache",
                "-o",
            ])
            .arg(&exe)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let ran = Command::new(&exe)
            .env("TSUZURI_MAXPROCS", "4")
            .output()
            .unwrap();
        assert!(
            ran.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout).replace("\r\n", "\n"),
            "e22-ok allocs=0 bytes=0\n",
            "{opt}"
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn e25_listen_options_keepalive_and_context_cancel() {
    use std::process::Command;

    let root = std::env::temp_dir().join(format!("tsuzuri-net-e25-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    let main_source = r#"def is_invalid :: own Os.Error -> bool
fn is_invalid err =
    match err.kind with
    | Os.InvalidInput -> true
    | _ -> false

def is_interrupted :: own Os.Error -> bool
fn is_interrupted err =
    match err.kind with
    | Os.Interrupted -> true
    | _ -> false

def main :: Array<string> -> i32 = \args ->
    let is_windows = args.length > 0 && args[0] == "win32"
    let loopback = Maybe.get (Net.parse_address (ref "127.0.0.1:0"))
    assert (Net.default_listen_options() == Net.ListenOptions { backlog: 1024, reuse_port: false })

    // 1. ListenOptions validation and Windows port-hijacking protection
    let! bad0 = Net.bind_with (Net.ListenOptions { backlog: 0, reuse_port: false }) loopback
    match bad0 with
    | Result.Error e -> assert (is_invalid e && e.code == 0i32)
    | Result.Ok _ -> assert false

    if is_windows then
        let! rp = Net.bind_with (Net.ListenOptions { backlog: 256, reuse_port: true }) loopback
        match rp with
        | Result.Error e -> assert (is_invalid e && e.code != 0i32)
        | Result.Ok _ -> assert false
    else
        let! rp1 = Net.bind_with (Net.ListenOptions { backlog: 256, reuse_port: true }) loopback
        let l1 = Result.get rp1
        let! rp2 = Net.bind_with (Net.ListenOptions { backlog: 256, reuse_port: true }) (Net.local_addr l1)
        let l2 = Result.get rp2
        let! _ = Net.close_listener l2
        let! _ = Net.close_listener l1
        ()

    // 2. Keep-Alive + zero-alloc read_into_ctx / write_slice_ctx + pre-cancelled Context leaves unread bytes intact
    let! bound = Net.bind_with (Net.ListenOptions { backlog: 512, reuse_port: false }) loopback
    let listener = Result.get bound
    let root = Context.background ()
    let active = Context.with_timeout root (10 * Time.second())
    let client = Result.get (Net.connect_ctx (Net.local_addr listener) active)
    let server = Result.get (Net.accept_ctx listener active)

    let! ka_ok = Net.set_keepalive client (Maybe.Some 5000)
    let! ka_sub = Net.set_keepalive client (Maybe.Some 100)
    let! ka_off = Net.set_keepalive client Maybe.None
    let! ka_bad0 = Net.set_keepalive client (Maybe.Some 0)
    let! ka_badn = Net.set_keepalive client (Maybe.Some (-1))
    assert (Result.is_ok (ref ka_ok) && Result.is_ok (ref ka_sub) && Result.is_ok (ref ka_off))
    match ka_bad0 with | Result.Error e -> assert (is_invalid e && e.code == 0i32) | Result.Ok _ -> assert false
    match ka_badn with | Result.Error e -> assert (is_invalid e && e.code == 0i32) | Result.Ok _ -> assert false

    // Seed 2 bytes into server's kernel recv buffer; pre-cancelled Context must NOT consume them!
    assert (Result.is_ok (ref (Net.write_ctx client [55ubyte, 66ubyte] active)))
    let! _ = Time.sleep_ms 10
    let canceled = Context.with_cancel root
    Context.cancel canceled
    let mut rbuf = Array.init 16 (\_ -> 0ubyte)
    match Net.read_into_ctx server (ref mut rbuf[0..]) canceled with
    | Result.Error e -> assert (is_interrupted e && e.code == 0i32)
    | Result.Ok _ -> assert false
    // Now active read_ctx reads both seeded bytes intact!
    let mut seeded = [0ubyte, 0ubyte]
    let mut seeded_got = 0
    while seeded_got < 2 do
        let chunk = Result.get (Net.read_ctx server (2 - seeded_got) active)
        assert (chunk.length > 0)
        for i in 0 ..< chunk.length do
            Array.set (seeded_got + i) chunk[i] (ref mut seeded)
        seeded_got = seeded_got + chunk.length
    assert (seeded[0] == 55ubyte && seeded[1] == 66ubyte)

    // Zero heap allocations across 200 round-trips of write_slice_ctx + read_into_ctx
    let send_buf = Array.init 16 (\i -> (i + 1) as ubyte)
    let snap = Alloc.snapshot ()
    for _round in 0 ..< 200 do
        assert (Result.is_ok (ref (Net.write_slice_ctx client (ref send_buf) active)))
        let mut got = 0
        while got < 16 do
            match Net.read_into_ctx server (ref mut rbuf[got..<16]) active with
            | Result.Ok n ->
                assert (n > 0)
                got = got + n
            | Result.Error _ -> assert false
    let used = Alloc.since snap
    assert (used.allocs == 0 && used.bytes == 0)

    // 3. Context.cancel from another tzroutine wakes blocked accept_ctx & read_into_ctx promptly without closing sockets
    let c_ctx = Context.with_cancel root
    let c_cancel = Context.share c_ctx
    let ready: Channel<unit> = Channel.make 1
    let ready_tx = Channel.share ready
    let done: Channel<bool> = Channel.make 1
    let done_tx = Channel.share done
    tzroutine {
        Channel.send ready_tx ()
        match Net.accept_ctx listener c_ctx with
        | Result.Error e -> Channel.send done_tx (is_interrupted e)
        | Result.Ok _ -> Channel.send done_tx false
    }
    let _ = Channel.recv ready
    Time.sleep (15 * Time.millisecond())
    Context.cancel c_cancel
    assert (Maybe.get (Channel.recv done))

    // Listener still accepts after cancellation!
    let c3 = Result.get (Net.connect_ctx (Net.local_addr listener) active)
    let s3 = Result.get (Net.accept_ctx listener active)
    let! _ = Net.close c3
    let! _ = Net.close s3

    // Expired deadline Context yields TimedOut
    let expired = Context.with_deadline root 0
    match Net.read_into_ctx server (ref mut rbuf[0..]) expired with
    | Result.Error e -> assert (Net.error_kind e == Net.TimedOut)
    | Result.Ok _ -> assert false

    let! _ = Net.close client
    let! _ = Net.close server
    let! _ = Net.close_listener listener
    do! IO.writeln $"e25-ok allocs={used.allocs}"
    0
"#;
    let project = root.join("app");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("Main.tz"), main_source).unwrap();
    let arg = if cfg!(windows) { "win32" } else { "posix" };
    for opt in ["-O0", "-O3"] {
        let exe = root.join(format!("e25{opt}{}", std::env::consts::EXE_SUFFIX));
        let built = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args([
                "build",
                project.to_str().unwrap(),
                opt,
                "--allocator",
                "counting",
                "--no-cache",
                "-o",
            ])
            .arg(&exe)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let ran = Command::new(&exe)
            .arg(arg)
            .env("TSUZURI_MAXPROCS", "4")
            .output()
            .unwrap();
        assert!(
            ran.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout).replace("\r\n", "\n"),
            "e25-ok allocs=0\n",
            "{opt}"
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn e23_vectored_write_and_unix_sockets() {
    use std::process::Command;

    let root = std::env::temp_dir().join(format!("tz-e23-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    // Verify @no_alloc compatibility of write_vectored + read_into_unix + write_vectored_unix
    let no_alloc_probe = module(
        "@no_alloc
def send_frame :: Net.TcpStream -> ref [ubyte] -> ref [ubyte] -> Result<unit, Os.Error>
fn send_frame s hdr body =
    let parts = [hdr, body]
    Net.write_vectored s (ref parts) (Maybe.Some 5000)

@no_alloc
def send_unix_frame :: Net.UnixStream -> ref [ubyte] -> ref [ubyte] -> Result<unit, Os.Error>
fn send_unix_frame s hdr body =
    let parts = [hdr, body]
    Net.write_vectored_unix s (ref parts) (Maybe.Some 5000)
",
    );
    assert!(llvm::reaches_net(&no_alloc_probe));

    let main_source = r#"def is_invalid :: own Os.Error -> bool
fn is_invalid err =
    match err.kind with
    | Os.InvalidInput -> true
    | _ -> false

def is_not_found :: own Os.Error -> bool
fn is_not_found err =
    match err.kind with
    | Os.NotFound -> true
    | _ -> false

def main :: Array<string> -> i32 = \args ->
    let! _ = File.remove $"{args[0]}"

    // 1. Path validation: empty, NUL, abstract-namespace leading NUL, sun_path overflow, missing path NotFound
    let! b_empty = Net.bind_unix ""
    let! b_nul = Net.bind_unix "x\u0000y"
    let! c_abs = Net.connect_unix "\u0000abs" (Maybe.Some 100)
    let! b_long = Net.bind_unix (String.repeat 108 (ref "a"))
    match b_empty with | Result.Error e -> assert (is_invalid e && e.code == 0i32) | Result.Ok _ -> assert false
    match b_nul with | Result.Error e -> assert (is_invalid e && e.code == 0i32) | Result.Ok _ -> assert false
    match c_abs with | Result.Error e -> assert (is_invalid e && e.code == 0i32) | Result.Ok _ -> assert false
    match b_long with | Result.Error e -> assert (is_invalid e && e.code == 0i32) | Result.Ok _ -> assert false

    let! c_missing = Net.connect_unix $"{args[0]}" (Maybe.Some 500)
    match c_missing with | Result.Error e -> assert (is_not_found e) | Result.Ok _ -> assert false

    // 2. Unix domain stream socket + zero-alloc write_vectored_unix / read_into_unix (200 round-trips)
    let! ul_res = Net.bind_unix $"{args[0]}"
    let ul = Result.get ul_res
    let! uc_res = Net.connect_unix $"{args[0]}" (Maybe.Some 5000)
    let uc = Result.get uc_res
    let! us_res = Net.accept_unix ul (Maybe.Some 5000)
    let us = Result.get us_res

    let hdr = [65ubyte, 66ubyte, 67ubyte]
    let mid: [ubyte] = []
    let body = [1ubyte, 2ubyte, 3ubyte, 4ubyte, 5ubyte]
    let mut recv = Array.init 8 (\_ -> 0ubyte)
    let snap = Alloc.snapshot ()
    for _round in 0 ..< 200 do
        let parts = [ref hdr, ref mid, ref body]
        assert (Result.is_ok (ref (Net.write_vectored_unix uc (ref parts) (Maybe.Some 5000))))
        let mut got = 0
        while got < 8 do
            match Net.read_into_unix us (ref mut recv[got..<8]) (Maybe.Some 5000) with
            | Result.Ok n ->
                assert (n > 0)
                got = got + n
            | Result.Error _ -> assert false
        assert (recv[0] == 65ubyte && recv[2] == 67ubyte && recv[7] == 5ubyte)
    let used = Alloc.since snap
    assert (used.allocs == 0 && used.bytes == 0)

    // Shutdown + EOF + close + cleanup
    let! _ = Net.shutdown_unix uc Net.Write
    match Net.read_into_unix us (ref mut recv[0..]) (Maybe.Some 5000) with
    | Result.Ok n -> assert (n == 0)
    | Result.Error _ -> assert false
    let! _ = Net.close_unix uc
    let! _ = Net.close_unix us
    let! _ = Net.close_unix_listener ul
    let! _ = File.remove $"{args[0]}"
    do! IO.writeln $"e23-ok allocs={used.allocs}"
    0
"#;
    let project = root.join("app");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("Main.tz"), main_source).unwrap();
    for (idx, opt) in ["-O0", "-O3"].into_iter().enumerate() {
        let exe = root.join(format!("e23{opt}{}", std::env::consts::EXE_SUFFIX));
        let built = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args([
                "build",
                project.to_str().unwrap(),
                opt,
                "--allocator",
                "counting",
                "--no-cache",
                "-o",
            ])
            .arg(&exe)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let sock = root.join(format!("s{idx}"));
        assert!(
            sock.to_str().unwrap().len() < 100,
            "temp socket path too long: {}",
            sock.display()
        );
        let ran = Command::new(&exe)
            .arg(&sock)
            .env("TSUZURI_MAXPROCS", "4")
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&sock);
        assert!(
            ran.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout).replace("\r\n", "\n"),
            "e23-ok allocs=0\n",
            "{opt}"
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// E26: `Net.send_file` in `@no_alloc` code, and a program that sends ranges of a file which this test wrote: a range
/// from the middle 50 times without a heap allocation and without moving the position of the handle, a count past
/// the end, the whole file (16 MiB and 123 bytes) to a tzroutine that starts reading late, byte for byte, and a send
/// during which the handle is closed and another file is opened.
#[test]
fn e26_send_file_sends_ranges_without_allocating() {
    use std::process::Command;

    let no_alloc_probe = module(
        "@no_alloc
def send_range :: Net.TcpStream -> File.Handle -> Result<i64, Os.Error>
fn send_range stream file = Net.send_file stream file 100 400 (Maybe.Some 5000)

@no_alloc
def send_unix_range :: Net.UnixStream -> File.Handle -> Result<i64, Os.Error>
fn send_unix_range stream file = Net.send_file_unix stream file 100 400 (Maybe.Some 5000)
",
    );
    assert!(llvm::reaches_net(&no_alloc_probe));
    // The IR names both parts of the runtime: os.c has the table of open files, and net.c sends.
    let text = ir(&no_alloc_probe, llvm::Entry::Library, false);
    assert!(
        text.contains("declare i64 @tsuzuri_os_file_acquire(i64)")
            && text.contains("declare void @tsuzuri_os_file_release(i64)"),
        "{text}"
    );
    assert!(
        text.contains("declare i64 @tsuzuri_net_send_file(i32, i64, i64, i64, i64, i64)"),
        "{text}"
    );
    // Every send is between the call that takes the file of the handle and the call that gives it back.
    let acquire = "call i64 @tsuzuri_os_file_acquire(";
    let release = "call void @tsuzuri_os_file_release(";
    assert!(text.contains(acquire), "{text}");
    assert_eq!(
        text.matches(acquire).count(),
        text.matches(release).count(),
        "{text}"
    );
    let mut rest = text.as_str();
    while let Some(taken) = rest.find(acquire) {
        let after = &rest[taken..];
        let sent = after
            .find("call i64 @tsuzuri_net_send_file(")
            .expect("a send after the file is taken");
        let given = after.find(release).expect("the file is given back");
        let next = after[acquire.len()..]
            .find(acquire)
            .map_or(after.len(), |at| at + acquire.len());
        assert!(sent < given && given < next, "{text}");
        rest = &after[given..];
    }

    let root = std::env::temp_dir().join(format!("tz-e26-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let project = root.join("app");
    std::fs::create_dir_all(&project).unwrap();
    // WebAssembly has no build with both sockets and files, so a module that reaches `send_file` is refused.
    let wasm_source = root.join("Wasm.tz");
    std::fs::write(
        &wasm_source,
        "export def send :: Net.TcpStream -> File.Handle -> bool\nfn send stream file = Result.is_ok (ref (Net.send_file stream file 0 10 (Maybe.Some 100)))\n",
    )
    .unwrap();
    for features in [
        &["--wasm-feature", "jspi", "--wasm-feature", "net"][..],
        &["--wasm-host", "wasi"][..],
        &[][..],
    ] {
        let refused = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["build", wasm_source.to_str().unwrap(), "--target", "wasm32"])
            .args(features)
            .arg("-o")
            .arg(root.join("out.wasm"))
            .output()
            .unwrap();
        assert!(!refused.status.success(), "{features:?}");
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("error[E2000]"),
            "{features:?}: {}",
            String::from_utf8_lossy(&refused.stderr)
        );
    }
    let size: usize = 16 * 1024 * 1024 + 123;
    let content: Vec<u8> = (0..size)
        .map(|index| ((index * 31 + (index / 256) * 7 + (index / 65536)) % 251) as u8)
        .collect();
    let data = root.join("data.bin");
    std::fs::write(&data, &content).unwrap();
    // The pattern never has the byte 255.
    let other = root.join("other.bin");
    std::fs::write(&other, vec![255u8; size]).unwrap();
    std::fs::write(
        project.join("Main.tz"),
        r#"def pat :: own i64 -> ubyte
fn pat i = ((i * 31 + (i / 256) * 7 + (i / 65536)) % 251) as ubyte

def sent_is :: own Result<i64, Os.Error> -> own i64 -> bool
fn sent_is result expected =
    match result with
    | Result.Ok sent -> sent == expected
    | Result.Error _ -> false

def expect_range :: own Net.TcpStream -> own i64 -> own i64 -> bool
fn expect_range stream offset count =
    let mut buffer = Array.init 65536 (\_ -> 0ubyte)
    let mut got = 0
    let mut good = true
    while good && got < count do
        let room = if count - got < 65536 then count - got else 65536
        match Net.read_into stream (ref mut buffer[0..<room]) (Maybe.Some 30000) with
        | Result.Ok n ->
            if n == 0 then good = false
            else
                for k in 0 ..< n do
                    if buffer[k] != pat (offset + got + k) then good = false
                got = got + n
        | Result.Error _ -> good = false
    good

def main :: Array<string> -> i32 = \args ->
    let size = 16777216 + 123
    let loopback = Maybe.get (Net.parse_address "127.0.0.1:0")
    let! bound = Net.bind loopback
    let listener = Result.get bound
    let! c_res = Net.connect (Net.local_addr listener) (Maybe.Some 5000)
    let client = Result.get c_res
    let! s_res = Net.accept listener (Maybe.Some 5000)
    let server = Result.get s_res
    let! opened = File.open $"{args[0]}" File.Read
    let file = Result.get opened

    let mut check = Array.init 1000 (\_ -> 0ubyte)
    let snap = Alloc.snapshot ()
    for _round in 0 ..< 50 do
        assert (sent_is (Net.send_file client file 100 400 (Maybe.Some 5000)) 400)
        let mut got = 0
        while got < 400 do
            match Net.read_into server (ref mut check[got..<400]) (Maybe.Some 5000) with
            | Result.Ok n ->
                assert (n > 0)
                got = got + n
            | Result.Error _ -> assert false
        for k in 0 ..< 400 do assert (check[k] == pat (100 + k))
    let used = Alloc.since snap
    assert (used.allocs == 0 && used.bytes == 0)
    match File.read_into file (ref mut check[0..]) with
    | Result.Ok n ->
        assert (n > 0)
        for k in 0 ..< n do assert (check[k] == pat k)
    | Result.Error _ -> assert false

    assert (sent_is (Net.send_file client file (size - 1000) 9223372036854775807 (Maybe.Some 5000)) 1000)
    assert (expect_range server (size - 1000) 1000)
    assert (sent_is (Net.send_file client file size 10 (Maybe.Some 5000)) 0)
    assert (sent_is (Net.send_file client file 0 0 (Maybe.Some 5000)) 0)
    assert (Result.is_error (ref (Net.send_file client file (-1) 10 (Maybe.Some 5000))))

    let wg = WaitGroup.create ()
    let good = Arc.new (Atomic.create 0)
    let good_ref = Arc.share (ref good)
    WaitGroup.go (ref wg) (Owned.function (\() ->
        Time.sleep (30 * Time.millisecond())
        if expect_range server 0 size then Atomic.store (Arc.get (ref good_ref)) 1))
    assert (sent_is (Net.send_file client file 0 size (Maybe.Some 60000)) size)
    WaitGroup.wait (ref wg)
    assert (Atomic.load (Arc.get (ref good)) == 1)

    // The handle is closed during a send, and another file is opened: the send goes on with the file that it
    // began with. The first bytes have arrived, so the send has begun and holds a reference of its own to the
    // file; then the handle is closed and a file of other bytes is opened (the system gives it the number that
    // the closed file had); every byte that arrives is still the first file's. After that the closed handle is
    // refused, whatever was opened since.
    let! held_c = Net.connect (Net.local_addr listener) (Maybe.Some 5000)
    let! held_s = Net.accept listener (Maybe.Some 5000)
    let held_out = Result.get held_c
    let held_in = Result.get held_s
    let! victim_opened = File.open $"{args[0]}" File.Read
    let victim = Result.get victim_opened
    let wg_held = WaitGroup.create ()
    let held_good = Arc.new (Atomic.create 0)
    let held_ref = Arc.share (ref held_good)
    WaitGroup.go (ref wg_held) (Owned.function (\() ->
        if sent_is (Net.send_file held_out victim 0 size (Maybe.Some 60000)) size then Atomic.store (Arc.get (ref held_ref)) 1))
    assert (expect_range held_in 0 4096)
    let! _ = File.close victim
    let! other_opened = File.open $"{args[1]}" File.Read
    let other = Result.get other_opened
    assert (expect_range held_in 4096 (size - 4096))
    WaitGroup.wait (ref wg_held)
    assert (Atomic.load (Arc.get (ref held_good)) == 1)
    assert (Result.is_error (ref (Net.send_file held_out victim 0 10 (Maybe.Some 5000))))
    let! _ = File.close other
    let! _ = Net.close held_out
    let! _ = Net.close held_in

    let! _ = Net.close client
    assert (Result.is_error (ref (Net.send_file client file 0 10 (Maybe.Some 5000))))
    let! _ = Net.close server
    let! _ = Net.close_listener listener
    let! _ = File.close file
    do! IO.writeln "e26-ok"
    0
"#,
    )
    .unwrap();
    for opt in ["-O0", "-O3"] {
        let exe = root.join(format!("e26{opt}{}", std::env::consts::EXE_SUFFIX));
        let built = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args([
                "build",
                project.to_str().unwrap(),
                opt,
                "--allocator",
                "counting",
                "--no-cache",
                "-o",
            ])
            .arg(&exe)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        for procs in ["1", "4"] {
            let ran = Command::new(&exe)
                .arg(&data)
                .arg(&other)
                .env("TSUZURI_MAXPROCS", procs)
                .output()
                .unwrap();
            assert!(
                ran.status.success(),
                "{opt} with {procs} Ps: {}",
                String::from_utf8_lossy(&ran.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&ran.stdout).replace("\r\n", "\n"),
                "e26-ok\n",
                "{opt} with {procs} Ps"
            );
        }
    }
    assert_eq!(std::fs::read(&data).unwrap(), content);
    std::fs::remove_dir_all(root).unwrap();
}
