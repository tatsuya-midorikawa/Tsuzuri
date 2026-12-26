//! Kernels for non-CPU backends (F09 Phase 2).
//!
//! A program that builds a non-CPU `Gpu.Backend` value may run device operations (`DEVICE_FORMS`:
//! `init`, `map`, `map2`, `reduce`, `matmul`, and their `_relaxed` variants) on a device of that
//! backend, so the compiler embeds the kernel of every call site. Two passes do it:
//!
//! 1. `retarget_calls`, before specialization: the user's references to the public `Gpu` functions
//!    listed in `DEVICE_FORMS` (`request`, `init`, `map`, `map2`, `reduce`, `matmul`, and each
//!    `_relaxed` variant) name the private `*_on` std functions instead. The kernel-carrying `_on`
//!    functions take one more argument, the kernel number, which a retargeted call fills with a
//!    marker that says whether the call was relaxed. They are private to `std/Gpu.tz`, so user
//!    code cannot call them with a number of its own (E1022); `Gpu.__run*` also compares the lane
//!    kinds of the numbered kernel with its element types.
//! 2. `lower_kernels`, after specialization, when every callback is a known function: it builds the
//!    kernels, stores them in `CheckedModule::gpu`, and replaces each marker with the number of
//!    the call's kernel (-1 when a strict call has no kernel for a device, which traps there).
//!
//! A program that never names a non-CPU backend takes neither pass, so its IR does not change.
//!
//! A kernel carries the sources of the backends that the program names (F09 Phase 3): WGSL when it
//! constructs `Gpu.WebGpu`, a SPIR-V module when it constructs `Gpu.Vulkan` or `Gpu.Auto`, whose
//! per-call choice between the CPU reference and Vulkan reads the same descriptor.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    check::{CheckedModule, FunctionRef, ModuleOrigin, Type, TypedExpr, TypedExprKind},
    diagnostic::Diagnostic,
    gpu,
};

/// The device features that a kernel can need (`tsuzuri_gpu_open`'s `features`). Each backend tests
/// only its own bits: shader-f16 for WebGPU; 64-bit integers and the strict float controls for
/// Vulkan.
pub const FEATURE_F16: u32 = 1;
pub use crate::gpu::{FEATURE_INT64, FEATURE_STRICT_FLOAT};
const _: () = assert!(FEATURE_F16 & (FEATURE_INT64 | FEATURE_STRICT_FLOAT) == 0);

/// The bit of a kernel's `flags` that marks floating-point operations as relaxed.
pub const FLAG_RELAXED: u32 = 1;

/// The bit of a matmul kernel's `flags` that marks its SPIR-V shader as a 64x64 register-blocked
/// tile (instead of the legacy 16x16 tile).
pub const FLAG_MATMUL_SPIRV_BLOCK64: u32 = 2;

/// The bit of a matmul kernel's `flags` that marks its WGSL shader as a 64x64 register-blocked
/// tile (instead of the legacy 16x16 tile).
pub const FLAG_MATMUL_WGSL_BLOCK64: u32 = 4;

/// The lane kinds of a kernel descriptor: 32-bit integers, f32, f16, and 64-bit integers.
pub const LANE_32: u32 = 1;
pub const LANE_F32: u32 = 2;
pub const LANE_F16: u32 = 3;
pub const LANE_64: u32 = 4;

/// A retargeted call carries `MARKER + relaxed` as its kernel number until `lower_kernels`.
const MARKER: u128 = 1 << 40;

/// The kernel number of a call whose kernel does not exist for a device.
const NO_KERNEL: u128 = u64::MAX as u128;

