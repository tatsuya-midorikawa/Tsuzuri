//! Identical generated functions of one module (PB15). The codegen units of a `-O0` build merge them while they are
//! renamed (`plan`); a build that hands Clang one module at `-O1` and above kept every copy, and Clang optimized each.
//!
//! - A candidate is an `internal` or `private` function whose name holds a serial number (`tz.fn.$lambda.10`,
//!   `tz.fn.Map.put.$mono.3`, `tz.fn.$builtin.Vec.push.7`, `tz.specialized.4`, and their `tz.apply.`/`tz.env.`
//!   helpers). A function that the user named, a public wrapper, and a function whose address the host receives
//!   (`tz.callback.`, `tz.objc.`) are never merged.
//! - Two candidates are the same function when their names are equal but for the serial numbers, as the units name
//!   them (`without_serials`), and their texts are equal once every name is the canonical one: their own name, the
//!   names of the functions they call (callees first, a strongly connected component as a whole), the constants
//!   without a significant address by content, and the attribute groups and metadata nodes by content
//!   (`Builder::hash_text`, as the units compare them). Nothing in the language can tell such functions apart: a
//!   function value cannot be compared. The name is a part of it so that a trap backtrace, which prints
//!   `Set.locate` for `tz.fn.Set.locate.$mono.3`, never names a function of another name.
//! - The copy that is seen first stays where it is, the definitions of the others are removed, and every reference
//!   to them names the one that stays. An adapter `tz.apply.<symbol>.<index>` keeps the name of the function
//!   `tz.fn.<symbol>` that it calls, which is how the debugger finds the function of a function value.
//!
//! A text without two equal candidates is returned as it is (`None`), and so is a text that `parse` does not know.
//! The candidates are chosen from the functions alone, which the workers of the build read in pieces
//! (`functions`): the rest of the text (constants, declarations, attribute groups, metadata) is read only when two
//! candidates may be equal (PB30).

use std::collections::hash_map::Entry;
use std::ops::{ControlFlow, Range};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

use super::{
    Builder, Class, FastMap, FastSet, Function, Hashing, Naming, Parsed, Symbol, adapter_function,
    classify, entity_end, finalize_parsed, function_edges, line_end, next_line,
    parse_entities_into, parse_function, push_name, scan, scan_global, serial_free_parts,
    strongly_connected, without_serials,
};
use crate::cache::Sha256;

/// The bytes of text that make a piece of its own for a worker of [`functions`].
const PIECE_BYTES: usize = 1 << 18;

/// About the bytes of a generated function on average (380 to 560 in the texts of PB32): the tables of [`functions_in`]
/// hold one entry for this many bytes, and a table rounds that up to a power of two (by up to twice).
const FUNCTION_BYTES: usize = 512;

/// The functions of `text`, which starts at `offset` in the whole text, and the ranges (in the whole text) of its other
/// entities, found as [`parse_entities_into`] finds them: the same lines start a function or an entity, and the same
/// function and entity ends follow. `None` where that would fail.
fn piece_functions(text: &str, offset: usize) -> Option<(Vec<Function<'_>>, Vec<Range<usize>>)> {
    let mut functions = Vec::new();
    let mut entities = Vec::new();
    let mut cursor = 0;
    while cursor < text.len() {
        let end = line_end(text, cursor);
        let line = &text[cursor..end];
        if line.is_empty() || line.starts_with(';') {
            cursor = next_line(text, cursor);
            continue;
        }
        if line.starts_with("define ") {
            let (function, after) = parse_function(text, cursor, cursor).ok()?;
            functions.push(function);
            cursor = after;
            continue;
        }
        let end = entity_end(text, cursor)?;
        entities.push(offset + cursor..offset + end);
        cursor = if end >= text.len() {
            text.len()
        } else {
            end + 1
        };
    }
    Some((functions, entities))
}

/// The functions of a text, the ranges of its other entities, and the skeleton of each candidate (`key`).
type Piece<'a> = (Vec<Function<'a>>, Vec<Range<usize>>, Vec<Option<u64>>);

/// What [`functions`] finds. The functions stay in the pieces that read them: a text without equal candidates never
/// copies them into one table (PB32).
struct Functions<'a> {
    /// The functions of the text in its pieces, in the order of the text.
    pieces: Vec<Vec<Function<'a>>>,
    /// The number of the first function of each piece.
    firsts: Vec<usize>,
    /// The number of each function by its name.
    symbols: FastMap<&'a str, Symbol>,
    /// The other entities of the text, which [`complete`] reads.
    entities: Vec<Range<usize>>,
    /// The skeleton of each function that is a candidate.
    keys: Vec<Option<u64>>,
}

impl<'a> Functions<'a> {
    fn function(&self, id: usize) -> &Function<'a> {
        let piece = self.firsts.partition_point(|&first| first <= id) - 1;
        &self.pieces[piece][id - self.firsts[piece]]
    }

    /// The candidates whose skeleton another one has too (`copies`, the number of candidates by skeleton).
    fn shaped(&self, copies: &FastMap<u64, u32>) -> Vec<usize> {
        (0..self.keys.len())
            .filter(|&id| self.keys[id].is_some_and(|skeleton| copies[&skeleton] > 1))
            .collect()
    }

    /// The second key of a candidate (`callees`).
    fn callees(&self, id: usize) -> u64 {
        let seed = self.keys[id].expect("a candidate has a skeleton");
        callees(&self.symbols, self.function(id), seed, &self.keys)
    }

    /// The functions in one table, with their names, and the other entities.
    fn into_parsed(self) -> (Parsed<'a>, Vec<Range<usize>>) {
        let parsed = Parsed {
            functions: self.pieces.into_iter().flatten().collect(),
            symbols: self.symbols,
            ..Parsed::default()
        };
        (parsed, self.entities)
    }
}

