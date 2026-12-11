use std::collections::BTreeSet;
use std::fmt::Write;

use rustc_apfloat::ieee::{Half, Single};
use rustc_apfloat::{Float, FloatConvert};

use crate::{
    check::{CheckedModule, FunctionRef, Local, Type, TypedExpr, TypedExprKind, TypedMatchArm},
    diagnostic::{Diagnostic, DiagnosticKind, Span},
    llvm,
    syntax::{BinaryOp, UnaryOp},
};

mod spirv;
pub use spirv::{FEATURE_INT64, FEATURE_STRICT_FLOAT, Lane, SpirvKernel, matmul_spirv};

#[derive(Debug)]
pub struct GpuKernel<'a> {
    module: &'a CheckedModule,
    function: usize,
    functions: BTreeSet<usize>,
}

fn scalar(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Bool | Type::Integer(32 | 64, _) | Type::Binary(16 | 32 | 64)
    )
}

fn unsupported(kind: DiagnosticKind, message: &str, span: Span) -> Diagnostic {
    Diagnostic::of(kind, message, span)
}

/// Unwraps an irrefutable, single-arm, guard-free, test-free `TypedExprKind::Match` (for example,
/// a wildcard or type-annotated scalar lambda parameter such as `\_ -> c` or `\(x: i32) -> ...`).
pub(super) fn unconditional_match(
    arms: &[TypedMatchArm],
) -> Option<(&[(Local, TypedExpr)], &TypedExpr)> {
    let [arm] = arms else {
        return None;
    };
    if arm.guard.is_some() {
        return None;
    }
    let [alternative] = arm.alternatives.as_slice() else {
        return None;
    };
    if !alternative.steps.is_empty() {
        return None;
    }
    Some((&alternative.bindings, &arm.body))
}

fn buffer_lane_type(ty: &Type) -> Option<&Type> {
    let inner = match ty {
        Type::Reference(inner, _) => inner.as_ref(),
        other => other,
    };
    match inner {
        Type::Record(_, types) => types.first(),
        _ => None,
    }
}

fn check_buffer_lane(ty: Option<&Type>, span: Span) -> Result<&Type, Diagnostic> {
    let Some(elem) = ty else {
        return Err(unsupported(
            DiagnosticKind::GpuBufferElementType,
            "GPU operations require a concrete buffer type",
            span,
        ));
    };
    if !scalar(elem) || *elem == Type::Bool {
        return Err(unsupported(
            DiagnosticKind::GpuBufferElementType,
            "GPU buffers require 32/64-bit integer or binary floating-point scalar elements",
            span,
        ));
    }
    Ok(elem)
}

pub(crate) fn validate_calls(module: &CheckedModule) -> Result<(), Diagnostic> {
    let apis: std::collections::BTreeMap<_, _> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| {
            function.module == "Gpu" && function.origin.module == crate::check::ModuleOrigin::Std
        })
        .filter_map(|(id, function)| {
            let name = function.name.split('.').next().unwrap();
            matches!(
                name,
                "init"
                    | "map"
                    | "map2"
                    | "reduce"
                    | "matmul"
                    | "init_relaxed"
                    | "map_relaxed"
                    | "map2_relaxed"
                    | "reduce_relaxed"
                    | "matmul_relaxed"
                    | "init_on"
                    | "map_on"
                    | "map2_on"
                    | "reduce_on"
                    | "matmul_on"
                    | "from_array"
            )
            .then_some((id, name))
        })
        .collect();
    if apis.is_empty() {
        return Ok(());
    }
    for function in &module.functions {
        if function.origin.module == crate::check::ModuleOrigin::Std {
            continue;
        }
        let mut pending = vec![(&function.body, false)];
        while let Some((expression, direct_callee)) = pending.pop() {
            if let TypedExprKind::Function(FunctionRef::User(id)) = &expression.kind
                && apis.contains_key(id)
                && !direct_callee
            {
                return Err(unsupported(
                    DiagnosticKind::GpuOperationNotDirect,
                    "GPU operations cannot escape as function values; use direct full application",
                    expression.span,
                ));
            }
            if let TypedExprKind::Call(callee, arguments) = &expression.kind
                && let TypedExprKind::Function(FunctionRef::User(id)) = &callee.kind
                && let Some(name) = apis.get(id)
            {
                if arguments.len() != module.functions[*id].signature.parameters.len() {
                    return Err(unsupported(
                        DiagnosticKind::GpuOperationNotDirect,
                        "GPU operations require direct full application",
                        expression.span,
                    ));
                }
                let relaxed = name.ends_with("_relaxed")
                    || arguments
                        .last()
                        .and_then(crate::gpu_devices::marked)
                        .unwrap_or(false);
                let is_reduce = name.starts_with("reduce");
                let is_map2 = name.starts_with("map2");
                let is_matmul = name.starts_with("matmul");
                if is_reduce {
                    check_buffer_lane(Some(&expression.ty), expression.span)?;
                    check_buffer_lane(buffer_lane_type(&arguments[3].ty), arguments[3].span)?;
                } else {
                    let elem =
                        check_buffer_lane(buffer_lane_type(&expression.ty), expression.span)?;
                    if is_map2 {
                        check_buffer_lane(buffer_lane_type(&arguments[2].ty), arguments[2].span)?;
                        check_buffer_lane(buffer_lane_type(&arguments[3].ty), arguments[3].span)?;
                    } else if is_matmul {
                        check_buffer_lane(buffer_lane_type(&arguments[4].ty), arguments[4].span)?;
                        check_buffer_lane(buffer_lane_type(&arguments[5].ty), arguments[5].span)?;
                        if relaxed {
                            let _ = wgsl_type(elem, true, expression.span)?;
                        }
                    }
                }
                if *name != "from_array" && !is_matmul {
                    let (cb_idx, arity) = if name.starts_with("init") {
                        (2, 1)
                    } else if is_reduce {
                        (2, 2)
                    } else if is_map2 {
                        (1, 2)
                    } else {
                        (1, 1)
                    };
                    let callback = &arguments[cb_idx];
                    let target = match &callback.kind {
                        TypedExprKind::Function(FunctionRef::User(id)) => *id,
                        TypedExprKind::Closure(id, captures) if captures.is_empty() => *id,
                        _ => {
                            return Err(unsupported(
                                DiagnosticKind::GpuCallbackNotKnown,
                                "GPU operations require a known function or capture-free lambda",
                                callback.span,
                            ));
                        }
                    };
                    let kernel = extract_kernel_arity(module, target, arity)?;
                    if relaxed {
                        if is_reduce {
                            kernel.wgsl_reduce(true)?;
                        } else if is_map2 {
                            kernel.wgsl_map2(true)?;
                        } else {
                            kernel.wgsl_relaxed()?;
                        }
                    }
                }
            }
            if let TypedExprKind::Call(callee, arguments) = &expression.kind {
                pending.push((callee, true));
                pending.extend(arguments.iter().map(|argument| (argument, false)));
            } else {
                pending.extend(
                    expression
                        .children()
                        .into_iter()
                        .map(|child| (child, false)),
                );
            }
        }
    }
    Ok(())
}