/// One kernel of the program: the embedded sources of a callback for the non-CPU backends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuKernelBlob {
    /// The function id of the callback.
    pub callback: usize,
    pub relaxed: bool,
    /// `FLAG_RELAXED` for a relaxed kernel.
    pub flags: u32,
    /// The input lane kind in bits 0 to 7 and the output lane kind in bits 8 to 15.
    pub lanes: u32,
    /// The device features the kernel needs.
    pub features: u32,
    /// WGSL text for WebGPU, when the program constructs `Gpu.WebGpu` and the kernel has WGSL.
    pub wgsl: Option<String>,
    /// A SPIR-V module for Vulkan (little-endian words), when the program constructs `Gpu.Vulkan`
    /// or `Gpu.Auto` and the kernel can be expressed in SPIR-V.
    pub spirv: Option<Vec<u8>>,
    /// A lower bound of the operations one lane of the SPIR-V kernel executes (the cheaper arm of a
    /// conditional, the left operand of `&&` and `||`; see `SpirvKernel::weight`), which `Gpu.Auto`
    /// prices the CPU run with; 0 without SPIR-V, otherwise from 1 to `i32::MAX` (the descriptor
    /// holds it in an `i32`).
    pub weight: u32,
}

/// The kernels that a program embeds and the features they need together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GpuProgram {
    pub kernels: Vec<GpuKernelBlob>,
    pub features: u32,
    /// The program constructs `Gpu.Vulkan` or `Gpu.Auto`, so its build carries the Vulkan runtime.
    pub vulkan: bool,
}

fn is_user(module: &CheckedModule, id: usize) -> bool {
    module.functions[id].origin.module != ModuleOrigin::Std
}

/// The `Gpu.Backend` cases other than `CpuReference` that some user function builds, by name.
fn constructed_backends(module: &CheckedModule) -> BTreeSet<&str> {
    let mut names = BTreeSet::new();
    let Some(backend) = module
        .unions
        .iter()
        .position(|union| union.origin == ModuleOrigin::Std && union.name == "Gpu.Backend")
    else {
        return names;
    };
    for id in (0..module.functions.len()).filter(|id| is_user(module, *id)) {
        let mut pending = vec![&module.functions[id].body];
        while let Some(expression) = pending.pop() {
            if let TypedExprKind::Construct {
                union_id, case_id, ..
            } = &expression.kind
                && *union_id == backend
                && *case_id != 0
            {
                names.insert(module.unions[backend].cases[*case_id].0.as_str());
            }
            pending.extend(expression.children());
        }
    }
    names
}

/// Whether some user function builds a `Gpu.Backend` other than `CpuReference`.
pub fn uses_devices(module: &CheckedModule) -> bool {
    !constructed_backends(module).is_empty()
}

/// The sources that the program's backends read: WGSL for `Gpu.WebGpu`, SPIR-V for `Gpu.Vulkan` and
/// `Gpu.Auto`.
#[derive(Clone, Copy)]
struct Sources {
    wgsl: bool,
    spirv: bool,
}

impl Sources {
    fn of(module: &CheckedModule) -> Self {
        let names = constructed_backends(module);
        Self {
            wgsl: names.contains("WebGpu"),
            spirv: names.contains("Vulkan") || names.contains("Auto"),
        }
    }
}

