//! `tsuzuri bindgen --objc` (M07): Tsuzuri declarations generated from Apple SDK headers.
//!
//! The driver streams Clang's JSON AST of the framework umbrellas into [`ModelBuilder`], which
//! keeps only what a declaration needs (no locations, no attribute nodes) in a [`Model`]. The API
//! list is resolved on the model into a [`Plan`] (the listed declarations with bodies, and the
//! closure of the classes, protocols, and types that their signatures name), the driver reads the
//! availability of the planned frameworks from `clang -extract-api`, and [`render`] writes one
//! module per framework. Everything here is a pure function of its input, so the same SDK, Clang,
//! and list always give the same bytes. A declaration whose type has no exact Tsuzuri form becomes
//! a `// skipped` line and a `W2002` warning instead of a guess.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::rc::Rc;

use serde_json::Value;

use crate::bindgen::{
    MARKER, TRUSTED_NOTE, ascii_identifier, pascal_case, sanitize, type_name, value_name,
};
use crate::bindgen_objc_input::{
    Availability, FileTracker, NodeFiles, SwiftAttr, Version, optional_members, skip,
    swift_attr_at, visit,
};

/// The most declarations that one list's closure may have.
pub const MAX_API_CLOSURE: usize = 65_536;
const MAX_TYPEDEF_DEPTH: usize = 32;
const OPTIONS: &str =
    "bindgen --objc accepts only --framework, -F, --api, -o/--output, --min-version, and --json";

/// `tsuzuri bindgen --objc --framework NAME... --api LIST -o DIR [-F DIR]... [--min-version X.Y] [--json]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjcArguments {
    pub frameworks: Vec<String>,
    pub framework_dirs: Vec<PathBuf>,
    pub api: PathBuf,
    pub output: PathBuf,
    pub min_version: Option<crate::target::MacosVersion>,
    pub json: bool,
}

/// Whether `name` can be a framework name: what M20 accepts for `--framework`.
pub fn valid_framework_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b'+'))
}

/// Parses the arguments after `bindgen` when they contain `--objc`. The error is an `E2000` message.
pub fn parse_objc_arguments(arguments: &[OsString]) -> Result<ObjcArguments, String> {
    let mut frameworks = Vec::new();
    let mut framework_dirs = Vec::new();
    let mut api = None;
    let mut output = None;
    let mut min_version = None;
    let mut json = false;
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let Some(text) = argument.to_str() else {
            return Err("cannot pass a C header path with --objc".into());
        };
        match text {
            "--objc" => {}
            "--json" => json = true,
            "--framework" => {
                let value = rest.next().ok_or("--framework needs a value")?;
                let name = value
                    .to_str()
                    .filter(|name| valid_framework_name(name))
                    .ok_or_else(|| {
                        format!(
                            "--framework takes a framework name such as AppKit, not '{}'",
                            value.to_string_lossy()
                        )
                    })?;
                if frameworks.iter().any(|known| known == name) {
                    return Err(format!("--framework {name} is specified more than once"));
                }
                frameworks.push(name.to_owned());
            }
            "-F" => framework_dirs.push(PathBuf::from(rest.next().ok_or("-F needs a directory")?)),
            "--api" => {
                if api.is_some() {
                    return Err("--api specified more than once".into());
                }
                api = Some(PathBuf::from(rest.next().ok_or("--api needs a value")?));
            }
            "-o" | "--output" => {
                if output.is_some() {
                    return Err("output specified more than once".into());
                }
                output = Some(PathBuf::from(rest.next().ok_or("--output needs a value")?));
            }
            "--min-version" => {
                if min_version.is_some() {
                    return Err("--min-version specified more than once".into());
                }
                let value = rest.next().ok_or("--min-version needs a value")?;
                min_version = Some(
                    value
                        .to_str()
                        .and_then(crate::target::MacosVersion::parse)
                        .ok_or_else(|| {
                            format!(
                                "--min-version takes a macOS version 12.0 or later such as 13.0, not '{}'",
                                value.to_string_lossy()
                            )
                        })?,
                );
            }
            "--include-dir" | "--buffer" | "--consume" | "--nonnull" | "--winmd" => {
                return Err(format!("{text} cannot be used with --objc"));
            }
            value if value.starts_with('-') => return Err(OPTIONS.into()),
            _ => return Err("cannot pass a C header path with --objc".into()),
        }
    }
    if frameworks.is_empty() {
        return Err("bindgen --objc requires --framework NAME".into());
    }
    let api = api.ok_or("bindgen --objc requires --api LIST")?;
    let output = output.ok_or("bindgen --objc requires -o DIR")?;
    Ok(ObjcArguments {
        frameworks,
        framework_dirs,
        api,
        output,
        min_version,
        json,
    })
}

// ---------------------------------------------------------------------------
// The model

/// Where a declaration is, for its `W2002` warning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    pub file: Rc<str>,
    pub offset: usize,
    pub length: usize,
}

/// What a generated declaration links.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Link {
    Framework(String),
    Library(String),
    None,
}

/// The module, the link, and the header directory of a header that bindgen reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub module: String,
    pub link: Link,
    /// The directory whose `*.h` the symbol graph reads.
    pub directory: String,
    /// `--product-name` for `clang -extract-api`.
    pub product: String,
}

impl Source {
    /// The source of a type outside the frameworks: it resolves other types and is never written.
    pub fn outside() -> Self {
        Source {
            module: String::new(),
            link: Link::None,
            directory: String::new(),
            product: String::new(),
        }
    }

    pub fn written(&self) -> bool {
        !self.module.is_empty()
    }
}

/// Whether a class or protocol declaration is a definition: the range of `@class X` and
/// `@protocol X;` ends at the name, and a definition's ends at `@end`.
fn defines(node: &Value) -> bool {
    let spelled = |location: Option<&Value>| {
        let location = location?;
        number(location.get("spellingLoc").or(Some(location)), "offset")
    };
    let name = spelled(node.get("loc"));
    let end = spelled(node.get("range").and_then(|range| range.get("end")));
    children(node).any(|child| {
        matches!(
            kind(child),
            "ObjCMethodDecl" | "ObjCPropertyDecl" | "ObjCIvarDecl"
        )
    }) || matches!((name, end), (Some(name), Some(end)) if end > name)
}

/// The module of a header path, if bindgen reads it: a framework's `Headers/` (`.../Name.framework/
/// Headers/` or `.../Name.framework/Versions/V/Headers/`; the innermost framework names the module
/// and the outermost one is linked), or one of the SDK directories of spec 4.
pub fn header_source(path: &str) -> Option<Source> {
    if let Some(index) = path.find("/usr/include/objc/") {
        return Some(Source {
            module: "Foundation".into(),
            link: Link::Library("objc".into()),
            directory: path[..index + "/usr/include/objc/".len()].to_owned(),
            product: "objc".into(),
        });
    }
    if let Some(index) = path.find("/usr/include/dispatch/") {
        return Some(Source {
            module: "Dispatch".into(),
            link: Link::None,
            directory: path[..index + "/usr/include/dispatch/".len()].to_owned(),
            product: "Dispatch".into(),
        });
    }
    let mut outermost = None;
    let mut found = None;
    let mut search = 0;
    while let Some(relative) = path[search..].find(".framework/") {
        let end = search + relative;
        let start = path[..end].rfind('/').map_or(0, |slash| slash + 1);
        let name = &path[start..end];
        let after = &path[end + ".framework/".len()..];
        let headers = if after.starts_with("Headers/") {
            Some("Headers/".len())
        } else if let Some(version) = after.strip_prefix("Versions/") {
            version
                .find('/')
                .filter(|slash| version[slash + 1..].starts_with("Headers/"))
                .map(|slash| "Versions/".len() + slash + 1 + "Headers/".len())
        } else {
            None
        };
        if outermost.is_none() {
            outermost = Some(name.to_owned());
        }
        if let Some(length) = headers
            && valid_framework_name(name)
            && !after[length..].contains('/')
        {
            found = Some((name.to_owned(), end + ".framework/".len() + length));
        }
        search = end + ".framework/".len();
    }
    let (name, directory_end) = found?;
    let mut module = name.clone();
    if !ascii_identifier(&module) {
        return None;
    }
    if crate::stdlib::is_reserved_module(&module) {
        module.push('_');
    }
    Some(Source {
        module,
        link: Link::Framework(outermost.unwrap_or_else(|| name.clone())),
        directory: path[..directory_end].to_owned(),
        product: name,
    })
}

