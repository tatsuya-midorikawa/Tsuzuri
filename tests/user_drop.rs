use tsuzuri::check::CheckedModule;
use tsuzuri::{analyze, llvm};

fn accepts(source: &str) -> CheckedModule {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    module
}

fn rejects(source: &str, code: &str, message: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    assert!(
        error.message.contains(message),
        "{source}\n{}",
        error.message
    );
}

const RESOURCE: &str = "extern def drop_log :: i64 -> unit\nrecord Resource { id: i64, name: string }\ninstance Drop<Resource> { fn drop value = drop_log value.id }\n";
const HANDLE: &str = "extern def drop_log :: i64 -> unit\nrecord Handle<'a> { id: i64, value: 'a }\ninstance Drop<Handle<'a>> { fn drop value = drop_log value.id }\n";
const RECORDS_AND_UNIONS: &str =
    "only records and unions declared in this program can implement Drop";
const EVERY_INSTANTIATION: &str = "a Drop instance must cover every instantiation; write every type parameter as a distinct type variable";

#[test]
fn accepts_drop_instances_for_records_and_unions() {
    accepts(&format!(
        "{RESOURCE}union Slot = Empty | Full of i64\ninstance Drop<Slot> {{ fn drop _value = drop_log 0 }}\nexport def both :: i64\nfn both =\n    let slot = Full 2\n    let resource = Resource {{ id: 1, name: \"a\" }}\n    resource.id + (match slot with | Full value -> value | Empty -> 0)\n"
    ));
}

#[test]
fn accepts_generic_drop_instance_covering_the_type() {
    accepts(&format!(
        "{HANDLE}export def handles :: i64\nfn handles =\n    let first = Handle {{ id: 4, value: 4 }}\n    let second = Handle {{ id: 5, value: \"five\" }}\n    first.id + second.id\n"
    ));
}

#[test]
fn rejects_drop_for_builtin_and_std_types() {
    for head in ["i64", "[i64]", "(i64 * i64)", "Maybe<'a>"] {
        rejects(
            &format!("instance Drop<{head}> {{ fn drop _value = () }}"),
            "E1016",
            RECORDS_AND_UNIONS,
        );
    }
}

#[test]
fn rejects_partial_or_repeated_type_arguments() {
    rejects(
        "record Handle<'a> { value: 'a }\ninstance Drop<Handle<i64>> { fn drop _value = () }",
        "E1016",
        EVERY_INSTANTIATION,
    );
    rejects(
        "record Pair<'a, 'b> { left: 'a, right: 'b }\ninstance Drop<Pair<'a, 'a>> { fn drop _value = () }",
        "E1016",
        EVERY_INSTANTIATION,
    );
}

#[test]
fn rejects_constrained_drop_instance() {
    rejects(
        "record Handle<'a> { value: 'a }\ninstance Eq<'a> => Drop<Handle<'a>> { fn drop _value = () }",
        "E1016",
        "Drop instances cannot have constraints; drop must work for every instantiation",
    );
}

#[test]
fn keeps_existing_copy_and_deriving_errors() {
    rejects(
        "record Resource { id: i64 }\ninstance Copy<Resource> {}",
        "E1016",
        "built-in instances and marker classes cannot be overridden",
    );
    rejects(
        "record Resource { id: i64 } deriving (Drop)",
        "E1025",
        "only Eq, Ord, Display, Hash, Default, Encode, Decode and Arbitrary can be derived",
    );
}

#[test]
fn rejects_duplicate_drop_instance() {
    rejects(
        &format!("{RESOURCE}instance Drop<Resource> {{ fn drop _value = () }}"),
        "E1016",
        "overlapping instance for Drop<Main.Resource>",
    );
}

#[test]
fn rejects_direct_drop_calls() {
    let message = "'Drop.drop' runs automatically when a value is dropped; let the value go out of scope or pass it to a function that consumes it";
    rejects(
        &format!(
            "{RESOURCE}def close :: Resource -> unit\nfn close value =\n    let mut owned = value\n    Drop.drop (ref mut owned)\n"
        ),
        "E1016",
        message,
    );
    rejects(
        "record Twice { id: i64 }\ninstance Drop<Twice> { fn drop value = Drop.drop value }",
        "E1016",
        message,
    );
}

const COUNTER: &str = "extern def drop_log :: i64 -> unit\nrecord Counter { id: i64 }\ninstance Drop<Counter> { fn drop value = drop_log value.id }\ndef take :: Counter -> i64 = \\counter -> counter.id\n";