pub fn extract_kernel(
    module: &CheckedModule,
    function: usize,
) -> Result<GpuKernel<'_>, Diagnostic> {
    extract_kernel_arity(module, function, 1)
}

pub fn extract_kernel_arity(
    module: &CheckedModule,
    function: usize,
    arity: usize,
) -> Result<GpuKernel<'_>, Diagnostic> {
    let root = module.functions.get(function).ok_or_else(|| {
        unsupported(
            DiagnosticKind::GpuKernelMissing,
            "GPU kernel function does not exist",
            Span::default(),
        )
    })?;
    if root.signature.parameters.len() != arity
        || !root.signature.parameters.iter().all(scalar)
        || !scalar(&root.signature.result)
    {
        return Err(unsupported(
            DiagnosticKind::GpuKernelSignature,
            if arity == 1 {
                "GPU kernels require one scalar parameter and a scalar result"
            } else {
                "GPU binary kernels require two scalar parameters and a scalar result"
            },
            root.span,
        ));
    }
    let mut functions = BTreeSet::new();
    let mut active = BTreeSet::new();
    let mut pending = vec![(function, 0, false)];
    let mut nodes = 0;
    while let Some((id, depth, leaving)) = pending.pop() {
        if leaving {
            active.remove(&id);
            functions.insert(id);
            continue;
        }
        let function = &module.functions[id];
        if active.contains(&id) {
            return Err(unsupported(
                DiagnosticKind::GpuKernelRecursion,
                "GPU kernels cannot call recursive functions",
                function.span,
            ));
        }
        if functions.contains(&id) {
            continue;
        }
        if depth >= 128 || functions.len() + active.len() >= 1024 {
            return Err(Diagnostic::of(
                DiagnosticKind::GpuKernelLimit,
                "GPU kernel exceeds 128 call levels or 1024 functions",
                function.span,
            ));
        }
        if function.capture_count != 0
            || function.is_once
            || !scalar(&function.signature.result)
            || !function.signature.parameters.iter().all(scalar)
        {
            return Err(unsupported(
                DiagnosticKind::GpuKernelSignature,
                "GPU kernel calls must have scalar signatures and no captures",
                function.span,
            ));
        }
        active.insert(id);
        pending.push((id, depth, true));
        let mut expressions = vec![&function.body];
        while let Some(expression) = expressions.pop() {
            nodes += 1;
            if nodes > 65536 {
                return Err(Diagnostic::of(
                    DiagnosticKind::GpuKernelLimit,
                    "GPU kernel exceeds 65536 expression nodes",
                    expression.span,
                ));
            }
            if !scalar(&expression.ty) && expression.ty != Type::Unit {
                return Err(unsupported(
                    DiagnosticKind::GpuUnsupportedType,
                    "GPU kernels cannot allocate or carry nonscalar values",
                    expression.span,
                ));
            }
            match &expression.kind {
                TypedExprKind::Int(_)
                | TypedExprKind::Float(_)
                | TypedExprKind::Rational(_)
                | TypedExprKind::Bool(_)
                | TypedExprKind::Unit
                | TypedExprKind::Local(_) => {}
                TypedExprKind::Unary(..)
                | TypedExprKind::Binary(..)
                | TypedExprKind::Cast(_)
                | TypedExprKind::If { .. }
                | TypedExprKind::Block { .. } => {
                    expressions.extend(expression.children());
                }
                TypedExprKind::Match(m) if unconditional_match(&m.arms).is_some() => {
                    expressions.extend(expression.children());
                }
                TypedExprKind::Assign(place, value)
                    if matches!(place.kind, TypedExprKind::Local(_)) =>
                {
                    expressions.push(value);
                }
                TypedExprKind::Call(callee, arguments) => {
                    let called = match &callee.kind {
                        TypedExprKind::Function(FunctionRef::User(called)) => *called,
                        TypedExprKind::Closure(called, captures) if captures.is_empty() => *called,
                        _ => {
                            return Err(unsupported(
                                DiagnosticKind::GpuCallbackNotKnown,
                                "GPU kernels require direct known calls without captures",
                                callee.span,
                            ));
                        }
                    };
                    if arguments.len() != module.functions[called].signature.parameters.len() {
                        return Err(unsupported(
                            DiagnosticKind::GpuOperationNotDirect,
                            "GPU kernel calls must be fully applied",
                            callee.span,
                        ));
                    }
                    pending.push((called, depth + 1, false));
                    expressions.extend(arguments);
                }
                _ => {
                    return Err(unsupported(
                        DiagnosticKind::GpuUnsupportedConstruct,
                        "GPU kernels do not support allocation, borrows, host calls, loops, tzroutines, or assertions",
                        expression.span,
                    ));
                }
            }
        }
    }
    match crate::check::pure_rules::reachable_effect(module, function) {
        Ok(None) => {}
        Ok(Some(effect)) => {
            return Err(unsupported(
                DiagnosticKind::GpuKernelEffect,
                &format!("GPU kernel {}", effect.reason()),
                root.span,
            ));
        }
        Err(_) => {
            return Err(Diagnostic::of(
                DiagnosticKind::GpuEffectAnalysisLimit,
                "GPU kernel cannot be proven effect-free within the analysis limits",
                root.span,
            ));
        }
    }
    Ok(GpuKernel {
        module,
        function,
        functions,
    })
}

