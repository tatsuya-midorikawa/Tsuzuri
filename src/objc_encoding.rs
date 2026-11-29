//! Objective-C type encodings (`@encode`) for arm64 Apple targets (M03, M04).
//!
//! `class_addMethod` and Objective-C Block descriptors carry the type encoding string that
//! `clang -target arm64-apple-macosx12.0` emits in `@OBJC_METH_VAR_TYPE_` and Block descriptors:
//! `<result><total_frame_bytes><receiver_and_arguments_with_offsets>`.
//!
//! On arm64 Apple targets:
//! - Method encodings start with `@0:8` (`self` at 0, `_cmd` at 8; first parameter at 16).
//! - Block encodings start with `@?0` (the Block literal pointer at 0; first parameter at 8).
//! - Scalar parameters occupy `size.max(4)` bytes in the logical `@encode` frame without extra
//!   alignment padding (`BOOL`/`char`/`short`/`int`/`float` -> 4, `long long`/`double`/pointers -> 8).
//! - `@c_layout` structs occupy their exact byte size (`c_layout_size`), with fields encoded in
//!   declaration order as `{Tag=f1f2...}`.

use crate::abi;
use crate::check::{ModuleOrigin, Type, TypeContext};
use crate::syntax::{HandleKind, MAX_NESTING, OBJC_CLASS, OBJC_SEL};

/// What precedes the explicit parameters in an Objective-C `@encode` signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Receiver {
    /// An Objective-C method (`IMP`): `id self` (`@0`) and `SEL _cmd` (`:8`).
    Method,
    /// An Objective-C Block invoke function: the Block literal (`@?0`).
    #[allow(dead_code)]
    Block,
}

/// A type that has no Objective-C `@encode` representation in supported positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Unencodable;

/// Builds the full `@encode` method or Block signature string for `parameters` and `result`.
/// A lone `unit` parameter represents zero explicit parameters after the receiver.
pub(crate) fn signature(
    receiver: Receiver,
    parameters: &[Type],
    result: &Type,
    types: &TypeContext<'_>,
) -> Result<String, Unencodable> {
    let result_code = if *result == Type::Unit {
        String::from("v")
    } else {
        type_code(result, types)?
    };
    let (prefix, mut offset) = match receiver {
        Receiver::Method => ("@0:8", 16usize),
        Receiver::Block => ("@?0", 8usize),
    };
    let explicit = if matches!(parameters, [Type::Unit]) {
        &[][..]
    } else {
        parameters
    };
    let mut encoded_params = String::from(prefix);
    for parameter in explicit {
        let (code, frame_bytes) = parameter_code_and_size(parameter, types)?;
        encoded_params.push_str(&code);
        encoded_params.push_str(&offset.to_string());
        offset = offset.checked_add(frame_bytes).ok_or(Unencodable)?;
    }
    Ok(format!("{result_code}{offset}{encoded_params}"))
}

/// Builds the `@encode` code for a single type `ty`.
pub(crate) fn type_code(ty: &Type, types: &TypeContext<'_>) -> Result<String, Unencodable> {
    type_code_depth(ty, types, 0).map(|(code, _)| code)
}

fn parameter_code_and_size(
    ty: &Type,
    types: &TypeContext<'_>,
) -> Result<(String, usize), Unencodable> {
    let (code, raw_size) = type_code_depth(ty, types, 0)?;
    // Clang's `ASTContext::getObjCEncodingTypeSize` promotes scalars to `sizeof(int)` (4 bytes),
    // while aggregate structs keep their exact C byte size.
    let is_struct = matches!(ty, Type::Record(..)) && abi::c_layout_record(ty, types);
    let frame_size = if is_struct { raw_size } else { raw_size.max(4) };
    Ok((code, frame_size))
}

fn is_objc_block_record(ty: &Type, types: &TypeContext<'_>) -> bool {
    matches!(
        ty,
        Type::Record(id, _)
            if types.records[*id].origin == ModuleOrigin::Std
                && types.records[*id].name == "ObjC.Block"
    )
}