#[test]
fn drop_types_are_not_copy() {
    let twice =
        "export def twice :: i64\nfn twice =\n    let r = Counter { id: 1 }\n    take r + take r\n";
    let copy = COUNTER.replace(
        "instance Drop<Counter> { fn drop value = drop_log value.id }\n",
        "",
    );
    let module = accepts(&format!("{copy}{twice}"));
    let types = module.types();
    let counter = module
        .records
        .iter()
        .position(|record| record.name == "Main.Counter")
        .unwrap();
    assert!(tsuzuri::check::Type::Record(counter, Box::default()).is_copy(&types));
    rejects(
        &format!("{COUNTER}{twice}"),
        "E1012",
        "use of moved or partially moved value 'r'",
    );
}

#[test]
fn drop_types_cannot_be_captured_by_function_values() {
    let error = analyze(&format!(
        "{COUNTER}export def capture :: i64\nfn capture =\n    let r = Counter {{ id: 1 }}\n    let read = \\_ -> r.id\n    read ()\n"
    ))
    .expect_err("Drop types are not Capture");
    assert_eq!(error.code, "E1005", "{}", error.message);
    assert!(
        error.message.starts_with("cannot capture ")
            && error.message.contains(" in a reusable function;"),
        "{}",
        error.message
    );
}

#[test]
fn drop_types_can_be_sent_to_tzroutines() {
    accepts(&format!(
        "{COUNTER}export def sent :: i64\nfn sent =\n    let r = Counter {{ id: 7 }}\n    tzroutine {{ let _id = r.id }}\n    0\n"
    ));
}

#[test]
fn specializes_drop_once_per_concrete_type() {
    let module = accepts(&format!(
        "{HANDLE}def make :: 'a -> Handle<'a> = \\value -> Handle {{ id: 1, value: value }}\nexport def handles :: i64\nfn handles =\n    let first = make 4\n    let second = make \"five\"\n    let third = Handle {{ id: 6, value: 6 }}\n    first.id + second.id + third.id\n"
    ));
    let types = module.types();
    let mut names: Vec<_> = module
        .user_drops
        .keys()
        .map(|ty| ty.display(&types))
        .collect();
    names.sort();
    assert_eq!(names, ["Main.Handle<i32>", "Main.Handle<string>"]);
    for function in module.user_drops.values() {
        assert!(module.functions[*function].name.contains(".drop"));
    }
}

#[test]
fn programs_without_drop_have_no_user_drops() {
    let module = accepts(
        "record Point { x: i64, label: string }\nunion Shape = Empty | Dot of Point\nunion Chain = End | Link of i64 * Chain\nexport def shapes :: i64\nfn shapes =\n    let shape = Dot (Point { x: 1, label: \"a\" })\n    let chain = Link (2, Link (3, End))\n    let total = (Parallel.init 1 (\\_index -> 4))[0]\n    total + (match shape with | Dot point -> point.x | Empty -> 0) + (match chain with | Link (value, _) -> value | End -> 0)\n",
    );
    assert!(module.user_drops.is_empty());
    assert!(module.records.iter().all(|record| !record.user_drop));
    assert!(module.unions.iter().all(|union| !union.user_drop));
}

const MOVE_OUT: &str = "cannot move a field or payload out of a value whose type implements Drop; borrow it with 'ref' instead";
const MAKE: &str = "def make :: i64 -> Resource = \\id -> Resource { id: id, name: \"r\" }\n";

#[test]
fn rejects_moving_fields_out_of_drop_types() {
    rejects(
        &format!("{RESOURCE}def name_of :: Resource -> string\nfn name_of value = value.name\n"),
        "E1012",
        MOVE_OUT,
    );
    rejects(
        &format!(
            "{RESOURCE}{MAKE}export def temporary :: i64\nfn temporary =\n    let name = (make 1).name\n    name.length\n"
        ),
        "E1012",
        MOVE_OUT,
    );
    rejects(
        "extern def drop_log :: i64 -> unit\nunion Slot = Empty | Full of string\ninstance Drop<Slot> { fn drop _value = drop_log 1 }\ndef text_of :: Slot -> string\nfn text_of slot =\n    match slot with\n    | Full text -> text\n    | Empty -> \"\"\n",
        "E1012",
        MOVE_OUT,
    );
}

#[test]
fn allows_copy_fields_and_borrows_of_drop_types() {
    accepts(&format!(
        "{RESOURCE}{MAKE}def take :: Resource -> i64 = \\value -> value.id\nexport def reads :: i64\nfn reads =\n    let r = make 1\n    let length = String.len (ref r.name)\n    let first = (make 2).id\n    let slot = Full 3\n    let payload = match slot with | Full value -> value | Empty -> 0\n    r.id + length + first + payload + take r\nunion Slot = Empty | Full of i64\ninstance Drop<Slot> {{ fn drop _value = drop_log 1 }}\n"
    ));
}