impl GpuKernel<'_> {
    pub fn name(&self) -> String {
        self.module.functions[self.function].qualified_name()
    }

    pub fn function_count(&self) -> usize {
        self.functions.len()
    }

    pub fn cpu_reference(&self, wasm: bool) -> Result<String, Diagnostic> {
        llvm::emit_target(self.module, llvm::Entry::Library, wasm)
    }

    /// The strict WGSL of the kernel: 32-bit integer lanes that match the CPU reference bit for bit.
    pub fn wgsl(&self) -> Result<String, Diagnostic> {
        self.emit_wgsl(false)
    }

    /// The relaxed WGSL of the kernel (F09): f32, i32, and i32u lanes, evaluated with the
    /// floating-point freedoms of WGSL. Its first line names the contract.
    pub fn wgsl_relaxed(&self) -> Result<String, Diagnostic> {
        self.emit_wgsl(true)
    }

    fn emit_wgsl(&self, relaxed: bool) -> Result<String, Diagnostic> {
        let root = &self.module.functions[self.function];
        if !relaxed
            && (!matches!(root.signature.parameters[0], Type::Integer(32, _))
                || !matches!(root.signature.result, Type::Integer(32, _)))
        {
            return Err(unsupported(
                DiagnosticKind::GpuUnsupportedType,
                "strict WebGPU kernels require i32 or i32u buffer lanes; 64-bit lanes are unavailable and f32 or f16 lanes need --emit wgsl-relaxed",
                root.span,
            ));
        }
        let input = wgsl_type(&root.signature.parameters[0], relaxed, root.span)?;
        let output = wgsl_type(&root.signature.result, relaxed, root.span)?;
        let mut text = String::new();
        if relaxed {
            if input == "bool" || output == "bool" {
                return Err(unsupported(
                    DiagnosticKind::GpuUnsupportedType,
                    RELAXED_BOOL_LANE,
                    root.span,
                ));
            }
            let _ = writeln!(
                text,
                "// tsuzuri-gpu float=relaxed input={input} output={output}"
            );
        }
        let mut body = String::new();
        let _ = write!(
            body,
            "struct Params {{ length: u32 }}\n@group(0) @binding(0) var<storage, read> input_values: array<{input}>;\n@group(0) @binding(1) var<storage, read_write> output_values: array<{output}>;\n@group(0) @binding(2) var<uniform> params: Params;\n"
        );
        for id in &self.functions {
            let function = &self.module.functions[*id];
            let mut emitter = Wgsl {
                text: String::new(),
                next: 0,
                relaxed,
                depth: 1,
            };
            let mut parameters = Vec::new();
            for local in &function.parameters {
                let ty = wgsl_type(&local.ty, relaxed, local.span)?;
                if local.mutable {
                    // A WGSL parameter cannot be assigned: the body gets a variable of the local's name.
                    parameters.push(format!("param_{}: {ty}", local.id));
                    emitter.emit(
                        local.span,
                        &format!("var local_{0}: {ty} = param_{0};", local.id),
                    )?;
                } else {
                    parameters.push(format!("local_{}: {ty}", local.id));
                }
            }
            let parameters = parameters.join(", ");
            let result = wgsl_type(&function.signature.result, relaxed, function.span)?;
            let value = emitter.expression(&function.body)?;
            let _ = writeln!(
                body,
                "fn kernel_{id}({parameters}) -> {result} {{\n{}return {value};\n}}",
                emitter.text
            );
        }
        let id = self.function;
        let _ = writeln!(
            body,
            "@compute @workgroup_size(256)\nfn map_main(@builtin(global_invocation_id) invocation: vec3<u32>) {{\nif (invocation.x < params.length) {{ output_values[invocation.x] = kernel_{id}(input_values[invocation.x]); }}\n}}\n@compute @workgroup_size(256)\nfn init_main(@builtin(global_invocation_id) invocation: vec3<u32>) {{\nif (invocation.x < params.length) {{ output_values[invocation.x] = kernel_{id}({input}(invocation.x)); }}\n}}"
        );
        // WGSL wants `enable f16;` before the first declaration, so it follows once the whole kernel is known.
        if body.contains("f16") {
            text.push_str("enable f16;\n");
        }
        text.push_str(&body);
        Ok(text)
    }

    fn emit_wgsl_functions(&self, relaxed: bool) -> Result<String, Diagnostic> {
        let mut body = String::new();
        for id in &self.functions {
            let function = &self.module.functions[*id];
            let mut emitter = Wgsl {
                text: String::new(),
                next: 0,
                relaxed,
                depth: 1,
            };
            let mut parameters = Vec::new();
            for local in &function.parameters {
                let ty = wgsl_type(&local.ty, relaxed, local.span)?;
                if local.mutable {
                    parameters.push(format!("param_{}: {ty}", local.id));
                    emitter.emit(
                        local.span,
                        &format!("var local_{0}: {ty} = param_{0};", local.id),
                    )?;
                } else {
                    parameters.push(format!("local_{}: {ty}", local.id));
                }
            }
            let parameters = parameters.join(", ");
            let result = wgsl_type(&function.signature.result, relaxed, function.span)?;
            let value = emitter.expression(&function.body)?;
            let _ = writeln!(
                body,
                "fn kernel_{id}({parameters}) -> {result} {{\n{}return {value};\n}}",
                emitter.text
            );
        }
        Ok(body)
    }

    /// WGSL compute shader for `Gpu.map2` / `Gpu.map2_relaxed` (`map2_main`).
    pub fn wgsl_map2(&self, relaxed: bool) -> Result<String, Diagnostic> {
        let root = &self.module.functions[self.function];
        if !relaxed
            && (!matches!(root.signature.parameters[0], Type::Integer(32, _))
                || !matches!(root.signature.parameters[1], Type::Integer(32, _))
                || !matches!(root.signature.result, Type::Integer(32, _)))
        {
            return Err(unsupported(
                DiagnosticKind::GpuUnsupportedType,
                "strict WebGPU map2 kernels require i32 or i32u buffer lanes; use Gpu.map2_relaxed for f32/f16",
                root.span,
            ));
        }
        let left = wgsl_type(&root.signature.parameters[0], relaxed, root.span)?;
        let right = wgsl_type(&root.signature.parameters[1], relaxed, root.span)?;
        let output = wgsl_type(&root.signature.result, relaxed, root.span)?;
        if left == "bool" || right == "bool" || output == "bool" {
            return Err(unsupported(
                DiagnosticKind::GpuUnsupportedType,
                RELAXED_BOOL_LANE,
                root.span,
            ));
        }
        let mut text = String::new();
        if relaxed {
            let _ = writeln!(
                text,
                "// tsuzuri-gpu float=relaxed left={left} right={right} output={output}"
            );
        }
        let mut body = String::new();
        let _ = write!(
            body,
            "struct Params {{ length: u32, left_stride: u32, right_stride: u32, base: u32 }}\n\
             @group(0) @binding(0) var<storage, read> left_values: array<{left}>;\n\
             @group(0) @binding(1) var<storage, read> right_values: array<{right}>;\n\
             @group(0) @binding(2) var<storage, read_write> output_values: array<{output}>;\n\
             @group(0) @binding(3) var<uniform> params: Params;\n"
        );
        body.push_str(&self.emit_wgsl_functions(relaxed)?);
        let id = self.function;
        let _ = writeln!(
            body,
            "@compute @workgroup_size(256)\n\
             fn map2_main(@builtin(global_invocation_id) invocation: vec3<u32>) {{\n\
             let idx: u32 = params.base + invocation.x;\n\
             if (idx < params.length) {{\n\
               output_values[idx] = kernel_{id}(left_values[idx * params.left_stride], right_values[idx * params.right_stride]);\n\
             }}\n\
             }}"
        );
        if body.contains("f16") {
            text.push_str("enable f16;\n");
        }
        text.push_str(&body);
        Ok(text)
    }

    /// WGSL compute shader for `Gpu.reduce` / `Gpu.reduce_relaxed` (`reduce_main`).
    pub fn wgsl_reduce(&self, relaxed: bool) -> Result<String, Diagnostic> {
        let root = &self.module.functions[self.function];
        if !relaxed && !matches!(root.signature.result, Type::Integer(32, _)) {
            return Err(unsupported(
                DiagnosticKind::GpuUnsupportedType,
                "strict WebGPU reduce kernels require i32 or i32u buffer lanes; use Gpu.reduce_relaxed for f32/f16",
                root.span,
            ));
        }
        let lane = wgsl_type(&root.signature.result, relaxed, root.span)?;
        if lane == "bool" {
            return Err(unsupported(
                DiagnosticKind::GpuUnsupportedType,
                RELAXED_BOOL_LANE,
                root.span,
            ));
        }
        let mut text = String::new();
        if relaxed {
            let _ = writeln!(text, "// tsuzuri-gpu float=relaxed reduce={lane}");
        }
        let mut body = String::new();
        let _ = write!(
            body,
            "struct Params {{ length: u32, base: u32, pad0: u32, pad1: u32 }}\n\
             @group(0) @binding(0) var<storage, read> input_values: array<{lane}>;\n\
             @group(0) @binding(1) var<storage, read_write> output_values: array<{lane}>;\n\
             @group(0) @binding(2) var<uniform> params: Params;\n\
             var<workgroup> scratch: array<{lane}, 256>;\n"
        );
        body.push_str(&self.emit_wgsl_functions(relaxed)?);
        let id = self.function;
        let _ = write!(
            body,
            "@compute @workgroup_size(256)\n\
             fn reduce_main(@builtin(local_invocation_id) lid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {{\n\
               let tid: u32 = lid.x;\n\
               let wg: u32 = params.base + wid.x;\n\
               let block_start: u32 = wg * 256u;\n\
               let rem: u32 = select(0u, params.length - block_start, block_start < params.length);\n\
               let valid: u32 = min(256u, rem);\n\
               if (tid < valid) {{ scratch[tid] = input_values[block_start + tid]; }}\n\
               workgroupBarrier();\n"
        );
        for stride in [128u32, 64, 32, 16, 8, 4, 2, 1] {
            let _ = writeln!(
                body,
                "  if (tid < {stride}u && tid + {stride}u < valid) {{ scratch[tid] = kernel_{id}(scratch[tid], scratch[tid + {stride}u]); }}\n  workgroupBarrier();"
            );
        }
        let _ = writeln!(
            body,
            "  if (tid == 0u && valid > 0u) {{ output_values[wg] = scratch[0]; }}\n}}"
        );
        if body.contains("f16") {
            text.push_str("enable f16;\n");
        }
        text.push_str(&body);
        Ok(text)
    }
}

