//! Direct x86-64 and AArch64 PE/COFF and COFF BigObj writer for the fast backend (W47, PB42).
//!
//! `object 0.36`'s COFF writer only emits standard 16-bit COFF and truncates section counts and
//! symbol section numbers above `IMAGE_SYM_SECTION_MAX` (`0xFEFF` = 65,279), while also omitting
//! auxiliary records for `IMAGE_SYM_CLASS_WEAK_EXTERNAL`. Writing COFF directly in one pass
//! emits standard COFF (`ImageFileHeader` + 18-byte `ImageSymbol`) up to 65,279 sections,
//! switches to COFF BigObj (`AnonObjectHeaderBigobj` + 20-byte `ImageSymbolEx` with 32-bit
//! section numbers and `high_number` associative COMDATs) above that limit, and emits
//! `IMAGE_SYM_CLASS_WEAK_EXTERNAL` + `ImageAuxSymbolWeak` (`IMAGE_WEAK_EXTERN_SEARCH_ALIAS`)
//! natively without a postprocessing rewrite.

use std::collections::HashMap;

use cranelift_codegen::binemit::Reloc;
use cranelift_codegen::ir;
use cranelift_module::{ModuleReloc, ModuleRelocTarget};
use cranelift_object::object::pe;

use super::data;
use super::error::{Failure, Res, bail};
use super::lower::{SymClass, SymInfo};
use super::module::{Linkage, Module};
use super::target::{Arch, current_coff_arch};

const STANDARD_HEADER_SIZE: usize = 20;
const BIGOBJ_HEADER_SIZE: usize = 56;
const SECTION_HEADER_SIZE: usize = 40;
const RELOC_SIZE: usize = 10;
const STANDARD_SYMBOL_SIZE: usize = 18;
const BIGOBJ_SYMBOL_SIZE: usize = 20;
const STANDARD_SECTION_LIMIT: usize = pe::IMAGE_SYM_SECTION_MAX as usize;
const BIGOBJ_SECTION_LIMIT: usize = pe::IMAGE_SYM_SECTION_MAX_EX as usize;
const BIGOBJ_VERSION: u16 = 2;

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xedb8_8320;
            } else {
                crc >>= 1;
            }
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

