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
const RUNTIME: [(&str, &str); 17] = [
    ("objc_retain", "declare ptr @objc_retain(ptr)"),
    ("objc_release", "declare void @objc_release(ptr)"),
    (
        "objc_retainAutoreleasedReturnValue",
        "declare ptr @objc_retainAutoreleasedReturnValue(ptr)",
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
    // M05: what `ObjC.exception_name` and `ObjC.exception_reason` ask of the caught object.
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
];

/// M05: the type information that a landing pad names to catch every Objective-C object, as
/// clang's `@catch (id e)` (`struct _objc_typeinfo`).
const EHTYPE_ID: &str = "@OBJC_EHTYPE_id = external global { ptr, ptr, ptr }";
/// M05: the runtime name of the class that `ObjC.exception_name` and `ObjC.exception_reason`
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
    /// The constant NSStrings of `ObjC.literal`, numbered in the order of their first use, by
    /// their UTF-16 code units (M02).
    cfstrings: BTreeMap<Vec<u16>, usize>,
    /// The helpers of the exception boundaries (M05): the number of each shape of call, by the
    /// text of its definition before and after the name, numbered in the order of first use.
    boundaries: BTreeMap<(String, String), usize>,
    /// Some code reads the name or the reason of a caught exception (M05).
    exception_text: bool,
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
}

/// The one declaration of `objc_msgSend`, as clang writes it (M02 D11).
const MSG_SEND_DECLARE: &str = "declare ptr @objc_msgSend(ptr, ptr, ...)";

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
        let returned = if call.retain_plain {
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

    /// M05: the body of `ObjC.exception_name` (`reason` false) and `ObjC.exception_reason`: the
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

    /// The body of `ObjC.with_autorelease_pool f` (M10): a pool around `f ()`. A pool is a LIFO
    /// of one thread, and a tzroutine that waits may go on on another thread, so where code can
    /// run on a tzroutine of the scheduler the thread is kept from before the push to after the
    /// pop (the pop on another thread aborts in libobjc). The closure is dropped before the pop:
    /// what the `dealloc` of a captured object autoreleases goes into this pool.
    pub(super) fn objc_with_autorelease_pool(&mut self, ty: &Type) -> String {
        let Type::Function(parameters, _) = ty else {
            unreachable!("builtin has function type")
        };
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
        let (value, _) = self.apply_value("%arg0", &parameters[0], Some((&Type::Unit, "0")), true);
        self.drop_value(&parameters[0], "%arg0");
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
            _ => unreachable!("not a function of the module ObjC"),
        }
    }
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