/// What [`functions`] finds and the keys of its candidates.
struct Keyed<'a> {
    functions: Functions<'a>,
    /// The candidates whose skeleton another one has too, in the order of the text.
    shaped: Vec<usize>,
    /// The second key of each of `shaped`.
    refined: Vec<u64>,
}

/// What a worker of [`functions_in`] computes for one item: a piece, or the second keys of the candidates of a piece.
enum Work<'a> {
    Piece(Option<Piece<'a>>),
    Keys(Vec<u64>),
}

/// What the calling thread hands the workers once it has entered every piece (nothing when a piece failed), which a
/// worker waits for.
struct Entered<T> {
    value: OnceLock<Option<T>>,
    lock: Mutex<()>,
    opened: Condvar,
}

impl<T> Entered<T> {
    fn new() -> Self {
        Self {
            value: OnceLock::new(),
            lock: Mutex::new(()),
            opened: Condvar::new(),
        }
    }

    /// Sets the value, unless it is set, and wakes the workers that wait for it.
    fn open(&self, value: Option<T>) {
        let _ = self.value.set(value);
        let _lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.opened.notify_all();
    }

    fn wait(&self) -> Option<&T> {
        let mut lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(value) = self.value.get() {
                return value.as_ref();
            }
            lock = self
                .opened
                .wait(lock)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Opens [`Entered`] with nothing when the calling thread unwinds (a worker's panic that it passes on): the workers
/// that wait for it end, and the threads can be joined.
struct Release<'e, T>(&'e Entered<T>);

impl<T> Drop for Release<'_, T> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.open(None);
        }
    }
}

/// Counts the candidates of `keys` by skeleton.
fn count_copies(copies: &mut FastMap<u64, u32>, keys: &[Option<u64>]) {
    for &key in keys.iter().flatten() {
        *copies.entry(key).or_default() += 1;
    }
}

/// [`piece_functions`] with the skeleton of each candidate.
fn read_piece(text: &str, offset: usize) -> Option<Piece<'_>> {
    let (functions, entities) = piece_functions(text, offset)?;
    let keys = functions.iter().map(key).collect();
    Some((functions, entities, keys))
}

/// The functions of `ir` and their names, as [`super::parse`] finds them, the ranges of the other entities, which
/// [`complete`] reads, and the keys of the candidates; on the workers of the build when the text is long.
fn functions(ir: &str) -> Option<Keyed<'_>> {
    let workers = crate::parallel::active().workers(ir.len(), PIECE_BYTES);
    // Four pieces for each worker (each a quarter of the bytes that make a worker): a worker that reads a piece of long
    // candidates leaves the next pieces to the others, and the calling thread enters the functions of a piece while
    // the workers read the pieces after it.
    let pieces = if workers < 2 { 1 } else { workers * 4 };
    functions_in(ir, pieces, workers)
}

/// [`functions`] in up to `pieces` pieces that start at a line `define ` and end where the next one starts, on up to
/// `workers` workers. A piece ends where its last entity ends whenever the line that starts the next piece starts a
/// function. A line that is a part of an entity instead (a line of a function's body, or of a constant that goes on)
/// leaves that entity unfinished at the end of its piece, which fails, and the text is then read in one piece. When
/// every piece is read, the reading of the whole text passes the start of each piece where it starts, and so finds the
/// same functions.
///
/// The workers that read the pieces then compute the second keys, one item for the candidates of each piece, without
/// threads of their own: the items after the pieces wait until the calling thread has entered every piece (PB32).
/// Every piece is taken before those items, so every piece is read.
fn functions_in(ir: &str, pieces: usize, workers: usize) -> Option<Keyed<'_>> {
    let mut starts = vec![0];
    for piece in 1..pieces {
        // From the last start on, so that no part of the text is searched twice; a later target finds no line when
        // this one finds none.
        let mut target = (ir.len() / pieces * piece).max(starts[starts.len() - 1]);
        while !ir.is_char_boundary(target) {
            target += 1;
        }
        let Some(found) = ir[target..].find("\ndefine ") else {
            break;
        };
        starts.push(target + found + 1);
    }
    let bounds: Vec<Range<usize>> = starts
        .iter()
        .zip(starts.iter().skip(1).chain([&ir.len()]))
        .map(|(&start, &end)| start..end)
        .collect();
    let count = bounds.len();
    // About the functions of the text: a table that grows hashes its keys again, and one that is much larger than its
    // entries touches more memory.
    let mut symbols = FastMap::default();
    symbols.reserve(ir.len() / FUNCTION_BYTES);
    let mut copies: FastMap<u64, u32> = FastMap::default();
    copies.reserve(ir.len() / FUNCTION_BYTES);
    let mut building = Some(Functions {
        pieces: Vec::with_capacity(count),
        firsts: Vec::with_capacity(count),
        symbols,
        entities: Vec::new(),
        keys: Vec::new(),
    });
    let entered: Entered<(Functions<'_>, Vec<usize>)> = Entered::new();
    let mut refined = Vec::new();
    let mut complete = true;
    // The pieces come in the order of the text: a function's number is its place in the text, and the table gets the
    // names in that order. The calling thread enters them and counts the skeletons while the workers read on.
    crate::parallel::ordered_for_each(
        2 * count,
        workers,
        1,
        None,
        |item| {
            if item < count {
                return Work::Piece(read_piece(&ir[bounds[item].clone()], bounds[item].start));
            }
            let Some((functions, shaped)) = entered.wait() else {
                return Work::Keys(Vec::new());
            };
            let piece = item - count;
            let first = functions.firsts[piece];
            let end = functions
                .firsts
                .get(piece + 1)
                .copied()
                .unwrap_or(functions.keys.len());
            let ids = &shaped[shaped.partition_point(|&id| id < first)..];
            let ids = &ids[..ids.partition_point(|&id| id < end)];
            Work::Keys(ids.iter().map(|&id| functions.callees(id)).collect())
        },
        |item, work| {
            let _release = Release(&entered);
            match work.get() {
                Work::Piece(Some((functions, others, piece_keys))) => {
                    let found = building.as_mut().expect("the pieces come first");
                    let first = found.keys.len();
                    found.firsts.push(first);
                    for (offset, function) in functions.iter().enumerate() {
                        found
                            .symbols
                            .insert(function.name, Symbol::Function(first + offset));
                    }
                    found.pieces.push(functions);
                    found.entities.extend(others);
                    count_copies(&mut copies, &piece_keys);
                    found.keys.extend(piece_keys);
                    if item + 1 == count {
                        let found = building.take().expect("one last piece");
                        let shaped = found.shaped(&copies);
                        entered.open(Some((found, shaped)));
                    }
                    ControlFlow::Continue(())
                }
                Work::Piece(None) => {
                    complete = false;
                    entered.open(None);
                    ControlFlow::Break(())
                }
                Work::Keys(keys) => {
                    refined.extend(keys);
                    ControlFlow::Continue(())
                }
            }
        },
    );
    if complete {
        let (functions, shaped) = entered
            .value
            .into_inner()
            .flatten()
            .expect("every piece was entered");
        return Some(Keyed {
            functions,
            shaped,
            refined,
        });
    }
    let (functions, entities, keys) = read_piece(ir, 0)?;
    let mut found = Functions {
        pieces: Vec::new(),
        firsts: vec![0],
        symbols: FastMap::default(),
        entities,
        keys,
    };
    for (id, function) in functions.iter().enumerate() {
        found.symbols.insert(function.name, Symbol::Function(id));
    }
    found.pieces.push(functions);
    copies.clear();
    count_copies(&mut copies, &found.keys);
    let shaped = found.shaped(&copies);
    let refined = in_order(shaped.len(), |index| found.callees(shaped[index]));
    Some(Keyed {
        functions: found,
        shaped,
        refined,
    })
}