#[test]
fn rejects_record_update_of_drop_types() {
    rejects(
        &format!(
            "{RESOURCE}def rename :: Resource -> Resource\nfn rename value = {{ value with name = \"c\" }}\n"
        ),
        "E1012",
        "cannot update a value whose type implements Drop; construct a new value instead",
    );
}

#[test]
fn rejects_replacing_the_whole_value_inside_drop() {
    rejects(
        "record Resource { id: i64, name: string }\ninstance Drop<Resource> { fn drop value = deref value = Resource { id: 0, name: \"\" } }",
        "E1012",
        "cannot replace the whole value inside Drop.drop; read or borrow its fields instead",
    );
    // Record fields are immutable everywhere, so a field assignment keeps its existing error.
    rejects(
        "record Resource { id: i64, name: string }\ninstance Drop<Resource> { fn drop value = value.id = 0 }",
        "E1012",
        "assignment replaces a mutable binding; record fields, array elements, and list elements are immutable",
    );
    accepts(
        "record Resource { id: i64, name: string }\ndef reset :: ref mut Resource -> unit = \\value -> deref value = Resource { id: 0, name: \"\" }\nexport def outside :: i64\nfn outside =\n    let mut r = Resource { id: 1, name: \"a\" }\n    reset (ref mut r)\n    r.id\n",
    );
    // A callee given the exclusive reference could replace the value just the same.
    let reset = "extern def drop_log :: i64 -> unit\nrecord Resource { id: i64, name: string }\ndef reset :: ref mut Resource -> unit = \\value -> deref value = Resource { id: 0, name: \"\" }\ndef apply :: 'a -> ('a -> unit) -> unit = \\x f -> f x\ndef read :: ref Resource -> i64 = \\value -> value.id\n";
    for body in [
        "reset value",
        "reset (ref mut (deref value))",
        "apply value reset",
        "{ let other = value; drop_log other.id }",
    ] {
        rejects(
            &format!("{reset}instance Drop<Resource> {{ fn drop value = {body} }}"),
            "E1012",
            "cannot pass the value on as 'ref mut' inside Drop.drop; read it or borrow it with 'ref' instead",
        );
    }
    accepts(&format!(
        "{reset}instance Drop<Resource> {{ fn drop value = drop_log (read value + read (ref (deref value))) }}"
    ));
}

/// The body of the LLVM function whose definition line contains `name`.
fn function_body<'a>(ir: &'a str, name: &str) -> &'a str {
    let start = ir
        .lines()
        .position(|line| line.starts_with("define ") && line.contains(name))
        .unwrap_or_else(|| panic!("no definition of {name}"));
    let offset: usize = ir.lines().take(start).map(|line| line.len() + 1).sum();
    let body = &ir[offset..];
    &body[..body.find("\n}\n").unwrap()]
}

fn user_drop_symbol(module: &CheckedModule, ty: &str) -> String {
    let function = module
        .user_drops
        .iter()
        .find_map(|(key, function)| (key.display(&module.types()) == ty).then_some(*function))
        .unwrap_or_else(|| panic!("no user drop for {ty}"));
    format!("@tz.fn.{}", module.functions[function].qualified_name())
}

#[test]
fn drop_glue_calls_user_drop_before_fields() {
    let module = accepts(&format!(
        "{RESOURCE}export def scopes :: i64\nfn scopes =\n    let first = Resource {{ id: 1, name: \"a\" + \"b\" }}\n    first.id\n"
    ));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(ir.contains("%tz.record.Main.Resource = type { i64, %tz.string, i8 }"));
    let body = function_body(&ir, "@tz.fn.Main.scopes(");
    let symbol = user_drop_symbol(&module, "Main.Resource");
    let call = body
        .find(&format!("call fastcc i8 {symbol}(ptr "))
        .expect("the drop glue calls the user drop");
    let free = body
        .rfind("call void @tz.free(")
        .expect("the name field is freed");
    assert!(call < free, "{body}");
    // Moved-out storage is zero, so a cleared live flag skips the call.
    assert!(body[..call].contains("icmp ne i8 "), "{body}");
}