fn std_gpu_function(module: &CheckedModule, name: &str) -> Option<usize> {
    module.functions.iter().position(|function| {
        function.module == "Gpu"
            && function.origin.module == ModuleOrigin::Std
            && function.name == name
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeviceOp {
    Init,
    Map,
    Map2,
    Reduce,
    Matmul,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeviceForm {
    /// Public `Gpu.<name>` function that user code writes.
    pub(crate) public_name: &'static str,
    /// Private `Gpu.<target>` function (`*_on`) that `retarget_calls` rewrites it to.
    pub(crate) target: &'static str,
    /// `Some((op, relaxed))` for kernel-carrying operations, `None` for `request` -> `request_on`.
    pub(crate) op: Option<(DeviceOp, bool)>,
}

/// Single source of truth for device-aware `std/Gpu.tz` redirections (F09, NC13, PR49): shared by
/// `retarget_calls`, `instances`, and `package_summary::StdSummary::solve_removed`.
pub(crate) const DEVICE_FORMS: &[DeviceForm] = &[
    DeviceForm {
        public_name: "request",
        target: "request_on",
        op: None,
    },
    DeviceForm {
        public_name: "init",
        target: "init_on",
        op: Some((DeviceOp::Init, false)),
    },
    DeviceForm {
        public_name: "init_relaxed",
        target: "init_on",
        op: Some((DeviceOp::Init, true)),
    },
    DeviceForm {
        public_name: "map",
        target: "map_on",
        op: Some((DeviceOp::Map, false)),
    },
    DeviceForm {
        public_name: "map_relaxed",
        target: "map_on",
        op: Some((DeviceOp::Map, true)),
    },
    DeviceForm {
        public_name: "map2",
        target: "map2_on",
        op: Some((DeviceOp::Map2, false)),
    },
    DeviceForm {
        public_name: "map2_relaxed",
        target: "map2_on",
        op: Some((DeviceOp::Map2, true)),
    },
    DeviceForm {
        public_name: "reduce",
        target: "reduce_on",
        op: Some((DeviceOp::Reduce, false)),
    },
    DeviceForm {
        public_name: "reduce_relaxed",
        target: "reduce_on",
        op: Some((DeviceOp::Reduce, true)),
    },
    DeviceForm {
        public_name: "matmul",
        target: "matmul_on",
        op: Some((DeviceOp::Matmul, false)),
    },
    DeviceForm {
        public_name: "matmul_relaxed",
        target: "matmul_on",
        op: Some((DeviceOp::Matmul, true)),
    },
];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum SiteKey {
    Unary(usize, bool),
    Map2(usize, bool),
    Reduce(usize, bool),
    Matmul(Type, bool),
}

/// Names the device-aware std functions at the user's calls (pass 1).
pub(crate) fn retarget_calls(module: &mut CheckedModule) {
    if !uses_devices(module) {
        return;
    }
    // PB20: a body anywhere in the program decides how every device call is checked.
    crate::package_summary::note(crate::package_summary::Counter::DeviceBackends, 1);
    let find = |name| std_gpu_function(module, name);
    let request = find("request");
    let request_on = find("request_on");
    debug_assert!(
        request.is_none() || request_on.is_some(),
        "Gpu.request is present but its device target Gpu.request_on is missing"
    );
    let request_retarget = request.zip(request_on);
    // (callee, retargeted callee, number of arguments before the kernel number, relaxed)
    let mut calls = BTreeMap::new();
    for form in DEVICE_FORMS {
        let Some((_, relaxed)) = form.op else {
            continue;
        };
        if let Some(id) = find(form.public_name) {
            let target = find(form.target);
            debug_assert!(
                target.is_some(),
                "Gpu.{} is present but its device target Gpu.{} is missing",
                form.public_name,
                form.target
            );
            if let Some(target) = target {
                calls.insert(
                    id,
                    (
                        target,
                        module.functions[id].signature.parameters.len(),
                        relaxed,
                    ),
                );
            }
        }
    }
    if request_retarget.is_none() && calls.is_empty() {
        return;
    }
    let users: Vec<usize> = (0..module.functions.len())
        .filter(|id| is_user(module, *id))
        .collect();
    for id in users {
        retarget(&mut module.functions[id].body, request_retarget, &calls);
    }
}

fn retarget(
    expression: &mut TypedExpr,
    request_retarget: Option<(usize, usize)>,
    calls: &BTreeMap<usize, (usize, usize, bool)>,
) {
    expression
        .try_for_each_child_mut(&mut |child| {
            retarget(child, request_retarget, calls);
            Ok(())
        })
        .expect("retargeting children cannot fail");
    match &mut expression.kind {
        TypedExprKind::Function(FunctionRef::User(id))
            if request_retarget.is_some_and(|(request, _)| *id == request) =>
        {
            *id = request_retarget.unwrap().1;
        }
        TypedExprKind::Call(callee, arguments) => {
            let TypedExprKind::GenericFunction(id, types) = &callee.kind else {
                return;
            };
            let Some((target, arity, relaxed)) = calls.get(id) else {
                return;
            };
            if arguments.len() != *arity {
                return;
            }
            callee.kind = TypedExprKind::GenericFunction(*target, types.clone());
            if let Type::Function(parameters, _) = &mut callee.ty {
                std::sync::Arc::make_mut(parameters).push(Type::I64);
            }
            arguments.push(TypedExpr {
                kind: TypedExprKind::Int(MARKER + u128::from(*relaxed)),
                ty: Type::I64,
                span: expression.span,
            });
        }
        _ => {}
    }
}

/// The specialized instances of the kernel-carrying `*_on` functions in [`DEVICE_FORMS`].
fn instances(module: &CheckedModule) -> BTreeMap<usize, DeviceOp> {
    module
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| {
            function.module == "Gpu" && function.origin.module == ModuleOrigin::Std
        })
        .filter_map(|(id, function)| {
            let base = function.name.split('.').next()?;
            let (op, _) = DEVICE_FORMS
                .iter()
                .find_map(|form| (form.target == base).then_some(form.op).flatten())?;
            Some((id, op))
        })
        .collect()
}

/// The site key of a call of a device-aware `_on` instance.
fn device_call(expression: &TypedExpr, instances: &BTreeMap<usize, DeviceOp>) -> Option<SiteKey> {
    let TypedExprKind::Call(callee, arguments) = &expression.kind else {
        return None;
    };
    let TypedExprKind::Function(FunctionRef::User(id)) = &callee.kind else {
        return None;
    };
    let op = *instances.get(id)?;
    let relaxed = marked(arguments.last()?)?;
    let callback_of = |idx: usize| -> Option<usize> {
        match &arguments.get(idx)?.peel_callable_cast().kind {
            TypedExprKind::Function(FunctionRef::User(callback)) => Some(*callback),
            TypedExprKind::Closure(callback, captures) if captures.is_empty() => Some(*callback),
            _ => None,
        }
    };
    match op {
        DeviceOp::Init => Some(SiteKey::Unary(callback_of(2)?, relaxed)),
        DeviceOp::Map => Some(SiteKey::Unary(callback_of(1)?, relaxed)),
        DeviceOp::Map2 => Some(SiteKey::Map2(callback_of(1)?, relaxed)),
        DeviceOp::Reduce => Some(SiteKey::Reduce(callback_of(2)?, relaxed)),
        DeviceOp::Matmul => {
            let Type::Record(_, types) = &expression.ty else {
                return None;
            };
            Some(SiteKey::Matmul(types.first()?.clone(), relaxed))
        }
    }
}

pub(crate) fn marked(marker: &TypedExpr) -> Option<bool> {
    match marker.kind {
        TypedExprKind::Int(value) if value >= MARKER && value - MARKER <= 1 => Some(value > MARKER),
        _ => None,
    }
}

/// The lane kind of a buffer element type, or `None` for a type that no kernel descriptor has.
pub(crate) fn lane(ty: &Type) -> Option<u32> {
    match ty {
        Type::Integer(32, _) => Some(LANE_32),
        Type::Binary(32) => Some(LANE_F32),
        Type::Binary(16) => Some(LANE_F16),
        Type::Integer(64, _) => Some(LANE_64),
        _ => None,
    }
}

/// The kernel of a call site for the backends that the program names, or `None` when a strict call
/// has no source for any of them.
fn blob(
    module: &CheckedModule,
    site: &SiteKey,
    sources: Sources,
) -> Result<Option<GpuKernelBlob>, Diagnostic> {
    let (callback, relaxed, lanes, wgsl, spirv, extra_flags) = match site {
        SiteKey::Unary(cb, relaxed) => {
            let kernel = gpu::extract_kernel(module, *cb)?;
            let wgsl = match (sources.wgsl, *relaxed) {
                (false, _) => None,
                (true, true) => Some(kernel.wgsl_relaxed()?),
                (true, false) => kernel.wgsl().ok(),
            };
            let spirv = match (sources.spirv, *relaxed) {
                (false, _) => None,
                (true, true) => kernel.spirv_relaxed().ok(),
                (true, false) => kernel.spirv().ok(),
            };
            let signature = &module.functions[*cb].signature;
            let (Some(input), Some(output)) =
                (lane(&signature.parameters[0]), lane(&signature.result))
            else {
                return Ok(None);
            };
            (*cb, *relaxed, input | (output << 8), wgsl, spirv, 0)
        }
        SiteKey::Map2(cb, relaxed) => {
            let kernel = gpu::extract_kernel_arity(module, *cb, 2)?;
            let wgsl = match (sources.wgsl, *relaxed) {
                (false, _) => None,
                (true, true) => Some(kernel.wgsl_map2(true)?),
                (true, false) => kernel.wgsl_map2(false).ok(),
            };
            let spirv = match (sources.spirv, *relaxed) {
                (false, _) => None,
                (true, r) => kernel.spirv_map2(r).ok(),
            };
            let signature = &module.functions[*cb].signature;
            let (Some(left), Some(right), Some(output)) = (
                lane(&signature.parameters[0]),
                lane(&signature.parameters[1]),
                lane(&signature.result),
            ) else {
                return Ok(None);
            };
            (
                *cb,
                *relaxed,
                left | (right << 8) | (output << 16),
                wgsl,
                spirv,
                0,
            )
        }
        SiteKey::Reduce(cb, relaxed) => {
            let kernel = gpu::extract_kernel_arity(module, *cb, 2)?;
            let wgsl = match (sources.wgsl, *relaxed) {
                (false, _) => None,
                (true, true) => Some(kernel.wgsl_reduce(true)?),
                (true, false) => kernel.wgsl_reduce(false).ok(),
            };
            let spirv = match (sources.spirv, *relaxed) {
                (false, _) => None,
                (true, r) => kernel.spirv_reduce(r).ok(),
            };
            let signature = &module.functions[*cb].signature;
            let Some(elem) = lane(&signature.result) else {
                return Ok(None);
            };
            (*cb, *relaxed, elem | (elem << 8), wgsl, spirv, 0)
        }
        SiteKey::Matmul(ty, relaxed) => {
            let span = crate::diagnostic::Span::default();
            let wgsl = match (sources.wgsl, *relaxed) {
                (false, _) => None,
                (true, true) => Some(gpu::matmul_wgsl(ty, true, span)?),
                (true, false) => gpu::matmul_wgsl(ty, false, span).ok(),
            };
            let spirv = match (sources.spirv, *relaxed) {
                (false, _) => None,
                (true, r) => gpu::matmul_spirv(ty, r, span).ok(),
            };
            let Some(elem) = lane(ty) else {
                return Ok(None);
            };
            let mut block_flags = 0;
            if spirv.is_some() {
                block_flags |= FLAG_MATMUL_SPIRV_BLOCK64;
            }
            if wgsl.is_some() {
                block_flags |= FLAG_MATMUL_WGSL_BLOCK64;
            }
            (
                usize::MAX,
                *relaxed,
                elem | (elem << 8) | (elem << 16),
                wgsl,
                spirv,
                block_flags,
            )
        }
    };
    if wgsl.is_none() && spirv.is_none() {
        return Ok(None);
    }
    let mut features = if wgsl
        .as_deref()
        .is_some_and(|text| text.contains("enable f16;"))
    {
        FEATURE_F16
    } else {
        0
    };
    let weight = spirv.as_ref().map_or(0, |module| module.weight);
    features |= spirv.as_ref().map_or(0, |module| module.features);
    Ok(Some(GpuKernelBlob {
        callback,
        relaxed,
        flags: (if relaxed { FLAG_RELAXED } else { 0 }) | extra_flags,
        lanes,
        features,
        wgsl,
        spirv: spirv.map(|module| module.bytes()),
        weight,
    }))
}

/// Builds the kernels of the calls of `_on` functions and numbers them (pass 2).
pub(crate) fn lower_kernels(module: &mut CheckedModule) -> Result<bool, Diagnostic> {
    let sources = Sources::of(module);
    module.gpu.vulkan = sources.spirv;
    let instances = instances(module);
    if instances.is_empty() {
        return Ok(false);
    }
    let mut sites = BTreeSet::new();
    for id in (0..module.functions.len()).filter(|id| is_user(module, *id)) {
        let mut pending = vec![&module.functions[id].body];
        while let Some(expression) = pending.pop() {
            if let Some(site) = device_call(expression, &instances) {
                sites.insert(site);
            }
            pending.extend(expression.children());
        }
    }
    let mut kernels = Vec::new();
    let mut numbers = BTreeMap::new();
    for site in sites {
        if let Some(blob) = blob(module, &site, sources)? {
            numbers.insert(site, kernels.len() as u128);
            kernels.push(blob);
        }
    }
    let users: Vec<usize> = (0..module.functions.len())
        .filter(|id| is_user(module, *id))
        .collect();
    for id in users {
        number(&mut module.functions[id].body, &instances, &numbers);
    }
    let features = kernels.iter().fold(0, |all, kernel| all | kernel.features);
    module.gpu = GpuProgram {
        kernels,
        features,
        vulkan: sources.spirv,
    };
    Ok(true)
}

fn number(
    expression: &mut TypedExpr,
    instances: &BTreeMap<usize, DeviceOp>,
    numbers: &BTreeMap<SiteKey, u128>,
) {
    expression
        .try_for_each_child_mut(&mut |child| {
            number(child, instances, numbers);
            Ok(())
        })
        .expect("numbering children cannot fail");
    let Some(site) = device_call(expression, instances) else {
        return;
    };
    let value = numbers.get(&site).copied().unwrap_or(NO_KERNEL);
    if let TypedExprKind::Call(_, arguments) = &mut expression.kind
        && let Some(marker) = arguments.last_mut()
    {
        marker.kind = TypedExprKind::Int(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_forms_table_matches_std_gpu_sources() {
        let gpu_src = crate::stdlib::SOURCES
            .iter()
            .find_map(|&(path, text)| (path == "std/Gpu.tz").then_some(text))
            .expect("std/Gpu.tz must exist in embedded stdlib::SOURCES");
        let mut std_on_defs = BTreeSet::new();
        let mut std_public_defs = BTreeSet::new();
        for line in gpu_src.lines() {
            let trimmed = line.trim_start();
            if let Some(rest) = trimmed.strip_prefix("private def ")
                && let Some(name) = rest.split_whitespace().next()
                && name.ends_with("_on")
            {
                std_on_defs.insert(name);
            } else if let Some(rest) = trimmed.strip_prefix("def ")
                && let Some(name) = rest.split_whitespace().next()
            {
                std_public_defs.insert(name);
            }
        }
        let table_targets: BTreeSet<&str> = DEVICE_FORMS.iter().map(|form| form.target).collect();
        assert_eq!(
            table_targets, std_on_defs,
            "DEVICE_FORMS targets must match every `private def *_on` in std/Gpu.tz"
        );
        for form in DEVICE_FORMS {
            assert!(
                std_public_defs.contains(form.public_name),
                "DEVICE_FORMS public_name `{}` is not a `def` in std/Gpu.tz",
                form.public_name
            );
        }
    }
}