/// `parsed` from [`functions`] with the other `entities` of `ir` read: what [`super::parse`] gives, but for the
/// order in which the names entered the table, which a text that names one thing twice (and LLVM rejects) alone sees.
fn complete<'a>(
    ir: &'a str,
    mut parsed: Parsed<'a>,
    entities: &[Range<usize>],
) -> Option<Parsed<'a>> {
    for entity in entities {
        parse_entities_into(&ir[entity.clone()], &mut parsed).ok()?;
    }
    finalize_parsed(&mut parsed);
    Some(parsed)
}

/// The functions whose address a host may keep and compare (D2).
const HOST_ADDRESSED: [&str; 3] = ["tz.callback.", "tz.objc.", "tz.com."];

fn candidate(function: &Function<'_>, modules: &FastSet<&str>) -> bool {
    function.linkage.local
        && !HOST_ADDRESSED
            .iter()
            .any(|prefix| function.name.starts_with(prefix))
        && classify(function.name, modules) == Naming::Unstable
}

/// The first key of a candidate: its text without names (`skeleton`) from its name without serial numbers, which it
/// does not write. Equal candidates share both. The worker that reads a function computes it.
fn key(function: &Function<'_>) -> Option<u64> {
    candidate(function, &FastSet::default()).then(|| {
        let mut name = Stream::default();
        serial_free_parts(function.name, |part| name.push(part.as_bytes()));
        skeleton(name.finish(), function.text)
    })
}

/// A 64-bit key of the words it is given. Every bit of a word reaches the whole key before the next word is added:
/// in the hash of the tables (`Fx`), a difference in the last byte of one word and one in the first byte of the next
/// cancel often, and lambdas that differ in one constant met in one key.
#[derive(Clone, Copy, Default)]
struct Key(u64);

impl Key {
    fn word(&mut self, word: u64) {
        let mixed = (self.0 ^ word).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = mixed ^ (mixed >> 32);
    }

    fn bytes(&mut self, bytes: &[u8]) {
        let mut words = bytes.chunks_exact(8);
        for word in &mut words {
            self.word(u64::from_le_bytes(
                word.try_into().expect("a chunk of 8 bytes"),
            ));
        }
        let rest = words.remainder();
        let mut last = [0u8; 8];
        last[..rest.len()].copy_from_slice(rest);
        // The length of the rest is in the byte that the rest cannot reach.
        self.word(u64::from_le_bytes(last) | ((rest.len() as u64) << 56));
    }
}

/// [`Key::bytes`] of the bytes that it is given in parts, as if they were one slice.
#[derive(Default)]
struct Stream {
    key: Key,
    word: [u8; 8],
    filled: usize,
}

impl Stream {
    fn push(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let taken = (8 - self.filled).min(bytes.len());
            self.word[self.filled..self.filled + taken].copy_from_slice(&bytes[..taken]);
            self.filled += taken;
            bytes = &bytes[taken..];
            if self.filled == 8 {
                self.key.word(u64::from_le_bytes(self.word));
                self.filled = 0;
            }
        }
    }

    fn finish(mut self) -> u64 {
        self.word[self.filled..].fill(0);
        self.key
            .word(u64::from_le_bytes(self.word) | ((self.filled as u64) << 56));
        self.key.0
    }
}

