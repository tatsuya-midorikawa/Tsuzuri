//! The Objective-C lowering (M01, M02, M05, M10, M23): class and selector references, the
//! module flags of an Objective-C image, retain and release, the autorelease pools, the
//! exception boundaries, the writeback of object out-parameters, weak references, and the
//! functions of the built-in module `ObjC`.
//!
//! The shapes follow what clang emits for `-fobjc-arc` on an arm64 Apple target (classrefs,
//! selrefs, `@llvm.compiler.used`, the six module flags). Retain and release are plain calls of
//! `objc_retain` and `objc_release`; no ObjCARC pass runs. A program that uses no Objective-C
//! type emits nothing from here.

use super::*;

/// The libobjc functions that the compiler calls, with their `declare` lines. The IR declares
/// each one once, and only when the program's own `extern` does not declare the symbol already.
const RUNTIME: [(&str, &str); 28] = [
    ("objc_retain", "declare ptr @objc_retain(ptr)"),
    ("objc_release", "declare void @objc_release(ptr)"),
    (
        "objc_retainAutoreleasedReturnValue",
        "declare ptr @objc_retainAutoreleasedReturnValue(ptr)",
    ),
    (
        "objc_autoreleaseReturnValue",
        "declare ptr @objc_autoreleaseReturnValue(ptr)",
    ),
    (
        "objc_opt_isKindOfClass",
        "declare i1 @objc_opt_isKindOfClass(ptr, ptr)",
    ),
    // M10: the ABI of clang's `@autoreleasepool`. No SDK header declares the two.
    (
        "objc_autoreleasePoolPush",
        "declare ptr @objc_autoreleasePoolPush()",
    ),
    (
        "objc_autoreleasePoolPop",
        "declare void @objc_autoreleasePoolPop(ptr)",
    ),
    // M05: the landing pad of a boundary, as clang's `@catch (id e)`. No SDK header declares
    // the personality.
    (
        "__objc_personality_v0",
        "declare i32 @__objc_personality_v0(...)",
    ),
    ("objc_begin_catch", "declare ptr @objc_begin_catch(ptr)"),
    ("objc_end_catch", "declare void @objc_end_catch()"),
    // M05: what `ObjC.exc_name` and `ObjC.exc_reason` ask of the caught object.
    ("objc_lookUpClass", "declare ptr @objc_lookUpClass(ptr)"),
    ("object_getClass", "declare ptr @object_getClass(ptr)"),
    (
        "class_respondsToSelector",
        "declare zeroext i1 @class_respondsToSelector(ptr, ptr)",
    ),
    // M23: the writeback of an object out-parameter, clang's `-O0` ARC function.
    (
        "objc_storeStrong",
        "declare void @objc_storeStrong(ptr, ptr)",
    ),
    // M23: the weak references, as clang's `__weak` calls them. No SDK header declares them.
    ("objc_initWeak", "declare ptr @objc_initWeak(ptr, ptr)"),
    (
        "objc_loadWeakRetained",
        "declare ptr @objc_loadWeakRetained(ptr)",
    ),
    ("objc_copyWeak", "declare void @objc_copyWeak(ptr, ptr)"),
    ("objc_destroyWeak", "declare void @objc_destroyWeak(ptr)"),
    // M03: load-time class registration in `@tz.objc.register_classes`.
    (
        "objc_allocateClassPair",
        "declare ptr @objc_allocateClassPair(ptr, ptr, i64)",
    ),
    (
        "objc_registerClassPair",
        "declare void @objc_registerClassPair(ptr)",
    ),
    (
        "class_addIvar",
        "declare zeroext i1 @class_addIvar(ptr, ptr, i64, i8, ptr)",
    ),
    (
        "class_addMethod",
        "declare zeroext i1 @class_addMethod(ptr, ptr, ptr, ptr)",
    ),
    (
        "class_addProtocol",
        "declare zeroext i1 @class_addProtocol(ptr, ptr)",
    ),
    ("objc_getProtocol", "declare ptr @objc_getProtocol(ptr)"),
    (
        "class_getInstanceVariable",
        "declare ptr @class_getInstanceVariable(ptr, ptr)",
    ),
    ("ivar_getOffset", "declare i64 @ivar_getOffset(ptr)"),
    ("sel_registerName", "declare ptr @sel_registerName(ptr)"),
    // M04 Phase 2: retaining/copying a +0 Block returned from an extern function or member.
    ("objc_retainBlock", "declare ptr @objc_retainBlock(ptr)"),
];

/// M05: the type information that a landing pad names to catch every Objective-C object, as
/// clang's `@catch (id e)` (`struct _objc_typeinfo`).
const EHTYPE_ID: &str = "@OBJC_EHTYPE_id = external global { ptr, ptr, ptr }";
/// M05: the runtime name of the class that `ObjC.exc_name` and `ObjC.exc_reason`
/// look up.
const EXCEPTION_CLASS_NAME: &str = "@tz.objc.exception.class = private unnamed_addr constant [12 x i8] c\"NSException\\00\", align 1";

/// The pool of a console `@main` (M10): the push before the call of the entry, and the pop.
pub(super) const MAIN_POOL_PUSH: &str = "  %tz.pool = call ptr @objc_autoreleasePoolPush()\n";
pub(super) const MAIN_POOL_POP: &str = "  call void @objc_autoreleasePoolPop(ptr %tz.pool)\n";

/// The operand of the `clang.arc.attachedcall` bundle. It is only named, never called (M01 D6).
const ATTACHED_CALL_DECLARE: &str = "declare ptr @llvm.objc.retainAutoreleasedReturnValue(ptr)";
/// The bundle that makes the backend retain a +0 result right after the call (M01 D6).
pub(super) const ATTACHED_CALL: &str =
    " [ \"clang.arc.attachedcall\"(ptr @llvm.objc.retainAutoreleasedReturnValue) ]";

/// What the emitted functions use of Objective-C (M01).
#[derive(Default)]
pub(super) struct ObjcGlobals {
    /// Some emitted code holds, retains or releases an Objective-C object, or reads a class or
    /// selector reference: the module carries the Objective-C flags and links libobjc.
    pub(super) used: bool,
    /// The runtime names of the classes whose reference the code reads.
    classrefs: BTreeSet<String>,
    /// The selectors that the code reads, numbered in the order of their first use.
    selectors: BTreeMap<String, usize>,
    /// The libobjc functions that the code calls.
    runtime: BTreeSet<&'static str>,
    /// Some call carries the `clang.arc.attachedcall` bundle.
    attached_call: bool,
    /// The classes declared `@weak` whose reference the code reads, by runtime name (M17).
    weak_classes: BTreeSet<String>,
    /// Some emitted code sends a message (M02).
    msg_send: bool,
    /// Some emitted code sends a message to `Super` (M03).
    msg_send_super: bool,
    /// The constant NSStrings of `ObjC.literal`, numbered in the order of their first use, by
    /// their UTF-16 code units (M02).
    cfstrings: BTreeMap<Vec<u16>, usize>,
    /// The helpers of the exception boundaries (M05): the number of each shape of call, by the
    /// text of its definition before and after the name, numbered in the order of first use.
    boundaries: BTreeMap<(String, String), usize>,
    /// Some code reads the name or the reason of a caught exception (M05).
    exception_text: bool,
    /// M04: Block `@encode` signatures in order of first use (`signature -> descriptor index`).
    pub(super) block_signatures: BTreeMap<String, usize>,
    /// M04: whether `_NSConcreteStackBlock` is referenced (`ObjC.block`).
    pub(super) block_stack_isa: bool,
    /// M04: whether `_Block_copy` is referenced (`ObjC.block` or `ObjC.dup_block`).
    pub(super) block_copy: bool,
    /// M04: whether `_Block_release` is referenced (`Drop` of `ObjC.Block<F>`).
    pub(super) block_release: bool,
}

impl ObjcGlobals {
    fn runtime(&mut self, symbol: &'static str) {
        debug_assert!(RUNTIME.iter().any(|(name, _)| *name == symbol));
        self.used = true;
        self.runtime.insert(symbol);
    }

    /// Whether the program is an Objective-C image so far.
    pub(super) fn used(&self) -> bool {
        self.used
    }

    /// Whether the emitted code modified any Objective-C or Block state (GD27).
    /// Parallel emission retries functions where this is true on the shared `Globals` so Block
    /// descriptors and runtime declarations stay ordered identically to single-threaded emission.
    pub(super) fn touched(&self) -> bool {
        let ObjcGlobals {
            used,
            classrefs,
            selectors,
            runtime,
            attached_call,
            weak_classes,
            msg_send,
            msg_send_super,
            cfstrings,
            boundaries,
            exception_text,
            block_signatures,
            block_stack_isa,
            block_copy,
            block_release,
        } = self;
        *used
            || !classrefs.is_empty()
            || !selectors.is_empty()
            || !runtime.is_empty()
            || *attached_call
            || !weak_classes.is_empty()
            || *msg_send
            || *msg_send_super
            || !cfstrings.is_empty()
            || !boundaries.is_empty()
            || *exception_text
            || !block_signatures.is_empty()
            || *block_stack_isa
            || *block_copy
            || *block_release
    }