/// JamCRC (CRC-32 IEEE with initial 0xFFFF_FFFF and no final complement), matching MSVC/LLVM
/// COFF section aux checksums.
fn jam_crc(data: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &byte in data {
        crc = (crc >> 8) ^ CRC32_TABLE[((crc ^ u32::from(byte)) & 0xff) as usize];
    }
    crc
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SectionKind {
    Text,
    Data,
    ReadOnlyData,
    UninitializedData,
}

impl SectionKind {
    fn is_bss(self) -> bool {
        matches!(self, Self::UninitializedData)
    }

    fn base_characteristics(self) -> u32 {
        match self {
            Self::Text => {
                pe::IMAGE_SCN_CNT_CODE | pe::IMAGE_SCN_MEM_EXECUTE | pe::IMAGE_SCN_MEM_READ
            }
            Self::Data => {
                pe::IMAGE_SCN_CNT_INITIALIZED_DATA
                    | pe::IMAGE_SCN_MEM_READ
                    | pe::IMAGE_SCN_MEM_WRITE
            }
            Self::ReadOnlyData => pe::IMAGE_SCN_CNT_INITIALIZED_DATA | pe::IMAGE_SCN_MEM_READ,
            Self::UninitializedData => {
                pe::IMAGE_SCN_CNT_UNINITIALIZED_DATA
                    | pe::IMAGE_SCN_MEM_READ
                    | pe::IMAGE_SCN_MEM_WRITE
            }
        }
    }
}

struct CoffReloc {
    offset: u32,
    sym_idx: usize,
    typ: u16,
}

struct Section {
    name: Vec<u8>,
    kind: SectionKind,
    size: u64,
    align: u64,
    data: Vec<u8>,
    relocs: Vec<CoffReloc>,
    comdat_selection: u8,
    /// 1-based section index when `comdat_selection == IMAGE_COMDAT_SELECT_ASSOCIATIVE`, else 0.
    associative_section: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SymbolSection {
    Debug,
    Undefined,
    Section(usize),
}

enum SymbolAux {
    None,
    File,
    Section(usize),
    WeakExternal { leader_sym: usize },
}

struct Symbol {
    name: Vec<u8>,
    value: u32,
    section: SymbolSection,
    is_function: bool,
    storage_class: u8,
    aux: SymbolAux,
}

struct FuncEntry {
    pub_sym: usize,
    section: Option<usize>,
    leader_sym: Option<usize>,
    linkage: Linkage,
    hidden: bool,
}

struct DataEntry {
    pub_sym: usize,
    linkage: Linkage,
    hidden: bool,
    writable: bool,
    tls: bool,
}

struct PendingDataReloc {
    offset: u32,
    target_sym: usize,
    addend: i64,
}

pub(crate) struct CoffBuilder {
    arch: Arch,
    symbol_alignment: u64,
    sections: Vec<Section>,
    symbols: Vec<Symbol>,
    symbol_map: HashMap<Vec<u8>, usize>,
    func_syms: Vec<FuncEntry>,
    data_syms: Vec<DataEntry>,
    pending_func_relocs: Vec<(usize, Vec<ModuleReloc>)>,
    pending_data_relocs: Vec<(usize, Vec<PendingDataReloc>)>,
    unwinds: Vec<(u32, u32, Vec<u8>)>,
    libcalls: HashMap<ir::LibCall, usize>,
    known_symbols: HashMap<ir::KnownSymbol, usize>,
    known_labels: HashMap<(u32, u32), usize>,
    stub_symbols: HashMap<usize, usize>,
    tls_helpers: HashMap<usize, usize>,
    brk1_sym: Option<usize>,
    libcall_names: Box<dyn Fn(ir::LibCall) -> String + Send + Sync>,
}

impl CoffBuilder {
    pub(crate) fn new(
        file_name: &[u8],
        symbol_alignment: u64,
        libcall_names: Box<dyn Fn(ir::LibCall) -> String + Send + Sync>,
    ) -> Self {
        Self::new_for_arch(
            current_coff_arch(),
            file_name,
            symbol_alignment,
            libcall_names,
        )
    }

    pub(crate) fn new_for_arch(
        arch: Arch,
        file_name: &[u8],
        symbol_alignment: u64,
        libcall_names: Box<dyn Fn(ir::LibCall) -> String + Send + Sync>,
    ) -> Self {
        let mut builder = Self {
            arch,
            symbol_alignment: symbol_alignment.max(1),
            sections: Vec::new(),
            symbols: Vec::new(),
            symbol_map: HashMap::new(),
            func_syms: Vec::new(),
            data_syms: Vec::new(),
            pending_func_relocs: Vec::new(),
            pending_data_relocs: Vec::new(),
            unwinds: Vec::new(),
            libcalls: HashMap::new(),
            known_symbols: HashMap::new(),
            known_labels: HashMap::new(),
            stub_symbols: HashMap::new(),
            tls_helpers: HashMap::new(),
            brk1_sym: None,
            libcall_names,
        };
        builder.symbols.push(Symbol {
            name: file_name.to_vec(),
            value: 0,
            section: SymbolSection::Debug,
            is_function: false,
            storage_class: pe::IMAGE_SYM_CLASS_FILE,
            aux: SymbolAux::File,
        });
        builder
    }

    fn machine(&self) -> u16 {
        match self.arch {
            Arch::X86_64 => pe::IMAGE_FILE_MACHINE_AMD64,
            Arch::Aarch64 => pe::IMAGE_FILE_MACHINE_ARM64,
        }
    }

    fn addr64_reloc(&self) -> u16 {
        match self.arch {
            Arch::X86_64 => pe::IMAGE_REL_AMD64_ADDR64,
            Arch::Aarch64 => pe::IMAGE_REL_ARM64_ADDR64,
        }
    }

    fn addr32nb_reloc(&self) -> u16 {
        match self.arch {
            Arch::X86_64 => pe::IMAGE_REL_AMD64_ADDR32NB,
            Arch::Aarch64 => pe::IMAGE_REL_ARM64_ADDR32NB,
        }
    }

    fn validate_symbol_name(name: &str) -> Res<()> {
        if name.is_empty() {
            bail!("an empty symbol name");
        }
        if name.contains('\0') {
            bail!("a symbol with a NUL byte (@{name})");
        }
        Ok(())
    }

    pub(crate) fn declare_function(
        &mut self,
        name: &str,
        linkage: Linkage,
        hidden: bool,
        defined: bool,
    ) -> Res<u32> {
        Self::validate_symbol_name(name)?;
        let storage_class = if !defined || linkage != Linkage::Local || hidden {
            pe::IMAGE_SYM_CLASS_EXTERNAL
        } else {
            pe::IMAGE_SYM_CLASS_STATIC
        };
        let name_bytes = name.as_bytes().to_vec();
        let sym_idx = self.symbols.len();
        self.symbols.push(Symbol {
            name: name_bytes.clone(),
            value: 0,
            section: SymbolSection::Undefined,
            is_function: true,
            storage_class,
            aux: SymbolAux::None,
        });
        self.symbol_map.insert(name_bytes, sym_idx);
        let id = self.func_syms.len() as u32;
        self.func_syms.push(FuncEntry {
            pub_sym: sym_idx,
            section: None,
            leader_sym: None,
            linkage,
            hidden,
        });
        Ok(id)
    }

    pub(crate) fn declare_data(
        &mut self,
        name: &str,
        linkage: Linkage,
        hidden: bool,
        defined: bool,
        writable: bool,
        tls: bool,
    ) -> Res<u32> {
        Self::validate_symbol_name(name)?;
        let storage_class = if !defined || linkage != Linkage::Local || hidden {
            pe::IMAGE_SYM_CLASS_EXTERNAL
        } else {
            pe::IMAGE_SYM_CLASS_STATIC
        };
        let name_bytes = name.as_bytes().to_vec();
        let sym_idx = self.symbols.len();
        self.symbols.push(Symbol {
            name: name_bytes.clone(),
            value: 0,
            section: SymbolSection::Undefined,
            is_function: false,
            storage_class,
            aux: SymbolAux::None,
        });
        self.symbol_map.insert(name_bytes, sym_idx);
        let id = self.data_syms.len() as u32;
        self.data_syms.push(DataEntry {
            pub_sym: sym_idx,
            linkage,
            hidden,
            writable,
            tls,
        });
        Ok(id)
    }

    fn add_section_symbol(&mut self, sec_idx: usize) -> usize {
        let name = self.sections[sec_idx].name.clone();
        let sym_idx = self.symbols.len();
        self.symbols.push(Symbol {
            name,
            value: 0,
            section: SymbolSection::Section(sec_idx),
            is_function: false,
            storage_class: pe::IMAGE_SYM_CLASS_STATIC,
            aux: SymbolAux::Section(sec_idx),
        });
        sym_idx
    }

    fn install_weak_comdat(&mut self, pub_sym: usize, sec_idx: usize, is_function: bool) -> usize {
        self.sections[sec_idx].comdat_selection = pe::IMAGE_COMDAT_SELECT_ANY;
        // PE/COFF requires the COMDAT leader symbol immediately after the section symbol (+ aux).
        let _sec_sym = self.add_section_symbol(sec_idx);
        let orig_name = self.symbols[pub_sym].name.clone();
        let mut fallback_name = Vec::with_capacity(b"tz.weak.".len() + orig_name.len());
        fallback_name.extend_from_slice(b"tz.weak.");
        fallback_name.extend_from_slice(&orig_name);
        let leader_sym = self.symbols.len();
        self.symbols.push(Symbol {
            name: fallback_name,
            value: 0,
            section: SymbolSection::Section(sec_idx),
            is_function,
            storage_class: pe::IMAGE_SYM_CLASS_EXTERNAL,
            aux: SymbolAux::None,
        });
        let public = &mut self.symbols[pub_sym];
        public.value = 0;
        public.section = SymbolSection::Undefined;
        public.is_function = false;
        public.storage_class = pe::IMAGE_SYM_CLASS_WEAK_EXTERNAL;
        public.aux = SymbolAux::WeakExternal { leader_sym };
        leader_sym
    }

    pub(crate) fn define_function(
        &mut self,
        func_id: u32,
        alignment: u64,
        bytes: Vec<u8>,
        relocs: Vec<ModuleReloc>,
        win64_unwind: Option<Vec<u8>>,
    ) -> Res<()> {
        let code_len =
            u32::try_from(bytes.len()).map_err(|_| Failure::new("a function larger than 4 GiB"))?;
        let sec_idx = self.sections.len();
        self.sections.push(Section {
            name: b".text$subsection".to_vec(),
            kind: SectionKind::Text,
            size: bytes.len() as u64,
            align: alignment.max(self.symbol_alignment),
            data: bytes,
            relocs: Vec::new(),
            comdat_selection: 0,
            associative_section: 0,
        });

        let entry = &self.func_syms[func_id as usize];
        let pub_sym = entry.pub_sym;
        let linkage = entry.linkage;
        let hidden = entry.hidden;
        let leader = if linkage == Linkage::Weak {
            Some(self.install_weak_comdat(pub_sym, sec_idx, true))
        } else {
            let sym = &mut self.symbols[pub_sym];
            sym.value = 0;
            sym.section = SymbolSection::Section(sec_idx);
            sym.is_function = true;
            sym.storage_class = if linkage == Linkage::Local && !hidden {
                pe::IMAGE_SYM_CLASS_STATIC
            } else {
                pe::IMAGE_SYM_CLASS_EXTERNAL
            };
            None
        };

        let entry = &mut self.func_syms[func_id as usize];
        entry.section = Some(sec_idx);
        entry.leader_sym = leader;

        if !relocs.is_empty() {
            self.pending_func_relocs.push((sec_idx, relocs));
        }
        if let Some(xdata) = win64_unwind {
            self.unwinds.push((func_id, code_len, xdata));
        }
        Ok(())
    }

    pub(crate) fn define_data(
        &mut self,
        data_id: u32,
        sym_name: &str,
        align: u64,
        init: data::Init,
        infos: &[SymInfo],
        module: &Module<'_>,
    ) -> Res<()> {
        let entry = &self.data_syms[data_id as usize];
        let pub_sym = entry.pub_sym;
        let linkage = entry.linkage;
        let hidden = entry.hidden;
        let writable = entry.writable;
        let tls = entry.tls;
        let align = align.max(self.symbol_alignment);

        let (sec_name, kind, size, bytes, relocs) = match init {
            data::Init::Zero(size) if linkage == Linkage::Weak || tls => {
                let len = usize::try_from(size)
                    .map_err(|_| Failure::new(format!("the global @{sym_name} is too large")))?;
                let (name, kind) = if tls {
                    (b".tls$$subsection".to_vec(), SectionKind::Data)
                } else if writable {
                    (b".data$subsection".to_vec(), SectionKind::Data)
                } else {
                    (b".rdata$subsection".to_vec(), SectionKind::ReadOnlyData)
                };
                (name, kind, size, vec![0u8; len], Vec::new())
            }
            data::Init::Zero(size) => (
                b".bss$subsection".to_vec(),
                SectionKind::UninitializedData,
                size.max(1),
                Vec::new(),
                Vec::new(),
            ),
            data::Init::Bytes { bytes, relocs } => {
                let (name, kind) = if tls {
                    (b".tls$$subsection".to_vec(), SectionKind::Data)
                } else if writable {
                    (b".data$subsection".to_vec(), SectionKind::Data)
                } else {
                    (b".rdata$subsection".to_vec(), SectionKind::ReadOnlyData)
                };
                let size = bytes.len() as u64;
                (name, kind, size, bytes, relocs)
            }
        };

        let mut pending_relocs = Vec::with_capacity(relocs.len());
        for reloc in relocs {
            let target_info = &infos[reloc.sym as usize];
            match &target_info.class {
                SymClass::Function(_) => {
                    if reloc.addend != 0 {
                        bail!(
                            "an offset into the function @{} in @{}",
                            module.syms[reloc.sym as usize].name,
                            sym_name
                        );
                    }
                    let target_sym = self.func_syms[target_info.id as usize].pub_sym;
                    pending_relocs.push(PendingDataReloc {
                        offset: reloc.offset,
                        target_sym,
                        addend: 0,
                    });
                }
                SymClass::Data { .. } => {
                    let target_sym = self.data_syms[target_info.id as usize].pub_sym;
                    pending_relocs.push(PendingDataReloc {
                        offset: reloc.offset,
                        target_sym,
                        addend: reloc.addend,
                    });
                }
                SymClass::Unsupported(what) => {
                    bail!("{what} in the initializer of @{sym_name}");
                }
            }
        }

        let sec_idx = self.sections.len();
        self.sections.push(Section {
            name: sec_name,
            kind,
            size,
            align,
            data: bytes,
            relocs: Vec::new(),
            comdat_selection: 0,
            associative_section: 0,
        });

        if linkage == Linkage::Weak {
            self.install_weak_comdat(pub_sym, sec_idx, false);
        } else {
            let sym = &mut self.symbols[pub_sym];
            sym.value = 0;
            sym.section = SymbolSection::Section(sec_idx);
            sym.is_function = false;
            sym.storage_class = if linkage == Linkage::Local && !hidden {
                pe::IMAGE_SYM_CLASS_STATIC
            } else {
                pe::IMAGE_SYM_CLASS_EXTERNAL
            };
        }

        if !pending_relocs.is_empty() {
            self.pending_data_relocs.push((sec_idx, pending_relocs));
        }
        Ok(())
    }

    fn resolve_target(&mut self, target: &ModuleRelocTarget) -> Res<usize> {
        match *target {
            ModuleRelocTarget::User { namespace, index } => {
                if namespace == 0 {
                    Ok(self.func_syms[index as usize].pub_sym)
                } else if namespace == 1 {
                    Ok(self.data_syms[index as usize].pub_sym)
                } else if namespace == 2 {
                    let target_sym = self.data_syms[index as usize].pub_sym;
                    self.get_or_create_arm64_tls_helper(target_sym)
                } else if namespace == 3 {
                    Ok(self.get_or_create_arm64_brk1())
                } else {
                    bail!("unsupported relocation namespace {namespace}");
                }
            }
            ModuleRelocTarget::LibCall(libcall) => {
                let name = (self.libcall_names)(libcall);
                if let Some(&sym) = self.symbol_map.get(name.as_bytes()) {
                    return Ok(sym);
                }
                if let Some(&sym) = self.libcalls.get(&libcall) {
                    return Ok(sym);
                }
                let name_bytes = name.into_bytes();
                let sym = self.symbols.len();
                self.symbols.push(Symbol {
                    name: name_bytes.clone(),
                    value: 0,
                    section: SymbolSection::Undefined,
                    is_function: true,
                    storage_class: pe::IMAGE_SYM_CLASS_EXTERNAL,
                    aux: SymbolAux::None,
                });
                self.symbol_map.insert(name_bytes, sym);
                self.libcalls.insert(libcall, sym);
                Ok(sym)
            }
            ModuleRelocTarget::KnownSymbol(known) => {
                if let Some(&sym) = self.known_symbols.get(&known) {
                    return Ok(sym);
                }
                let name = match known {
                    ir::KnownSymbol::CoffTlsIndex => b"_tls_index".to_vec(),
                    ir::KnownSymbol::ElfGlobalOffsetTable => b"_GLOBAL_OFFSET_TABLE_".to_vec(),
                };
                if let Some(&sym) = self.symbol_map.get(&name) {
                    self.known_symbols.insert(known, sym);
                    return Ok(sym);
                }
                let sym = self.symbols.len();
                self.symbols.push(Symbol {
                    name: name.clone(),
                    value: 0,
                    section: SymbolSection::Undefined,
                    is_function: false,
                    storage_class: pe::IMAGE_SYM_CLASS_EXTERNAL,
                    aux: SymbolAux::None,
                });
                self.symbol_map.insert(name, sym);
                self.known_symbols.insert(known, sym);
                Ok(sym)
            }
            ModuleRelocTarget::FunctionOffset(func_id, offset) => {
                let key = (func_id.as_u32(), offset);
                if let Some(&sym) = self.known_labels.get(&key) {
                    return Ok(sym);
                }
                let sec_idx = self.func_syms[func_id.as_u32() as usize]
                    .section
                    .ok_or_else(|| Failure::new("relocation against undefined function offset"))?;
                let sym = self.symbols.len();
                self.symbols.push(Symbol {
                    name: format!(".L{}_{}", func_id.as_u32(), offset).into_bytes(),
                    value: offset,
                    section: SymbolSection::Section(sec_idx),
                    is_function: false,
                    storage_class: pe::IMAGE_SYM_CLASS_LABEL,
                    aux: SymbolAux::None,
                });
                self.known_labels.insert(key, sym);
                Ok(sym)
            }
        }
    }

    fn get_or_create_refptr_stub(&mut self, target_sym: usize) -> usize {
        if let Some(&stub) = self.stub_symbols.get(&target_sym) {
            return stub;
        }
        let reloc_typ = self.addr64_reloc();
        let sec_idx = self.sections.len();
        self.sections.push(Section {
            name: b".rdata$.refptr".to_vec(),
            kind: SectionKind::ReadOnlyData,
            size: 8,
            align: 8,
            data: vec![0u8; 8],
            relocs: vec![CoffReloc {
                offset: 0,
                sym_idx: target_sym,
                typ: reloc_typ,
            }],
            comdat_selection: 0,
            associative_section: 0,
        });
        let target_name = &self.symbols[target_sym].name;
        let mut stub_name = Vec::with_capacity(b".refptr.".len() + target_name.len());
        stub_name.extend_from_slice(b".refptr.");
        stub_name.extend_from_slice(target_name);
        let stub_sym = self.symbols.len();
        self.symbols.push(Symbol {
            name: stub_name,
            value: 0,
            section: SymbolSection::Section(sec_idx),
            is_function: false,
            storage_class: pe::IMAGE_SYM_CLASS_STATIC,
            aux: SymbolAux::None,
        });
        self.stub_symbols.insert(target_sym, stub_sym);
        stub_sym
    }

    /// Emits a leaf helper computing `&tls_var` on Windows ARM64 via `TEB` (`x18 + 0x58`),
    /// `_tls_index`, and 24-bit `SECREL_HIGH12A` + `SECREL_LOW12A` section-relative offsets.
    fn get_or_create_arm64_tls_helper(&mut self, target_sym: usize) -> Res<usize> {
        if let Some(&sym) = self.tls_helpers.get(&target_sym) {
            return Ok(sym);
        }
        let tls_index_sym = self.resolve_target(&ModuleRelocTarget::KnownSymbol(
            ir::KnownSymbol::CoffTlsIndex,
        ))?;
        const WORDS: [u32; 7] = [
            0x9000_0008, // adrp x8, _tls_index
            0xf940_2e49, // ldr  x9, [x18, #0x58]
            0xb940_0108, // ldr  w8, [x8, :lo12:_tls_index]
            0xf868_7928, // ldr  x8, [x9, x8, lsl #3]
            0x9140_0108, // add  x8, x8, :secrel_hi12:sym, lsl #12
            0x9100_0100, // add  x0, x8, :secrel_lo12:sym
            0xd65f_03c0, // ret
        ];
        let mut code = Vec::with_capacity(WORDS.len() * 4);
        for word in WORDS {
            code.extend_from_slice(&word.to_le_bytes());
        }
        let sec_idx = self.sections.len();
        self.sections.push(Section {
            name: b".text$tz.tls".to_vec(),
            kind: SectionKind::Text,
            size: code.len() as u64,
            align: 4,
            data: code,
            relocs: vec![
                CoffReloc {
                    offset: 0x00,
                    sym_idx: tls_index_sym,
                    typ: pe::IMAGE_REL_ARM64_PAGEBASE_REL21,
                },
                CoffReloc {
                    offset: 0x08,
                    sym_idx: tls_index_sym,
                    typ: pe::IMAGE_REL_ARM64_PAGEOFFSET_12L,
                },
                CoffReloc {
                    offset: 0x10,
                    sym_idx: target_sym,
                    typ: pe::IMAGE_REL_ARM64_SECREL_HIGH12A,
                },
                CoffReloc {
                    offset: 0x14,
                    sym_idx: target_sym,
                    typ: pe::IMAGE_REL_ARM64_SECREL_LOW12A,
                },
            ],
            comdat_selection: 0,
            associative_section: 0,
        });
        let target_name = &self.symbols[target_sym].name;
        let mut helper_name = Vec::with_capacity(b".tz.tls.".len() + target_name.len());
        helper_name.extend_from_slice(b".tz.tls.");
        helper_name.extend_from_slice(target_name);
        let helper_sym = self.symbols.len();
        self.symbols.push(Symbol {
            name: helper_name,
            value: 0,
            section: SymbolSection::Section(sec_idx),
            is_function: true,
            storage_class: pe::IMAGE_SYM_CLASS_STATIC,
            aux: SymbolAux::None,
        });
        self.tls_helpers.insert(target_sym, helper_sym);
        Ok(helper_sym)
    }

    fn get_or_create_arm64_brk1(&mut self) -> usize {
        if let Some(sym) = self.brk1_sym {
            return sym;
        }
        let sec_idx = self.sections.len();
        self.sections.push(Section {
            name: b".text$tz.trap".to_vec(),
            kind: SectionKind::Text,
            size: 4,
            align: 4,
            data: 0xd420_0020u32.to_le_bytes().to_vec(),
            relocs: Vec::new(),
            comdat_selection: 0,
            associative_section: 0,
        });
        let sym = self.symbols.len();
        self.symbols.push(Symbol {
            name: b".tz.brk1".to_vec(),
            value: 0,
            section: SymbolSection::Section(sec_idx),
            is_function: true,
            storage_class: pe::IMAGE_SYM_CLASS_STATIC,
            aux: SymbolAux::None,
        });
        self.brk1_sym = Some(sym);
        sym
    }

    fn patch_addend(data: &mut [u8], offset: u32, width: usize, addend: i64) -> Res<()> {
        if addend == 0 {
            return Ok(());
        }
        let start = offset as usize;
        let end = start
            .checked_add(width)
            .ok_or_else(|| Failure::new("COFF relocation offset overflow"))?;
        let slot = data
            .get_mut(start..end)
            .ok_or_else(|| Failure::new("COFF relocation offset out of range"))?;
        match width {
            4 => slot.copy_from_slice(&(addend as u32).to_le_bytes()),
            8 => slot.copy_from_slice(&(addend as u64).to_le_bytes()),
            _ => bail!("unsupported COFF relocation width {width}"),
        }
        Ok(())
    }

    fn resolve_relocations(&mut self) -> Res<()> {
        let arch = self.arch;
        let func_relocs = std::mem::take(&mut self.pending_func_relocs);
        for (sec_idx, relocs) in func_relocs {
            for reloc in relocs {
                let mut target_sym = self.resolve_target(&reloc.name)?;
                let (typ, width, adjusted) = match (arch, reloc.kind) {
                    (Arch::X86_64, Reloc::Abs4) => {
                        (pe::IMAGE_REL_AMD64_ADDR32, 4usize, reloc.addend)
                    }
                    (Arch::X86_64, Reloc::Abs8) => {
                        (pe::IMAGE_REL_AMD64_ADDR64, 8usize, reloc.addend)
                    }
                    (Arch::X86_64, Reloc::X86SecRel) => {
                        (pe::IMAGE_REL_AMD64_SECREL, 4usize, reloc.addend)
                    }
                    (
                        Arch::X86_64,
                        Reloc::X86PCRel4 | Reloc::X86CallPCRel4 | Reloc::X86CallPLTRel4,
                    ) => Self::translate_rel32(reloc.addend),
                    (Arch::X86_64, Reloc::X86GOTPCRel4) => {
                        target_sym = self.get_or_create_refptr_stub(target_sym);
                        Self::translate_rel32(reloc.addend)
                    }
                    (Arch::Aarch64, Reloc::Abs4) => {
                        (pe::IMAGE_REL_ARM64_ADDR32, 4usize, reloc.addend)
                    }
                    (Arch::Aarch64, Reloc::Abs8) => {
                        (pe::IMAGE_REL_ARM64_ADDR64, 8usize, reloc.addend)
                    }
                    (Arch::Aarch64, Reloc::X86SecRel) => {
                        (pe::IMAGE_REL_ARM64_SECREL, 4usize, reloc.addend)
                    }
                    (Arch::Aarch64, Reloc::Arm64Call) => {
                        if reloc.addend != 0 {
                            bail!(
                                "non-zero addend ({}) on ARM64 call relocation",
                                reloc.addend
                            );
                        }
                        (pe::IMAGE_REL_ARM64_BRANCH26, 4usize, 0)
                    }
                    (Arch::Aarch64, Reloc::Aarch64AdrGotPage21) => {
                        if reloc.addend != 0 {
                            bail!(
                                "non-zero addend ({}) on ARM64 GOT page relocation",
                                reloc.addend
                            );
                        }
                        target_sym = self.get_or_create_refptr_stub(target_sym);
                        (pe::IMAGE_REL_ARM64_PAGEBASE_REL21, 4usize, 0)
                    }
                    (Arch::Aarch64, Reloc::Aarch64Ld64GotLo12Nc) => {
                        if reloc.addend != 0 {
                            bail!(
                                "non-zero addend ({}) on ARM64 GOT lo12 relocation",
                                reloc.addend
                            );
                        }
                        target_sym = self.get_or_create_refptr_stub(target_sym);
                        (pe::IMAGE_REL_ARM64_PAGEOFFSET_12L, 4usize, 0)
                    }
                    (_, other) => bail!("unsupported COFF relocation {other:?} for {arch:?}"),
                };
                Self::patch_addend(
                    &mut self.sections[sec_idx].data,
                    reloc.offset,
                    width,
                    adjusted,
                )?;
                self.sections[sec_idx].relocs.push(CoffReloc {
                    offset: reloc.offset,
                    sym_idx: target_sym,
                    typ,
                });
            }
        }

        let data_addr64 = self.addr64_reloc();
        let data_relocs = std::mem::take(&mut self.pending_data_relocs);
        for (sec_idx, relocs) in data_relocs {
            for reloc in relocs {
                Self::patch_addend(
                    &mut self.sections[sec_idx].data,
                    reloc.offset,
                    8,
                    reloc.addend,
                )?;
                self.sections[sec_idx].relocs.push(CoffReloc {
                    offset: reloc.offset,
                    sym_idx: reloc.target_sym,
                    typ: data_addr64,
                });
            }
        }
        Ok(())
    }

    fn translate_rel32(addend: i64) -> (u16, usize, i64) {
        match addend {
            -5 => (pe::IMAGE_REL_AMD64_REL32_1, 4, 0),
            -6 => (pe::IMAGE_REL_AMD64_REL32_2, 4, 0),
            -7 => (pe::IMAGE_REL_AMD64_REL32_3, 4, 0),
            -8 => (pe::IMAGE_REL_AMD64_REL32_4, 4, 0),
            -9 => (pe::IMAGE_REL_AMD64_REL32_5, 4, 0),
            other => (pe::IMAGE_REL_AMD64_REL32, 4, other + 4),
        }
    }

    fn emit_unwinds(&mut self) -> Res<()> {
        let unwinds = std::mem::take(&mut self.unwinds);
        for (func_id, code_len, xdata) in unwinds {
            let entry = &self.func_syms[func_id as usize];
            let func_sec = entry
                .section
                .ok_or_else(|| Failure::new("unwind info for undefined function"))?;
            let func_sym = entry.leader_sym.unwrap_or(entry.pub_sym);
            let is_weak = entry.leader_sym.is_some();
            let (comdat_selection, associative_section) = if is_weak {
                (
                    pe::IMAGE_COMDAT_SELECT_ASSOCIATIVE,
                    u32::try_from(func_sec + 1)
                        .map_err(|_| Failure::new("COFF associative section index overflow"))?,
                )
            } else {
                (0, 0)
            };

            let xdata_sec = self.sections.len();
            self.sections.push(Section {
                name: b".xdata".to_vec(),
                kind: SectionKind::ReadOnlyData,
                size: xdata.len() as u64,
                align: 4,
                data: xdata,
                relocs: Vec::new(),
                comdat_selection,
                associative_section,
            });
            let xdata_sym = self.add_section_symbol(xdata_sec);

            let addr32nb = self.addr32nb_reloc();
            let mut pdata = vec![0u8; 12];
            pdata[4..8].copy_from_slice(&code_len.to_le_bytes());
            let pdata_sec = self.sections.len();
            self.sections.push(Section {
                name: b".pdata".to_vec(),
                kind: SectionKind::ReadOnlyData,
                size: 12,
                align: 4,
                data: pdata,
                relocs: vec![
                    CoffReloc {
                        offset: 0,
                        sym_idx: func_sym,
                        typ: addr32nb,
                    },
                    CoffReloc {
                        offset: 4,
                        sym_idx: func_sym,
                        typ: addr32nb,
                    },
                    CoffReloc {
                        offset: 8,
                        sym_idx: xdata_sym,
                        typ: addr32nb,
                    },
                ],
                comdat_selection,
                associative_section,
            });
            let _pdata_sym = self.add_section_symbol(pdata_sec);
        }
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Res<Vec<u8>> {
        self.resolve_relocations()?;
        self.emit_unwinds()?;
        self.serialize()
    }

    fn serialize(self) -> Res<Vec<u8>> {
        if self.sections.len() > BIGOBJ_SECTION_LIMIT {
            bail!(
                "too many COFF sections ({}, limit {})",
                self.sections.len(),
                BIGOBJ_SECTION_LIMIT
            );
        }
        let bigobj = self.sections.len() > STANDARD_SECTION_LIMIT;
        let header_size = if bigobj {
            BIGOBJ_HEADER_SIZE
        } else {
            STANDARD_HEADER_SIZE
        };
        let sym_size = if bigobj {
            BIGOBJ_SYMBOL_SIZE
        } else {
            STANDARD_SYMBOL_SIZE
        };

        let mut strtab = StringTable::new();
        let mut section_names: Vec<[u8; 8]> = Vec::with_capacity(self.sections.len());
        for section in &self.sections {
            section_names.push(encode_section_name(&section.name, &mut strtab)?);
        }

        let mut sym_table_indices: Vec<u32> = Vec::with_capacity(self.symbols.len());
        let mut sym_aux_counts: Vec<u8> = Vec::with_capacity(self.symbols.len());
        let mut sym_names: Vec<[u8; 8]> = Vec::with_capacity(self.symbols.len());
        let mut total_syms: u32 = 0;

        for sym in &self.symbols {
            sym_table_indices.push(total_syms);
            let aux_count = match sym.aux {
                SymbolAux::None => 0u8,
                SymbolAux::File => {
                    let count = sym.name.len().div_ceil(sym_size).max(1);
                    u8::try_from(count)
                        .map_err(|_| Failure::new("COFF file symbol name too long"))?
                }
                SymbolAux::Section(_) | SymbolAux::WeakExternal { .. } => 1u8,
            };
            sym_aux_counts.push(aux_count);
            total_syms = total_syms
                .checked_add(1 + u32::from(aux_count))
                .ok_or_else(|| Failure::new("COFF symbol table count overflow"))?;
            let raw_name = if matches!(sym.aux, SymbolAux::File) {
                encode_short_name(b".file")
            } else {
                encode_symbol_name(&sym.name, &mut strtab)?
            };
            sym_names.push(raw_name);
        }

        // Compute deterministic file layout with checked 32-bit COFF offsets.
        let mut cursor = header_size
            .checked_add(
                self.sections
                    .len()
                    .checked_mul(SECTION_HEADER_SIZE)
                    .ok_or_else(|| Failure::new("COFF section table size overflow"))?,
            )
            .ok_or_else(|| Failure::new("COFF header size overflow"))?;

        let mut section_raw_offs: Vec<u32> = Vec::with_capacity(self.sections.len());
        let mut section_reloc_offs: Vec<u32> = Vec::with_capacity(self.sections.len());
        let mut section_chars: Vec<u32> = Vec::with_capacity(self.sections.len());

        for section in &self.sections {
            let raw_off = if !section.kind.is_bss() && !section.data.is_empty() {
                cursor = align_up(cursor, 4)?;
                let off = to_u32(cursor, "COFF section data offset exceeds 4 GiB")?;
                cursor = cursor
                    .checked_add(section.data.len())
                    .ok_or_else(|| Failure::new("COFF section data exceeds 4 GiB"))?;
                off
            } else {
                0
            };
            section_raw_offs.push(raw_off);

            let reloc_off = if !section.relocs.is_empty() {
                let off = to_u32(cursor, "COFF relocation offset exceeds 4 GiB")?;
                let slots = section
                    .relocs
                    .len()
                    .checked_add(usize::from(section.relocs.len() > 0xffff))
                    .ok_or_else(|| Failure::new("COFF relocation count overflow"))?;
                let bytes = slots
                    .checked_mul(RELOC_SIZE)
                    .ok_or_else(|| Failure::new("COFF relocation table size overflow"))?;
                cursor = cursor
                    .checked_add(bytes)
                    .ok_or_else(|| Failure::new("COFF relocation table exceeds 4 GiB"))?;
                off
            } else {
                0
            };
            section_reloc_offs.push(reloc_off);

            let mut chars = section.kind.base_characteristics();
            if section.comdat_selection != 0 {
                chars |= pe::IMAGE_SCN_LNK_COMDAT;
            }
            if section.relocs.len() > 0xffff {
                chars |= pe::IMAGE_SCN_LNK_NRELOC_OVFL;
            }
            chars |= align_flag(section.align, &section.name)?;
            section_chars.push(chars);
        }

        let symtab_off = to_u32(cursor, "COFF symbol table offset exceeds 4 GiB")?;
        let symtab_bytes = (total_syms as usize)
            .checked_mul(sym_size)
            .ok_or_else(|| Failure::new("COFF symbol table size overflow"))?;
        cursor = cursor
            .checked_add(symtab_bytes)
            .ok_or_else(|| Failure::new("COFF symbol table exceeds 4 GiB"))?;

        let strtab_bytes = strtab.finish()?;
        let total_len = cursor
            .checked_add(strtab_bytes.len())
            .ok_or_else(|| Failure::new("COFF object exceeds address space"))?;

        let machine = self.machine();
        let mut out = Vec::with_capacity(total_len);

        // 1. File header.
        if bigobj {
            out.extend_from_slice(&pe::IMAGE_FILE_MACHINE_UNKNOWN.to_le_bytes());
            out.extend_from_slice(&0xffffu16.to_le_bytes());
            out.extend_from_slice(&BIGOBJ_VERSION.to_le_bytes());
            out.extend_from_slice(&machine.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes()); // time_date_stamp
            out.extend_from_slice(&pe::ANON_OBJECT_HEADER_BIGOBJ_CLASS_ID.0);
            out.extend_from_slice(&0u32.to_le_bytes()); // size_of_data
            out.extend_from_slice(&0u32.to_le_bytes()); // flags
            out.extend_from_slice(&0u32.to_le_bytes()); // meta_data_size
            out.extend_from_slice(&0u32.to_le_bytes()); // meta_data_offset
            out.extend_from_slice(&(self.sections.len() as u32).to_le_bytes());
            out.extend_from_slice(&symtab_off.to_le_bytes());
            out.extend_from_slice(&total_syms.to_le_bytes());
        } else {
            out.extend_from_slice(&machine.to_le_bytes());
            out.extend_from_slice(&(self.sections.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes()); // time_date_stamp
            out.extend_from_slice(&symtab_off.to_le_bytes());
            out.extend_from_slice(&total_syms.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // size_of_optional_header
            out.extend_from_slice(&0u16.to_le_bytes()); // characteristics
        }
        debug_assert_eq!(out.len(), header_size);

        // 2. Section headers.
        for (i, section) in self.sections.iter().enumerate() {
            let size_of_raw_data = u32::try_from(section.size)
                .map_err(|_| Failure::new("COFF section size exceeds 4 GiB"))?;
            let num_relocs = if section.relocs.len() > 0xffff {
                0xffffu16
            } else {
                section.relocs.len() as u16
            };
            out.extend_from_slice(&section_names[i]);
            out.extend_from_slice(&0u32.to_le_bytes()); // virtual_size
            out.extend_from_slice(&0u32.to_le_bytes()); // virtual_address
            out.extend_from_slice(&size_of_raw_data.to_le_bytes());
            out.extend_from_slice(&section_raw_offs[i].to_le_bytes());
            out.extend_from_slice(&section_reloc_offs[i].to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes()); // pointer_to_linenumbers
            out.extend_from_slice(&num_relocs.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // number_of_linenumbers
            out.extend_from_slice(&section_chars[i].to_le_bytes());
        }

        // 3. Section data and relocations.
        for section in &self.sections {
            if !section.kind.is_bss() && !section.data.is_empty() {
                let pad = (4 - (out.len() & 3)) & 3;
                out.resize(out.len() + pad, 0);
                out.extend_from_slice(&section.data);
            }
            if !section.relocs.is_empty() {
                if section.relocs.len() > 0xffff {
                    let count = to_u32(
                        section.relocs.len() + 1,
                        "COFF extended relocation count exceeds 32 bits",
                    )?;
                    out.extend_from_slice(&count.to_le_bytes());
                    out.extend_from_slice(&0u32.to_le_bytes());
                    out.extend_from_slice(&0u16.to_le_bytes());
                }
                for reloc in &section.relocs {
                    out.extend_from_slice(&reloc.offset.to_le_bytes());
                    out.extend_from_slice(&sym_table_indices[reloc.sym_idx].to_le_bytes());
                    out.extend_from_slice(&reloc.typ.to_le_bytes());
                }
            }
        }
        debug_assert_eq!(out.len(), symtab_off as usize);

        // 4. Symbol table.
        for (i, sym) in self.symbols.iter().enumerate() {
            let sec_num: i32 = match sym.section {
                SymbolSection::Debug => pe::IMAGE_SYM_DEBUG,
                SymbolSection::Undefined => pe::IMAGE_SYM_UNDEFINED,
                SymbolSection::Section(sec_idx) => (sec_idx + 1) as i32,
            };
            let typ: u16 = if sym.is_function {
                pe::IMAGE_SYM_DTYPE_FUNCTION << pe::IMAGE_SYM_DTYPE_SHIFT
            } else {
                pe::IMAGE_SYM_TYPE_NULL
            };
            let aux_count = sym_aux_counts[i];

            out.extend_from_slice(&sym_names[i]);
            out.extend_from_slice(&sym.value.to_le_bytes());
            if bigobj {
                out.extend_from_slice(&sec_num.to_le_bytes());
            } else {
                out.extend_from_slice(&(sec_num as i16).to_le_bytes());
            }
            out.extend_from_slice(&typ.to_le_bytes());
            out.push(sym.storage_class);
            out.push(aux_count);

            match sym.aux {
                SymbolAux::None => {}
                SymbolAux::File => {
                    let aux_bytes = usize::from(aux_count) * sym_size;
                    let start = out.len();
                    out.extend_from_slice(&sym.name);
                    out.resize(start + aux_bytes, 0);
                }
                SymbolAux::Section(sec_idx) => {
                    let section = &self.sections[sec_idx];
                    let length = section.size as u32;
                    let num_relocs = if section.relocs.len() > 0xffff {
                        0xffffu16
                    } else {
                        section.relocs.len() as u16
                    };
                    let check_sum = if section.kind.is_bss() {
                        0
                    } else {
                        jam_crc(&section.data)
                    };
                    let assoc = section.associative_section;
                    out.extend_from_slice(&length.to_le_bytes());
                    out.extend_from_slice(&num_relocs.to_le_bytes());
                    out.extend_from_slice(&0u16.to_le_bytes()); // number_of_linenumbers
                    out.extend_from_slice(&check_sum.to_le_bytes());
                    out.extend_from_slice(&(assoc as u16).to_le_bytes());
                    out.push(section.comdat_selection);
                    out.push(0u8); // reserved
                    out.extend_from_slice(&((assoc >> 16) as u16).to_le_bytes());
                    if bigobj {
                        out.extend_from_slice(&[0u8; 2]);
                    }
                }
                SymbolAux::WeakExternal { leader_sym } => {
                    let target_idx = sym_table_indices[leader_sym];
                    out.extend_from_slice(&target_idx.to_le_bytes());
                    out.extend_from_slice(
                        &u32::from(pe::IMAGE_WEAK_EXTERN_SEARCH_ALIAS).to_le_bytes(),
                    );
                    out.resize(out.len() + sym_size - 8, 0);
                }
            }
        }

        // 5. String table.
        out.extend_from_slice(&strtab_bytes);
        debug_assert_eq!(out.len(), total_len);
        Ok(out)
    }
}

struct StringTable {
    bytes: Vec<u8>,
    offsets: HashMap<Vec<u8>, u32>,
}

impl StringTable {
    fn new() -> Self {
        // Reserve 4 bytes at offset 0 for the COFF string table length header.
        Self {
            bytes: vec![0u8; 4],
            offsets: HashMap::new(),
        }
    }

    fn intern(&mut self, text: &[u8]) -> Res<u32> {
        if let Some(&off) = self.offsets.get(text) {
            return Ok(off);
        }
        let off = to_u32(self.bytes.len(), "COFF string table exceeds 4 GiB")?;
        self.bytes.extend_from_slice(text);
        self.bytes.push(0);
        // Validate total length fits in u32 as strings are added.
        let _ = to_u32(self.bytes.len(), "COFF string table exceeds 4 GiB")?;
        self.offsets.insert(text.to_vec(), off);
        Ok(off)
    }

    fn finish(mut self) -> Res<Vec<u8>> {
        let len = to_u32(self.bytes.len(), "COFF string table exceeds 4 GiB")?;
        self.bytes[0..4].copy_from_slice(&len.to_le_bytes());
        Ok(self.bytes)
    }
}

fn encode_short_name(name: &[u8]) -> [u8; 8] {
    let mut out = [0u8; 8];
    let len = name.len().min(8);
    out[..len].copy_from_slice(&name[..len]);
    out
}

fn encode_symbol_name(name: &[u8], strtab: &mut StringTable) -> Res<[u8; 8]> {
    if name.len() <= 8 {
        Ok(encode_short_name(name))
    } else {
        let off = strtab.intern(name)?;
        let mut out = [0u8; 8];
        out[4..8].copy_from_slice(&off.to_le_bytes());
        Ok(out)
    }
}

fn encode_section_name(name: &[u8], strtab: &mut StringTable) -> Res<[u8; 8]> {
    if name.len() <= 8 {
        return Ok(encode_short_name(name));
    }
    let mut off = strtab.intern(name)?;
    let mut out = [0u8; 8];
    if off <= 9_999_999 {
        let mut digits = [0u8; 7];
        let mut len = 0usize;
        if off == 0 {
            digits[6] = b'0';
            len = 1;
        } else {
            while off != 0 {
                digits[6 - len] = b'0' + (off % 10) as u8;
                off /= 10;
                len += 1;
            }
        }
        out[0] = b'/';
        out[1..1 + len].copy_from_slice(&digits[7 - len..]);
    } else {
        out[0] = b'/';
        out[1] = b'/';
        for i in 0..6 {
            let rem = (off % 64) as u8;
            off /= 64;
            let ch = match rem {
                0..=25 => b'A' + rem,
                26..=51 => b'a' + (rem - 26),
                52..=61 => b'0' + (rem - 52),
                62 => b'+',
                63 => b'/',
                _ => unreachable!(),
            };
            out[7 - i] = ch;
        }
    }
    Ok(out)
}

fn align_up(value: usize, align: usize) -> Res<usize> {
    let rem = value & (align - 1);
    if rem == 0 {
        Ok(value)
    } else {
        value
            .checked_add(align - rem)
            .ok_or_else(|| Failure::new("COFF alignment overflow"))
    }
}

fn to_u32(value: usize, msg: &'static str) -> Res<u32> {
    u32::try_from(value).map_err(|_| Failure::new(msg))
}

fn align_flag(align: u64, section_name: &[u8]) -> Res<u32> {
    match align {
        1 => Ok(pe::IMAGE_SCN_ALIGN_1BYTES),
        2 => Ok(pe::IMAGE_SCN_ALIGN_2BYTES),
        4 => Ok(pe::IMAGE_SCN_ALIGN_4BYTES),
        8 => Ok(pe::IMAGE_SCN_ALIGN_8BYTES),
        16 => Ok(pe::IMAGE_SCN_ALIGN_16BYTES),
        32 => Ok(pe::IMAGE_SCN_ALIGN_32BYTES),
        64 => Ok(pe::IMAGE_SCN_ALIGN_64BYTES),
        128 => Ok(pe::IMAGE_SCN_ALIGN_128BYTES),
        256 => Ok(pe::IMAGE_SCN_ALIGN_256BYTES),
        512 => Ok(pe::IMAGE_SCN_ALIGN_512BYTES),
        1024 => Ok(pe::IMAGE_SCN_ALIGN_1024BYTES),
        2048 => Ok(pe::IMAGE_SCN_ALIGN_2048BYTES),
        4096 => Ok(pe::IMAGE_SCN_ALIGN_4096BYTES),
        8192 => Ok(pe::IMAGE_SCN_ALIGN_8192BYTES),
        _ => bail!(
            "unimplemented COFF section `{}` alignment {}",
            String::from_utf8_lossy(section_name),
            align
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builder() -> CoffBuilder {
        CoffBuilder::new_for_arch(
            Arch::X86_64,
            b"tsuzuri",
            1,
            cranelift_module::default_libcall_names(),
        )
    }

    fn arm64_builder() -> CoffBuilder {
        CoffBuilder::new_for_arch(
            Arch::Aarch64,
            b"tsuzuri",
            4,
            cranelift_module::default_libcall_names(),
        )
    }

    fn define_dummy_functions(coff: &mut CoffBuilder, count: usize, weak_last: bool) {
        for i in 0..count {
            let is_weak = weak_last && i + 1 == count;
            let linkage = if is_weak {
                Linkage::Weak
            } else {
                Linkage::External
            };
            let name = format!("f_{i}");
            let id = coff.declare_function(&name, linkage, false, true).unwrap();
            let unwind = is_weak.then(|| vec![0x01, 0x00, 0x00, 0x00]);
            coff.define_function(id, 1, vec![0xc3], Vec::new(), unwind)
                .unwrap();
        }
    }

    #[test]
    fn emits_standard_coff_at_exact_65279_section_limit() {
        let mut coff = builder();
        // 65,277 regular functions (1 section each) + 1 weak function (1 .text + .xdata + .pdata)
        // Wait: 65,276 + 3 = 65,279 sections total.
        define_dummy_functions(&mut coff, 65_277, true);
        let bytes = coff.finish().unwrap();

        // Standard COFF header: machine AMD64 at [0..2], num_sections == 65,279 at [2..4].
        assert_eq!(
            u16::from_le_bytes([bytes[0], bytes[1]]),
            pe::IMAGE_FILE_MACHINE_AMD64
        );
        assert_eq!(
            u16::from_le_bytes([bytes[2], bytes[3]]),
            pe::IMAGE_SYM_SECTION_MAX
        );
        let symtab_off = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let num_syms = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let strtab_off = symtab_off + num_syms * STANDARD_SYMBOL_SIZE;
        let strtab_len =
            u32::from_le_bytes(bytes[strtab_off..strtab_off + 4].try_into().unwrap()) as usize;
        assert_eq!(strtab_off + strtab_len, bytes.len());
    }

    #[test]
    fn switches_to_coff_bigobj_at_65280_sections_with_weak_comdat_and_32bit_assoc() {
        let mut coff = builder();
        // 65,277 non-weak functions (65,277 sections) + 1 weak function (.text + .xdata + .pdata = 3 sections)
        // = 65,280 sections (> IMAGE_SYM_SECTION_MAX = 65,279).
        define_dummy_functions(&mut coff, 65_278, true);
        let bytes = coff.finish().unwrap();

        // Verify 56-byte AnonObjectHeaderBigobj header.
        assert_eq!(
            u16::from_le_bytes([bytes[0], bytes[1]]),
            pe::IMAGE_FILE_MACHINE_UNKNOWN
        );
        assert_eq!(u16::from_le_bytes([bytes[2], bytes[3]]), 0xffff);
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), BIGOBJ_VERSION);
        assert_eq!(
            u16::from_le_bytes([bytes[6], bytes[7]]),
            pe::IMAGE_FILE_MACHINE_AMD64
        );
        assert_eq!(&bytes[12..28], &pe::ANON_OBJECT_HEADER_BIGOBJ_CLASS_ID.0);
        let num_sections = u32::from_le_bytes(bytes[44..48].try_into().unwrap());
        let symtab_off = u32::from_le_bytes(bytes[48..52].try_into().unwrap()) as usize;
        let num_syms = u32::from_le_bytes(bytes[52..56].try_into().unwrap()) as usize;
        assert_eq!(num_sections, 65_280);

        // String table follows 20-byte symbol table cleanly.
        let strtab_off = symtab_off + num_syms * BIGOBJ_SYMBOL_SIZE;
        let strtab_len =
            u32::from_le_bytes(bytes[strtab_off..strtab_off + 4].try_into().unwrap()) as usize;
        assert_eq!(strtab_off + strtab_len, bytes.len());

        // Scan 20-byte ImageSymbolEx entries to verify:
        // - `.file` uses 32-bit IMAGE_SYM_DEBUG (-2)
        // - weak external `f_65277` uses IMAGE_SYM_CLASS_WEAK_EXTERNAL + AuxWeakExternal -> `tz.weak.f_65277`
        // - `tz.weak.f_65277` lives in section 65,278 (> 0xFEFF)
        // - `.xdata` and `.pdata` associative COMDATs point to section 65,278
        let read_name = |slot: &[u8]| -> Vec<u8> {
            if slot[0..4] == [0, 0, 0, 0] {
                let off = u32::from_le_bytes(slot[4..8].try_into().unwrap()) as usize;
                let start = strtab_off + off;
                let end = bytes[start..].iter().position(|&b| b == 0).unwrap() + start;
                bytes[start..end].to_vec()
            } else {
                let end = slot[0..8].iter().position(|&b| b == 0).unwrap_or(8);
                slot[0..end].to_vec()
            }
        };

        let mut weak_target: Option<u32> = None;
        let mut leader_idx: Option<u32> = None;
        let mut leader_sec: Option<i32> = None;
        let mut assoc_targets: Vec<u32> = Vec::new();
        let mut idx = 0usize;
        while idx < num_syms {
            let off = symtab_off + idx * BIGOBJ_SYMBOL_SIZE;
            let slot = &bytes[off..off + BIGOBJ_SYMBOL_SIZE];
            let name = read_name(slot);
            let sec_num = i32::from_le_bytes(slot[12..16].try_into().unwrap());
            let storage = slot[18];
            let aux = slot[19] as usize;
            if idx == 0 {
                assert_eq!(name, b".file");
                assert_eq!(sec_num, pe::IMAGE_SYM_DEBUG);
                assert_eq!(storage, pe::IMAGE_SYM_CLASS_FILE);
            }
            if name == b"f_65277" {
                assert_eq!(sec_num, 0);
                assert_eq!(storage, pe::IMAGE_SYM_CLASS_WEAK_EXTERNAL);
                assert_eq!(aux, 1);
                let aux_off = off + BIGOBJ_SYMBOL_SIZE;
                let target = u32::from_le_bytes(bytes[aux_off..aux_off + 4].try_into().unwrap());
                let search =
                    u32::from_le_bytes(bytes[aux_off + 4..aux_off + 8].try_into().unwrap());
                assert_eq!(search, u32::from(pe::IMAGE_WEAK_EXTERN_SEARCH_ALIAS));
                weak_target = Some(target);
            }
            if name == b"tz.weak.f_65277" {
                assert_eq!(storage, pe::IMAGE_SYM_CLASS_EXTERNAL);
                leader_idx = Some(idx as u32);
                leader_sec = Some(sec_num);
            }
            if storage == pe::IMAGE_SYM_CLASS_STATIC
                && aux == 1
                && (name == b".xdata" || name == b".pdata")
            {
                let aux_off = off + BIGOBJ_SYMBOL_SIZE;
                let lo = u16::from_le_bytes([bytes[aux_off + 12], bytes[aux_off + 13]]);
                let sel = bytes[aux_off + 14];
                let hi = u16::from_le_bytes([bytes[aux_off + 16], bytes[aux_off + 17]]);
                assert_eq!(sel, pe::IMAGE_COMDAT_SELECT_ASSOCIATIVE);
                assoc_targets.push(u32::from(lo) | (u32::from(hi) << 16));
            }
            idx += 1 + aux;
        }
        assert_eq!(weak_target, leader_idx);
        assert_eq!(leader_sec, Some(65_278));
        assert_eq!(assoc_targets, vec![65_278, 65_278]);
    }

    #[test]
    fn bigobj_encodes_high_number_for_associative_comdat_above_u16_max() {
        let mut coff = builder();
        // Put the weak function at section 65,540 (> u16::MAX = 65,535) so `high_number == 1`.
        define_dummy_functions(&mut coff, 65_540, true);
        let bytes = coff.finish().unwrap();

        let num_sections = u32::from_le_bytes(bytes[44..48].try_into().unwrap());
        let symtab_off = u32::from_le_bytes(bytes[48..52].try_into().unwrap()) as usize;
        let num_syms = u32::from_le_bytes(bytes[52..56].try_into().unwrap()) as usize;
        assert_eq!(num_sections, 65_542);

        // The last two section symbols in the symbol table are `.xdata` and `.pdata`.
        let mut assoc = Vec::new();
        let mut idx = 0usize;
        while idx < num_syms {
            let off = symtab_off + idx * BIGOBJ_SYMBOL_SIZE;
            let slot = &bytes[off..off + BIGOBJ_SYMBOL_SIZE];
            let storage = slot[18];
            let aux = slot[19] as usize;
            if storage == pe::IMAGE_SYM_CLASS_STATIC
                && aux == 1
                && (&slot[0..6] == b".xdata" || &slot[0..6] == b".pdata")
            {
                let aux_off = off + BIGOBJ_SYMBOL_SIZE;
                let lo = u16::from_le_bytes([bytes[aux_off + 12], bytes[aux_off + 13]]);
                let hi = u16::from_le_bytes([bytes[aux_off + 16], bytes[aux_off + 17]]);
                assert_eq!(hi, 1);
                assoc.push(u32::from(lo) | (u32::from(hi) << 16));
            }
            idx += 1 + aux;
        }
        assert_eq!(assoc, vec![65_540, 65_540]);
    }

    #[test]
    fn encodes_long_section_names_decimal_and_base64() {
        let mut strtab = StringTable::new();
        let short = encode_section_name(b".text", &mut strtab).unwrap();
        assert_eq!(&short, b".text\0\0\0");
        let decimal = encode_section_name(b".text$subsection", &mut strtab).unwrap();
        assert_eq!(&decimal, b"/4\0\0\0\0\0\0");

        // Force string table offset past 9,999,999 to exercise COFF `//` base64 section names.
        strtab.bytes.resize(10_000_000, b'a');
        let b64 = encode_section_name(b".rdata$very_long_section", &mut strtab).unwrap();
        assert_eq!(&b64[0..2], b"//");
        let mut decoded = 0u64;
        for &c in &b64[2..8] {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => panic!("invalid base64 digit {c}"),
            };
            decoded = decoded * 64 + u64::from(v);
        }
        assert_eq!(decoded, 10_000_000);
    }

    #[test]
    fn handles_relocation_overflow_above_u16_max() {
        let mut coff = builder();
        let callee = coff
            .declare_function("ext", Linkage::External, false, false)
            .unwrap();
        let caller = coff
            .declare_function("big", Linkage::External, false, true)
            .unwrap();
        let reloc_count = 65_536usize;
        let code = vec![0x90u8; reloc_count * 5 + 1];
        let relocs: Vec<ModuleReloc> = (0..reloc_count)
            .map(|i| ModuleReloc {
                offset: (i * 5 + 1) as u32,
                kind: Reloc::X86CallPCRel4,
                name: ModuleRelocTarget::user(0, callee),
                addend: -4,
            })
            .collect();
        coff.define_function(caller, 1, code, relocs, None).unwrap();
        let bytes = coff.finish().unwrap();

        // Section 0 header at offset 20.
        let reloc_ptr = u32::from_le_bytes(bytes[20 + 24..20 + 28].try_into().unwrap()) as usize;
        let reloc_cnt_u16 = u16::from_le_bytes([bytes[20 + 32], bytes[20 + 33]]);
        let chars = u32::from_le_bytes(bytes[20 + 36..20 + 40].try_into().unwrap());
        assert_eq!(reloc_cnt_u16, 0xffff);
        assert_ne!(chars & pe::IMAGE_SCN_LNK_NRELOC_OVFL, 0);
        // Overflow sentinel record holds count + 1.
        let extended_cnt = u32::from_le_bytes(bytes[reloc_ptr..reloc_ptr + 4].try_into().unwrap());
        assert_eq!(extended_cnt, (reloc_count + 1) as u32);
    }

    #[test]
    fn emits_arm64_standard_coff_and_bigobj_with_weak_comdat() {
        use cranelift_object::object::Object as _;
        let mut std_coff = arm64_builder();
        let callee = std_coff
            .declare_function("ext_fn", Linkage::External, false, false)
            .unwrap();
        let weak_fn = std_coff
            .declare_function("weak_fn", Linkage::Weak, false, true)
            .unwrap();
        std_coff
            .define_function(
                weak_fn,
                4,
                vec![0x00, 0x00, 0x00, 0x94, 0xc0, 0x03, 0x5f, 0xd6],
                vec![ModuleReloc {
                    offset: 0,
                    kind: Reloc::Arm64Call,
                    name: ModuleRelocTarget::user(0, callee),
                    addend: 0,
                }],
                None,
            )
            .unwrap();
        let std_bytes = std_coff.finish().unwrap();
        assert_eq!(
            u16::from_le_bytes([std_bytes[0], std_bytes[1]]),
            pe::IMAGE_FILE_MACHINE_ARM64
        );
        let parsed = cranelift_object::object::File::parse(std_bytes.as_slice()).unwrap();
        assert_eq!(
            parsed.architecture(),
            cranelift_object::object::Architecture::Aarch64
        );

        let mut big = arm64_builder();
        for i in 0..65_280 {
            let linkage = if i + 1 == 65_280 {
                Linkage::Weak
            } else {
                Linkage::External
            };
            let id = big
                .declare_function(&format!("a64_{i}"), linkage, false, true)
                .unwrap();
            big.define_function(id, 4, vec![0xc0, 0x03, 0x5f, 0xd6], Vec::new(), None)
                .unwrap();
        }
        let big_bytes = big.finish().unwrap();
        assert_eq!(
            u16::from_le_bytes([big_bytes[0], big_bytes[1]]),
            pe::IMAGE_FILE_MACHINE_UNKNOWN
        );
        assert_eq!(u16::from_le_bytes([big_bytes[2], big_bytes[3]]), 0xffff);
        assert_eq!(
            u16::from_le_bytes([big_bytes[6], big_bytes[7]]),
            pe::IMAGE_FILE_MACHINE_ARM64
        );
        let num_sections = u32::from_le_bytes(big_bytes[44..48].try_into().unwrap());
        assert_eq!(num_sections, 65_280);
    }

    #[test]
    fn compiles_windows_arm64_ir_calls_globals_tls_i128_probestack_and_trap() {
        use cranelift_object::object::{Object as _, ObjectSection as _, ObjectSymbol as _};
        use tsuzuri_diagnostics::target::{Platform, Triple};

        let ir = r#"
%Pair = type { i64, i64 }
@ext_val = external global i64
@table = internal constant [2 x ptr] [ptr @helper, ptr @ext_val], align 8
@tsuzuri_small_tc = internal thread_local unnamed_addr global ptr null, align 8
declare i64 @ext_call(i64)
declare void @llvm.trap()

define weak hidden i128 @__udivti3(i128 %a, i128 %b) nounwind {
entry:
  %lo = trunc i128 %a to i64
  %ext = zext i64 %lo to i128
  ret i128 %ext
}

define internal %Pair @make_pair(i64 %a, i64 %b) {
entry:
  %p0 = insertvalue %Pair poison, i64 %a, 0
  %p1 = insertvalue %Pair %p0, i64 %b, 1
  ret %Pair %p1
}

define internal i64 @ping(i64 %n, i64 %acc) {
entry:
  %done = icmp eq i64 %n, 0
  br i1 %done, label %ret, label %step
ret:
  ret i64 %acc
step:
  %n1 = sub i64 %n, 1
  %a1 = add i64 %acc, 1
  %r = musttail call i64 @pong(i64 %n1, i64 %a1)
  ret i64 %r
}

define internal i64 @pong(i64 %n, i64 %acc) {
entry:
  %done = icmp eq i64 %n, 0
  br i1 %done, label %ret, label %step
ret:
  ret i64 %acc
step:
  %n1 = sub i64 %n, 1
  %a1 = add i64 %acc, 2
  %r = musttail call i64 @ping(i64 %n1, i64 %a1)
  ret i64 %r
}

define i64 @helper(i64 %x) {
entry:
  %big = alloca [24576 x i8], align 16
  store i8 7, ptr %big, align 16
  %pair = call %Pair @make_pair(i64 %x, i64 10)
  %p0 = extractvalue %Pair %pair, 0
  %p1 = extractvalue %Pair %pair, 1
  %g = load i64, ptr @ext_val, align 8
  %slot = getelementptr [2 x ptr], ptr @table, i64 0, i64 1
  %ptr_val = load ptr, ptr %slot, align 8
  %ptr_i = ptrtoint ptr %ptr_val to i64
  %tc_val = load ptr, ptr @tsuzuri_small_tc, align 8
  %tc_i = ptrtoint ptr %tc_val to i64
  %c = call i64 @ext_call(i64 %p0)
  %wa = zext i64 %c to i128
  %wq = udiv i128 %wa, 3
  %q = trunc i128 %wq to i64
  %tail = call i64 @ping(i64 4, i64 %q)
  %s1 = add i64 %p1, %g
  %s2 = add i64 %s1, %ptr_i
  %s3 = add i64 %s2, %tc_i
  %s4 = add i64 %s3, %tail
  %bad = icmp slt i64 %x, 0
  br i1 %bad, label %trap, label %ok
trap:
  call void @llvm.trap()
  unreachable
ok:
  ret i64 %s4
}
"#;
        let platform = Platform::new(Some(Triple::Aarch64WindowsMsvc));
        let single = crate::compile(
            ir,
            &crate::Options {
                platform,
                threads: 1,
                verify: true,
            },
        )
        .unwrap();
        let multi = crate::compile(
            ir,
            &crate::Options {
                platform,
                threads: 4,
                verify: true,
            },
        )
        .unwrap();
        assert_eq!(
            single, multi,
            "Windows ARM64 COFF output must be deterministic"
        );
        assert_eq!(
            u16::from_le_bytes([single[0], single[1]]),
            pe::IMAGE_FILE_MACHINE_ARM64
        );

        let parsed = cranelift_object::object::File::parse(single.as_slice()).unwrap();
        assert_eq!(
            parsed.architecture(),
            cranelift_object::object::Architecture::Aarch64
        );
        let sym_names: Vec<_> = parsed
            .symbols()
            .filter_map(|s| s.name().ok().map(str::to_owned))
            .collect();
        for expected in ["helper", "ext_call", "ext_val", "_tls_index", "__udivti3"] {
            assert!(
                sym_names.iter().any(|n| n == expected),
                "missing symbol {expected} in {sym_names:?}"
            );
        }

        // Verify expected ARM64 COFF relocation types appear in the emitted sections.
        let mut reloc_types = Vec::new();
        let mut saw_brk1 = false;
        for section in parsed.sections() {
            if section
                .data()
                .unwrap()
                .windows(4)
                .any(|w| w == 0xd420_0020u32.to_le_bytes())
            {
                saw_brk1 = true;
            }
            for (_, reloc) in section.relocations() {
                if let cranelift_object::object::RelocationFlags::Coff { typ } = reloc.flags() {
                    reloc_types.push(typ);
                }
            }
        }
        assert!(saw_brk1, "expected brk #1 (0xd4200020) trap helper section");
        for expected_reloc in [
            pe::IMAGE_REL_ARM64_BRANCH26,
            pe::IMAGE_REL_ARM64_PAGEBASE_REL21,
            pe::IMAGE_REL_ARM64_PAGEOFFSET_12L,
            pe::IMAGE_REL_ARM64_SECREL_HIGH12A,
            pe::IMAGE_REL_ARM64_SECREL_LOW12A,
            pe::IMAGE_REL_ARM64_ADDR64,
        ] {
            assert!(
                reloc_types.contains(&expected_reloc),
                "missing ARM64 COFF relocation 0x{expected_reloc:04x} in {reloc_types:?}"
            );
        }
    }
}
