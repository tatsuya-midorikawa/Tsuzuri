//! The fast debug backend (PB05): the `-O0` LLVM IR text that `src/llvm*.rs` emits is translated to an
//! object file with Cranelift instead of being compiled by Clang. Every LLVM instruction is mapped to
//! Cranelift IR one by one, so ownership, drops, traps and evaluation order keep the single lowering of
//! `src/llvm*.rs`. A construct that the translator does not know is E2002, never a different meaning.
//!
//! The module is scanned once on the calling thread, which finds the symbols a build needs and
//! declares them in the object. The bodies are then read, lowered and compiled one function at a time
//! on worker threads, and handed back in the order of the IR, so that the object does not depend on
//! how many threads there were.

mod abi;
mod call;
mod coff;
mod data;
mod debug;
mod error;
mod func;
mod intrinsics;
mod lex;
mod lower;
mod mem;
mod module;
mod ops;
mod parse;
mod target;
mod types;
mod wasm;
use std::cell::RefCell;
use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use cranelift_codegen::Context;
use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::{self, UserFuncName};
use cranelift_codegen::isa::TargetIsa;
use cranelift_frontend::FunctionBuilderContext;
use cranelift_module::{
    DataDescription, DataId, FuncId, Linkage as ObjectLinkage, Module as _, ModuleReloc,
};
use cranelift_object::{ObjectBuilder, ObjectModule};

use tsuzuri_diagnostics::diagnostic::Diagnostic;
use tsuzuri_diagnostics::parallel::{Parallelism, ordered_for_each};
use tsuzuri_diagnostics::target::Platform;
use tsuzuri_diagnostics::timings::Phase;

use self::error::{Failure, Res, bail};
use self::func::NONE;
use self::lower::{SymClass, SymInfo};
use self::module::{Linkage, Module, SymKind};
use self::target::{Format, Target};
use self::types::Types;

/// What reading a module found; for tests of the reader.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReadStats {
    pub functions: usize,
    pub reachable_functions: usize,
    pub globals: usize,
    pub instructions: usize,
}

/// How to translate.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// The machine the object is for.
    pub platform: Platform,
    /// Worker threads, at least 1.
    pub threads: usize,
    /// Run Cranelift's verifier on every function.
    pub verify: bool,
}

impl Options {
    /// The machine the compiler runs on.
    pub fn host(threads: usize) -> Self {
        Self {
            platform: Platform::HOST,
            threads: threads.max(1),
            verify: cfg!(debug_assertions),
        }
    }
}

/// Reads every function of the module without lowering it. It is the translator's front end alone:
/// the tests use it to see that every IR the compiler and the runtime produce is understood.
pub fn read_module(ir: &str) -> Result<ReadStats, Diagnostic> {
    let normalized = module::strip_coff_comdats(ir);
    let ir = normalized.as_ref();
    let module = module::scan(ir).map_err(Failure::into_diagnostic)?;
    let reachable = module.reachable();
    let mut cx = func::Cx {
        module: &module,
        types: Types::overlay(&module.types, ir),
    };
    let mut stats = ReadStats::default();
    for (id, sym) in module.syms.iter().enumerate() {
        match &sym.kind {
            SymKind::Function {
                header,
                body_end: Some(_),
                ..
            } => {
                stats.functions += 1;
                stats.reachable_functions += usize::from(reachable[id]);
                let func = parse::parse_function(&mut cx, *header)
                    .map_err(|failure| failure.in_function(sym.name).into_diagnostic())?;
                stats.instructions += func.insts.len();
            }
            SymKind::Global { init: Some(_), .. } => stats.globals += 1,
            _ => {}
        }
    }
    Ok(stats)
}

/// Translates the textual LLVM IR of a `-O0` build into the bytes of a relocatable object.
pub fn compile(ir: &str, options: &Options) -> Result<Vec<u8>, Diagnostic> {
    translate(
        ir,
        options.platform,
        Parallelism::fixed(options.threads),
        options.verify,
    )
}