    /// Marks a push and a pop of an autorelease pool (M10). A program that only has a pool is
    /// an Objective-C image too: it links libobjc, and its `@main` has its pool.
    pub(super) fn pool(&mut self) {
        self.runtime("objc_autoreleasePoolPush");
        self.runtime("objc_autoreleasePoolPop");
    }

    /// Marks a call that carries the attached-call bundle.
    pub(super) fn attached_call(&mut self) {
        self.used = true;
        self.attached_call = true;
    }

    /// Marks a call of `objc_msgSend` (M02).
    pub(super) fn msg_send(&mut self) {
        self.used = true;
        self.msg_send = true;
    }

    /// Marks a call of `objc_msgSendSuper2` (M03).
    pub(super) fn msg_send_super(&mut self) {
        self.used = true;
        self.msg_send_super = true;
    }

    /// Marks a call of a `RUNTIME` libobjc symbol.
    pub(super) fn use_runtime(&mut self, symbol: &'static str) {
        self.runtime(symbol);
    }
}

/// The one declaration of `objc_msgSend`, as clang writes it (M02 D11).
const MSG_SEND_DECLARE: &str = "declare ptr @objc_msgSend(ptr, ptr, ...)";
/// The one declaration of `objc_msgSendSuper2`, as clang writes it (M03 spec 7).
const MSG_SEND_SUPER_DECLARE: &str = "declare ptr @objc_msgSendSuper2(ptr, ptr, ...)";

/// M05: the type that a parameter of a boundary's helper takes for the C argument type `ty` of
/// the call: `ty` without its parameter attributes (`i1 zeroext`, `ptr sret([24 x i8])`), which
/// only the call itself carries.
fn bare_parameter(ty: &str) -> &str {
    [
        " zeroext", " signext", " sret(", " byval(", " align ", " noundef", " inreg",
    ]
    .iter()
    .filter_map(|attribute| ty.find(attribute))
    .min()
    .map_or(ty, |end| &ty[..end])
}

/// M05: the type that a boundary's helper returns for the C result type `ty` of the call: `ty`
/// without its return attributes (`zeroext i1`).
fn bare_result(ty: &str) -> &str {
    ty.strip_prefix("zeroext ")
        .or_else(|| ty.strip_prefix("signext "))
        .unwrap_or(ty)
}

/// M05: how a boundary's helper calls the host: the callee, its C result type, the C type of
/// each argument, the attached-call bundle of a +0 object result, whether a plain retain follows
/// a result that the canonical C type lowers to `i64` (W14), and whether the call is a blocking
/// call of the scheduler (TZ08).
pub(super) struct BoundaryCall<'a> {
    pub(super) callee: &'a str,
    pub(super) output: &'a str,
    pub(super) types: &'a [String],
    pub(super) bundle: &'a str,
    pub(super) retain_plain: bool,
    pub(super) retain_block: bool,
    pub(super) blocking: bool,
    /// The caller brackets the helper's call as one blocking call with what follows it on the
    /// returned path (M23: the writeback of an object out-parameter): the bracket opens before
    /// the call, and the caught path closes it.
    pub(super) caller_bracket: bool,
}

/// M05: where a boundary's call stands once the helper returned: the result of a call that
/// returned (`None` for a void one), in the block where the caller goes on; the `Error` value
/// and the block that it comes from; and the block where both paths join.
pub(super) struct BoundaryPaths {
    pub(super) value: Option<String>,
    error: String,
    error_block: String,
    join: String,
}

/// M02 spec 5: the extension attribute of `ty` where a message passes or returns it in its own
/// width: `zeroext` for `bool` and the unsigned 8- and 16-bit integers, `signext` for the signed
/// ones. `None` for every other type, which a message passes as an `extern def` does.
pub(super) fn small_scalar_extension(ty: &Type) -> Option<&'static str> {
    match ty {
        Type::Bool | Type::Integer(8 | 16, false) => Some("zeroext"),
        Type::Integer(8 | 16, true) => Some("signext"),
        _ => None,
    }
}

/// The symbol of the class object that the Objective-C runtime knows as `runtime_name`.
pub(crate) fn class_symbol(runtime_name: &str) -> String {
    format!("OBJC_CLASS_$_{runtime_name}")
}

