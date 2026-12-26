use super::*;
use crate::trap::{TrapKind, TrapSite, TrapSource};

#[derive(Default)]
pub(super) struct Marks {
    pub instructions: BTreeMap<usize, (Span, Option<TrapKind>)>,
    pub sources: BTreeMap<String, (Span, bool)>,
    pub fallback: Option<Span>,
}

impl Marks {
    pub fn source(&mut self, ir: &str, function: &CheckedFunction) {
        for line in ir.lines().filter(|line| line.starts_with("define ")) {
            if let Some(call) = callable(line, true) {
                let inherited = function.origin.module == ModuleOrigin::Std
                    || matches!(
                        function.module.as_str(),
                        "$builtin" | "$intrinsic" | "$to_string" | "$case"
                    )
                    || call.name.starts_with("@tz.apply.")
                    || call.name.starts_with("@tz.env.");
                self.sources
                    .insert(call.name.into(), (function.span, inherited));
            }
        }
    }
}

#[derive(Debug)]
pub struct EmitOutput {
    pub ir: String,
    pub trap_sites: Vec<TrapSite>,
    /// Whether the sites have a stable numbering (`TrapNumbering::Stable`), which a build from codegen units needs.
    pub stable_sites: bool,
}

pub(super) struct Callable<'a> {
    pub name: &'a str,
    pub open: usize,
    pub close: usize,
}

pub(super) fn callable(line: &str, definition: bool) -> Option<Callable<'_>> {
    let bytes = line.as_bytes();
    let mut cursor = if definition {
        line.find('@')?
    } else {
        line.find("call ")? + 5
    };
    while cursor < bytes.len() {
        if bytes[cursor] == b'"' {
            cursor = quoted_end(bytes, cursor)?;
        } else if matches!(bytes[cursor], b'@' | b'%') {
            let start = cursor;
            cursor += 1;
            if bytes.get(cursor) == Some(&b'"') {
                cursor = quoted_end(bytes, cursor)?;
            } else {
                while bytes.get(cursor).is_some_and(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$' | b'-')
                }) {
                    cursor += 1;
                }
            }
            let end = cursor;
            while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
                cursor += 1;
            }
            if bytes.get(cursor) == Some(&b'(') {
                let open = cursor;
                let mut depth = 1;
                cursor += 1;
                while cursor < bytes.len() {
                    match bytes[cursor] {
                        b'"' => {
                            cursor = quoted_end(bytes, cursor)?;
                            continue;
                        }
                        b'(' => depth += 1,
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                return Some(Callable {
                                    name: &line[start..end],
                                    open,
                                    close: cursor,
                                });
                            }
                        }
                        _ => {}
                    }
                    cursor += 1;
                }
                return None;
            }
        } else {
            cursor += 1;
        }
    }
    None
}

pub(super) fn quoted_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut cursor = start + 1;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'"' => return Some(cursor + 1),
            b'\\' => cursor += 1,
            _ => {}
        }
        cursor += 1;
    }
    None
}

fn append_context(line: &str, call: &Callable<'_>, context: &str) -> String {
    let separator = if line[call.open + 1..call.close].trim().is_empty() {
        ""
    } else {
        ", "
    };
    let mut output = format!("{}{separator}i32 {context})", &line[..call.close]);
    let suffix = &line[call.close + 1..];
    let mut cursor = 0;
    while cursor < suffix.len() {
        if suffix.as_bytes()[cursor] == b'#'
            && suffix
                .as_bytes()
                .get(cursor + 1)
                .is_some_and(u8::is_ascii_digit)
        {
            cursor += 1;
            while suffix
                .as_bytes()
                .get(cursor)
                .is_some_and(u8::is_ascii_digit)
            {
                cursor += 1;
            }
        } else {
            let character = suffix[cursor..].chars().next().unwrap();
            output.push(character);
            cursor += character.len_utf8();
        }
    }
    output
}

fn marked<'a>(line: &'a str, marks: &Marks) -> (&'a str, Option<(Span, Option<TrapKind>)>) {
    let Some((line, marker)) = line.rsplit_once(", !tz.site !") else {
        return (line, None);
    };
    (
        line,
        marker
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|id| marks.instructions.get(&id).copied()),
    )
}

fn runtime_kind(function: &str) -> TrapKind {
    if function == "@tz.stack.check" {
        TrapKind::StackOverflow
    } else if function.contains("builtin.$requires") {
        TrapKind::ContractRequires
    } else if function.contains("builtin.$ensures") {
        TrapKind::ContractEnsures
    } else if function.contains("builtin.assert")
        || function.starts_with("@tz.mutex.")
        || function.starts_with("@tz.waitgroup.")
        || function == "@tz.main_thread.check"
    {
        TrapKind::Assert
    } else if function.contains("builtin.unreachable") {
        TrapKind::MatchFailure
    } else if function.contains("builtin.Vec.__cap_failed")
        || matches!(
            function,
            "@tz.alloc"
                | "@tz.alloc.slow"
                | "@tz.calloc"
                | "@tz.realloc"
                | "@tz.alloc.base"
                | "@tz.calloc.base"
                | "@tz.realloc.base"
                | "@tz.heap.alloc.unlocked"
                | "@tz.heap.realloc.unlocked"
                | "@tz.abi.take"
                | "@tz.string.latin1_fits"
                | "@tz.wasm.heap_fits"
        )
    {
        TrapKind::AllocationFailure
    } else if function.contains("concat") || function.ends_with(".append") {
        TrapKind::StringConcatOverflow
    } else if function.contains("debug.write") {
        TrapKind::DebugOutput
    } else if function.contains("decode")
        || function.contains("character")
        || function.contains("Utf8Char")
    {
        TrapKind::Encoding
    } else if function.contains(".allocate") || function.contains(".from_ascii") {
        TrapKind::AllocationSize
    } else if function.starts_with("@tz.unicode.") {
        TrapKind::BoundsCheck
    } else {
        TrapKind::NumericRuntime
    }
}

#[derive(Default)]
struct Function {
    calls: BTreeSet<String>,
    indirect: bool,
    kinds: BTreeSet<TrapKind>,
}