/// WGSL 16x16 workgroup-shared-memory tiled shader for `Gpu.matmul` / `Gpu.matmul_relaxed`.
pub fn matmul_wgsl(ty: &Type, relaxed: bool, span: Span) -> Result<String, Diagnostic> {
    if !relaxed && !matches!(ty, Type::Integer(32, _)) {
        return Err(unsupported(
            DiagnosticKind::GpuUnsupportedType,
            "strict WebGPU matmul requires i32 or i32u lanes; use Gpu.matmul_relaxed for f32/f16",
            span,
        ));
    }
    let lane = wgsl_type(ty, relaxed, span)?;
    if lane == "bool" {
        return Err(unsupported(
            DiagnosticKind::GpuUnsupportedType,
            RELAXED_BOOL_LANE,
            span,
        ));
    }
    let zero = match lane {
        "i32" => "0i",
        "u32" => "0u",
        "f16" => "0.0h",
        _ => "0.0",
    };
    let step = if lane == "i32" {
        "bitcast<i32>(bitcast<u32>(acc) + bitcast<u32>(tile_a[ly * 16u + p]) * bitcast<u32>(tile_b[p * 16u + lx]))"
    } else {
        "acc + tile_a[ly * 16u + p] * tile_b[p * 16u + lx]"
    };
    let mut text = String::new();
    if relaxed {
        let _ = writeln!(text, "// tsuzuri-gpu float=relaxed matmul={lane}");
    }
    if lane == "f16" {
        text.push_str("enable f16;\n");
    }
    let _ = writeln!(
        text,
        "struct Params {{ m: u32, k: u32, n: u32, base_gx: u32, base_gy: u32, pad0: u32, pad1: u32, pad2: u32 }}\n\
         @group(0) @binding(0) var<storage, read> left_values: array<{lane}>;\n\
         @group(0) @binding(1) var<storage, read> right_values: array<{lane}>;\n\
         @group(0) @binding(2) var<storage, read_write> output_values: array<{lane}>;\n\
         @group(0) @binding(3) var<uniform> params: Params;\n\
         var<workgroup> tile_a: array<{lane}, 256>;\n\
         var<workgroup> tile_b: array<{lane}, 256>;\n\
         @compute @workgroup_size(16, 16, 1)\n\
         fn matmul_main(@builtin(local_invocation_id) lid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {{\n\
           let lx: u32 = lid.x;\n\
           let ly: u32 = lid.y;\n\
           let col: u32 = (params.base_gx + wid.x) * 16u + lx;\n\
           let row: u32 = (params.base_gy + wid.y) * 16u + ly;\n\
           var acc: {lane} = {zero};\n\
           var t: u32 = 0u;\n\
           loop {{\n\
             if (t >= params.k) {{ break; }}\n\
             let ak: u32 = t + lx;\n\
             if (row < params.m && ak < params.k) {{ tile_a[ly * 16u + lx] = left_values[row * params.k + ak]; }} else {{ tile_a[ly * 16u + lx] = {zero}; }}\n\
             let bk: u32 = t + ly;\n\
             if (bk < params.k && col < params.n) {{ tile_b[ly * 16u + lx] = right_values[bk * params.n + col]; }} else {{ tile_b[ly * 16u + lx] = {zero}; }}\n\
             workgroupBarrier();\n\
             let valid_k: u32 = min(16u, params.k - t);\n\
             for (var p: u32 = 0u; p < valid_k; p = p + 1u) {{\n\
               acc = {step};\n\
             }}\n\
             workgroupBarrier();\n\
             t = t + 16u;\n\
           }}\n\
           if (row < params.m && col < params.n) {{ output_values[row * params.n + col] = acc; }}\n\
         }}"
    );
    Ok(text)
}

