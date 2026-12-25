//! `tsuzuri bindgen --objc` (M07): the generator over hand-written JSON ASTs and symbol graphs,
//! without running Clang (the CLI checks at the end run Clang only on a macOS host). Each AST
//! element has the shape Clang writes; the expected declarations follow from the Objective-C
//! declarations and the ticket's spec by hand.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};
use tsuzuri::bindgen::{BindgenCommand, MARKER, TRUSTED_NOTE, parse_command};
use tsuzuri::bindgen_objc::{
    Function, Link, Model, ModelBuilder, ObjcGenError, ObjcGenerated, ObjcHeaderInfo, Position,
    Source, SourceFiles, header_source, objc_snake_case, plan, render, selector_name,
};
use tsuzuri::bindgen_objc_input::{
    Availability, SplitError, Splitter, SwiftAttr, optional_members, swift_attr_at,
    symbol_graph_availability,
};

const OBJC: &str = "/SDK/usr/include/objc/NSObject.h";
const FOUNDATION: &str = "/SDK/System/Library/Frameworks/Foundation.framework/Headers/NSString.h";
const MACROS: &str = "/SDK/System/Library/Frameworks/Foundation.framework/Headers/NSObjCRuntime.h";
const FIXTURE: &str = "/F/Fixture.framework/Headers/Fixture.h";

const OBJC_TEXT: &str = "@protocol NSObject\n- (BOOL)isEqual:(id)object;\n- (NSString *)description;\n@optional\n- (NSString *)debugDescription;\n@end\n\n@interface NSObject <NSObject>\n+ (instancetype)alloc;\n- (instancetype)init;\n+ (NSString *)description;\n- (void)dealloc;\n- (instancetype)retain;\n- (Class)class;\n+ (Class)class;\n@end\n";
const MACROS_TEXT: &str = "#define NS_SWIFT_UI_ACTOR __attribute__((swift_attr(\"@MainActor\")))\n#define NS_SWIFT_SENDABLE __attribute__((swift_attr(\"@Sendable\")))\n#define NS_ASSUMED __attribute__((swift_attr(\"@_nonSendable(_assumed)\")))\n";
const FIXTURE_TEXT: &str = "@protocol TzWindowDelegate <NSObject>\n- (void)windowWillClose:(id)sender;\n// @optional in a comment does not count\n@optional\n- (void)windowDidMove:(id)sender;\n@end\n\n@protocol TzUnknown\n#if TZ_FLAG\n- (void)maybe;\n#endif\n@end\n";

fn offset(text: &str, needle: &str) -> usize {
    text.find(needle)
        .unwrap_or_else(|| panic!("'{needle}' is not in the text"))
}

struct Files(BTreeMap<String, Rc<[u8]>>);

impl SourceFiles for Files {
    fn read(&mut self, path: &str) -> Option<Rc<[u8]>> {
        self.0.get(path).cloned()
    }
}

fn files() -> Files {
    Files(
        [
            (OBJC, OBJC_TEXT),
            (MACROS, MACROS_TEXT),
            (FIXTURE, FIXTURE_TEXT),
        ]
        .into_iter()
        .map(|(path, text)| (path.to_owned(), Rc::from(text.as_bytes())))
        .collect(),
    )
}

/// A bare location; `file` only where Clang writes it (when it differs from the last one).
fn at(file: Option<&str>, offset: usize, length: usize) -> Value {
    let mut location = json!({ "offset": offset, "line": 1, "col": 1, "tokLen": length });
    if let Some(file) = file {
        location["file"] = json!(file);
    }
    location
}

fn range(begin: usize, end: usize) -> Value {
    json!({ "begin": { "offset": begin }, "end": { "offset": end } })
}

fn parameter(ty: &str) -> Value {
    json!({ "kind": "ParmVarDecl", "loc": { "offset": 0 }, "name": "value", "type": { "qualType": ty } })
}

fn method(selector: &str, instance: bool, result: &str, parameters: &[&str]) -> Value {
    method_at(0, selector, instance, result, parameters)
}

fn method_at(
    offset: usize,
    selector: &str,
    instance: bool,
    result: &str,
    parameters: &[&str],
) -> Value {
    json!({
        "kind": "ObjCMethodDecl",
        "loc": { "offset": offset, "tokLen": 1 },
        "range": range(offset, offset + 1),
        "name": selector,
        "mangledName": format!("{}[X {selector}]", if instance { '-' } else { '+' }),
        "returnType": { "qualType": result },
        "instance": instance,
        "inner": parameters.iter().map(|ty| parameter(ty)).collect::<Vec<_>>(),
    })
}

fn with(mut node: Value, key: &str, value: Value) -> Value {
    node[key] = value;
    node
}

fn attributes(mut node: Value, kinds: &[Value]) -> Value {
    let mut inner = node["inner"].as_array().cloned().unwrap_or_default();
    inner.extend(kinds.iter().cloned());
    node["inner"] = json!(inner);
    node
}

fn implicit(mut node: Value) -> Value {
    node["isImplicit"] = json!(true);
    node
}

/// An `@interface` definition: its range ends after the name (at `@end`).
fn interface(
    name: &str,
    base: Option<&str>,
    file: Option<&str>,
    at_offset: usize,
    inner: Vec<Value>,
) -> Value {
    json!({
        "kind": "ObjCInterfaceDecl",
        "loc": at(file, at_offset, name.len()),
        "range": range(at_offset.saturating_sub(11), at_offset + 200),
        "name": name,
        "mangledName": format!("_OBJC_CLASS_$_{name}"),
        "super": base.map_or(json!({ "id": "0x0" }), |base| json!({ "kind": "ObjCInterfaceDecl", "name": base })),
        "implementation": { "id": "0x0" },
        "inner": inner,
    })
}

/// `@class Name;`: the range ends at the name.
fn forward_class(
    name: &str,
    base: Option<&str>,
    file: Option<&str>,
    at_offset: usize,
    inner: Vec<Value>,
) -> Value {
    let mut node = interface(name, base, file, at_offset, inner);
    node["range"] = range(at_offset.saturating_sub(7), at_offset);
    node["previousDecl"] = json!("0x1");
    node
}

fn protocol(
    name: &str,
    bases: &[&str],
    file: Option<&str>,
    at_offset: usize,
    inner: Vec<Value>,
) -> Value {
    json!({
        "kind": "ObjCProtocolDecl",
        "loc": at(file, at_offset, name.len()),
        "range": range(at_offset.saturating_sub(10), at_offset + 200),
        "name": name,
        "protocols": bases.iter().map(|base| json!({ "kind": "ObjCProtocolDecl", "name": base })).collect::<Vec<_>>(),
        "inner": inner,
    })
}

fn category(name: &str, class: &str, inner: Vec<Value>) -> Value {
    json!({
        "kind": "ObjCCategoryDecl",
        "loc": { "offset": 900, "tokLen": name.len() },
        "range": range(890, 1100),
        "name": name,
        "interface": { "kind": "ObjCInterfaceDecl", "name": class },
        "inner": inner,
    })
}

/// A `swift_attr` spelled in the macros header and expanded in the current file (`back`).
fn swift_attr(spelling: &str, back: &str) -> Value {
    let begin = offset(MACROS_TEXT, &format!("swift_attr(\"{spelling}\")"));
    let end = begin + format!("swift_attr(\"{spelling}\")").len() - 1;
    json!({
        "kind": "SwiftAttrAttr",
        "range": {
            "begin": { "spellingLoc": { "offset": begin, "file": MACROS, "tokLen": 10 }, "expansionLoc": { "offset": 5, "file": back, "tokLen": 17 } },
            "end": { "spellingLoc": { "offset": end, "file": MACROS, "tokLen": 1 }, "expansionLoc": { "offset": 5, "file": back, "tokLen": 17 } },
        },
    })
}

fn property(name: &str, ty: &str) -> Value {
    json!({ "kind": "ObjCPropertyDecl", "loc": { "offset": 0 }, "name": name, "type": { "qualType": ty }, "readwrite": true })
}

fn function(name: &str, ty: &str, parameters: &[&str]) -> Value {
    json!({
        "kind": "FunctionDecl",
        "loc": { "offset": 1200, "tokLen": name.len() },
        "range": range(1190, 1220),
        "name": name,
        "mangledName": format!("_{name}"),
        "type": { "qualType": ty },
        "storageClass": "extern",
        "inner": parameters.iter().map(|ty| parameter(ty)).collect::<Vec<_>>(),
    })
}

fn variable(name: &str, ty: &str, external: bool) -> Value {
    let mut node = json!({
        "kind": "VarDecl",
        "loc": { "offset": 1300, "tokLen": name.len() },
        "range": range(1290, 1320),
        "name": name,
        "type": { "qualType": ty },
    });
    if external {
        node["storageClass"] = json!("extern");
    }
    node
}

fn record(tag: &str, fields: &[(&str, &str)]) -> Value {
    json!({
        "kind": "RecordDecl",
        "loc": { "offset": 1400, "tokLen": tag.len() },
        "range": range(1393, 1450),
        "name": tag,
        "tagUsed": "struct",
        "completeDefinition": true,
        "inner": fields.iter().map(|(name, ty)| json!({ "kind": "FieldDecl", "loc": { "offset": 1410 }, "name": name, "type": { "qualType": ty } })).collect::<Vec<_>>(),
    })
}

fn typedef(name: &str, ty: &str) -> Value {
    json!({ "kind": "TypedefDecl", "loc": { "offset": 1500, "tokLen": name.len() }, "range": range(1490, 1510), "name": name, "type": { "qualType": ty } })
}

fn enumeration(tag: &str, underlying: &str, constants: &[(&str, i64)]) -> Value {
    json!({
        "kind": "EnumDecl",
        "loc": { "offset": 1600, "tokLen": tag.len() },
        "range": range(1590, 1650),
        "name": tag,
        "fixedUnderlyingType": { "qualType": underlying },
        "inner": constants.iter().map(|(name, value)| json!({
            "kind": "EnumConstantDecl",
            "loc": { "offset": 1610 },
            "name": name,
            "type": { "qualType": underlying },
            "inner": [{ "kind": "ImplicitCastExpr", "inner": [{ "kind": "ConstantExpr", "value": value.to_string() }] }],
        })).collect::<Vec<_>>(),
    })
}