impl FunctionEmitter<'_, '_> {
    /// M05: calls the host through the helper of an exception boundary and branches on what came
    /// back. The helper is the only function of the program with a personality: it invokes the
    /// host, catches an Objective-C object (`@catch (id e)`), and keeps it with one retain
    /// between `objc_begin_catch` and `objc_end_catch`. It is `noinline`, so no Tsuzuri function
    /// gets an unwind table from it: an exception that a call without a boundary lets through
    /// still stops at the first Tsuzuri frame instead of unwinding it (D-10), whatever LLVM
    /// inlines or turns into a tail call. `arguments` are the call's arguments, each the matching
    /// entry of `call.types` followed by its value. The path of a caught exception builds
    /// `Error` of `full_result` and goes to the join; the returned path goes on in a new block.
    pub(super) fn objc_boundary_call(
        &mut self,
        call: &BoundaryCall<'_>,
        arguments: &[String],
        full_result: &Type,
    ) -> BoundaryPaths {
        let void = call.output == "void";
        let returned = if call.retain_plain || call.retain_block {
            "ptr"
        } else {
            bare_result(call.output)
        };
        let result = if void {
            "{ i1, ptr }".to_owned()
        } else {
            format!("{{ i1, ptr, {returned} }}")
        };
        let parameters: Vec<String> = call
            .types
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("{} %a{index}", bare_parameter(ty)))
            .collect();
        let passed: Vec<String> = call
            .types
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("{ty} %a{index}"))
            .collect();
        let mut body = String::from("entry:\n");
        if call.blocking {
            body.push_str("  call void @tsuzuri_tz_blocking_enter()\n");
        }
        let _ = writeln!(
            body,
            "  {}invoke {} @{}({}){} to label %ok unwind label %catch",
            if void { "" } else { "%r = " },
            call.output,
            call.callee,
            passed.join(", "),
            call.bundle
        );
        // The landing pad comes first in the text, so that the pass that brackets extern calls
        // (`with_blocking_externs`) finds its calls inside the bracket of the invoke.
        body.push_str("catch:\n  %lp = landingpad { ptr, i32 } catch ptr @OBJC_EHTYPE_id\n  %raw = extractvalue { ptr, i32 } %lp, 0\n  %object = call ptr @objc_begin_catch(ptr %raw)\n  %kept = call ptr @objc_retain(ptr %object)\n  call void @objc_end_catch()\n");
        if call.blocking {
            body.push_str("  call void @tsuzuri_tz_blocking_exit()\n");
        }
        let _ = writeln!(
            body,
            "  %flag = insertvalue {result} zeroinitializer, i1 true, 0\n  %caught = insertvalue {result} %flag, ptr %kept, 1\n  ret {result} %caught\nok:"
        );
        let value = if call.retain_plain {
            // M10 D11: the plain retain of a +0 result is inside the blocking call.
            body.push_str("  %pointer = inttoptr i64 %r to ptr\n  %retained = call ptr @objc_retainAutoreleasedReturnValue(ptr %pointer)\n");
            "%retained"
        } else if call.retain_block {
            // M04: a +0 Block result is retained inside the helper's blocking interval (or before
            // the caller's out-parameter writeback when `caller_bracket` is set).
            if bare_result(call.output) == "i64" {
                body.push_str("  %pointer = inttoptr i64 %r to ptr\n  %retained = call ptr @objc_retainBlock(ptr %pointer)\n");
            } else {
                body.push_str("  %retained = call ptr @objc_retainBlock(ptr %r)\n");
            }
            "%retained"
        } else {
            "%r"
        };
        if call.blocking {
            body.push_str("  call void @tsuzuri_tz_blocking_exit()\n");
        }
        if void {
            let _ = writeln!(body, "  ret {result} zeroinitializer");
        } else {
            let _ = writeln!(
                body,
                "  %value = insertvalue {result} zeroinitializer, {returned} {value}, 2\n  ret {result} %value"
            );
        }
        let shape = (
            result.clone(),
            format!(
                "({}) noinline nounwind personality ptr @__objc_personality_v0 {{\n{body}}}",
                parameters.join(", ")
            ),
        );
        let objc = &mut self.globals.objc;
        for symbol in [
            "__objc_personality_v0",
            "objc_begin_catch",
            "objc_end_catch",
            "objc_retain",
        ] {
            objc.runtime(symbol);
        }
        if call.retain_plain {
            objc.runtime("objc_retainAutoreleasedReturnValue");
        }
        if call.retain_block {
            objc.runtime("objc_retainBlock");
        }
        let next = objc.boundaries.len();
        let number = *objc.boundaries.entry(shape).or_insert(next);
        if call.blocking || call.caller_bracket {
            self.intrinsics
                .insert("declare void @tsuzuri_tz_blocking_enter()".into());
            self.intrinsics
                .insert("declare void @tsuzuri_tz_blocking_exit()".into());
        }
        if call.caller_bracket {
            self.instruction("call void @tsuzuri_tz_blocking_enter()");
        }
        let values: Vec<String> = call
            .types
            .iter()
            .zip(arguments)
            .map(|(ty, argument)| {
                let value = argument
                    .strip_prefix(ty.as_str())
                    .and_then(|rest| rest.strip_prefix(' '))
                    .expect("an argument is its type and its value");
                format!("{} {value}", bare_parameter(ty))
            })
            .collect();
        let pair = self.value(format!(
            "call {result} @tz.objc.boundary.{number}({})",
            values.join(", ")
        ));
        let caught = self.value(format!("extractvalue {result} {pair}, 0"));
        let ok_block = self.label();
        let catch_block = self.label();
        let join = self.label();
        self.branch(&caught, &catch_block, &ok_block);
        self.begin(&catch_block);
        let exception = self.value(format!("extractvalue {result} {pair}, 1"));
        if call.caller_bracket {
            // The caught object is retained already; nothing is written back.
            self.instruction("call void @tsuzuri_tz_blocking_exit()");
        }
        let error = self.result_case(full_result, "Error", Some(exception));
        let error_block = self.block.clone();
        self.jump(&join);
        self.begin(&ok_block);
        let value = (!void).then(|| self.value(format!("extractvalue {result} {pair}, 2")));
        BoundaryPaths {
            value,
            error,
            error_block,
            join,
        }
    }

    /// M05: ends the returned path of a boundary with `Ok output` and joins the caught one.
    /// Returns the `Result` in the join block, where the caller frees what the call borrowed.
    pub(super) fn objc_boundary_join(
        &mut self,
        paths: BoundaryPaths,
        full_result: &Type,
        output: String,
    ) -> String {
        let ok = self.result_case(full_result, "Ok", Some(output));
        let ok_block = self.block.clone();
        self.jump(&paths.join);
        self.begin(&paths.join);
        let llvm = self.ty(full_result);
        self.value(format!(
            "phi {llvm} [ {}, %{} ], [ {ok}, %{ok_block} ]",
            paths.error, paths.error_block
        ))
    }

    /// The value of case `name` of the standard `Result` type `ty` with `payload`.
    fn result_case(&mut self, ty: &Type, name: &str, payload: Option<String>) -> String {
        let Type::Union(id, arguments) = ty else {
            unreachable!("a boundary returns Result")
        };
        let case = self.module.unions[*id]
            .cases
            .iter()
            .position(|(case, _)| case == name)
            .expect("Result has Ok and Error");
        let payload_type = if name == "Ok" {
            &arguments[0]
        } else {
            &arguments[1]
        };
        let llvm = self.ty(payload_type);
        self.construct_value(ty, case, payload.map(|value| (value, llvm)))
    }

    /// M05: the body of `ObjC.exc_name` (`reason` false) and `ObjC.exc_reason`: the
    /// `-name` or `-reason` of an NSException, else for the reason the `-description` of an
    /// object that answers it, copied unit for unit into a new string; an empty string when there
    /// is no such text (nil included). Whether the object is an NSException is asked of the
    /// runtime (`objc_lookUpClass`), so no program needs CoreFoundation linked for it. The text
    /// is retained over the copy and released after it, as ARC would.
    pub(super) fn objc_exception_text(&mut self, reason: bool) -> String {
        self.globals.objc.exception_text = true;
        self.globals.objc.msg_send();
        let object = self.value("load ptr, ptr %arg0");
        self.globals.objc.runtime("objc_lookUpClass");
        let class = self.value("call ptr @objc_lookUpClass(ptr @tz.objc.exception.class)");
        let loaded = self.value(format!("icmp ne ptr {class}, null"));
        let kind_block = self.label();
        let other_block = self.label();
        let text_block = self.label();
        self.branch(&loaded, &kind_block, &other_block);
        self.begin(&kind_block);
        self.globals.objc.runtime("objc_opt_isKindOfClass");
        let exception = self.value(format!(
            "call i1 @objc_opt_isKindOfClass(ptr {object}, ptr {class})"
        ));
        let named_block = self.label();
        self.branch(&exception, &named_block, &other_block);
        self.begin(&named_block);
        let named = self.objc_text_send(&object, if reason { "reason" } else { "name" });
        let from_named = self.block.clone();
        self.jump(&text_block);
        self.begin(&other_block);
        let mut incoming = vec![format!("[ {named}, %{from_named} ]")];
        if reason {
            self.globals.objc.runtime("object_getClass");
            self.globals.objc.runtime("class_respondsToSelector");
            let object_class = self.value(format!("call ptr @object_getClass(ptr {object})"));
            let selector = self.objc_selref("description");
            let answers = self.value(format!(
                "call zeroext i1 @class_respondsToSelector(ptr {object_class}, ptr {selector})"
            ));
            let describe_block = self.label();
            let from_other = self.block.clone();
            self.branch(&answers, &describe_block, &text_block);
            incoming.push(format!("[ null, %{from_other} ]"));
            self.begin(&describe_block);
            let described = self.objc_text_send(&object, "description");
            incoming.push(format!("[ {described}, %{} ]", self.block));
            self.jump(&text_block);
        } else {
            incoming.push(format!("[ null, %{} ]", self.block));
            self.jump(&text_block);
        }
        self.begin(&text_block);
        let text = self.value(format!("phi ptr {}", incoming.join(", ")));
        let present = self.value(format!("icmp ne ptr {text}, null"));
        let length_block = self.label();
        let copy_block = self.label();
        let from_text = self.block.clone();
        self.branch(&present, &length_block, &copy_block);
        self.begin(&length_block);
        let selector = self.objc_selref("length");
        let counted = self.objc_bracketed(format!(
            "call i64 @objc_msgSend(ptr {text}, ptr {selector})"
        ));
        let from_length = self.block.clone();
        self.jump(&copy_block);
        self.begin(&copy_block);
        let length = self.value(format!(
            "phi i64 [ 0, %{from_text} ], [ {counted}, %{from_length} ]"
        ));
        let valid = self.value(format!("icmp ule i64 {length}, 9007199254740991"));
        self.guard(&valid, TrapKind::AllocationSize);
        let (_, data) = self.allocate_array(&Type::Integer(16, false), &length);
        let units = self.value(format!("icmp ne i64 {length}, 0"));
        let units_block = self.label();
        let done_block = self.label();
        self.branch(&units, &units_block, &done_block);
        self.begin(&units_block);
        // `-getCharacters:range:` takes the NSRange by value, as clang passes it: `[2 x i64]`.
        let range = self.value(format!(
            "insertvalue [2 x i64] zeroinitializer, i64 {length}, 1"
        ));
        let selector = self.objc_selref("getCharacters:range:");
        self.objc_bracketed(format!(
            "call void @objc_msgSend(ptr {text}, ptr {selector}, ptr {data}, [2 x i64] {range})"
        ));
        self.jump(&done_block);
        self.begin(&done_block);
        self.objc_release(&text);
        if self.globals.strings == StringForm::Compact {
            // Units that are all at most 0xFF become a Latin-1 string.
            return self.value(format!(
                "call %tz.string @tz.string.from_units(ptr {data}, i64 {length})"
            ));
        }
        let string = self.value(format!(
            "insertvalue %tz.string zeroinitializer, ptr {data}, 0"
        ));
        self.value(format!("insertvalue %tz.string {string}, i64 {length}, 1"))
    }

    /// M05: sends `selector`, which returns an NSString at +0 or nil, and retains the result with
    /// the attached-call bundle (M01 D6).
    fn objc_text_send(&mut self, object: &str, selector: &str) -> String {
        let selector = self.objc_selref(selector);
        self.globals.objc.attached_call();
        self.objc_bracketed(format!(
            "call ptr @objc_msgSend(ptr {object}, ptr {selector}){ATTACHED_CALL}"
        ))
    }

    /// M05: `call` (a message send), as a blocking call of the scheduler where the program's
    /// extern calls are (TZ08): the readers of an exception send as a member send does, and an
    /// object result is retained inside the bracket (M10 D11). Returns the call's value; a void
    /// call returns an empty string.
    fn objc_bracketed(&mut self, call: String) -> String {
        let blocking = self.globals.blocking_externs;
        if blocking {
            self.intrinsics
                .insert("declare void @tsuzuri_tz_blocking_enter()".into());
            self.intrinsics
                .insert("declare void @tsuzuri_tz_blocking_exit()".into());
            self.instruction("call void @tsuzuri_tz_blocking_enter()");
        }
        let value = if call.starts_with("call void ") {
            self.instruction(call);
            String::new()
        } else {
            self.value(call)
        };
        if blocking {
            self.instruction("call void @tsuzuri_tz_blocking_exit()");
        }
        value
    }

    /// Reads the reference of the class `runtime_name`: its class object. A class declared
    /// `@weak` that this system does not have reports its symbol and traps (M17).
    pub(super) fn objc_classref(&mut self, runtime_name: &str) -> String {
        self.globals.objc.used = true;
        if self.module.objc.is_exported_runtime_name(runtime_name) {
            return self.value(format!(
                "load ptr, ptr @tz.objc.class.{runtime_name}, align 8"
            ));
        }
        self.globals.objc.classrefs.insert(runtime_name.to_owned());
        let class = self.value(format!(
            "load ptr, ptr @tz.objc.classref.{runtime_name}, align 8"
        ));
        let weak = self
            .module
            .objc
            .classes
            .values()
            .any(|info| info.weak && info.runtime_name == runtime_name);
        if weak {
            self.globals
                .objc
                .weak_classes
                .insert(runtime_name.to_owned());
            let symbol = class_symbol(runtime_name);
            let present = self.value(format!("icmp ne ptr {class}, null"));
            let ok_block = self.label();
            let miss_block = self.label();
            self.branch(&present, &ok_block, &miss_block);
            self.begin(&miss_block);
            self.instruction(format!(
                "call void @tz.weak.missing(ptr @tz.weak.name.{symbol}, i64 {})",
                symbol.len()
            ));
            self.globals.weak_checked_symbols.insert(symbol);
            self.emit_trap(TrapKind::Assert);
            self.instruction("unreachable");
            self.begin(&ok_block);
        }
        class
    }

    /// Reads the reference of `selector`: the `SEL` that the runtime registered for it.
    pub(super) fn objc_selref(&mut self, selector: &str) -> String {
        self.globals.objc.used = true;
        let next = self.globals.objc.selectors.len();
        let number = *self
            .globals
            .objc
            .selectors
            .entry(selector.to_owned())
            .or_insert(next);
        self.value(format!(
            "load ptr, ptr @tz.objc.selref.{number}, align 8, !invariant.load !{{}}"
        ))
    }

    /// `objc_retain(object)`: one more strong reference; the result is the same object.
    pub(super) fn objc_retain(&mut self, object: &str) -> String {
        self.globals.objc.runtime("objc_retain");
        self.value(format!("call ptr @objc_retain(ptr {object})"))
    }

    /// `objc_release(object)`: gives up one strong reference. A null pointer, which a moved-out
    /// slot holds, is released as nothing.
    pub(super) fn objc_release(&mut self, object: &str) {
        self.globals.objc.runtime("objc_release");
        self.instruction(format!("call void @objc_release(ptr {object})"));
    }

    /// `objc_storeStrong(place, object)` (M23): the place retains `object` and releases what it
    /// held; nothing happens when both are the same object.
    pub(super) fn objc_store_strong(&mut self, place: &str, object: &str) {
        self.globals.objc.runtime("objc_storeStrong");
        self.instruction(format!(
            "call void @objc_storeStrong(ptr {place}, ptr {object})"
        ));
    }

    /// The location of the weak reference that `weak` (a borrow of an `ObjC.Weak<C>` of type
    /// `ty`) owns: the address of its box (M23).
    fn objc_weak_location(&mut self, ty: &Type, weak: &str) -> String {
        let Type::Reference(record, _) = ty else {
            unreachable!("the argument of a weak reference function is a borrow")
        };
        let llvm = self.ty(record);
        let value = self.value(format!("load {llvm}, ptr {weak}"));
        let word = self.value(format!("extractvalue {llvm} {value}, 0"));
        self.value(format!("inttoptr i64 {word} to ptr"))
    }

    /// An `ObjC.Weak<C>` of type `ty` that owns the box at `location` (M23), live for its `Drop`.
    fn objc_weak_value(&mut self, ty: &Type, location: &str) -> String {
        let llvm = self.ty(ty);
        let word = self.value(format!("ptrtoint ptr {location} to i64"));
        let value = self.value(format!("insertvalue {llvm} zeroinitializer, i64 {word}, 0"));
        self.mark_live(ty, value)
    }

    /// An `ObjC.Block<F>` of type `ty` that owns the heap Block at `pointer` (M04), live for its `Drop`.
    pub(super) fn objc_block_value(&mut self, ty: &Type, pointer: &str) -> String {
        let llvm = self.ty(ty);
        let word = self.value(format!("ptrtoint ptr {pointer} to i64"));
        let value = self.value(format!("insertvalue {llvm} zeroinitializer, i64 {word}, 0"));
        self.mark_live(ty, value)
    }

    /// The drop of an `ObjC.Block` whose heap Block address is `word` (M04): releases one reference
    /// via `_Block_release`. Moved-out storage holds zero and skips the call.
    pub(super) fn objc_release_block(&mut self, word: &str) {
        let present = self.value(format!("icmp ne i64 {word}, 0"));
        let release_block = self.label();
        let done_block = self.label();
        self.branch(&present, &release_block, &done_block);
        self.begin(&release_block);
        let ptr = self.value(format!("inttoptr i64 {word} to ptr"));
        self.globals.objc.block_release = true;
        self.instruction(format!("call void @_Block_release(ptr {ptr})"));
        self.jump(&done_block);
        self.begin(&done_block);
    }

    /// The drop of an `ObjC.Weak` whose box is at the address `word` (M23): libobjc forgets the
    /// location, and the box is freed. Moved-out storage is zero and has no box. A location that
    /// holds nil (the object is gone) is forgotten as any other.
    pub(super) fn objc_destroy_weak(&mut self, word: &str) {
        let present = self.value(format!("icmp ne i64 {word}, 0"));
        let destroy_block = self.label();
        let done_block = self.label();
        self.branch(&present, &destroy_block, &done_block);
        self.begin(&destroy_block);
        let location = self.value(format!("inttoptr i64 {word} to ptr"));
        self.globals.objc.runtime("objc_destroyWeak");
        self.instruction(format!("call void @objc_destroyWeak(ptr {location})"));
        self.instruction(format!("call void @tz.free(ptr {location})"));
        self.jump(&done_block);
        self.begin(&done_block);
    }

    /// Retains a +0 result that came without the attached-call bundle: the result of a call
    /// whose canonical C type is `i64` (W14), after its `inttoptr`. The object stays in the
    /// autorelease pool, as with any plain retain.
    pub(super) fn objc_retain_autoreleased(&mut self, object: &str) -> String {
        self.globals
            .objc
            .runtime("objc_retainAutoreleasedReturnValue");
        self.value(format!(
            "call ptr @objc_retainAutoreleasedReturnValue(ptr {object})"
        ))
    }

    /// The body of `ObjC.pool f` (M10): a pool around `f ()`. A pool is a LIFO
    /// of one thread, and a tzroutine that waits may go on on another thread, so where code can
    /// run on a tzroutine of the scheduler the thread is kept from before the push to after the
    /// pop (the pop on another thread aborts in libobjc). The closure is dropped before the pop:
    /// what the `dealloc` of a captured object autoreleases goes into this pool.
    pub(super) fn objc_with_autorelease_pool(&mut self, ty: &Type) -> String {
        let Type::Function(parameters, _) = ty else {
            unreachable!("builtin has function type")
        };
        self.emit_objc_with_autorelease_pool(|emitter| {
            let (value, _) =
                emitter.apply_value("%arg0", &parameters[0], Some((&Type::Unit, "0")), true);
            emitter.drop_value(&parameters[0], "%arg0");
            value
        })
    }

    pub(super) fn emit_objc_with_autorelease_pool(
        &mut self,
        body: impl FnOnce(&mut Self) -> String,
    ) -> String {
        let pinned = self.globals.scheduler;
        if pinned {
            self.intrinsics
                .insert("declare void @tsuzuri_tz_lock_thread()".into());
            self.intrinsics
                .insert("declare void @tsuzuri_tz_unlock_thread()".into());
            self.instruction("call void @tsuzuri_tz_lock_thread()");
        }
        self.globals.objc.pool();
        let pool = self.value("call ptr @objc_autoreleasePoolPush()");
        let value = body(self);
        self.instruction(format!("call void @objc_autoreleasePoolPop(ptr {pool})"));
        if pinned {
            self.instruction("call void @tsuzuri_tz_unlock_thread()");
        }
        value
    }

    /// A direct call of a function of the built-in module `ObjC` (M01).
    pub(super) fn objc_builtin(
        &mut self,
        instance: &BuiltinInstance,
        argument: &TypedExpr,
        result: &Type,
    ) -> String {
        match instance.builtin {
            // The borrow is the address of the slot that holds the object.
            Builtin::ObjcRetain => {
                let borrowed = self.expression(argument);
                let object = self.value(format!("load ptr, ptr {borrowed}"));
                self.objc_retain(&object)
            }
            // A base class is the same object: no code.
            Builtin::ObjcUpcast | Builtin::ObjcUpcastOwned => self.expression(argument),
            // M23 spec 8: the location of a weak reference is a heap box that never moves, so
            // libobjc's table of weak locations stays right however the value moves. The result
            // of `objc_initWeak` is the object again, which clang ignores too.
            Builtin::ObjcWeak => {
                let borrowed = self.expression(argument);
                let object = self.value(format!("load ptr, ptr {borrowed}"));
                let location = self.value("call ptr @tz.alloc(i64 8)");
                self.globals.objc.runtime("objc_initWeak");
                let _ = self.value(format!(
                    "call ptr @objc_initWeak(ptr {location}, ptr {object})"
                ));
                self.objc_weak_value(result, &location)
            }
            // A live object comes retained (+1), and a deallocated or deallocating one as nil.
            Builtin::ObjcLoadWeak => {
                let borrowed = self.expression(argument);
                let location = self.objc_weak_location(&argument.ty, &borrowed);
                self.globals.objc.runtime("objc_loadWeakRetained");
                let object = self.value(format!("call ptr @objc_loadWeakRetained(ptr {location})"));
                self.nullable_from_c(result, &object)
            }
            Builtin::ObjcCopyWeak => {
                let borrowed = self.expression(argument);
                let location = self.objc_weak_location(&argument.ty, &borrowed);
                let copy = self.value("call ptr @tz.alloc(i64 8)");
                self.globals.objc.runtime("objc_copyWeak");
                self.instruction(format!(
                    "call void @objc_copyWeak(ptr {copy}, ptr {location})"
                ));
                self.objc_weak_value(result, &copy)
            }
            Builtin::ObjcCopyBlock => {
                let mut operands = Vec::new();
                let borrowed = if let TypedExprKind::BorrowOperand(operand) = &argument.kind {
                    self.operand_borrow(argument, operand, &mut operands)
                } else {
                    self.expression(argument)
                };
                let Type::Reference(block_ty, false) = &argument.ty else {
                    unreachable!("ObjC.dup_block borrows ObjC.Block")
                };
                let rec_llvm = self.ty(block_ty);
                let rec = self.value(format!("load {rec_llvm}, ptr {borrowed}"));
                let word = self.value(format!("extractvalue {rec_llvm} {rec}, 0"));
                let orig = self.value(format!("inttoptr i64 {word} to ptr"));
                self.globals.objc.block_copy = true;
                let copy = self.value(format!("call ptr @_Block_copy(ptr {orig})"));
                let valid = self.value(format!("icmp ne ptr {copy}, null"));
                self.guard(&valid, TrapKind::AllocationFailure);
                let out = self.objc_block_value(result, &copy);
                self.release_operands(operands);
                out
            }
            Builtin::ObjcDowncast => {
                let borrowed = self.expression(argument);
                let object = self.value(format!("load ptr, ptr {borrowed}"));
                let Type::Handle(target, _) = &instance.types[1] else {
                    unreachable!("the checker validated the target of ObjC.downcast")
                };
                let pointer = match self.module.objc.runtime_name(target).map(str::to_owned) {
                    // Every object is an `ObjC.Object`.
                    None => self.objc_retain(&object),
                    Some(runtime_name) => {
                        let class = self.objc_classref(&runtime_name);
                        self.globals.objc.runtime("objc_opt_isKindOfClass");
                        let kind = self.value(format!(
                            "call i1 @objc_opt_isKindOfClass(ptr {object}, ptr {class})"
                        ));
                        let from = self.block.clone();
                        let retain_block = self.label();
                        let done_block = self.label();
                        self.branch(&kind, &retain_block, &done_block);
                        self.begin(&retain_block);
                        let retained = self.objc_retain(&object);
                        let from_retain = self.block.clone();
                        self.jump(&done_block);
                        self.begin(&done_block);
                        self.value(format!(
                            "phi ptr [ null, %{from} ], [ {retained}, %{from_retain} ]"
                        ))
                    }
                };
                self.nullable_from_c(result, &pointer)
            }
            Builtin::ObjcSel => {
                let selector = crate::check::constant_string(argument, &self.module.statics)
                    .expect("the checker validated the argument of ObjC.sel");
                self.objc_selref(&selector)
            }
            // M02 spec 7: a constant NSString object, which no retain or release changes.
            Builtin::ObjcLiteral => {
                let text = crate::check::constant_string(argument, &self.module.statics)
                    .expect("the checker validated the argument of ObjC.literal");
                self.globals.objc.used = true;
                let units: Vec<u16> = text.encode_utf16().collect();
                let next = self.globals.objc.cfstrings.len();
                let number = *self.globals.objc.cfstrings.entry(units).or_insert(next);
                format!("@tz.objc.cfstring.{number}")
            }
            _ => unreachable!("not a 1-argument function of the module ObjC"),
        }
    }

    /// M03 spec 4: `ObjC.set_state key (ref obj)` writes `key` into the `tz_state` ivar of `obj`.
    pub(super) fn objc_set_state(
        &mut self,
        instance: &BuiltinInstance,
        key_expr: &TypedExpr,
        obj_expr: &TypedExpr,
    ) -> String {
        let key = self.expression(key_expr);
        let mut operands = Vec::new();
        let borrowed = if let TypedExprKind::BorrowOperand(operand) = &obj_expr.kind {
            self.operand_borrow(obj_expr, operand, &mut operands)
        } else {
            self.expression(obj_expr)
        };
        let object = self.value(format!("load ptr, ptr {borrowed}"));
        let Type::Handle(target, _) = &instance.types[0] else {
            unreachable!("the checker validated ObjC.set_state target")
        };
        let root_runtime = self
            .module
            .objc
            .ivar_root(target)
            .expect("the checker validated ObjC.set_state target")
            .runtime_name
            .clone();
        self.globals.objc.used = true;
        let offset = self.value(format!(
            "load i64, ptr @tz.objc.ivar.{root_runtime}, align 8"
        ));
        let slot = self.value(format!(
            "getelementptr inbounds i8, ptr {object}, i64 {offset}"
        ));
        self.instruction(format!(
            "store atomic i64 {key}, ptr {slot} monotonic, align 8"
        ));
        self.release_operands(operands);
        "0".into()
    }

    /// M04 spec 2: `ObjC.block f key` constructs a 40-byte stack Block literal capturing `key` and
    /// moves it to the heap with `_Block_copy`.
    pub(super) fn objc_make_block(
        &mut self,
        instance: &BuiltinInstance,
        fn_arg: &TypedExpr,
        key_arg: &TypedExpr,
        result: &Type,
    ) -> String {
        let mut target = fn_arg;
        while let TypedExprKind::Cast(inner) = &target.kind {
            target = inner;
        }
        let TypedExprKind::Function(FunctionRef::User(id)) = target.kind else {
            unreachable!("validate_callbacks checked ObjC.block function argument")
        };
        let key = self.expression(key_arg);
        self.globals.objc_blocks.insert(id);

        let Type::Function(f_params, f_ret) = &instance.types[1] else {
            unreachable!("validated ObjC.Block signature")
        };
        let types = self.module.types();
        let encoded = crate::objc_encoding::signature(
            crate::objc_encoding::Receiver::Block,
            f_params,
            f_ret,
            &types,
        )
        .expect("validated ObjC.Block signature is encodable");
        let next_idx = self.globals.objc.block_signatures.len();
        let desc_idx = *self
            .globals
            .objc
            .block_signatures
            .entry(encoded)
            .or_insert(next_idx);

        self.globals.objc.block_stack_isa = true;
        self.globals.objc.block_copy = true;

        let lit = self.fresh();
        self.allocas.push(format!(
            "{lit} = alloca <{{ ptr, i32, i32, ptr, ptr, i64 }}>, align 8"
        ));
        self.instruction(format!(
            "store ptr @_NSConcreteStackBlock, ptr {lit}, align 8"
        ));
        let flags_ptr = self.value(format!(
            "getelementptr inbounds <{{ ptr, i32, i32, ptr, ptr, i64 }}>, ptr {lit}, i32 0, i32 1"
        ));
        // BLOCK_HAS_SIGNATURE (1 << 30) | BLOCK_HAS_EXTENDED_LAYOUT (1 << 31) = 0xC0000000 = -1073741824.
        self.instruction(format!("store i32 -1073741824, ptr {flags_ptr}, align 8"));
        let res_ptr = self.value(format!(
            "getelementptr inbounds <{{ ptr, i32, i32, ptr, ptr, i64 }}>, ptr {lit}, i32 0, i32 2"
        ));
        self.instruction(format!("store i32 0, ptr {res_ptr}, align 4"));
        let inv_ptr = self.value(format!(
            "getelementptr inbounds <{{ ptr, i32, i32, ptr, ptr, i64 }}>, ptr {lit}, i32 0, i32 3"
        ));
        let qname = self.globals.function_name(id).to_owned();
        self.instruction(format!(
            "store ptr @tz.callback.objc-block.{qname}, ptr {inv_ptr}, align 8"
        ));
        let desc_ptr = self.value(format!(
            "getelementptr inbounds <{{ ptr, i32, i32, ptr, ptr, i64 }}>, ptr {lit}, i32 0, i32 4"
        ));
        self.instruction(format!(
            "store ptr @tz.objc.block.descriptor.{desc_idx}, ptr {desc_ptr}, align 8"
        ));
        let cap_ptr = self.value(format!(
            "getelementptr inbounds <{{ ptr, i32, i32, ptr, ptr, i64 }}>, ptr {lit}, i32 0, i32 5"
        ));
        self.instruction(format!("store i64 {key}, ptr {cap_ptr}, align 8"));

        let heap = self.value(format!("call ptr @_Block_copy(ptr {lit})"));
        let valid = self.value(format!("icmp ne ptr {heap}, null"));
        self.guard(&valid, TrapKind::AllocationFailure);
        self.objc_block_value(result, &heap)
    }

    /// M04 Phase 2: `ObjC.call (ref b) a1 ... an` loads `b->invoke` at byte offset 16 and
    /// calls it with `ptr %b` followed by the lowered arguments.
    pub(super) fn objc_call_block(
        &mut self,
        instance: &BuiltinInstance,
        arguments: &[TypedExpr],
        result: &Type,
    ) -> String {
        let mut operands = Vec::new();
        let blk_expr = &arguments[0];
        let borrowed_blk = if let TypedExprKind::BorrowOperand(operand) = &blk_expr.kind {
            self.operand_borrow(blk_expr, operand, &mut operands)
        } else {
            self.expression(blk_expr)
        };
        let Type::Reference(block_ty, false) = &blk_expr.ty else {
            unreachable!("ObjC.call first argument is ref ObjC.Block")
        };
        let rec_llvm = self.ty(block_ty);
        let rec = self.value(format!("load {rec_llvm}, ptr {borrowed_blk}"));
        let word = self.value(format!("extractvalue {rec_llvm} {rec}, 0"));
        let blk_ptr = self.value(format!("inttoptr i64 {word} to ptr"));

        let Type::Function(f_params, _) = &instance.types[0] else {
            unreachable!("validated ObjC.Block signature")
        };
        let mut call_args = vec![format!("ptr {blk_ptr}")];
        let mut copy_outs: Vec<(String, String, &'static str, usize, bool)> = Vec::new();
        let types_ctx = self.module.types();

        for (arg, param_ty) in arguments[1..].iter().zip(f_params.iter()) {
            let val = if let TypedExprKind::BorrowOperand(operand) = &arg.kind {
                self.operand_borrow(arg, operand, &mut operands)
            } else {
                self.expression(arg)
            };
            if *param_ty == Type::Unit {
                continue;
            }
            if let Type::Reference(inner, true) = param_ty {
                let (c_ty, align, is_bool) = match inner.as_ref() {
                    Type::Bool => ("i8", 1usize, true),
                    Type::Integer(8, _) => ("i8", 1, false),
                    Type::Integer(16, _) => ("i16", 2, false),
                    Type::Integer(32, _) => ("i32", 4, false),
                    Type::Integer(64, _) => ("i64", 8, false),
                    Type::Binary(32) => ("float", 4, false),
                    Type::Binary(64) => ("double", 8, false),
                    _ => unreachable!("validated mutable Block scalar: {inner:?}"),
                };
                let slot = self.fresh();
                self.allocas
                    .push(format!("{slot} = alloca {c_ty}, align {align}"));
                if is_bool {
                    let cur = self.value(format!("load i1, ptr {val}"));
                    let byte = self.value(format!("zext i1 {cur} to i8"));
                    self.instruction(format!("store i8 {byte}, ptr {slot}, align 1"));
                } else {
                    let cur = self.value(format!("load {c_ty}, ptr {val}"));
                    self.instruction(format!("store {c_ty} {cur}, ptr {slot}, align {align}"));
                }
                call_args.push(format!("ptr {slot}"));
                copy_outs.push((slot, val, c_ty, align, is_bool));
                continue;
            }
            if crate::abi::nullable(param_ty, &types_ctx).is_some() {
                let c_ptr = self.nullable_to_c(param_ty, &val);
                call_args.push(format!("ptr {c_ptr}"));
                continue;
            }
            if let Type::Reference(inner, false) = param_ty
                && inner.is_objc_block(&types_ctx)
            {
                let inner_llvm = self.ty(inner);
                let inner_rec = self.value(format!("load {inner_llvm}, ptr {val}"));
                let inner_word = self.value(format!("extractvalue {inner_llvm} {inner_rec}, 0"));
                let inner_ptr = self.value(format!("inttoptr i64 {inner_word} to ptr"));
                call_args.push(format!("ptr {inner_ptr}"));
                continue;
            }
            if let Type::Reference(inner, false) = param_ty
                && matches!(inner.as_ref(), Type::Handle(..))
            {
                let h_ptr = self.value(format!("load ptr, ptr {val}"));
                call_args.push(format!("ptr {h_ptr}"));
                continue;
            }
            if let Some(ext) = small_scalar_extension(param_ty) {
                let llvm_ty = self.ty(param_ty);
                call_args.push(format!("{llvm_ty} {ext} {val}"));
                continue;
            }
            let llvm_ty = abi_type(param_ty);
            call_args.push(format!("{llvm_ty} {val}"));
        }

        let inv_slot = self.value(format!("getelementptr inbounds i8, ptr {blk_ptr}, i64 16"));
        let invoke = self.value(format!("load ptr, ptr {inv_slot}, align 8"));
        let ret_spec = if *result == Type::Unit {
            String::from("void")
        } else if let Some(ext) = small_scalar_extension(result) {
            format!("{ext} {}", self.ty(result))
        } else {
            abi_type(result)
        };
        let call_line = format!("call {ret_spec} {invoke}({})", call_args.join(", "));
        let out_val = self.objc_bracketed(call_line);

        for (slot, place, c_ty, align, is_bool) in copy_outs {
            let raw = self.value(format!("load {c_ty}, ptr {slot}, align {align}"));
            if is_bool {
                let b = self.value(format!("icmp ne i8 {raw}, 0"));
                self.instruction(format!("store i1 {b}, ptr {place}"));
            } else {
                self.instruction(format!("store {c_ty} {raw}, ptr {place}"));
            }
        }
        self.release_operands(operands);
        if *result == Type::Unit {
            "0".into()
        } else {
            out_val
        }
    }
}