#[test]
fn recursive_drop_calls_user_drop_before_enqueue() {
    // PM18: single self-recursive Drop union uses headerless tagged `{ i32, ptr }` and still calls
    // the user drop once per node before reading/freeing it; every case still allocates a node.
    let module = accepts(
        "extern def drop_log :: i64 -> unit\nunion Counted = Stop | More of Counted\ninstance Drop<Counted> { fn drop _value = drop_log 1 }\nexport def chain :: i64\nfn chain =\n    let counted = More (More Stop)\n    match counted with | More _ -> 1 | Stop -> 0\n",
    );
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(ir.contains("%\"tz.rec.node.Main.Counted\" = type { i32, ptr }"));
    let body = function_body(&ir, "@\"tz.drop.rec.Main.Counted\"(");
    let symbol = user_drop_symbol(&module, "Main.Counted");
    let call = body
        .find(&format!("call fastcc i8 {symbol}(ptr "))
        .expect("the node helper calls the user drop");
    let free = body
        .find("call void @tz.free(")
        .expect("the helper frees the node after dropping");
    assert!(call < free, "{body}");
    // Every case owns a node, so the nullary first case is not null.
    let construct = function_body(&ir, "@tz.fn.Main.chain(");
    assert_eq!(
        construct.matches("ptr @tz.alloc(").count(),
        3,
        "{construct}"
    );

    // Mutually recursive Drop unions keep the generic pending queue and call user drop before enqueue.
    let mutual = accepts(
        "extern def drop_log :: i64 -> unit\nunion Ping = PStop | ToPong of Pong\nunion Pong = QStop | ToPing of Ping\ninstance Drop<Ping> { fn drop _value = drop_log 1 }\nexport def pair :: i64\nfn pair =\n    let p = ToPong (ToPing PStop)\n    match p with | ToPong _ -> 1 | PStop -> 0\n",
    );
    let mutual_ir = llvm::emit(&mutual, llvm::Entry::Library).unwrap();
    let mutual_body = function_body(&mutual_ir, "@\"tz.drop.rec.Main.Ping\"(");
    let mutual_symbol = user_drop_symbol(&mutual, "Main.Ping");
    let call = mutual_body
        .find(&format!("call fastcc i8 {mutual_symbol}(ptr "))
        .expect("the mutual helper calls the user drop");
    let enqueue = mutual_body
        .find("call void @tz.rec.enqueue(")
        .expect("the mutual helper queues the child node");
    assert!(call < enqueue, "{mutual_body}");
}

fn fingerprint(source: &str) -> String {
    tsuzuri::formatter::ast_fingerprint(tsuzuri::parser::parse(source).unwrap())
}

#[test]
fn use_bindings_bind_drop_values_in_blocks_and_computations() {
    let module = accepts(&format!(
        "{RESOURCE}{MAKE}export def scoped :: i64\nfn scoped =\n    use first = make 1\n    use second: Resource = make 2\n    first.id + second.id\nexport def braced :: i64\nfn braced = {{ use first = make 3; use _guard = make 4; first.id }}\nexport def computed :: i64\nfn computed =\n    let result = Maybe {{\n        use _held = make 5\n        let! value = Maybe.Some 10\n        return value + 1\n    }}\n    Maybe.or 0 result\nexport def bound :: i64\nfn bound =\n    let result = Maybe {{\n        use! resource = Maybe.Some (make 6)\n        return resource.id\n    }}\n    Maybe.or 0 result\nexport def spawned :: i64\nfn spawned =\n    tzroutine {{\n        use inner = make 7\n        let _id = inner.id\n    }}\n    0\nexport def resulted :: i64\nfn resulted =\n    let result: Result<i64, string> = Result {{\n        use! resource = Result.Ok (make 8)\n        return resource.id\n    }}\n    Result.get result\n"
    ));
    assert_eq!(module.user_drops.len(), 1);
    assert!(fingerprint("use x = 1\nx").contains("using: true"));
    assert_ne!(fingerprint("use x = 1\nx"), fingerprint("let x = 1\nx"));
}

#[test]
fn use_is_a_contextual_keyword() {
    accepts(
        "def use :: i64 -> i64\nfn use value = value + 1\nexport def call :: i64\nfn call =\n    let count = use 2\n    use count\n",
    );
}

#[test]
fn use_bindings_require_drop_values() {
    rejects(
        "def f :: i64\nfn f =\n    use x = 1\n    x\n",
        "E1005",
        "'use' needs a value whose type implements Drop; i64 does not, so bind it with 'let'",
    );
    rejects(
        "def keep :: 'a -> unit\nfn keep value =\n    use _held = value\n    ()\nexport def call :: unit\nfn call = keep 1il\n",
        "E1005",
        "no instance for Drop<i64>",
    );
    rejects(
        &format!("{RESOURCE}{MAKE}def f :: i64\nfn f =\n    use mut x = make 1\n    x.id\n"),
        "E0002",
        "a use binding cannot be mutable; bind the value with 'let mut' instead",
    );
    rejects(
        &format!(
            "{RESOURCE}{MAKE}def f :: Maybe<i64>\nfn f = Maybe {{\n    use! a = Maybe.Some (make 1)\n    and! b = Maybe.Some 2\n    return b\n}}\n"
        ),
        "E0002",
        "'use!' cannot start an and! group",
    );
    // The continuation after let! is a function value, so it cannot capture a Drop value.
    rejects(
        &format!(
            "{RESOURCE}{MAKE}def f :: Maybe<i64>\nfn f = Maybe {{\n    use held = make 1\n    let! value = Maybe.Some 2\n    return value + held.id\n}}\n"
        ),
        "E1005",
        "cannot capture Main.Resource in a reusable function",
    );
}