/// The SDK and fixture declarations most tests share.
fn fixture() -> Vec<Value> {
    let objc = OBJC_TEXT;
    let fx = FIXTURE_TEXT;
    vec![
        protocol(
            "NSObject",
            &[],
            Some(OBJC),
            offset(objc, "NSObject\n"),
            vec![
                method_at(
                    offset(objc, "- (BOOL)isEqual"),
                    "isEqual:",
                    true,
                    "BOOL",
                    &["id"],
                ),
                method_at(
                    offset(objc, "- (NSString *)description"),
                    "description",
                    true,
                    "NSString *",
                    &[],
                ),
                method_at(
                    offset(objc, "- (NSString *)debugDescription"),
                    "debugDescription",
                    true,
                    "NSString *",
                    &[],
                ),
            ],
        ),
        with(
            interface(
                "NSObject",
                None,
                None,
                offset(objc, "NSObject <NSObject>"),
                vec![
                    method("alloc", false, "instancetype", &[]),
                    method("init", true, "instancetype", &[]),
                    method("description", false, "NSString *", &[]),
                    method("dealloc", true, "void", &[]),
                    attributes(
                        method("retain", true, "instancetype", &[]),
                        &[json!({ "kind": "UnavailableAttr" })],
                    ),
                    method("class", true, "Class", &[]),
                    method("class", false, "Class", &[]),
                ],
            ),
            "protocols",
            json!([{ "kind": "ObjCProtocolDecl", "name": "NSObject" }]),
        ),
        // A forward declaration of a fixture class in Foundation is not its definition.
        forward_class(
            "TzWindow",
            Some("TzResponder"),
            Some(FOUNDATION),
            10,
            vec![],
        ),
        interface(
            "NSString",
            Some("NSObject"),
            None,
            40,
            vec![
                method("length", true, "NSUInteger", &[]),
                method(
                    "isEqualToString:",
                    true,
                    "BOOL",
                    &["NSString * _Nonnull __strong"],
                ),
                method(
                    "initWithUTF8String:",
                    true,
                    "instancetype _Nullable",
                    &["const char * _Nonnull"],
                ),
            ],
        ),
        interface("NSError", Some("NSObject"), None, 300, vec![]),
        protocol(
            "TzWindowDelegate",
            &["NSObject"],
            Some(FIXTURE),
            offset(fx, "TzWindowDelegate"),
            vec![
                method_at(
                    offset(fx, "- (void)windowWillClose"),
                    "windowWillClose:",
                    true,
                    "void",
                    &["id"],
                ),
                method_at(
                    offset(fx, "- (void)windowDidMove"),
                    "windowDidMove:",
                    true,
                    "void",
                    &["id"],
                ),
            ],
        ),
        protocol(
            "TzUnknown",
            &[],
            None,
            offset(fx, "TzUnknown"),
            vec![method_at(
                offset(fx, "- (void)maybe"),
                "maybe",
                true,
                "void",
                &[],
            )],
        ),
        interface(
            "TzResponder",
            Some("NSObject"),
            None,
            2000,
            vec![
                swift_attr("@MainActor", FIXTURE),
                method("becomeFirstResponder", true, "BOOL", &[]),
            ],
        ),
        with(
            interface(
                "TzWindow",
                Some("TzResponder"),
                None,
                2100,
                vec![
                    method("close", true, "void", &[]),
                    method(
                        "initWithContentRect:styleMask:",
                        true,
                        "instancetype _Nullable",
                        &["TzRect", "TzStyle"],
                    ),
                    method("init", true, "instancetype", &[]),
                    method("orderFront:", true, "void", &["id _Nullable __strong"]),
                    method("delegate", true, "id<TzWindowDelegate> _Nullable", &[]),
                    method("frame", true, "TzRect", &[]),
                    method("windowNumberAtPoint:", false, "NSInteger", &["TzPoint"]),
                    attributes(
                        method("copyTitle", true, "NSString * _Nonnull", &[]),
                        &[json!({ "kind": "NSReturnsNotRetainedAttr" })],
                    ),
                    attributes(
                        method("newTab", true, "TzWindow * _Nonnull", &[]),
                        &[json!({ "kind": "NSReturnsRetainedAttr", "implicit": true })],
                    ),
                    with(
                        method("log:", true, "void", &["NSString * _Nonnull __strong"]),
                        "variadic",
                        json!(true),
                    ),
                    method(
                        "URLForDirectory:",
                        true,
                        "NSString * _Nonnull",
                        &["NSInteger"],
                    ),
                    method("isHTTPS", true, "BOOL", &[]),
                    method("setHTTPSEnabled:", true, "void", &["BOOL"]),
                    method(
                        "runWithCompletion:",
                        false,
                        "void",
                        &["void (^ _Nonnull __strong)(BOOL)"],
                    ),
                    method(
                        "enumerateRects:",
                        true,
                        "void",
                        &["void (^ _Nonnull __strong)(TzRect, BOOL *)"],
                    ),
                    method(
                        "writeTo:error:",
                        true,
                        "BOOL",
                        &[
                            "NSString * _Nonnull __strong",
                            "NSError *__autoreleasing  _Nullable * _Nullable",
                        ],
                    ),
                    method(
                        "readStrong:",
                        true,
                        "BOOL",
                        &["NSError *__strong  _Nullable * _Nullable"],
                    ),
                    method("useName:", true, "void", &["const char * _Nonnull"]),
                    method("cName", true, "const char * _Nonnull", &[]),
                    method("characters:", true, "void", &["unichar * _Nonnull"]),
                    method("description", true, "NSString * _Nonnull", &[]),
                    method("ghost", true, "TzGhost * _Nonnull", &[]),
                    property("title", "NSString * _Nonnull"),
                    implicit(method("title", true, "NSString * _Nonnull", &[])),
                    implicit(method("setTitle:", true, "void", &["NSString * _Nonnull"])),
                ],
            ),
            "protocols",
            json!([{ "kind": "ObjCProtocolDecl", "name": "TzWindowDelegate" }]),
        ),
        // A forward declaration after the definition carries inherited attributes only.
        forward_class(
            "TzWindow",
            Some("TzResponder"),
            None,
            2400,
            vec![json!({ "kind": "SwiftAttrAttr", "inherited": true })],
        ),
        forward_class("TzGhost", None, None, 2450, vec![]),
        category(
            "TzExtras",
            "TzWindow",
            vec![method(
                "miniaturize:",
                true,
                "void",
                &["id _Nullable __strong"],
            )],
        ),
        category(
            "TzDrawing",
            "NSString",
            vec![method("drawAtX:", true, "void", &["double"])],
        ),
        interface(
            "TzValue",
            Some("NSObject"),
            None,
            2500,
            vec![swift_attr("@Sendable", FIXTURE)],
        ),
        interface(
            "TzNumber",
            Some("TzValue"),
            None,
            2600,
            vec![swift_attr("@Sendable", FIXTURE)],
        ),
        interface("TzMutableValue", Some("TzValue"), None, 2700, vec![]),
        interface(
            "TzAssumed",
            Some("NSObject"),
            None,
            2800,
            vec![
                swift_attr("@Sendable", FIXTURE),
                swift_attr("@_nonSendable(_assumed)", FIXTURE),
            ],
        ),
        interface(
            "TzBoth",
            Some("NSObject"),
            None,
            2850,
            vec![
                swift_attr("@Sendable", FIXTURE),
                swift_attr("@MainActor", FIXTURE),
            ],
        ),
        interface(
            "TzNew",
            Some("NSObject"),
            None,
            2900,
            vec![method("ping", true, "void", &[])],
        ),
        record("TzPoint", &[("x", "double"), ("y", "double")]),
        typedef("TzPoint", "struct TzPoint"),
        record("TzSize", &[("width", "CGFloat"), ("height", "CGFloat")]),
        record(
            "TzRect",
            &[("origin", "TzPoint"), ("size", "struct TzSize")],
        ),
        typedef("TzRect", "struct TzRect"),
        enumeration(
            "TzStyle",
            "NSUInteger",
            &[("TzStyleTitled", 1), ("TzStyleClosable", 2)],
        ),
        typedef("TzStyle", "enum TzStyle"),
        attributes(
            json!({ "kind": "RecordDecl", "loc": { "offset": 3000, "tokLen": 7 }, "range": range(2990, 3000), "name": "__TzRef", "tagUsed": "struct" }),
            &[json!({ "kind": "ObjCBridgeAttr" })],
        ),
        typedef("TzRefRef", "const struct __TzRef *"),
        attributes(
            function("TzRefCreate", "TzRefRef  _Nonnull (void)", &[]),
            &[json!({ "kind": "CFReturnsRetainedAttr" })],
        ),
        function(
            "TzRefGetCount",
            "long (TzRefRef  _Nonnull)",
            &["TzRefRef  _Nonnull"],
        ),
        function(
            "TzMakeRect",
            "TzRect (double, double)",
            &["double", "double"],
        ),
        function(
            "TzCheck",
            "BOOL (id  _Nullable __strong)",
            &["id  _Nullable __strong"],
        ),
        with(
            function("TzLog", "void (const char *, ...)", &["const char *"]),
            "variadic",
            json!(true),
        ),
        attributes(
            function("TzCopyName", "NSString * _Nonnull (void)", &[]),
            &[json!({ "kind": "NSReturnsRetainedAttr" })],
        ),
        variable(
            "TzWindowDidCloseNotification",
            "NSString *const  _Nonnull __strong",
            true,
        ),
        variable("TzCounter", "long", true),
        json!({ "kind": "RecordDecl", "loc": { "offset": 3100, "tokLen": 10 }, "range": range(3090, 3100), "name": "fx_queue_s", "tagUsed": "struct" }),
        variable("_fx_main_queue", "struct fx_queue_s", true),
    ]
}

fn translation_unit(elements: &[Value]) -> String {
    serde_json::to_string(&json!({
        "id": "0x1",
        "kind": "TranslationUnitDecl",
        "loc": {},
        "range": { "begin": {}, "end": {} },
        "inner": elements,
    }))
    .unwrap()
}

