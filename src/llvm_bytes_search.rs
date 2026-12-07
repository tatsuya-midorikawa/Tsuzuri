//! D25: the byte searches of the built-in module `Bytes`: `find_byte`, `find_byte_from`, `find_byte2`, `find_byte3` and
//! `rfind_byte` (C's `memchr` and `memrchr`), and `find_slice` and `rfind_slice` (`memmem`).
//!
//! A scan reads 16-byte vectors, four per step while 64 bytes remain, or, on WebAssembly without simd128, 8-byte words
//! whose matching bytes an exact SWAR mask marks. The last block overlaps the blocks before it and masks off the
//! positions already scanned; fewer positions than one block are read one byte at a time. No read leaves the bytes, so
//! the loops need no bounds check, and nothing traps or allocates.
//!
//! `find_slice` is the Two-Way algorithm of Crochemore and Perrin (as glibc's `memmem` writes it), which compares fewer
//! than `2n` bytes of the haystack: no input makes it quadratic. Whenever it knows nothing about the next position (its
//! memory is 0), a scan of the needle's first and last bytes moves it to the next position where both match, until 50
//! scans have skipped fewer than 8 bytes each on average. Moving forward when nothing is known keeps the algorithm
//! correct and linear. `rfind_slice` is the same search on the reversed needle and haystack, which the reads index from
//! the end.

use super::*;

/// How a scan reads the bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lanes {
    /// `<16 x i8>` blocks, `<16 x i1>` masks and their `i16` bits (one per byte): every native target and WebAssembly
    /// with simd128.
    Vector,
    /// `i64` blocks whose masks are their own bits, the top bit of each matching byte: WebAssembly without simd128,
    /// where LLVM would split a vector into its bytes.
    Word,
}

impl Lanes {
    fn width(self) -> i64 {
        match self {
            Lanes::Vector => 16,
            Lanes::Word => 8,
        }
    }

    fn block(self) -> &'static str {
        match self {
            Lanes::Vector => "<16 x i8>",
            Lanes::Word => "i64",
        }
    }

    fn mask(self) -> &'static str {
        match self {
            Lanes::Vector => "<16 x i1>",
            Lanes::Word => "i64",
        }
    }

    fn bits(self) -> &'static str {
        match self {
            Lanes::Vector => "i16",
            Lanes::Word => "i64",
        }
    }

    fn bit_count(self) -> i64 {
        match self {
            Lanes::Vector => 16,
            Lanes::Word => 64,
        }
    }

    /// The bits of a mask per byte, as a shift: one in a vector's bits, eight in a word.
    fn shift(self) -> i64 {
        match self {
            Lanes::Vector => 0,
            Lanes::Word => 3,
        }
    }
}

/// `0x7F` in every byte of a word.
const LOW_SEVEN: &str = "9187201950435737471";
/// `0x01` in every byte of a word.
const ONES: &str = "72340172838076673";

/// What a scan looks for at a position `p`: `data[p + gap] == byte` for each test, all of them or any.
struct Pattern<'a> {
    data: &'a str,
    /// The gap (`None` for 0), the byte and the byte repeated over a block.
    tests: Vec<(Option<&'a str>, &'a str, String)>,
    all: bool,
}

impl FunctionEmitter<'_, '_> {
    /// The body of a `Bytes` search; its type `ty` gives the result, a `Maybe<i64>`.
    pub(super) fn bytes_search(&mut self, builtin: Builtin, ty: &Type) -> String {
        use Builtin::*;
        let result = ty.after_arguments(builtin.scheme().parameters.len());
        let lanes = if self.globals.wasm && !self.globals.wasm_simd128 {
            Lanes::Word
        } else {
            Lanes::Vector
        };
        let found = self.label();
        let missing = self.label();
        let mut hits = Vec::new();
        if matches!(builtin, BytesFindSlice | BytesRfindSlice) {
            self.slice_search(
                lanes,
                builtin == BytesRfindSlice,
                &found,
                &mut hits,
                &missing,
            );
        } else {
            // (start?, byte, byte?, byte?, bytes): the bytes that are searched come last.
            let (first, count) = match builtin {
                BytesFindByteFrom => (1, 1),
                BytesFindByte2 => (0, 2),
                BytesFindByte3 => (0, 3),
                _ => (0, 1),
            };
            let bytes = format!("%arg{}", first + count);
            let data = self.value(format!("extractvalue %tz.array {bytes}, 0"));
            let length = self.value(format!("extractvalue %tz.array {bytes}, 1"));
            let targets = (first..first + count)
                .map(|index| format!("%arg{index}"))
                .collect::<Vec<_>>();
            let mut tests = Vec::new();
            for target in &targets {
                let splat = self.splat(lanes, target);
                tests.push((None, target.as_str(), splat));
            }
            let pattern = Pattern {
                data: &data,
                tests,
                all: false,
            };
            if builtin == BytesRfindByte {
                self.scan_last(lanes, &pattern, &length, &found, &mut hits, &missing);
            } else {
                // A negative start searches from 0; a start at or past the end finds nothing.
                let start = if builtin == BytesFindByteFrom {
                    let negative = self.value("icmp slt i64 %arg0, 0");
                    self.value(format!("select i1 {negative}, i64 0, i64 %arg0"))
                } else {
                    "0".to_owned()
                };
                self.scan_first(
                    lanes, &pattern, &start, &length, &found, &mut hits, &missing,
                );
            }
        }
        self.begin(&missing);
        let none = self.construct_value(&result, maybe_case(self.module, &result, "None"), None);
        let llvm_result = self.ty(&result);
        self.instruction(format!("ret {llvm_result} {none}"));
        self.begin(&found);
        let index = self.value(format!("phi i64 {}", incoming(&hits)));
        self.integer_some(&result, &Type::I64, &index)
    }