/// The size, alignment and field offsets of the type `ty` of the named types `definitions`, as the
/// translator lays them out. The tests compare them with what Clang computes.
#[doc(hidden)]
pub fn layout_of(definitions: &str, ty: &str) -> Result<(u64, u32, Vec<u64>), Diagnostic> {
    let layout = || -> Res<(u64, u32, Vec<u64>)> {
        let module = module::scan(definitions)?;
        let mut types = Types::overlay(&module.types, definitions);
        let text = format!("{ty}\n");
        let mut lexer = lex::Lexer::new(&text, 0);
        let parsed = types.parse_type(&mut lexer)?;
        let size = types.size_of(parsed)?;
        let align = types.align_of(parsed)?;
        let mut offsets = Vec::new();
        while let Some(offset) = types.field_offset(parsed, offsets.len()) {
            offsets.push(offset);
        }
        Ok((size, align, offsets))
    };
    layout().map_err(Failure::into_diagnostic)
}

pub fn translate(
    ir: &str,
    platform: Platform,
    parallelism: Parallelism,
    verify: bool,
) -> Result<Vec<u8>, Diagnostic> {
    run(ir, platform, parallelism, verify).map_err(Failure::into_diagnostic)
}

/// Translates the textual LLVM IR of a `wasm32` `-O0` build into the bytes of a relocatable
/// WebAssembly object (`wasm-ld` links it). `multivalue` says whether the compiler that builds the
/// runtime returns a 128-bit integer as two results (Clang 21 returns it through a pointer).
pub fn translate_wasm(
    ir: &str,
    parallelism: Parallelism,
    multivalue: bool,
) -> Result<Vec<u8>, Diagnostic> {
    wasm::translate(ir, parallelism, multivalue)
}

/// `translate_wasm` for the tests and the helper that stands in for `clang`.
pub fn compile_wasm(ir: &str, threads: usize, multivalue: bool) -> Result<Vec<u8>, Diagnostic> {
    translate_wasm(ir, Parallelism::fixed(threads.max(1)), multivalue)
}

/// See `wasm::multivalue_of_objects`.
pub fn wasm_multivalue<'a>(objects: impl IntoIterator<Item = &'a [u8]>) -> bool {
    wasm::multivalue_of_objects(objects)
}

/// The function bodies that a worker needs to see, shared by every worker.
struct Shared<'a> {
    module: &'a Module<'a>,
    infos: &'a [SymInfo],
    target: &'a Target,
    isa: Arc<dyn TargetIsa>,
    work: &'a [u32],
}

struct Compiled {
    bytes: Vec<u8>,
    alignment: u64,
    relocs: Vec<ModuleReloc>,
    /// With `-g`: where the code came from, for a function that has a `!dbg` subprogram.
    lines: Option<debug::FunctionLines>,
    /// Win64 `.xdata` `UNWIND_INFO` bytes when targeting COFF (`unwind_info = true`).
    win64_unwind: Option<Vec<u8>>,
}