fn type_code_depth(
    ty: &Type,
    types: &TypeContext<'_>,
    depth: usize,
) -> Result<(String, usize), Unencodable> {
    if depth > MAX_NESTING {
        return Err(Unencodable);
    }
    if let Some(payload) = abi::std_maybe_payload(ty, types) {
        if payload.is_objc_object() || is_objc_block_record(payload, types) {
            return type_code_depth(payload, types, depth + 1);
        }
        if let Type::Reference(inner, false) = payload {
            if inner.is_objc_object()
                || is_objc_block_record(inner, types)
                || inner.is_objc_runtime_handle()
                || abi::zutf8string(inner, types)
                || abi::zstring(inner, types)
                || abi::c_layout_record(inner, types)
                || matches!(inner.as_ref(), Type::Handle(..))
            {
                return type_code_depth(payload, types, depth + 1);
            }
        }
        if matches!(payload, Type::Handle(..)) {
            return type_code_depth(payload, types, depth + 1);
        }
        return Err(Unencodable);
    }
    match ty {
        Type::Unit => Ok((String::from("v"), 0)),
        Type::Bool => Ok((String::from("B"), 1)),
        Type::Integer(8, true) => Ok((String::from("c"), 1)),
        Type::Integer(8, false) => Ok((String::from("C"), 1)),
        Type::Integer(16, true) => Ok((String::from("s"), 2)),
        Type::Integer(16, false) => Ok((String::from("S"), 2)),
        Type::Integer(32, true) => Ok((String::from("i"), 4)),
        Type::Integer(32, false) => Ok((String::from("I"), 4)),
        Type::Integer(64, true) => Ok((String::from("q"), 8)),
        Type::Integer(64, false) => Ok((String::from("Q"), 8)),
        Type::Binary(32) => Ok((String::from("f"), 4)),
        Type::Binary(64) => Ok((String::from("d"), 8)),
        Type::Handle(name, HandleKind::Copy) if &**name == OBJC_SEL => Ok((String::from(":"), 8)),
        Type::Handle(name, HandleKind::Copy) if &**name == OBJC_CLASS => Ok((String::from("#"), 8)),
        Type::Handle(_, kind) if kind.objc() => Ok((String::from("@"), 8)),
        Type::Handle(..) => Ok((String::from("^v"), 8)),
        Type::FnPtr(_) => Ok((String::from("^?"), 8)),
        Type::Record(..) if is_objc_block_record(ty, types) => Ok((String::from("@?"), 8)),
        Type::Reference(inner, false) => {
            if inner.is_objc_object()
                || is_objc_block_record(inner, types)
                || inner.is_objc_runtime_handle()
                || matches!(inner.as_ref(), Type::Handle(..))
            {
                return type_code_depth(inner, types, depth + 1);
            }
            if abi::zutf8string(inner, types) {
                return Ok((String::from("*"), 8));
            }
            if abi::zstring(inner, types) {
                return Ok((String::from("^S"), 8));
            }
            if abi::c_layout_record(inner, types) {
                let (inner_code, _) = type_code_depth(inner, types, depth + 1)?;
                return Ok((format!("^{inner_code}"), 8));
            }
            Err(Unencodable)
        }
        Type::Reference(inner, true) => {
            if abi::objc_out_parameter(ty, types) {
                return Ok((String::from("^@"), 8));
            }
            if matches!(
                inner.as_ref(),
                Type::Bool
                    | Type::Integer(8 | 16 | 32 | 64, _)
                    | Type::Binary(32 | 64)
                    | Type::Handle(_, HandleKind::Copy)
            ) || abi::c_layout_record(inner, types)
            {
                let (inner_code, _) = type_code_depth(inner, types, depth + 1)?;
                return Ok((format!("^{inner_code}"), 8));
            }
            Err(Unencodable)
        }
        Type::FixedArray(element, _) => {
            let len: usize = ty
                .fixed_length()
                .ok_or(Unencodable)?
                .try_into()
                .map_err(|_| Unencodable)?;
            let (elem_code, elem_size) = type_code_depth(element, types, depth + 1)?;
            let total = elem_size.checked_mul(len).ok_or(Unencodable)?;
            Ok((format!("[{len}{elem_code}]"), total))
        }
        Type::Record(id, arguments) if abi::c_layout_record(ty, types) => {
            let record = &types.records[*id];
            let tag = record.name.rsplit('.').next().unwrap_or(&record.name);
            let mut fields_code = String::new();
            for field in types.record_fields(*id, arguments) {
                let (code, _) = type_code_depth(&field, types, depth + 1)?;
                fields_code.push_str(&code);
            }
            let (size, _) = c_layout_size_align(ty, types, depth)?;
            Ok((format!("{{{tag}={fields_code}}}"), size))
        }
        _ => Err(Unencodable),
    }
}