/// An explicit result ownership attribute (D4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ownership {
    Retained,
    NotRetained,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Method {
    pub selector: String,
    pub instance: bool,
    pub result: String,
    pub parameters: Vec<String>,
    pub variadic: bool,
    /// The property whose implicit accessor this is.
    pub property: Option<(String, bool)>,
    pub ownership: Option<Ownership>,
    pub direct: bool,
    pub consumed: bool,
    pub inner_pointer: bool,
    pub unavailable: bool,
    /// `objc_method_family(...)`: an ownership family other than the selector's.
    pub family_override: bool,
    /// For protocols: whether the member is `@optional`; `None` when it cannot be told (D14).
    pub optional: Option<bool>,
    pub position: Position,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Class {
    pub name: String,
    pub source: Source,
    pub position: Position,
    pub super_name: Option<String>,
    pub protocols: Vec<String>,
    pub main_actor: bool,
    pub sendable: bool,
    pub unavailable: bool,
    pub type_params: Vec<String>,
    pub methods: Vec<Method>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Category {
    pub name: String,
    pub class: String,
    pub source: Source,
    pub position: Position,
    pub protocols: Vec<String>,
    pub type_params: Vec<String>,
    pub methods: Vec<Method>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Protocol {
    pub name: String,
    pub source: Source,
    pub position: Position,
    pub bases: Vec<String>,
    pub methods: Vec<Method>,
    /// Whether D14 told every member's `@optional`.
    pub known: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub source: Source,
    pub position: Position,
    pub result: String,
    pub parameters: Vec<String>,
    pub variadic: bool,
    pub prototype: bool,
    pub ownership: Option<Ownership>,
    pub cf_returns_retained: bool,
    pub inline: bool,
    pub static_storage: bool,
    pub asm_label: bool,
    pub unavailable: bool,
    /// A parameter with `ns_consumed` or `cf_consumed`.
    pub consumed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub source: Source,
    pub position: Position,
    pub ty: String,
    pub external: bool,
    pub unavailable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumDef {
    /// The tag, or `(anonymous)@offset` for an enum without one.
    pub key: String,
    pub named: bool,
    pub source: Source,
    pub position: Position,
    pub underlying: Option<String>,
    /// The values: explicit ones from Clang, implicit ones as the previous plus one.
    pub constants: Vec<(String, Option<i128>, Position)>,
    /// An attribute that may change the enum's size (`packed`, `aligned`, `mode`).
    pub layout_attribute: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Typedef {
    pub name: String,
    pub source: Source,
    pub position: Position,
    pub ty: String,
    /// An attribute that may change the type's size or alignment (`aligned`, `mode`).
    pub layout_attribute: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: String,
    pub bitfield: bool,
    pub layout_attribute: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub tag: String,
    pub source: Source,
    pub position: Position,
    pub union: bool,
    pub bridged: bool,
    pub fields: Option<Vec<Field>>,
    pub layout_attribute: bool,
}

/// What bindgen keeps of the headers: every declaration of the framework headers and of the SDK
/// directories of spec 4, before the list is known.
#[derive(Clone, Debug, Default)]
pub struct Model {
    pub classes: BTreeMap<String, Class>,
    pub categories: BTreeMap<(String, String), Category>,
    /// Class extensions (categories without a name), by class.
    pub extensions: BTreeMap<String, Position>,
    pub protocols: BTreeMap<String, Protocol>,
    pub functions: BTreeMap<String, Function>,
    pub variables: BTreeMap<String, Variable>,
    pub enums: BTreeMap<String, EnumDef>,
    pub typedefs: BTreeMap<String, Typedef>,
    pub records: BTreeMap<String, Record>,
    /// Classes that are only forward-declared (`@class X;`) in the headers read.
    pub forward_classes: BTreeSet<String>,
    /// Header directories by module, for the symbol graph.
    pub directories: BTreeMap<String, BTreeSet<(String, String)>>,
}

/// The headers that a spelling range or a protocol scan reads.
pub trait SourceFiles {
    fn read(&mut self, path: &str) -> Option<Rc<[u8]>>;
}

fn text<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node.get(key).and_then(Value::as_str)
}

fn kind(node: &Value) -> &str {
    text(node, "kind").unwrap_or("")
}

fn flag(node: &Value, key: &str) -> bool {
    node.get(key).and_then(Value::as_bool) == Some(true)
}

fn qual_type(value: Option<&Value>) -> String {
    value
        .and_then(|ty| text(ty, "qualType"))
        .unwrap_or("")
        .to_owned()
}

fn children(node: &Value) -> impl Iterator<Item = &Value> {
    node.get("inner")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn number(location: Option<&Value>, key: &str) -> Option<usize> {
    location?
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
}

/// The byte range of a node's name: the expansion of a macro, else the location itself.
fn position_of(node: &Value, file: Option<&Rc<str>>) -> Position {
    let location = node.get("loc");
    let location = location
        .and_then(|loc| loc.get("expansionLoc"))
        .or(location);
    Position {
        file: file.cloned().unwrap_or_else(|| Rc::from("")),
        offset: number(location, "offset").unwrap_or(0),
        length: number(location, "tokLen").unwrap_or(0),
    }
}

fn attribute_present(node: &Value, names: &[&str], inherited_too: bool) -> bool {
    children(node)
        .any(|child| names.contains(&kind(child)) && (inherited_too || !flag(child, "inherited")))
}

fn explicit_attribute(node: &Value, name: &str) -> bool {
    children(node).any(|child| kind(child) == name && !flag(child, "implicit"))
}

/// Attributes known not to change a struct's layout (the C path's list, by kind).
fn harmless_attribute(kind: &str) -> bool {
    !kind.ends_with("Attr")
        || matches!(
            kind,
            "AnnotateAttr"
                | "AvailabilityAttr"
                | "DeprecatedAttr"
                | "UnavailableAttr"
                | "UnusedAttr"
                | "UsedAttr"
                | "VisibilityAttr"
                | "FlagEnumAttr"
                | "EnumExtensibilityAttr"
                | "ObjCBridgeAttr"
                | "ObjCBridgeMutableAttr"
                | "ObjCBridgeRelatedAttr"
                | "ObjCBoxableAttr"
                | "SwiftAttrAttr"
                | "SwiftNameAttr"
                | "SwiftNewTypeAttr"
                | "SwiftPrivateAttr"
                | "SwiftBridgeAttr"
                | "SwiftBridgedTypedefAttr"
                | "SwiftErrorAttr"
                | "NSErrorDomainAttr"
                | "WarnUnusedResultAttr"
                | "TypeVisibilityAttr"
                | "ObjCIndependentClassAttr"
                | "ObjCNSObjectAttr"
        )
}

/// The files of each node of one element, by the node's address.
struct FileTable(BTreeMap<usize, NodeFiles>);

impl FileTable {
    fn of(&self, node: &Value) -> Option<&NodeFiles> {
        self.0.get(&(std::ptr::from_ref(node) as usize))
    }
}

/// Builds the [`Model`] one translation-unit element at a time.
#[derive(Default)]
pub struct ModelBuilder {
    tracker: FileTracker,
    model: Model,
}

impl ModelBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads one element of the translation unit's `inner` array.
    pub fn add(&mut self, node: &Value, sources: &mut dyn SourceFiles) -> Result<(), String> {
        let node_kind =
            text(node, "kind").ok_or("a declaration of the translation unit has no 'kind'")?;
        let relevant = matches!(
            node_kind,
            "ObjCInterfaceDecl"
                | "ObjCCategoryDecl"
                | "ObjCProtocolDecl"
                | "FunctionDecl"
                | "VarDecl"
                | "EnumDecl"
                | "RecordDecl"
                | "TypedefDecl"
        );
        if !relevant || flag(node, "isImplicit") {
            skip(node, &mut self.tracker);
            return Ok(());
        }
        let mut files: Vec<(usize, NodeFiles)> = Vec::new();
        visit(node, &mut self.tracker, 0, &mut |child, _, node_files| {
            files.push((std::ptr::from_ref(child) as usize, node_files.clone()));
        });
        let table = FileTable(files.into_iter().collect());
        let files_of = &table;
        let Some(own) = files_of.of(node) else {
            return Ok(());
        };
        let Some(file) = own.loc.clone() else {
            return Ok(());
        };
        let source = match header_source(&file) {
            Some(source) => {
                self.model
                    .directories
                    .entry(source.module.clone())
                    .or_default()
                    .insert((source.directory.clone(), source.product.clone()));
                source
            }
            // Types outside the frameworks (`MacTypes.h`, `stdint.h`) only resolve other types.
            None if matches!(node_kind, "TypedefDecl" | "EnumDecl" | "RecordDecl") => {
                Source::outside()
            }
            None => return Ok(()),
        };
        let position = position_of(node, Some(&file));
        let name = text(node, "name").unwrap_or("").to_owned();
        if !source.written() && !matches!(node_kind, "TypedefDecl" | "EnumDecl" | "RecordDecl") {
            return Ok(());
        }
        match node_kind {
            "ObjCInterfaceDecl" => {
                if name.is_empty() {
                    return Ok(());
                }
                let methods = self.methods(node, files_of, sources, None);
                let (main_actor, sendable) = Self::swift_attrs(node, files_of, sources);
                let unavailable = attribute_present(node, &["UnavailableAttr"], false);
                let super_name = node
                    .get("super")
                    .and_then(|base| text(base, "name"))
                    .map(str::to_owned);
                let protocols = Self::protocol_names(node);
                let type_params = Self::type_params(node);
                // Only the definition is kept; forward declarations carry inherited attributes.
                if !defines(node) {
                    self.model.forward_classes.insert(name);
                } else {
                    self.model.forward_classes.remove(&name);
                    self.model.classes.entry(name.clone()).or_insert(Class {
                        name,
                        source,
                        position,
                        super_name,
                        protocols,
                        main_actor,
                        sendable,
                        unavailable,
                        type_params,
                        methods,
                    });
                }
            }
            "ObjCCategoryDecl" => {
                let Some(class) = node
                    .get("interface")
                    .and_then(|interface| text(interface, "name"))
                    .map(str::to_owned)
                else {
                    return Ok(());
                };
                if name.is_empty() {
                    self.model.extensions.entry(class).or_insert(position);
                    return Ok(());
                }
                let methods = self.methods(node, files_of, sources, None);
                let category = Category {
                    name: name.clone(),
                    class: class.clone(),
                    source,
                    position,
                    protocols: Self::protocol_names(node),
                    type_params: Self::type_params(node),
                    methods,
                };
                self.model
                    .categories
                    .entry((class, name))
                    .or_insert(category);
            }
            "ObjCProtocolDecl" => {
                if name.is_empty() {
                    return Ok(());
                }
                let has_members = children(node).any(|child| kind(child) == "ObjCMethodDecl");
                // D14: scan from the protocol's name to each member's `loc`.
                let start = (!own.loc_in_macro)
                    .then(|| number(node.get("loc"), "offset"))
                    .flatten();
                let mut offsets = Vec::new();
                let mut scannable = start.is_some();
                for child in children(node).filter(|child| kind(child) == "ObjCMethodDecl") {
                    let member_files = files_of.of(child);
                    let same_file = member_files.is_some_and(|f| {
                        !f.loc_in_macro && f.loc_spelling.as_deref() == Some(&*file)
                    });
                    match (same_file, number(child.get("loc"), "offset")) {
                        (true, Some(offset)) => offsets.push(offset),
                        _ => scannable = false,
                    }
                }
                let flags = match (scannable, start) {
                    (true, Some(start)) if has_members => sources
                        .read(&file)
                        .and_then(|text| optional_members(&text, start, &offsets)),
                    (true, Some(_)) => Some(Vec::new()),
                    _ => None,
                };
                let known = flags.is_some();
                let methods = self.methods(node, files_of, sources, flags.as_deref());
                let protocol = Protocol {
                    name: name.clone(),
                    source,
                    position,
                    bases: Self::protocol_names(node),
                    methods,
                    known,
                };
                if defines(node) {
                    self.model.protocols.entry(name).or_insert(protocol);
                }
            }
            "FunctionDecl" => {
                if name.is_empty() {
                    return Ok(());
                }
                let full = qual_type(node.get("type"));
                let parameters: Vec<String> = children(node)
                    .filter(|child| kind(child) == "ParmVarDecl")
                    .map(|child| qual_type(child.get("type")))
                    .collect();
                let shape = function_result(&full);
                let function = Function {
                    name: name.clone(),
                    source,
                    position,
                    result: shape
                        .as_ref()
                        .map_or_else(String::new, |(result, _, _)| result.clone()),
                    prototype: shape.as_ref().is_some_and(|(_, prototype, _)| *prototype),
                    variadic: flag(node, "variadic")
                        || shape.as_ref().is_some_and(|(_, _, variadic)| *variadic),
                    parameters,
                    ownership: Self::ownership(node),
                    cf_returns_retained: explicit_attribute(node, "CFReturnsRetainedAttr"),
                    inline: flag(node, "inline"),
                    static_storage: text(node, "storageClass") == Some("static"),
                    asm_label: attribute_present(node, &["AsmLabelAttr"], true),
                    unavailable: attribute_present(node, &["UnavailableAttr"], true),
                    consumed: children(node)
                        .filter(|child| kind(child) == "ParmVarDecl")
                        .any(|parameter| {
                            attribute_present(
                                parameter,
                                &["NSConsumedAttr", "CFConsumedAttr"],
                                true,
                            )
                        }),
                };
                self.model.functions.entry(name).or_insert(function);
            }
            "VarDecl" => {
                if name.is_empty() {
                    return Ok(());
                }
                let variable = Variable {
                    name: name.clone(),
                    source,
                    position,
                    ty: qual_type(node.get("type")),
                    external: text(node, "storageClass") == Some("extern"),
                    unavailable: attribute_present(node, &["UnavailableAttr"], true),
                };
                self.model.variables.entry(name).or_insert(variable);
            }
            "EnumDecl" => {
                let named = !name.is_empty();
                let key = if named {
                    name.clone()
                } else {
                    format!("(anonymous)@{}:{}", file, position.offset)
                };
                let underlying = node
                    .get("fixedUnderlyingType")
                    .and_then(|ty| text(ty, "qualType"))
                    .map(str::to_owned);
                let layout_attribute = children(node).any(|child| !harmless_attribute(kind(child)));
                let mut constants = Vec::new();
                // An enumerator without an initializer is the previous value plus one (the first
                // is zero); one whose initializer Clang wrote no value for is unknown.
                let mut next = Some(0i128);
                for child in children(node).filter(|child| kind(child) == "EnumConstantDecl") {
                    let constant_name = text(child, "name").unwrap_or("").to_owned();
                    // Attributes (an inherited availability) are children too; the initializer is
                    // the expression child.
                    let value = match children(child).find(|node| !kind(node).ends_with("Attr")) {
                        None => next,
                        Some(initializer) => constant_value(initializer),
                    };
                    next = value.and_then(|value| value.checked_add(1));
                    constants.push((constant_name, value, position_of(child, Some(&file))));
                }
                let entry = self
                    .model
                    .enums
                    .entry(key.clone())
                    .or_insert_with(|| EnumDef {
                        key,
                        named,
                        source: source.clone(),
                        position: position.clone(),
                        underlying: underlying.clone(),
                        constants: Vec::new(),
                        layout_attribute: false,
                    });
                entry.layout_attribute |= layout_attribute;
                if entry.underlying.is_none() {
                    entry.underlying = underlying;
                }
                if entry.constants.is_empty() && !constants.is_empty() {
                    entry.constants = constants;
                    entry.source = source;
                    entry.position = position;
                }
            }
            "TypedefDecl" => {
                if name.is_empty() {
                    return Ok(());
                }
                let typedef = Typedef {
                    name: name.clone(),
                    source,
                    position,
                    ty: qual_type(node.get("type")),
                    layout_attribute: children(node).any(|child| !harmless_attribute(kind(child))),
                };
                self.model.typedefs.entry(name).or_insert(typedef);
            }
            "RecordDecl" => {
                if name.is_empty() {
                    return Ok(());
                }
                let union = text(node, "tagUsed") == Some("union");
                let bridged =
                    attribute_present(node, &["ObjCBridgeAttr", "ObjCBridgeMutableAttr"], true);
                let layout_attribute = children(node).any(|child| !harmless_attribute(kind(child)));
                let fields = flag(node, "completeDefinition").then(|| {
                    children(node)
                        .filter(|child| matches!(kind(child), "FieldDecl" | "RecordDecl"))
                        .map(|child| Field {
                            name: text(child, "name").unwrap_or("").to_owned(),
                            ty: if kind(child) == "RecordDecl" {
                                String::from("struct (anonymous)")
                            } else {
                                qual_type(child.get("type"))
                            },
                            bitfield: flag(child, "isBitfield"),
                            layout_attribute: children(child)
                                .any(|attr| !harmless_attribute(kind(attr))),
                        })
                        .filter(|field| {
                            !(field.ty == "struct (anonymous)" && field.name.is_empty())
                        })
                        .collect::<Vec<_>>()
                });
                let entry = self
                    .model
                    .records
                    .entry(name.clone())
                    .or_insert_with(|| Record {
                        tag: name,
                        source: source.clone(),
                        position: position.clone(),
                        union,
                        bridged,
                        fields: None,
                        layout_attribute,
                    });
                entry.bridged |= bridged;
                if entry.fields.is_none() && fields.is_some() {
                    entry.fields = fields;
                    entry.source = source;
                    entry.position = position;
                    entry.layout_attribute = layout_attribute;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn finish(self) -> Model {
        self.model
    }

    fn protocol_names(node: &Value) -> Vec<String> {
        node.get("protocols")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|protocol| text(protocol, "name").map(str::to_owned))
            .collect()
    }

    fn type_params(node: &Value) -> Vec<String> {
        children(node)
            .filter(|child| kind(child) == "ObjCTypeParamDecl")
            .filter_map(|child| text(child, "name").map(str::to_owned))
            .collect()
    }

    fn ownership(node: &Value) -> Option<Ownership> {
        if explicit_attribute(node, "NSReturnsRetainedAttr")
            || explicit_attribute(node, "CFReturnsRetainedAttr")
        {
            Some(Ownership::Retained)
        } else if explicit_attribute(node, "NSReturnsNotRetainedAttr")
            || explicit_attribute(node, "CFReturnsNotRetainedAttr")
        {
            Some(Ownership::NotRetained)
        } else {
            None
        }
    }

    /// The class's own (not inherited) `swift_attr` annotations, read from their spelling.
    fn swift_attrs(
        node: &Value,
        files_of: &FileTable,
        sources: &mut dyn SourceFiles,
    ) -> (bool, bool) {
        let mut main_actor = false;
        let mut sendable = false;
        for attribute in children(node)
            .filter(|child| kind(child) == "SwiftAttrAttr" && !flag(child, "inherited"))
        {
            let Some(attribute_files) = files_of.of(attribute) else {
                continue;
            };
            let range = attribute.get("range");
            let begin = number(
                range
                    .and_then(|r| r.get("begin"))
                    .and_then(|b| b.get("spellingLoc").or(Some(b))),
                "offset",
            );
            let end_location = range
                .and_then(|r| r.get("end"))
                .and_then(|e| e.get("spellingLoc").or(Some(e)));
            let end = number(end_location, "offset")
                .zip(number(end_location, "tokLen"))
                .map(|(offset, length)| offset + length);
            let (Some(file), Some(begin), Some(end)) =
                (attribute_files.begin_spelling.as_deref(), begin, end)
            else {
                continue;
            };
            if attribute_files.end_spelling.as_deref() != Some(file) {
                continue;
            }
            let Some(bytes) = sources.read(file) else {
                continue;
            };
            match swift_attr_at(&bytes, begin, end) {
                Some(SwiftAttr::MainActor) => main_actor = true,
                Some(SwiftAttr::Sendable) => sendable = true,
                None => {}
            }
        }
        (main_actor, sendable)
    }

    fn methods(
        &self,
        node: &Value,
        files_of: &FileTable,
        _sources: &mut dyn SourceFiles,
        optional: Option<&[bool]>,
    ) -> Vec<Method> {
        // Implicit accessors take the availability of their property: `(py)` or `(cpy)`.
        let mut properties: BTreeMap<(bool, String), String> = BTreeMap::new();
        for property in children(node).filter(|child| kind(child) == "ObjCPropertyDecl") {
            let Some(name) = text(property, "name") else {
                continue;
            };
            let instance = !flag(property, "class");
            let getter = property
                .get("getter")
                .and_then(|getter| text(getter, "name"))
                .map_or_else(|| name.to_owned(), str::to_owned);
            properties.insert((instance, getter), name.to_owned());
            if !flag(property, "readonly") {
                let setter = property
                    .get("setter")
                    .and_then(|setter| text(setter, "name"))
                    .map_or_else(
                        || {
                            let mut characters = name.chars();
                            let first = characters.next().map(|c| c.to_ascii_uppercase());
                            format!(
                                "set{}{}:",
                                first.into_iter().collect::<String>(),
                                characters.as_str()
                            )
                        },
                        str::to_owned,
                    );
                properties.insert((instance, setter), name.to_owned());
            }
        }
        let mut methods = Vec::new();
        for (index, child) in children(node)
            .filter(|child| kind(child) == "ObjCMethodDecl")
            .enumerate()
        {
            let selector = text(child, "name").unwrap_or("").to_owned();
            let instance = flag(child, "instance");
            let parameters_nodes: Vec<&Value> = children(child)
                .filter(|parameter| kind(parameter) == "ParmVarDecl")
                .collect();
            let property = flag(child, "isImplicit")
                .then(|| properties.get(&(instance, selector.clone())).cloned())
                .flatten()
                .map(|name| (name, instance));
            let file = files_of.of(child).and_then(|files| files.loc.clone());
            methods.push(Method {
                selector,
                instance,
                result: qual_type(child.get("returnType")),
                parameters: parameters_nodes
                    .iter()
                    .map(|parameter| qual_type(parameter.get("type")))
                    .collect(),
                variadic: flag(child, "variadic"),
                property,
                ownership: Self::ownership(child),
                direct: attribute_present(child, &["ObjCDirectAttr"], true),
                consumed: parameters_nodes.iter().any(|parameter| {
                    attribute_present(parameter, &["NSConsumedAttr", "CFConsumedAttr"], true)
                }) || explicit_attribute(child, "NSConsumesSelfAttr"),
                inner_pointer: attribute_present(child, &["ObjCReturnsInnerPointerAttr"], true),
                family_override: attribute_present(child, &["ObjCMethodFamilyAttr"], true),
                unavailable: attribute_present(child, &["UnavailableAttr"], true),
                optional: optional.and_then(|flags| flags.get(index).copied()),
                position: position_of(child, file.as_ref()),
            });
        }
        methods
    }
}

/// The value of an enum constant from its `ConstantExpr`, if Clang wrote one.
fn constant_value(node: &Value) -> Option<i128> {
    let mut current = node;
    for _ in 0..8 {
        if let Some(value) = text(current, "value") {
            return value.parse().ok();
        }
        current = children(current).next()?;
    }
    None
}

/// `R (P1, P2)`: the result, whether it has a prototype, and whether it is variadic.
fn function_result(text: &str) -> Option<(String, bool, bool)> {
    let close = text.rfind(')')?;
    let mut depth = 0usize;
    let mut open = None;
    for (index, byte) in text[..=close].bytes().enumerate().rev() {
        match byte {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    open = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let open = open?;
    let result = text[..open].trim();
    if result.ends_with(')') {
        // A Block result is spelled around the function's own parameters: `R (^(P))(Q)` returns
        // `R (^)(Q)` and takes `P`. A function-pointer result stays unreadable.
        if let Some(caret) = result.find("(^") {
            let inner_open = result[caret + 2..].find('(').map(|i| caret + 2 + i)?;
            let mut depth = 0usize;
            let mut inner_close = None;
            for (index, byte) in result.bytes().enumerate().skip(inner_open) {
                match byte {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            inner_close = Some(index);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let inner_close = inner_close?;
            let parameters = result[inner_open + 1..inner_close].trim();
            let block = format!(
                "{}{}{}",
                &result[..inner_open],
                &result[inner_close + 1..],
                &text[open..=close]
            );
            return Some((
                block.trim().to_owned(),
                !parameters.is_empty(),
                parameters.ends_with("..."),
            ));
        }
        return Some((format!("{result} (*)"), true, false));
    }
    let parameters = text[open + 1..close].trim();
    Some((
        result.to_owned(),
        !parameters.is_empty(),
        parameters.ends_with("..."),
    ))
}

// ---------------------------------------------------------------------------
// C and Objective-C types as Clang spells them

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nullability {
    Nonnull,
    Nullable,
    Unspecified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArcOwnership {
    Strong,
    Weak,
    Autoreleasing,
    UnsafeUnretained,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Quals {
    nullability: Option<Nullability>,
    ownership: Option<ArcOwnership>,
    constant: bool,
}

impl Quals {
    fn merge(self, outer: Quals) -> Quals {
        Quals {
            nullability: outer.nullability.or(self.nullability),
            ownership: outer.ownership.or(self.ownership),
            constant: self.constant || outer.constant,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Base {
    Void,
    Builtin(&'static str),
    Unsupported(String),
    Named(String),
    Struct(String),
    Enum(String),
    Union(String),
    Id(Vec<String>),
    Class,
    Sel,
    Instancetype,
    Pointer(Box<QType>),
    Block(Box<QType>, Vec<QType>, bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct QType {
    base: Base,
    quals: Quals,
}

fn tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
        } else if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' {
            let start = index;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || matches!(bytes[index], b'_' | b'$'))
            {
                index += 1;
            }
            tokens.push(&text[start..index]);
        } else if text[index..].starts_with("...") {
            tokens.push("...");
            index += 3;
        } else {
            let length = text[index..].chars().next().map_or(1, char::len_utf8);
            tokens.push(&text[index..index + length]);
            index += length;
        }
    }
    tokens
}

/// An availability or Swift annotation macro that Clang may print in a type: all capitals, digits,
/// and underscores, naming availability, deprecation, or Swift.
fn annotation_macro(token: &str) -> bool {
    token.len() > 3
        && token
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
        && [
            "AVAILABLE",
            "DEPRECATED",
            "UNAVAILABLE",
            "OBSOLETE",
            "SWIFT",
        ]
        .iter()
        .any(|word| token.contains(word))
}

struct TypeParser<'t> {
    tokens: Vec<&'t str>,
    index: usize,
    nesting: usize,
}

impl<'t> TypeParser<'t> {
    fn peek(&self) -> Option<&'t str> {
        self.tokens.get(self.index).copied()
    }

    fn qualifiers(&mut self, quals: &mut Quals) {
        while let Some(token) = self.peek() {
            match token {
                "_Nonnull" | "__nonnull" => quals.nullability = Some(Nullability::Nonnull),
                "_Nullable" | "__nullable" | "_Nullable_result" => {
                    quals.nullability = Some(Nullability::Nullable)
                }
                "_Null_unspecified" | "__null_unspecified" => {
                    quals.nullability = Some(Nullability::Unspecified)
                }
                "__strong" => quals.ownership = Some(ArcOwnership::Strong),
                "__weak" => quals.ownership = Some(ArcOwnership::Weak),
                "__autoreleasing" => quals.ownership = Some(ArcOwnership::Autoreleasing),
                "__unsafe_unretained" => quals.ownership = Some(ArcOwnership::UnsafeUnretained),
                "const" => quals.constant = true,
                "volatile" | "restrict" | "__restrict" | "__kindof" => {}
                // Clang spells an attributed type with the attribute's macro (`API_AVAILABLE id`):
                // availability and Swift annotations do not change the type, and the symbol graph
                // gives the availability.
                macro_name if annotation_macro(macro_name) => {
                    self.index += 1;
                    if self.peek() == Some("(") {
                        let mut depth = 0usize;
                        while let Some(token) = self.peek() {
                            self.index += 1;
                            match token {
                                "(" => depth += 1,
                                ")" => {
                                    depth -= 1;
                                    if depth == 0 {
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    continue;
                }
                _ => return,
            }
            self.index += 1;
        }
    }

    /// Skips a balanced `<...>` and returns the identifiers at its top level.
    fn angle_list(&mut self) -> Option<Vec<String>> {
        if self.peek() != Some("<") {
            return Some(Vec::new());
        }
        self.index += 1;
        let mut depth = 1;
        let mut names = Vec::new();
        while depth > 0 {
            let token = self.peek()?;
            self.index += 1;
            match token {
                "<" => depth += 1,
                ">" => depth -= 1,
                name if depth == 1 && ascii_identifier(name) => names.push(name.to_owned()),
                _ => {}
            }
        }
        Some(names)
    }

    fn base(&mut self) -> Option<Base> {
        let token = self.peek()?;
        const WORDS: &[&str] = &[
            "unsigned", "signed", "char", "short", "int", "long", "float", "double", "_Bool",
            "bool", "__int128", "_Float16", "_Complex",
        ];
        if WORDS.contains(&token) {
            let mut words = Vec::new();
            while let Some(word) = self.peek().filter(|word| WORDS.contains(word)) {
                words.push(word);
                self.index += 1;
            }
            let normalized = words.join(" ");
            let builtin = match normalized.as_str() {
                "_Bool" | "bool" => "bool",
                "signed char" => "i8",
                "unsigned char" => "i8u",
                "short" | "short int" | "signed short" | "signed short int" => "i16",
                "unsigned short" | "unsigned short int" => "i16u",
                "int" | "signed" | "signed int" => "i32",
                "unsigned" | "unsigned int" => "i32u",
                "long" | "long int" | "signed long" | "long long" | "long long int"
                | "signed long long" => "i64",
                "unsigned long"
                | "unsigned long int"
                | "unsigned long long"
                | "unsigned long long int" => "i64u",
                "float" => "f32",
                "double" => "f64",
                // Plain `char`: only `const char *` maps (to `ZUtf8String`).
                "char" => "char",
                _ => return Some(Base::Unsupported(normalized)),
            };
            return Some(Base::Builtin(builtin));
        }
        self.index += 1;
        Some(match token {
            "void" => Base::Void,
            "struct" | "enum" | "union" => {
                let name = self.peek()?;
                if !ascii_identifier(name) {
                    return Some(Base::Unsupported(format!("{token} without a name")));
                }
                self.index += 1;
                match token {
                    "struct" => Base::Struct(name.to_owned()),
                    "enum" => Base::Enum(name.to_owned()),
                    _ => Base::Union(name.to_owned()),
                }
            }
            "id" => Base::Id(self.angle_list()?),
            "Class" => {
                self.angle_list()?;
                Base::Class
            }
            "SEL" => Base::Sel,
            "instancetype" => Base::Instancetype,
            name if ascii_identifier(name) => {
                self.angle_list()?;
                Base::Named(name.to_owned())
            }
            other => Base::Unsupported(other.to_owned()),
        })
    }

    fn parameters(&mut self) -> Option<(Vec<QType>, bool)> {
        if self.peek() != Some("(") {
            return None;
        }
        self.index += 1;
        let mut parameters = Vec::new();
        let mut variadic = false;
        if self.peek() == Some(")") {
            self.index += 1;
            return Some((parameters, variadic));
        }
        if self.peek() == Some("void") && self.tokens.get(self.index + 1) == Some(&")") {
            self.index += 2;
            return Some((parameters, variadic));
        }
        loop {
            if self.peek() == Some("...") {
                self.index += 1;
                variadic = true;
            } else {
                parameters.push(self.qtype()?);
            }
            match self.peek()? {
                "," => self.index += 1,
                ")" => {
                    self.index += 1;
                    return Some((parameters, variadic));
                }
                _ => return None,
            }
        }
    }

    fn qtype(&mut self) -> Option<QType> {
        self.nesting += 1;
        if self.nesting > MAX_TYPEDEF_DEPTH {
            return None;
        }
        let mut quals = Quals::default();
        self.qualifiers(&mut quals);
        let base = self.base()?;
        if matches!(base, Base::Unsupported(_)) {
            self.index = self.tokens.len();
            return Some(QType { base, quals });
        }
        self.qualifiers(&mut quals);
        let mut current = QType { base, quals };
        loop {
            match self.peek() {
                Some("*") => {
                    self.index += 1;
                    let mut pointer = Quals::default();
                    self.qualifiers(&mut pointer);
                    current = QType {
                        base: Base::Pointer(Box::new(current)),
                        quals: pointer,
                    };
                }
                Some("(") if self.tokens.get(self.index + 1) == Some(&"^") => {
                    self.index += 2;
                    let mut block = Quals::default();
                    self.qualifiers(&mut block);
                    if self.peek() != Some(")") {
                        return None;
                    }
                    self.index += 1;
                    let (parameters, variadic) = self.parameters()?;
                    current = QType {
                        base: Base::Block(Box::new(current), parameters, variadic),
                        quals: block,
                    };
                }
                Some("(") => {
                    return Some(QType {
                        base: Base::Unsupported("function pointer".into()),
                        quals: Quals::default(),
                    });
                }
                Some("[") => {
                    return Some(QType {
                        base: Base::Unsupported("array".into()),
                        quals: Quals::default(),
                    });
                }
                _ => break,
            }
        }
        self.nesting -= 1;
        Some(current)
    }
}

fn parse_type(text: &str) -> Option<QType> {
    let mut parser = TypeParser {
        tokens: tokens(text),
        index: 0,
        nesting: 0,
    };
    let parsed = parser.qtype()?;
    match parser.peek() {
        None => Some(parsed),
        // A function pointer or an array stops early on purpose.
        Some(_) if matches!(parsed.base, Base::Unsupported(_)) => Some(parsed),
        Some(_) => None,
    }
}

// ---------------------------------------------------------------------------
// Tsuzuri types

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    Class,
    Protocol,
    Record,
    Alias,
    Enum,
    Cf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tz {
    Prim(&'static str),
    Named {
        kind: RefKind,
        key: String,
        module: String,
        name: String,
    },
    SelfType,
    Ref(Box<Tz>),
    RefMut(Box<Tz>),
    Maybe(Box<Tz>),
    Block(Vec<Tz>, Box<Tz>),
}

impl Tz {
    fn render(&self, module: &str) -> String {
        match self {
            Tz::Prim(name) => (*name).to_owned(),
            Tz::Named {
                module: owner,
                name,
                ..
            } => {
                if owner.is_empty() || owner == module {
                    name.clone()
                } else {
                    format!("{owner}.{name}")
                }
            }
            Tz::SelfType => "Self".into(),
            Tz::Ref(inner) => format!("ref {}", inner.render(module)),
            Tz::RefMut(inner) => format!("ref mut {}", inner.render(module)),
            Tz::Maybe(inner) => format!("Maybe<{}>", inner.render(module)),
            Tz::Block(parameters, result) => {
                let parameters = if parameters.is_empty() {
                    "unit".to_owned()
                } else {
                    parameters
                        .iter()
                        .map(|parameter| parameter.render(module))
                        .collect::<Vec<_>>()
                        .join(" -> ")
                };
                format!("ObjC.Block<({parameters} -> {})>", result.render(module))
            }
        }
    }

    fn references(&self, into: &mut Vec<(RefKind, String)>) {
        match self {
            Tz::Named { kind, key, .. } => into.push((*kind, key.clone())),
            Tz::Ref(inner) | Tz::RefMut(inner) | Tz::Maybe(inner) => inner.references(into),
            Tz::Block(parameters, result) => {
                for parameter in parameters {
                    parameter.references(into);
                }
                result.references(into);
            }
            Tz::Prim(_) | Tz::SelfType => {}
        }
    }

    /// Whether the value is an Objective-C object (what `@returns_retained` may describe).
    fn is_object(&self) -> bool {
        match self {
            Tz::Maybe(inner) => inner.is_object(),
            Tz::SelfType => true,
            Tz::Prim(name) => *name == "ObjC.Object",
            Tz::Named { kind, .. } => matches!(kind, RefKind::Class | RefKind::Protocol),
            _ => false,
        }
    }

    /// Whether `@returns_retained` may describe the result: an object or a Block (M01, M04).
    fn takes_ownership_attribute(&self) -> bool {
        match self {
            Tz::Maybe(inner) => inner.takes_ownership_attribute(),
            Tz::Block(..) => true,
            other => other.is_object(),
        }
    }

    fn is_cf(&self) -> Option<String> {
        match self {
            Tz::Maybe(inner) => inner.is_cf(),
            Tz::Named {
                kind: RefKind::Cf,
                name,
                ..
            } => Some(name.clone()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pos {
    MemberParam,
    MemberResult,
    FnParam,
    FnResult,
    BlockParam,
    BlockResult,
    Data,
    Field,
}

impl Pos {
    fn result(self) -> bool {
        matches!(self, Pos::MemberResult | Pos::FnResult | Pos::BlockResult)
    }
}

/// Scalars that spec 5 maps by name, before their typedefs.
fn known_scalar(name: &str) -> Option<&'static str> {
    Some(match name {
        "NSInteger" => "i64",
        "NSUInteger" => "i64u",
        "CGFloat" => "f64",
        "int8_t" => "i8",
        "uint8_t" => "i8u",
        "int16_t" => "i16",
        "uint16_t" => "i16u",
        "int32_t" => "i32",
        "uint32_t" => "i32u",
        "int64_t" => "i64",
        "uint64_t" => "i64u",
        _ => return None,
    })
}

fn bool_name(name: &str) -> bool {
    matches!(name, "BOOL" | "bool" | "_Bool")
}

fn wrap_nullable(value: Tz, quals: Quals) -> Tz {
    if quals.nullability == Some(Nullability::Nonnull) {
        value
    } else {
        Tz::Maybe(Box::new(value))
    }
}

/// The skip reason of a type.
type Skip = String;

/// Maps C and Objective-C types to Tsuzuri types over the model.
struct Mapper<'m> {
    model: &'m Model,
    /// The modules of the protocols that a class with the same name in the module renames.
    protocol_names: BTreeMap<String, (String, String)>,
    /// The one declaration that owns each Tsuzuri type name of a module (`type_owners`).
    owners: BTreeMap<(String, String), (RefKind, String)>,
}

impl<'m> Mapper<'m> {
    fn new(model: &'m Model) -> Self {
        let mut protocol_names = BTreeMap::new();
        for (name, protocol) in &model.protocols {
            let renamed = model
                .classes
                .get(name)
                .is_some_and(|class| class.source.module == protocol.source.module);
            let tsuzuri = if renamed {
                type_name(format!("{name}Protocol"))
            } else {
                type_name(name.clone())
            };
            protocol_names.insert(name.clone(), (protocol.source.module.clone(), tsuzuri));
        }
        let mut mapper = Self {
            model,
            protocol_names,
            owners: BTreeMap::new(),
        };
        mapper.owners = mapper.type_owners();
        mapper
    }

    /// Who owns each type name of each module, decided over the whole model before any signature
    /// is mapped: classes, then protocols, records, CF types (and their `Owned` records), enums, and
    /// scalar typedefs, each in key order. A declaration whose name another one owns is not
    /// generated, and a signature that names it is skipped, so no reference binds to the wrong type.
    fn type_owners(&self) -> BTreeMap<(String, String), (RefKind, String)> {
        let model = self.model;
        let mut owners = BTreeMap::new();
        let mut claim = |module: &str, name: String, kind: RefKind, key: &str| {
            owners
                .entry((module.to_owned(), name))
                .or_insert_with(|| (kind, key.to_owned()));
        };
        for (name, class) in &model.classes {
            if class.source.written() && !name.starts_with('_') {
                claim(
                    &class.source.module,
                    class_type_name(name),
                    RefKind::Class,
                    name,
                );
            }
        }
        for (name, (module, tsuzuri)) in &self.protocol_names {
            if !name.starts_with('_') {
                claim(module, tsuzuri.clone(), RefKind::Protocol, name);
            }
        }
        for (tag, record) in &model.records {
            if record.source.written() && !record.bridged && record.fields.is_some() {
                claim(
                    &record.source.module,
                    type_name(pascal_case(tag)),
                    RefKind::Record,
                    tag,
                );
            }
        }
        for (tag, record) in &model.records {
            if record.source.written() && record.bridged {
                let name = type_name(pascal_case(tag));
                claim(
                    &record.source.module,
                    format!("Owned{name}"),
                    RefKind::Cf,
                    tag,
                );
                claim(&record.source.module, name, RefKind::Cf, tag);
            }
        }
        for (key, definition) in &model.enums {
            if definition.source.written() && definition.named {
                claim(
                    &definition.source.module,
                    type_name(pascal_case(key)),
                    RefKind::Enum,
                    key,
                );
            }
        }
        for (name, typedef) in &model.typedefs {
            if !typedef.source.written() || typedef.layout_attribute {
                continue;
            }
            let Some(target) = parse_type(&typedef.ty) else {
                continue;
            };
            // The enum or struct of the same name, and a CF type, are the declarations themselves.
            let alias = match &target.base {
                Base::Enum(tag) => tag != name,
                Base::Struct(_) => false,
                _ => self.cf_struct(&target, 0).is_none(),
            };
            if alias && matches!(self.scalar(&target, 0), Some(scalar) if scalar != "bool") {
                claim(
                    &typedef.source.module,
                    type_name(pascal_case(name)),
                    RefKind::Alias,
                    name,
                );
            }
        }
        owners
    }

    /// Whether `(kind, key)` owns the type name `name` of `module`.
    fn owns(&self, module: &str, name: &str, kind: RefKind, key: &str) -> bool {
        self.owners
            .get(&(module.to_owned(), name.to_owned()))
            .is_some_and(|(owner, owner_key)| *owner == kind && owner_key == key)
    }

    fn named(&self, kind: RefKind, key: &str, module: &str, name: String) -> Result<Tz, Skip> {
        if !self.owns(module, &name, kind, key) {
            return Err(format!(
                "type name '{name}' of '{key}' is taken by another declaration in module '{module}'"
            ));
        }
        Ok(Tz::Named {
            kind,
            key: key.to_owned(),
            module: module.to_owned(),
            name,
        })
    }

    fn class_type(&self, name: &str) -> Result<Tz, Skip> {
        let class =
            self.model.classes.get(name).ok_or_else(|| {
                format!("class '{name}' has no definition in the frameworks read")
            })?;
        if name.starts_with('_') {
            return Err(format!("class '{name}' has a private name"));
        }
        self.named(
            RefKind::Class,
            name,
            &class.source.module,
            class_type_name(name),
        )
    }

    fn protocol_type(&self, name: &str) -> Option<Tz> {
        let (module, tsuzuri) = self.protocol_names.get(name)?;
        if name.starts_with('_') {
            return None;
        }
        self.named(RefKind::Protocol, name, module, tsuzuri.clone())
            .ok()
    }

    fn object(&self, value: Tz, quals: Quals, position: Pos) -> Result<Tz, Skip> {
        match position {
            Pos::MemberParam | Pos::FnParam | Pos::BlockParam => {
                Ok(wrap_nullable(Tz::Ref(Box::new(value)), quals))
            }
            Pos::MemberResult | Pos::FnResult | Pos::Data => Ok(wrap_nullable(value, quals)),
            Pos::BlockResult => Err("block that returns an object (needs M04 Phase 2)".into()),
            Pos::Field => Err("object field".into()),
        }
    }

    /// The type behind a typedef name, followed through scalar-free typedefs only.
    fn typedef_target(&self, name: &str) -> Option<QType> {
        let typedef = self.model.typedefs.get(name)?;
        if typedef.layout_attribute {
            return None;
        }
        parse_type(&typedef.ty)
    }

    /// The bridged struct (`__CFString`) that a type points to, if it is a CF type.
    fn cf_struct(&self, ty: &QType, depth: usize) -> Option<String> {
        if depth > MAX_TYPEDEF_DEPTH {
            return None;
        }
        match &ty.base {
            Base::Pointer(pointee) => match &pointee.base {
                Base::Struct(tag)
                    if self
                        .model
                        .records
                        .get(tag)
                        .is_some_and(|record| record.bridged) =>
                {
                    Some(tag.clone())
                }
                Base::Named(name) => {
                    let target = self.typedef_target(name)?;
                    match target.base {
                        Base::Struct(tag)
                            if self
                                .model
                                .records
                                .get(&tag)
                                .is_some_and(|record| record.bridged) =>
                        {
                            Some(tag)
                        }
                        _ => None,
                    }
                }
                _ => None,
            },
            Base::Named(name) if known_scalar(name).is_none() && !bool_name(name) => {
                self.cf_struct(&self.typedef_target(name)?, depth + 1)
            }
            _ => None,
        }
    }

    fn cf_type(&self, tag: &str) -> Result<Tz, Skip> {
        let record = &self.model.records[tag];
        self.named(
            RefKind::Cf,
            tag,
            &record.source.module,
            type_name(pascal_case(tag)),
        )
    }

    /// The scalar a type resolves to through typedefs and enums, if any.
    fn scalar(&self, ty: &QType, depth: usize) -> Option<&'static str> {
        if depth > MAX_TYPEDEF_DEPTH {
            return None;
        }
        match &ty.base {
            Base::Builtin("char") => None,
            Base::Builtin(name) => Some(name),
            Base::Named(name) => {
                if bool_name(name) {
                    return Some("bool");
                }
                if let Some(scalar) = known_scalar(name) {
                    return Some(scalar);
                }
                self.scalar(&self.typedef_target(name)?, depth + 1)
            }
            Base::Enum(tag) => self.enum_scalar(tag),
            _ => None,
        }
    }

    fn enum_scalar(&self, key: &str) -> Option<&'static str> {
        let definition = self.model.enums.get(key)?;
        if definition.layout_attribute {
            return None;
        }
        match &definition.underlying {
            Some(underlying) => {
                let parsed = parse_type(underlying)?;
                match self.scalar(&parsed, 0)? {
                    "bool" => None,
                    scalar => Some(scalar),
                }
            }
            None => definition
                .constants
                .iter()
                .all(|(_, value, _)| value.is_some_and(|value| i32::try_from(value).is_ok()))
                .then_some("i32"),
        }
    }

    fn enum_type(&self, key: &str, name: &str) -> Result<Tz, Skip> {
        let definition = self
            .model
            .enums
            .get(key)
            .ok_or_else(|| format!("enum '{key}' has no definition"))?;
        let scalar = self
            .enum_scalar(key)
            .ok_or_else(|| format!("enum '{key}' has no supported underlying type"))?;
        if !definition.source.written() {
            return Ok(Tz::Prim(scalar));
        }
        self.named(
            RefKind::Enum,
            key,
            &definition.source.module,
            type_name(pascal_case(name)),
        )
    }

    fn record_type(&self, tag: &str) -> Result<Tz, Skip> {
        let record = self
            .model
            .records
            .get(tag)
            .ok_or_else(|| format!("struct '{tag}' has no definition"))?;
        if !record.source.written() {
            return Err(format!("struct '{tag}' is outside the frameworks read"));
        }
        self.record_fields(record, 0)?;
        self.named(
            RefKind::Record,
            tag,
            &record.source.module,
            type_name(pascal_case(tag)),
        )
    }

    fn record_fields(&self, record: &Record, depth: usize) -> Result<Vec<(String, Tz)>, Skip> {
        if depth > MAX_TYPEDEF_DEPTH {
            return Err("struct nesting is too deep".into());
        }
        if record.union {
            return Err("union".into());
        }
        if record.layout_attribute {
            return Err("an attribute that may change the layout".into());
        }
        let fields = record
            .fields
            .as_ref()
            .ok_or_else(|| format!("struct '{}' is incomplete", record.tag))?;
        if fields.is_empty() {
            return Err(format!("struct '{}' has no fields", record.tag));
        }
        let mut mapped = Vec::new();
        let mut names = BTreeSet::new();
        for field in fields {
            if !names.insert(crate::bindgen::field_name(&field.name)) {
                return Err(format!(
                    "fields of struct '{}' collide after renaming",
                    record.tag
                ));
            }
            if field.bitfield {
                return Err("bit-field".into());
            }
            if field.layout_attribute {
                return Err("an attribute that may change the layout".into());
            }
            if field.name.is_empty()
                || field.ty == "struct (anonymous)"
                || field.ty.contains("(unnamed")
                || field.ty.contains("(anonymous")
            {
                return Err("anonymous struct field".into());
            }
            let parsed = parse_type(&field.ty)
                .ok_or_else(|| format!("unreadable field type '{}'", field.ty))?;
            let ty = self.map(&parsed, Pos::Field, &[], depth + 1)?;
            mapped.push((field.name.clone(), ty));
        }
        Ok(mapped)
    }

    /// Maps `ty` at `position`. `type_params` are the generic parameters of the class in scope.
    fn map(
        &self,
        ty: &QType,
        position: Pos,
        type_params: &[String],
        depth: usize,
    ) -> Result<Tz, Skip> {
        if depth > MAX_TYPEDEF_DEPTH {
            return Err("typedefs nest too deeply".into());
        }
        match &ty.base {
            Base::Void => {
                if position.result() {
                    Ok(Tz::Prim("unit"))
                } else {
                    Err("void".into())
                }
            }
            Base::Builtin(name) => self.scalar_at(name, position),
            Base::Unsupported(spelling) => Err(format!("unsupported type '{spelling}'")),
            Base::Named(name) => {
                if bool_name(name) {
                    return self.scalar_at("bool", position);
                }
                if let Some(scalar) = known_scalar(name) {
                    return self.scalar_at(scalar, position);
                }
                if type_params.contains(name) {
                    return self.object(Tz::Prim("ObjC.Object"), ty.quals, position);
                }
                if self.model.classes.contains_key(name) {
                    return Err(format!("object '{name}' by value"));
                }
                let typedef = self
                    .model
                    .typedefs
                    .get(name)
                    .ok_or_else(|| format!("unknown type '{name}'"))?;
                if typedef.layout_attribute {
                    return Err(format!(
                        "typedef '{name}' has an attribute that may change the layout"
                    ));
                }
                let target = parse_type(&typedef.ty)
                    .ok_or_else(|| format!("unreadable type '{}'", typedef.ty))?;
                if let Some(tag) = self.cf_struct(&target, depth) {
                    if position == Pos::Field {
                        return Err("CF type field".into());
                    }
                    let quals = target.quals.merge(ty.quals);
                    return match position {
                        Pos::BlockParam | Pos::BlockResult => {
                            Self::block_value(self.cf_type(&tag)?, quals, position)
                        }
                        _ => Ok(wrap_nullable(self.cf_type(&tag)?, quals)),
                    };
                }
                match &target.base {
                    Base::Enum(tag) if tag == name => {
                        let mapped = self.enum_type(tag, name)?;
                        return self.alias_at(mapped, position);
                    }
                    Base::Enum(tag) if !typedef.source.written() => {
                        let mapped = self.enum_type(tag, tag)?;
                        return self.alias_at(mapped, position);
                    }
                    Base::Enum(tag) => {
                        // `typedef enum Tag Name;`: the alias `Name`, whose closure brings the enum.
                        self.enum_type(tag, tag)?;
                        let alias = self.named(
                            RefKind::Alias,
                            name,
                            &typedef.source.module,
                            type_name(pascal_case(name)),
                        )?;
                        return self.alias_at(alias, position);
                    }
                    Base::Struct(tag) => return self.struct_at(tag, position),
                    _ => {}
                }
                if let Some(scalar) = self.scalar(&target, depth + 1) {
                    if scalar == "bool" || !typedef.source.written() {
                        return self.scalar_at(scalar, position);
                    }
                    let alias = self.named(
                        RefKind::Alias,
                        name,
                        &typedef.source.module,
                        type_name(pascal_case(name)),
                    )?;
                    return self.alias_at(alias, position);
                }
                let merged = QType {
                    base: target.base,
                    quals: target.quals.merge(ty.quals),
                };
                self.map(&merged, position, type_params, depth + 1)
            }
            Base::Struct(tag) => self.struct_at(tag, position),
            Base::Enum(tag) => {
                let mapped = self.enum_type(tag, tag)?;
                self.alias_at(mapped, position)
            }
            Base::Union(_) => Err("union".into()),
            Base::Id(protocols) => {
                let value = match protocols.as_slice() {
                    [single] => self
                        .protocol_type(single)
                        .unwrap_or(Tz::Prim("ObjC.Object")),
                    _ => Tz::Prim("ObjC.Object"),
                };
                self.object(value, ty.quals, position)
            }
            Base::Class => self.copy_value(Tz::Prim("ObjC.Class"), ty.quals, position),
            Base::Sel => self.copy_value(Tz::Prim("ObjC.Sel"), ty.quals, position),
            Base::Instancetype => {
                if position == Pos::MemberResult {
                    Ok(wrap_nullable(Tz::SelfType, ty.quals))
                } else {
                    Err("instancetype outside a member result".into())
                }
            }
            Base::Pointer(pointee) => self.pointer(ty, pointee, position, type_params, depth),
            Base::Block(result, parameters, variadic) => {
                if *variadic {
                    return Err("variadic block".into());
                }
                let mut mapped = Vec::new();
                for parameter in parameters {
                    mapped.push(self.map(parameter, Pos::BlockParam, type_params, depth + 1)?);
                }
                let result = self.map(result, Pos::BlockResult, type_params, depth + 1)?;
                let block = Tz::Block(mapped, Box::new(result));
                match position {
                    Pos::MemberParam | Pos::FnParam | Pos::BlockParam => {
                        Ok(wrap_nullable(Tz::Ref(Box::new(block)), ty.quals))
                    }
                    Pos::MemberResult | Pos::FnResult => Ok(wrap_nullable(block, ty.quals)),
                    _ => Err("block in this position".into()),
                }
            }
        }
    }

    fn struct_at(&self, tag: &str, position: Pos) -> Result<Tz, Skip> {
        match position {
            Pos::Data => Err("struct data symbol".into()),
            Pos::BlockParam | Pos::BlockResult => Err("struct by value in a block".into()),
            _ => self.record_type(tag),
        }
    }

    fn scalar_at(&self, scalar: &'static str, position: Pos) -> Result<Tz, Skip> {
        if scalar == "char" {
            return Err("plain char, whose signedness depends on the platform".into());
        }
        if scalar == "bool" {
            return Ok(Tz::Prim(match position {
                Pos::FnResult | Pos::Data | Pos::Field => "i8u",
                _ => "bool",
            }));
        }
        Ok(Tz::Prim(scalar))
    }

    fn alias_at(&self, alias: Tz, _position: Pos) -> Result<Tz, Skip> {
        Ok(alias)
    }

    fn copy_value(&self, value: Tz, quals: Quals, position: Pos) -> Result<Tz, Skip> {
        match position {
            Pos::Field => Err("Objective-C runtime value field".into()),
            Pos::BlockParam | Pos::BlockResult => Self::block_value(value, quals, position),
            _ => Ok(wrap_nullable(value, quals)),
        }
    }

    /// M04 takes `SEL`, `Class`, and handles as a Block's parameters, but not their `Maybe`, and
    /// only `unit`, numbers, and `bool` as its result.
    fn block_value(value: Tz, quals: Quals, position: Pos) -> Result<Tz, Skip> {
        if position == Pos::BlockResult {
            Err("block that returns a SEL, Class, or CF type".into())
        } else if quals.nullability == Some(Nullability::Nonnull) {
            Ok(value)
        } else {
            Err("nullable SEL, Class, or CF type in a block".into())
        }
    }

    /// The object class of a pointee, if it names one (`NSString`, `NSArray<T>`, `__kindof C`).
    fn object_pointee(&self, pointee: &QType, depth: usize) -> Option<String> {
        match &pointee.base {
            Base::Named(name) if self.model.classes.contains_key(name) => Some(name.clone()),
            Base::Named(name)
                if depth < MAX_TYPEDEF_DEPTH
                    && !bool_name(name)
                    && known_scalar(name).is_none() =>
            {
                // `typedef NSString NSStringAlias;` is rare but follows the same rule.
                let target = self.typedef_target(name)?;
                self.object_pointee(&target, depth + 1)
            }
            _ => None,
        }
    }

    fn pointer(
        &self,
        ty: &QType,
        pointee: &QType,
        position: Pos,
        type_params: &[String],
        depth: usize,
    ) -> Result<Tz, Skip> {
        if let Some(class) = self.object_pointee(pointee, 0) {
            let value = self.class_type(&class)?;
            return self.object(value, ty.quals, position);
        }
        if let Base::Named(name) = &pointee.base
            && self.model.forward_classes.contains(name)
            && !self.model.classes.contains_key(name)
        {
            return Err(format!(
                "class '{name}' has no definition in the frameworks read"
            ));
        }
        if let Some(tag) = self.cf_struct(ty, depth) {
            return match position {
                Pos::Field => Err("CF type field".into()),
                Pos::BlockParam | Pos::BlockResult => {
                    Self::block_value(self.cf_type(&tag)?, ty.quals, position)
                }
                _ => Ok(wrap_nullable(self.cf_type(&tag)?, ty.quals)),
            };
        }
        // A pointer to an object pointer: the out-parameter of M23.
        let inner_object = match &pointee.base {
            Base::Id(_) => true,
            Base::Pointer(inner) => self.object_pointee(inner, 0).is_some(),
            Base::Named(name) if !type_params.contains(name) => {
                let target = self.typedef_target(name);
                matches!(target.map(|t| t.base), Some(Base::Pointer(inner)) if self.object_pointee(&inner, 0).is_some())
            }
            Base::Named(_) => true,
            _ => false,
        };
        if inner_object {
            if !matches!(position, Pos::MemberParam | Pos::FnParam) {
                return Err("pointer to an object pointer".into());
            }
            if pointee.quals.constant {
                return Err("unretained object out-parameter".into());
            }
            match pointee.quals.ownership {
                Some(ArcOwnership::Autoreleasing) => {}
                Some(ArcOwnership::Strong) => return Err("strong object out-parameter".into()),
                Some(ArcOwnership::UnsafeUnretained | ArcOwnership::Weak) => {
                    return Err("unretained object out-parameter".into());
                }
                None => return Err("pointer to an object pointer".into()),
            }
            let object = self.map(
                &QType {
                    base: pointee.base.clone(),
                    quals: Quals {
                        nullability: Some(Nullability::Nonnull),
                        ..pointee.quals
                    },
                },
                Pos::MemberResult,
                type_params,
                depth + 1,
            )?;
            return Ok(Tz::RefMut(Box::new(Tz::Maybe(Box::new(object)))));
        }
        match &pointee.base {
            Base::Void => match position {
                Pos::Field => Err("pointer field".into()),
                _ => Ok(Tz::Prim("i64")),
            },
            Base::Named(name) if bool_name(name) => match position {
                Pos::MemberParam | Pos::BlockParam => Ok(Tz::RefMut(Box::new(Tz::Prim("bool")))),
                _ => Err("pointer without a length".into()),
            },
            Base::Builtin("bool") => match position {
                Pos::MemberParam | Pos::BlockParam => Ok(Tz::RefMut(Box::new(Tz::Prim("bool")))),
                _ => Err("pointer without a length".into()),
            },
            Base::Builtin("char") if pointee.quals.constant => match position {
                Pos::MemberParam | Pos::FnParam => Ok(wrap_nullable(
                    Tz::Ref(Box::new(Tz::Prim("ZUtf8String"))),
                    ty.quals,
                )),
                _ if position.result() => Err("C string result".into()),
                _ => Err("C string in this position".into()),
            },
            _ => {
                if pointee.quals.constant
                    && matches!(position, Pos::MemberParam | Pos::FnParam)
                    && let Ok(
                        record @ Tz::Named {
                            kind: RefKind::Record,
                            ..
                        },
                    ) = self.map(pointee, Pos::Field, type_params, depth + 1)
                {
                    return Ok(wrap_nullable(Tz::Ref(Box::new(record)), ty.quals));
                }
                Err("pointer without a length".into())
            }
        }
    }
}

/// The Tsuzuri type name of a class: the Objective-C name, or with `_` when the checker reserves it.
pub fn class_type_name(name: &str) -> String {
    type_name(name.to_owned())
}

// ---------------------------------------------------------------------------
// Names (D2)

/// `URLForDirectory` → `url_for_directory`, `isHTTPS` → `is_https`, `NSDefaultRunLoopMode` →
/// `ns_default_run_loop_mode`: the C path's `snake_case`, and a break before the last capital of a
/// run of capitals that a lowercase letter follows.
pub fn objc_snake_case(name: &str) -> String {
    let characters: Vec<char> = name.chars().collect();
    let mut result = String::with_capacity(name.len() + 4);
    for (index, &character) in characters.iter().enumerate() {
        if character.is_ascii_uppercase() && index > 0 {
            let previous = characters[index - 1];
            let next = characters.get(index + 1).copied();
            let after_lower = previous.is_ascii_lowercase() || previous.is_ascii_digit();
            let acronym_end =
                previous.is_ascii_uppercase() && next.is_some_and(|next| next.is_ascii_lowercase());
            if (after_lower || acronym_end) && !result.ends_with('_') {
                result.push('_');
            }
        }
        result.push(character.to_ascii_lowercase());
    }
    result
}

/// `initWithContentRect:styleMask:backing:defer:` → `init_with_content_rect_style_mask_backing_defer`.
pub fn selector_name(selector: &str) -> String {
    selector
        .split(':')
        .filter(|piece| !piece.is_empty())
        .map(objc_snake_case)
        .collect::<Vec<_>>()
        .join("_")
}

// ---------------------------------------------------------------------------
// The list and its closure

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Entry {
    Name(String),
    Member {
        instance: bool,
        class: String,
        category: Option<String>,
        selector: String,
    },
    Category {
        class: String,
        category: Option<String>,
    },
    Protocol(String),
    Prefix(String),
}

/// Why a list cannot be resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObjcGenError {
    /// `E2000` `bindgen_unknown_api`.
    UnknownApi(String),
    /// `E1017` `bindgen_api_limit`.
    ApiLimit(String),
}

fn parse_entry(line: &str, number: usize) -> Result<(bool, Entry), ObjcGenError> {
    let bad = || {
        ObjcGenError::UnknownApi(format!(
            "line {number} of the API list: '{line}' is not an API name"
        ))
    };
    let (catch, rest) = match line.strip_prefix("catch ") {
        Some(rest) => (true, rest.trim()),
        None => (false, line),
    };
    let entry = if let Some(member) = rest.strip_prefix("-[").or_else(|| rest.strip_prefix("+[")) {
        let instance = rest.starts_with('-');
        let body = member.strip_suffix(']').ok_or_else(bad)?;
        let (owner, selector) = body.split_once(' ').ok_or_else(bad)?;
        let selector = selector.trim();
        let valid_selector = !selector.is_empty()
            && (ascii_identifier(selector)
                || selector.ends_with(':')
                    && selector
                        .split(':')
                        .filter(|piece| !piece.is_empty())
                        .all(ascii_identifier));
        if !valid_selector {
            return Err(bad());
        }
        let (class, category) = match owner.split_once('(') {
            Some((class, category)) => {
                let category = category.strip_suffix(')').ok_or_else(bad)?;
                if !ascii_identifier(category) {
                    return Err(bad());
                }
                (class, Some(category.to_owned()))
            }
            None => (owner, None),
        };
        if !ascii_identifier(class) {
            return Err(bad());
        }
        Entry::Member {
            instance,
            class: class.to_owned(),
            category,
            selector: selector.to_owned(),
        }
    } else if catch {
        if !ascii_identifier(rest) {
            return Err(bad());
        }
        Entry::Name(rest.to_owned())
    } else if let Some(name) = rest.strip_prefix("@protocol ") {
        let name = name.trim();
        if !ascii_identifier(name) {
            return Err(bad());
        }
        Entry::Protocol(name.to_owned())
    } else if let Some((class, category)) = rest.split_once('(') {
        let category = category.strip_suffix(')').ok_or_else(bad)?;
        if !ascii_identifier(class) || !(category == "*" || ascii_identifier(category)) {
            return Err(bad());
        }
        Entry::Category {
            class: class.to_owned(),
            category: (category != "*").then(|| category.to_owned()),
        }
    } else if let Some(prefix) = rest.strip_suffix('*') {
        if !ascii_identifier(prefix) {
            return Err(bad());
        }
        Entry::Prefix(prefix.to_owned())
    } else {
        if !ascii_identifier(rest) {
            return Err(bad());
        }
        Entry::Name(rest.to_owned())
    };
    Ok((catch, entry))
}

/// A member of a class: its selector and whether it is an instance method.
pub type MemberKey = (bool, String);

/// The declarations to generate: the listed ones with bodies, and their closure.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// Classes listed whole.
    pub class_bodies: BTreeSet<String>,
    /// Classes listed by members only.
    pub class_members: BTreeMap<String, BTreeSet<MemberKey>>,
    /// Every class to declare (with or without a body).
    pub classes: BTreeSet<String>,
    pub protocol_bodies: BTreeSet<String>,
    pub protocols: BTreeSet<String>,
    pub categories: BTreeSet<(String, String)>,
    /// Members listed from a category: `-[NSString(NSStringDrawing) drawAtPoint:]`.
    pub category_members: BTreeMap<(String, String), BTreeSet<MemberKey>>,
    pub functions: BTreeSet<String>,
    pub variables: BTreeSet<String>,
    pub enums: BTreeSet<String>,
    pub aliases: BTreeSet<String>,
    pub records: BTreeSet<String>,
    pub cf_types: BTreeSet<String>,
    pub constants: BTreeSet<String>,
    /// `catch` members (`(class, instance, selector)`) and functions.
    pub catch_members: BTreeSet<(String, bool, String)>,
    pub catch_functions: BTreeSet<String>,
}

impl Plan {
    fn size(&self) -> usize {
        self.classes.len()
            + self.protocols.len()
            + self.categories.len()
            + self.functions.len()
            + self.variables.len()
            + self.enums.len()
            + self.aliases.len()
            + self.records.len()
            + self.cf_types.len()
            + self.constants.len()
            + self
                .class_members
                .values()
                .map(BTreeSet::len)
                .sum::<usize>()
    }

    /// The modules that the plan writes.
    pub fn modules(&self, model: &Model) -> BTreeSet<String> {
        let mut modules = BTreeSet::new();
        for name in &self.classes {
            modules.insert(model.classes[name].source.module.clone());
        }
        for name in &self.protocols {
            modules.insert(model.protocols[name].source.module.clone());
        }
        for key in &self.categories {
            modules.insert(model.categories[key].source.module.clone());
        }
        for name in &self.functions {
            modules.insert(model.functions[name].source.module.clone());
        }
        for name in &self.variables {
            modules.insert(model.variables[name].source.module.clone());
        }
        for key in self.enums.iter().chain(&self.constants_enums(model)) {
            modules.insert(model.enums[key].source.module.clone());
        }
        for name in &self.aliases {
            modules.insert(model.typedefs[name].source.module.clone());
        }
        for tag in self.records.iter().chain(&self.cf_types) {
            modules.insert(model.records[tag].source.module.clone());
        }
        modules
    }

    fn constants_enums(&self, model: &Model) -> BTreeSet<String> {
        model
            .enums
            .values()
            .filter(|definition| {
                definition
                    .constants
                    .iter()
                    .any(|(name, _, _)| self.constants.contains(name))
            })
            .map(|definition| definition.key.clone())
            .collect()
    }

    /// The header directories (and product names) whose symbol graphs give the availability.
    pub fn directories(&self, model: &Model) -> BTreeSet<(String, String)> {
        let modules = self.modules(model);
        model
            .directories
            .iter()
            .filter(|(module, _)| modules.contains(*module))
            .flat_map(|(_, directories)| directories.iter().cloned())
            .collect()
    }
}

/// The members of a class's body (spec 3): its `@interface`, its named categories in the same
/// module, and the required members of its protocols that D14 told, each selector once.
struct BodyMember<'m> {
    method: &'m Method,
    /// The generic parameters in scope.
    type_params: &'m [String],
    /// The USR of the container whose symbol-graph entry gives the member's availability.
    container: String,
}

/// The members of a class's body: its own, those of its categories in its module, and the
/// required members of the protocols it adopts and of their base protocols. `bodies` names the
/// protocols written with a body (`Plan::protocol_bodies`): a base protocol's members join only
/// when it is one. `None` takes every base protocol, for names that do not depend on the list.
fn body_members<'m>(
    model: &'m Model,
    class: &'m Class,
    bodies: Option<&BTreeSet<String>>,
) -> Vec<BodyMember<'m>> {
    let mut seen: BTreeSet<MemberKey> = BTreeSet::new();
    let mut members = Vec::new();
    for method in &class.methods {
        if seen.insert((method.instance, method.selector.clone())) {
            members.push(BodyMember {
                method,
                type_params: &class.type_params,
                container: format!("c:objc(cs){}", class.name),
            });
        }
    }
    for ((owner, _), category) in model
        .categories
        .range((class.name.clone(), String::new())..)
    {
        if owner != &class.name {
            break;
        }
        if category.source.module != class.source.module {
            continue;
        }
        for method in &category.methods {
            if seen.insert((method.instance, method.selector.clone())) {
                members.push(BodyMember {
                    method,
                    type_params: &category.type_params,
                    container: format!("c:objc(cs){}", class.name),
                });
            }
        }
    }
    // G63: a class that adopts a protocol conforms to its base protocols too, and the checker
    // requires the required members that a base protocol written with a body declares (a base
    // written without one declares none). The adopted protocols come first, then their bases.
    let mut pending: std::collections::VecDeque<(&String, bool)> =
        class.protocols.iter().map(|name| (name, true)).collect();
    let mut visited: BTreeSet<&String> = BTreeSet::new();
    while let Some((protocol_name, adopted)) = pending.pop_front() {
        if !visited.insert(protocol_name) {
            continue;
        }
        let Some(protocol) = model.protocols.get(protocol_name) else {
            continue;
        };
        if adopted && !protocol.known {
            continue;
        }
        pending.extend(protocol.bases.iter().map(|base| (base, false)));
        if !protocol.known || !(adopted || bodies.is_none_or(|names| names.contains(protocol_name)))
        {
            continue;
        }
        for method in &protocol.methods {
            if method.optional == Some(false)
                && seen.insert((method.instance, method.selector.clone()))
            {
                members.push(BodyMember {
                    method,
                    type_params: &class.type_params,
                    container: format!("c:objc(pl){protocol_name}"),
                });
            }
        }
    }
    members
}

/// Every member in a class's naming scope (spec 4): the body and the categories of every module.
fn scope_members<'m>(model: &'m Model, class: &'m Class) -> Vec<BodyMember<'m>> {
    let mut members = body_members(model, class, None);
    let mut seen: BTreeSet<MemberKey> = members
        .iter()
        .map(|member| (member.method.instance, member.method.selector.clone()))
        .collect();
    for ((owner, _), category) in model
        .categories
        .range((class.name.clone(), String::new())..)
    {
        if owner != &class.name {
            break;
        }
        if category.source.module == class.source.module {
            continue;
        }
        for method in &category.methods {
            if seen.insert((method.instance, method.selector.clone())) {
                members.push(BodyMember {
                    method,
                    type_params: &category.type_params,
                    container: format!("c:objc(cs){}", class.name),
                });
            }
        }
    }
    members
}

/// The ancestors of a class from its base to the root, stopping at a missing class or a cycle.
fn ancestors<'m>(model: &'m Model, class: &'m Class) -> Vec<&'m Class> {
    let mut chain = Vec::new();
    let mut seen = BTreeSet::new();
    seen.insert(class.name.as_str());
    let mut current = class;
    while let Some(base) = current.super_name.as_deref() {
        let Some(next) = model.classes.get(base) else {
            break;
        };
        if !seen.insert(base) || chain.len() > 256 {
            break;
        }
        chain.push(next);
        current = next;
    }
    chain
}

/// Resolves the list on the model into a plan, with the closure of D11.
pub fn plan(model: &Model, api_text: &str) -> Result<Plan, ObjcGenError> {
    let mapper = Mapper::new(model);
    let mut plan = Plan::default();
    // G63: the protocols that the list writes with a body (`Plan::protocol_bodies`), known before
    // any entry that names a member looks it up, whatever the order of the lines: a class's body
    // has the required members of these base protocols, and `-[C sel]` finds them there.
    let bodies: BTreeSet<String> = api_text
        .lines()
        .enumerate()
        .filter_map(|(index, raw)| {
            let line = raw.split('#').next().unwrap_or("").trim();
            match parse_entry(line, index + 1) {
                Ok((_, Entry::Protocol(name))) if model.protocols.contains_key(&name) => Some(name),
                _ => None,
            }
        })
        .collect();
    let mut lines = BTreeSet::new();
    let mut any = false;
    for (index, raw) in api_text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        any = true;
        let number = index + 1;
        if !lines.insert(line.to_owned()) {
            return Err(ObjcGenError::UnknownApi(format!(
                "line {number} of the API list: '{line}' is listed twice"
            )));
        }
        let (catch, entry) = parse_entry(line, number)?;
        let unknown = |what: &str| {
            ObjcGenError::UnknownApi(format!(
                "line {number} of the API list: {what} is not in the frameworks read; check the spelling or add its --framework"
            ))
        };
        match entry {
            Entry::Name(name) => {
                if catch {
                    if !model.functions.contains_key(&name) {
                        return Err(unknown(&format!("C function '{name}'")));
                    }
                    plan.functions.insert(name.clone());
                    plan.catch_functions.insert(name);
                } else if model.classes.contains_key(&name) {
                    plan.class_bodies.insert(name.clone());
                    plan.classes.insert(name);
                } else if model.functions.contains_key(&name) {
                    plan.functions.insert(name);
                } else if model.variables.contains_key(&name) {
                    plan.variables.insert(name);
                } else if model
                    .typedefs
                    .get(&name)
                    .is_some_and(|typedef| typedef.source.written())
                {
                    plan.aliases.insert(name);
                } else if model
                    .enums
                    .get(&name)
                    .is_some_and(|definition| definition.source.written())
                {
                    plan.enums.insert(name);
                } else if model
                    .records
                    .get(&name)
                    .is_some_and(|record| record.source.written())
                {
                    plan.records.insert(name);
                } else if model.enums.values().any(|definition| {
                    definition.source.written()
                        && definition
                            .constants
                            .iter()
                            .any(|(constant, _, _)| *constant == name)
                }) {
                    plan.constants.insert(name);
                } else if model.protocols.contains_key(&name) {
                    return Err(ObjcGenError::UnknownApi(format!(
                        "line {number} of the API list: '{name}' is a protocol; write '@protocol {name}'"
                    )));
                } else {
                    return Err(unknown(&format!("'{name}'")));
                }
            }
            Entry::Member {
                instance,
                class,
                category,
                selector,
            } => {
                let key = (instance, selector.clone());
                // A member of the class's body, or of the nearest ancestor that declares it
                // (`+[NSWindow alloc]` is NSObject's): that declaration is the one generated.
                let owner = match &category {
                    Some(category) => model
                        .categories
                        .get(&(class.clone(), category.clone()))
                        .is_some_and(|c| {
                            c.methods
                                .iter()
                                .any(|m| m.instance == instance && m.selector == selector)
                        })
                        .then(|| class.clone()),
                    None => model.classes.get(&class).and_then(|c| {
                        std::iter::once(c)
                            .chain(ancestors(model, c))
                            .find(|candidate| {
                                body_members(model, candidate, Some(&bodies))
                                    .iter()
                                    .any(|m| {
                                        m.method.instance == instance
                                            && m.method.selector == selector
                                    })
                            })
                            .map(|candidate| candidate.name.clone())
                    }),
                };
                let Some(owner) = owner else {
                    return Err(unknown(&format!("member '{line}'")));
                };
                if catch {
                    plan.catch_members
                        .insert((owner.clone(), instance, selector.clone()));
                }
                match category {
                    Some(category) => {
                        plan.categories.insert((class.clone(), category.clone()));
                        plan.category_members
                            .entry((class.clone(), category))
                            .or_default()
                            .insert(key);
                    }
                    None => {
                        plan.class_members
                            .entry(owner.clone())
                            .or_default()
                            .insert(key);
                        plan.classes.insert(owner);
                    }
                }
                if model.classes.contains_key(&class) {
                    plan.classes.insert(class);
                }
            }
            Entry::Category { class, category } => {
                let matched: Vec<(String, String)> = model
                    .categories
                    .keys()
                    .filter(|(owner, name)| {
                        *owner == class && category.as_ref().is_none_or(|wanted| wanted == name)
                    })
                    .cloned()
                    .collect();
                if matched.is_empty() {
                    return Err(unknown(&format!("category '{line}'")));
                }
                plan.categories.extend(matched);
                // A category of a class that is only forward-declared is skipped when written.
                if model.classes.contains_key(&class) {
                    plan.classes.insert(class);
                }
            }
            Entry::Protocol(name) => {
                if !model.protocols.contains_key(&name) {
                    return Err(unknown(&format!("protocol '{name}'")));
                }
                plan.protocol_bodies.insert(name.clone());
                plan.protocols.insert(name);
            }
            Entry::Prefix(prefix) => {
                let mut matched = false;
                for definition in model
                    .enums
                    .values()
                    .filter(|definition| definition.source.written())
                {
                    for (constant, _, _) in &definition.constants {
                        if constant.starts_with(&prefix) {
                            plan.constants.insert(constant.clone());
                            matched = true;
                        }
                    }
                }
                for name in model
                    .functions
                    .keys()
                    .filter(|name| name.starts_with(&prefix))
                {
                    plan.functions.insert(name.clone());
                    matched = true;
                }
                for name in model
                    .variables
                    .keys()
                    .filter(|name| name.starts_with(&prefix))
                {
                    plan.variables.insert(name.clone());
                    matched = true;
                }
                if !matched {
                    return Err(unknown(&format!(
                        "no constant, function, or variable starting with '{prefix}'"
                    )));
                }
            }
        }
    }
    if !any {
        return Err(ObjcGenError::UnknownApi(
            "the API list has no entries".into(),
        ));
    }
    // Members listed by selector are bodies of their own; a class listed whole keeps all.
    for class in plan.class_bodies.clone() {
        plan.class_members.remove(&class);
    }
    close(model, &mapper, &mut plan)?;
    Ok(plan)
}

fn signature_types(
    mapper: &Mapper<'_>,
    method: &Method,
    type_params: &[String],
) -> Vec<Result<Tz, Skip>> {
    let mut types = Vec::new();
    for parameter in &method.parameters {
        types.push(
            parse_type(parameter)
                .ok_or_else(|| format!("unreadable type '{parameter}'"))
                .and_then(|ty| mapper.map(&ty, Pos::MemberParam, type_params, 0)),
        );
    }
    types.push(
        parse_type(&method.result)
            .ok_or_else(|| format!("unreadable type '{}'", method.result))
            .and_then(|ty| mapper.map(&ty, Pos::MemberResult, type_params, 0)),
    );
    types
}

fn objc_narrow_stack_pair(mapper: &Mapper<'_>, parameters: &[String]) -> Option<usize> {
    let params: Vec<crate::bindgen::AbiParam> = parameters
        .iter()
        .map(|parameter| {
            parse_type(parameter)
                .map(|ty| objc_abi_param(mapper, &ty, 0))
                .unwrap_or(crate::bindgen::AbiParam::Int {
                    count: 1,
                    narrow: false,
                })
        })
        .collect();
    crate::bindgen::narrow_stack_pair(&params)
}

fn scalar_abi_param(name: &str) -> crate::bindgen::AbiParam {
    match name {
        "bool" | "i8" | "i8u" | "i16" | "i16u" => crate::bindgen::AbiParam::Int {
            count: 1,
            narrow: true,
        },
        "f32" | "f64" => crate::bindgen::AbiParam::Float { count: 1 },
        _ => crate::bindgen::AbiParam::Int {
            count: 1,
            narrow: false,
        },
    }
}

fn objc_abi_param(mapper: &Mapper<'_>, ty: &QType, depth: usize) -> crate::bindgen::AbiParam {
    if depth > MAX_TYPEDEF_DEPTH {
        return crate::bindgen::AbiParam::Int {
            count: 1,
            narrow: false,
        };
    }
    match &ty.base {
        Base::Builtin(name) => scalar_abi_param(name),
        Base::Named(name) => {
            if bool_name(name) {
                return scalar_abi_param("bool");
            }
            if let Some(scalar) = known_scalar(name) {
                return scalar_abi_param(scalar);
            }
            mapper
                .typedef_target(name)
                .map(|target| objc_abi_param(mapper, &target, depth + 1))
                .unwrap_or(crate::bindgen::AbiParam::Int {
                    count: 1,
                    narrow: false,
                })
        }
        Base::Enum(tag) => {
            mapper
                .enum_scalar(tag)
                .map(scalar_abi_param)
                .unwrap_or(crate::bindgen::AbiParam::Int {
                    count: 1,
                    narrow: false,
                })
        }
        Base::Struct(tag) => {
            if let Some((float_kind, count)) = objc_hfa(mapper, tag, 0)
                && let Some(_) = float_kind
                && (1..=4).contains(&count)
            {
                return crate::bindgen::AbiParam::Float { count };
            }
            match objc_struct_layout(mapper, tag, 0) {
                Some((size, _)) if size <= 16 => crate::bindgen::AbiParam::Int {
                    count: size.div_ceil(8).max(1) as u8,
                    narrow: false,
                },
                _ => crate::bindgen::AbiParam::Int {
                    count: 1,
                    narrow: false,
                },
            }
        }
        _ => crate::bindgen::AbiParam::Int {
            count: 1,
            narrow: false,
        },
    }
}

fn objc_hfa(mapper: &Mapper<'_>, tag: &str, depth: usize) -> Option<(Option<&'static str>, u8)> {
    if depth > MAX_TYPEDEF_DEPTH {
        return None;
    }
    let fields = mapper.model.records.get(tag)?.fields.as_ref()?;
    let mut kind: Option<&'static str> = None;
    let mut count = 0u8;
    for field in fields {
        let ty = parse_type(&field.ty)?;
        let (fk, fc) = objc_field_hfa(mapper, &ty, depth + 1)?;
        if let Some(prev) = kind {
            if fk != Some(prev) {
                return None;
            }
        } else {
            kind = fk;
        }
        count = count.saturating_add(fc);
        if count > 4 {
            return None;
        }
    }
    Some((kind, count))
}

fn objc_field_hfa(
    mapper: &Mapper<'_>,
    ty: &QType,
    depth: usize,
) -> Option<(Option<&'static str>, u8)> {
    if depth > MAX_TYPEDEF_DEPTH {
        return None;
    }
    match &ty.base {
        Base::Builtin("f32") => Some((Some("f32"), 1)),
        Base::Builtin("f64") => Some((Some("f64"), 1)),
        Base::Named(name) => match known_scalar(name) {
            Some("f32") => Some((Some("f32"), 1)),
            Some("f64") => Some((Some("f64"), 1)),
            Some(_) => None,
            None => objc_field_hfa(mapper, &mapper.typedef_target(name)?, depth + 1),
        },
        Base::Struct(tag) => objc_hfa(mapper, tag, depth + 1),
        _ => None,
    }
}

fn objc_struct_layout(mapper: &Mapper<'_>, tag: &str, depth: usize) -> Option<(usize, usize)> {
    if depth > MAX_TYPEDEF_DEPTH {
        return None;
    }
    let fields = mapper.model.records.get(tag)?.fields.as_ref()?;
    let mut size = 0usize;
    let mut align = 1usize;
    for field in fields {
        let ty = parse_type(&field.ty)?;
        let (fsize, falign) = objc_field_layout(mapper, &ty, depth + 1)?;
        align = align.max(falign);
        size = size.next_multiple_of(falign) + fsize;
    }
    Some((size.next_multiple_of(align), align))
}

fn objc_field_layout(mapper: &Mapper<'_>, ty: &QType, depth: usize) -> Option<(usize, usize)> {
    if depth > MAX_TYPEDEF_DEPTH {
        return None;
    }
    match &ty.base {
        Base::Builtin(name) => Some(scalar_size_align(name)),
        Base::Named(name) => {
            if bool_name(name) {
                return Some((1, 1));
            }
            if let Some(scalar) = known_scalar(name) {
                return Some(scalar_size_align(scalar));
            }
            objc_field_layout(mapper, &mapper.typedef_target(name)?, depth + 1)
        }
        Base::Enum(tag) => Some(scalar_size_align(mapper.enum_scalar(tag)?)),
        Base::Struct(tag) => objc_struct_layout(mapper, tag, depth + 1),
        _ => Some((8, 8)),
    }
}

fn scalar_size_align(name: &str) -> (usize, usize) {
    match name {
        "bool" | "i8" | "i8u" => (1, 1),
        "i16" | "i16u" => (2, 2),
        "i32" | "i32u" | "f32" => (4, 4),
        _ => (8, 8),
    }
}

fn function_types(mapper: &Mapper<'_>, function: &Function) -> Vec<Result<Tz, Skip>> {
    let mut types = Vec::new();
    for parameter in &function.parameters {
        types.push(
            parse_type(parameter)
                .ok_or_else(|| format!("unreadable type '{parameter}'"))
                .and_then(|ty| mapper.map(&ty, Pos::FnParam, &[], 0)),
        );
    }
    types.push(
        parse_type(&function.result)
            .ok_or_else(|| format!("unreadable type '{}'", function.result))
            .and_then(|ty| mapper.map(&ty, Pos::FnResult, &[], 0)),
    );
    types
}

fn variable_type(mapper: &Mapper<'_>, variable: &Variable) -> Result<Tz, Skip> {
    parse_type(&variable.ty)
        .ok_or_else(|| format!("unreadable type '{}'", variable.ty))
        .and_then(|ty| mapper.map(&ty, Pos::Data, &[], 0))
}

/// Adds the declarations that the planned signatures and fields name (D11).
fn close(model: &Model, mapper: &Mapper<'_>, plan: &mut Plan) -> Result<(), ObjcGenError> {
    let mut references: Vec<(RefKind, String)> = Vec::new();
    let collect = |types: Vec<Result<Tz, Skip>>, references: &mut Vec<(RefKind, String)>| {
        for ty in types.into_iter().flatten() {
            ty.references(references);
        }
    };
    for name in &plan.class_bodies {
        let class = &model.classes[name];
        for member in body_members(model, class, Some(&plan.protocol_bodies)) {
            collect(
                signature_types(mapper, member.method, member.type_params),
                &mut references,
            );
        }
    }
    for (name, keys) in &plan.class_members {
        let class = &model.classes[name];
        for member in body_members(model, class, Some(&plan.protocol_bodies)) {
            if keys.contains(&(member.method.instance, member.method.selector.clone())) {
                collect(
                    signature_types(mapper, member.method, member.type_params),
                    &mut references,
                );
            }
        }
    }
    for key in &plan.categories {
        let category = &model.categories[key];
        let selected = plan.category_members.get(key);
        for method in &category.methods {
            if selected
                .is_none_or(|keys| keys.contains(&(method.instance, method.selector.clone())))
            {
                collect(
                    signature_types(mapper, method, &category.type_params),
                    &mut references,
                );
            }
        }
    }
    for name in &plan.protocol_bodies {
        for method in &model.protocols[name].methods {
            collect(signature_types(mapper, method, &[]), &mut references);
        }
    }
    for name in &plan.functions {
        collect(
            function_types(mapper, &model.functions[name]),
            &mut references,
        );
    }
    for name in &plan.variables {
        collect(
            vec![variable_type(mapper, &model.variables[name])],
            &mut references,
        );
    }
    for name in plan.aliases.clone() {
        references.push((RefKind::Alias, name));
    }
    for tag in plan.records.clone() {
        references.push((RefKind::Record, tag));
    }
    for key in plan.enums.clone() {
        references.push((RefKind::Enum, key));
    }
    for protocol in plan.protocols.clone() {
        references.push((RefKind::Protocol, protocol));
    }
    let mut visited: BTreeSet<(RefKind, String)> = BTreeSet::new();
    while let Some((kind, key)) = references.pop() {
        if !visited.insert((kind, key.clone())) {
            continue;
        }
        if plan.size() > MAX_API_CLOSURE {
            return Err(ObjcGenError::ApiLimit(format!(
                "the API list's closure exceeds {MAX_API_CLOSURE} declarations; list fewer APIs"
            )));
        }
        match kind {
            RefKind::Class => {
                plan.classes.insert(key);
            }
            RefKind::Protocol => {
                plan.protocols.insert(key.clone());
                for base in &model.protocols[&key].bases {
                    if model.protocols.contains_key(base) {
                        references.push((RefKind::Protocol, base.clone()));
                    }
                }
            }
            RefKind::Record => {
                plan.records.insert(key.clone());
                if let Ok(fields) = mapper.record_fields(&model.records[&key], 0) {
                    for (_, ty) in fields {
                        ty.references(&mut references);
                    }
                }
            }
            RefKind::Alias => {
                plan.aliases.insert(key.clone());
                // An alias of an enum brings the enum's constants.
                if let Some(target) = parse_type(&model.typedefs[&key].ty)
                    && let Base::Enum(tag) = target.base
                    && model.enums.contains_key(&tag)
                {
                    references.push((RefKind::Enum, tag));
                }
                // A listed typedef of a struct, a CF type, or another typedef brings what it names.
                let named = QType {
                    base: Base::Named(key.clone()),
                    quals: Quals::default(),
                };
                if let Ok(ty) = mapper.map(&named, Pos::FnResult, &[], 0) {
                    ty.references(&mut references);
                }
            }
            RefKind::Enum => {
                plan.enums.insert(key);
            }
            RefKind::Cf => {
                plan.cf_types.insert(key);
            }
        }
    }
    // Every class declared needs its base chain, also those listed whole.
    for name in plan.classes.clone() {
        for ancestor in ancestors(model, &model.classes[&name]) {
            plan.classes.insert(ancestor.name.clone());
        }
    }
    if plan.size() > MAX_API_CLOSURE {
        return Err(ObjcGenError::ApiLimit(format!(
            "the API list's closure exceeds {MAX_API_CLOSURE} declarations; list fewer APIs"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Member names over the whole model (D2)

/// The names of one class's naming scope and its ancestors'.
#[derive(Clone, Debug, Default)]
struct ScopeNames {
    /// Every name taken in the chain.
    taken: BTreeSet<String>,
    /// The base names (before `class_` and suffixes) of the instance methods in the chain.
    instance_bases: BTreeSet<String>,
    /// Each member of the chain: its name and its signature.
    members: BTreeMap<MemberKey, (String, String)>,
}

fn signature_text(types: &[Result<Tz, Skip>], method: &Method) -> String {
    if types.iter().all(Result::is_ok) {
        types
            .iter()
            .flatten()
            .map(|ty| ty.render(""))
            .collect::<Vec<_>>()
            .join(" -> ")
    } else {
        format!("{} ({})", method.result, method.parameters.join(", "))
    }
}

/// Names the members of a scope on top of `inherited` (spec 4): the selector's pieces in
/// snake_case, `class_` for a class method that an instance method's name takes, `_2`, `_3` for
/// the rest of a collision in the order instance, class, selector bytes, and a redeclaration with
/// the same signature keeps its base's name.
fn name_scope(inherited: &ScopeNames, members: &[(MemberKey, String)]) -> ScopeNames {
    let mut names = inherited.clone();
    for ((instance, selector), _) in members {
        if *instance {
            names.instance_bases.insert(selector_name(selector));
        }
    }
    let mut ordered: Vec<&(MemberKey, String)> = members.iter().collect();
    ordered.sort_by(|a, b| (!a.0.0, &a.0.1).cmp(&(!b.0.0, &b.0.1)));
    for ((instance, selector), signature) in ordered {
        let key = (*instance, selector.clone());
        if let Some((name, inherited_signature)) = inherited.members.get(&key)
            && inherited_signature == signature
        {
            names.members.insert(key, (name.clone(), signature.clone()));
            continue;
        }
        let mut base = selector_name(selector);
        if !instance && names.instance_bases.contains(&base) {
            base = format!("class_{base}");
        }
        let mut candidate = base.clone();
        let mut suffix = 1;
        while names.taken.contains(&candidate) {
            suffix += 1;
            candidate = format!("{base}_{suffix}");
        }
        let mut name = value_name(candidate.clone());
        while name != candidate && names.taken.contains(&name) {
            suffix += 1;
            candidate = format!("{base}_{suffix}");
            name = value_name(candidate.clone());
        }
        names.taken.insert(candidate);
        names.taken.insert(name.clone());
        names.members.insert(key, (name, signature.clone()));
    }
    names
}

struct Namer<'m> {
    model: &'m Model,
    mapper: &'m Mapper<'m>,
    classes: BTreeMap<String, Rc<ScopeNames>>,
    protocols: BTreeMap<String, Rc<ScopeNames>>,
}

impl<'m> Namer<'m> {
    fn class(&mut self, name: &str) -> Rc<ScopeNames> {
        if let Some(names) = self.classes.get(name) {
            return names.clone();
        }
        let class = &self.model.classes[name];
        let chain = ancestors(self.model, class);
        let mut inherited = Rc::new(ScopeNames::default());
        // From the root down, so each class sees its ancestors' names.
        for ancestor in chain.iter().rev() {
            inherited = match self.classes.get(&ancestor.name) {
                Some(names) => names.clone(),
                None => {
                    let names = Rc::new(self.scope(&inherited, ancestor));
                    self.classes.insert(ancestor.name.clone(), names.clone());
                    names
                }
            };
        }
        let names = Rc::new(self.scope(&inherited, class));
        self.classes.insert(name.to_owned(), names.clone());
        names
    }

    fn scope(&self, inherited: &ScopeNames, class: &Class) -> ScopeNames {
        let members: Vec<(MemberKey, String)> = scope_members(self.model, class)
            .iter()
            .map(|member| {
                let types = signature_types(self.mapper, member.method, member.type_params);
                (
                    (member.method.instance, member.method.selector.clone()),
                    signature_text(&types, member.method),
                )
            })
            .collect();
        name_scope(inherited, &members)
    }

    fn protocol(&mut self, name: &str, depth: usize) -> Rc<ScopeNames> {
        if let Some(names) = self.protocols.get(name) {
            return names.clone();
        }
        let protocol = &self.model.protocols[name];
        let mut inherited = ScopeNames::default();
        if depth < 64 {
            for base in &protocol.bases {
                if self.model.protocols.contains_key(base) && base != name {
                    let base_names = self.protocol(base, depth + 1);
                    inherited.taken.extend(base_names.taken.iter().cloned());
                    inherited
                        .instance_bases
                        .extend(base_names.instance_bases.iter().cloned());
                    for (key, value) in &base_names.members {
                        inherited
                            .members
                            .entry(key.clone())
                            .or_insert_with(|| value.clone());
                    }
                }
            }
        }
        let members: Vec<(MemberKey, String)> = protocol
            .methods
            .iter()
            .map(|method| {
                let types = signature_types(self.mapper, method, &[]);
                (
                    (method.instance, method.selector.clone()),
                    signature_text(&types, method),
                )
            })
            .collect();
        let names = Rc::new(name_scope(&inherited, &members));
        self.protocols.insert(name.to_owned(), names.clone());
        names
    }
}

// ---------------------------------------------------------------------------
// Output

/// What the first lines of each generated file record.
#[derive(Clone, Debug)]
pub struct ObjcHeaderInfo<'a> {
    /// `macosx27.2 (26B118)`.
    pub sdk: &'a str,
    pub clang_version: &'a str,
    /// `arm64-apple-macosx12.0`.
    pub target: &'a str,
    pub api_name: &'a str,
    pub api_sha256: &'a str,
    pub min_version: Version,
}

/// A declaration that bindgen did not generate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjcSkipped {
    pub name: String,
    pub reason: String,
    pub position: Position,
}

/// The generated modules (`AppKit.tz` → text) and the skipped declarations.
#[derive(Clone, Debug, Default)]
pub struct ObjcGenerated {
    pub files: BTreeMap<String, String>,
    pub skipped: Vec<ObjcSkipped>,
}

#[derive(Default)]
struct ModuleOut {
    constants: Vec<(String, String)>,
    aliases: Vec<(String, String)>,
    records: Vec<(String, String)>,
    cf_types: Vec<(String, String)>,
    protocols: Vec<(String, String)>,
    classes: Vec<((usize, String), String)>,
    categories: Vec<(String, String)>,
    functions: Vec<(String, String)>,
    data: Vec<(String, String)>,
    types_taken: BTreeSet<String>,
    values_taken: BTreeSet<String>,
    /// The framework of the module's categories, which take no `@link` (M24 D1).
    framework: Option<String>,
}

fn version_text(version: Version) -> String {
    if version.2 == 0 {
        format!("{}.{}", version.0, version.1)
    } else {
        format!("{}.{}.{}", version.0, version.1, version.2)
    }
}

fn skipped_line(indent: &str, name: &str, reason: &str) -> String {
    format!(
        "{indent}// skipped {}: {}",
        sanitize(name),
        sanitize(reason)
    )
}

fn link_attribute(link: &Link) -> Option<String> {
    match link {
        Link::Framework(name) => Some(format!("@link(framework = \"{name}\")")),
        Link::Library(name) => Some(format!("@link(\"{name}\")")),
        Link::None => None,
    }
}

fn reserved_symbol(name: &str) -> bool {
    crate::abi::RESERVED_SYMBOL_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || crate::abi::RESERVED_HOST_SYMBOLS.contains(&name)
}

fn wrap_integer(value: i128, scalar: &str) -> Option<i128> {
    let (bits, signed) = match scalar {
        "i8" => (8, true),
        "i8u" => (8, false),
        "i16" => (16, true),
        "i16u" => (16, false),
        "i32" => (32, true),
        "i32u" => (32, false),
        "i64" => (64, true),
        "i64u" => (64, false),
        _ => return None,
    };
    let modulus = 1i128 << bits;
    let wrapped = value.rem_euclid(modulus);
    Some(if signed && wrapped >= modulus / 2 {
        wrapped - modulus
    } else {
        wrapped
    })
}

struct Renderer<'m> {
    model: &'m Model,
    plan: &'m Plan,
    mapper: &'m Mapper<'m>,
    namer: Namer<'m>,
    availability: &'m BTreeMap<String, Availability>,
    min: Version,
    skipped: Vec<ObjcSkipped>,
    modules: BTreeMap<String, ModuleOut>,
    unavailable_classes: BTreeSet<String>,
    children: BTreeMap<String, Vec<String>>,
    main_memo: BTreeMap<String, bool>,
    /// The members each planned class emits, with their signatures.
    emitted: BTreeMap<String, BTreeMap<MemberKey, String>>,
    /// The listed `catch` members, and the ancestors' members that stand for them.
    catch_members: BTreeSet<(String, bool, String)>,
}

enum Thread {
    Default,
    Main,
    Sync,
}

impl<'m> Renderer<'m> {
    fn module(&mut self, name: &str) -> &mut ModuleOut {
        self.modules.entry(name.to_owned()).or_default()
    }

    fn skip(&mut self, name: String, reason: String, position: &Position) {
        self.skipped.push(ObjcSkipped {
            name,
            reason,
            position: position.clone(),
        });
    }

    fn availability_of(&self, usr: &str) -> Option<&Availability> {
        self.availability.get(usr)
    }

    fn unavailable(&self, availability: Option<&Availability>) -> bool {
        availability.is_some_and(|a| {
            a.unavailable || a.obsoleted.is_some_and(|obsoleted| obsoleted <= self.min)
        })
    }

    fn newer(&self, availability: Option<&Availability>) -> Option<Version> {
        availability
            .and_then(|a| a.introduced)
            .filter(|introduced| *introduced > self.min)
    }

    fn deprecated_note(availability: Option<&Availability>, indent: &str) -> Option<String> {
        availability
            .and_then(|a| a.deprecated)
            .map(|version| format!("{indent}// deprecated in macOS {}", version_text(version)))
    }

    fn main_actor(&mut self, name: &str) -> bool {
        if let Some(main) = self.main_memo.get(name) {
            return *main;
        }
        let class = &self.model.classes[name];
        let main = class.main_actor
            || ancestors(self.model, class)
                .iter()
                .any(|ancestor| ancestor.main_actor);
        self.main_memo.insert(name.to_owned(), main);
        main
    }

    /// D3 with M01's rule that a class with a `sync` base is `sync`: a class is `sync` only when it
    /// and every class derived from it in the model are `@Sendable` themselves and not `main`.
    fn thread(&mut self, name: &str) -> Thread {
        if self.main_actor(name) {
            return Thread::Main;
        }
        let mut pending = vec![name.to_owned()];
        let mut seen = BTreeSet::new();
        while let Some(current) = pending.pop() {
            if !seen.insert(current.clone()) {
                continue;
            }
            let sendable = self
                .model
                .classes
                .get(&current)
                .is_some_and(|class| class.sendable);
            if !sendable || self.main_actor(&current) {
                return Thread::Default;
            }
            if let Some(children) = self.children.get(&current) {
                pending.extend(children.iter().cloned());
            }
        }
        Thread::Sync
    }

    /// The nearest declared, available ancestor, or `ObjC.Object`.
    fn base_of(&self, class: &'m Class) -> Option<&'m Class> {
        ancestors(self.model, class).into_iter().find(|ancestor| {
            self.plan.classes.contains(&ancestor.name)
                && !self.unavailable_classes.contains(&ancestor.name)
                && self.mapper.owns(
                    &ancestor.source.module,
                    &class_type_name(&ancestor.name),
                    RefKind::Class,
                    &ancestor.name,
                )
        })
    }

    fn class_ref(&self, name: &str, module: &str) -> String {
        let class = &self.model.classes[name];
        let tsuzuri = class_type_name(name);
        if class.source.module == module {
            tsuzuri
        } else {
            format!("{}.{tsuzuri}", class.source.module)
        }
    }

    /// Why a member is not generated, if it is not, and its mapped types.
    fn member_skip(
        &self,
        method: &Method,
        type_params: &[String],
        container: &str,
        protocol: bool,
    ) -> (Option<String>, Vec<Result<Tz, Skip>>) {
        let availability = self.availability_of(&member_usr(method, container));
        let reason = if method.variadic {
            Some("variadic method".to_owned())
        } else if method.direct {
            Some("objc_direct method".to_owned())
        } else if method.consumed {
            Some("consumed argument".to_owned())
        } else if method.inner_pointer {
            Some("inner pointer result".to_owned())
        } else if method.family_override {
            // The selector's family decides ownership in M01 and M02; the attribute changes it.
            Some("objc_method_family override".to_owned())
        } else if method.instance && method.selector == "dealloc" {
            Some("dealloc is called by the runtime".to_owned())
        } else if method.unavailable || self.unavailable(availability) {
            Some("unavailable on macOS".to_owned())
        } else if method.selector.starts_with('_') {
            Some("private name".to_owned())
        } else if protocol && method.optional.is_none() {
            Some("cannot tell @optional members".to_owned())
        } else {
            None
        };
        let types = signature_types(self.mapper, method, type_params);
        let reason = reason
            .or_else(|| types.iter().find_map(|ty| ty.as_ref().err().cloned()))
            .or_else(|| {
                let mut references = Vec::new();
                for ty in types.iter().flatten() {
                    ty.references(&mut references);
                }
                references.into_iter().find_map(|(kind, key)| {
                    (kind == RefKind::Class && self.unavailable_classes.contains(&key))
                        .then(|| format!("class '{key}' is unavailable on macOS"))
                })
            });
        (reason, types)
    }

    /// Renders a member, or its `// skipped` line. `catch` wraps the result in `Result`.
    #[allow(clippy::too_many_arguments)]
    fn member(
        &mut self,
        owner: &str,
        method: &Method,
        type_params: &[String],
        container: &str,
        name: &str,
        module: &str,
        catch: bool,
        protocol: bool,
    ) -> Vec<String> {
        let display = format!(
            "{}[{owner} {}]",
            if method.instance { '-' } else { '+' },
            method.selector
        );
        let usr = member_usr(method, container);
        let availability = self.availability_of(&usr).cloned();
        // A member introduced with its container needs no note of its own.
        let container_introduced = self.availability_of(container).and_then(|a| a.introduced);
        let (reason, types) = self.member_skip(method, type_params, container, protocol);
        if let Some(reason) = reason {
            self.skip(display, reason.clone(), &method.position);
            return vec![skipped_line("    ", &method.selector, &reason)];
        }
        let mut lines = Vec::new();
        if let Some(version) = self.newer(availability.as_ref())
            && container_introduced.is_none_or(|container| version > container)
        {
            lines.push(format!("    // macOS {}", version_text(version)));
        }
        lines.extend(Self::deprecated_note(availability.as_ref(), "    "));
        let types: Vec<Tz> = types.into_iter().flatten().collect();
        let (result, parameters) = types.split_last().expect("a signature has a result");
        let mut attributes = String::new();
        match method.ownership {
            Some(Ownership::Retained) if result.takes_ownership_attribute() => {
                attributes.push_str("@returns_retained ")
            }
            Some(Ownership::NotRetained) if result.takes_ownership_attribute() => {
                attributes.push_str("@returns_not_retained ")
            }
            _ => {}
        }
        if protocol && method.optional == Some(true) {
            attributes.push_str("optional ");
        }
        if !method.instance {
            attributes.push_str("class ");
        }
        let selector = if name == method.selector {
            String::new()
        } else {
            format!("\"{}\" ", method.selector)
        };
        let mut rendered: Vec<String> = parameters.iter().map(|ty| ty.render(module)).collect();
        if rendered.is_empty() {
            rendered.push("unit".into());
        }
        let mut result_text = result.render(module);
        if catch {
            result_text = format!("Result<{result_text}, ObjC.Exception>");
        }
        rendered.push(result_text);
        lines.push(format!(
            "    {attributes}{selector}{name} :: {}",
            rendered.join(" -> ")
        ));
        lines
    }

    fn class(&mut self, name: &str) {
        let class = &self.model.classes[name];
        let module = class.source.module.clone();
        let depth = ancestors(self.model, class).len();
        if self.unavailable_classes.contains(name) {
            self.skip(
                name.to_owned(),
                "unavailable on macOS".into(),
                &class.position,
            );
            let line = skipped_line("", name, "unavailable on macOS");
            self.module(&module)
                .classes
                .push(((depth, name.to_owned()), line));
            return;
        }
        if name.starts_with('_') {
            self.skip(name.to_owned(), "private name".into(), &class.position);
            let line = skipped_line("", name, "private name");
            self.module(&module)
                .classes
                .push(((depth, name.to_owned()), line));
            return;
        }
        let tsuzuri = class_type_name(name);
        if !self.mapper.owns(&module, &tsuzuri, RefKind::Class, name) {
            self.skip(name.to_owned(), "name collision".into(), &class.position);
            let line = skipped_line("", name, "name collision");
            self.module(&module)
                .classes
                .push(((depth, name.to_owned()), line));
            return;
        }
        let availability = self.availability_of(&format!("c:objc(cs){name}")).cloned();
        let mut lines = Vec::new();
        lines.extend(Self::deprecated_note(availability.as_ref(), ""));
        if self.newer(availability.as_ref()).is_some() {
            lines.push("@weak".to_owned());
        }
        lines.extend(link_attribute(&class.source.link));
        let runtime = if tsuzuri == name {
            String::new()
        } else {
            format!("\"{name}\" ")
        };
        let thread = match self.thread(name) {
            Thread::Default => "",
            Thread::Main => "main ",
            Thread::Sync => "sync ",
        };
        let base = match self.base_of(class) {
            Some(base) => self.class_ref(&base.name, &module),
            None => "ObjC.Object".to_owned(),
        };
        let full = self.plan.class_bodies.contains(name);
        let mut with = Vec::new();
        if full {
            let mut protocols: Vec<&String> = class.protocols.iter().collect();
            protocols.sort();
            protocols.dedup();
            for protocol in protocols {
                if self.plan.protocols.contains(protocol)
                    && self.model.protocols.get(protocol).is_some_and(|p| p.known)
                    && let Some(ty) = self.mapper.protocol_type(protocol)
                {
                    with.push(ty.render(&module));
                }
            }
        }
        let with = if with.is_empty() {
            String::new()
        } else {
            format!(" with {}", with.join(", "))
        };
        let header = format!("extern {runtime}class {thread}{tsuzuri} : {base}{with}");
        let selected = self.plan.class_members.get(name).cloned();
        if !full && selected.is_none() {
            lines.push(header);
            self.module(&module)
                .classes
                .push(((depth, name.to_owned()), lines.join("\n")));
            return;
        }
        lines.push(format!("{header} {{"));
        let names = self.namer.class(name);
        let mut members = body_members(self.model, class, Some(&self.plan.protocol_bodies));
        members.sort_by(|a, b| {
            (a.method.instance, &a.method.selector).cmp(&(b.method.instance, &b.method.selector))
        });
        // A redeclaration of a member that an emitted ancestor already has is left out.
        let ancestor_members: BTreeMap<MemberKey, String> = ancestors(self.model, class)
            .iter()
            .filter_map(|ancestor| self.emitted.get(&ancestor.name))
            .flat_map(|members| members.iter().map(|(k, v)| (k.clone(), v.clone())))
            .collect();
        for member in members {
            let key = (member.method.instance, member.method.selector.clone());
            if selected.as_ref().is_some_and(|keys| !keys.contains(&key)) {
                continue;
            }
            let Some((member_name, signature)) = names.members.get(&key).cloned() else {
                continue;
            };
            if ancestor_members.get(&key) == Some(&signature) {
                continue;
            }
            let catch = self
                .catch_members
                .contains(&(name.to_owned(), key.0, key.1.clone()));
            let rendered = self.member(
                name,
                member.method,
                member.type_params,
                &member.container,
                &member_name,
                &module,
                catch,
                false,
            );
            lines.extend(rendered);
        }
        lines.push("}".to_owned());
        self.module(&module)
            .classes
            .push(((depth, name.to_owned()), lines.join("\n")));
    }

    fn category(&mut self, key: &(String, String)) {
        let category = &self.model.categories[key];
        let module = category.source.module.clone();
        let (class_name, category_name) = key;
        let display = format!("{class_name}({category_name})");
        let class_module = self
            .model
            .classes
            .get(class_name)
            .map(|class| class.source.module.clone());
        // A category in its class's module is part of a class listed whole.
        if class_module.as_deref() == Some(module.as_str())
            && self.plan.class_bodies.contains(class_name)
        {
            return;
        }
        let reason = if !self.model.classes.contains_key(class_name) {
            Some(format!(
                "class '{class_name}' has no definition in the frameworks read"
            ))
        } else if self.unavailable_classes.contains(class_name) {
            Some("unavailable on macOS".to_owned())
        } else if category_name.starts_with('_') || class_name.starts_with('_') {
            Some("private name".to_owned())
        } else if !self.mapper.owns(
            &self.model.classes[class_name].source.module,
            &class_type_name(class_name),
            RefKind::Class,
            class_name,
        ) {
            Some(format!(
                "class '{class_name}' is not generated: name collision"
            ))
        } else if self
            .mapper
            .owners
            .contains_key(&(module.clone(), type_name(category_name.clone())))
            || !self
                .module(&module)
                .types_taken
                .insert(type_name(category_name.clone()))
        {
            Some("name collision".to_owned())
        } else {
            None
        };
        if let Some(reason) = reason {
            self.skip(display.clone(), reason.clone(), &category.position);
            let line = skipped_line("", &display, &reason);
            self.module(&module)
                .categories
                .push((category_name.clone(), line));
            return;
        }
        if let Link::Framework(framework) = &category.source.link {
            self.module(&module)
                .framework
                .get_or_insert_with(|| framework.clone());
        }
        let class_ref = self.class_ref(class_name, &module);
        let mut lines = vec![format!(
            "extern category {} : {class_ref} {{",
            type_name(category_name.clone())
        )];
        let names = self.namer.class(class_name);
        let in_class = self.emitted.get(class_name).cloned().unwrap_or_default();
        let selected = self.plan.category_members.get(key).cloned();
        let mut methods: Vec<&Method> = category.methods.iter().collect();
        methods.sort_by(|a, b| (a.instance, &a.selector).cmp(&(b.instance, &b.selector)));
        let container = format!("c:objc(cs){class_name}");
        for method in methods {
            let member_key = (method.instance, method.selector.clone());
            if selected
                .as_ref()
                .is_some_and(|keys| !keys.contains(&member_key))
                || in_class.contains_key(&member_key)
            {
                continue;
            }
            let Some((member_name, _)) = names.members.get(&member_key).cloned() else {
                continue;
            };
            let catch = self.catch_members.contains(&(
                class_name.clone(),
                member_key.0,
                member_key.1.clone(),
            ));
            let rendered = self.member(
                &display,
                method,
                &category.type_params,
                &container,
                &member_name,
                &module,
                catch,
                false,
            );
            lines.extend(rendered);
        }
        lines.push("}".to_owned());
        self.module(&module)
            .categories
            .push((category_name.clone(), lines.join("\n")));
    }

    fn protocol(&mut self, name: &str) {
        let protocol = &self.model.protocols[name];
        let module = protocol.source.module.clone();
        let Some(Tz::Named { name: tsuzuri, .. }) = self.mapper.protocol_type(name) else {
            let reason = if name.starts_with('_') {
                "private name"
            } else {
                "name collision"
            };
            self.skip(
                format!("@protocol {name}"),
                reason.into(),
                &protocol.position,
            );
            let line = skipped_line("", &format!("@protocol {name}"), reason);
            self.module(&module).protocols.push((name.to_owned(), line));
            return;
        };
        if !self.module(&module).types_taken.insert(tsuzuri.clone()) {
            self.skip(
                format!("@protocol {name}"),
                "name collision".into(),
                &protocol.position,
            );
            let line = skipped_line("", &format!("@protocol {name}"), "name collision");
            self.module(&module).protocols.push((name.to_owned(), line));
            return;
        }
        let availability = self.availability_of(&format!("c:objc(pl){name}")).cloned();
        let mut lines = Vec::new();
        lines.extend(Self::deprecated_note(availability.as_ref(), ""));
        let runtime = if tsuzuri == name {
            String::new()
        } else {
            format!("\"{name}\" ")
        };
        let bases: Vec<String> = protocol
            .bases
            .iter()
            .filter(|base| self.plan.protocols.contains(*base))
            .filter_map(|base| self.mapper.protocol_type(base))
            .map(|ty| ty.render(&module))
            .collect();
        let bases = if bases.is_empty() {
            String::new()
        } else {
            format!(" : {}", bases.join(", "))
        };
        let header = format!("extern {runtime}protocol {tsuzuri}{bases}");
        let body = self.plan.protocol_bodies.contains(name);
        if body && !protocol.known {
            let display = format!("@protocol {name}");
            self.skip(
                display.clone(),
                "cannot tell @optional members".into(),
                &protocol.position,
            );
            lines.push(skipped_line(
                "",
                &format!("{display} members"),
                "cannot tell @optional members",
            ));
        }
        if !body || !protocol.known {
            lines.push(header);
            self.module(&module)
                .protocols
                .push((name.to_owned(), lines.join("\n")));
            return;
        }
        lines.push(format!("{header} {{"));
        let names = self.namer.protocol(name, 0);
        let mut methods: Vec<&Method> = protocol.methods.iter().collect();
        methods.sort_by(|a, b| (a.instance, &a.selector).cmp(&(b.instance, &b.selector)));
        let container = format!("c:objc(pl){name}");
        let display = format!("@protocol {name}");
        for method in methods {
            let key = (method.instance, method.selector.clone());
            let Some((member_name, _)) = names.members.get(&key).cloned() else {
                continue;
            };
            let rendered = self.member(
                &display,
                method,
                &[],
                &container,
                &member_name,
                &module,
                false,
                true,
            );
            lines.extend(rendered);
        }
        lines.push("}".to_owned());
        self.module(&module)
            .protocols
            .push((name.to_owned(), lines.join("\n")));
    }

    fn function(&mut self, name: &str) {
        let function = &self.model.functions[name];
        let module = function.source.module.clone();
        let availability = self.availability_of(&format!("c:@F@{name}")).cloned();
        let tsuzuri = value_name(objc_snake_case(name));
        let types = function_types(self.mapper, function);
        let reason = if function.static_storage {
            Some("static function".to_owned())
        } else if function.inline {
            Some("inline function".to_owned())
        } else if function.variadic {
            Some("variadic function".to_owned())
        } else if !function.prototype {
            Some("function without a prototype".to_owned())
        } else if function.consumed {
            Some("consumed argument".to_owned())
        } else if function.asm_label {
            Some("asm label".to_owned())
        } else if reserved_symbol(name) {
            Some("reserved symbol name".to_owned())
        } else if function.unavailable || self.unavailable(availability.as_ref()) {
            Some("unavailable on macOS".to_owned())
        } else if let Some(reason) = types.iter().find_map(|ty| ty.as_ref().err().cloned()) {
            Some(reason)
        } else if let Some(number) = objc_narrow_stack_pair(self.mapper, &function.parameters) {
            Some(format!(
                "parameter {number} is a bool or 8-/16-bit integer packed on the stack on Apple arm64"
            ))
        } else if !self.module(&module).values_taken.insert(tsuzuri.clone()) {
            Some("name collision".to_owned())
        } else {
            None
        };
        if let Some(reason) = reason {
            self.skip(name.to_owned(), reason.clone(), &function.position);
            let line = skipped_line("", name, &reason);
            self.module(&module).functions.push((name.to_owned(), line));
            return;
        }
        let types: Vec<Tz> = types.into_iter().flatten().collect();
        let (result, parameters) = types.split_last().expect("a signature has a result");
        let mut lines = Vec::new();
        if let Some(cf) = result.is_cf()
            && (function.cf_returns_retained || name.contains("Create") || name.contains("Copy"))
        {
            lines.push(format!(
                "// {name}: returns a +1 reference (Create rule); wrap it in Owned{cf}"
            ));
        }
        lines.extend(Self::deprecated_note(availability.as_ref(), ""));
        if self.newer(availability.as_ref()).is_some() {
            lines.push("@weak".to_owned());
        }
        lines.extend(link_attribute(&function.source.link));
        match function.ownership {
            Some(Ownership::Retained) if result.takes_ownership_attribute() => {
                lines.push("@returns_retained".to_owned())
            }
            Some(Ownership::NotRetained) if result.takes_ownership_attribute() => {
                lines.push("@returns_not_retained".to_owned())
            }
            _ => {}
        }
        let mut rendered: Vec<String> = parameters.iter().map(|ty| ty.render(&module)).collect();
        if rendered.is_empty() {
            rendered.push("unit".into());
        }
        let mut result_text = result.render(&module);
        if self.plan.catch_functions.contains(name) {
            result_text = format!("Result<{result_text}, ObjC.Exception>");
        }
        rendered.push(result_text);
        lines.push(format!(
            "extern \"{name}\" def {tsuzuri} :: {}",
            rendered.join(" -> ")
        ));
        self.module(&module)
            .functions
            .push((name.to_owned(), lines.join("\n")));
    }

    fn variable(&mut self, name: &str) {
        let variable = &self.model.variables[name];
        let module = variable.source.module.clone();
        let availability = self.availability_of(&format!("c:@{name}")).cloned();
        let tsuzuri = value_name(objc_snake_case(name));
        let parsed = parse_type(&variable.ty);
        let incomplete_struct = parsed.as_ref().is_some_and(|ty| match &ty.base {
            Base::Struct(tag) => self
                .model
                .records
                .get(tag)
                .is_none_or(|record| record.fields.is_none()),
            _ => false,
        });
        let constant = parsed.as_ref().is_some_and(|ty| ty.quals.constant);
        let weak = self.newer(availability.as_ref()).is_some();
        let mapped = if incomplete_struct {
            Ok(Tz::Prim("ExternAddr"))
        } else {
            variable_type(self.mapper, variable)
        };
        let reason = if !variable.external {
            Some("variable without external linkage".to_owned())
        } else if reserved_symbol(name) {
            Some("reserved symbol name".to_owned())
        } else if !incomplete_struct && !constant {
            Some("mutable global variable".to_owned())
        } else if variable.unavailable || self.unavailable(availability.as_ref()) {
            Some("unavailable on macOS".to_owned())
        } else if let Err(reason) = &mapped {
            Some(reason.clone())
        } else if !self.module(&module).values_taken.insert(tsuzuri.clone()) {
            Some("name collision".to_owned())
        } else {
            None
        };
        if let Some(reason) = reason {
            self.skip(name.to_owned(), reason.clone(), &variable.position);
            let line = skipped_line("", name, &reason);
            self.module(&module).data.push((name.to_owned(), line));
            return;
        }
        let mut ty = mapped.expect("checked above");
        if weak && !matches!(ty, Tz::Maybe(_)) {
            ty = Tz::Maybe(Box::new(ty));
        }
        let mut lines = Vec::new();
        lines.extend(Self::deprecated_note(availability.as_ref(), ""));
        if weak {
            lines.push("@weak".to_owned());
        }
        lines.extend(link_attribute(&variable.source.link));
        let form = if incomplete_struct { "address" } else { "view" };
        lines.push(format!(
            "extern \"{name}\" {form} def {tsuzuri} :: unit -> {}",
            ty.render(&module)
        ));
        self.module(&module)
            .data
            .push((name.to_owned(), lines.join("\n")));
    }

    fn constants(&mut self) {
        let mut wanted: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for key in &self.plan.enums {
            let definition = &self.model.enums[key];
            wanted
                .entry(key.clone())
                .or_default()
                .extend(definition.constants.iter().map(|(name, _, _)| name.clone()));
        }
        for definition in self
            .model
            .enums
            .values()
            .filter(|definition| definition.source.written())
        {
            for (name, _, _) in &definition.constants {
                if self.plan.constants.contains(name) {
                    wanted
                        .entry(definition.key.clone())
                        .or_default()
                        .insert(name.clone());
                }
            }
        }
        for (key, names) in wanted {
            let definition = &self.model.enums[&key];
            let module = definition.source.module.clone();
            let scalar = self.mapper.enum_scalar(&key);
            // The model resolved implicit values; `None` is an initializer Clang wrote no value for.
            for (name, value, position) in &definition.constants {
                let value = *value;
                if !names.contains(name) {
                    continue;
                }
                let tsuzuri = value_name(name.clone());
                let rendered = match (scalar, value) {
                    (Some(scalar), Some(value)) => {
                        wrap_integer(value, scalar).map(|wrapped| (scalar, wrapped))
                    }
                    _ => None,
                };
                let reason = if name.starts_with("__") {
                    Some("reserved name".to_owned())
                } else if rendered.is_none() {
                    Some("enum without a supported underlying type".to_owned())
                } else if !self.module(&module).values_taken.insert(tsuzuri.clone()) {
                    Some("name collision".to_owned())
                } else {
                    None
                };
                let line = match reason {
                    Some(reason) => {
                        self.skip(name.clone(), reason.clone(), position);
                        skipped_line("", name, &reason)
                    }
                    None => {
                        let (scalar, value) = rendered.expect("checked above");
                        format!("const {tsuzuri}: {scalar} = {value}")
                    }
                };
                self.module(&module).constants.push((name.clone(), line));
            }
        }
    }

    fn enum_alias(&mut self, key: &str) {
        let definition = &self.model.enums[key];
        if !definition.named {
            return;
        }
        let module = definition.source.module.clone();
        let tsuzuri = type_name(pascal_case(key));
        let line = match self.mapper.enum_scalar(key) {
            Some(scalar) if self.mapper.owns(&module, &tsuzuri, RefKind::Enum, key) => {
                format!("type {tsuzuri} = {scalar}")
            }
            Some(_) => {
                self.skip(
                    key.to_owned(),
                    "name collision".into(),
                    &definition.position,
                );
                skipped_line("", key, "name collision")
            }
            None => {
                self.skip(
                    key.to_owned(),
                    "enum without a supported underlying type".into(),
                    &definition.position,
                );
                skipped_line("", key, "enum without a supported underlying type")
            }
        };
        self.module(&module).aliases.push((key.to_owned(), line));
    }

    fn alias(&mut self, name: &str) {
        let typedef = &self.model.typedefs[name];
        let module = typedef.source.module.clone();
        let tsuzuri = type_name(pascal_case(name));
        let target = parse_type(&typedef.ty);
        let line = match target.as_ref() {
            // The enum or struct of the same name is the declaration.
            Some(QType {
                base: Base::Enum(tag) | Base::Struct(tag),
                ..
            }) if tag == name => return,
            Some(QType {
                base: Base::Struct(_),
                ..
            }) => return,
            Some(ty) if self.mapper.cf_struct(ty, 0).is_some() => return,
            Some(ty) => match self.mapper.scalar(ty, 0) {
                Some("bool") | None => {
                    let reason = "typedef of a type without a Tsuzuri alias";
                    self.skip(name.to_owned(), reason.into(), &typedef.position);
                    skipped_line("", name, reason)
                }
                Some(scalar) => {
                    if self.mapper.owns(&module, &tsuzuri, RefKind::Alias, name) {
                        format!("type {tsuzuri} = {scalar}")
                    } else {
                        self.skip(name.to_owned(), "name collision".into(), &typedef.position);
                        skipped_line("", name, "name collision")
                    }
                }
            },
            None => {
                let reason = format!("unreadable type '{}'", typedef.ty);
                self.skip(name.to_owned(), reason.clone(), &typedef.position);
                skipped_line("", name, &reason)
            }
        };
        self.module(&module).aliases.push((name.to_owned(), line));
    }

    fn record(&mut self, tag: &str) {
        let record = &self.model.records[tag];
        let module = record.source.module.clone();
        let tsuzuri = type_name(pascal_case(tag));
        let line = match self.mapper.record_fields(record, 0) {
            Ok(fields) if self.mapper.owns(&module, &tsuzuri, RefKind::Record, tag) => {
                let fields: Vec<String> = fields
                    .iter()
                    .map(|(field, ty)| {
                        format!(
                            "{}: {}",
                            crate::bindgen::field_name(field),
                            ty.render(&module)
                        )
                    })
                    .collect();
                format!("@c_layout\nrecord {tsuzuri} {{ {} }}", fields.join(", "))
            }
            Ok(_) => {
                self.skip(tag.to_owned(), "name collision".into(), &record.position);
                skipped_line("", tag, "name collision")
            }
            Err(reason) => {
                self.skip(tag.to_owned(), reason.clone(), &record.position);
                skipped_line("", tag, &reason)
            }
        };
        self.module(&module).records.push((tag.to_owned(), line));
    }

    fn cf_type(&mut self, tag: &str) {
        let record = &self.model.records[tag];
        let module = record.source.module.clone();
        let tsuzuri = type_name(pascal_case(tag));
        let owned = format!("Owned{tsuzuri}");
        let release = value_name(format!("cf_release_{}", objc_snake_case(&tsuzuri)));
        let free = self.mapper.owns(&module, &tsuzuri, RefKind::Cf, tag)
            && self.mapper.owns(&module, &owned, RefKind::Cf, tag)
            && self.module(&module).values_taken.insert(release.clone());
        let line = if free {
            format!(
                "extern type copy {tsuzuri}\nrecord {owned} {{ handle: {tsuzuri} }}\n@link(framework = \"CoreFoundation\")\nextern \"CFRelease\" def {release} :: {tsuzuri} -> unit\ninstance Drop<{owned}> {{ fn drop value = {{ let _ = {release} (value.handle); () }} }}"
            )
        } else {
            self.skip(tag.to_owned(), "name collision".into(), &record.position);
            skipped_line("", tag, "name collision")
        };
        self.module(&module).cf_types.push((tag.to_owned(), line));
    }
}

/// The symbol-graph USR of a member: a property's for an implicit accessor.
fn member_usr(method: &Method, container: &str) -> String {
    match &method.property {
        Some((property, instance)) => format!(
            "{container}({}){property}",
            if *instance { "py" } else { "cpy" }
        ),
        None => format!(
            "{container}({}){}",
            if method.instance { "im" } else { "cm" },
            method.selector
        ),
    }
}

/// Writes the planned declarations, one module per framework (spec 4, 8).
pub fn render(
    model: &Model,
    plan: &Plan,
    availability: &BTreeMap<String, Availability>,
    info: &ObjcHeaderInfo<'_>,
) -> ObjcGenerated {
    let mapper = Mapper::new(model);
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for class in model.classes.values() {
        if let Some(base) = &class.super_name {
            children
                .entry(base.clone())
                .or_default()
                .push(class.name.clone());
        }
    }
    let unavailable_classes: BTreeSet<String> = model
        .classes
        .values()
        .filter(|class| {
            class.unavailable
                || availability
                    .get(&format!("c:objc(cs){}", class.name))
                    .is_some_and(|a| {
                        a.unavailable
                            || a.obsoleted
                                .is_some_and(|obsoleted| obsoleted <= info.min_version)
                    })
        })
        .map(|class| class.name.clone())
        .collect();
    let mut renderer = Renderer {
        model,
        plan,
        mapper: &mapper,
        namer: Namer {
            model,
            mapper: &mapper,
            classes: BTreeMap::new(),
            protocols: BTreeMap::new(),
        },
        availability,
        min: info.min_version,
        skipped: Vec::new(),
        modules: BTreeMap::new(),
        unavailable_classes,
        children,
        main_memo: BTreeMap::new(),
        emitted: BTreeMap::new(),
        catch_members: plan.catch_members.clone(),
    };
    // The members each class emits, before any class is written, for the redeclaration rule.
    for name in &plan.classes {
        let class = &model.classes[name];
        let selected = plan.class_members.get(name);
        if !plan.class_bodies.contains(name) && selected.is_none() {
            continue;
        }
        let names = renderer.namer.class(name);
        let mut emitted = BTreeMap::new();
        for member in body_members(model, class, Some(&plan.protocol_bodies)) {
            let key = (member.method.instance, member.method.selector.clone());
            if selected.is_some_and(|keys| !keys.contains(&key)) {
                continue;
            }
            // A skipped member is a comment, so it cannot stand for a derived redeclaration.
            let (reason, _) =
                renderer.member_skip(member.method, member.type_params, &member.container, false);
            if reason.is_none()
                && let Some((_, signature)) = names.members.get(&key)
            {
                emitted.insert(key, signature.clone());
            }
        }
        renderer.emitted.insert(name.clone(), emitted);
    }
    // A `catch` on a redeclaration that an ancestor's emitted member stands for goes to that
    // member: it is the declaration that a call through the derived class's name uses.
    for (class, instance, selector) in &plan.catch_members {
        let key = (*instance, selector.clone());
        let Some(signature) = renderer
            .emitted
            .get(class)
            .and_then(|members| members.get(&key))
        else {
            continue;
        };
        // The farthest one: a nearer identical redeclaration is itself left out.
        let standing = ancestors(model, &model.classes[class])
            .into_iter()
            .rev()
            .find(|ancestor| {
                renderer
                    .emitted
                    .get(&ancestor.name)
                    .and_then(|members| members.get(&key))
                    == Some(signature)
            });
        if let Some(ancestor) = standing {
            renderer
                .catch_members
                .insert((ancestor.name.clone(), *instance, selector.clone()));
        }
    }
    renderer.constants();
    for key in &plan.enums {
        renderer.enum_alias(key);
    }
    for name in &plan.aliases {
        renderer.alias(name);
    }
    for tag in &plan.records {
        renderer.record(tag);
    }
    for tag in &plan.cf_types {
        renderer.cf_type(tag);
    }
    for name in &plan.protocols {
        renderer.protocol(name);
    }
    for name in &plan.classes {
        renderer.class(name);
    }
    for key in &plan.categories {
        renderer.category(key);
    }
    for name in &plan.functions {
        renderer.function(name);
    }
    for name in &plan.variables {
        renderer.variable(name);
    }
    let mut files = BTreeMap::new();
    for (module, mut out) in std::mem::take(&mut renderer.modules) {
        let mut text = format!(
            "{MARKER}\n// sdk: {}\n// clang: {}\n// target: {}\n// api: {} sha256={}\n{TRUSTED_NOTE}\n",
            sanitize(info.sdk),
            sanitize(info.clang_version),
            sanitize(info.target),
            sanitize(info.api_name),
            info.api_sha256
        );
        if let Some(framework) = &out.framework {
            text.push_str(&format!(
                "// link: extern category takes no @link; when the program reaches no extern class of {framework}, build with --framework {framework} or [native] frameworks = [\"{framework}\"]\n"
            ));
        }
        out.constants.sort();
        out.aliases.sort();
        out.records.sort();
        out.cf_types.sort();
        out.protocols.sort();
        out.classes.sort();
        out.categories.sort();
        out.functions.sort();
        out.data.sort();
        let groups: [Vec<String>; 9] = [
            out.constants.into_iter().map(|(_, line)| line).collect(),
            out.aliases.into_iter().map(|(_, line)| line).collect(),
            out.records.into_iter().map(|(_, line)| line).collect(),
            out.cf_types.into_iter().map(|(_, line)| line).collect(),
            out.protocols.into_iter().map(|(_, line)| line).collect(),
            out.classes.into_iter().map(|(_, line)| line).collect(),
            out.categories.into_iter().map(|(_, line)| line).collect(),
            out.functions.into_iter().map(|(_, line)| line).collect(),
            out.data.into_iter().map(|(_, line)| line).collect(),
        ];
        // Constants and aliases are one line each; every other declaration gets a blank line.
        for (index, group) in groups.iter().enumerate() {
            if group.is_empty() {
                continue;
            }
            text.push('\n');
            let separator = if index < 2 { "\n" } else { "\n\n" };
            text.push_str(&group.join(separator));
            text.push('\n');
        }
        files.insert(format!("{module}.tz"), text);
    }
    let mut skipped = renderer.skipped;
    skipped.sort_by(|a, b| {
        (&a.position.file, a.position.offset, &a.name).cmp(&(
            &b.position.file,
            b.position.offset,
            &b.name,
        ))
    });
    ObjcGenerated { files, skipped }
}