    /// `find_slice needle bytes` (`%arg0`, `%arg1`), or `rfind_slice`: an empty needle is at 0 (at the length when
    /// `reverse`), a needle of one byte is a byte scan, and a longer one that fits is the Two-Way search.
    fn slice_search(
        &mut self,
        lanes: Lanes,
        reverse: bool,
        found: &str,
        hits: &mut Vec<(String, String)>,
        missing: &str,
    ) {
        let needle = self.value("extractvalue %tz.array %arg0, 0");
        let size = self.value("extractvalue %tz.array %arg0, 1");
        let data = self.value("extractvalue %tz.array %arg1, 0");
        let length = self.value("extractvalue %tz.array %arg1, 1");
        let empty = self.value(format!("icmp eq i64 {size}, 0"));
        let nothing = self.label();
        let something = self.label();
        self.branch(&empty, &nothing, &something);
        self.begin(&nothing);
        let at = if reverse {
            length.clone()
        } else {
            "0".to_owned()
        };
        hits.push((at, self.block.clone()));
        self.jump(found);
        self.begin(&something);
        let longer = self.value(format!("icmp sgt i64 {size}, {length}"));
        let fits = self.label();
        self.branch(&longer, missing, &fits);
        self.begin(&fits);
        let single = self.value(format!("icmp eq i64 {size}, 1"));
        let one = self.label();
        let many = self.label();
        self.branch(&single, &one, &many);
        self.begin(&one);
        let byte = self.value(format!("load i8, ptr {needle}"));
        let splat = self.splat(lanes, &byte);
        let pattern = Pattern {
            data: &data,
            tests: vec![(None, byte.as_str(), splat)],
            all: false,
        };
        if reverse {
            self.scan_last(lanes, &pattern, &length, found, hits, missing);
        } else {
            self.scan_first(lanes, &pattern, "0", &length, found, hits, missing);
        }
        self.begin(&many);
        self.two_way(
            lanes,
            reverse,
            (&needle, &size),
            (&data, &length),
            found,
            hits,
            missing,
        );
    }