/// Emits the IMP wrappers, globals, and `@tz.objc.register_classes` constructor for all
/// `extern class export` declarations in `module` (M03 specs 5 and 6).
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_exported_classes(
    module: &CheckedModule,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
) -> String {
    let registration_order = module.objc.exported_in_registration_order();
    if registration_order.is_empty() {
        return String::new();
    }
    globals.objc.used = true;
    for sym in [
        "objc_allocateClassPair",
        "objc_registerClassPair",
        "sel_registerName",
    ] {
        globals.objc.runtime(sym);
    }
    let types = module.types();
    let mut output = String::new();

    // Globals per exported class in runtime-name byte order.
    let mut by_runtime: Vec<&crate::objc::ObjcClassInfo> = registration_order.clone();
    by_runtime.sort_by(|a, b| a.runtime_name.cmp(&b.runtime_name));
    let mut has_ivar_root = false;
    for info in &by_runtime {
        let rt = &info.runtime_name;
        if module
            .objc
            .ivar_root(&info.name)
            .is_some_and(|r| r.name == info.name)
        {
            has_ivar_root = true;
        }
        let _ = writeln!(
            output,
            "@tz.objc.class.{rt} = internal global ptr null, align 8"
        );
        let _ = writeln!(
            output,
            "@tz.objc.ivar.{rt} = internal global i64 0, align 8"
        );
        let _ = writeln!(
            output,
            "@tz.objc.name.{rt} = private unnamed_addr constant [{} x i8] c\"{rt}\\00\", align 1",
            rt.len() + 1
        );
        let dup_msg = format!(
            "Tsuzuri runtime: the Objective-C class '{rt}' is already registered; give the extern class export a unique runtime name\n"
        );
        let dup_hex: String = dup_msg.bytes().map(|b| format!("\\{b:02X}")).collect();
        let _ = writeln!(
            output,
            "@tz.objc.dup.{rt} = private unnamed_addr constant [{} x i8] c\"{dup_hex}\", align 1",
            dup_msg.len()
        );
        let fail_msg =
            format!("Tsuzuri runtime: could not register the Objective-C class '{rt}'\n");
        let fail_hex: String = fail_msg.bytes().map(|b| format!("\\{b:02X}")).collect();
        let _ = writeln!(
            output,
            "@tz.objc.fail.{rt} = private unnamed_addr constant [{} x i8] c\"{fail_hex}\", align 1",
            fail_msg.len()
        );
    }
    if has_ivar_root {
        globals.objc.runtime("class_addIvar");
        globals.objc.runtime("class_getInstanceVariable");
        globals.objc.runtime("ivar_getOffset");
        output.push_str(
            "@tz.objc.ivar_name = private unnamed_addr constant [9 x i8] c\"tz_state\\00\", align 1\n\
@tz.objc.ivar_type = private unnamed_addr constant [2 x i8] c\"q\\00\", align 1\n",
        );
    }

    let mut sel_strings: BTreeMap<String, usize> = BTreeMap::new();
    let mut type_strings: BTreeMap<String, usize> = BTreeMap::new();
    let mut proto_strings: BTreeMap<String, usize> = BTreeMap::new();
    let mut ctor =
        String::from("define internal void @tz.objc.register_classes() nounwind {\nentry:\n");

    for (ci, info) in registration_order.iter().enumerate() {
        let rt = &info.runtime_name;
        let ivar_root = module
            .objc
            .ivar_root(&info.name)
            .expect("exported class has an ivar root");
        let is_ivar_root = ivar_root.name == info.name;

        let base_val = match &info.base {
            None => String::from("null"),
            Some(base_q) => {
                let base_info = &module.objc.classes[base_q];
                let base_rt = &base_info.runtime_name;
                if base_info.export {
                    let v = format!("%base.{ci}");
                    let _ = writeln!(
                        ctor,
                        "  {v} = load ptr, ptr @tz.objc.class.{base_rt}, align 8"
                    );
                    v
                } else {
                    globals.objc.classrefs.insert(base_rt.clone());
                    let v = format!("%base.{ci}");
                    let _ = writeln!(
                        ctor,
                        "  {v} = load ptr, ptr @tz.objc.classref.{base_rt}, align 8"
                    );
                    if base_info.weak {
                        globals.objc.weak_classes.insert(base_rt.clone());
                        let sym = class_symbol(base_rt);
                        globals.weak_checked_symbols.insert(sym.clone());
                        let ok = format!("base_ok.{ci}");
                        let miss = format!("base_miss.{ci}");
                        let _ = writeln!(
                            ctor,
                            "  %base_present.{ci} = icmp ne ptr {v}, null\n  br i1 %base_present.{ci}, label %{ok}, label %{miss}\n{miss}:\n  call void @tz.weak.missing(ptr @tz.weak.name.{sym}, i64 {})\n  call void @llvm.trap()\n  unreachable\n{ok}:",
                            sym.len()
                        );
                    }
                    v
                }
            }
        };

        let dup_len = format!(
            "Tsuzuri runtime: the Objective-C class '{rt}' is already registered; give the extern class export a unique runtime name\n"
        )
        .len();
        let fail_len =
            format!("Tsuzuri runtime: could not register the Objective-C class '{rt}'\n").len();

        let _ = writeln!(
            ctor,
            "  %cls.{ci} = call ptr @objc_allocateClassPair(ptr {base_val}, ptr @tz.objc.name.{rt}, i64 0)\n  %cls_ok.{ci} = icmp ne ptr %cls.{ci}, null\n  br i1 %cls_ok.{ci}, label %alloc_ok.{ci}, label %dup.{ci}\ndup.{ci}:\n  call void @tz.trap.write(ptr @tz.objc.dup.{rt}, i64 {dup_len})\n  call void @llvm.trap()\n  unreachable\nalloc_ok.{ci}:"
        );

        if is_ivar_root {
            let _ = writeln!(
                ctor,
                "  %iv_ok.{ci} = call zeroext i1 @class_addIvar(ptr %cls.{ci}, ptr @tz.objc.ivar_name, i64 8, i8 3, ptr @tz.objc.ivar_type)\n  br i1 %iv_ok.{ci}, label %ivar_ok.{ci}, label %reg_fail.{ci}\nivar_ok.{ci}:"
            );
        }

        if !info.members.is_empty() {
            globals.objc.runtime("class_addMethod");
        }
        for (mi, member) in info.members.iter().enumerate() {
            let imp_id = member
                .implementation
                .expect("validated extern class export member has implementation");
            let imp_fn = &module.functions[imp_id];
            // `imp_fn` takes `(ref Name, i64, m_params...) -> m_result`; recover written `@c_layout`
            // records when `imp_fn` is a `pure def` with default read borrows.
            let m_params: Vec<Type> = imp_fn.signature.parameters[2..]
                .iter()
                .enumerate()
                .map(|(idx, p)| {
                    if imp_fn.origin.pure
                        && imp_fn.read_by_default.get(2 + idx).copied() == Some(true)
                        && let Type::Reference(inner, false) = p
                        && crate::abi::c_layout_record(inner, &types)
                    {
                        (**inner).clone()
                    } else {
                        p.clone()
                    }
                })
                .collect();
            let m_result = &imp_fn.signature.result;

            let wrapper = host_abi::wrapper(
                module,
                imp_fn,
                imp_id,
                host_abi::WrapperKind::ObjcImp {
                    class_runtime: rt,
                    ivar_runtime: &ivar_root.runtime_name,
                    member_name: &member.name,
                    class_main: info.main,
                    member_params: &m_params,
                    member_result: m_result,
                },
                builtins,
                intrinsics,
                globals,
                specializations,
            );
            let imp_sym = format!("@tz.callback.objc-imp.{rt}.{}", member.name);
            output.push_str(&debug::wrapper(
                wrapper, module, imp_fn, imp_id, &imp_sym, globals,
            ));

            let enc_params = if m_params.is_empty() {
                vec![Type::Unit]
            } else {
                m_params
            };
            let encoded = crate::objc_encoding::signature(
                crate::objc_encoding::Receiver::Method,
                &enc_params,
                m_result,
                &types,
            )
            .expect("validated extern class export member signature is encodable");

            let next_sel = sel_strings.len();
            let sn = *sel_strings
                .entry(member.selector.clone())
                .or_insert(next_sel);
            let next_ty = type_strings.len();
            let tn = *type_strings.entry(encoded).or_insert(next_ty);

            let _ = writeln!(
                ctor,
                "  %sel.{ci}.{mi} = call ptr @sel_registerName(ptr @tz.objc.selname.{sn})\n  %m_ok.{ci}.{mi} = call zeroext i1 @class_addMethod(ptr %cls.{ci}, ptr %sel.{ci}.{mi}, ptr {imp_sym}, ptr @tz.objc.methtype.{tn})\n  br i1 %m_ok.{ci}.{mi}, label %meth_ok.{ci}.{mi}, label %reg_fail.{ci}\nmeth_ok.{ci}.{mi}:"
            );
        }

        if !info.protocols.is_empty() {
            globals.objc.runtime("objc_getProtocol");
            globals.objc.runtime("class_addProtocol");
        }
        for (pi, proto_q) in info.protocols.iter().enumerate() {
            let proto_rt = &module.objc.protocols[proto_q].runtime_name;
            let next_p = proto_strings.len();
            let pn = *proto_strings.entry(proto_rt.clone()).or_insert(next_p);
            let _ = writeln!(
                ctor,
                "  %proto.{ci}.{pi} = call ptr @objc_getProtocol(ptr @tz.objc.protoname.{pn})\n  %has_proto.{ci}.{pi} = icmp ne ptr %proto.{ci}.{pi}, null\n  br i1 %has_proto.{ci}.{pi}, label %add_proto.{ci}.{pi}, label %after_proto.{ci}.{pi}\nadd_proto.{ci}.{pi}:\n  %p_ok.{ci}.{pi} = call zeroext i1 @class_addProtocol(ptr %cls.{ci}, ptr %proto.{ci}.{pi})\n  br label %after_proto.{ci}.{pi}\nafter_proto.{ci}.{pi}:"
            );
        }

        let _ = writeln!(
            ctor,
            "  call void @objc_registerClassPair(ptr %cls.{ci})\n  store ptr %cls.{ci}, ptr @tz.objc.class.{rt}, align 8"
        );
        if is_ivar_root {
            let _ = writeln!(
                ctor,
                "  %ivar.{ci} = call ptr @class_getInstanceVariable(ptr %cls.{ci}, ptr @tz.objc.ivar_name)\n  %off.{ci} = call i64 @ivar_getOffset(ptr %ivar.{ci})\n  store i64 %off.{ci}, ptr @tz.objc.ivar.{rt}, align 8"
            );
        } else {
            let root_rt = &ivar_root.runtime_name;
            let _ = writeln!(
                ctor,
                "  %off.{ci} = load i64, ptr @tz.objc.ivar.{root_rt}, align 8\n  store i64 %off.{ci}, ptr @tz.objc.ivar.{rt}, align 8"
            );
        }

        if is_ivar_root || !info.members.is_empty() {
            let next_lbl = format!("registered.{ci}");
            let _ = writeln!(
                ctor,
                "  br label %{next_lbl}\nreg_fail.{ci}:\n  call void @tz.trap.write(ptr @tz.objc.fail.{rt}, i64 {fail_len})\n  call void @llvm.trap()\n  unreachable\n{next_lbl}:"
            );
        }
    }
    ctor.push_str("  ret void\n}\n");

    let mut ordered_sels: Vec<(&String, usize)> =
        sel_strings.iter().map(|(s, n)| (s, *n)).collect();
    ordered_sels.sort_by_key(|(_, n)| *n);
    for (sel, n) in ordered_sels {
        let _ = writeln!(
            output,
            "@tz.objc.selname.{n} = private unnamed_addr constant [{} x i8] c\"{sel}\\00\", align 1",
            sel.len() + 1
        );
    }

    let mut ordered_types: Vec<(&String, usize)> =
        type_strings.iter().map(|(s, n)| (s, *n)).collect();
    ordered_types.sort_by_key(|(_, n)| *n);
    for (enc, n) in ordered_types {
        let _ = writeln!(
            output,
            "@tz.objc.methtype.{n} = private unnamed_addr constant [{} x i8] c\"{enc}\\00\", align 1",
            enc.len() + 1
        );
    }

    let mut ordered_protos: Vec<(&String, usize)> =
        proto_strings.iter().map(|(s, n)| (s, *n)).collect();
    ordered_protos.sort_by_key(|(_, n)| *n);
    for (proto, n) in ordered_protos {
        let _ = writeln!(
            output,
            "@tz.objc.protoname.{n} = private unnamed_addr constant [{} x i8] c\"{proto}\\00\", align 1",
            proto.len() + 1
        );
    }

    output.push_str(
        "@llvm.global_ctors = appending global [1 x { i32, ptr, ptr }] [{ i32, ptr, ptr } { i32 65535, ptr @tz.objc.register_classes, ptr null }]\n",
    );
    output.push_str(&ctor);
    output
}