/// Streams the translation unit through the splitter into the model, as the driver does.
fn build(elements: &[Value]) -> Model {
    let text = translation_unit(elements);
    let mut builder = ModelBuilder::new();
    let mut sources = files();
    let mut splitter = Splitter::new();
    splitter
        .push(text.as_bytes(), &mut |element| {
            let value: Value = serde_json::from_slice(element).expect("an element is JSON");
            builder
                .add(&value, &mut sources)
                .expect("a readable element");
            Ok(())
        })
        .unwrap();
    splitter.finish().unwrap();
    builder.finish()
}

fn info() -> ObjcHeaderInfo<'static> {
    ObjcHeaderInfo {
        sdk: "macosx27.2 (26B118)",
        clang_version: "Apple clang version 21.0.0 (clang-2100.4.1.1)",
        target: "arm64-apple-macosx12.0",
        api_name: "api.txt",
        api_sha256: "00",
        min_version: (12, 0, 0),
    }
}

fn generate_with(
    model: &Model,
    api: &str,
    availability: &BTreeMap<String, Availability>,
) -> ObjcGenerated {
    let planned = plan(model, api).unwrap_or_else(|error| panic!("{error:?}"));
    render(model, &planned, availability, &info())
}

fn generate(api: &str) -> ObjcGenerated {
    generate_with(&build(&fixture()), api, &BTreeMap::new())
}

/// The declaration in `file` that starts with `head` (up to the blank line after it).
fn block(generated: &ObjcGenerated, file: &str, head: &str) -> String {
    let text = generated.files.get(file).unwrap_or_else(|| {
        panic!(
            "no {file} in {:?}",
            generated.files.keys().collect::<Vec<_>>()
        )
    });
    let start = text
        .find(head)
        .unwrap_or_else(|| panic!("no '{head}' in {file}:\n{text}"));
    let rest = &text[start..];
    rest[..rest.find("\n\n").unwrap_or(rest.len())]
        .trim_end()
        .to_owned()
}

// ---------------------------------------------------------------------------
// Input: the stream, locations, the symbol graph, spellings