    /// The Two-Way search of the needle (`m >= 2` bytes) in the haystack (`n >= m` bytes), in the positions of the
    /// reversed bytes when `reverse`: glibc's `two_way_short_needle` with signed positions (`-1` for its `SIZE_MAX`),
    /// and the pair scan where its memory is 0.
    #[allow(clippy::too_many_arguments)]
    fn two_way(
        &mut self,
        lanes: Lanes,
        reverse: bool,
        (needle, size): (&str, &str),
        (data, length): (&str, &str),
        found: &str,
        hits: &mut Vec<(String, String)>,
        missing: &str,
    ) {
        let needle_last = self.value(format!("sub i64 {size}, 1"));
        let data_last = self.value(format!("sub i64 {length}, 1"));
        let needle_view = View {
            data: needle,
            last: &needle_last,
            reverse,
        };
        let data_view = View {
            data,
            last: &data_last,
            reverse,
        };
        // The critical factorization: the longer of the maximal suffixes for the two orders of the bytes.
        let (first_suffix, first_period) = self.maximal_suffix(&needle_view, size, false);
        let (second_suffix, second_period) = self.maximal_suffix(&needle_view, size, true);
        let first_order = self.value(format!("icmp slt i64 {second_suffix}, {first_suffix}"));
        let first_critical = self.value(format!("add i64 {first_suffix}, 1"));
        let second_critical = self.value(format!("add i64 {second_suffix}, 1"));
        let critical = self.value(format!(
            "select i1 {first_order}, i64 {first_critical}, i64 {second_critical}"
        ));
        let period = self.value(format!(
            "select i1 {first_order}, i64 {first_period}, i64 {second_period}"
        ));
        // The needle is periodic when its left part repeats `period` bytes later (`period + critical <= m`).
        let entry = self.block.clone();
        let head = self.label();
        let compare = self.label();
        let step = self.label();
        let repeats = self.label();
        let differs = self.label();
        let decided = self.label();
        let index = self.fresh();
        let next = self.fresh();
        self.jump(&head);
        self.begin(&head);
        self.instruction(format!(
            "{index} = phi i64 [ 0, %{entry} ], [ {next}, %{step} ]"
        ));
        let more = self.value(format!("icmp slt i64 {index}, {critical}"));
        self.branch(&more, &compare, &repeats);
        self.begin(&compare);
        let left = self.view_byte(&needle_view, &index);
        let later = self.value(format!("add i64 {index}, {period}"));
        let right = self.view_byte(&needle_view, &later);
        let same = self.value(format!("icmp eq i8 {left}, {right}"));
        self.branch(&same, &step, &differs);
        self.begin(&step);
        self.instruction(format!("{next} = add i64 {index}, 1"));
        self.jump(&head);
        self.begin(&repeats);
        self.jump(&decided);
        self.begin(&differs);
        self.jump(&decided);
        self.begin(&decided);
        let periodic = self.value(format!(
            "phi i1 [ true, %{repeats} ], [ false, %{differs} ]"
        ));
        // A needle that is not periodic shifts by more than half of itself after a full match of its right part and
        // keeps no memory; a periodic one shifts by its period and remembers the `m - period` bytes that match again.
        let right_size = self.value(format!("sub i64 {size}, {critical}"));
        let larger = self.value(format!("icmp sgt i64 {critical}, {right_size}"));
        let half = self.value(format!(
            "select i1 {larger}, i64 {critical}, i64 {right_size}"
        ));
        let beyond = self.value(format!("add i64 {half}, 1"));
        let shift = self.value(format!("select i1 {periodic}, i64 {period}, i64 {beyond}"));
        let repeated = self.value(format!("sub i64 {size}, {period}"));
        let keep = self.value(format!("select i1 {periodic}, i64 {repeated}, i64 0"));
        // The pair scan reads the original bytes: the needle's first byte at a position and its last byte `m - 1`
        // bytes later.
        let first_byte = self.value(format!("load i8, ptr {needle}"));
        let last_pointer = self.value(format!(
            "getelementptr inbounds i8, ptr {needle}, i64 {needle_last}"
        ));
        let last_byte = self.value(format!("load i8, ptr {last_pointer}"));
        let first_splat = self.splat(lanes, &first_byte);
        let last_splat = self.splat(lanes, &last_byte);
        let pattern = Pattern {
            data,
            tests: vec![
                (None, first_byte.as_str(), first_splat),
                (Some(needle_last.as_str()), last_byte.as_str(), last_splat),
            ],
            all: true,
        };
        let limit = self.value(format!("sub i64 {length}, {size}"));
        let position = self.slot(&Type::I64);
        let memory = self.slot(&Type::I64);
        let scans = self.slot(&Type::I64);
        let skipped = self.slot(&Type::I64);
        for slot in [&position, &memory, &scans, &skipped] {
            self.instruction(format!("store i64 0, ptr {slot}"));
        }
        let top = self.label();
        let decide = self.label();
        let check = self.label();
        let filter = self.label();
        let attempt = self.label();
        self.jump(&top);
        self.begin(&top);
        let known = self.value(format!("load i64, ptr {memory}"));
        let at = self.value(format!("load i64, ptr {position}"));
        let fresh = self.value(format!("icmp eq i64 {known}, 0"));
        self.branch(&fresh, &decide, &check);
        // The scan pays where candidates are rare. As Rust's `memchr` decides, after 50 scans it goes on only while
        // they skip 8 bytes each on average; otherwise (the first and last bytes of the needle match almost
        // everywhere) Two-Way alone is faster, and the counts no longer change, so the scan stays off.
        self.begin(&decide);
        let count = self.value(format!("load i64, ptr {scans}"));
        let distance = self.value(format!("load i64, ptr {skipped}"));
        let early = self.value(format!("icmp slt i64 {count}, 50"));
        let expected = self.value(format!("mul i64 {count}, 8"));
        let far = self.value(format!("icmp sge i64 {distance}, {expected}"));
        let useful = self.value(format!("or i1 {early}, {far}"));
        self.branch(&useful, &filter, &check);
        self.begin(&check);
        let over = self.value(format!("icmp sgt i64 {at}, {limit}"));
        self.branch(&over, missing, &attempt);
        // Nothing is known about the position: move to the next one where the first and last bytes match.
        self.begin(&filter);
        let candidate = self.label();
        let mut candidates = Vec::new();
        if reverse {
            let last = self.value(format!("sub i64 {limit}, {at}"));
            let end = self.value(format!("add i64 {last}, 1"));
            self.scan_last(lanes, &pattern, &end, &candidate, &mut candidates, missing);
        } else {
            let end = self.value(format!("add i64 {limit}, 1"));
            self.scan_first(
                lanes,
                &pattern,
                &at,
                &end,
                &candidate,
                &mut candidates,
                missing,
            );
        }
        self.begin(&candidate);
        let start = self.value(format!("phi i64 {}", incoming(&candidates)));
        let start = if reverse {
            self.value(format!("sub i64 {limit}, {start}"))
        } else {
            start
        };
        self.instruction(format!("store i64 {start}, ptr {position}"));
        let count = self.value(format!("add i64 {count}, 1"));
        self.instruction(format!("store i64 {count}, ptr {scans}"));
        let moved = self.value(format!("sub i64 {start}, {at}"));
        let distance = self.value(format!("add i64 {distance}, {moved}"));
        self.instruction(format!("store i64 {distance}, ptr {skipped}"));
        self.jump(&attempt);
        // One attempt at the position: the right part from the critical position (or past the memory) up, then the
        // left part down to the memory.
        self.begin(&attempt);
        let at = self.value(format!("load i64, ptr {position}"));
        let known = self.value(format!("load i64, ptr {memory}"));
        let past = self.value(format!("icmp sgt i64 {critical}, {known}"));
        let first = self.value(format!("select i1 {past}, i64 {critical}, i64 {known}"));
        let entry = self.block.clone();
        let head = self.label();
        let compare = self.label();
        let step = self.label();
        let done = self.label();
        let index = self.fresh();
        let next = self.fresh();
        self.jump(&head);
        self.begin(&head);
        self.instruction(format!(
            "{index} = phi i64 [ {first}, %{entry} ], [ {next}, %{step} ]"
        ));
        let more = self.value(format!("icmp slt i64 {index}, {size}"));
        self.branch(&more, &compare, &done);
        self.begin(&compare);
        let expected = self.view_byte(&needle_view, &index);
        let offset = self.value(format!("add i64 {index}, {at}"));
        let actual = self.view_byte(&data_view, &offset);
        let same = self.value(format!("icmp eq i8 {expected}, {actual}"));
        self.branch(&same, &step, &done);
        self.begin(&step);
        self.instruction(format!("{next} = add i64 {index}, 1"));
        self.jump(&head);
        self.begin(&done);
        let whole = self.value(format!("icmp sge i64 {index}, {size}"));
        let left_part = self.label();
        let mismatch = self.label();
        self.branch(&whole, &left_part, &mismatch);
        // A mismatch at `index` of the right part: no occurrence starts before `index - critical + 1` bytes later.
        self.begin(&mismatch);
        let moved = self.value(format!("add i64 {at}, {index}"));
        let moved = self.value(format!("sub i64 {moved}, {critical}"));
        let moved = self.value(format!("add i64 {moved}, 1"));
        self.instruction(format!("store i64 {moved}, ptr {position}"));
        self.instruction(format!("store i64 0, ptr {memory}"));
        self.jump(&top);
        self.begin(&left_part);
        let left_first = self.value(format!("sub i64 {critical}, 1"));
        let entry = self.block.clone();
        let head = self.label();
        let compare = self.label();
        let step = self.label();
        let matched = self.label();
        let failed = self.label();
        let index = self.fresh();
        let next = self.fresh();
        self.jump(&head);
        self.begin(&head);
        self.instruction(format!(
            "{index} = phi i64 [ {left_first}, %{entry} ], [ {next}, %{step} ]"
        ));
        let more = self.value(format!("icmp sge i64 {index}, {known}"));
        self.branch(&more, &compare, &matched);
        self.begin(&compare);
        let expected = self.view_byte(&needle_view, &index);
        let offset = self.value(format!("add i64 {index}, {at}"));
        let actual = self.view_byte(&data_view, &offset);
        let same = self.value(format!("icmp eq i8 {expected}, {actual}"));
        self.branch(&same, &step, &failed);
        self.begin(&step);
        self.instruction(format!("{next} = sub i64 {index}, 1"));
        self.jump(&head);
        self.begin(&matched);
        let start = if reverse {
            self.value(format!("sub i64 {limit}, {at}"))
        } else {
            at.clone()
        };
        hits.push((start, self.block.clone()));
        self.jump(found);
        self.begin(&failed);
        let moved = self.value(format!("add i64 {at}, {shift}"));
        self.instruction(format!("store i64 {moved}, ptr {position}"));
        self.instruction(format!("store i64 {keep}, ptr {memory}"));
        self.jump(&top);
    }