#[test]
fn owned_drop_releases_values_early() {
    let module = accepts(&format!(
        "{RESOURCE}{MAKE}export def early :: i64\nfn early =\n    let first = make 1\n    Owned.drop first\n    let second = make 2\n    second.id\n"
    ));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    let symbol = user_drop_symbol(&module, "Main.Resource");
    let body = function_body(&ir, "tz.builtin.Owned.drop.");
    assert!(
        body.contains(&format!("call fastcc i8 {symbol}(ptr ")),
        "{body}"
    );
    rejects(
        &format!(
            "{RESOURCE}{MAKE}export def twice :: i64\nfn twice =\n    let first = make 1\n    Owned.drop first\n    first.id\n"
        ),
        "E1012",
        "use of moved or partially moved value 'first'",
    );
}

const OWNED: &str = "export def owned :: i64\nfn owned =\n    let held = make 7\n    let add = Owned.function (\\amount -> amount + held.id)\n";

#[test]
fn owned_functions_keep_drop_captures_across_calls() {
    let module = accepts(&format!(
        "{RESOURCE}{MAKE}{OWNED}    Owned.call (ref add) 1 + Owned.call (ref add) 2\n"
    ));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    let apply = function_body(&ir, "@tz.apply.$lambda.");
    let call = apply
        .find("call fastcc i64 @tz.fn.$lambda.")
        .expect("the body is called");
    let branch = apply
        .find("br i1 %borrow")
        .expect("borrowed calls skip the drop");
    let drop = apply
        .find("call void @tz.env.drop.$lambda.")
        .expect("consuming calls drop the environment");
    assert!(call < branch && branch < drop, "{apply}");
    assert!(!ir.contains("@tz.env.clone.$lambda."), "{ir}");
    let call = function_body(&ir, "tz.builtin.Owned.call.");
    assert!(call.contains(", i1 true)"), "{call}");
    // Plain function values can also be owned.
    accepts(
        "def double :: i64 -> i64\nfn double value = value * 2\nexport def twice :: i64\nfn twice =\n    let owned = Owned.function double\n    Owned.call (ref owned) 21\n",
    );
}

/// A27: the result of `Owned.call` is lent to a `ref` parameter as a `let` binding's would be.
#[test]
fn owned_call_results_are_lent_to_reference_parameters() {
    let prefix = format!(
        "{RESOURCE}{MAKE}def peek :: Copy<'a> => ref 'a -> 'a = \\v -> deref v\n\
         def len :: ref string -> i64 = \\s -> s.length\n{OWNED}    \
         let show = Owned.function (\\amount -> str (amount * 2))\n"
    );
    for (direct, explicit) in [
        (
            "peek (Owned.call (ref add) 1)",
            "peek (ref (Owned.call (ref add) 1))",
        ),
        (
            "len (Owned.call (ref show) 1)",
            "len (ref (Owned.call (ref show) 1))",
        ),
    ] {
        let direct = accepts(&format!("{prefix}    {direct}\n"));
        let explicit = accepts(&format!("{prefix}    {explicit}\n"));
        assert_eq!(
            llvm::emit(&direct, llvm::Entry::Library).unwrap(),
            llvm::emit(&explicit, llvm::Entry::Library).unwrap()
        );
    }
}

#[test]
fn owned_functions_are_unique_opaque_values() {
    let prefix = format!("{RESOURCE}{MAKE}{OWNED}");
    rejects(
        &format!("{prefix}    let copy = add\n    Owned.call (ref add) 1\n"),
        "E1012",
        "use of moved or partially moved value 'add'",
    );
    rejects(
        &format!("{prefix}    let read = \\x -> Owned.call (ref add) x\n    read 1\n"),
        "E1005",
        "cannot capture Owned.Function<i64, i64> in a reusable function",
    );
    rejects(
        &format!("{prefix}    let run = add.run\n    run 1\n"),
        "E1022",
        "the representation of 'Owned.Function' is opaque",
    );
}