const RELAXED_TYPES: &str = "relaxed WebGPU kernels support f16, f32, i32, and i32u values; WGSL has no f64 or 64-bit integers";
const RELAXED_BOOL_LANE: &str =
    "relaxed WebGPU buffer lanes must be f16, f32, i32, or i32u; bool lanes are unavailable";
const RELAXED_CASTS: &str =
    "relaxed WGSL cannot reproduce Tsuzuri float-to-integer or f64 casts; compute them on the CPU";

fn wgsl_type(ty: &Type, relaxed: bool, span: Span) -> Result<&'static str, Diagnostic> {
    match ty {
        Type::Integer(32, true) => Ok("i32"),
        Type::Integer(32, false) => Ok("u32"),
        Type::Bool => Ok("bool"),
        Type::Binary(32) if relaxed => Ok("f32"),
        Type::Binary(16) if relaxed => Ok("f16"),
        _ if relaxed => Err(unsupported(
            DiagnosticKind::GpuUnsupportedType,
            RELAXED_TYPES,
            span,
        )),
        _ => Err(unsupported(
            DiagnosticKind::GpuUnsupportedType,
            "WGSL cannot preserve this scalar type; use the explicit CPU reference path",
            span,
        )),
    }
}

/// The f32 bit pattern of a literal. The checker keeps an f32 literal as the LLVM hexadecimal
/// of the f64 that holds it, so the conversion is exact.
fn f32_bits(text: &str) -> u32 {
    let bits = u64::from_str_radix(text.trim_start_matches("0x"), 16)
        .expect("a float literal is an LLVM hexadecimal constant");
    (f64::from_bits(bits) as f32).to_bits()
}

