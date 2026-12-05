//! Objective-C interop: the pure rules that the checker and the code generator share (M01, M02).
//!
//! An `extern class` is a handle type (`HandleKind::ObjcLocal` or `ObjcSync`); this module holds
//! what the type alone does not say: the class table, the shape of selectors and runtime names,
//! and the Cocoa method families that decide who owns a result.

use std::collections::{BTreeMap, BTreeSet};

use crate::diagnostic::Span;

/// The longest chain of base classes from a class to `ObjC.Object` (M01).
pub const MAX_CLASS_DEPTH: usize = 32;
/// The longest selector in bytes (M01). The macOS SDK has selectors above 255 bytes.
pub const MAX_SELECTOR_BYTES: usize = 1024;
/// The longest Objective-C runtime class name in bytes.
pub const MAX_CLASS_NAME_BYTES: usize = 255;

/// An `extern class` as the checker resolved it (M01), with its members (M02) and export metadata (M03).
#[derive(Clone, Debug)]
pub struct ObjcClassInfo {
    /// `Module.Name`, the name of the handle type.
    pub name: String,
    /// The class's name in the Objective-C runtime.
    pub runtime_name: String,
    /// Declared `extern class export`: defined in Tsuzuri and registered at load time (M03).
    pub export: bool,
    /// The qualified name of the declared base class; `None` when the base is `ObjC.Object`.
    pub base: Option<String>,
    /// Qualified names of the protocols listed after `with` (M03).
    pub protocols: Vec<String>,
    pub sync: bool,
    /// Declared `main`: only the process main thread may use the objects (M09).
    pub main: bool,
    pub trusted: bool,
    /// Declared `@weak`: the class may be missing at run time (M17).
    pub weak: bool,
    /// M24: library from `@link("name")` before the class, if any.
    pub library: Option<String>,
    /// M24: framework from `@link(framework = "name")` before the class, if any.
    pub framework: Option<String>,
    /// How many classes the chain has from this one to the root, this one included.
    pub depth: usize,
    pub public: bool,
    pub span: Span,
    /// The members that the class itself declares, in source order (M02).
    pub members: Vec<ObjcMemberInfo>,
}

/// An `extern protocol` as the checker resolved it (M03).
#[derive(Clone, Debug)]
pub struct ObjcProtocolInfo {
    /// `Module.Name`, the name of the handle type.
    pub name: String,
    /// The protocol's name in the Objective-C runtime.
    pub runtime_name: String,
    /// Qualified names of declared base protocols.
    pub bases: Vec<String>,
    pub trusted: bool,
    pub depth: usize,
    pub public: bool,
    pub span: Span,
    pub members: Vec<ObjcMemberInfo>,
}

/// An `extern category` as the checker resolved it (M02): a namespace of members of `class`.
#[derive(Clone, Debug)]
pub struct ObjcCategoryInfo {
    /// `Module.Name`.
    pub name: String,
    /// The qualified name of the class that the category extends.
    pub class: String,
    pub trusted: bool,
    pub public: bool,
    pub span: Span,
    pub members: Vec<ObjcMemberInfo>,
}

/// A member of an `extern class`, `extern category` or `extern protocol` (M02, M03), as its
/// declaration writes it. The types are resolved where a call of the member is checked, with
/// `Self` replaced by the class or protocol that the call names.
#[derive(Clone, Debug)]
pub struct ObjcMemberInfo {
    pub name: String,
    /// The written selector, or the name of a member without arguments.
    pub selector: String,
    pub class_method: bool,
    pub optional: bool,
    pub override_member: bool,
    /// The function id of `= impl` on an `extern class export` member (M03).
    pub implementation: Option<usize>,
    /// The module of the declaration, where the member's types are resolved.
    pub module: String,
    /// The span of the name.
    pub span: Span,
    pub declaration: crate::syntax::ObjcMember,
}