#[test]
fn owned_function_lambdas_only_borrow_their_captures() {
    let prefix =
        format!("{RESOURCE}{MAKE}export def owned :: i64\nfn owned =\n    let held = make 7\n");
    rejects(
        &format!(
            "{prefix}    let consume = Owned.function (\\amount -> {{ Owned.drop held; amount }})\n    Owned.call (ref consume) 1\n"
        ),
        "E1012",
        "cannot move 'held' out of an owned function; borrow it with 'ref' instead",
    );
    // A handle has no drop glue but is not Copy, so each call would close it again.
    let handle = "extern type Counter\nextern def counter_open :: i64 -> Counter\nextern def counter_value :: ref Counter -> i64\nextern def counter_close :: Counter -> unit\nexport def owned :: i64\nfn owned =\n    let counter = counter_open 1\n";
    rejects(
        &format!(
            "{handle}    let close = Owned.function (\\x -> {{ counter_close counter; x }})\n    Owned.call (ref close) 1\n"
        ),
        "E1012",
        "cannot move 'counter' out of an owned function; borrow it with 'ref' instead",
    );
    accepts(&format!(
        "{handle}    let read = Owned.function (\\x -> x + counter_value (ref counter))\n    Owned.call (ref read) 1\n"
    ));
    rejects(
        &format!("{prefix}    let add = Owned.function (\\x y -> x + y + held.id)\n    0\n"),
        "E1006",
        "Owned.function takes a lambda with one parameter; take a tuple or return another function",
    );
    rejects(
        &format!(
            "{prefix}    let borrowed = ref held\n    let add = Owned.function (\\x -> x + borrowed.id)\n    Owned.call (ref add) 1\n"
        ),
        "E1013",
        "an owned function captures only owned values; ref Main.Resource contains a reference",
    );
    // Only a lambda written as the direct argument follows the owned rules.
    rejects(
        &format!("{prefix}    let add = (\\x -> x + held.id) |> Owned.function\n    0\n"),
        "E1005",
        "cannot capture Main.Resource in a reusable function",
    );
    // A30: a function value given to `Owned.function` holds no borrow, so the owned function
    // cannot outlive what it reads (a lambda that captures a reference is the E1013 above).
    rejects(
        &format!(
            "{prefix}    let borrowed = ref held\n    let add = \\x -> x + borrowed.id\n    let owned = Owned.function add\n    Owned.call (ref owned) 1\n"
        ),
        "E1013",
        "an owned function captures only owned values; this function value holds a borrow",
    );
    accepts(&format!(
        "{prefix}    let id = held.id\n    let add = \\x -> x + id\n    let owned = Owned.function add\n    Owned.call (ref owned) 1\n"
    ));
    accepts(&format!(
        "{prefix}    let shape = Maybe.Some 3\n    let base = 10\n    let scale = \\x -> x * base\n    let inner = Owned.function (\\x -> scale x + held.id + String.len (ref held.name))\n    let outer = Owned.function (\\x -> match ref shape with | Maybe.Some size -> Owned.call (ref inner) x + size | Maybe.None -> 0)\n    Owned.call (ref outer) 1\n"
    ));
}

#[test]
fn owned_call_returning_function_requires_capture_on_bound_argument() {
    let curried = format!(
        "{RESOURCE}{MAKE}def wr :: own Resource -> (unit -> i64) -> i64\nfn wr held f = held.id + f ()\n\
         def step :: ref Owned.Function<'a, 'b> -> own 'a -> 'b\nfn step w value = Owned.call w value\n"
    );
    for call in [
        "let g = Owned.call (ref w) (make 7)\n    g (\\() -> 1) + g (\\() -> 2)",
        "let g = make 7 |> Owned.call (ref w)\n    g (\\() -> 1)",
        "Owned.call (ref w) (make 7) (\\() -> 1)",
        "let c = Owned.call (ref w)\n    let g = c (make 7)\n    g (\\() -> 1)",
        "let c: ref Owned.Function<Resource, (unit -> i64) -> i64> -> Resource -> (unit -> i64) -> i64 = Owned.call\n    let g = c (ref w) (make 7)\n    g (\\() -> 1)",
        "let g = step (ref w) (make 7)\n    g (\\() -> 1)",
    ] {
        rejects(
            &format!(
                "{curried}export def bad :: i64\nfn bad =\n    let w = Owned.function wr\n    {call}\n"
            ),
            "E1005",
            "cannot capture Main.Resource in a reusable function",
        );
    }
    rejects(
        "def hold_mutex :: own Mutex<i64> -> (unit -> i64) -> i64\nfn hold_mutex cell f = Mutex.with_lock (ref cell) (\\v -> deref v) + f ()\n\
         export def bad :: i64\nfn bad =\n    let w = Owned.function hold_mutex\n    let g = Owned.call (ref w) (Mutex.create 1)\n    g (\\() -> 2)\n",
        "E1005",
        "cannot capture Mutex<i64> in a function value",
    );
    // Second argument borrows still flow into a returned function, and 1-argument `Owned.call (ref w)`
    // still retains the borrow of `w`.
    rejects(
        "def borrow_first :: ref string -> unit -> i64\nfn borrow_first text _u = String.len text\n\
         def bad :: unit -> (unit -> i64)\nfn bad _u =\n    let w = Owned.function borrow_first\n    let text = String.repeat 4 (ref \"abcdefgh\")\n    Owned.call (ref w) (ref text)\nbad () ()\n",
        "E1013",
        "borrowed value does not live long enough",
    );
    rejects(
        "def hold_mut :: ref mut i64 -> unit -> i64\nfn hold_mut slot _u = deref slot\n\
         export def bad :: i64\nfn bad =\n    let mut n = 1\n    let w = Owned.function hold_mut\n    let g = Owned.call (ref w) (ref mut n)\n    g ()\n",
        "E1005",
        "cannot capture ref mut i64 in a reusable function",
    );
    // Capturable arguments (`Arc`, `string`, scalars) remain valid even when `w` is dropped before
    // the returned function runs.
    accepts(
        "def wr_arc :: own Arc<Atomic<i64>> -> (unit -> i64) -> i64\n\
         fn wr_arc shared f = Atomic.fetch_add (Arc.get (ref shared)) (f ())\n\
         export def ok :: i64\n\
         fn ok =\n    let shared = Arc.new (Atomic.create 10)\n    let w = Owned.function wr_arc\n    let g = Owned.call (ref w) (Arc.share (ref shared))\n    Owned.drop w\n    g (\\() -> 20) + g (\\() -> 12) + Atomic.load (Arc.get (ref shared))\n",
    );
}