/// Whether `line` declares the function `symbol`.
fn declares(line: &str, symbol: &str) -> bool {
    line.strip_prefix("declare ").is_some_and(|rest| {
        rest.find(" @").is_some_and(|at| {
            rest[at + 2..]
                .strip_prefix(symbol)
                .is_some_and(|after| after.starts_with('('))
        })
    })
}

/// The globals, declarations and module flags of the Objective-C uses that `globals.objc`
/// collected, appended to `output` (and to `globals.definitions` for the metadata) once every
/// function is emitted. Nothing for a program that uses no Objective-C.
pub(super) fn finish(globals: &mut Globals, output: &mut String) {
    let objc = std::mem::take(&mut globals.objc);
    if !objc.block_signatures.is_empty() {
        let _ = writeln!(
            output,
            "@tz.objc.block.layout = private unnamed_addr constant [1 x i8] zeroinitializer, align 1"
        );
        let mut ordered_sigs: Vec<(&String, usize)> = objc
            .block_signatures
            .iter()
            .map(|(sig, idx)| (sig, *idx))
            .collect();
        ordered_sigs.sort_by_key(|(_, idx)| *idx);
        for (sig, idx) in ordered_sigs {
            let _ = writeln!(
                output,
                "@tz.objc.block.signature.{idx} = private unnamed_addr constant [{} x i8] c\"{sig}\\00\", align 1",
                sig.len() + 1
            );
            let _ = writeln!(
                output,
                "@tz.objc.block.descriptor.{idx} = private unnamed_addr constant {{ i64, i64, ptr, ptr }} {{ i64 0, i64 40, ptr @tz.objc.block.signature.{idx}, ptr @tz.objc.block.layout }}{}, align 8",
                crate::llvm::macho_relocated_const_section(globals.wasm)
            );
        }
    }
    if objc.block_stack_isa
        && !output
            .lines()
            .any(|line| line.starts_with("@_NSConcreteStackBlock = "))
    {
        let _ = writeln!(output, "@_NSConcreteStackBlock = external global ptr");
    }
    if objc.block_copy && !output.lines().any(|line| declares(line, "_Block_copy")) {
        let _ = writeln!(output, "declare ptr @_Block_copy(ptr)");
    }
    if objc.block_release && !output.lines().any(|line| declares(line, "_Block_release")) {
        let _ = writeln!(output, "declare void @_Block_release(ptr)");
    }
    if !objc.used {
        return;
    }
    let mut used = Vec::new();
    for runtime_name in &objc.classrefs {
        let symbol = class_symbol(runtime_name);
        let linkage = if objc.weak_classes.contains(runtime_name) {
            "extern_weak"
        } else {
            "external"
        };
        let _ = writeln!(output, "@\"{symbol}\" = {linkage} global [0 x i8]");
        let _ = writeln!(
            output,
            "@tz.objc.classref.{runtime_name} = internal global ptr @\"{symbol}\", section \"__DATA,__objc_classrefs,regular,no_dead_strip\", align 8"
        );
        used.push(format!("ptr @tz.objc.classref.{runtime_name}"));
    }
    let mut selectors: Vec<(&String, usize)> = objc
        .selectors
        .iter()
        .map(|(selector, number)| (selector, *number))
        .collect();
    selectors.sort_by_key(|(_, number)| *number);
    for (selector, number) in selectors {
        // A selector is ASCII identifiers and colons, so it needs no escape.
        let _ = writeln!(
            output,
            "@tz.objc.methname.{number} = private unnamed_addr constant [{} x i8] c\"{selector}\\00\", section \"__TEXT,__objc_methname,cstring_literals\", align 1",
            selector.len() + 1
        );
        let _ = writeln!(
            output,
            "@tz.objc.selref.{number} = internal externally_initialized global ptr @tz.objc.methname.{number}, section \"__DATA,__objc_selrefs,literal_pointers,no_dead_strip\", align 8"
        );
        used.push(format!("ptr @tz.objc.methname.{number}"));
        used.push(format!("ptr @tz.objc.selref.{number}"));
    }
    if !used.is_empty() {
        let _ = writeln!(
            output,
            "@llvm.compiler.used = appending global [{} x ptr] [{}], section \"llvm.metadata\"",
            used.len(),
            used.join(", ")
        );
    }
    // M02 spec 7: the constant NSStrings, in clang's layout: ASCII without a NUL as bytes
    // (flags 1992, the length in bytes), anything else as UTF-16 (flags 2000, the length in
    // units). The data ends in a zero unit that the length does not count.
    if !objc.cfstrings.is_empty() {
        let _ = writeln!(
            output,
            "@__CFConstantStringClassReference = external global [0 x i32]"
        );
    }
    let mut cfstrings: Vec<(&Vec<u16>, usize)> = objc
        .cfstrings
        .iter()
        .map(|(units, number)| (units, *number))
        .collect();
    cfstrings.sort_by_key(|(_, number)| *number);
    for (units, number) in cfstrings {
        let ascii = units.iter().all(|unit| (1..0x80).contains(unit));
        let (flags, length) = if ascii {
            let bytes: String = units.iter().map(|unit| format!("\\{unit:02X}")).collect();
            let _ = writeln!(
                output,
                "@tz.objc.cfstring.data.{number} = private unnamed_addr constant [{} x i8] c\"{bytes}\\00\", section \"__TEXT,__cstring,cstring_literals\", align 1",
                units.len() + 1
            );
            (1992, units.len())
        } else {
            let data: Vec<String> = units
                .iter()
                .chain(std::iter::once(&0))
                .map(|unit| format!("i16 {unit}"))
                .collect();
            let _ = writeln!(
                output,
                "@tz.objc.cfstring.data.{number} = private unnamed_addr constant [{} x i16] [{}], section \"__TEXT,__ustring\", align 2",
                units.len() + 1,
                data.join(", ")
            );
            (2000, units.len())
        };
        let _ = writeln!(
            output,
            "@tz.objc.cfstring.{number} = private global {{ ptr, i32, ptr, i64 }} {{ ptr @__CFConstantStringClassReference, i32 {flags}, ptr @tz.objc.cfstring.data.{number}, i64 {length} }}, section \"__DATA,__cfstring\", align 8"
        );
    }
    // M05: the helpers of the boundaries, the type information that their landing pads catch,
    // and the class name that the readers of a caught exception look up. A program that
    // declares `OBJC_EHTYPE_id` as a data symbol (M06) has its global already.
    let mut boundaries: Vec<(&(String, String), usize)> = objc
        .boundaries
        .iter()
        .map(|(shape, number)| (shape, *number))
        .collect();
    boundaries.sort_by_key(|(_, number)| *number);
    for ((result, rest), number) in &boundaries {
        let _ = writeln!(
            output,
            "\ndefine internal {result} @tz.objc.boundary.{number}{rest}"
        );
    }
    if !boundaries.is_empty()
        && !output
            .lines()
            .any(|line| line.starts_with("@OBJC_EHTYPE_id = "))
    {
        let _ = writeln!(output, "{EHTYPE_ID}");
    }
    if objc.exception_text {
        let _ = writeln!(output, "{EXCEPTION_CLASS_NAME}");
    }
    let mut declarations: Vec<&str> = RUNTIME
        .iter()
        .filter(|(symbol, _)| objc.runtime.contains(symbol))
        .filter(|(symbol, _)| !output.lines().any(|line| declares(line, symbol)))
        .map(|(_, declaration)| *declaration)
        .collect();
    if objc.msg_send && !output.lines().any(|line| declares(line, "objc_msgSend")) {
        declarations.push(MSG_SEND_DECLARE);
    }
    if objc.msg_send_super
        && !output
            .lines()
            .any(|line| declares(line, "objc_msgSendSuper2"))
    {
        declarations.push(MSG_SEND_SUPER_DECLARE);
    }
    if objc.attached_call {
        declarations.push(ATTACHED_CALL_DECLARE);
    }
    for declaration in declarations {
        let _ = writeln!(output, "{declaration}");
    }
    // The flags of an Objective-C image, in clang's order. A `-g` build has a flags line
    // already, which takes them too: the module has one `!llvm.module.flags`.
    let mut flags = Vec::new();
    for flag in [
        "!{i32 1, !\"Objective-C Version\", i32 2}",
        "!{i32 1, !\"Objective-C Image Info Version\", i32 0}",
        "!{i32 1, !\"Objective-C Image Info Section\", !\"__DATA,__objc_imageinfo,regular,no_dead_strip\"}",
        "!{i32 1, !\"Objective-C Garbage Collection\", i8 0}",
        "!{i32 1, !\"Objective-C Class Properties\", i32 64}",
        "!{i32 1, !\"Objective-C Enforce ClassRO Pointer Signing\", i8 0}",
    ] {
        let id = globals.next_metadata;
        globals.next_metadata += 1;
        globals.definitions.push(format!("!{id} = {flag}"));
        flags.push(format!("!{id}"));
    }
    const FLAGS: &str = "!llvm.module.flags = !{";
    let existing = globals.definitions.iter_mut().find_map(|definition| {
        let start = definition.find(FLAGS)?;
        let end = start + definition[start..].find('}')?;
        Some((definition, end))
    });
    match existing {
        Some((definition, end)) => {
            definition.insert_str(end, &format!(", {}", flags.join(", ")));
        }
        None => globals
            .definitions
            .push(format!("{FLAGS}{}}}", flags.join(", "))),
    }
}

/// Whether `ir` is the IR of an Objective-C image: it carries the module flag that `finish`
/// writes. The driver links libobjc into such a program (M01 D11).
pub fn uses_objc(ir: &str) -> bool {
    ir.contains("!\"Objective-C Version\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_declaration_of_a_symbol() {
        assert!(declares("declare void @objc_release(i64)", "objc_release"));
        assert!(declares(
            "declare extern_weak ptr @objc_retain(ptr)",
            "objc_retain"
        ));
        assert!(!declares(
            "declare ptr @objc_retainAutoreleasedReturnValue(ptr)",
            "objc_retain"
        ));
        assert!(!declares(
            "  call void @objc_release(ptr %0)",
            "objc_release"
        ));
    }

    #[test]
    fn recognizes_an_objective_c_image() {
        assert!(uses_objc(
            "!0 = !{i32 1, !\"Objective-C Version\", i32 2}\n"
        ));
        assert!(!uses_objc("define i32 @main() {\n  ret i32 0\n}\n"));
    }
}