    /// The maximal suffix of the needle of `size` bytes for the unsigned order of the bytes (`greater` reverses it):
    /// the position before the suffix (`-1` for the whole needle) and the suffix's period, as glibc's
    /// `critical_factorization` computes each of them.
    fn maximal_suffix(&mut self, view: &View<'_>, size: &str, greater: bool) -> (String, String) {
        let suffix = self.slot(&Type::I64);
        let index = self.slot(&Type::I64);
        let offset = self.slot(&Type::I64);
        let period = self.slot(&Type::I64);
        self.instruction(format!("store i64 -1, ptr {suffix}"));
        self.instruction(format!("store i64 0, ptr {index}"));
        self.instruction(format!("store i64 1, ptr {offset}"));
        self.instruction(format!("store i64 1, ptr {period}"));
        let head = self.label();
        let body = self.label();
        let smaller = self.label();
        let other = self.label();
        let same = self.label();
        let advance = self.label();
        let repeat = self.label();
        let larger = self.label();
        let done = self.label();
        self.jump(&head);
        self.begin(&head);
        let j = self.value(format!("load i64, ptr {index}"));
        let k = self.value(format!("load i64, ptr {offset}"));
        let p = self.value(format!("load i64, ptr {period}"));
        let jk = self.value(format!("add i64 {j}, {k}"));
        let more = self.value(format!("icmp slt i64 {jk}, {size}"));
        self.branch(&more, &body, &done);
        self.begin(&body);
        let start = self.value(format!("load i64, ptr {suffix}"));
        let a = self.view_byte(view, &jk);
        let at = self.value(format!("add i64 {start}, {k}"));
        let b = self.view_byte(view, &at);
        let order = if greater { "ugt" } else { "ult" };
        let below = self.value(format!("icmp {order} i8 {a}, {b}"));
        self.branch(&below, &smaller, &other);
        // The suffix is smaller: the period is the whole prefix so far.
        self.begin(&smaller);
        let longer = self.value(format!("sub i64 {jk}, {start}"));
        self.instruction(format!("store i64 {jk}, ptr {index}"));
        self.instruction(format!("store i64 1, ptr {offset}"));
        self.instruction(format!("store i64 {longer}, ptr {period}"));
        self.jump(&head);
        self.begin(&other);
        let equal = self.value(format!("icmp eq i8 {a}, {b}"));
        self.branch(&equal, &same, &larger);
        // The same byte: advance through the current period.
        self.begin(&same);
        let full = self.value(format!("icmp eq i64 {k}, {p}"));
        self.branch(&full, &repeat, &advance);
        self.begin(&advance);
        let next = self.value(format!("add i64 {k}, 1"));
        self.instruction(format!("store i64 {next}, ptr {offset}"));
        self.jump(&head);
        self.begin(&repeat);
        let next = self.value(format!("add i64 {j}, {p}"));
        self.instruction(format!("store i64 {next}, ptr {index}"));
        self.instruction(format!("store i64 1, ptr {offset}"));
        self.jump(&head);
        // The suffix is larger: start over from here.
        self.begin(&larger);
        let next = self.value(format!("add i64 {j}, 1"));
        self.instruction(format!("store i64 {j}, ptr {suffix}"));
        self.instruction(format!("store i64 {next}, ptr {index}"));
        self.instruction(format!("store i64 1, ptr {offset}"));
        self.instruction(format!("store i64 1, ptr {period}"));
        self.jump(&head);
        self.begin(&done);
        let start = self.value(format!("load i64, ptr {suffix}"));
        (start, p)
    }