#[test]
fn b11_early_return_ownership_borrows_and_drop_order() {
    let consume = "def consume :: own string -> unit = \\_s -> ()\n";
    // Moving on an early-return branch leaves the variable live on the fallthrough branch.
    accepts(&format!(
        "{consume}export def ok :: own bool -> i64\nfn ok c =\n    let s = String.repeat 2 (ref \"abcd\")\n    if c then {{ consume s; return 99 }}\n    s.length\n"
    ));

    // Returning a reference to a local or violating region / call_facts loan retention via early `return` is rejected!
    rejects(
        "export def bad :: i64\nfn bad =\n    let f = \\() -> { let local = 42; return ref local }\n    deref (f ())\n",
        "E1013",
        "cannot return a reference to a local value",
    );
    rejects(
        "def pick { r, s } :: ref { r } i64 -> ref { s } i64 -> bool -> ref { r } i64 = \\a b first ->\n    if !first then return b\n    a\nexport def bad :: i64\nfn bad = 0\n",
        "E1013",
        "returned borrow does not match the declared result region",
    );
    // `call_facts` tracks loans returned through early `return` in unannotated helper functions:
    rejects(
        "def choose :: ref string -> ref string -> bool -> ref string = \\a b take_a ->\n    if take_a then return a\n    b\n\
         export def bad :: i64\nfn bad =\n    let mut s1 = String.repeat 2 (ref \"abcd\")\n    let s2 = String.repeat 2 (ref \"wxyz\")\n    let r = choose (ref s1) (ref s2) true\n    s1 = \"replaced\"\n    String.len r\n",
        "E1014",
        "conflicts with a live borrow",
    );
    // A31 drop-order violation on early `return` when an earlier user-Drop local holds a borrow of a later local:
    rejects(
        "record Holder { r: ref string }\ninstance Drop<Holder> {\n    fn drop h = ignore (String.len h.r)\n}\n\
         export def bad :: i64\nfn bad =\n    let seed = String.repeat 2 (ref \"seed\")\n    let mut holder = Holder { r: ref seed }\n    if true then\n        let inner = String.repeat 2 (ref \"temp\")\n        holder = Holder { r: ref inner }\n        return 0\n    1\n",
        "E1013",
        "dropped",
    );
}