/// How a message send is lowered (M02, M03): what `HostImport::objc` holds for the function that
/// stands for one member called on one class, protocol or `Super`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjcSend {
    pub selector: String,
    /// The runtime name of the class that receives a class method; `None` for an instance
    /// method, whose receiver is the first argument.
    pub class: Option<String>,
    /// The runtime name of the exporting class `Name` for `Name.Super.member` (`objc_msgSendSuper2`, M03).
    pub super_class: Option<String>,
    /// The object result is a +1 reference (the alloc, copy, mutableCopy, new and init families,
    /// or `@returns_retained`); otherwise it is retained right after the send.
    pub retained: bool,
    /// The member as source code names it, `Class.member`, for diagnostics and the audit.
    pub display: String,
    /// The qualified name of the class, category or protocol that the call names, whose audit row
    /// counts the use.
    pub owner: String,
    /// The qualified name of the class, category or protocol that declares the member: `owner`, or
    /// an ancestor of `owner` for an inherited member. Its audit row counts the use too, because
    /// the trust of the send is the trust of this declaration.
    pub declaring: String,
    /// The class that receives the message is declared `main` (M09): the send has the effect
    /// `main_thread`, a class method too, and the main thread holds no P that the call could keep
    /// from the scheduler.
    pub main_thread: bool,
}

/// The method families of Cocoa's naming rules that change ownership (M02 D8).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Family {
    Alloc,
    Copy,
    MutableCopy,
    New,
    Init,
}

/// The family that a selector's first part names, as clang's `ObjCMethodDecl::getMethodFamily`
/// reads it: leading underscores are skipped, and the family word ends the part or is followed
/// by a character that is not a lowercase letter. Whether the family applies (an object result;
/// `init` only for an instance method) is the caller's rule.
pub fn method_family(selector: &str) -> Option<Family> {
    let first = selector.split(':').next().unwrap_or("");
    let first = first.trim_start_matches('_');
    for (word, family) in [
        ("alloc", Family::Alloc),
        ("copy", Family::Copy),
        ("mutableCopy", Family::MutableCopy),
        ("new", Family::New),
        ("init", Family::Init),
    ] {
        if let Some(rest) = first.strip_prefix(word)
            && !rest.starts_with(|next: char| next.is_ascii_lowercase())
        {
            return Some(family);
        }
    }
    None
}