    /// The byte at `index` of the view: of the bytes, or of their reverse.
    fn view_byte(&mut self, view: &View<'_>, index: &str) -> String {
        let position = if view.reverse {
            self.value(format!("sub i64 {}, {index}", view.last))
        } else {
            index.to_owned()
        };
        let pointer = self.value(format!(
            "getelementptr inbounds i8, ptr {}, i64 {position}",
            view.data
        ));
        self.value(format!("load i8, ptr {pointer}"))
    }

    /// `byte` in every byte of a block.
    fn splat(&mut self, lanes: Lanes, byte: &str) -> String {
        match lanes {
            Lanes::Vector => {
                let first = self.value(format!("insertelement <16 x i8> poison, i8 {byte}, i64 0"));
                self.value(format!(
                    "shufflevector <16 x i8> {first}, <16 x i8> poison, <16 x i32> zeroinitializer"
                ))
            }
            Lanes::Word => {
                let wide = self.value(format!("zext i8 {byte} to i64"));
                self.value(format!("mul i64 {wide}, {ONES}"))
            }
        }
    }

    /// The mask of the positions `offset .. offset + width` where the pattern holds.
    fn probe_block(&mut self, lanes: Lanes, pattern: &Pattern<'_>, offset: &str) -> String {
        let mut loaded: Vec<(Option<&str>, String)> = Vec::new();
        let mut mask: Option<String> = None;
        for (gap, _, splat) in &pattern.tests {
            let block = match loaded.iter().find(|(seen, _)| seen == gap) {
                Some((_, block)) => block.clone(),
                None => {
                    let at = match gap {
                        Some(gap) => self.value(format!("add i64 {offset}, {gap}")),
                        None => offset.to_owned(),
                    };
                    let pointer = self.value(format!(
                        "getelementptr inbounds i8, ptr {}, i64 {at}",
                        pattern.data
                    ));
                    let block =
                        self.value(format!("load {}, ptr {pointer}, align 1", lanes.block()));
                    loaded.push((*gap, block.clone()));
                    block
                }
            };
            let matched = match lanes {
                Lanes::Vector => self.value(format!("icmp eq <16 x i8> {block}, {splat}")),
                Lanes::Word => {
                    // The zero bytes of `block ^ splat`, exactly (Hacker's Delight 6-1): the top bit of a byte is set
                    // when its low seven bits plus 0x7F carry into it or it is set already, and no byte carries into
                    // the next one.
                    let difference = self.value(format!("xor i64 {block}, {splat}"));
                    let low = self.value(format!("and i64 {difference}, {LOW_SEVEN}"));
                    let carried = self.value(format!("add i64 {low}, {LOW_SEVEN}"));
                    let nonzero = self.value(format!("or i64 {carried}, {difference}"));
                    let marked = self.value(format!("or i64 {nonzero}, {LOW_SEVEN}"));
                    self.value(format!("xor i64 {marked}, -1"))
                }
            };
            mask = Some(match mask {
                None => matched,
                Some(previous) => self.value(format!(
                    "{} {} {previous}, {matched}",
                    if pattern.all { "and" } else { "or" },
                    lanes.mask()
                )),
            });
        }
        mask.expect("a pattern has a test")
    }