#[test]
fn gb91_c_d_e_abandoned_literals_discard_and_narrowing_drop_order() {
    let dir = std::env::temp_dir().join(format!("tz-gb91-cde-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#"
record Lock { id: i64 }
instance Drop<Lock> { fn drop lock = do! IO.puts $"drop {lock.id}" }
record Door { id: i64 }
instance Drop<Door> { fn drop door = do! IO.puts $"drop {door.id}" }
record Big { id: i64, pad: [i64; 3072] }
instance Drop<Big> { fn drop b = do! IO.puts $"drop {b.id}" }

def lock :: i64 -> Lock = \id -> Lock { id }
def big :: i64 -> Big = \id -> Big { id: id, pad: FixedArray.init (\_ -> 0i64) }
def count :: own [Lock] -> i64 = \locks -> locks.length

def c_bound :: bool -> i64 = \stop ->
    let locks = [lock 1, lock 2, ({ if stop then return 0; lock 3 })]
    count locks
def c_arg :: bool -> i64 = \stop ->
    count [lock 1, lock 2, ({ if stop then return 0; lock 3 })]
def c_rc :: bool -> i64 = \stop ->
    let _ = Rc.new [lock 1, lock 2, ({ if stop then return 0; lock 3 })]
    1
def c_list_some :: bool -> i64 = \stop ->
    let _ = Maybe.Some [|lock 1, lock 2, ({ if stop then return 0; lock 3 })|]
    1
def c_return_lit :: bool -> [Lock] = \stop ->
    [lock 1, lock 2, ({ if stop then return []; lock 3 })]
def c_assign :: bool -> i64 = \stop ->
    let mut x: [Lock] = []
    x = [lock 1, lock 2, ({ if stop then return 0; lock 3 })]
    x.length
def c_break :: bool -> i64 = \stop ->
    let mut i = 0
    while i < 1 do
        let _ = count [lock 1, lock 2, ({ if stop then break; lock 3 })]
        i = i + 1
    0
def c_try :: i64 -> i64 = \n ->
    let _ = try count [lock 1, lock 2, ({ let _ = @checked n + 1; lock 3 })] with | e -> e
    0
def c_big :: bool -> i64 = \stop ->
    let xs = [big 1, big 2, ({ if stop then return 0; big 3 })]
    xs.length

record DLock { id: i64 }
instance Drop<DLock> { fn drop lock = Debug.print $"drop {lock.id}" }

def d_discard :: unit -> i64 = \() -> {
    let _ = DLock { id: 1 };
    Debug.print "after let _";
    DLock { id: 2 };
    Debug.print "after ;";
    DLock { id: 3 } |> ignore;
    Debug.print "after ignore";
    Owned.drop (DLock { id: 4 });
    Debug.print "after Owned.drop";
    0
}

def e_make :: i64 -> ((Lock | Door | i64) * Lock) = \n -> (Lock { id: n }, Lock { id: n + 1 })
def e_plain :: i64 -> i64 = \n -> match e_make n with | (:? Lock as _x, y) -> y.id | _ -> 0
def e_narrowed :: i64 -> i64 = \n -> match e_make n with | (:? (Lock | Door) as _x, y) -> y.id | _ -> 0

def main :: Array<string> -> i32 = \args ->
    let stop = args.length >= 0
    let before = Alloc.snapshot ()
    do! IO.puts "c_bound"; let _ = c_bound stop
    do! IO.puts "c_arg"; let _ = c_arg stop
    do! IO.puts "c_rc"; let _ = c_rc stop
    do! IO.puts "c_list_some"; let _ = c_list_some stop
    do! IO.puts "c_return_lit"; let _ = c_return_lit stop
    do! IO.puts "c_assign"; let _ = c_assign stop
    do! IO.puts "c_break"; let _ = c_break stop
    do! IO.puts "c_try"; let _ = c_try 9223372036854775807i64
    do! IO.puts "c_big"; let _ = c_big stop
    do! IO.puts "d_discard"; let _ = d_discard ()
    do! IO.puts "e_plain"; let _ = e_plain 1
    do! IO.puts "e_narrowed"; let _ = e_narrowed 11
    let delta = Alloc.since before
    assert (delta.allocs == delta.frees)
    0
"#;
    std::fs::write(dir.join("Main.tz"), src).unwrap();
    let expected = [
        "c_bound",
        "drop 2",
        "drop 1",
        "c_arg",
        "drop 2",
        "drop 1",
        "c_rc",
        "drop 2",
        "drop 1",
        "c_list_some",
        "drop 2",
        "drop 1",
        "c_return_lit",
        "drop 2",
        "drop 1",
        "c_assign",
        "drop 2",
        "drop 1",
        "c_break",
        "drop 2",
        "drop 1",
        "c_try",
        "drop 2",
        "drop 1",
        "c_big",
        "drop 2",
        "drop 1",
        "d_discard",
        "e_plain",
        "drop 2",
        "drop 1",
        "e_narrowed",
        "drop 11",
        "drop 12",
    ]
    .join("\n")
        + "\n";
    let expected_err = [
        "after let _",
        "after ;",
        "drop 3",
        "after ignore",
        "drop 4",
        "after Owned.drop",
        "drop 2",
        "drop 1",
    ]
    .join("\n")
        + "\n";
    let bin = env!("CARGO_BIN_EXE_tsuzuri");
    for args in [
        &["run", "--allocator", "counting"][..],
        &["run", "-O0", "--allocator", "counting"],
        &["run", "-O0", "--backend", "llvm", "--allocator", "counting"],
        &["run", "-O3", "--allocator", "counting"],
    ] {
        let out = std::process::Command::new(bin)
            .args(args)
            .arg(&dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            expected_err,
            "{args:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