fn c_layout_size_align(
    ty: &Type,
    types: &TypeContext<'_>,
    depth: usize,
) -> Result<(usize, usize), Unencodable> {
    if depth > MAX_NESTING {
        return Err(Unencodable);
    }
    match ty {
        Type::Integer(8, _) => Ok((1, 1)),
        Type::Integer(16, _) => Ok((2, 2)),
        Type::Integer(32, _) | Type::Binary(32) => Ok((4, 4)),
        Type::Integer(64, _)
        | Type::Binary(64)
        | Type::Handle(..)
        | Type::FnPtr(_)
        | Type::Reference(..) => Ok((8, 8)),
        Type::FixedArray(element, _) => {
            let len: usize = ty
                .fixed_length()
                .ok_or(Unencodable)?
                .try_into()
                .map_err(|_| Unencodable)?;
            let (size, align) = c_layout_size_align(element, types, depth + 1)?;
            Ok((size.checked_mul(len).ok_or(Unencodable)?, align))
        }
        Type::Record(id, arguments) if types.records[*id].c_layout.is_some() => {
            let pack = types.records[*id]
                .c_layout
                .and_then(|layout| layout.pack)
                .map(usize::from);
            let mut offset = 0usize;
            let mut struct_align = 1usize;
            for field in types.record_fields(*id, arguments) {
                let (fsize, natural_align) = c_layout_size_align(&field, types, depth + 1)?;
                let eff_align = pack.map_or(natural_align, |cap| natural_align.min(cap));
                let aligned = offset.div_ceil(eff_align) * eff_align;
                offset = aligned.checked_add(fsize).ok_or(Unencodable)?;
                struct_align = struct_align.max(eff_align);
            }
            let total_size = offset.max(1).div_ceil(struct_align) * struct_align;
            Ok((total_size, struct_align))
        }
        _ if abi::nullable(ty, types).is_some() => Ok((8, 8)),
        _ => Err(Unencodable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked_with(source: &str) -> crate::check::CheckedModule {
        crate::analyze(source).expect("checks")
    }

    #[test]
    fn method_and_block_signatures_match_apple_clang_arm64() {
        let module = checked_with(
            r#"
@trusted
extern class NSObject : ObjC.Object

@c_layout
record CGPoint { x: f64, y: f64 }

@c_layout
record CGSize { width: f64, height: f64 }

@c_layout
record CGRect { origin: CGPoint, size: CGSize }

@c_layout
record NSRange { location: i64u, length: i64u }

@c_layout
record Tiny1 { c: i8 }

@c_layout
record Odd6 { a: i16, b: i16, c: i16 }

def main :: unit -> i32 = \() -> 0
"#,
        );
        let types = module.types();
        let find_record = |suffix: &str| {
            let id = module
                .records
                .iter()
                .position(|r| r.name == suffix)
                .unwrap();
            Type::Record(id, Box::default())
        };
        let nsobject = Type::Handle("Main.NSObject".into(), HandleKind::ObjcLocal);
        let ref_obj = Type::Reference(Box::new(nsobject.clone()), false);
        let sel = Type::Handle(OBJC_SEL.into(), HandleKind::Copy);
        let cls = Type::Handle(OBJC_CLASS.into(), HandleKind::Copy);
        let mut_bool = Type::Reference(Box::new(Type::Bool), true);
        let maybe_id = module
            .unions
            .iter()
            .position(|u| u.origin == ModuleOrigin::Std && u.name == "Maybe.Maybe")
            .unwrap();
        let maybe_ref_obj = Type::Union(maybe_id, vec![ref_obj.clone()].into_boxed_slice());
        let maybe_owned_obj = Type::Union(maybe_id, vec![nsobject].into_boxed_slice());
        let out_err = Type::Reference(Box::new(maybe_owned_obj), true);
        let block_id = module
            .records
            .iter()
            .position(|r| r.origin == ModuleOrigin::Std && r.name == "ObjC.Block")
            .unwrap();
        let block_ty = Type::Record(block_id, vec![Type::Unit].into_boxed_slice());
        let ref_block = Type::Reference(Box::new(block_ty), false);

        // Q16@0:8 (-[NSObject hash])
        assert_eq!(
            signature(
                Receiver::Method,
                &[Type::Unit],
                &Type::Integer(64, false),
                &types
            )
            .unwrap(),
            "Q16@0:8"
        );
        // B24@0:8@16 (-[NSObject isEqual:])
        assert_eq!(
            signature(
                Receiver::Method,
                std::slice::from_ref(&maybe_ref_obj),
                &Type::Bool,
                &types,
            )
            .unwrap(),
            "B24@0:8@16"
        );
        // B48@0:8f16B20s24C28:32#40
        assert_eq!(
            signature(
                Receiver::Method,
                &[
                    Type::Binary(32),
                    Type::Bool,
                    Type::Integer(16, true),
                    Type::Integer(8, false),
                    sel.clone(),
                    cls.clone(),
                ],
                &Type::Bool,
                &types,
            )
            .unwrap(),
            "B48@0:8f16B20s24C28:32#40"
        );
        // q32@0:8@16^@24
        assert_eq!(
            signature(
                Receiver::Method,
                &[ref_obj.clone(), out_err],
                &Type::Integer(64, true),
                &types
            )
            .unwrap(),
            "q32@0:8@16^@24"
        );
        // v24@0:8@?16
        assert_eq!(
            signature(Receiver::Method, &[ref_block], &Type::Unit, &types).unwrap(),
            "v24@0:8@?16"
        );
        // {CGSize=dd}16@0:8
        let cg_size = find_record("Main.CGSize");
        assert_eq!(
            signature(Receiver::Method, &[Type::Unit], &cg_size, &types).unwrap(),
            "{CGSize=dd}16@0:8"
        );
        // {NSRange=QQ}16@0:8
        let ns_range = find_record("Main.NSRange");
        assert_eq!(
            signature(Receiver::Method, &[Type::Unit], &ns_range, &types).unwrap(),
            "{NSRange=QQ}16@0:8"
        );
        // v48@0:8{CGRect={CGPoint=dd}{CGSize=dd}}16
        let cg_rect = find_record("Main.CGRect");
        assert_eq!(
            signature(
                Receiver::Method,
                std::slice::from_ref(&cg_rect),
                &Type::Unit,
                &types,
            )
            .unwrap(),
            "v48@0:8{CGRect={CGPoint=dd}{CGSize=dd}}16"
        );
        // Small @c_layout structs use exact C byte size (1 and 6), not max(size, 4).
        let tiny1 = find_record("Main.Tiny1");
        let odd6 = find_record("Main.Odd6");
        assert_eq!(
            signature(
                Receiver::Method,
                &[tiny1, ref_obj.clone()],
                &Type::Unit,
                &types
            )
            .unwrap(),
            "v25@0:8{Tiny1=c}16@17"
        );
        assert_eq!(
            signature(
                Receiver::Method,
                &[odd6, ref_obj.clone()],
                &Type::Unit,
                &types
            )
            .unwrap(),
            "v30@0:8{Odd6=sss}16@22"
        );

        // Block signatures:
        // v8@?0
        assert_eq!(
            signature(Receiver::Block, &[Type::Unit], &Type::Unit, &types).unwrap(),
            "v8@?0"
        );
        // v32@?0@8Q16^B24 (enumerateObjectsUsingBlock:)
        assert_eq!(
            signature(
                Receiver::Block,
                &[maybe_ref_obj, Type::Integer(64, false), mut_bool],
                &Type::Unit,
                &types,
            )
            .unwrap(),
            "v32@?0@8Q16^B24"
        );
        // v24@?0f8B12s16C20
        assert_eq!(
            signature(
                Receiver::Block,
                &[
                    Type::Binary(32),
                    Type::Bool,
                    Type::Integer(16, true),
                    Type::Integer(8, false)
                ],
                &Type::Unit,
                &types,
            )
            .unwrap(),
            "v24@?0f8B12s16C20"
        );
        // B36@?0:8#16q24I32
        assert_eq!(
            signature(
                Receiver::Block,
                &[sel, cls, Type::Integer(64, true), Type::Integer(32, false)],
                &Type::Bool,
                &types,
            )
            .unwrap(),
            "B36@?0:8#16q24I32"
        );
        // d16@?0d8
        assert_eq!(
            signature(
                Receiver::Block,
                &[Type::Binary(64)],
                &Type::Binary(64),
                &types
            )
            .unwrap(),
            "d16@?0d8"
        );
        // v56@?0{CGRect={CGPoint=dd}{CGSize=dd}}8{NSRange=QQ}40
        assert_eq!(
            signature(Receiver::Block, &[cg_rect, ns_range], &Type::Unit, &types).unwrap(),
            "v56@?0{CGRect={CGPoint=dd}{CGSize=dd}}8{NSRange=QQ}40"
        );
    }
}