/// How the sites of a program are numbered. A site is `1 + n * kinds + kind` for the location `n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrapNumbering {
    /// `n` counts the distinct locations in the order that they first appear in the whole program.
    Dense,
    /// `n` is a number that the path of the source file and the position inside it give (PB07 Phase 2), so that an
    /// edit in one file does not renumber the sites of another, and the report is one function for each module that
    /// has sites, with one that dispatches on the module.
    Stable,
}

/// The most files that a stable numbering gives sites to, and the most locations in each of them. A program with more
/// is numbered densely (and built from one unit). The files are as many as keep every number a positive `i32`: the
/// wasm32 export `tsuzuri_trap_site` returns one, which the host compares with the side table as JavaScript reads it.
const STABLE_LOCATIONS: u64 = 1 << 14;
const STABLE_SOURCES: u64 = i32::MAX as u64 / (TrapKind::ALL.len() as u64 * STABLE_LOCATIONS);
/// How many site numbers each file owns.
const STABLE_SPAN: u32 = (TrapKind::ALL.len() as u32) * (STABLE_LOCATIONS as u32);

fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash ^ (hash >> 32)
}

/// The base of every location of a stable numbering, and the file that owns each block of numbers.
struct Assignment {
    bases: BTreeMap<(usize, usize, usize), u32>,
    owners: BTreeMap<u32, usize>,
}

/// Gives every location a base: its file takes the block of numbers that the hash of its path names (the next free one
/// when two paths name the same, in the order of the paths), and the location the place in the block that the hash of
/// its position names (the next free one, in the order of the positions). The numbers of a file then depend on
/// the paths of the other files and on its own positions, and on nothing else. The `fallback` location, which the
/// runtime's traps report, has the first place of its file whatever its position: an edit of the entry function
/// must not change the code of the runtime.
fn assign_stable(
    locations: &BTreeSet<(usize, usize, usize)>,
    sources: &[TrapSource<'_>],
    fallback: (usize, usize, usize),
) -> Option<Assignment> {
    let mut by_source: BTreeMap<usize, BTreeSet<(usize, usize)>> = BTreeMap::new();
    for &(source, start, end) in locations {
        by_source.entry(source).or_default().insert((start, end));
    }
    if by_source.len() as u64 > STABLE_SOURCES {
        return None;
    }
    let mut order: Vec<(&str, usize)> = by_source
        .keys()
        .map(|&index| (sources.get(index).map_or("", |source| source.path), index))
        .collect();
    order.sort_unstable();
    let mut taken = BTreeSet::new();
    let mut assignment = Assignment {
        bases: BTreeMap::new(),
        owners: BTreeMap::new(),
    };
    for (path, index) in order {
        let mut block = fnv(path.bytes()) % STABLE_SOURCES;
        while !taken.insert(block) {
            block = (block + 1) % STABLE_SOURCES;
        }
        assignment.owners.insert(block as u32, index);
        let spans = &by_source[&index];
        if spans.len() as u64 > STABLE_LOCATIONS {
            return None;
        }
        let mut used = BTreeSet::new();
        if fallback.0 == index && spans.contains(&(fallback.1, fallback.2)) {
            used.insert(0);
        }
        for &(start, end) in spans {
            let place = if (index, start, end) == fallback {
                0
            } else {
                let mut place = fnv((start as u64)
                    .to_le_bytes()
                    .into_iter()
                    .chain((end as u64).to_le_bytes()))
                    % STABLE_LOCATIONS;
                while !used.insert(place) {
                    place = (place + 1) % STABLE_LOCATIONS;
                }
                place
            };
            let base = 1 + TrapKind::ALL.len() as u64 * (block * STABLE_LOCATIONS + place);
            assignment
                .bases
                .insert((index, start, end), u32::try_from(base).ok()?);
        }
    }
    Some(assignment)
}

enum SiteNumbers {
    Dense,
    /// The first pass of a stable numbering: it only notes the locations.
    Collecting(BTreeSet<(usize, usize, usize)>),
    Stable(Assignment),
}

struct Sites {
    numbers: SiteNumbers,
    bases: BTreeMap<(usize, usize, usize), u32>,
    sites: BTreeMap<u32, TrapSite>,
}

impl Sites {
    fn new(numbers: SiteNumbers) -> Self {
        Self {
            numbers,
            bases: BTreeMap::new(),
            sites: BTreeMap::new(),
        }
    }

    fn base(&mut self, span: Span, kinds: &BTreeSet<TrapKind>) -> Result<u32, Diagnostic> {
        let key = (span.source.unwrap_or(0), span.start, span.end);
        let base = match &mut self.numbers {
            SiteNumbers::Collecting(locations) => {
                locations.insert(key);
                return Ok(0);
            }
            SiteNumbers::Stable(assignment) => *assignment
                .bases
                .get(&key)
                .expect("the first pass of a stable numbering saw every location"),
            SiteNumbers::Dense => {
                let next = u32::try_from(self.bases.len())
                    .ok()
                    .and_then(|count| count.checked_mul(TrapKind::ALL.len() as u32))
                    .and_then(|base| base.checked_add(1))
                    .ok_or_else(|| {
                        Diagnostic::of(
                            DiagnosticKind::TooManyTrapLocations,
                            "too many trap locations",
                            span,
                        )
                    })?;
                *self.bases.entry(key).or_insert(next)
            }
        };
        for kind in kinds {
            let id = base.checked_add(*kind as u32).ok_or_else(|| {
                Diagnostic::of(
                    DiagnosticKind::TooManyTrapLocations,
                    "too many trap locations",
                    span,
                )
            })?;
            self.sites.entry(id).or_insert(TrapSite {
                id,
                kind: *kind,
                span,
            });
        }
        Ok(base)
    }
}

/// The lines of `ir`. A part that is appended right behind a function without a line break of its own (`}define ...`)
/// shares the line of that function's closing brace. LLVM reads it, but the instrumentation works line by line: it
/// would take the function for the part of the one before it. The brace and the rest are the two lines that they are.
/// The runtime parts end with a newline since TZ15, so the emitter makes no such line; the split stays as a guard for
/// IR that is joined in another way.
fn ir_lines(ir: &str) -> impl Iterator<Item = &str> {
    ir.lines()
        .flat_map(|line| match line.strip_prefix('}') {
            Some(rest) if !rest.is_empty() => [Some("}"), Some(rest)],
            _ => [Some(line), None],
        })
        .flatten()
}

/// How [`instrument_with`] reports a trap.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct InstrumentOptions {
    /// A WebAssembly module: the report keeps the site for the host instead of writing a message.
    pub wasm: bool,
    /// Inside a trap boundary or a failure domain the report returns to it (`tsuzuri_trap_raise`).
    pub raise: bool,
    /// B10: a native executable whose report also writes the chain of frames (`src/runtime/backtrace.c`) when
    /// `TSUZURI_TRAP_REPORT` names a file. The caller gives every function a frame pointer
    /// ([`with_frame_pointers`]) after its last pass that adds functions.
    pub backtrace: bool,
}