/// A hash of `text` without the names that two copies of one function spell differently (symbols, attribute
/// groups, metadata nodes), from `seed`: equal for equal functions, and cheap enough to read every candidate with.
fn skeleton(seed: u64, text: &str) -> u64 {
    let bytes = text.as_bytes();
    let mut key = Key(seed);
    let mut last = 0;
    scan_global(text, |token| {
        key.bytes(&bytes[last..token.start]);
        last = token.end;
    });
    key.bytes(&bytes[last..]);
    key.0
}

/// A hash of the functions that `function` names, in the order of its text, from `seed`: itself, a candidate by its
/// skeleton (`keys`, by function), which equal candidates share and a candidate without an equal has alone, and any
/// other function by its name. Equal functions name equal functions, so it is equal for them; an adapter of a
/// function that has no equal is alone.
fn callees(
    symbols: &FastMap<&str, Symbol>,
    function: &Function<'_>,
    seed: u64,
    keys: &[Option<u64>],
) -> u64 {
    let mut key = Key(seed);
    scan_global(function.text, |token| {
        if token.class != Class::Symbol {
            return;
        }
        // A function is in the table under its own name.
        if token.name == function.name {
            key.word(1);
            return;
        }
        let Some(&Symbol::Function(id)) = symbols.get(token.name) else {
            return;
        };
        if let Some(skeleton) = keys[id] {
            key.word(2);
            key.word(skeleton);
        } else {
            key.word(3);
            key.bytes(token.name.as_bytes());
        }
    });
    key.0
}

/// The entries of `ids` whose key another entry has too, with their keys.
fn shared(ids: &[usize], keys: &[u64]) -> (Vec<usize>, Vec<u64>) {
    let mut copies: FastMap<u64, u32> = FastMap::default();
    copies.reserve(keys.len());
    for &key in keys {
        *copies.entry(key).or_default() += 1;
    }
    ids.iter()
        .zip(keys)
        .filter(|&(_, key)| copies[key] > 1)
        .map(|(&id, &key)| (id, key))
        .unzip()
}

/// `produce` for every index, on the workers of the build.
fn in_order<T: Send + Clone + Default>(
    count: usize,
    produce: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    let workers = if count < 64 {
        1
    } else {
        crate::parallel::active().workers(count, 16)
    };
    // A few chunks for each worker: an item is a fraction of a microsecond, and each chunk passes a lock.
    let chunk = count.div_ceil(workers.max(1) * 4).max(32);
    let mut items = vec![T::default(); count];
    crate::parallel::ordered_for_each(count, workers, chunk, None, produce, |index, item| {
        items[index] = item.get();
        ControlFlow::Continue(())
    });
    items
}

/// Writes `text` with the names of `names` replaced.
fn rename(text: &str, names: &FastMap<&str, &str>, out: &mut String) {
    let mut last = 0;
    scan(text, |token| {
        if token.class == Class::Symbol
            && let Some(name) = names.get(token.name)
        {
            out.push_str(&text[last..token.start]);
            push_name(out, '@', name);
            last = token.end;
        }
    });
    out.push_str(&text[last..]);
}