#[test]
fn splits_the_translation_unit_stream() {
    let elements = vec![
        json!({ "kind": "TypedefDecl", "name": "braces } { ] [", "loc": {} }),
        json!({ "kind": "VarDecl", "name": "quote \" and \\ backslash", "inner": [[1, [2, {"a": "}"}]]] }),
        json!({ "kind": "EmptyDecl", "unicode": "é漢字" }),
    ];
    let text = translation_unit(&elements);
    let whole = |chunk: usize| {
        let mut splitter = Splitter::new();
        let mut found = Vec::new();
        for piece in text.as_bytes().chunks(chunk) {
            splitter
                .push(piece, &mut |element| {
                    found.push(serde_json::from_slice::<Value>(element).unwrap());
                    Ok(())
                })
                .unwrap();
        }
        splitter.finish().unwrap();
        found
    };
    for chunk in [1, 2, 3, 7, 64, text.len()] {
        assert_eq!(whole(chunk), elements, "chunks of {chunk} bytes");
    }
    // The keys of the root may come in any order; only `inner` is split.
    let reordered = format!(
        "{{\"inner\":[{}],\"kind\":\"TranslationUnitDecl\",\"id\":\"0x1\"}}",
        elements
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut splitter = Splitter::new();
    let mut count = 0;
    splitter
        .push(reordered.as_bytes(), &mut |_| {
            count += 1;
            Ok(())
        })
        .unwrap();
    splitter.finish().unwrap();
    assert_eq!(count, 3);
}

#[test]
fn tracks_elided_files_across_skipped_nodes() {
    // The first element is not read, but its child names AppKit's header; the class after it
    // writes no `file`, so it is in that header.
    let skipped = json!({
        "kind": "LinkageSpecDecl",
        "loc": { "offset": 1 },
        "inner": [{ "kind": "EmptyDecl", "loc": { "offset": 2, "file": "/SDK/System/Library/Frameworks/AppKit.framework/Headers/NSView.h" } }],
    });
    let mut elements = vec![interface("NSObject", None, Some(OBJC), 5, vec![]), skipped];
    elements.push(interface("NSView", Some("NSObject"), None, 30, vec![]));
    let model = build(&elements);
    assert_eq!(model.classes["NSView"].source.module, "AppKit");
    assert_eq!(
        model.classes["NSView"].source.link,
        Link::Framework("AppKit".into())
    );
    assert_eq!(model.classes["NSObject"].source.module, "Foundation");
    assert_eq!(
        model.classes["NSObject"].source.link,
        Link::Library("objc".into())
    );
    // The swift_attr's spelling switches to the macros header; its expansion switches back.
    let model = build(&fixture());
    assert_eq!(&*model.classes["TzNumber"].position.file, FIXTURE);
    assert_eq!(model.classes["TzWindow"].source.module, "Fixture");
}

#[test]
fn reads_header_paths() {
    let source = |path: &str| header_source(path).map(|source| (source.module, source.link));
    assert_eq!(
        source("/S/System/Library/Frameworks/AppKit.framework/Versions/C/Headers/NSWindow.h"),
        Some(("AppKit".into(), Link::Framework("AppKit".into())))
    );
    assert_eq!(
        source(
            "/S/System/Library/Frameworks/ApplicationServices.framework/Frameworks/HIServices.framework/Headers/X.h"
        ),
        Some((
            "HIServices".into(),
            Link::Framework("ApplicationServices".into())
        ))
    );
    assert_eq!(
        source("/S/usr/include/dispatch/queue.h"),
        Some(("Dispatch".into(), Link::None))
    );
    assert_eq!(source("/S/usr/include/MacTypes.h"), None);
    assert_eq!(
        source("/S/System/Library/Frameworks/AppKit.framework/PrivateHeaders/X.h"),
        None
    );
    // A module named like a reserved std module gets `_`.
    assert_eq!(
        source("/S/Library/Frameworks/Json.framework/Headers/Json.h")
            .unwrap()
            .0,
        "Json_"
    );
}

#[test]
fn rejects_truncated_streams() {
    let text = translation_unit(&fixture());
    for length in 0..text.len() {
        let mut splitter = Splitter::new();
        let pushed = splitter.push(&text.as_bytes()[..length], &mut |element| {
            serde_json::from_slice::<Value>(element)
                .map(|_| ())
                .map_err(|error| SplitError::Malformed(error.to_string()))
        });
        assert!(
            pushed.is_err() || splitter.finish().is_err(),
            "a stream cut at {length} of {} bytes was accepted",
            text.len()
        );
    }
    let mut splitter = Splitter::new();
    assert!(splitter.push(b"[1, 2]", &mut |_| Ok(())).is_err());
    let mut splitter = Splitter::new();
    assert!(splitter.push(br#"{"inner":[1]}"#, &mut |_| Ok(())).is_err());
    let mut splitter = Splitter::new();
    assert!(
        splitter
            .push(br#"{"inner":[]} x"#, &mut |_| Ok(()))
            .is_err()
    );
    for broken in [&b"{"[..], b"{\"symbols\": 3}", b"{\"symbols\": [{}]}", b"{\"symbols\": [{\"identifier\": {\"precise\": \"c:@F@f\"}, \"availability\": [{\"domain\": \"macos\", \"introduced\": {\"major\": \"x\"}}]}]}"] {
        assert!(symbol_graph_availability(broken).is_err(), "{}", String::from_utf8_lossy(broken));
    }
}

#[test]
fn reads_symbol_graph_availability() {
    let graph = json!({
        "symbols": [
            { "identifier": { "precise": "c:objc(cs)NSComboButton" }, "availability": [{ "domain": "macos", "introduced": { "major": 13, "minor": 0, "patch": 0 } }] },
            { "identifier": { "precise": "c:objc(cs)NSResponder" } },
            { "identifier": { "precise": "c:objc(cs)NSWindow(py)title" }, "availability": [{ "domain": "macos", "introduced": { "major": 10, "minor": 0 }, "deprecated": { "major": 14, "minor": 2 } }] },
            { "identifier": { "precise": "c:objc(cs)NSApplication(cpy)sharedApplication" }, "availability": [{ "domain": "swift", "isUnconditionallyUnavailable": true }] },
            { "identifier": { "precise": "c:@F@Gone" }, "availability": [{ "domain": "macos", "isUnconditionallyUnavailable": true }, { "domain": "ios", "introduced": { "major": 2 } }] },
        ]
    });
    let table = symbol_graph_availability(graph.to_string().as_bytes()).unwrap();
    assert_eq!(
        table["c:objc(cs)NSComboButton"].introduced,
        Some((13, 0, 0))
    );
    assert!(!table.contains_key("c:objc(cs)NSResponder"));
    assert_eq!(
        table["c:objc(cs)NSWindow(py)title"].deprecated,
        Some((14, 2, 0))
    );
    // `swift` only: no macOS entry.
    assert!(!table.contains_key("c:objc(cs)NSApplication(cpy)sharedApplication"));
    assert_eq!(
        table["c:@F@Gone"],
        Availability {
            unavailable: true,
            ..Availability::default()
        }
    );
}

#[test]
fn reads_swift_attr_spelling() {
    let text = MACROS_TEXT.as_bytes();
    let span = |spelling: &str| {
        let begin = offset(MACROS_TEXT, spelling);
        (begin, begin + spelling.len())
    };
    let (begin, end) = span("swift_attr(\"@MainActor\")");
    assert_eq!(swift_attr_at(text, begin, end), Some(SwiftAttr::MainActor));
    let (begin, end) = span("swift_attr(\"@Sendable\")");
    assert_eq!(swift_attr_at(text, begin, end), Some(SwiftAttr::Sendable));
    let (begin, end) = span("swift_attr(\"@_nonSendable(_assumed)\")");
    assert_eq!(swift_attr_at(text, begin, end), None);
    assert_eq!(
        swift_attr_at(b"__swift_attr__ ( \"@MainActor\" )", 0, 31),
        Some(SwiftAttr::MainActor)
    );
    // `NS_SWIFT_UI_ACTOR` of the macOS 15 SDK and earlier.
    assert_eq!(
        swift_attr_at(b"swift_attr(\"@UIActor\")", 0, 22),
        Some(SwiftAttr::MainActor)
    );
    // Out of the text, cut short, or not the attribute.
    assert_eq!(swift_attr_at(text, text.len() - 2, text.len() + 5), None);
    assert_eq!(swift_attr_at(text, begin, end - 1), None);
    assert_eq!(swift_attr_at(b"<scratch space>", 0, 15), None);
}

#[test]
fn optional_members_follow_the_last_marker() {
    let text = FIXTURE_TEXT.as_bytes();
    let start = offset(FIXTURE_TEXT, "TzWindowDelegate");
    let members = [
        offset(FIXTURE_TEXT, "- (void)windowWillClose"),
        offset(FIXTURE_TEXT, "- (void)windowDidMove"),
    ];
    assert_eq!(
        optional_members(text, start, &members),
        Some(vec![false, true])
    );
    // Out of order is fine; a member before the start is not.
    assert_eq!(
        optional_members(text, start, &[members[1], members[0]]),
        Some(vec![true, false])
    );
    assert_eq!(optional_members(text, members[1], &[members[0]]), None);
    // A preprocessor line other than #pragma.
    let unknown = offset(FIXTURE_TEXT, "TzUnknown");
    assert_eq!(
        optional_members(text, unknown, &[offset(FIXTURE_TEXT, "- (void)maybe")]),
        None
    );
    // #pragma (also `# pragma`), strings, and block comments are skipped.
    let pragma = "@protocol P\n#pragma mark - one\n# pragma mark two\n- (void)a;\n/* @optional */ @optional \"@required\"\n- (void)b;\n@required\n- (void)c;\n@end\n";
    let at = |needle: &str| offset(pragma, needle);
    assert_eq!(
        optional_members(
            pragma.as_bytes(),
            at("P\n"),
            &[at("- (void)a"), at("- (void)b"), at("- (void)c")]
        ),
        Some(vec![false, true, false])
    );
}

// ---------------------------------------------------------------------------
// The list and its closure

#[test]
fn listed_class_brings_bodyless_references() {
    let generated = generate("TzWindow\n");
    let fixture = &generated.files["Fixture.tz"];
    let foundation = &generated.files["Foundation.tz"];
    // The base chain to the root, without bodies, in the framework of each class.
    assert!(
        fixture.contains("\nextern class main TzResponder : Foundation.NSObject\n"),
        "{fixture}"
    );
    assert!(
        foundation.contains("\nextern class NSObject : ObjC.Object\n"),
        "{foundation}"
    );
    // Classes and protocols that the signatures name, without bodies.
    assert!(
        foundation.contains("\nextern class NSString : NSObject\n"),
        "{foundation}"
    );
    assert!(
        foundation.contains("\nextern class NSError : NSObject\n"),
        "{foundation}"
    );
    assert!(
        foundation.contains("\nextern \"NSObject\" protocol NSObjectProtocol\n"),
        "{foundation}"
    );
    assert!(
        fixture.contains("\nextern protocol TzWindowDelegate : Foundation.NSObjectProtocol\n"),
        "{fixture}"
    );
    // Types with definitions, and the constants of the enum.
    assert!(
        fixture.contains("@c_layout\nrecord TzRect { origin: TzPoint, size: TzSize }"),
        "{fixture}"
    );
    assert!(
        fixture.contains("@c_layout\nrecord TzPoint { x: f64, y: f64 }"),
        "{fixture}"
    );
    assert!(
        fixture.contains("@c_layout\nrecord TzSize { width: f64, height: f64 }"),
        "{fixture}"
    );
    assert!(fixture.contains("\ntype TzStyle = i64u\n"), "{fixture}");
    assert!(
        fixture.contains("\nconst TzStyleClosable: i64u = 2\nconst TzStyleTitled: i64u = 1\n"),
        "{fixture}"
    );
    // Nothing else of the fixture.
    assert!(
        !fixture.contains("TzValue") && !fixture.contains("TzMakeRect"),
        "{fixture}"
    );
    assert_eq!(generated.files.len(), 2);
}

#[test]
fn member_entries_select_one_member() {
    let generated = generate("-[TzWindow close]\ncatch -[TzWindow frame]\n+[NSObject alloc]\n");
    assert_eq!(
        block(&generated, "Fixture.tz", "extern class main TzWindow"),
        "extern class main TzWindow : TzResponder {\n    close :: unit -> unit\n    frame :: unit -> Result<TzRect, ObjC.Exception>\n}"
    );
    assert_eq!(
        block(&generated, "Foundation.tz", "extern class NSObject"),
        "extern class NSObject : ObjC.Object {\n    class alloc :: unit -> Maybe<Self>\n}"
    );
}

#[test]
fn categories_and_wildcards() {
    let generated = generate("NSString(TzDrawing)\nTzStyle*\n");
    assert_eq!(
        block(&generated, "Fixture.tz", "extern category TzDrawing"),
        "extern category TzDrawing : Foundation.NSString {\n    \"drawAtX:\" draw_at_x :: f64 -> unit\n}"
    );
    let fixture = &generated.files["Fixture.tz"];
    // M24 D1: a category takes no `@link`, so its file says how to link its framework.
    assert_eq!(
        fixture.lines().nth(6),
        Some(
            "// link: extern category takes no @link; when the program reaches no extern class of Fixture, build with --framework Fixture or [native] frameworks = [\"Fixture\"]"
        ),
        "{fixture}"
    );
    assert!(
        fixture.contains("const TzStyleClosable: i64u = 2\nconst TzStyleTitled: i64u = 1\n"),
        "{fixture}"
    );
    // A prefix lists the constants only, not their enum's alias.
    assert!(!fixture.contains("type TzStyle"), "{fixture}");
    assert!(generated.files["Foundation.tz"].contains("\nextern class NSString : NSObject\n"));
    // `Class(*)` lists every category of the class in the frameworks read.
    let all = generate("NSString(*)\n");
    assert!(all.files["Fixture.tz"].contains("extern category TzDrawing"));
    // A category in its class's module is part of the class's body.
    let merged = generate("TzWindow\nTzWindow(TzExtras)\n");
    assert!(
        !merged.files["Fixture.tz"].contains("extern category"),
        "{}",
        merged.files["Fixture.tz"]
    );
    assert!(
        merged.files["Fixture.tz"]
            .contains("    \"miniaturize:\" miniaturize :: Maybe<ref ObjC.Object> -> unit\n")
    );
}

#[test]
fn unknown_names_are_e2000() {
    let model = build(&fixture());
    for (api, needle) in [
        ("NSNothing\n", "'NSNothing'"),
        ("TzWindowDelegate\n", "write '@protocol TzWindowDelegate'"),
        ("TzWindow\nTzWindow\n", "listed twice"),
        ("-[TzWindow]\n", "is not an API name"),
        ("-[TzWindow fly]\n", "member"),
        ("NSString(Nope)\n", "category"),
        ("@protocol Nope\n", "protocol"),
        ("Nope*\n", "starting with 'Nope'"),
        ("catch TzWindow\n", "C function"),
        ("# only a comment\n\n", "no entries"),
        ("size_t\n", "'size_t'"),
    ] {
        match plan(&model, api) {
            Err(ObjcGenError::UnknownApi(message)) => {
                assert!(message.contains(needle), "{api:?}: {message}")
            }
            other => panic!("{api:?}: {other:?}"),
        }
    }
}

#[test]
fn closure_limit_is_e1017() {
    let mut model = Model::default();
    let source = Source {
        module: "Many".into(),
        link: Link::Framework("Many".into()),
        directory: "/F/Many.framework/Headers/".into(),
        product: "Many".into(),
    };
    for index in 0..=tsuzuri::bindgen_objc::MAX_API_CLOSURE {
        let name = format!("ManyFunction{index}");
        model.functions.insert(
            name.clone(),
            Function {
                name,
                source: source.clone(),
                position: Position {
                    file: Rc::from(""),
                    offset: 0,
                    length: 0,
                },
                result: "void".into(),
                parameters: Vec::new(),
                variadic: false,
                prototype: true,
                ownership: None,
                cf_returns_retained: false,
                inline: false,
                static_storage: false,
                asm_label: false,
                unavailable: false,
                consumed: false,
            },
        );
    }
    match plan(&model, "ManyFunction*\n") {
        Err(ObjcGenError::ApiLimit(message)) => assert!(message.contains("65536"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert!(plan(&model, "ManyFunction1\n").is_ok());
}

#[test]
fn forward_declarations_are_not_definitions() {
    let model = build(&fixture());
    let window = &model.classes["TzWindow"];
    // The definition's module, members, and protocols, not the forward declarations'.
    assert_eq!(window.source.module, "Fixture");
    assert_eq!(window.protocols, vec!["TzWindowDelegate".to_owned()]);
    assert!(
        !window.main_actor,
        "an inherited attribute of a forward declaration is not the class's"
    );
    assert!(window.methods.iter().any(|m| m.selector == "close"));
    // A class that is only forward-declared has no definition, and members that name it are skipped.
    assert!(!model.classes.contains_key("TzGhost"));
    let generated = generate("TzWindow\n");
    assert!(generated.files["Fixture.tz"].contains(
        "    // skipped ghost: class 'TzGhost' has no definition in the frameworks read\n"
    ));
}

// ---------------------------------------------------------------------------
// Names and mapping

#[test]
fn maps_a_class_with_members() {
    let generated = generate("TzWindow\n");
    let expected = [
        "extern class main TzWindow : TzResponder with TzWindowDelegate {",
        "    class \"runWithCompletion:\" run_with_completion :: ref ObjC.Block<(bool -> unit)> -> unit",
        "    class \"windowNumberAtPoint:\" window_number_at_point :: TzPoint -> i64",
        "    \"URLForDirectory:\" url_for_directory :: i64 -> Foundation.NSString",
        "    // skipped cName: C string result",
        "    // skipped characters:: pointer without a length",
        "    close :: unit -> unit",
        "    @returns_not_retained \"copyTitle\" copy_title :: unit -> Foundation.NSString",
        "    delegate :: unit -> Maybe<TzWindowDelegate>",
        "    \"description\" description_2 :: unit -> Foundation.NSString",
        "    // skipped enumerateRects:: struct by value in a block",
        "    frame :: unit -> TzRect",
        "    // skipped ghost: class 'TzGhost' has no definition in the frameworks read",
        "    init :: unit -> Maybe<Self>",
        "    \"initWithContentRect:styleMask:\" init_with_content_rect_style_mask :: TzRect -> TzStyle -> Maybe<Self>",
        "    \"isHTTPS\" is_https :: unit -> bool",
        "    // skipped log:: variadic method",
        "    \"miniaturize:\" miniaturize :: Maybe<ref ObjC.Object> -> unit",
        "    \"newTab\" new_tab :: unit -> TzWindow",
        "    \"orderFront:\" order_front :: Maybe<ref ObjC.Object> -> unit",
        "    // skipped readStrong:: strong object out-parameter",
        "    \"setHTTPSEnabled:\" set_https_enabled :: bool -> unit",
        "    \"setTitle:\" set_title :: ref Foundation.NSString -> unit",
        "    title :: unit -> Foundation.NSString",
        "    \"useName:\" use_name :: ref ZUtf8String -> unit",
        "    \"windowWillClose:\" window_will_close :: Maybe<ref ObjC.Object> -> unit",
        "    \"writeTo:error:\" write_to_error :: ref Foundation.NSString -> ref mut Maybe<Foundation.NSError> -> bool",
        "}",
    ]
    .join("\n");
    assert_eq!(
        block(&generated, "Fixture.tz", "extern class main TzWindow"),
        expected
    );
    // No `@trusted`, and every file has the notes of spec 8.
    for text in generated.files.values() {
        assert!(
            !text
                .lines()
                .any(|line| line.trim_start().starts_with("@trusted"))
        );
        let head: Vec<&str> = text.lines().take(6).collect();
        assert_eq!(
            head,
            [
                MARKER,
                "// sdk: macosx27.2 (26B118)",
                "// clang: Apple clang version 21.0.0 (clang-2100.4.1.1)",
                "// target: arm64-apple-macosx12.0",
                "// api: api.txt sha256=00",
                TRUSTED_NOTE,
            ]
        );
    }
    // M24: each class carries the `@link` of its framework (libobjc's NSObject, `@link("objc")`),
    // and no file without a category has a `// link:` note.
    assert!(
        generated.files["Fixture.tz"]
            .contains("\n@link(framework = \"Fixture\")\nextern class main TzWindow : TzResponder"),
        "{}",
        generated.files["Fixture.tz"]
    );
    let foundation = &generated.files["Foundation.tz"];
    assert!(
        foundation.contains("\n@link(\"objc\")\nextern class NSObject : ObjC.Object"),
        "{foundation}"
    );
    assert!(
        foundation
            .contains("\n@link(framework = \"Foundation\")\nextern class NSString : NSObject"),
        "{foundation}"
    );
    for text in generated.files.values() {
        assert!(!text.contains("// link:"), "{text}");
    }
}

#[test]
fn nullability_follows_the_annotations() {
    let generated = generate("NSString\nTzWindow\n");
    let string = block(&generated, "Foundation.tz", "extern class NSString");
    // `_Nonnull` has no Maybe; `instancetype _Nullable` is `Maybe<Self>`.
    assert!(
        string.contains("    \"isEqualToString:\" is_equal_to_string :: ref NSString -> bool\n"),
        "{string}"
    );
    assert!(
        string.contains(
            "    \"initWithUTF8String:\" init_with_utf8_string :: ref ZUtf8String -> Maybe<Self>\n"
        ),
        "{string}"
    );
    assert!(string.contains("    length :: unit -> i64u\n"), "{string}");
    let window = block(&generated, "Fixture.tz", "extern class main TzWindow");
    // `id _Nullable` borrowed, unannotated `instancetype`.
    assert!(
        window.contains("    \"orderFront:\" order_front :: Maybe<ref ObjC.Object> -> unit"),
        "{window}"
    );
    assert!(
        window.contains("    init :: unit -> Maybe<Self>"),
        "{window}"
    );
}

#[test]
fn thread_property_inherits_main_actor() {
    let generated = generate("TzResponder\nTzWindow\nTzBoth\n");
    let fixture = &generated.files["Fixture.tz"];
    // Only the base has `@MainActor`; the derived class inherits it (Swift's rule).
    assert!(
        fixture.contains("extern class main TzResponder : Foundation.NSObject {"),
        "{fixture}"
    );
    assert!(
        fixture.contains("extern class main TzWindow : TzResponder"),
        "{fixture}"
    );
    // `@MainActor` and `@Sendable` together are `main`.
    assert!(
        fixture.contains("extern class main TzBoth : Foundation.NSObject {"),
        "{fixture}"
    );
}

#[test]
fn sendable_needs_the_class_itself() {
    let generated = generate("TzValue\nTzNumber\nTzMutableValue\nTzAssumed\n");
    let fixture = &generated.files["Fixture.tz"];
    // A class derived from TzValue is not `@Sendable`, so TzValue stays default (M01: a `sync`
    // base needs `sync` derived classes); TzNumber is `sync` itself; `@_nonSendable(_assumed)`
    // does not decide.
    assert!(
        fixture.contains("extern class TzValue : Foundation.NSObject {"),
        "{fixture}"
    );
    assert!(
        fixture.contains("extern class sync TzNumber : TzValue {"),
        "{fixture}"
    );
    assert!(
        fixture.contains("extern class TzMutableValue : TzValue {"),
        "{fixture}"
    );
    assert!(
        fixture.contains("extern class sync TzAssumed : Foundation.NSObject {"),
        "{fixture}"
    );
}

#[test]
fn explicit_ownership_attributes_only() {
    let generated = generate("TzWindow\nTzCopyName\nTzRefCreate\n");
    let window = block(&generated, "Fixture.tz", "extern class main TzWindow");
    // The implicit family attribute of `newTab` is not written; the explicit one is.
    assert!(
        window.contains("    \"newTab\" new_tab :: unit -> TzWindow\n"),
        "{window}"
    );
    assert!(
        window.contains(
            "    @returns_not_retained \"copyTitle\" copy_title :: unit -> Foundation.NSString\n"
        ),
        "{window}"
    );
    assert_eq!(
        block(
            &generated,
            "Fixture.tz",
            "@link(framework = \"Fixture\")\n@returns_retained"
        ),
        "@link(framework = \"Fixture\")\n@returns_retained\nextern \"TzCopyName\" def tz_copy_name :: unit -> Foundation.NSString"
    );
    // A CF result gets the Create rule's note, not an attribute.
    assert_eq!(
        block(&generated, "Fixture.tz", "// TzRefCreate"),
        "// TzRefCreate: returns a +1 reference (Create rule); wrap it in OwnedTzRef\n@link(framework = \"Fixture\")\nextern \"TzRefCreate\" def tz_ref_create :: unit -> TzRef"
    );
}

#[test]
fn cf_types_get_owned_wrappers() {
    let generated = generate("TzRefGetCount\n");
    assert_eq!(
        block(&generated, "Fixture.tz", "extern type copy"),
        [
            "extern type copy TzRef",
            "record OwnedTzRef { handle: TzRef }",
            "@link(framework = \"CoreFoundation\")",
            "extern \"CFRelease\" def cf_release_tz_ref :: TzRef -> unit",
            "instance Drop<OwnedTzRef> { fn drop value = { let _ = cf_release_tz_ref (value.handle); () } }",
        ]
        .join("\n")
    );
    assert!(
        generated.files["Fixture.tz"]
            .contains("extern \"TzRefGetCount\" def tz_ref_get_count :: TzRef -> i64")
    );
}

#[test]
fn ownership_breaking_members_are_skipped() {
    let generated = generate("NSObject\n");
    assert_eq!(
        block(&generated, "Foundation.tz", "extern class NSObject"),
        [
            "extern class NSObject : ObjC.Object {",
            "    class alloc :: unit -> Maybe<Self>",
            "    class \"class\" class_class :: unit -> Maybe<ObjC.Class>",
            "    class \"description\" class_description :: unit -> Maybe<NSString>",
            "    \"class\" class_ :: unit -> Maybe<ObjC.Class>",
            "    // skipped dealloc: dealloc is called by the runtime",
            "    description :: unit -> Maybe<NSString>",
            "    init :: unit -> Maybe<Self>",
            "    \"isEqual:\" is_equal :: Maybe<ref ObjC.Object> -> bool",
            "    // skipped retain: unavailable on macOS",
            "}",
        ]
        .join("\n")
    );
}

#[test]
fn availability_marks_weak_or_notes() {
    let introduced = |major| Availability {
        introduced: Some((major, 0, 0)),
        ..Availability::default()
    };
    let availability: BTreeMap<String, Availability> = [
        ("c:objc(cs)TzNew".to_owned(), introduced(13)),
        ("c:objc(cs)TzNew(im)ping".to_owned(), introduced(13)),
        ("c:@F@TzCheck".to_owned(), introduced(15)),
        ("c:objc(cs)TzWindow(im)close".to_owned(), introduced(14)),
        (
            "c:objc(cs)TzWindow(cm)runWithCompletion:".to_owned(),
            introduced(12),
        ),
        (
            "c:objc(cs)TzWindow(py)title".to_owned(),
            Availability {
                deprecated: Some((13, 0, 0)),
                ..Availability::default()
            },
        ),
        (
            "c:objc(cs)TzWindow(im)frame".to_owned(),
            Availability {
                unavailable: true,
                ..Availability::default()
            },
        ),
        ("c:@TzWindowDidCloseNotification".to_owned(), introduced(14)),
    ]
    .into_iter()
    .collect();
    let model = build(&fixture());
    let generated = generate_with(
        &model,
        "TzNew\nTzCheck\nTzWindow\nTzWindowDidCloseNotification\n",
        &availability,
    );
    let fixture = &generated.files["Fixture.tz"];
    // A class and a C symbol newer than --min-version are weak; a member gets a note, and none when
    // it came with its class or is not newer than the minimum.
    assert!(
        fixture.contains(
            "@weak\n@link(framework = \"Fixture\")\nextern class TzNew : Foundation.NSObject {\n    ping :: unit -> unit\n}"
        ),
        "{fixture}"
    );
    assert!(fixture.contains("@weak\n@link(framework = \"Fixture\")\nextern \"TzCheck\" def tz_check :: Maybe<ref ObjC.Object> -> i8u"), "{fixture}");
    assert!(
        fixture.contains("    // macOS 14.0\n    close :: unit -> unit\n"),
        "{fixture}"
    );
    assert!(
        fixture.contains("\n    class \"runWithCompletion:\""),
        "{fixture}"
    );
    assert!(
        fixture.contains("    // deprecated in macOS 13.0\n    \"setTitle:\" set_title"),
        "{fixture}"
    );
    assert!(
        fixture.contains("    // deprecated in macOS 13.0\n    title :: unit"),
        "{fixture}"
    );
    assert!(
        fixture.contains("    // skipped frame: unavailable on macOS\n"),
        "{fixture}"
    );
    // A weak data symbol reads `Maybe`.
    assert!(fixture.contains("@weak\n@link(framework = \"Fixture\")\nextern \"TzWindowDidCloseNotification\" view def tz_window_did_close_notification :: unit -> Maybe<Foundation.NSString>"), "{fixture}");
}

#[test]
fn skips_with_reasons() {
    let generated = generate(
        "TzLog\nTzCounter\n_fx_main_queue\nTzWindowDidCloseNotification\nTzMakeRect\n@protocol TzUnknown\n@protocol TzWindowDelegate\n",
    );
    let fixture = &generated.files["Fixture.tz"];
    for line in [
        "// skipped TzLog: variadic function",
        "// skipped TzCounter: mutable global variable",
        "// skipped @protocol TzUnknown members: cannot tell @optional members\nextern protocol TzUnknown",
        "@link(framework = \"Fixture\")\nextern \"_fx_main_queue\" address def _fx_main_queue :: unit -> ExternAddr",
        "@link(framework = \"Fixture\")\nextern \"TzWindowDidCloseNotification\" view def tz_window_did_close_notification :: unit -> Foundation.NSString",
        "@link(framework = \"Fixture\")\nextern \"TzMakeRect\" def tz_make_rect :: f64 -> f64 -> TzRect",
        "extern protocol TzWindowDelegate : Foundation.NSObjectProtocol {\n    \"windowDidMove:\" optional window_did_move",
    ] {
        if line.contains("optional window_did_move") {
            assert!(fixture.contains("    optional \"windowDidMove:\" window_did_move :: Maybe<ref ObjC.Object> -> unit\n"), "{fixture}");
            assert!(
                fixture.contains(
                    "    \"windowWillClose:\" window_will_close :: Maybe<ref ObjC.Object> -> unit\n"
                ),
                "{fixture}"
            );
            continue;
        }
        assert!(fixture.contains(line), "no '{line}' in\n{fixture}");
    }
    // Each `// skipped` line has one W2002 at its declaration's header.
    let names: Vec<&str> = generated
        .skipped
        .iter()
        .map(|skipped| skipped.name.as_str())
        .collect();
    // In the order of their positions in the header.
    assert_eq!(
        names,
        ["@protocol TzUnknown", "TzLog", "TzCounter"],
        "{:?}",
        generated.skipped
    );
    assert!(
        generated
            .skipped
            .iter()
            .all(|skipped| &*skipped.position.file == FIXTURE)
    );
}

#[test]
fn selector_names_and_collisions() {
    assert_eq!(
        selector_name("initWithContentRect:styleMask:backing:defer:"),
        "init_with_content_rect_style_mask_backing_defer"
    );
    assert_eq!(selector_name("close"), "close");
    assert_eq!(objc_snake_case("URLForDirectory"), "url_for_directory");
    assert_eq!(objc_snake_case("isHTTPS"), "is_https");
    assert_eq!(
        objc_snake_case("NSDefaultRunLoopMode"),
        "ns_default_run_loop_mode"
    );
    assert_eq!(objc_snake_case("UTF8String"), "utf8_string");
    // `+description` beside `-description` is `class_description`; `-class` is `class_`; a derived
    // redeclaration with another type is `description_2`; one with the same type keeps the base's
    // name, and is left out only while the base has a body.
    let with_base = generate("TzWindow\nNSObject\n");
    let without_base = generate("TzWindow\n");
    let window_with = block(&with_base, "Fixture.tz", "extern class main TzWindow");
    let window_without = block(&without_base, "Fixture.tz", "extern class main TzWindow");
    assert!(!window_with.contains("\n    init :: "), "{window_with}");
    assert!(
        window_without.contains("\n    init :: unit -> Maybe<Self>\n"),
        "{window_without}"
    );
    assert_eq!(
        window_with
            .lines()
            .filter(|line| !line.contains(" init :: "))
            .collect::<Vec<_>>(),
        window_without
            .lines()
            .filter(|line| !line.contains(" init :: "))
            .collect::<Vec<_>>(),
        "the names do not depend on the list"
    );
    assert!(window_with.contains("\"description\" description_2 :: unit -> Foundation.NSString"));
}

#[test]
fn blocks_and_forward_classes_do_not_guess() {
    let mut elements = fixture();
    elements.push(category(
        "TzHaunt",
        "TzGhost",
        vec![method("boo", true, "void", &[])],
    ));
    elements.push(interface(
        "TzRunner",
        Some("NSObject"),
        None,
        3200,
        vec![
            method(
                "runClass:",
                true,
                "void",
                &["void (^ _Nonnull)(Class _Nullable)"],
            ),
            method(
                "runSel:",
                true,
                "void",
                &["void (^ _Nonnull)(SEL _Nonnull)"],
            ),
        ],
    ));
    let model = build(&elements);
    let generated = generate_with(&model, "TzGhost(TzHaunt)\nTzRunner\n", &BTreeMap::new());
    let fixture = &generated.files["Fixture.tz"];
    // A category of a class that is only forward-declared is a skipped line, not a declaration.
    assert!(
        fixture.contains(
            "// skipped TzGhost(TzHaunt): class 'TzGhost' has no definition in the frameworks read"
        ),
        "{fixture}"
    );
    // M04 takes `SEL` and `Class` in a Block's signature, but not `Maybe` of them.
    assert!(
        fixture.contains("    // skipped runClass:: nullable SEL, Class, or CF type in a block\n"),
        "{fixture}"
    );
    assert!(
        fixture.contains("    \"runSel:\" run_sel :: ref ObjC.Block<(ObjC.Sel -> unit)> -> unit\n"),
        "{fixture}"
    );
}

#[test]
fn consumed_c_parameters_are_skipped() {
    let mut consume = function(
        "TzConsume",
        "void (id  _Nonnull __strong)",
        &["id  _Nonnull __strong"],
    );
    consume["inner"][0]["inner"] = json!([{ "kind": "NSConsumedAttr" }]);
    let mut elements = fixture();
    elements.push(consume);
    let generated = generate_with(&build(&elements), "TzConsume\n", &BTreeMap::new());
    // The callee takes the reference that the caller would still own.
    assert!(generated.files["Fixture.tz"].contains("// skipped TzConsume: consumed argument"));
}

#[test]
fn layout_attributes_reject_enums_and_typedefs() {
    let mut elements = fixture();
    elements.push(attributes(
        enumeration("TzTiny", "int", &[("TzTinyZero", 0), ("TzTinyOne", 1)]),
        &[json!({ "kind": "PackedAttr" })],
    ));
    elements.push(function(
        "TzUseTiny",
        "void (enum TzTiny)",
        &["enum TzTiny"],
    ));
    elements.push(attributes(
        typedef("TzWide", "long long"),
        &[json!({ "kind": "AlignedAttr" })],
    ));
    elements.push(record("TzPacket", &[("a", "int"), ("b", "TzWide")]));
    let generated = generate_with(&build(&elements), "TzUseTiny\nTzPacket\n", &BTreeMap::new());
    let fixture = &generated.files["Fixture.tz"];
    // A packed enum is one byte and an aligned typedef moves the next field: neither is guessed.
    assert!(
        fixture.contains("// skipped TzUseTiny: enum 'TzTiny' has no supported underlying type"),
        "{fixture}"
    );
    assert!(
        fixture.contains(
            "// skipped TzPacket: typedef 'TzWide' has an attribute that may change the layout"
        ),
        "{fixture}"
    );
}

#[test]
fn implicit_enumerators_count_from_the_previous_value() {
    let constant = |name: &str, value: Option<i64>| match value {
        Some(value) => json!({
            "kind": "EnumConstantDecl", "loc": { "offset": 1710 }, "name": name, "type": { "qualType": "int" },
            "inner": [{ "kind": "ConstantExpr", "value": value.to_string() }],
        }),
        // An implicit enumerator may still have attribute children (an inherited availability).
        None => json!({
            "kind": "EnumConstantDecl", "loc": { "offset": 1710 }, "name": name, "type": { "qualType": "int" },
            "inner": [{ "kind": "AvailabilityAttr", "inherited": true }],
        }),
    };
    let mut elements = fixture();
    elements.push(json!({
        "kind": "EnumDecl",
        "loc": { "offset": 1700, "tokLen": 7 },
        "range": range(1690, 1750),
        "name": "TzState",
        "inner": [constant("TzIdle", None), constant("TzBusy", None), constant("TzDone", Some(5)), constant("TzAfter", None)],
    }));
    let generated = generate_with(&build(&elements), "TzState\n", &BTreeMap::new());
    let fixture = &generated.files["Fixture.tz"];
    assert!(
        fixture.contains("const TzAfter: i32 = 6\nconst TzBusy: i32 = 1\nconst TzDone: i32 = 5\nconst TzIdle: i32 = 0\n"),
        "{fixture}"
    );
    assert!(fixture.contains("\ntype TzState = i32\n"), "{fixture}");
}

#[test]
fn block_results_keep_explicit_ownership() {
    let mut elements = fixture();
    elements.push(interface(
        "TzMaker",
        Some("NSObject"),
        None,
        3300,
        vec![attributes(
            method("makeHandler", true, "void (^ _Nonnull)(void)", &[]),
            &[json!({ "kind": "NSReturnsRetainedAttr" })],
        )],
    ));
    let generated = generate_with(&build(&elements), "TzMaker\n", &BTreeMap::new());
    assert!(generated.files["Fixture.tz"].contains(
        "    @returns_retained \"makeHandler\" make_handler :: unit -> ObjC.Block<(unit -> unit)>\n"
    ));
}

#[test]
fn listed_typedefs_bring_their_definitions() {
    let generated = generate("TzRect\nTzRefRef\n");
    let fixture = &generated.files["Fixture.tz"];
    assert!(
        fixture.contains("@c_layout\nrecord TzRect { origin: TzPoint, size: TzSize }"),
        "{fixture}"
    );
    assert!(
        fixture.contains("@c_layout\nrecord TzPoint { x: f64, y: f64 }"),
        "{fixture}"
    );
    assert!(
        fixture.contains("extern type copy TzRef\nrecord OwnedTzRef { handle: TzRef }"),
        "{fixture}"
    );
}

fn base_and_child() -> Vec<Value> {
    let mut elements = fixture();
    elements.push(interface(
        "TzBase",
        Some("NSObject"),
        None,
        3400,
        vec![
            attributes(
                method("init", true, "instancetype", &[]),
                &[json!({ "kind": "UnavailableAttr" })],
            ),
            method("ping", true, "void", &[]),
        ],
    ));
    elements.push(interface(
        "TzChild",
        Some("TzBase"),
        None,
        3500,
        vec![
            method("init", true, "instancetype", &[]),
            method("ping", true, "void", &[]),
        ],
    ));
    elements
}

#[test]
fn skipped_members_do_not_hide_redeclarations() {
    let generated = generate_with(
        &build(&base_and_child()),
        "TzBase\nTzChild\n",
        &BTreeMap::new(),
    );
    assert_eq!(
        block(&generated, "Fixture.tz", "extern class TzBase"),
        "extern class TzBase : Foundation.NSObject {\n    // skipped init: unavailable on macOS\n    ping :: unit -> unit\n}"
    );
    // The base's `init` is a comment, so the child's available redeclaration is generated; `ping`
    // is the base's.
    assert_eq!(
        block(&generated, "Fixture.tz", "extern class TzChild"),
        "extern class TzChild : TzBase {\n    init :: unit -> Maybe<Self>\n}"
    );
}

#[test]
fn catch_moves_to_the_standing_declaration() {
    let generated = generate_with(
        &build(&base_and_child()),
        "TzBase\ncatch -[TzChild ping]\n",
        &BTreeMap::new(),
    );
    // A call through the child's name uses the base's `ping`, so the boundary goes there.
    assert!(
        block(&generated, "Fixture.tz", "extern class TzBase")
            .contains("    ping :: unit -> Result<unit, ObjC.Exception>\n"),
        "{:?}",
        generated.files
    );
    assert_eq!(
        block(&generated, "Fixture.tz", "extern class TzChild"),
        "extern class TzChild : TzBase {\n}"
    );
}

#[test]
fn directives_after_block_comments_are_seen() {
    let text = "@protocol P\n/* c */ #if 0\n@optional\n/* c */ #endif\n- (void)required;\n@end\n";
    let start = offset(text, "P\n");
    assert_eq!(
        optional_members(text.as_bytes(), start, &[offset(text, "- (void)required")]),
        None
    );
    let wrapped = "@protocol P\n- (void)a; /* one\n two */#if 1\n- (void)b;\n#endif\n@end\n";
    let start = offset(wrapped, "P\n");
    assert_eq!(
        optional_members(
            wrapped.as_bytes(),
            start,
            &[offset(wrapped, "- (void)a"), offset(wrapped, "- (void)b")]
        ),
        None
    );
}

#[test]
fn second_review_shapes_are_not_guessed() {
    let mut elements = fixture();
    elements.push(interface(
        "TzShapes",
        Some("NSObject"),
        None,
        3600,
        vec![
            // Ownership by another family than the selector's.
            attributes(
                method("copyThing", true, "id", &[]),
                &[json!({ "kind": "ObjCMethodFamilyAttr" })],
            ),
            // M04 Blocks return only unit, numbers, and bool.
            method(
                "runSelector:",
                true,
                "void",
                &["SEL  _Nonnull (^ _Nonnull __strong)(void)"],
            ),
            method(
                "count:",
                true,
                "void",
                &["NSInteger (^ _Nonnull __strong)(void)"],
            ),
        ],
    ));
    elements.push(record("TzPair", &[("fooBar", "int"), ("foo_bar", "int")]));
    elements.push(function("TzMakeHandler", "void (^(void))(void)", &[]));
    let generated = generate_with(
        &build(&elements),
        "TzShapes\nTzPair\nTzMakeHandler\n",
        &BTreeMap::new(),
    );
    let fixture = &generated.files["Fixture.tz"];
    for line in [
        "    // skipped copyThing: objc_method_family override\n",
        "    // skipped runSelector:: block that returns a SEL, Class, or CF type\n",
        "    \"count:\" count :: ref ObjC.Block<(unit -> i64)> -> unit\n",
        "// skipped TzPair: fields of struct 'TzPair' collide after renaming\n",
        // A Block result spelled around the function's own parameter list.
        "extern \"TzMakeHandler\" def tz_make_handler :: unit -> Maybe<ObjC.Block<(unit -> unit)>>\n",
    ] {
        assert!(fixture.contains(line), "no '{line}' in\n{fixture}");
    }
}

#[test]
fn member_entries_find_the_declaring_ancestor() {
    // `+[NSWindow alloc]` (spec 3) names NSObject's declaration.
    let generated = generate("+[TzWindow alloc]\n");
    assert_eq!(
        block(&generated, "Foundation.tz", "extern class NSObject"),
        "extern class NSObject : ObjC.Object {\n    class alloc :: unit -> Maybe<Self>\n}"
    );
    assert!(generated.files["Fixture.tz"].contains("\nextern class main TzWindow : TzResponder\n"));
    let caught = generate("catch +[TzWindow alloc]\n");
    assert!(
        block(&caught, "Foundation.tz", "extern class NSObject")
            .contains("    class alloc :: unit -> Result<Maybe<Self>, ObjC.Exception>\n")
    );
}

#[test]
fn continued_lines_stay_comments_and_pragmas() {
    let text = "@protocol P\n// a comment \\\n@optional\n#pragma one \\\r\n@optional\n- (void)required;\n@end\n";
    let start = offset(text, "P\n");
    assert_eq!(
        optional_members(text.as_bytes(), start, &[offset(text, "- (void)required")]),
        Some(vec![false])
    );
}

#[test]
fn type_name_collisions_reject_every_dependent() {
    let mut elements = fixture();
    elements.push(record("TzItem", &[("value", "int")]));
    elements.push(record("tz_item", &[("value", "double")]));
    elements.push(function(
        "TzUseItem",
        "void (struct TzItem)",
        &["struct TzItem"],
    ));
    elements.push(function(
        "TzUseOther",
        "void (struct tz_item)",
        &["struct tz_item"],
    ));
    // A struct with the name of a class: the class keeps the name.
    elements.push(record("TzWindow", &[("width", "int")]));
    elements.push(function("TzWindowSize", "struct TzWindow (void)", &[]));
    let generated = generate_with(
        &build(&elements),
        "TzUseItem\nTzUseOther\ntz_item\nTzWindowSize\nTzWindow\n",
        &BTreeMap::new(),
    );
    let fixture = &generated.files["Fixture.tz"];
    for line in [
        "@c_layout\nrecord TzItem { value: i32 }",
        "extern \"TzUseItem\" def tz_use_item :: TzItem -> unit",
        "// skipped tz_item: name collision",
        "// skipped TzUseOther: type name 'TzItem' of 'tz_item' is taken by another declaration in module 'Fixture'",
        "// skipped TzWindowSize: type name 'TzWindow' of 'TzWindow' is taken by another declaration in module 'Fixture'",
        "extern class main TzWindow : TzResponder",
    ] {
        assert!(fixture.contains(line), "no '{line}' in\n{fixture}");
    }
    assert!(!fixture.contains("record TzWindow"), "{fixture}");
}

// ---------------------------------------------------------------------------
// Output

fn everything() -> &'static str {
    "NSObject\nNSString\nNSError\nTzWindow\nTzResponder\nTzValue\nTzNumber\nTzMutableValue\nTzAssumed\nTzBoth\nTzNew\n@protocol TzWindowDelegate\n@protocol TzUnknown\nNSString(TzDrawing)\nTzMakeRect\nTzCheck\nTzRefCreate\nTzRefGetCount\nTzCopyName\nTzWindowDidCloseNotification\n_fx_main_queue\nTzStyle\nTzLog\nTzCounter\n"
}

#[test]
fn generated_modules_type_check() {
    let generated = generate(everything());
    let main = "\
def show :: Fixture.TzWindow -> i32 = \\window ->
    Fixture.TzWindow.close (ref window)
    let frame = Fixture.TzWindow.frame (ref window)
    let title = Fixture.TzWindow.title (ref window)
    let length = Foundation.NSString.length (ref title)
    let point = frame.origin
    if length > 0 && point.x >= 0.0 then 0 else 1

def main :: unit -> i32 = \\() ->
    match Fixture.TzWindow.alloc () with
    | Maybe.None -> 2
    | Maybe.Some raw ->
        match Fixture.TzWindow.init raw with
        | Maybe.None -> 3
        | Maybe.Some window -> show window
";
    let mut modules: Vec<(&str, &str)> = generated
        .files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    modules.push(("Main.tz", main));
    tsuzuri::analyze_modules(&modules).unwrap_or_else(|error| {
        panic!("{}: {}\n{:#?}", error.code, error.message, generated.files)
    });
}

/// G63: a generated class body passes the conformance check of a plain `extern class`: the
/// required members of a base protocol written with a body join the body (`TzWindowDelegate :
/// NSObject`; TzWindow's own nonnull `description` implements the protocol's nullable one), and
/// a member that an API list marks `catch` still conforms to the protocol member it implements.
#[test]
fn generated_classes_conform_to_base_protocols_and_catch_members() {
    let is_equal = "    \"isEqual:\" is_equal :: Maybe<ref ObjC.Object> -> bool\n";
    let window = |api: &str| block(&generate(api), "Fixture.tz", "extern class main TzWindow");
    // A base protocol written without a body declares no member, so nothing joins for it.
    assert!(!window("TzWindow\n@protocol TzWindowDelegate\n").contains(is_equal));
    assert!(
        window("TzWindow\n@protocol TzWindowDelegate\n@protocol NSObject\n").contains(is_equal)
    );
    // `-[C sel]` finds a base protocol's member in the class's body, whichever line comes first.
    let caught =
        "    \"isEqual:\" is_equal :: Maybe<ref ObjC.Object> -> Result<bool, ObjC.Exception>\n";
    for api in [
        "TzWindow\n@protocol TzWindowDelegate\n@protocol NSObject\ncatch -[TzWindow isEqual:]\n",
        "catch -[TzWindow isEqual:]\nTzWindow\n@protocol NSObject\n@protocol TzWindowDelegate\n",
    ] {
        assert!(window(api).contains(caught), "{api}{}", window(api));
    }
    for api in [
        "TzWindow\n@protocol TzWindowDelegate\n@protocol NSObject\n",
        "TzWindow\n@protocol TzWindowDelegate\ncatch -[TzWindow windowWillClose:]\n",
        "catch -[TzWindow isEqual:]\nTzWindow\n@protocol NSObject\n@protocol TzWindowDelegate\n",
    ] {
        let generated = generate(api);
        let mut modules: Vec<(&str, &str)> = generated
            .files
            .iter()
            .map(|(name, text)| (name.as_str(), text.as_str()))
            .collect();
        modules.push(("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"));
        tsuzuri::analyze_modules(&modules).unwrap_or_else(|error| {
            panic!(
                "{api}{}: {}\n{:#?}",
                error.code, error.message, generated.files
            )
        });
    }
}

#[test]
fn generation_is_deterministic() {
    let first = generate(everything());
    let reversed: String = everything()
        .lines()
        .rev()
        .map(|line| format!("{line}\n"))
        .collect();
    let second = generate(&reversed);
    assert_eq!(first.files, second.files);
    assert_eq!(first.skipped, second.skipped);
}

// ---------------------------------------------------------------------------
// Arguments and the CLI

#[test]
fn rejects_bad_arguments() {
    let parse =
        |text: &str| parse_command(&text.split_whitespace().map(Into::into).collect::<Vec<_>>());
    match parse("--objc --framework AppKit -F /f --api api.txt -o Apple --min-version 13.0 --json")
        .unwrap()
    {
        BindgenCommand::Objc(arguments) => {
            assert_eq!(arguments.frameworks, ["AppKit"]);
            assert_eq!(arguments.framework_dirs, [PathBuf::from("/f")]);
            assert_eq!(arguments.min_version.unwrap().to_string(), "13.0");
            assert!(arguments.json);
        }
        other => panic!("{other:?}"),
    }
    for (text, needle) in [
        ("--objc --api a -o d", "requires --framework"),
        ("--objc --framework AppKit -o d", "requires --api"),
        ("--objc --framework AppKit --api a", "requires -o"),
        (
            "--objc --framework AppKit --api a -o d header.h",
            "cannot pass a C header",
        ),
        (
            "--objc --winmd x --framework AppKit --api a -o d",
            "--winmd cannot be used with --objc",
        ),
        (
            "--objc --framework AppKit --api a -o d --include-dir x",
            "--include-dir cannot be used with --objc",
        ),
        (
            "--objc --framework AppKit --framework AppKit --api a -o d",
            "more than once",
        ),
        (
            "--objc --framework ../AppKit --api a -o d",
            "framework name",
        ),
        (
            "--objc --framework AppKit --api a -o d --min-version 11.0",
            "12.0 or later",
        ),
        (
            "--objc --framework AppKit --api a -o d --min-version x",
            "12.0 or later",
        ),
        (
            "--objc --framework AppKit --api a -o d --frobnicate",
            "accepts only",
        ),
        (
            "--api a header.h -o x.tz",
            "--api can only be used with --winmd or --objc",
        ),
    ] {
        let error = parse(text).expect_err(text);
        assert!(error.contains(needle), "{text}: {error}");
    }
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(label: &str) -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory =
        std::env::temp_dir().join(format!("tsuzuri-m07-{label}-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    directory
}

fn tsuzuri(arguments: &[&str]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(arguments)
        .output()
        .unwrap();
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn protects_hand_written_files() {
    let root = scratch("protect");
    let headers = root.join("fw/Tiny.framework/Headers");
    fs::create_dir_all(&headers).unwrap();
    fs::write(headers.join("Tiny.h"), "int TinyAnswer(void);\n").unwrap();
    fs::write(root.join("api.txt"), "TinyAnswer\n").unwrap();
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(
        out.join("Tiny.tz"),
        "def answer :: unit -> i32 = \\() -> 42\n",
    )
    .unwrap();
    let arguments = |json: bool| {
        let mut arguments = vec![
            "bindgen".to_owned(),
            "--objc".to_owned(),
            "--framework".to_owned(),
            "Tiny".to_owned(),
            "-F".to_owned(),
            root.join("fw").to_string_lossy().into_owned(),
            "--api".to_owned(),
            root.join("api.txt").to_string_lossy().into_owned(),
            "-o".to_owned(),
            out.to_string_lossy().into_owned(),
        ];
        if json {
            arguments.push("--json".to_owned());
        }
        arguments
    };
    let run = |json: bool| {
        let arguments = arguments(json);
        tsuzuri(&arguments.iter().map(String::as_str).collect::<Vec<_>>())
    };
    let sdk = cfg!(target_os = "macos")
        && Command::new("xcrun")
            .arg("--show-sdk-path")
            .output()
            .is_ok_and(|output| output.status.success());
    if !sdk {
        // Without macOS and its SDK the generator stops before reading anything.
        let (code, stderr) = run(true);
        assert_eq!(code, 1, "{stderr}");
        assert!(stderr.contains("\"bindgen_apple_sdk_missing\""), "{stderr}");
        let _ = fs::remove_dir_all(&root);
        return;
    }
    let (code, stderr) = run(false);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("E2003"), "{stderr}");
    assert_eq!(
        fs::read_to_string(out.join("Tiny.tz")).unwrap(),
        "def answer :: unit -> i32 = \\() -> 42\n"
    );
    fs::remove_file(out.join("Tiny.tz")).unwrap();
    // A generated file that the list no longer makes is removed; a hand-written one stays.
    fs::write(out.join("Stale.tz"), format!("{MARKER}\n")).unwrap();
    fs::write(out.join("Mine.tz"), "def mine :: unit -> i32 = \\() -> 1\n").unwrap();
    let (code, stderr) = run(false);
    assert_eq!(code, 0, "{stderr}");
    let generated = fs::read_to_string(out.join("Tiny.tz")).unwrap();
    assert!(generated.starts_with(MARKER), "{generated}");
    assert!(
        generated.contains(
            "@link(framework = \"Tiny\")\nextern \"TinyAnswer\" def tiny_answer :: unit -> i32\n"
        ),
        "{generated}"
    );
    assert!(!out.join("Stale.tz").exists());
    assert!(out.join("Mine.tz").exists());
    // An unknown framework and an output that is a file are E2000.
    let (code, stderr) = tsuzuri(&[
        "bindgen",
        "--objc",
        "--framework",
        "NoSuchFramework",
        "--api",
        &root.join("api.txt").to_string_lossy(),
        "-o",
        &out.to_string_lossy(),
        "--json",
    ]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("\"bindgen_unknown_framework\""), "{stderr}");
    let (code, stderr) = tsuzuri(&[
        "bindgen",
        "--objc",
        "--framework",
        "Tiny",
        "-F",
        &root.join("fw").to_string_lossy(),
        "--api",
        &root.join("api.txt").to_string_lossy(),
        "-o",
        &root.join("api.txt").to_string_lossy(),
    ]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("E2000"), "{stderr}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn gb03_skips_narrow_stack_pairs_in_c_functions() {
    let fw_header = "/SDK/System/Library/Frameworks/Tiny.framework/Headers/Tiny.h";
    let mut nodes = vec![
        function(
            "MakeUuid",
            "void (unsigned char, unsigned char, unsigned char, unsigned char, unsigned char, unsigned char, unsigned char, unsigned char, unsigned char, unsigned char)",
            &[
                "unsigned char",
                "unsigned char",
                "unsigned char",
                "unsigned char",
                "unsigned char",
                "unsigned char",
                "unsigned char",
                "unsigned char",
                "unsigned char",
                "unsigned char",
            ],
        ),
        function(
            "KeepOne",
            "long (long, long, long, long, long, long, long, long, unsigned char, int, unsigned char)",
            &[
                "long",
                "long",
                "long",
                "long",
                "long",
                "long",
                "long",
                "long",
                "unsigned char",
                "int",
                "unsigned char",
            ],
        ),
    ];
    for node in &mut nodes {
        node["loc"] = at(Some(fw_header), 0, 8);
    }
    let model = build(&nodes);
    let generated = generate_with(&model, "MakeUuid\nKeepOne\n", &BTreeMap::new());
    assert_eq!(generated.skipped.len(), 1, "{:?}", generated.skipped);
    assert_eq!(generated.skipped[0].name, "MakeUuid");
    assert!(
        generated.skipped[0].reason.contains("packed on the stack")
            && generated.skipped[0].reason.contains("parameter 10"),
        "{:?}",
        generated.skipped[0]
    );
    let tiny = &generated.files["Tiny.tz"];
    assert!(tiny.contains("// skipped MakeUuid:"), "{tiny}");
    assert!(tiny.contains("def keep_one ::"), "{tiny}");
}