pub(super) fn instrument_numbered(
    ir: String,
    module: &CheckedModule,
    marks: Marks,
    sources: &[TrapSource<'_>],
    wasm: bool,
    raise: bool,
    numbering: TrapNumbering,
) -> Result<EmitOutput, Diagnostic> {
    instrument_with(
        ir,
        module,
        marks,
        sources,
        InstrumentOptions {
            wasm,
            raise,
            backtrace: false,
        },
        numbering,
    )
}

/// The declaration of the crash report of `src/runtime/backtrace.c`, which the driver links when an executable's IR
/// has it.
pub(crate) const BACKTRACE_DECLARATION: &str = "declare void @tsuzuri_trap_backtrace(i32)";

/// The report's first line, and the same line of a report that writes the frames too: `noinline` keeps the call
/// that the chain of frames starts from.
const REPORT_HEAD: &str = "define internal void @tz.trap.report(i32 %site) cold nounwind {\n";
const BACKTRACE_HEAD: &str =
    "define internal void @tz.trap.report(i32 %site) cold nounwind noinline {\n";

/// `"frame-pointer"="all"` on every function that `ir` defines (B10): the only form of the request that a Clang
/// compile of IR follows, which lets `src/runtime/backtrace.c` walk the chain of frame records. It goes before the
/// debug location, or else before the body's brace.
pub(super) fn with_frame_pointers(ir: &str) -> String {
    with_function_attribute(ir, " \"frame-pointer\"=\"all\"")
}

/// W07: adds `uwtable` to every function that Windows IR defines so COFF `.pdata`/`.xdata` unwind
/// entries are emitted for debuggers, WER crash dumps, and future Windows trap boundaries (W35).
pub fn with_unwind_tables(ir: &str) -> String {
    with_function_attribute(ir, " uwtable")
}

fn with_function_attribute(ir: &str, attribute: &str) -> String {
    let mut output = String::with_capacity(ir.len() + ir.len() / 16);
    for line in ir.split_inclusive('\n') {
        let start = if line.starts_with("define ") {
            Some(0)
        } else if line.starts_with("}define ") {
            Some(1)
        } else {
            None
        };
        let index = start.and_then(|start| {
            let after_params =
                callable(&line[start..], true).map_or(start, |call| start + call.close + 1);
            let rest = &line[after_params..];
            [
                rest.find(" section \""),
                rest.find(" comdat"),
                rest.find(" align "),
                // M05: a boundary's helper has a personality, which LLVM reads after them.
                rest.find(" personality "),
                rest.find(" !dbg "),
            ]
            .into_iter()
            .flatten()
            .min()
            .or_else(|| rest.rfind(" {"))
            .map(|index| after_params + index)
        });
        match (start, index) {
            (Some(start), Some(index)) if !line[start..index].contains(attribute) => {
                output.push_str(&line[..index]);
                output.push_str(attribute);
                output.push_str(&line[index..]);
            }
            _ => output.push_str(line),
        }
    }
    output
}

pub(super) fn instrument_with(
    ir: String,
    module: &CheckedModule,
    marks: Marks,
    sources: &[TrapSource<'_>],
    options: InstrumentOptions,
    numbering: TrapNumbering,
) -> Result<EmitOutput, Diagnostic> {
    let InstrumentOptions {
        wasm,
        raise,
        backtrace,
    } = options;
    debug_assert!(
        !(wasm && backtrace),
        "a WebAssembly module has no crash report"
    );
    // A runner of tests or benches with failure domains (B10) has no source map: a site's text is its reason.
    if sources.is_empty() && !raise {
        return Err(Diagnostic::of(
            DiagnosticKind::TrapInfoWithoutSourceMap,
            "trap information requires a source map",
            Span::default(),
        ));
    }
    let mut functions: BTreeMap<String, Function> = BTreeMap::new();
    let mut current = None;
    for raw in ir_lines(&ir) {
        let (line, marker) = marked(raw, &marks);
        if line.starts_with("define ") {
            if let Some(call) = callable(line, true) {
                functions.entry(call.name.into()).or_default();
                current = Some(call.name.to_owned());
            }
        } else if line == "}" {
            current = None;
        } else if let (Some(function), Some(call)) = (&current, callable(line, false)) {
            let entry = functions.get_mut(function).unwrap();
            if call.name == "@llvm.trap" {
                if function != "@tz.callback.after_main" && function != "@tz.objc.register_classes"
                {
                    entry.kinds.insert(
                        marker
                            .and_then(|(_, kind)| kind)
                            .unwrap_or_else(|| runtime_kind(function)),
                    );
                }
            } else if call.name.starts_with('%') {
                entry.indirect = true;
            } else {
                entry.calls.insert(call.name.into());
            }
        }
    }
    let kinds: BTreeSet<_> = functions
        .values()
        .flat_map(|function| function.kinds.iter().copied())
        .collect();
    for function in functions.values_mut().filter(|function| function.indirect) {
        function.kinds.extend(&kinds);
    }
    loop {
        let updates: Vec<_> = functions
            .iter()
            .map(|(name, function)| {
                let inherited: BTreeSet<_> = function
                    .calls
                    .iter()
                    .filter_map(|callee| functions.get(callee))
                    .flat_map(|callee| callee.kinds.iter().copied())
                    .collect();
                (name.clone(), inherited)
            })
            .collect();
        let mut changed = false;
        for (name, inherited) in updates {
            let function = functions.get_mut(&name).unwrap();
            let previous = function.kinds.len();
            function.kinds.extend(inherited);
            changed |= function.kinds.len() != previous;
        }
        if !changed {
            break;
        }
    }
    let mut external: BTreeSet<_> = module
        .functions
        .iter()
        .filter(|function| function.exported)
        .map(|function| format!("@tz_{}", function.name))
        .collect();
    external.extend(
        [
            "@main",
            "@tsuzuri_main",
            "@tsuzuri_arguments",
            "@tsuzuri_test_count",
            "@tsuzuri_test_run",
            "@tsuzuri_task_parallel",
            "@tsuzuri_task_parallel_waiting",
            "@tsuzuri_task_parallel_worker",
            "@tsuzuri_task_parallel_worker_waiting",
            "@tsuzuri_mutex_lock",
            "@tsuzuri_mutex_unlock",
            "@tsuzuri_mutex_parallel_ok",
            "@tsuzuri_alloc",
            "@tsuzuri_free",
        ]
        .into_iter()
        .map(str::to_owned),
    );
    // TZ05: a program with timers hands `@tz.free` to the runtime, which frees a channel's block with
    // it as `void (*)(void *)`; every other program keeps its instrumented `@tz.free`.
    let free_handed = ir.contains("ptr @tz.free,") || ir.contains("ptr @tz.free)");
    let alloc_handed = ir.contains("ptr @tz.alloc,") || ir.contains("ptr @tz.alloc)");
    let managed: BTreeSet<_> = functions
        .keys()
        .filter(|name| {
            !external.contains(*name)
                && !name.starts_with("@__")
                && !name.starts_with("@tz.parallel.chunk.")
                && !name.starts_with("@tz.waits.")
                && !name.starts_with("@tz.domain.thunk.")
                // TZ02: the tzroutine runtime calls these as `void (*)(void *)`.
                && !name.starts_with("@tz.tzroutine.start.")
                && name.as_str() != "@tz.tzroutine.owned"
                // TZ05, TZ06 and W23: timers, WaitGroup.go and Anchor call these too.
                && name.as_str() != "@tz.tzroutine.owned.drop"
                && !name.starts_with("@tz.waitgroup.go")
                && !name.starts_with("@tz.anchor.drop.")
                // E12/NS01: host C and WASM callers invoke `@tz.callback.*` directly without `%tz.context`.
                && !name.starts_with("@tz.callback.")
                // W26: COM vtable thunks and IUnknown helpers are invoked by OS/C hosts without `%tz.context`.
                && !name.starts_with("@tz.com.")
                // M03: dyld invokes `@tz.objc.register_classes` via `@llvm.global_ctors` without `%tz.context`.
                && name.as_str() != "@tz.objc.register_classes"
                && !(alloc_handed && name.as_str() == "@tz.alloc")
                && !(free_handed && name.as_str() == "@tz.free")
        })
        .cloned()
        .collect();
    let fallback = module
        .entry
        .map(|id| module.functions[id].body.span)
        .or(marks.fallback)
        .or_else(|| module.functions.first().map(|function| function.span))
        .unwrap_or_default();
    let stable = numbering == TrapNumbering::Stable;
    // The text with the sites of `sites` in it. A stable numbering reads the program twice: the first pass notes the
    // locations, which decide the numbers, and the second writes them.
    let rewrite = |sites: &mut Sites| -> Result<String, Diagnostic> {
        let mut output = String::with_capacity(ir.len());
        let mut function = String::new();
        let mut sequence = 0usize;
        for raw in ir_lines(&ir) {
            let (line, marker) = marked(raw, &marks);
            if line.starts_with('!')
                && line
                    .split_once(" = ")
                    .and_then(|(id, _)| id.strip_prefix('!')?.parse::<usize>().ok())
                    .is_some_and(|id| marks.instructions.contains_key(&id))
            {
                continue;
            }
            if line.starts_with("define ") {
                // A local name only has to differ inside its function, and a count of the whole program would
                // change in every function after an edit.
                if stable {
                    sequence = 0;
                }
                if let Some(call) = callable(line, true) {
                    function = call.name.into();
                    if managed.contains(call.name) {
                        let _ = writeln!(output, "{}", append_context(line, &call, "%tz.context"));
                        continue;
                    }
                }
            } else if line == "}" {
                function.clear();
            }
            if let Some(call) = callable(line, false) {
                let source = marks.sources.get(&function);
                let inherited =
                    managed.contains(&function) && source.is_none_or(|(_, inherited)| *inherited);
                let span = marker
                    .map(|(span, _)| span)
                    .or_else(|| source.map(|(span, _)| *span))
                    .unwrap_or(fallback);
                if call.name == "@llvm.trap"
                    && function != "@tz.callback.after_main"
                    && function != "@tz.objc.register_classes"
                {
                    let kind = marker
                        .and_then(|(_, kind)| kind)
                        .unwrap_or_else(|| runtime_kind(&function));
                    let site = if inherited {
                        let value = format!("%tz.trap.{sequence}");
                        sequence += 1;
                        let _ =
                            writeln!(output, "  {value} = add i32 %tz.context, {}", kind as u32);
                        value
                    } else {
                        (sites.base(span, &BTreeSet::from([kind]))? + kind as u32).to_string()
                    };
                    let _ = writeln!(output, "  call void @tz.trap.report(i32 {site})");
                } else if managed.contains(call.name)
                    || call.name.starts_with('%')
                        && function != "@tsuzuri_task_parallel"
                        && function != "@tsuzuri_task_parallel_worker"
                {
                    let context = if inherited {
                        "%tz.context".into()
                    } else {
                        sites
                            .base(
                                span,
                                functions
                                    .get(call.name)
                                    .map_or(&kinds, |function| &function.kinds),
                            )?
                            .to_string()
                    };
                    let _ = writeln!(output, "{}", append_context(line, &call, &context));
                    continue;
                }
            }
            output.push_str(line);
            output.push('\n');
        }
        Ok(output)
    };
    let assignment = if stable {
        let mut collecting = Sites::new(SiteNumbers::Collecting(BTreeSet::new()));
        rewrite(&mut collecting)?;
        let SiteNumbers::Collecting(locations) = collecting.numbers else {
            unreachable!("the first pass collects");
        };
        assign_stable(
            &locations,
            sources,
            (fallback.source.unwrap_or(0), fallback.start, fallback.end),
        )
    } else {
        None
    };
    // A program with more files or locations than a stable numbering holds is numbered densely.
    let stable = assignment.is_some();
    let owners = assignment
        .as_ref()
        .map(|assignment| assignment.owners.clone());
    let mut sites = Sites::new(match assignment {
        Some(assignment) => SiteNumbers::Stable(assignment),
        None => SiteNumbers::Dense,
    });
    let mut output = rewrite(&mut sites)?;
    let trap_sites: Vec<_> = sites.sites.into_values().collect();
    if wasm {
        output.push_str("\n@tz.trap.latest = internal global i32 0\ndefine internal void @tz.trap.report(i32 %site) cold nounwind {\nentry:\n  store volatile i32 %site, ptr @tz.trap.latest\n  ret void\n}\ndefine i32 @tsuzuri_trap_site() {\nentry:\n  %site = load volatile i32, ptr @tz.trap.latest\n  ret i32 %site\n}\n");
        crate::trap::side_table(&trap_sites, sources)?;
    } else if stable && !raise {
        if !output.contains("declare i64 @write(") {
            output.push_str("\ndeclare i64 @write(i32, ptr, i64)\n");
        }
        // The report of a file is a function of its own, which goes with the file's other functions, and the
        // report that the code calls picks the file's function by the block of numbers the site is in.
        let file_modules = source_modules(module);
        let owners = owners.expect("a stable numbering has its blocks");
        let mut blocks: BTreeMap<u32, Vec<&TrapSite>> = BTreeMap::new();
        for site in &trap_sites {
            blocks
                .entry((site.id - 1) / STABLE_SPAN)
                .or_default()
                .push(site);
        }
        let mut names = BTreeMap::new();
        for (block, group) in &blocks {
            let name = match file_modules.get(&owners[block]) {
                Some(module) => module.clone(),
                None => format!("s{block:x}"),
            };
            for site in group {
                let text = format!("{}\n", site.message(sources)?);
                let bytes = text
                    .bytes()
                    .map(|byte| format!("\\{byte:02X}"))
                    .collect::<String>();
                let _ = writeln!(
                    output,
                    "@tz.trap.message.{} = private unnamed_addr constant [{} x i8] c\"{bytes}\"",
                    site.id,
                    text.len()
                );
            }
            let _ = write!(
                output,
                "define internal void @tz.trap.report.{name}(i32 %site) cold nounwind {{\nentry:\n  switch i32 %site, label %done [\n"
            );
            for site in group {
                let _ = writeln!(output, "    i32 {}, label %site{}", site.id, site.id);
            }
            output.push_str("  ]\n");
            for site in group {
                let length = site.message(sources)?.len() + 1;
                let _ = writeln!(
                    output,
                    "site{}:\n  call void @tz.trap.write(ptr @tz.trap.message.{}, i64 {length})\n  br label %done",
                    site.id, site.id
                );
            }
            output.push_str("done:\n  ret void\n}\n");
            names.insert(*block, name);
        }
        output.push_str(if backtrace {
            BACKTRACE_HEAD
        } else {
            REPORT_HEAD
        });
        let _ = write!(
            output,
            "entry:\n  %offset = sub i32 %site, 1\n  %block = udiv i32 %offset, {STABLE_SPAN}\n  switch i32 %block, label %done [\n"
        );
        for block in names.keys() {
            let _ = writeln!(output, "    i32 {block}, label %block{block}");
        }
        output.push_str("  ]\n");
        for (block, name) in &names {
            let _ = writeln!(
                output,
                "block{block}:\n  call void @tz.trap.report.{name}(i32 %site)\n  br label %done"
            );
        }
        output.push_str(report_done(backtrace));
        if !output.contains("define internal void @tz.trap.write(") {
            output.push_str(TRAP_WRITE);
        }
    } else {
        if !output.contains("declare i64 @write(") {
            output.push_str("\ndeclare i64 @write(i32, ptr, i64)\n");
        }
        for site in &trap_sites {
            let text = format!("{}\n", site_message(site, sources)?);
            let bytes = text
                .bytes()
                .map(|byte| format!("\\{byte:02X}"))
                .collect::<String>();
            let _ = writeln!(
                output,
                "@tz.trap.message.{} = private unnamed_addr constant [{} x i8] c\"{bytes}\"",
                site.id,
                text.len()
            );
        }
        // Sites are `1 + n * kinds + kind`; inside a trap boundary the report returns to the host.
        let boundary = if raise {
            output.push_str("declare void @tsuzuri_trap_raise(i32, i32)\n");
            format!(
                "  %offset = sub i32 %site, 1\n  %kind = urem i32 %offset, {}\n  call void @tsuzuri_trap_raise(i32 %site, i32 %kind)\n",
                TrapKind::ALL.len()
            )
        } else {
            String::new()
        };
        output.push_str(if backtrace {
            BACKTRACE_HEAD
        } else {
            REPORT_HEAD
        });
        let _ = write!(
            output,
            "entry:\n{boundary}  switch i32 %site, label %done [\n"
        );
        for site in &trap_sites {
            let _ = writeln!(output, "    i32 {}, label %site{}", site.id, site.id);
        }
        output.push_str("  ]\n");
        for site in &trap_sites {
            let length = site_message(site, sources)?.len() + 1;
            let _ = writeln!(
                output,
                "site{}:\n  call void @tz.trap.write(ptr @tz.trap.message.{}, i64 {length})\n  br label %done",
                site.id, site.id
            );
        }
        output.push_str(report_done(backtrace));
        if !output.contains("define internal void @tz.trap.write(") {
            output.push_str(TRAP_WRITE);
        }
    }
    // B10: `Domain.__message` reads the text of a site from a table that only a program that asks for it has.
    if output.contains("call ptr @tz.trap.text(") {
        output.push_str(&text_table(&trap_sites, sources));
    }
    if backtrace {
        output.push_str(BACKTRACE_DECLARATION);
        output.push('\n');
    }
    Ok(EmitOutput {
        ir: output,
        trap_sites,
        stable_sites: stable && !raise,
    })
}

/// The message that a site's report writes; without a source map (a runner with failure domains), its reason.
fn site_message(site: &TrapSite, sources: &[TrapSource<'_>]) -> Result<String, Diagnostic> {
    if sources.is_empty() {
        Ok(format!("trap: {}", site.kind.description()))
    } else {
        site.message(sources)
    }
}

/// `@tz.trap.text(i32 site, ptr length) -> ptr`: the text of each site (`TrapSite::text`) and its length in bytes,
/// or null and 0 for a number that is no site (B10, `Domain.__message`).
fn text_table(sites: &[TrapSite], sources: &[TrapSource<'_>]) -> String {
    let mut output = String::new();
    for site in sites {
        let text = site.text(sources);
        let bytes = text
            .bytes()
            .map(|byte| format!("\\{byte:02X}"))
            .collect::<String>();
        let _ = writeln!(
            output,
            "@tz.trap.text.{} = private unnamed_addr constant [{} x i8] c\"{bytes}\"",
            site.id,
            text.len()
        );
    }
    output.push_str(
        "define internal ptr @tz.trap.text(i32 %site, ptr %length) cold nounwind {\nentry:\n  switch i32 %site, label %none [\n",
    );
    for site in sites {
        let _ = writeln!(output, "    i32 {}, label %text{}", site.id, site.id);
    }
    output.push_str("  ]\n");
    for site in sites {
        let _ = writeln!(
            output,
            "text{}:\n  store i64 {}, ptr %length\n  ret ptr @tz.trap.text.{}",
            site.id,
            site.text(sources).len(),
            site.id
        );
    }
    output.push_str("none:\n  store i64 0, ptr %length\n  ret ptr null\n}\n");
    output
}

/// The end of `@tz.trap.report`: with a crash report, the frames are written after the site's message.
fn report_done(backtrace: bool) -> &'static str {
    if backtrace {
        "done:\n  notail call void @tsuzuri_trap_backtrace(i32 %site)\n  ret void\n}\n"
    } else {
        "done:\n  ret void\n}\n"
    }
}

/// The function that writes a site's message to the standard error, one `write` after another.
pub(crate) const TRAP_WRITE: &str = "define internal void @tz.trap.write(ptr %data, i64 %length) cold nounwind {\nentry:\n  br label %loop\nloop:\n  %offset = phi i64 [0, %entry], [%next, %advance]\n  %done = icmp eq i64 %offset, %length\n  br i1 %done, label %exit, label %write\nwrite:\n  %pointer = getelementptr inbounds i8, ptr %data, i64 %offset\n  %remaining = sub i64 %length, %offset\n  %written = call i64 @write(i32 2, ptr %pointer, i64 %remaining)\n  %progress = icmp sgt i64 %written, 0\n  br i1 %progress, label %advance, label %exit\nadvance:\n  %next = add i64 %offset, %written\n  br label %loop\nexit:\n  ret void\n}\n";

/// M19: the replacement for `TRAP_WRITE` in an executable for an Apple target. It asks the runtime
/// (`src/runtime/oslog-darwin.c`) first: when standard error is closed or `/dev/null`, the message goes to
/// unified logging; otherwise the loop of `TRAP_WRITE` writes the same bytes as before.
pub(crate) const TRAP_WRITE_DARWIN: &str = concat!(
    "define internal void @tz.trap.write(ptr %data, i64 %length) cold nounwind {\n",
    "entry:\n",
    "  %choice = call i32 @tsuzuri_report_to_log()\n",
    "  %to_log = icmp ne i32 %choice, 0\n",
    "  br i1 %to_log, label %log, label %loop\n",
    "log:\n",
    "  call void @tsuzuri_report_log(i32 0, ptr %data, i64 %length)\n",
    "  ret void\n",
    "loop:\n",
    "  %offset = phi i64 [0, %entry], [%next, %advance]\n",
    "  %done = icmp eq i64 %offset, %length\n",
    "  br i1 %done, label %exit, label %write\n",
    "write:\n",
    "  %pointer = getelementptr inbounds i8, ptr %data, i64 %offset\n",
    "  %remaining = sub i64 %length, %offset\n",
    "  %written = call i64 @write(i32 2, ptr %pointer, i64 %remaining)\n",
    "  %progress = icmp sgt i64 %written, 0\n",
    "  br i1 %progress, label %advance, label %exit\n",
    "advance:\n",
    "  %next = add i64 %offset, %written\n",
    "  br label %loop\n",
    "exit:\n",
    "  ret void\n",
    "}\n",
);

/// M19: the runtime functions that `TRAP_WRITE_DARWIN` calls, one declaration a line.
pub(crate) const DARWIN_REPORT_DECLARATIONS: [&str; 2] = [
    "declare i32 @tsuzuri_report_to_log()",
    "declare void @tsuzuri_report_log(i32, ptr, i64)",
];

/// W04: the Windows replacement for `TRAP_WRITE`. Writes directly to the OS standard-error handle
/// (`STD_ERROR_HANDLE` = -12) without touching CRT file descriptors, and falls back to sending the
/// whole message to `OutputDebugStringW` when the handle is missing or a write fails.
pub(crate) const TRAP_WRITE_WINDOWS: &str = "define internal void @tz.trap.write(ptr %data, i64 %length) cold nounwind {\n\
entry:\n\
  %written = alloca i32, align 4\n\
  %handle = call ptr @GetStdHandle(i32 -12)\n\
  %is_null = icmp eq ptr %handle, null\n\
  %invalid = inttoptr i64 -1 to ptr\n\
  %is_invalid = icmp eq ptr %handle, %invalid\n\
  %bad_handle = or i1 %is_null, %is_invalid\n\
  br i1 %bad_handle, label %debugger, label %loop\n\
loop:\n\
  %offset = phi i64 [0, %entry], [%next, %advance]\n\
  %done = icmp eq i64 %offset, %length\n\
  br i1 %done, label %exit, label %write\n\
write:\n\
  %pointer = getelementptr inbounds i8, ptr %data, i64 %offset\n\
  %remaining = sub i64 %length, %offset\n\
  %large = icmp ugt i64 %remaining, 1073741824\n\
  %chunk64 = select i1 %large, i64 1073741824, i64 %remaining\n\
  %chunk = trunc i64 %chunk64 to i32\n\
  store i32 0, ptr %written, align 4\n\
  %ok = call i32 @WriteFile(ptr %handle, ptr %pointer, i32 %chunk, ptr %written, ptr null)\n\
  %succeeded = icmp ne i32 %ok, 0\n\
  %count = load i32, ptr %written, align 4\n\
  %positive = icmp sgt i32 %count, 0\n\
  %progress = and i1 %succeeded, %positive\n\
  br i1 %progress, label %advance, label %debugger\n\
advance:\n\
  %step = zext i32 %count to i64\n\
  %next = add i64 %offset, %step\n\
  br label %loop\n\
debugger:\n\
  call void @tz.debugger.write(ptr %data, i64 %length)\n\
  br label %exit\n\
exit:\n\
  ret void\n\
}\n";

/// W04: sends UTF-8 bytes to `OutputDebugStringW` in chunks of at most 255 bytes without splitting
/// UTF-8 continuation sequences, using only 512 bytes of stack.
pub(crate) const DEBUGGER_WRITE: &str = "define internal void @tz.debugger.write(ptr %data, i64 %length) cold nounwind {\n\
entry:\n\
  %wide = alloca [256 x i16], align 2\n\
  br label %loop\n\
loop:\n\
  %offset = phi i64 [0, %entry], [%next, %emit]\n\
  %done = icmp uge i64 %offset, %length\n\
  br i1 %done, label %exit, label %piece\n\
piece:\n\
  %pointer = getelementptr inbounds i8, ptr %data, i64 %offset\n\
  %remaining = sub i64 %length, %offset\n\
  %fits = icmp ule i64 %remaining, 255\n\
  br i1 %fits, label %emit_all, label %back_entry\n\
emit_all:\n\
  br label %emit\n\
back_entry:\n\
  br label %back\n\
back:\n\
  %cut = phi i64 [255, %back_entry], [%prev, %back_step]\n\
  %at_zero = icmp eq i64 %cut, 0\n\
  br i1 %at_zero, label %cut_fallback, label %check_cont\n\
cut_fallback:\n\
  br label %emit\n\
check_cont:\n\
  %byte_ptr = getelementptr inbounds i8, ptr %pointer, i64 %cut\n\
  %byte = load i8, ptr %byte_ptr, align 1\n\
  %masked = and i8 %byte, -64\n\
  %is_cont = icmp eq i8 %masked, -128\n\
  br i1 %is_cont, label %back_step, label %cut_ready\n\
back_step:\n\
  %prev = sub i64 %cut, 1\n\
  br label %back\n\
cut_ready:\n\
  br label %emit\n\
emit:\n\
  %take = phi i64 [%remaining, %emit_all], [255, %cut_fallback], [%cut, %cut_ready]\n\
  %in_len = trunc i64 %take to i32\n\
  %wide_len = call i32 @MultiByteToWideChar(i32 65001, i32 0, ptr %pointer, i32 %in_len, ptr %wide, i32 255)\n\
  %pos = icmp sgt i32 %wide_len, 0\n\
  %safe_len = select i1 %pos, i32 %wide_len, i32 0\n\
  %term = getelementptr inbounds i16, ptr %wide, i32 %safe_len\n\
  store i16 0, ptr %term, align 2\n\
  call void @OutputDebugStringW(ptr %wide)\n\
  %next = add i64 %offset, %take\n\
  br label %loop\n\
exit:\n\
  ret void\n\
}\n";

/// W07: terminates the process via `RaiseFailFastException` with `STATUS_ILLEGAL_INSTRUCTION`
/// (`0xC000001D`) and `site` in `ExceptionInformation[0]`, bypassing SEH exception filters.
pub(crate) const TRAP_FAIL_WINDOWS: &str = "define internal void @tz.trap.fail(i32 %site) cold noreturn nounwind {\n\
entry:\n\
  %record = alloca [152 x i8], align 8\n\
  store [152 x i8] zeroinitializer, ptr %record, align 8\n\
  store i32 -1073741795, ptr %record, align 8\n\
  %flags = getelementptr inbounds i8, ptr %record, i64 4\n\
  store i32 1, ptr %flags, align 4\n\
  %nparams = getelementptr inbounds i8, ptr %record, i64 24\n\
  store i32 1, ptr %nparams, align 8\n\
  %info0 = getelementptr inbounds i8, ptr %record, i64 32\n\
  %site64 = zext i32 %site to i64\n\
  store i64 %site64, ptr %info0, align 8\n\
  call void @RaiseFailFastException(ptr %record, ptr null, i32 3)\n\
  unreachable\n\
}\n";

/// W07: first-chance vectored exception handler and `tsuzuri_trap_install` for Windows executables.
/// Promotes stack overflows (after writing `trap: stack overflow\n`) and trap instructions inside
/// the executable image (`ud2` on x86-64, `brk #0x1` on Arm64) to non-continuable fail-fast.
pub(crate) fn trap_veh_windows(aarch64: bool) -> String {
    let (trap_size, insn_check) = if aarch64 {
        (
            4,
            "  %insn = load i32, ptr %addr, align 1\n  %match = icmp eq i32 %insn, -736100320\n",
        )
    } else {
        (
            2,
            "  %insn = load i16, ptr %addr, align 1\n  %match = icmp eq i16 %insn, 2831\n",
        )
    };
    format!(
        "@__ImageBase = external dso_local global i8\n\
@tz.trap.overflow.msg = private unnamed_addr constant [21 x i8] c\"trap: stack overflow\\0A\"\n\
define internal i32 @tz.trap.veh(ptr %info) nounwind {{\n\
entry:\n\
  %rec = load ptr, ptr %info, align 8\n\
  %ctx_ptr = getelementptr inbounds i8, ptr %info, i64 8\n\
  %ctx = load ptr, ptr %ctx_ptr, align 8\n\
  %code = load i32, ptr %rec, align 4\n\
  %is_overflow = icmp eq i32 %code, -1073741571\n\
  br i1 %is_overflow, label %overflow, label %check_ud\n\
overflow:\n\
  call void @tz.trap.write(ptr @tz.trap.overflow.msg, i64 21)\n\
  call void @RaiseFailFastException(ptr %rec, ptr %ctx, i32 0)\n\
  ret i32 0\n\
check_ud:\n\
  %is_ud = icmp eq i32 %code, -1073741795\n\
  br i1 %is_ud, label %check_range, label %pass\n\
check_range:\n\
  %addr_ptr = getelementptr inbounds i8, ptr %rec, i64 16\n\
  %addr = load ptr, ptr %addr_ptr, align 8\n\
  %addr_int = ptrtoint ptr %addr to i64\n\
  %base_int = ptrtoint ptr @__ImageBase to i64\n\
  %above = icmp uge i64 %addr_int, %base_int\n\
  br i1 %above, label %check_end, label %pass\n\
check_end:\n\
  %lfanew_ptr = getelementptr inbounds i8, ptr @__ImageBase, i64 60\n\
  %lfanew = load i32, ptr %lfanew_ptr, align 1\n\
  %lfanew64 = sext i32 %lfanew to i64\n\
  %size_ptr = getelementptr inbounds i8, ptr @__ImageBase, i64 %lfanew64\n\
  %size_field = getelementptr inbounds i8, ptr %size_ptr, i64 80\n\
  %img_size = load i32, ptr %size_field, align 1\n\
  %img_size64 = zext i32 %img_size to i64\n\
  %rva = sub i64 %addr_int, %base_int\n\
  %end_rva = add i64 %rva, {trap_size}\n\
  %in_image = icmp ule i64 %end_rva, %img_size64\n\
  br i1 %in_image, label %check_insn, label %pass\n\
check_insn:\n\
{insn_check}  br i1 %match, label %fail_ud, label %pass\n\
fail_ud:\n\
  call void @RaiseFailFastException(ptr %rec, ptr %ctx, i32 0)\n\
  ret i32 0\n\
pass:\n\
  ret i32 0\n\
}}\n\
define void @tsuzuri_trap_install() nounwind {{\n\
entry:\n\
  %guarantee = alloca i32, align 4\n\
  store i32 65536, ptr %guarantee, align 4\n\
  %ok = call i32 @SetThreadStackGuarantee(ptr %guarantee)\n\
  %veh = call ptr @AddVectoredExceptionHandler(i32 1, ptr @tz.trap.veh)\n\
  ret void\n\
}}\n"
    )
}

/// W04 / W07: ensures `@tz.trap.write` (Windows handle/debugger writer), `@tz.debugger.write`, and
/// their Win32 declarations exist in `output` without duplicates.
pub(crate) fn ensure_windows_report_writer(output: &mut String) {
    if !output.contains("define internal void @tz.trap.write(") {
        output.push_str(TRAP_WRITE_WINDOWS);
    }
    if !output.contains("define internal void @tz.debugger.write(") {
        output.push_str(DEBUGGER_WRITE);
    }
    for declaration in [
        "declare ptr @GetStdHandle(i32)",
        "declare i32 @WriteFile(ptr, ptr, i32, ptr, ptr)",
        "declare void @OutputDebugStringW(ptr)",
        "declare i32 @MultiByteToWideChar(i32, i32, ptr, i32, ptr, i32)",
    ] {
        crate::llvm::push_declaration_if_missing(output, declaration);
    }
}

/// The module of each source file that has functions, by the index of the file.
fn source_modules(module: &CheckedModule) -> BTreeMap<usize, String> {
    let mut modules = BTreeMap::new();
    for function in &module.functions {
        if let Some(source) = function.span.source
            && !function.module.starts_with('$')
        {
            modules
                .entry(source)
                .or_insert_with(|| function.module.clone());
        }
    }
    modules
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runtime pieces end with a newline (TZ15), so no emitted program has a function on the line of another
    /// one's closing brace; the line passes still read such IR, which a hand-joined or external text can have.
    #[test]
    fn a_definition_after_a_closing_brace_is_a_line_of_its_own() {
        let ir = "define void @a() {\nentry:\n  ret void\n}define void @b() !dbg !7 {\nentry:\n  ret void\n}; note\n\
                  define void @c() {\nentry:\n  ret void\n}\n";
        assert_eq!(
            ir_lines(ir).collect::<Vec<_>>(),
            [
                "define void @a() {",
                "entry:",
                "  ret void",
                "}",
                "define void @b() !dbg !7 {",
                "entry:",
                "  ret void",
                "}",
                "; note",
                "define void @c() {",
                "entry:",
                "  ret void",
                "}",
            ]
        );
        assert_eq!(
            with_frame_pointers(ir),
            "define void @a() \"frame-pointer\"=\"all\" {\nentry:\n  ret void\n\
             }define void @b() \"frame-pointer\"=\"all\" !dbg !7 {\nentry:\n  ret void\n}; note\n\
             define void @c() \"frame-pointer\"=\"all\" {\nentry:\n  ret void\n}\n"
        );
    }

    /// M05: an attribute goes before the personality of a boundary's helper, which LLVM reads
    /// after the attributes and the section.
    #[test]
    fn function_attributes_go_before_a_personality() {
        let ir = "define internal { i1, ptr } @tz.objc.boundary.0(ptr %a0) noinline nounwind personality ptr @__objc_personality_v0 {\nentry:\n  ret { i1, ptr } zeroinitializer\n}\n";
        assert!(with_frame_pointers(ir).starts_with(
            "define internal { i1, ptr } @tz.objc.boundary.0(ptr %a0) noinline nounwind \"frame-pointer\"=\"all\" personality ptr @__objc_personality_v0 {\n"
        ));
        assert!(with_unwind_tables(ir).starts_with(
            "define internal { i1, ptr } @tz.objc.boundary.0(ptr %a0) noinline nounwind uwtable personality ptr @__objc_personality_v0 {\n"
        ));
    }

    /// The last place of the last block gives the largest numbers of a stable numbering; with every kind they are
    /// still positive `i32` values, which the wasm32 export `tsuzuri_trap_site` returns.
    #[test]
    fn the_largest_stable_site_is_a_positive_i32() {
        let path = (0..)
            .map(|index| format!("dir{index}/Main.tz"))
            .find(|path| fnv(path.bytes()) % STABLE_SOURCES == STABLE_SOURCES - 1)
            .unwrap();
        let start = (0usize..)
            .find(|&start| {
                let end = start as u64 + 1;
                fnv((start as u64)
                    .to_le_bytes()
                    .into_iter()
                    .chain(end.to_le_bytes()))
                    % STABLE_LOCATIONS
                    == STABLE_LOCATIONS - 1
            })
            .unwrap();
        let sources = [TrapSource {
            path: &path,
            text: "",
        }];
        let location = (0, start, start + 1);
        let assignment = assign_stable(
            &BTreeSet::from([location]),
            &sources,
            (0, usize::MAX, usize::MAX),
        )
        .unwrap();
        let largest = assignment.bases[&location]
            + TrapKind::ALL.iter().map(|kind| *kind as u32).max().unwrap();
        assert_eq!(
            u64::from(largest),
            TrapKind::ALL.len() as u64 * STABLE_SOURCES * STABLE_LOCATIONS
        );
        assert!(i32::try_from(largest).is_ok(), "{largest}");
    }
}