/// `ir` with one definition for the generated functions that are equal, or `None` when it has no two such
/// functions (the text is then the output, byte for byte). The result depends on `ir` alone.
pub fn deduplicate_generated_functions(ir: &str) -> Option<String> {
    // The candidates that may have an equal, by two keys that equal functions share: the text without names from the
    // name without serial numbers (with the functions), and then, for the candidates that share it, the functions that
    // the text names (on the same workers). A program without equal generated functions pays for these and for the
    // reading of its functions alone.
    let Keyed {
        functions: found,
        shaped,
        refined,
    } = functions(ir)?;
    let count = found.keys.len();
    let (compared, _) = shared(&shaped, &refined);
    if compared.is_empty() {
        return None;
    }
    // The constants, the attribute groups and the metadata that the comparison reads. The functions and their
    // numbers stay those that the keys read.
    let (parsed, entities) = found.into_parsed();
    let parsed = complete(ir, parsed, &entities)?;
    let nodes: FastMap<usize, usize> = compared
        .iter()
        .enumerate()
        .map(|(node, &id)| (id, node))
        .collect();
    let edges = in_order(compared.len(), |node| {
        function_edges(&parsed, parsed.functions[compared[node]].text, &nodes)
    });

    // The function that defines each function, and the name that a hash text gives a merged function: the name of
    // the one that stays.
    let mut canonical: Vec<usize> = (0..count).collect();
    let mut renamed: Vec<Option<String>> = vec![None; count];
    let mut first: FastMap<[u8; 32], Vec<usize>> = FastMap::default();
    for component in strongly_connected(&edges) {
        let members: Vec<usize> = component.iter().map(|&node| compared[node]).collect();
        let placeholders: Vec<String> = (0..members.len()).map(|n| format!("tz.scc.{n}")).collect();
        let mut hash = Sha256::new();
        for &member in &members {
            let hashing = Hashing {
                members: &members,
                placeholders: &placeholders,
                current: member,
            };
            let text = Builder::new(&parsed, &renamed, Some(hashing), None).hash_text(member);
            hash.update(without_serials(parsed.functions[member].name).as_bytes());
            hash.update(&[0]);
            hash.update(text.as_bytes());
            hash.update(&[0]);
        }
        match first.entry(hash.finalize()) {
            Entry::Occupied(kept) => {
                for (&member, &kept) in members.iter().zip(kept.get()) {
                    canonical[member] = kept;
                    renamed[member] = Some(parsed.functions[kept].name.to_owned());
                }
            }
            Entry::Vacant(entry) => {
                entry.insert(members);
            }
        }
    }
    if canonical.iter().enumerate().all(|(id, &kept)| id == kept) {
        return None;
    }

    // An adapter that stays is named after the function that stays for the one it calls, which is a `tz.fn.`
    // function as the one it replaces is. The adapter of that function, when it has one, is equal to it and was
    // merged into it; any other owner of the name is a text that this pass does not understand, and it is left alone.
    let mut adapters: FastMap<usize, String> = FastMap::default();
    let mut taken: FastSet<String> = FastSet::default();
    for id in 0..count {
        if canonical[id] != id {
            continue;
        }
        let Some((index, _, callee)) = adapter_function(&parsed, parsed.functions[id].name) else {
            continue;
        };
        if canonical[callee] == callee {
            continue;
        }
        let symbol = parsed.functions[canonical[callee]]
            .name
            .strip_prefix("tz.fn.")?;
        let name = format!("tz.apply.{symbol}.{index}");
        match parsed.symbols.get(name.as_str()) {
            None => {}
            Some(&Symbol::Function(owner)) if canonical[owner] == id => {}
            Some(_) => return None,
        }
        if !taken.insert(name.clone()) {
            return None;
        }
        adapters.insert(id, name);
    }
    let final_name = |id: usize| {
        adapters
            .get(&id)
            .map_or(parsed.functions[id].name, String::as_str)
    };
    let mut names: FastMap<&str, &str> = FastMap::default();
    for (function, &kept) in parsed.functions.iter().zip(&canonical) {
        let name = final_name(kept);
        if name != function.name {
            names.insert(function.name, name);
        }
    }

    let mut out = String::with_capacity(ir.len());
    let mut cursor = 0;
    for (id, function) in parsed.functions.iter().enumerate() {
        if canonical[id] == id {
            continue;
        }
        // The functions are in the order of the text, and each is a part of it.
        let start = function.text.as_ptr() as usize - ir.as_ptr() as usize;
        rename(&ir[cursor..start], &names, &mut out);
        cursor = start + function.text.len();
        // The line break of the definition and the empty line that separates it from the next one.
        for _ in 0..2 {
            if ir.as_bytes().get(cursor) == Some(&b'\n') {
                cursor += 1;
            }
        }
    }
    rename(&ir[cursor..], &names, &mut out);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::{Parsed, Symbol, parse, without_serials};
    use super::{
        Entered, Key, Release, Stream, complete, deduplicate_generated_functions, functions_in,
        key, piece_functions, skeleton,
    };

    const HEAD: &str = "source_filename = \"tsuzuri\"\n%tz.closure.desc = type { ptr, ptr, ptr }\n\ndeclare void @tz.trap(i32)\n\n";

    /// The names of the functions that `ir` defines, in its order.
    fn defined(ir: &str) -> Vec<&str> {
        ir.lines()
            .filter_map(|line| line.strip_prefix("define "))
            .map(|rest| {
                let start = rest.find('@').expect("a definition has a name") + 1;
                let length = rest[start..]
                    .find('(')
                    .expect("a definition has parameters");
                &rest[start..start + length]
            })
            .collect()
    }

    /// A lambda that reads a literal and loops: the copies differ in their own name, the name of the literal, the
    /// number of the attribute group and the number of the loop's metadata node.
    fn lambda(name: &str, literal: u32, group: u32, node: u32) -> String {
        format!(
            "define internal i64 @tz.fn.$lambda.{name}(i64 %arg0) #{group} {{\nentry:\n  %v0 = load i16, ptr @tz.literal.{literal}\n  %v1 = zext i16 %v0 to i64\n  br label %loop, !llvm.loop !{node}\nloop:\n  %v2 = add i64 %arg0, %v1\n  ret i64 %v2\n}}\n\n"
        )
    }

    fn adapter(symbol: &str, callee: &str) -> String {
        format!(
            "define internal i64 @tz.apply.$lambda.{symbol}.0(ptr %argument, ptr %env, i1 %borrow) #1 {{\nentry:\n  %v0 = load i64, ptr %argument\n  %v1 = call i64 @tz.fn.$lambda.{callee}(i64 %v0)\n  ret i64 %v1\n}}\n\n"
        )
    }

    const TAIL: &str = "attributes #0 = { nounwind }\nattributes #1 = { nounwind }\n!0 = distinct !{!0, !1}\n!1 = !{!\"llvm.loop.mustprogress\"}\n!2 = distinct !{!2, !1}\n";

    #[test]
    fn equal_lambdas_become_one_definition_and_the_adapter_follows_its_function() {
        let globals = |adapter: &str| {
            format!(
                "@tz.literal.1 = private unnamed_addr constant [2 x i16] [i16 97, i16 98]\n@tz.literal.2 = private unnamed_addr constant [2 x i16] [i16 97, i16 98]\n@tz.desc.$lambda.2.0 = internal unnamed_addr constant %tz.closure.desc {{ ptr @tz.apply.$lambda.{adapter}.0, ptr null, ptr null }}\n\n"
            )
        };
        let run = |second: &str| {
            format!(
                "define i64 @tz_run(i64 %arg0) {{\nentry:\n  %v0 = call i64 @tz.fn.$lambda.1(i64 %arg0)\n  %v1 = call i64 @tz.fn.$lambda.{second}(i64 %v0)\n  %v2 = load ptr, ptr @tz.desc.$lambda.2.0\n  ret i64 %v1\n}}\n\n"
            )
        };
        let input = [
            HEAD,
            &globals("2"),
            &lambda("1", 1, 0, 0),
            &lambda("2", 2, 1, 2),
            &adapter("2", "2"),
            &run("2"),
            TAIL,
        ]
        .concat();
        // The second lambda is gone, and its adapter, the only one, has the name of the lambda that stays.
        let expected = [
            HEAD,
            &globals("1"),
            &lambda("1", 1, 0, 0),
            &adapter("1", "1"),
            &run("1"),
            TAIL,
        ]
        .concat();
        let merged = deduplicate_generated_functions(&input).expect("two equal lambdas");
        assert_eq!(merged, expected);
        assert_eq!(
            deduplicate_generated_functions(&input),
            Some(merged.clone())
        );
        assert_eq!(deduplicate_generated_functions(&merged), None);
    }

    #[test]
    fn macho_sectioned_closure_descriptors_deduplicate_and_keep_their_section() {
        let globals = |adapter: &str| {
            format!(
                "@tz.literal.1 = private unnamed_addr constant [2 x i16] [i16 97, i16 98]\n\
                 @tz.literal.2 = private unnamed_addr constant [2 x i16] [i16 97, i16 98]\n\
                 @tz.desc.$lambda.2.0 = internal unnamed_addr constant %tz.closure.desc {{ ptr @tz.apply.$lambda.{adapter}.0, ptr null, ptr null }}, section \"__DATA_CONST,__const\"\n\n"
            )
        };
        let run = |second: &str| {
            format!(
                "define i64 @tz_run(i64 %arg0) {{\nentry:\n  %v0 = call i64 @tz.fn.$lambda.1(i64 %arg0)\n  %v1 = call i64 @tz.fn.$lambda.{second}(i64 %v0)\n  %v2 = load ptr, ptr @tz.desc.$lambda.2.0\n  ret i64 %v1\n}}\n\n"
            )
        };
        let input = [
            HEAD,
            &globals("2"),
            &lambda("1", 1, 0, 0),
            &lambda("2", 2, 1, 2),
            &adapter("2", "2"),
            &run("2"),
            TAIL,
        ]
        .concat();
        let expected = [
            HEAD,
            &globals("1"),
            &lambda("1", 1, 0, 0),
            &adapter("1", "1"),
            &run("1"),
            TAIL,
        ]
        .concat();
        let merged = deduplicate_generated_functions(&input).expect("two equal lambdas");
        assert_eq!(merged, expected);
        assert!(merged.contains(", section \"__DATA_CONST,__const\""));
    }

    #[test]
    fn a_literal_with_other_content_keeps_the_copies_apart() {
        let input = [
            HEAD,
            "@tz.literal.1 = private unnamed_addr constant [2 x i16] [i16 97, i16 98]\n@tz.literal.2 = private unnamed_addr constant [2 x i16] [i16 97, i16 99]\n\n",
            &lambda("1", 1, 0, 0),
            &lambda("2", 2, 1, 2),
            TAIL,
        ]
        .concat();
        assert_eq!(deduplicate_generated_functions(&input), None);
    }

    fn parity(name: &str, serial: u32, other: &str, other_serial: u32, zero: bool) -> String {
        format!(
            "define internal i1 @tz.fn.Main.{name}.$mono.{serial}(i64 %n) {{\nentry:\n  %z = icmp eq i64 %n, 0\n  br i1 %z, label %yes, label %no\nyes:\n  ret i1 {zero}\nno:\n  %m = sub i64 %n, 1\n  %r = call i1 @tz.fn.Main.{other}.$mono.{other_serial}(i64 %m)\n  ret i1 %r\n}}\n\n"
        )
    }

    #[test]
    fn equal_copies_of_mutually_recursive_functions_are_merged_together() {
        let input = [
            HEAD,
            &parity("even", 1, "odd", 2, true),
            &parity("odd", 2, "even", 1, false),
            &parity("even", 3, "odd", 4, true),
            &parity("odd", 4, "even", 3, false),
            "define i1 @tz_check(i64 %n) {\nentry:\n  %a = call i1 @tz.fn.Main.even.$mono.1(i64 %n)\n  %b = call i1 @tz.fn.Main.odd.$mono.4(i64 %n)\n  %c = xor i1 %a, %b\n  ret i1 %c\n}\n",
        ]
        .concat();
        let merged = deduplicate_generated_functions(&input).expect("two equal pairs");
        assert_eq!(
            defined(&merged),
            [
                "tz.fn.Main.even.$mono.1",
                "tz.fn.Main.odd.$mono.2",
                "tz_check"
            ]
        );
        assert!(
            merged.contains("%b = call i1 @tz.fn.Main.odd.$mono.2(i64 %n)"),
            "{merged}"
        );
        assert!(
            !merged.contains("$mono.3") && !merged.contains("$mono.4"),
            "{merged}"
        );
    }

    /// Two functions `first` and `second` with one text: `linkage` and `body` are theirs alike.
    fn pair(linkage: &str, first: &str, second: &str) -> String {
        let one = |name: &str| {
            format!(
                "define {linkage}i64 @{name}(i64 %arg0) #0 {{\nentry:\n  %v0 = add i64 %arg0, 1\n  ret i64 %v0\n}}\n\n"
            )
        };
        one(first) + &one(second)
    }

    #[test]
    fn host_addressed_public_and_user_functions_and_other_trap_sites_stay_apart() {
        let trapping = |serial: u32, site: u32| {
            format!(
                "define internal void @tz.fn.$lambda.{serial}() #0 {{\nentry:\n  call void @tz.trap(i32 {site})\n  unreachable\n}}\n\n"
            )
        };
        let grouped = |serial: u32, group: u32| {
            format!(
                "define internal i64 @tz.specialized.{serial}(i64 %arg0) #{group} {{\nentry:\n  ret i64 %arg0\n}}\n\n"
            )
        };
        let input = [
            HEAD,
            // The host may compare the addresses of its callbacks (D2).
            &pair(
                "internal ",
                "tz.callback.Main.step.$mono.5",
                "tz.callback.Main.step.$mono.6",
            ),
            &pair("internal ", "tz.objc.imp.7", "tz.objc.imp.8"),
            // A public symbol, with a serial number or not, is what the host links against.
            &pair("", "tz_alpha", "tz_beta"),
            &pair("", "tz.fn.$lambda.9", "tz.fn.$lambda.10"),
            // The user named these two.
            &pair("internal ", "tz.fn.Main.one", "tz.fn.Main.two"),
            // `--trap-info`: the site of a trap is a part of the text.
            &trapping(11, 3),
            &trapping(12, 4),
            // Equal texts under attribute groups that are not equal.
            &grouped(13, 0),
            &grouped(14, 1),
            "attributes #0 = { nounwind }\nattributes #1 = { nounwind memory(none) }\n",
        ]
        .concat();
        assert_eq!(deduplicate_generated_functions(&input), None);
    }

    #[test]
    fn equal_texts_under_other_names_stay_apart() {
        // A trap backtrace prints `Map.locate` and `Set.locate`: neither may stand for the other.
        let input = [
            HEAD,
            &pair(
                "internal ",
                "tz.fn.Map.locate.$mono.1",
                "tz.fn.Set.locate.$mono.2",
            ),
            "attributes #0 = { nounwind }\n",
        ]
        .concat();
        assert_eq!(deduplicate_generated_functions(&input), None);
        // The same two texts under one name are one function.
        let input = [
            HEAD,
            &pair(
                "internal ",
                "tz.fn.Map.locate.$mono.1",
                "tz.fn.Map.locate.$mono.2",
            ),
            "attributes #0 = { nounwind }\n",
        ]
        .concat();
        let merged = deduplicate_generated_functions(&input).expect("two equal instances");
        assert_eq!(defined(&merged), ["tz.fn.Map.locate.$mono.1"]);
    }

    #[test]
    fn a_text_that_the_parser_does_not_know_is_left_alone() {
        let input = [
            HEAD,
            "@llvm.used = appending global [1 x ptr] [ptr @tz.fn.$lambda.1]\n\n",
            &pair("internal ", "tz.fn.$lambda.1", "tz.fn.$lambda.2"),
            "attributes #0 = { nounwind }\n",
        ]
        .concat();
        assert_eq!(deduplicate_generated_functions(&input), None);
    }

    /// What `parse` keeps of a text but its tables of names (`same_names`), with the place of each function's text.
    fn shape(parsed: &Parsed<'_>) -> String {
        let starts: Vec<usize> = parsed
            .functions
            .iter()
            .map(|function| function.text.as_ptr() as usize)
            .collect();
        format!(
            "{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{starts:?}",
            parsed.header,
            parsed.types,
            parsed.type_first,
            parsed.globals,
            parsed.declares,
            parsed.functions,
            parsed.attributes,
            parsed.metadata,
            parsed.named_metadata,
        )
    }

    fn same_names(read: &Parsed<'_>, whole: &Parsed<'_>) {
        assert_eq!(read.symbols.len(), whole.symbols.len());
        for (name, symbol) in &whole.symbols {
            assert_eq!(read.symbols.get(name), Some(symbol), "{name}");
        }
        assert_eq!(read.type_ids, whole.type_ids);
    }

    /// A text with every kind of entity, a constant whose second line starts with `define `, and a function with
    /// such a line in its body: a piece that starts at either line ends inside an entity. Lambda `n` reads the
    /// literal `n % 3` (literals 0 and 1 hold one content) and has the loop node `n % 3` (nodes 0 and 2 have one
    /// content), so the lambdas `3k` are equal, and so are the lambdas `3k + 2`.
    fn mixed() -> String {
        let mut text = String::from(HEAD);
        text.push_str(
            "target triple = \"arm64-apple-macosx14.0.0\"\n%tz.pair = type { i64, i64 }\n",
        );
        text.push_str("@tz.table = internal global [2 x i64] [\ndefine i64 1, i64 2]\n\n");
        text.push_str("; a comment\ndeclare i64 @tz.host(i64)\n\n");
        for serial in 0..24 {
            let name = serial.to_string();
            text.push_str(&lambda(&name, serial % 3, serial % 2, serial % 3));
            text.push_str(&format!(
                "@tz.desc.$lambda.{serial}.0 = internal unnamed_addr constant %tz.closure.desc {{ ptr @tz.apply.$lambda.{serial}.0, ptr null, ptr null }}\n\n"
            ));
            text.push_str(&adapter(&name, &name));
        }
        text.push_str(
            "define internal i64 @tz.fn.$lambda.99(i64 %arg0) #0 {\nentry:\ndefine x\n  ret i64 %arg0\n}\n\n",
        );
        for (serial, last) in [(0, 98), (1, 98), (2, 99)] {
            text.push_str(&format!(
                "@tz.literal.{serial} = private unnamed_addr constant [2 x i16] [i16 97, i16 {last}]\n"
            ));
        }
        text.push_str(TAIL);
        text.push_str("!llvm.module.flags = !{!1}\n");
        text
    }

    #[test]
    fn the_pieces_find_what_the_whole_text_holds() {
        let text = mixed();
        let whole = parse(&text).expect("a text that the parser knows");
        assert_eq!(whole.functions.len(), 49);
        // One piece on the calling thread, as `functions` reads a short text.
        let alone = functions_in(&text, 1, 1).expect("the functions");
        assert!(!alone.shaped.is_empty());
        assert_eq!(alone.refined.len(), alone.shaped.len());
        for pieces in 1..=96 {
            // Fewer workers than pieces too: the calling thread enters each piece as it comes, and the workers wait
            // for all of them before the second keys.
            let workers = 1 + pieces % 4;
            let keyed = functions_in(&text, pieces, workers).expect("the functions");
            assert_eq!(keyed.shaped, alone.shaped, "{pieces}");
            assert_eq!(keyed.refined, alone.refined, "{pieces}");
            let found = keyed.functions;
            assert_eq!(found.keys.len(), whole.functions.len(), "{pieces}");
            for (id, function) in whole.functions.iter().enumerate() {
                assert_eq!(found.function(id).name, function.name, "{pieces}");
            }
            let (read, entities) = found.into_parsed();
            assert_eq!(read.functions.len(), whole.functions.len(), "{pieces}");
            for (id, function) in read.functions.iter().enumerate() {
                assert_eq!(read.symbols.get(function.name), Some(&Symbol::Function(id)));
            }
            let read = complete(&text, read, &entities).expect("the rest of the text");
            assert_eq!(shape(&read), shape(&whole), "{pieces}");
            same_names(&read, &whole);
        }
    }

    #[test]
    fn a_piece_that_ends_inside_an_entity_is_not_read() {
        let text = mixed();
        for line in ["define i64 1", "define x"] {
            let start = text.find(&format!("\n{line}")).expect("the line") + 1;
            assert!(piece_functions(&text[..start], 0).is_none(), "{line}");
            assert!(piece_functions(&text[start..], start).is_none(), "{line}");
        }
        // Two pieces that meet at a function are read, and what they find has its place in the whole text.
        let start = text
            .find("\ndefine internal i64 @tz.fn.$lambda.5(")
            .expect("a lambda")
            + 1;
        let (first, _) = piece_functions(&text[..start], 0).expect("the first piece");
        let (second, entities) = piece_functions(&text[start..], start).expect("the second piece");
        assert_eq!(first.len() + second.len(), 49);
        assert_eq!(second[0].name, "tz.fn.$lambda.5");
        assert!(text[entities[0].clone()].starts_with("@tz.desc.$lambda.5.0 = "));
    }

    #[test]
    fn a_stream_keys_its_parts_as_one_slice() {
        let text = b"tz.apply.Result.Run.$mono.0123456789";
        for length in 0..=text.len() {
            let whole = &text[..length];
            let mut expected = Key::default();
            expected.bytes(whole);
            for first in 0..=length {
                for second in first..=length {
                    let mut stream = Stream::default();
                    for part in [&whole[..first], &whole[first..second], &whole[second..]] {
                        stream.push(part);
                    }
                    assert_eq!(stream.finish(), expected.0, "{length} {first} {second}");
                }
            }
        }
    }

    #[test]
    fn the_key_of_a_candidate_is_its_skeleton_from_its_name() {
        // PB32 writes no name: the key is the one that the name without serial numbers gives.
        let text = mixed();
        let whole = parse(&text).expect("a text that the parser knows");
        let mut candidates = 0;
        for function in &whole.functions {
            let expected = function.linkage.local.then(|| {
                let mut name = Key::default();
                name.bytes(without_serials(function.name).as_bytes());
                skeleton(name.0, function.text)
            });
            let found = key(function);
            if found.is_some() {
                candidates += 1;
                assert_eq!(found, expected, "{}", function.name);
            }
        }
        // 24 lambdas, their 24 adapters and `$lambda.99`, all internal and numbered.
        assert_eq!(candidates, 49);
    }

    #[test]
    fn a_panic_of_the_calling_thread_releases_the_workers() {
        let entered: Entered<u32> = Entered::new();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| entered.wait().copied());
            let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _release = Release(&entered);
                panic!("a panic that a worker passed on");
            }));
            assert!(unwound.is_err());
            assert_eq!(waiting.join().expect("the worker ends"), None);
        });
        // A value that the calling thread opens stays.
        let entered: Entered<u32> = Entered::new();
        entered.open(Some(7));
        drop(Release(&entered));
        entered.open(None);
        assert_eq!(entered.wait(), Some(&7));
    }

    #[test]
    fn the_comparison_reads_the_constants_that_the_pieces_left() {
        let merged = deduplicate_generated_functions(&mixed()).expect("equal lambdas");
        // The lines that start with `define ` inside the constant and the body are not definitions.
        let definitions = merged
            .replace("\ndefine i64 1", "")
            .replace("\ndefine x", "");
        let names = defined(&definitions);
        // One lambda for each residue: lambda 1 reads a literal of lambda 0's content, but its loop node is another,
        // and lambda 2 reads another literal. The adapters follow their lambdas.
        let lambdas: Vec<&str> = names
            .iter()
            .copied()
            .filter(|name| name.starts_with("tz.fn.$lambda."))
            .collect();
        assert_eq!(
            lambdas,
            [
                "tz.fn.$lambda.0",
                "tz.fn.$lambda.1",
                "tz.fn.$lambda.2",
                "tz.fn.$lambda.99"
            ]
        );
        let adapters = names
            .iter()
            .filter(|name| name.starts_with("tz.apply."))
            .count();
        assert_eq!(adapters, 3);
    }
}