fn c_identifier(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Whether `selector` is one identifier (`length`) or identifiers that each end in a colon
/// (`setTitle:`, `initWithBytes:length:encoding:`). The length limit is separate.
pub fn valid_selector(selector: &str) -> bool {
    match selector.strip_suffix(':') {
        None => c_identifier(selector),
        Some(parts) => parts.split(':').all(c_identifier),
    }
}

/// How many arguments a valid selector takes: its colons.
pub fn selector_arity(selector: &str) -> usize {
    selector.bytes().filter(|byte| *byte == b':').count()
}

/// Whether `name` can be an Objective-C runtime class name: a C identifier of at most 255 bytes.
pub fn valid_class_name(name: &str) -> bool {
    name.len() <= MAX_CLASS_NAME_BYTES && c_identifier(name)
}

/// The classes, protocols and categories of a program by their qualified handle/namespace name.
#[derive(Clone, Debug, Default)]
pub struct ObjcClasses {
    pub classes: BTreeMap<String, ObjcClassInfo>,
    pub categories: BTreeMap<String, ObjcCategoryInfo>,
    pub protocols: BTreeMap<String, ObjcProtocolInfo>,
    /// Some type of the program names `ObjC.Object`, so object values exist without a class.
    pub object_used: bool,
    /// Some type of the program names `ObjC.Exception` (M05), whose values own an object too.
    pub exception_used: bool,
}

impl ObjcClasses {
    pub fn is_empty(&self) -> bool {
        self.classes.is_empty() && self.categories.is_empty() && self.protocols.is_empty()
    }

    /// Whether the program can hold an Objective-C object value at all: it declares a class or
    /// protocol or names `ObjC.Object`. The analyses of object values skip a program without one.
    pub fn has_objects(&self) -> bool {
        !self.classes.is_empty()
            || !self.protocols.is_empty()
            || self.object_used
            || self.exception_used
    }

    /// Whether any module of the program declares an `extern class export` (M03).
    pub fn has_exported_classes(&self) -> bool {
        self.classes.values().any(|info| info.export)
    }

    /// Whether `runtime_name` is an `extern class export` registered at load time rather than an
    /// external `OBJC_CLASS_$_` symbol (M03).
    pub fn is_exported_runtime_name(&self, runtime_name: &str) -> bool {
        self.classes
            .values()
            .any(|info| info.export && info.runtime_name == runtime_name)
    }

    /// All exported classes in deterministic topological registration order: bases before derived
    /// classes, and by runtime-name byte order within each depth (M03 spec 6).
    pub fn exported_in_registration_order(&self) -> Vec<&ObjcClassInfo> {
        let mut exported: Vec<&ObjcClassInfo> =
            self.classes.values().filter(|info| info.export).collect();
        exported.sort_by(|left, right| {
            (left.depth, left.runtime_name.as_str())
                .cmp(&(right.depth, right.runtime_name.as_str()))
        });
        exported
    }

    /// The root-most `extern class export` in the chain of `qualified`: the class that adds the
    /// `tz_state` ivar, or `None` when neither `qualified` nor any of its bases is exported (M03).
    pub fn ivar_root(&self, qualified: &str) -> Option<&ObjcClassInfo> {
        self.chain(qualified).into_iter().rfind(|info| info.export)
    }

    /// The function ids of all `= impl` method implementations across exported classes (M03).
    pub fn exported_implementations(&self) -> BTreeSet<usize> {
        self.classes
            .values()
            .filter(|info| info.export)
            .flat_map(|info| {
                info.members
                    .iter()
                    .filter_map(|member| member.implementation)
            })
            .collect()
    }

    /// Whether `ancestor` is `class` itself or a class of its declared chain. `ObjC.Object` is
    /// an ancestor of every class and protocol.
    pub fn is_ancestor(&self, ancestor: &str, class: &str) -> bool {
        if ancestor == crate::syntax::OBJC_OBJECT {
            return true;
        }
        if self.protocols.contains_key(class) {
            return false;
        }
        let mut current = Some(class);
        // The chain is finite: the checker rejected cycles and chains above the depth limit.
        for _ in 0..=MAX_CLASS_DEPTH {
            let Some(name) = current else {
                return false;
            };
            if name == ancestor {
                return true;
            }
            current = self.classes.get(name).and_then(|info| info.base.as_deref());
        }
        false
    }

    /// The protocol `qualified` and all its declared base protocols in deterministic breadth-first
    /// order, deduplicated (M03).
    pub fn protocol_ancestors(&self, qualified: &str) -> Vec<&ObjcProtocolInfo> {
        let mut visited = BTreeSet::new();
        let mut order = Vec::new();
        let mut queue = std::collections::VecDeque::new();
        if self.protocols.contains_key(qualified) {
            visited.insert(qualified);
            queue.push_back(qualified);
        }
        while let Some(current) = queue.pop_front() {
            let Some(info) = self.protocols.get(current) else {
                continue;
            };
            order.push(info);
            for base in &info.bases {
                if visited.insert(base.as_str()) {
                    queue.push_back(base.as_str());
                }
            }
        }
        order
    }

    /// Whether class or protocol `from` statically conforms to `target_protocol` (M03 spec 8).
    pub fn conforms_to_protocol(&self, from: &str, target_protocol: &str) -> bool {
        if self.protocols.contains_key(from) {
            return self
                .protocol_ancestors(from)
                .iter()
                .any(|info| info.name == target_protocol);
        }
        self.chain(from).into_iter().any(|class| {
            class.protocols.iter().any(|proto| {
                self.protocol_ancestors(proto)
                    .iter()
                    .any(|anc| anc.name == target_protocol)
            })
        })
    }

    /// The runtime name of the class type `qualified`; `None` for `ObjC.Object` and protocols.
    pub fn runtime_name(&self, qualified: &str) -> Option<&str> {
        self.classes
            .get(qualified)
            .map(|info| info.runtime_name.as_str())
    }

    /// The class `qualified` and its bases, nearest first.
    pub fn chain<'a>(&'a self, qualified: &str) -> Vec<&'a ObjcClassInfo> {
        let mut chain = Vec::new();
        let mut current = self.classes.get(qualified);
        while let Some(info) = current {
            if chain.len() > MAX_CLASS_DEPTH {
                break;
            }
            chain.push(info);
            current = info.base.as_deref().and_then(|base| self.classes.get(base));
        }
        chain
    }

    /// The member `name` that `qualified` or one of its bases declares, nearest first.
    pub fn member<'a>(&'a self, qualified: &str, name: &str) -> Option<&'a ObjcMemberInfo> {
        self.chain(qualified)
            .into_iter()
            .find_map(|info| info.members.iter().find(|member| member.name == name))
    }

    /// The member `name` that protocol `qualified` or one of its base protocols declares (M03).
    pub fn protocol_member<'a>(
        &'a self,
        qualified: &str,
        name: &str,
    ) -> Option<(&'a ObjcProtocolInfo, &'a ObjcMemberInfo)> {
        self.protocol_ancestors(qualified)
            .into_iter()
            .find_map(|info| {
                info.members
                    .iter()
                    .find(|member| member.name == name)
                    .map(|member| (info, member))
            })
    }

    /// The nearest instance member named `name` on an ancestor of `export_class` (`Name.Super.m`, M03).
    pub fn base_instance_member_by_name<'a>(
        &'a self,
        export_class: &str,
        name: &str,
    ) -> Option<(&'a ObjcClassInfo, &'a ObjcMemberInfo)> {
        self.chain(export_class)
            .into_iter()
            .skip(1)
            .find_map(|info| {
                info.members
                    .iter()
                    .find(|member| !member.class_method && member.name == name)
                    .map(|member| (info, member))
            })
    }

    /// The nearest instance member with `selector` on an ancestor of `export_class` (`override`, M03).
    pub fn base_instance_member_by_selector<'a>(
        &'a self,
        export_class: &str,
        selector: &str,
    ) -> Option<(&'a ObjcClassInfo, &'a ObjcMemberInfo)> {
        self.chain(export_class)
            .into_iter()
            .skip(1)
            .find_map(|info| {
                info.members
                    .iter()
                    .find(|member| !member.class_method && member.selector == selector)
                    .map(|member| (info, member))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_are_identifiers_with_colons() {
        for valid in [
            "length",
            "_private",
            "setTitle:",
            "initWithBytes:length:encoding:",
            "a1:b2:",
        ] {
            assert!(valid_selector(valid), "{valid}");
        }
        for invalid in [
            "",
            ":",
            "foo::",
            "foo:bar",
            "set Title:",
            "1st",
            "setTitle:x",
            "é",
            "a:b:c",
        ] {
            assert!(!valid_selector(invalid), "{invalid}");
        }
        assert_eq!(selector_arity("length"), 0);
        assert_eq!(selector_arity("setTitle:"), 1);
        assert_eq!(selector_arity("initWithBytes:length:encoding:"), 3);
    }

    #[test]
    fn families_follow_clang() {
        // The expectations are clang's rule (ObjCMethodDecl::getMethodFamily), written by hand.
        for (selector, family) in [
            ("alloc", Some(Family::Alloc)),
            ("allocWithZone:", Some(Family::Alloc)),
            ("_alloc", Some(Family::Alloc)),
            ("allocate", None),
            ("new", Some(Family::New)),
            ("newObject", Some(Family::New)),
            ("newer", None),
            ("copy", Some(Family::Copy)),
            ("copyWithZone:", Some(Family::Copy)),
            ("copying", None),
            ("mutableCopy", Some(Family::MutableCopy)),
            ("mutableCopyWithZone:", Some(Family::MutableCopy)),
            ("init", Some(Family::Init)),
            ("initWithFrame:", Some(Family::Init)),
            ("__init", Some(Family::Init)),
            ("initialize", None),
            ("initial:", None),
            ("init_x", Some(Family::Init)),
            ("init2", Some(Family::Init)),
            ("description", None),
            ("stringWithFormat:", None),
        ] {
            assert_eq!(method_family(selector), family, "{selector}");
        }
    }

    #[test]
    fn class_names_are_c_identifiers() {
        assert!(valid_class_name("NSWindow"));
        assert!(valid_class_name("_TtC4Main3Foo"));
        assert!(!valid_class_name("9x"));
        assert!(!valid_class_name(""));
        assert!(!valid_class_name("NS Window"));
        assert!(valid_class_name(&"a".repeat(255)));
        assert!(!valid_class_name(&"a".repeat(256)));
    }
}