/// The f32 bit pattern of the same value as an f16 literal, which the checker keeps as the decimal
/// number of its 16 bits. Every f16 value is an f32 value, so the conversion is exact.
fn f16_bits_as_f32(text: &str) -> u32 {
    let bits: u128 = text
        .parse()
        .expect("an f16 literal is the decimal number of its bits");
    let widened: Single = Half::from_bits(bits).convert(&mut false).value;
    widened.to_bits() as u32
}

fn half_or_single(ty: &Type) -> bool {
    matches!(ty, Type::Binary(16 | 32))
}

/// The deepest statement nesting that a WGSL implementation accepts (Tint: "statement nesting depth /
/// chaining length exceeds limit of 127"). A function body is depth 1, a statement is one deeper than the
/// block that holds it, and the blocks of an `if` are one deeper than the `if`, so every `if` (also each
/// `else if` arm, which this emitter nests in the `else` block) and every right operand of `&&` or `||`
/// costs two levels.
const MAX_STATEMENT_DEPTH: usize = 127;

fn too_deep(span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::GpuKernelLimit,
        format!(
            "GPU kernel exceeds {MAX_STATEMENT_DEPTH} levels of WGSL statement nesting; each nested if, else-if arm, and right operand of && or || takes two levels, so move the rest of a long chain into a function"
        ),
        span,
    )
}

struct Wgsl {
    text: String,
    next: usize,
    relaxed: bool,
    /// The depth of the block that the next statement goes into: 1 for the function body.
    depth: usize,
}

impl Wgsl {
    fn fresh(&mut self) -> String {
        let name = format!("value_{}", self.next);
        self.next += 1;
        name
    }

    /// Writes statements (one per line) into the current block, unless WGSL cannot nest them that deep.
    fn emit(&mut self, span: Span, lines: &str) -> Result<(), Diagnostic> {
        if self.depth + 1 > MAX_STATEMENT_DEPTH {
            return Err(too_deep(span));
        }
        self.text.push_str(lines);
        self.text.push('\n');
        Ok(())
    }