    /// Whether the pattern holds at `position`.
    fn probe_byte(&mut self, pattern: &Pattern<'_>, position: &str) -> String {
        let mut result: Option<String> = None;
        for (gap, byte, _) in &pattern.tests {
            let at = match gap {
                Some(gap) => self.value(format!("add i64 {position}, {gap}")),
                None => position.to_owned(),
            };
            let pointer = self.value(format!(
                "getelementptr inbounds i8, ptr {}, i64 {at}",
                pattern.data
            ));
            let value = self.value(format!("load i8, ptr {pointer}"));
            let matched = self.value(format!("icmp eq i8 {value}, {byte}"));
            result = Some(match result {
                None => matched,
                Some(previous) => self.value(format!(
                    "{} i1 {previous}, {matched}",
                    if pattern.all { "and" } else { "or" }
                )),
            });
        }
        result.expect("a pattern has a test")
    }

    /// The bits of a mask.
    fn mask_bits(&mut self, lanes: Lanes, mask: &str) -> String {
        match lanes {
            Lanes::Vector => self.value(format!("bitcast <16 x i1> {mask} to i16")),
            Lanes::Word => mask.to_owned(),
        }
    }

    /// The first (or, `last`, the last) byte that nonzero `bits` mark, as an `i64` from the block's first byte.
    fn marked_byte(
        &mut self,
        bits_type: &str,
        bit_count: i64,
        shift: i64,
        bits: &str,
        last: bool,
    ) -> String {
        let operation = if last { "ctlz" } else { "cttz" };
        let name = format!("@llvm.{operation}.{bits_type}");
        self.intrinsics
            .insert(format!("declare {bits_type} {name}({bits_type}, i1)"));
        let count = self.value(format!(
            "call {bits_type} {name}({bits_type} {bits}, i1 true)"
        ));
        let count = if bits_type == "i64" {
            count
        } else {
            self.value(format!("zext {bits_type} {count} to i64"))
        };
        let bit = if last {
            self.value(format!("sub i64 {}, {count}", bit_count - 1))
        } else {
            count
        };
        if shift == 0 {
            bit
        } else {
            self.value(format!("lshr i64 {bit}, {shift}"))
        }
    }

    /// The `i64` bits of four vector masks of consecutive blocks, the first block in the low bits.
    fn joined_bits(&mut self, masks: &[String]) -> String {
        let mut joined: Option<String> = None;
        for (index, mask) in masks.iter().enumerate() {
            let bits = self.value(format!("bitcast <16 x i1> {mask} to i16"));
            let wide = self.value(format!("zext i16 {bits} to i64"));
            let placed = if index == 0 {
                wide
            } else {
                self.value(format!("shl i64 {wide}, {}", 16 * index))
            };
            joined = Some(match joined {
                None => placed,
                Some(previous) => self.value(format!("or i64 {previous}, {placed}")),
            });
        }
        joined.expect("four masks")
    }

    /// Whether any of the four vector masks has a set lane: one horizontal reduction of their union.
    fn any_lane(&mut self, masks: &[String]) -> String {
        let mut union = masks[0].clone();
        for mask in &masks[1..] {
            union = self.value(format!("or <16 x i1> {union}, {mask}"));
        }
        let name = "@llvm.vector.reduce.or.v16i1";
        self.intrinsics
            .insert(format!("declare i1 {name}(<16 x i1>)"));
        self.value(format!("call i1 {name}(<16 x i1> {union})"))
    }