struct State {
    context: Context,
    builder: FunctionBuilderContext,
    control: ControlPlane,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn object_linkage(linkage: Linkage, defined: bool) -> ObjectLinkage {
    if !defined {
        return ObjectLinkage::Import;
    }
    match linkage {
        Linkage::Local => ObjectLinkage::Local,
        Linkage::External => ObjectLinkage::Export,
        Linkage::Weak => ObjectLinkage::Preemptible,
    }
}

enum ObjectWriter {
    Object(Box<ObjectModule>),
    Coff(Box<coff::CoffBuilder>),
}

fn run(ir: &str, platform: Platform, parallelism: Parallelism, verify: bool) -> Res<Vec<u8>> {
    let normalized = module::strip_coff_comdats(ir);
    let ir = normalized.as_ref();
    let target = Target::new(platform)?;
    let isa = target.isa(verify)?;
    let scan = Phase::start("backend.scan");
    let module = module::scan_for(
        ir,
        8,
        target.format == Format::Coff && target.arch == target::Arch::X86_64,
    )?;
    let needed = module.reachable();
    let tail = module.tail_functions(&needed);
    let types = Types::overlay(&module.types, ir);
    let mut writer = if target.format == Format::Coff {
        ObjectWriter::Coff(Box::new(coff::CoffBuilder::new(
            b"tsuzuri",
            isa.symbol_alignment(),
            cranelift_module::default_libcall_names(),
        )))
    } else {
        let mut builder = ObjectBuilder::new(
            isa.clone(),
            "tsuzuri",
            cranelift_module::default_libcall_names(),
        )
        .map_err(|error| Failure::new(format!("the object writer: {error}")))?;
        if target.format != Format::MachO {
            // So that the linker's garbage collection can drop what nothing uses, as Clang's
            // `-ffunction-sections -fdata-sections` allow; Mach-O subsections already do.
            builder.per_function_section(true);
            builder.per_data_object_section(true);
        }
        ObjectWriter::Object(Box::new(ObjectModule::new(builder)))
    };

    // Declare every symbol that is needed, in the order of the IR.
    if target.format == Format::Coff
        && target.arch == target::Arch::Aarch64
        && module.syms.iter().enumerate().any(|(id, sym)| {
            needed[id]
                && (sym.name.starts_with("tsuzuri_domain_") || sym.name.starts_with("tsuzuri_try_"))
        })
    {
        return Err(Failure::new(
            "translate Domain.run or trap-return recovery on Windows ARM64 without .pdata/.xdata unwind tables; use --backend llvm",
        ));
    }
    let mut infos: Vec<SymInfo> = Vec::with_capacity(module.syms.len());
    let mut work: Vec<u32> = Vec::new();
    let mut globals: Vec<u32> = Vec::new();
    for (id, sym) in module.syms.iter().enumerate() {
        if !needed[id] {
            infos.push(SymInfo {
                class: SymClass::Unsupported("a symbol the build does not need"),
                id: 0,
                colocated: false,
            });
            continue;
        }
        let name = sym
            .object_name()
            .map_err(|failure| failure.in_function(sym.name))?;
        match &sym.kind {
            SymKind::Function {
                sig,
                header,
                body_end,
            } => {
                let defined = body_end.is_some();
                // What the translator adds calls the C ABI of the platform with 128-bit integers.
                // Non-weak `hidden` `tz.*` symbols in split codegen units are internal to the Tsuzuri
                // program and use Cranelift's internal calling convention across unit boundaries (PB09),
                // whereas `weak hidden` runtime helpers (`@__multi3`, etc.) keep the platform C ABI.
                let split_internal =
                    sym.hidden && sym.linkage != Linkage::Weak && name.starts_with("tz.");
                let synthetic_internal =
                    *header == module::SYNTHETIC && target.format != Format::Coff;
                let external = !synthetic_internal
                    && !split_internal
                    && (sym.linkage != Linkage::Local || !defined);
                if external && sig.indirect {
                    return Err(
                        Failure::new("a byval or sret parameter of an external function")
                            .in_function(sym.name),
                    );
                }
                let abi = tail[id]
                    .then(|| abi::plan_tail(&types, &target, sig.ret, sig.ret_ext, &sig.params))
                    .and_then(Result::ok);
                // A function without a plan for the tail convention keeps the plain one: the calls
                // of it, and its own, are ordinary calls.
                let win64_i128_helper = target.format == Format::Coff
                    && target.arch == target::Arch::X86_64
                    && matches!(
                        sym.name,
                        "__multi3"
                            | "__udivti3"
                            | "__umodti3"
                            | "__udivmodti4"
                            | "__divti3"
                            | "__modti3"
                            | "__ashlti3"
                            | "__lshrti3"
                            | "__ashrti3"
                    );
                let abi = match abi {
                    Some(abi) => abi,
                    None => abi::plan_with_win64_xmm128(
                        &types,
                        &target,
                        sig.ret,
                        sig.ret_ext,
                        &sig.params,
                        external,
                        win64_i128_helper,
                    )
                    .map_err(|failure| failure.in_function(sym.name))?,
                };
                let function_id = match &mut writer {
                    ObjectWriter::Object(object) => object
                        .declare_function(&name, object_linkage(sym.linkage, defined), &abi.sig)
                        .map_err(|error| {
                            Failure::new(format!("the symbol @{}: {error}", sym.name))
                        })?
                        .as_u32(),
                    ObjectWriter::Coff(coff) => {
                        coff.declare_function(&name, sym.linkage, sym.hidden, defined)?
                    }
                };
                infos.push(SymInfo {
                    class: SymClass::Function(Box::new(abi)),
                    id: function_id,
                    colocated: (defined && sym.linkage != Linkage::Weak) || sym.hidden,
                });
                if defined {
                    work.push(id as u32);
                }
            }
            SymKind::Global {
                constant,
                tls,
                init,
                ..
            } => {
                let defined = init.is_some();
                let data_id = match &mut writer {
                    ObjectWriter::Object(object) => object
                        .declare_data(&name, object_linkage(sym.linkage, defined), !constant, *tls)
                        .map_err(|error| {
                            Failure::new(format!("the symbol @{}: {error}", sym.name))
                        })?
                        .as_u32(),
                    ObjectWriter::Coff(coff) => {
                        coff.declare_data(&name, sym.linkage, sym.hidden, defined, !constant, *tls)?
                    }
                };
                infos.push(SymInfo {
                    class: SymClass::Data { tls: *tls },
                    id: data_id,
                    colocated: (defined && (sym.linkage != Linkage::Weak || sym.hidden))
                        || (target.format == Format::Coff && name == "__ImageBase"),
                });
                if defined {
                    globals.push(id as u32);
                }
            }
            SymKind::Unsupported(what) => {
                bail!("{what} (@{})", sym.name);
            }
        }
    }
    drop(scan);

    // Lower and compile the bodies on the workers; define each in the order of the IR.
    let compile_phase = Phase::start("backend.compile");
    let shared = Shared {
        module: &module,
        infos: &infos,
        target: &target,
        isa: isa.clone(),
        work: &work,
    };
    let workers = parallelism.workers(work.len(), 8);
    let mut failure: Option<Failure> = None;
    let mut lines: Vec<debug::FunctionLines> = Vec::new();
    ordered_for_each(
        work.len(),
        workers,
        8,
        None,
        |index| compile_function(&shared, index),
        |index, item| match item.get() {
            Ok(compiled) => {
                let sym_id = work[index];
                let func_id = infos[sym_id as usize].id;
                let defined = match &mut writer {
                    ObjectWriter::Object(object) => object
                        .define_function_bytes(
                            FuncId::from_u32(func_id),
                            compiled.alignment,
                            &compiled.bytes,
                            &compiled.relocs,
                        )
                        .map_err(|error| Failure::new(format!("the object writer: {error}"))),
                    ObjectWriter::Coff(coff) => coff.define_function(
                        func_id,
                        compiled.alignment,
                        compiled.bytes,
                        compiled.relocs,
                        compiled.win64_unwind,
                    ),
                };
                match defined {
                    Ok(()) => {
                        lines.extend(compiled.lines);
                        ControlFlow::Continue(())
                    }
                    Err(error) => {
                        failure = Some(error);
                        ControlFlow::Break(())
                    }
                }
            }
            Err(error) => {
                failure = Some(error);
                ControlFlow::Break(())
            }
        },
    );
    drop(compile_phase);
    if let Some(failure) = failure {
        return Err(failure);
    }

    let object_phase = Phase::start("backend.object");
    let mut cx = func::Cx {
        module: &module,
        types,
    };
    // GA15: Mach-O relocated constants carrying `section "__DATA_CONST,__const"` are emitted into
    // one shared `(__DATA_CONST,__const)` section on `product.object` instead of calling
    // `DataDescription::set_segment_section` per global (cranelift-object adds a new section per
    // call, which would overflow Mach-O's 8-bit `n_sect` past 255 globals).
    let mut macho_data_const_globals: Vec<(u32, u64, data::Init)> = Vec::new();
    for &id in &globals {
        let sym = &module.syms[id as usize];
        let SymKind::Global {
            ty,
            constant,
            macho_data_const,
            init: Some((start, _)),
            align,
            ..
        } = &sym.kind
        else {
            continue;
        };
        if *macho_data_const && target.format != Format::MachO {
            bail!("a section on @{}", sym.name);
        }
        let mut init = data::evaluate(&mut cx, *ty, *start)
            .map_err(|failure| failure.in_function(sym.name))?;
        // PM22: writable globals whose bytes are all zero with no relocations (`ptr null`, `i64 0`,
        // etc.) belong in zerofill/.bss rather than initialized __DATA,__data. Constants stay
        // `Init::Bytes` so they remain in read-only data (cranelift-object and coff.rs place
        // `Init::Zero` in writable BSS).
        if *constant {
            if let data::Init::Zero(size) = init {
                let len = usize::try_from(size)
                    .map_err(|_| Failure::new(format!("the global @{} is too large", sym.name)))?;
                init = data::Init::Bytes {
                    bytes: vec![0u8; len],
                    relocs: Vec::new(),
                };
            }
        } else if init.is_all_zero_bytes()
            && let data::Init::Bytes { bytes, .. } = &init
        {
            init = data::Init::Zero(bytes.len() as u64);
        }
        let natural = u64::from(
            cx.types
                .align_of(*ty)
                .map_err(|f| f.in_function(sym.name))?,
        );
        let align = u64::from(*align).max(natural).max(1);
        if *macho_data_const {
            macho_data_const_globals.push((id, align.max(isa.symbol_alignment()), init));
            continue;
        }
        match &mut writer {
            ObjectWriter::Coff(coff) => {
                coff.define_data(
                    infos[id as usize].id,
                    sym.name,
                    align,
                    init,
                    &infos,
                    &module,
                )?;
            }
            ObjectWriter::Object(object) => {
                let mut description = DataDescription::new();
                description.set_align(align);
                match init {
                    // Mach-O COMDATs need initialized sections rather than zerofill/BSS.
                    data::Init::Zero(size)
                        if sym.linkage == Linkage::Weak && target.format == Format::MachO =>
                    {
                        description.define(vec![0; size as usize].into_boxed_slice());
                    }
                    data::Init::Zero(size) => description.define_zeroinit(size as usize),
                    data::Init::Bytes { bytes, relocs } => {
                        description.define(bytes.into_boxed_slice());
                        for reloc in relocs {
                            let target_info = &infos[reloc.sym as usize];
                            match &target_info.class {
                                SymClass::Function(_) => {
                                    if reloc.addend != 0 {
                                        bail!(
                                            "an offset into the function @{} in @{}",
                                            module.syms[reloc.sym as usize].name,
                                            sym.name
                                        );
                                    }
                                    let function = object.declare_func_in_data(
                                        FuncId::from_u32(target_info.id),
                                        &mut description,
                                    );
                                    description.write_function_addr(reloc.offset, function);
                                }
                                SymClass::Data { .. } => {
                                    let global = object.declare_data_in_data(
                                        DataId::from_u32(target_info.id),
                                        &mut description,
                                    );
                                    description.write_data_addr(reloc.offset, global, reloc.addend);
                                }
                                SymClass::Unsupported(what) => {
                                    bail!("{what} in the initializer of @{}", sym.name)
                                }
                            }
                        }
                    }
                }
                object
                    .define_data(DataId::from_u32(infos[id as usize].id), &description)
                    .map_err(|error| Failure::new(format!("the global @{}: {error}", sym.name)))?;
            }
        }
    }

    let bytes = match writer {
        ObjectWriter::Coff(coff) => {
            if module.debug {
                bail!("DWARF debug information in a Windows object");
            }
            coff.finish()?
        }
        ObjectWriter::Object(object) => {
            let mut product = object.finish();
            if !macho_data_const_globals.is_empty() {
                let section = product.object.add_section(
                    b"__DATA_CONST".to_vec(),
                    b"__const".to_vec(),
                    cranelift_object::object::SectionKind::ReadOnlyDataWithRel,
                );
                for (id, align, init) in macho_data_const_globals {
                    let sym = &module.syms[id as usize];
                    let symbol = product.data_symbol(DataId::from_u32(infos[id as usize].id));
                    let (bytes, relocs) = match init {
                        data::Init::Zero(size) => {
                            let len = usize::try_from(size).map_err(|_| {
                                Failure::new(format!("the global @{} is too large", sym.name))
                            })?;
                            (vec![0u8; len], Vec::new())
                        }
                        data::Init::Bytes { bytes, relocs } => (bytes, relocs),
                    };
                    let offset = product
                        .object
                        .add_symbol_data(symbol, section, &bytes, align);
                    for reloc in relocs {
                        let target_info = &infos[reloc.sym as usize];
                        let target_symbol = match &target_info.class {
                            SymClass::Function(_) => {
                                if reloc.addend != 0 {
                                    bail!(
                                        "an offset into the function @{} in @{}",
                                        module.syms[reloc.sym as usize].name,
                                        sym.name
                                    );
                                }
                                product.function_symbol(FuncId::from_u32(target_info.id))
                            }
                            SymClass::Data { .. } => {
                                product.data_symbol(DataId::from_u32(target_info.id))
                            }
                            SymClass::Unsupported(what) => {
                                bail!("{what} in the initializer of @{}", sym.name)
                            }
                        };
                        product
                            .object
                            .add_relocation(
                                section,
                                cranelift_object::object::write::Relocation {
                                    offset: offset + u64::from(reloc.offset),
                                    symbol: target_symbol,
                                    addend: reloc.addend,
                                    flags: cranelift_object::object::RelocationFlags::Generic {
                                        kind: cranelift_object::object::RelocationKind::Absolute,
                                        encoding:
                                            cranelift_object::object::RelocationEncoding::Generic,
                                        size: 64,
                                    },
                                },
                            )
                            .map_err(|error| {
                                Failure::new(format!("the global @{}: {error}", sym.name))
                            })?;
                    }
                }
            }
            for (id, sym) in module.syms.iter().enumerate() {
                if !needed[id] || !sym.hidden || !sym.is_defined() {
                    continue;
                }
                let symbol = match &sym.kind {
                    SymKind::Function { .. } => {
                        product.function_symbol(FuncId::from_u32(infos[id].id))
                    }
                    SymKind::Global { .. } => product.data_symbol(DataId::from_u32(infos[id].id)),
                    SymKind::Unsupported(_) => continue,
                };
                product.object.symbol_mut(symbol).scope =
                    cranelift_object::object::write::SymbolScope::Linkage;
            }
            if target.format == Format::MachO {
                // Without a platform load command the linker warns that it assumes macOS.
                let mut version = cranelift_object::object::write::MachOBuildVersion::default();
                version.platform = cranelift_object::object::macho::PLATFORM_MACOS;
                let minimum = match target.arch {
                    target::Arch::Aarch64 => 11 << 16,
                    target::Arch::X86_64 => (10 << 16) | (13 << 8),
                };
                version.minos = minimum;
                version.sdk = minimum;
                product.object.set_macho_build_version(version);
            }
            if module.debug {
                let _debug_phase = Phase::start("backend.debug");
                debug::write(&mut product, module.text, &lines, target.format)?;
            }
            product
                .emit()
                .map_err(|error| Failure::new(format!("the object writer: {error}")))?
        }
    };
    drop(object_phase);
    Ok(bytes)
}

fn compile_function(shared: &Shared<'_>, index: usize) -> Res<Compiled> {
    let id = shared.work[index];
    let sym = &shared.module.syms[id as usize];
    // A few instruction-selection rules of Cranelift stop with `unimplemented!`; that is a refusal
    // of the translator like any other, not a crash of the compiler.
    let attempt = catch_unwind(AssertUnwindSafe(|| {
        STATE.with(|cell| {
            let mut slot = cell.borrow_mut();
            let state = slot.get_or_insert_with(|| State {
                context: Context::new(),
                builder: FunctionBuilderContext::new(),
                control: ControlPlane::default(),
            });
            let result = compile_in(shared, state, id);
            if result.is_err() {
                // A function that failed leaves the builder's context half used.
                *slot = None;
            }
            result
        })
    }));
    let result = attempt.unwrap_or_else(|payload| {
        STATE.with(|cell| *cell.borrow_mut() = None);
        let detail = payload
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        Err(Failure::new(format!(
            "an operation that Cranelift does not implement for this target ({detail})"
        )))
    });
    result.map_err(|failure| failure.in_function(sym.name))
}

fn compile_in(shared: &Shared<'_>, state: &mut State, id: u32) -> Res<Compiled> {
    let module = shared.module;
    let sym = &module.syms[id as usize];
    let SymKind::Function { header, .. } = &sym.kind else {
        bail!("a body that is not a function");
    };
    let info = &shared.infos[id as usize];
    let SymClass::Function(abi) = &info.class else {
        bail!("a function without a signature");
    };
    let mut cx = func::Cx {
        module,
        types: Types::overlay(&module.types, module.text),
    };
    let parsed = parse::parse_function(&mut cx, *header)?;
    state.context.clear();
    state.context.func =
        ir::Function::with_name_signature(UserFuncName::user(0, info.id), abi.sig.clone());
    lower::lower_function(
        &mut state.context.func,
        &mut state.builder,
        module,
        &mut cx.types,
        shared.infos,
        shared.target,
        shared.isa.frontend_config(),
        &parsed,
        abi,
    )?;
    state
        .context
        .compile(&*shared.isa, &mut state.control)
        .map_err(|error| Failure::new(format!("a Cranelift error: {:?}", error.inner)))?;
    let code = state
        .context
        .compiled_code()
        .ok_or_else(|| Failure::new("a function Cranelift did not compile"))?;
    let alignment = u64::from(code.buffer.alignment);
    let bytes = code.code_buffer().to_vec();
    let function = FuncId::from_u32(info.id);
    let relocs = code
        .buffer
        .relocs()
        .iter()
        .map(|reloc| ModuleReloc::from_mach_reloc(reloc, &state.context.func, function))
        .collect();
    let lines = (module.debug && parsed.subprogram != NONE).then(|| debug::FunctionLines {
        function,
        subprogram: parsed.subprogram,
        size: code.buffer.total_size(),
        runs: code
            .buffer
            .get_srclocs_sorted()
            .iter()
            .filter(|run| !run.loc.is_default())
            .map(|run| (run.start, run.loc.bits()))
            .collect(),
    });
    let win64_unwind = if shared.target.format == Format::Coff {
        match code
            .create_unwind_info(&*shared.isa)
            .map_err(|error| Failure::new(format!("unwind info: {error:?}")))?
        {
            Some(cranelift_codegen::isa::unwind::UnwindInfo::WindowsX64(unwind)) => {
                let mut buf = vec![0u8; unwind.emit_size()];
                unwind.emit(&mut buf);
                Some(buf)
            }
            _ => None,
        }
    } else {
        None
    };
    Ok(Compiled {
        bytes,
        alignment,
        relocs,
        lines,
        win64_unwind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cranelift_object::object::{
        Object as _, ObjectSection as _, ObjectSymbol as _, SectionKind,
    };
    use tsuzuri_diagnostics::target::Triple as TzTriple;

    #[test]
    fn writable_zero_globals_use_zerofill_and_constant_zeros_stay_read_only() {
        let ir = "\
@w_null = global ptr null, align 8
@w_zero_i64 = global i64 0, align 8
@w_zeroinit = global [16 x i8] zeroinitializer, align 8
@w_nonzero = global i64 7, align 8
@c_null = constant ptr null, align 8
@c_zero_i64 = constant i64 0, align 8
@c_zeroinit = constant [16 x i8] zeroinitializer, align 8

define i64 @use_all() {
entry:
  %a = load ptr, ptr @w_null, align 8
  %b = load i64, ptr @w_zero_i64, align 8
  %c = load i8, ptr @w_zeroinit, align 1
  %d = load i64, ptr @w_nonzero, align 8
  %e = load ptr, ptr @c_null, align 8
  %f = load i64, ptr @c_zero_i64, align 8
  %g = load i8, ptr @c_zeroinit, align 1
  %p1 = ptrtoint ptr %a to i64
  %p2 = ptrtoint ptr %e to i64
  %c64 = zext i8 %c to i64
  %g64 = zext i8 %g to i64
  %s1 = add i64 %p1, %b
  %s2 = add i64 %s1, %c64
  %s3 = add i64 %s2, %d
  %s4 = add i64 %s3, %p2
  %s5 = add i64 %s4, %f
  %s6 = add i64 %s5, %g64
  ret i64 %s6
}
";
        let triples = [
            TzTriple::Aarch64AppleDarwin,
            TzTriple::X86_64LinuxGnu,
            TzTriple::X86_64WindowsMsvc,
            TzTriple::Aarch64WindowsMsvc,
        ];
        for triple in triples {
            let bytes = compile(
                ir,
                &Options {
                    platform: Platform::new(Some(triple)),
                    threads: 1,
                    verify: true,
                },
            )
            .unwrap_or_else(|err| panic!("{triple:?}: {}", err.message));
            let parsed = cranelift_object::object::File::parse(bytes.as_slice()).unwrap();
            let kind_of = |name: &str| -> SectionKind {
                let sym = parsed
                    .symbols()
                    .find(|s| s.name().ok().map(|n| n.strip_prefix('_').unwrap_or(n)) == Some(name))
                    .unwrap_or_else(|| panic!("{triple:?}: missing symbol {name}"));
                let sec = parsed
                    .section_by_index(sym.section_index().unwrap())
                    .unwrap();
                sec.kind()
            };
            for writable_zero in ["w_null", "w_zero_i64", "w_zeroinit"] {
                assert_eq!(
                    kind_of(writable_zero),
                    SectionKind::UninitializedData,
                    "{triple:?}: {writable_zero} should be in BSS/zerofill"
                );
            }
            assert_eq!(
                kind_of("w_nonzero"),
                SectionKind::Data,
                "{triple:?}: w_nonzero should stay in writable Data"
            );
            for const_zero in ["c_null", "c_zero_i64", "c_zeroinit"] {
                assert_eq!(
                    kind_of(const_zero),
                    SectionKind::ReadOnlyData,
                    "{triple:?}: {const_zero} should stay in ReadOnlyData"
                );
            }
        }
    }

    #[test]
    fn macho_data_const_merges_over_255_relocated_constants_into_one_section() {
        let mut ir = String::from(
            "%tz.closure.desc = type { ptr, ptr, ptr }\n\
             define internal i64 @tz.apply.f(i64 %x) {\n\
             entry:\n\
               ret i64 %x\n\
             }\n",
        );
        for i in 0..300 {
            ir.push_str(&format!(
                "@tz.desc.f.{i} = internal unnamed_addr constant %tz.closure.desc {{ ptr @tz.apply.f, ptr null, ptr null }}, section \"__DATA_CONST,__const\"\n"
            ));
        }
        ir.push_str("define i64 @use_all() {\nentry:\n");
        let mut prev = String::from("0");
        for i in 0..300 {
            ir.push_str(&format!(
                "  %p{i} = load ptr, ptr @tz.desc.f.{i}, align 8\n\
                 %i{i} = ptrtoint ptr %p{i} to i64\n\
                 %s{i} = add i64 {prev}, %i{i}\n"
            ));
            prev = format!("%s{i}");
        }
        ir.push_str(&format!("  ret i64 {prev}\n}}\n"));

        let bytes = compile(
            &ir,
            &Options {
                platform: Platform::new(Some(TzTriple::Aarch64AppleDarwin)),
                threads: 1,
                verify: true,
            },
        )
        .expect("Mach-O compiles 300 __DATA_CONST,__const descriptors");
        let parsed = cranelift_object::object::File::parse(bytes.as_slice()).unwrap();
        let data_const_sections: Vec<_> = parsed
            .sections()
            .filter(|s| s.segment_name() == Ok(Some("__DATA_CONST")) && s.name() == Ok("__const"))
            .collect();
        assert_eq!(
            data_const_sections.len(),
            1,
            "all 300 descriptors must merge into one __DATA_CONST,__const section"
        );
        assert!(
            parsed
                .sections()
                .all(|s| !(s.segment_name() == Ok(Some("__DATA")) && s.name() == Ok("__const"))),
            "no writable __DATA,__const section may exist"
        );
        assert!(parsed.sections().count() < 255);
        for i in [0, 150, 299] {
            let name = format!("tz.desc.f.{i}");
            let sym = parsed
                .symbols()
                .find(|s| {
                    s.name().ok().map(|n| n.strip_prefix('_').unwrap_or(n)) == Some(name.as_str())
                })
                .unwrap_or_else(|| panic!("missing {name}"));
            let sec = parsed
                .section_by_index(sym.section_index().unwrap())
                .unwrap();
            assert_eq!(sec.segment_name(), Ok(Some("__DATA_CONST")));
            assert_eq!(sec.name(), Ok("__const"));
        }

        // Non-Mach-O targets and WASM must refuse the Mach-O section.
        let one = "\
@d = internal constant ptr @f, section \"__DATA_CONST,__const\"
define ptr @f() {
entry:
  %p = load ptr, ptr @d, align 8
  ret ptr %p
}
";
        for triple in [TzTriple::X86_64LinuxGnu, TzTriple::X86_64WindowsMsvc] {
            let err = compile(
                one,
                &Options {
                    platform: Platform::new(Some(triple)),
                    threads: 1,
                    verify: true,
                },
            )
            .unwrap_err();
            assert_eq!(err.code, "E2002");
            assert!(err.message.contains("a section on @d"), "{}", err.message);
        }
        let wasm_err = compile_wasm(one, 1, false).unwrap_err();
        assert_eq!(wasm_err.code, "E2002");
        assert!(
            wasm_err.message.contains("a section on @d"),
            "{}",
            wasm_err.message
        );
    }
}