    /// Enters the blocks of an `if` whose statement was just written.
    fn enter(&mut self, span: Span) -> Result<(), Diagnostic> {
        self.depth += 2;
        if self.depth > MAX_STATEMENT_DEPTH {
            return Err(too_deep(span));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 2;
    }

    fn bind_local(&mut self, local: &Local, initializer: &TypedExpr) -> Result<(), Diagnostic> {
        let value = self.expression(initializer)?;
        if local.ty != Type::Unit {
            let kind = if local.mutable { "var" } else { "let" };
            let declaration = format!(
                "{kind} local_{}: {} = {value};",
                local.id,
                wgsl_type(&local.ty, self.relaxed, local.span)?
            );
            self.emit(local.span, &declaration)?;
        }
        Ok(())
    }

    fn expression(&mut self, expression: &TypedExpr) -> Result<String, Diagnostic> {
        let span = expression.span;
        let value = match &expression.kind {
            TypedExprKind::Int(value) => {
                let value = format!("{}u", *value as u32);
                if expression.ty == Type::Integer(32, true) {
                    format!("bitcast<i32>({value})")
                } else {
                    value
                }
            }
            TypedExprKind::Bool(value) => value.to_string(),
            TypedExprKind::Float(text) if self.relaxed && expression.ty == Type::Binary(32) => {
                format!("bitcast<f32>({}u)", f32_bits(text))
            }
            TypedExprKind::Float(text) if self.relaxed && expression.ty == Type::Binary(16) => {
                format!("f16(bitcast<f32>({}u))", f16_bits_as_f32(text))
            }
            TypedExprKind::Unit => return Ok(String::new()),
            TypedExprKind::Local(id) => format!("local_{id}"),
            TypedExprKind::Unary(operator, operand) => {
                let value = self.expression(operand)?;
                match operator {
                    UnaryOp::Negate if expression.ty == Type::Integer(32, true) => {
                        format!("bitcast<i32>(0u - bitcast<u32>({value}))")
                    }
                    UnaryOp::Negate if self.relaxed && half_or_single(&expression.ty) => {
                        format!("(-{value})")
                    }
                    UnaryOp::Negate => format!("(0u - {value})"),
                    UnaryOp::Not => format!("(!{value})"),
                    UnaryOp::BitNot => format!("(~{value})"),
                    UnaryOp::Plus => unreachable!("unary plus is checked to its operand"),
                }
            }
            TypedExprKind::Binary(operator, left, right) => {
                let left_value = self.expression(left)?;
                if matches!(operator, BinaryOp::And | BinaryOp::Or) {
                    let name = self.fresh();
                    let condition = if *operator == BinaryOp::And {
                        left_value.clone()
                    } else {
                        format!("!{left_value}")
                    };
                    self.emit(
                        span,
                        &format!("var {name}: bool = {left_value};\nif ({condition}) {{"),
                    )?;
                    self.enter(span)?;
                    let right_value = self.expression(right)?;
                    self.emit(span, &format!("{name} = {right_value};"))?;
                    self.text.push_str("}\n");
                    self.leave();
                    name
                } else {
                    let right_value = self.expression(right)?;
                    let signed = left.ty == Type::Integer(32, true);
                    let float = self.relaxed && half_or_single(&left.ty);
                    let bits = |value: &str, ty: &Type| {
                        if *ty == Type::Integer(32, true) {
                            format!("bitcast<u32>({value})")
                        } else {
                            value.to_owned()
                        }
                    };
                    let symbol = match operator {
                        BinaryOp::Add => "+",
                        BinaryOp::Subtract => "-",
                        BinaryOp::Multiply => "*",
                        BinaryOp::Divide if float => "/",
                        BinaryOp::Equal => "==",
                        BinaryOp::NotEqual => "!=",
                        BinaryOp::Less => "<",
                        BinaryOp::LessEqual => "<=",
                        BinaryOp::Greater => ">",
                        BinaryOp::GreaterEqual => ">=",
                        BinaryOp::BitAnd => "&",
                        BinaryOp::BitOr => "|",
                        BinaryOp::BitXor => "^",
                        BinaryOp::ShiftLeft => "<<",
                        BinaryOp::ShiftRight | BinaryOp::ShiftRightUnsigned => ">>",
                        BinaryOp::Power => {
                            return Err(unsupported(
                                DiagnosticKind::GpuUnsupportedOperator,
                                "WGSL kernels do not support '**'; multiply explicitly",
                                span,
                            ));
                        }
                        _ => {
                            return Err(unsupported(
                                DiagnosticKind::GpuUnsupportedOperator,
                                "WGSL kernel division/remainder may trap on the CPU and are not supported",
                                span,
                            ));
                        }
                    };
                    if matches!(
                        operator,
                        BinaryOp::ShiftLeft | BinaryOp::ShiftRight | BinaryOp::ShiftRightUnsigned
                    ) {
                        let amount = format!("({} & 31u)", bits(&right_value, &right.ty));
                        if *operator == BinaryOp::ShiftRight {
                            format!("({left_value} >> {amount})")
                        } else {
                            let shifted =
                                format!("({} {symbol} {amount})", bits(&left_value, &left.ty));
                            if signed {
                                format!("bitcast<i32>({shifted})")
                            } else {
                                shifted
                            }
                        }
                    } else if signed
                        && matches!(
                            operator,
                            BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply
                        )
                    {
                        format!(
                            "bitcast<i32>(bitcast<u32>({left_value}) {symbol} bitcast<u32>({right_value}))"
                        )
                    } else {
                        format!("({left_value} {symbol} {right_value})")
                    }
                }
            }
            TypedExprKind::Cast(operand) => {
                let value = self.expression(operand)?;
                match (&operand.ty, &expression.ty) {
                    (source, target) if source == target => value,
                    (Type::Integer(32, true), Type::Integer(32, false)) => {
                        format!("bitcast<u32>({value})")
                    }
                    (Type::Integer(32, false), Type::Integer(32, true)) => {
                        format!("bitcast<i32>({value})")
                    }
                    (Type::Integer(32, _) | Type::Binary(16), Type::Binary(32)) if self.relaxed => {
                        format!("f32({value})")
                    }
                    (Type::Integer(32, _) | Type::Binary(32), Type::Binary(16)) if self.relaxed => {
                        format!("f16({value})")
                    }
                    (Type::Binary(_), _) | (_, Type::Binary(_)) if self.relaxed => {
                        return Err(unsupported(
                            DiagnosticKind::GpuUnsupportedOperator,
                            RELAXED_CASTS,
                            span,
                        ));
                    }
                    _ => {
                        return Err(unsupported(
                            DiagnosticKind::GpuUnsupportedOperator,
                            "WGSL kernel casts require 32-bit integer operands",
                            span,
                        ));
                    }
                }
            }
            TypedExprKind::Block { bindings, result } => {
                for (local, initializer) in bindings {
                    self.bind_local(local, initializer)?;
                }
                self.expression(result)?
            }
            TypedExprKind::Match(m) => {
                let (local, value, arms) = (&m.local, &m.value, &m.arms);
                let Some((bindings, body)) = unconditional_match(arms) else {
                    return Err(unsupported(
                        DiagnosticKind::GpuUnsupportedConstruct,
                        if self.relaxed {
                            "expression is not supported by relaxed WGSL generation"
                        } else {
                            "expression is not supported by strict WGSL generation"
                        },
                        span,
                    ));
                };
                self.bind_local(local, value)?;
                for (binding, initializer) in bindings {
                    self.bind_local(binding, initializer)?;
                }
                self.expression(body)?
            }
            TypedExprKind::Assign(place, value) => {
                let TypedExprKind::Local(id) = &place.kind else {
                    return Err(unsupported(
                        DiagnosticKind::GpuUnsupportedConstruct,
                        "GPU assignment requires a scalar local",
                        span,
                    ));
                };
                let value = self.expression(value)?;
                self.emit(span, &format!("local_{id} = {value};"))?;
                return Ok(String::new());
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition = self.expression(condition)?;
                let name = self.fresh();
                if expression.ty != Type::Unit {
                    let declaration = format!(
                        "var {name}: {};",
                        wgsl_type(&expression.ty, self.relaxed, span)?
                    );
                    self.emit(span, &declaration)?;
                }
                self.emit(span, &format!("if ({condition}) {{"))?;
                self.enter(span)?;
                let value = self.expression(then_branch)?;
                if expression.ty != Type::Unit {
                    self.emit(span, &format!("{name} = {value};"))?;
                }
                self.text.push_str("} else {\n");
                let value = self.expression(else_branch)?;
                if expression.ty != Type::Unit {
                    self.emit(span, &format!("{name} = {value};"))?;
                }
                self.text.push_str("}\n");
                self.leave();
                name
            }
            TypedExprKind::Call(callee, arguments) => {
                let id = match &callee.kind {
                    TypedExprKind::Function(FunctionRef::User(id))
                    | TypedExprKind::Closure(id, _) => id,
                    _ => {
                        return Err(unsupported(
                            DiagnosticKind::GpuCallbackNotKnown,
                            "GPU calls require known functions",
                            span,
                        ));
                    }
                };
                let arguments = arguments
                    .iter()
                    .map(|argument| self.expression(argument))
                    .collect::<Result<Vec<_>, _>>()?;
                format!("kernel_{id}({})", arguments.join(", "))
            }
            _ => {
                return Err(unsupported(
                    DiagnosticKind::GpuUnsupportedConstruct,
                    if self.relaxed {
                        "expression is not supported by relaxed WGSL generation"
                    } else {
                        "expression is not supported by strict WGSL generation"
                    },
                    span,
                ));
            }
        };
        if expression.ty == Type::Unit {
            return Ok(String::new());
        }
        let name = self.fresh();
        let declaration = format!(
            "let {name}: {} = {value};",
            wgsl_type(&expression.ty, self.relaxed, span)?
        );
        self.emit(span, &declaration)?;
        Ok(name)
    }
}