    /// Branches to `found` with the first position of `start .. end` where the pattern holds (each branch adds its
    /// position and block to `hits`), or to `missing`. A start at or past the end finds nothing. The probe of a block
    /// at `offset` reads `offset .. offset + width` of each test's bytes, which the pattern's bytes hold whenever
    /// `offset + width <= end`.
    #[allow(clippy::too_many_arguments)]
    fn scan_first(
        &mut self,
        lanes: Lanes,
        pattern: &Pattern<'_>,
        start: &str,
        end: &str,
        found: &str,
        hits: &mut Vec<(String, String)>,
        missing: &str,
    ) {
        let width = lanes.width();
        let short = self.value(format!("icmp slt i64 {end}, {width}"));
        let narrow = self.label();
        let wide = self.label();
        self.branch(&short, &narrow, &wide);
        self.begin(&narrow);
        self.scan_bytes(pattern, start, end, false, found, hits, missing);
        self.begin(&wide);
        let mut position = start.to_owned();
        if lanes == Lanes::Vector {
            // Four blocks per step while 64 positions remain, with one reduction of their union.
            let entry = self.block.clone();
            let head = self.label();
            let body = self.label();
            let hit = self.label();
            let step = self.label();
            let exit = self.label();
            let offset = self.fresh();
            let next = self.fresh();
            self.jump(&head);
            self.begin(&head);
            self.instruction(format!(
                "{offset} = phi i64 [ {position}, %{entry} ], [ {next}, %{step} ]"
            ));
            let rest = self.value(format!("sub i64 {end}, {offset}"));
            let more = self.value(format!("icmp sge i64 {rest}, 64"));
            self.branch(&more, &body, &exit);
            self.begin(&body);
            let mut masks = Vec::new();
            for block in 0..4 {
                let at = if block == 0 {
                    offset.clone()
                } else {
                    self.value(format!("add i64 {offset}, {}", 16 * block))
                };
                masks.push(self.probe_block(lanes, pattern, &at));
            }
            let any = self.any_lane(&masks);
            self.branch(&any, &hit, &step);
            self.begin(&hit);
            let bits = self.joined_bits(&masks);
            let first = self.marked_byte("i64", 64, 0, &bits, false);
            let index = self.value(format!("add i64 {offset}, {first}"));
            hits.push((index, self.block.clone()));
            self.jump(found);
            self.begin(&step);
            self.instruction(format!("{next} = add i64 {offset}, 64"));
            self.jump(&head);
            self.begin(&exit);
            position = offset;
        }
        // One block per step while a whole block remains.
        let entry = self.block.clone();
        let head = self.label();
        let body = self.label();
        let hit = self.label();
        let step = self.label();
        let exit = self.label();
        let offset = self.fresh();
        let next = self.fresh();
        self.jump(&head);
        self.begin(&head);
        self.instruction(format!(
            "{offset} = phi i64 [ {position}, %{entry} ], [ {next}, %{step} ]"
        ));
        let rest = self.value(format!("sub i64 {end}, {offset}"));
        let more = self.value(format!("icmp sge i64 {rest}, {width}"));
        self.branch(&more, &body, &exit);
        self.begin(&body);
        let mask = self.probe_block(lanes, pattern, &offset);
        let bits = self.mask_bits(lanes, &mask);
        let some = self.value(format!("icmp ne {} {bits}, 0", lanes.bits()));
        self.branch(&some, &hit, &step);
        self.begin(&hit);
        let first = self.marked_byte(lanes.bits(), lanes.bit_count(), lanes.shift(), &bits, false);
        let index = self.value(format!("add i64 {offset}, {first}"));
        hits.push((index, self.block.clone()));
        self.jump(found);
        self.begin(&step);
        self.instruction(format!("{next} = add i64 {offset}, {width}"));
        self.jump(&head);
        // The last block ends at `end`; its positions before `offset` were scanned already (or come before the start).
        self.begin(&exit);
        let done = self.value(format!("icmp sge i64 {offset}, {end}"));
        let tail = self.label();
        self.branch(&done, missing, &tail);
        self.begin(&tail);
        let last = self.value(format!("sub i64 {end}, {width}"));
        let mask = self.probe_block(lanes, pattern, &last);
        let bits = self.mask_bits(lanes, &mask);
        let skipped = self.value(format!("sub i64 {offset}, {last}"));
        let skipped = self.lane_bits(lanes, &skipped);
        let keep = self.value(format!("shl {} -1, {skipped}", lanes.bits()));
        let kept = self.value(format!("and {} {bits}, {keep}", lanes.bits()));
        let some = self.value(format!("icmp ne {} {kept}, 0", lanes.bits()));
        let hit = self.label();
        self.branch(&some, &hit, missing);
        self.begin(&hit);
        let first = self.marked_byte(lanes.bits(), lanes.bit_count(), lanes.shift(), &kept, false);
        let index = self.value(format!("add i64 {last}, {first}"));
        hits.push((index, self.block.clone()));
        self.jump(found);
    }

    /// Branches to `found` with the last position of `0 .. end` where the pattern holds, or to `missing`; as
    /// `scan_first`, from the end down. An end at or below 0 finds nothing.
    fn scan_last(
        &mut self,
        lanes: Lanes,
        pattern: &Pattern<'_>,
        end: &str,
        found: &str,
        hits: &mut Vec<(String, String)>,
        missing: &str,
    ) {
        let width = lanes.width();
        let short = self.value(format!("icmp slt i64 {end}, {width}"));
        let narrow = self.label();
        let wide = self.label();
        self.branch(&short, &narrow, &wide);
        self.begin(&narrow);
        self.scan_bytes(pattern, "0", end, true, found, hits, missing);
        self.begin(&wide);
        let mut position = end.to_owned();
        if lanes == Lanes::Vector {
            let entry = self.block.clone();
            let head = self.label();
            let body = self.label();
            let hit = self.label();
            let step = self.label();
            let exit = self.label();
            let limit = self.fresh();
            let base = self.fresh();
            self.jump(&head);
            self.begin(&head);
            self.instruction(format!(
                "{limit} = phi i64 [ {position}, %{entry} ], [ {base}, %{step} ]"
            ));
            let more = self.value(format!("icmp sge i64 {limit}, 64"));
            self.branch(&more, &body, &exit);
            self.begin(&body);
            self.instruction(format!("{base} = sub i64 {limit}, 64"));
            let mut masks = Vec::new();
            for block in 0..4 {
                let at = if block == 0 {
                    base.clone()
                } else {
                    self.value(format!("add i64 {base}, {}", 16 * block))
                };
                masks.push(self.probe_block(lanes, pattern, &at));
            }
            let any = self.any_lane(&masks);
            self.branch(&any, &hit, &step);
            self.begin(&hit);
            let bits = self.joined_bits(&masks);
            let last = self.marked_byte("i64", 64, 0, &bits, true);
            let index = self.value(format!("add i64 {base}, {last}"));
            hits.push((index, self.block.clone()));
            self.jump(found);
            self.begin(&step);
            self.jump(&head);
            self.begin(&exit);
            position = limit;
        }
        let entry = self.block.clone();
        let head = self.label();
        let body = self.label();
        let hit = self.label();
        let step = self.label();
        let exit = self.label();
        let limit = self.fresh();
        let base = self.fresh();
        self.jump(&head);
        self.begin(&head);
        self.instruction(format!(
            "{limit} = phi i64 [ {position}, %{entry} ], [ {base}, %{step} ]"
        ));
        let more = self.value(format!("icmp sge i64 {limit}, {width}"));
        self.branch(&more, &body, &exit);
        self.begin(&body);
        self.instruction(format!("{base} = sub i64 {limit}, {width}"));
        let mask = self.probe_block(lanes, pattern, &base);
        let bits = self.mask_bits(lanes, &mask);
        let some = self.value(format!("icmp ne {} {bits}, 0", lanes.bits()));
        self.branch(&some, &hit, &step);
        self.begin(&hit);
        let last = self.marked_byte(lanes.bits(), lanes.bit_count(), lanes.shift(), &bits, true);
        let index = self.value(format!("add i64 {base}, {last}"));
        hits.push((index, self.block.clone()));
        self.jump(found);
        self.begin(&step);
        self.jump(&head);
        // The first block starts at 0; its positions from `limit` on were scanned already.
        self.begin(&exit);
        let done = self.value(format!("icmp sle i64 {limit}, 0"));
        let tail = self.label();
        self.branch(&done, missing, &tail);
        self.begin(&tail);
        let mask = self.probe_block(lanes, pattern, "0");
        let bits = self.mask_bits(lanes, &mask);
        let below = self.lane_bits(lanes, &limit);
        let bit = self.value(format!("shl {} 1, {below}", lanes.bits()));
        let keep = self.value(format!("sub {} {bit}, 1", lanes.bits()));
        let kept = self.value(format!("and {} {bits}, {keep}", lanes.bits()));
        let some = self.value(format!("icmp ne {} {kept}, 0", lanes.bits()));
        let hit = self.label();
        self.branch(&some, &hit, missing);
        self.begin(&hit);
        let last = self.marked_byte(lanes.bits(), lanes.bit_count(), lanes.shift(), &kept, true);
        hits.push((last, self.block.clone()));
        self.jump(found);
    }

    /// A count of bytes (below the width) as the shift of their bits, in the type of a mask's bits.
    fn lane_bits(&mut self, lanes: Lanes, count: &str) -> String {
        match lanes {
            Lanes::Vector => self.value(format!("trunc i64 {count} to i16")),
            Lanes::Word => self.value(format!("shl i64 {count}, 3")),
        }
    }

    /// The positions `start .. end` one byte at a time, forward, or from `end - 1` down to 0 (`backward`).
    #[allow(clippy::too_many_arguments)]
    fn scan_bytes(
        &mut self,
        pattern: &Pattern<'_>,
        start: &str,
        end: &str,
        backward: bool,
        found: &str,
        hits: &mut Vec<(String, String)>,
        missing: &str,
    ) {
        let first = if backward {
            self.value(format!("sub i64 {end}, 1"))
        } else {
            start.to_owned()
        };
        let entry = self.block.clone();
        let head = self.label();
        let body = self.label();
        let hit = self.label();
        let step = self.label();
        let position = self.fresh();
        let next = self.fresh();
        self.jump(&head);
        self.begin(&head);
        self.instruction(format!(
            "{position} = phi i64 [ {first}, %{entry} ], [ {next}, %{step} ]"
        ));
        let more = if backward {
            self.value(format!("icmp sge i64 {position}, {start}"))
        } else {
            self.value(format!("icmp slt i64 {position}, {end}"))
        };
        self.branch(&more, &body, missing);
        self.begin(&body);
        let matched = self.probe_byte(pattern, &position);
        self.branch(&matched, &hit, &step);
        self.begin(&hit);
        hits.push((position.clone(), self.block.clone()));
        self.jump(found);
        self.begin(&step);
        let operation = if backward { "sub" } else { "add" };
        self.instruction(format!("{next} = {operation} i64 {position}, 1"));
        self.jump(&head);
    }
}

/// The needle or the haystack of a Two-Way search: its bytes, its last position, and whether the search reads it from
/// the end.
struct View<'a> {
    data: &'a str,
    last: &'a str,
    reverse: bool,
}

/// The phi incoming list of the branches to a block.
fn incoming(hits: &[(String, String)]) -> String {
    hits.iter()
        .map(|(value, block)| format!("[ {value}, %{block} ]"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The index of the case `name` of the `Maybe` that a search returns.
fn maybe_case(module: &CheckedModule, result: &Type, name: &str) -> usize {
    let Type::Union(id, _) = result else {
        unreachable!("a search returns Maybe<i64>")
    };
    module.unions[*id]
        .cases
        .iter()
        .position(|(case, _)| case == name)
        .expect("Maybe has the case")
}
