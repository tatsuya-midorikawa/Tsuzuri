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

/// The element width of a scanned sequence (`u8` for `[ubyte]` / Latin-1 `string`, `u16` for UTF-16 `string`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum ElemWidth {
    U8,
    U16,
}

impl ElemWidth {
    fn ty(self) -> &'static str {
        match self {
            ElemWidth::U8 => "i8",
            ElemWidth::U16 => "i16",
        }
    }

    fn align(self) -> i64 {
        match self {
            ElemWidth::U8 => 1,
            ElemWidth::U16 => 2,
        }
    }
}

/// How a scan reads the elements (`U8` or `U16`) in vectors or 64-bit SWAR words.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Lanes {
    elem: ElemWidth,
    /// `true`: `<16 x i8>` or `<8 x i16>` (every native target and WebAssembly with simd128).
    /// `false`: `i64` SWAR words (WebAssembly without simd128).
    vector: bool,
}

impl Lanes {
    fn new(elem: ElemWidth, vector: bool) -> Self {
        Self { elem, vector }
    }

    fn width(self) -> i64 {
        match (self.elem, self.vector) {
            (ElemWidth::U8, true) => 16,
            (ElemWidth::U8, false) => 8,
            (ElemWidth::U16, true) => 8,
            (ElemWidth::U16, false) => 4,
        }
    }

    fn block(self) -> &'static str {
        match (self.elem, self.vector) {
            (ElemWidth::U8, true) => "<16 x i8>",
            (ElemWidth::U16, true) => "<8 x i16>",
            (_, false) => "i64",
        }
    }

    fn mask(self) -> &'static str {
        match (self.elem, self.vector) {
            (ElemWidth::U8, true) => "<16 x i1>",
            (ElemWidth::U16, true) => "<8 x i1>",
            (_, false) => "i64",
        }
    }

    fn bits(self) -> &'static str {
        match (self.elem, self.vector) {
            (ElemWidth::U8, true) => "i16",
            (ElemWidth::U16, true) => "i8",
            (_, false) => "i64",
        }
    }

    fn bit_count(self) -> i64 {
        match (self.elem, self.vector) {
            (ElemWidth::U8, true) => 16,
            (ElemWidth::U16, true) => 8,
            (_, false) => 64,
        }
    }

    /// The bits of a mask per element, as a shift: 0 in a vector's bits, 3 for `i8` in a word, 4 for `i16`.
    fn shift(self) -> i64 {
        match (self.elem, self.vector) {
            (_, true) => 0,
            (ElemWidth::U8, false) => 3,
            (ElemWidth::U16, false) => 4,
        }
    }

    /// The integer type and bit count holding four consecutive vector masks (`i64` for 4×16, `i32` for 4×8).
    fn quad_bits(self) -> (&'static str, i64) {
        match self.elem {
            ElemWidth::U8 => ("i64", 64),
            ElemWidth::U16 => ("i32", 32),
        }
    }
}

/// `0x7F` in every byte of a word.
const LOW_SEVEN: &str = "9187201950435737471";
/// `0x01` in every byte of a word.
const ONES: &str = "72340172838076673";
/// `0x7FFF` in every 16-bit lane of a word.
const LOW_FIFTEEN: &str = "9223231297218904063";
/// `0x0001` in every 16-bit lane of a word.
const ONES_U16: &str = "281479271743489";

/// What a scan looks for at a position `p`: `data[p + gap] == unit` for each test, all of them or any.
struct Pattern<'a> {
    data: &'a str,
    elem: ElemWidth,
    /// The gap (`None` for 0), the unit (`i8` or `i16`) and the unit repeated over a block.
    tests: Vec<(Option<&'a str>, &'a str, String)>,
    all: bool,
}

impl FunctionEmitter<'_, '_> {
    /// The body of a `Bytes` search; its type `ty` gives the result, a `Maybe<i64>`.
    pub(super) fn bytes_search(&mut self, builtin: Builtin, ty: &Type) -> String {
        use Builtin::*;
        let result = ty.after_arguments(builtin.scheme().parameters.len());
        let vector = !(self.globals.wasm && !self.globals.wasm_simd128);
        let lanes = Lanes::new(ElemWidth::U8, vector);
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
                elem: ElemWidth::U8,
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
            elem: ElemWidth::U8,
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
            ElemWidth::U8,
            reverse,
            "0",
            (&needle, &size),
            (&data, &length),
            found,
            hits,
            missing,
        );
    }

    /// D27/PR40: the body of `String.__find_from`, `String.__rfind`, `String.__split_single`, and
    /// `String.__replace_single`. Supports both UTF-16 (`<8 x i16>` / `i64` SWAR) and compact
    /// Latin-1 (`<16 x i8>` / `i64` SWAR), including mixed pairs in `TSUZURI_STRINGS=compact`.
    pub(super) fn string_search(&mut self, builtin: Builtin, ty: &Type) -> String {
        if builtin == Builtin::StringSplitSingle {
            return self.string_split_single();
        }
        if builtin == Builtin::StringReplaceSingle {
            return self.string_replace_single();
        }
        let reverse = builtin == Builtin::StringRfind;
        let result = ty.after_arguments(builtin.scheme().parameters.len());
        let vector = !(self.globals.wasm && !self.globals.wasm_simd128);
        let found = self.label();
        let missing = self.label();
        let mut hits = Vec::new();

        let (start, needle_arg, text_arg) = if reverse {
            ("0".to_owned(), "%arg0", "%arg1")
        } else {
            ("%arg0".to_owned(), "%arg1", "%arg2")
        };
        let needle_val = self.value(format!("load %tz.string, ptr {needle_arg}"));
        let needle_word = self.value(format!("extractvalue %tz.string {needle_val}, 1"));
        let needle_data = self.string_data_from_ptr(needle_arg, &needle_val, &needle_word);
        let text_val = self.value(format!("load %tz.string, ptr {text_arg}"));
        let text_word = self.value(format!("extractvalue %tz.string {text_val}, 1"));
        let text_data = self.string_data_from_ptr(text_arg, &text_val, &text_word);
        let needle_len = self.string_count(&Type::String, &needle_word);
        let text_len = self.string_count(&Type::String, &text_word);

        if !reverse {
            // Negative start or start > text_len returns None.
            let bad_start = self.value(format!("icmp ugt i64 {start}, {text_len}"));
            let ok_start = self.label();
            self.branch(&bad_start, &missing, &ok_start);
            self.begin(&ok_start);
        }
        let empty = self.value(format!("icmp eq i64 {needle_len}, 0"));
        let nothing = self.label();
        let something = self.label();
        self.branch(&empty, &nothing, &something);
        self.begin(&nothing);
        let empty_pos = if reverse {
            text_len.clone()
        } else {
            start.clone()
        };
        hits.push((empty_pos, self.block.clone()));
        self.jump(&found);

        self.begin(&something);
        let remaining = if reverse {
            text_len.clone()
        } else {
            self.value(format!("sub i64 {text_len}, {start}"))
        };
        let longer = self.value(format!("icmp sgt i64 {needle_len}, {remaining}"));
        let fits = self.label();
        self.branch(&longer, &missing, &fits);
        self.begin(&fits);

        if self.globals.strings == StringForm::Utf16 {
            self.string_search_kernel(
                ElemWidth::U16,
                ElemWidth::U16,
                vector,
                reverse,
                &start,
                (&needle_data, &needle_len),
                (&text_data, &text_len),
                &found,
                &mut hits,
                &missing,
            );
        } else {
            let needle_latin1 = self.string_is_latin1(&needle_word);
            let text_latin1 = self.string_is_latin1(&text_word);
            let text_is_u8 = self.label();
            let text_is_u16 = self.label();
            self.branch(&text_latin1, &text_is_u8, &text_is_u16);

            self.begin(&text_is_u8);
            let u8_u8 = self.label();
            let u16_u8 = self.label();
            self.branch(&needle_latin1, &u8_u8, &u16_u8);

            self.begin(&u8_u8);
            self.string_search_kernel(
                ElemWidth::U8,
                ElemWidth::U8,
                vector,
                reverse,
                &start,
                (&needle_data, &needle_len),
                (&text_data, &text_len),
                &found,
                &mut hits,
                &missing,
            );

            // UTF-16 needle in Latin-1 haystack: any needle unit > 255 cannot match.
            self.begin(&u16_u8);
            let scan_entry = self.block.clone();
            let scan_head = self.label();
            let scan_body = self.label();
            let scan_step = self.label();
            let scan_all_latin1 = self.label();
            let idx = self.fresh();
            let next_idx = self.fresh();
            self.jump(&scan_head);
            self.begin(&scan_head);
            self.instruction(format!(
                "{idx} = phi i64 [ 0, %{scan_entry} ], [ {next_idx}, %{scan_step} ]"
            ));
            let more = self.value(format!("icmp slt i64 {idx}, {needle_len}"));
            self.branch(&more, &scan_body, &scan_all_latin1);
            self.begin(&scan_body);
            let ptr = self.value(format!(
                "getelementptr inbounds i16, ptr {needle_data}, i64 {idx}"
            ));
            let unit = self.value(format!("load i16, ptr {ptr}"));
            let too_wide = self.value(format!("icmp ugt i16 {unit}, 255"));
            self.branch(&too_wide, &missing, &scan_step);
            self.begin(&scan_step);
            self.instruction(format!("{next_idx} = add i64 {idx}, 1"));
            self.jump(&scan_head);
            self.begin(&scan_all_latin1);
            self.string_search_kernel(
                ElemWidth::U16,
                ElemWidth::U8,
                vector,
                reverse,
                &start,
                (&needle_data, &needle_len),
                (&text_data, &text_len),
                &found,
                &mut hits,
                &missing,
            );

            self.begin(&text_is_u16);
            let u8_u16 = self.label();
            let u16_u16 = self.label();
            self.branch(&needle_latin1, &u8_u16, &u16_u16);

            self.begin(&u8_u16);
            self.string_search_kernel(
                ElemWidth::U8,
                ElemWidth::U16,
                vector,
                reverse,
                &start,
                (&needle_data, &needle_len),
                (&text_data, &text_len),
                &found,
                &mut hits,
                &missing,
            );

            self.begin(&u16_u16);
            self.string_search_kernel(
                ElemWidth::U16,
                ElemWidth::U16,
                vector,
                reverse,
                &start,
                (&needle_data, &needle_len),
                (&text_data, &text_len),
                &found,
                &mut hits,
                &missing,
            );
        }

        self.begin(&missing);
        let none = self.construct_value(&result, maybe_case(self.module, &result, "None"), None);
        let llvm_result = self.ty(&result);
        self.instruction(format!("ret {llvm_result} {none}"));
        self.begin(&found);
        let index = self.value(format!("phi i64 {}", incoming(&hits)));
        self.integer_some(&result, &Type::I64, &index)
    }

    /// Dispatches length-1 single-unit scan vs length>=2 Two-Way + packed-pair scan for a fixed
    /// `(needle_elem, hay_elem)` pair, where `1 <= needle_len <= hay_len - start`.
    #[allow(clippy::too_many_arguments)]
    fn string_search_kernel(
        &mut self,
        needle_elem: ElemWidth,
        hay_elem: ElemWidth,
        vector: bool,
        reverse: bool,
        start: &str,
        (needle, size): (&str, &str),
        (data, length): (&str, &str),
        found: &str,
        hits: &mut Vec<(String, String)>,
        missing: &str,
    ) {
        let lanes = Lanes::new(hay_elem, vector);
        let single = self.value(format!("icmp eq i64 {size}, 1"));
        let one = self.label();
        let many = self.label();
        self.branch(&single, &one, &many);
        self.begin(&one);
        let raw = self.value(format!("load {}, ptr {needle}", needle_elem.ty()));
        let unit = self.convert_unit(&raw, needle_elem, hay_elem);
        let splat = self.splat(lanes, &unit);
        let pattern = Pattern {
            data,
            elem: hay_elem,
            tests: vec![(None, unit.as_str(), splat)],
            all: false,
        };
        if reverse {
            self.scan_last(lanes, &pattern, length, found, hits, missing);
        } else {
            self.scan_first(lanes, &pattern, start, length, found, hits, missing);
        }
        self.begin(&many);
        self.two_way(
            lanes,
            needle_elem,
            reverse,
            start,
            (needle, size),
            (data, length),
            found,
            hits,
            missing,
        );
    }

    fn convert_unit(&mut self, value: &str, from: ElemWidth, to: ElemWidth) -> String {
        match (from, to) {
            (ElemWidth::U8, ElemWidth::U16) => self.value(format!("zext i8 {value} to i16")),
            (ElemWidth::U16, ElemWidth::U8) => self.value(format!("trunc i16 {value} to i8")),
            _ => value.to_owned(),
        }
    }

    /// The Two-Way search of the needle (`m >= 2` units) in the haystack (`n >= m` units), in the positions of the
    /// reversed sequence when `reverse`: glibc's `two_way_short_needle` with signed positions (`-1` for its `SIZE_MAX`),
    /// and the pair scan where its memory is 0.
    #[allow(clippy::too_many_arguments)]
    fn two_way(
        &mut self,
        lanes: Lanes,
        needle_elem: ElemWidth,
        reverse: bool,
        start_pos: &str,
        (needle, size): (&str, &str),
        (data, length): (&str, &str),
        found: &str,
        hits: &mut Vec<(String, String)>,
        missing: &str,
    ) {
        let hay_elem = lanes.elem;
        let needle_last = self.value(format!("sub i64 {size}, 1"));
        let data_last = self.value(format!("sub i64 {length}, 1"));
        let needle_view = View {
            data: needle,
            last: &needle_last,
            reverse,
            elem: needle_elem,
        };
        let data_view = View {
            data,
            last: &data_last,
            reverse,
            elem: hay_elem,
        };
        // The critical factorization: the longer of the maximal suffixes for the two orders of the units.
        let (first_suffix, first_period) = self.maximal_suffix(&needle_view, hay_elem, size, false);
        let (second_suffix, second_period) =
            self.maximal_suffix(&needle_view, hay_elem, size, true);
        let first_order = self.value(format!("icmp slt i64 {second_suffix}, {first_suffix}"));
        let first_critical = self.value(format!("add i64 {first_suffix}, 1"));
        let second_critical = self.value(format!("add i64 {second_suffix}, 1"));
        let critical = self.value(format!(
            "select i1 {first_order}, i64 {first_critical}, i64 {second_critical}"
        ));
        let period = self.value(format!(
            "select i1 {first_order}, i64 {first_period}, i64 {second_period}"
        ));
        // The needle is periodic when its left part repeats `period` units later (`period + critical <= m`).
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
        let left = self.view_unit(&needle_view, &index, hay_elem);
        let later = self.value(format!("add i64 {index}, {period}"));
        let right = self.view_unit(&needle_view, &later, hay_elem);
        let same = self.value(format!("icmp eq {} {left}, {right}", hay_elem.ty()));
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
        // keeps no memory; a periodic one shifts by its period and remembers the `m - period` units that match again.
        let right_size = self.value(format!("sub i64 {size}, {critical}"));
        let larger = self.value(format!("icmp sgt i64 {critical}, {right_size}"));
        let half = self.value(format!(
            "select i1 {larger}, i64 {critical}, i64 {right_size}"
        ));
        let beyond = self.value(format!("add i64 {half}, 1"));
        let shift = self.value(format!("select i1 {periodic}, i64 {period}, i64 {beyond}"));
        let repeated = self.value(format!("sub i64 {size}, {period}"));
        let keep = self.value(format!("select i1 {periodic}, i64 {repeated}, i64 0"));
        // The pair scan reads the original units: the needle's first unit at a position and its last unit `m - 1`
        // units later.
        let first_raw = self.value(format!("load {}, ptr {needle}", needle_elem.ty()));
        let first_unit = self.convert_unit(&first_raw, needle_elem, hay_elem);
        let last_pointer = self.value(format!(
            "getelementptr inbounds {}, ptr {needle}, i64 {needle_last}",
            needle_elem.ty()
        ));
        let last_raw = self.value(format!("load {}, ptr {last_pointer}", needle_elem.ty()));
        let last_unit = self.convert_unit(&last_raw, needle_elem, hay_elem);
        let first_splat = self.splat(lanes, &first_unit);
        let last_splat = self.splat(lanes, &last_unit);
        let pattern = Pattern {
            data,
            elem: hay_elem,
            tests: vec![
                (None, first_unit.as_str(), first_splat),
                (Some(needle_last.as_str()), last_unit.as_str(), last_splat),
            ],
            all: true,
        };
        let limit = self.value(format!("sub i64 {length}, {size}"));
        let position = self.slot(&Type::I64);
        let memory = self.slot(&Type::I64);
        let scans = self.slot(&Type::I64);
        let skipped = self.slot(&Type::I64);
        let initial_pos = if reverse { "0" } else { start_pos };
        self.instruction(format!("store i64 {initial_pos}, ptr {position}"));
        for slot in [&memory, &scans, &skipped] {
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
        let expected = self.view_unit(&needle_view, &index, hay_elem);
        let offset = self.value(format!("add i64 {index}, {at}"));
        let actual = self.view_unit(&data_view, &offset, hay_elem);
        let same = self.value(format!("icmp eq {} {expected}, {actual}", hay_elem.ty()));
        self.branch(&same, &step, &done);
        self.begin(&step);
        self.instruction(format!("{next} = add i64 {index}, 1"));
        self.jump(&head);
        self.begin(&done);
        let whole = self.value(format!("icmp sge i64 {index}, {size}"));
        let left_part = self.label();
        let mismatch = self.label();
        self.branch(&whole, &left_part, &mismatch);
        // A mismatch at `index` of the right part: no occurrence starts before `index - critical + 1` units later.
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
        let expected = self.view_unit(&needle_view, &index, hay_elem);
        let offset = self.value(format!("add i64 {index}, {at}"));
        let actual = self.view_unit(&data_view, &offset, hay_elem);
        let same = self.value(format!("icmp eq {} {expected}, {actual}", hay_elem.ty()));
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

    /// The maximal suffix of the needle of `size` units for the unsigned order of the units (`greater` reverses it):
    /// the position before the suffix (`-1` for the whole needle) and the suffix's period, as glibc's
    /// `critical_factorization` computes each of them.
    fn maximal_suffix(
        &mut self,
        view: &View<'_>,
        target_elem: ElemWidth,
        size: &str,
        greater: bool,
    ) -> (String, String) {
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
        let a = self.view_unit(view, &jk, target_elem);
        let at = self.value(format!("add i64 {start}, {k}"));
        let b = self.view_unit(view, &at, target_elem);
        let order = if greater { "ugt" } else { "ult" };
        let below = self.value(format!("icmp {order} {} {a}, {b}", target_elem.ty()));
        self.branch(&below, &smaller, &other);
        // The suffix is smaller: the period is the whole prefix so far.
        self.begin(&smaller);
        let longer = self.value(format!("sub i64 {jk}, {start}"));
        self.instruction(format!("store i64 {jk}, ptr {index}"));
        self.instruction(format!("store i64 1, ptr {offset}"));
        self.instruction(format!("store i64 {longer}, ptr {period}"));
        self.jump(&head);
        self.begin(&other);
        let equal = self.value(format!("icmp eq {} {a}, {b}", target_elem.ty()));
        self.branch(&equal, &same, &larger);
        // The same unit: advance through the current period.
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

    /// The unit at `index` of the view, converted to `target_elem`.
    fn view_unit(&mut self, view: &View<'_>, index: &str, target_elem: ElemWidth) -> String {
        let position = if view.reverse {
            self.value(format!("sub i64 {}, {index}", view.last))
        } else {
            index.to_owned()
        };
        let pointer = self.value(format!(
            "getelementptr inbounds {}, ptr {}, i64 {position}",
            view.elem.ty(),
            view.data
        ));
        let raw = self.value(format!("load {}, ptr {pointer}", view.elem.ty()));
        self.convert_unit(&raw, view.elem, target_elem)
    }

    /// `unit` in every lane of a block.
    fn splat(&mut self, lanes: Lanes, unit: &str) -> String {
        match (lanes.elem, lanes.vector) {
            (ElemWidth::U8, true) => {
                let first = self.value(format!("insertelement <16 x i8> poison, i8 {unit}, i64 0"));
                self.value(format!(
                    "shufflevector <16 x i8> {first}, <16 x i8> poison, <16 x i32> zeroinitializer"
                ))
            }
            (ElemWidth::U16, true) => {
                let first =
                    self.value(format!("insertelement <8 x i16> poison, i16 {unit}, i64 0"));
                self.value(format!(
                    "shufflevector <8 x i16> {first}, <8 x i16> poison, <8 x i32> zeroinitializer"
                ))
            }
            (ElemWidth::U8, false) => {
                let wide = self.value(format!("zext i8 {unit} to i64"));
                self.value(format!("mul i64 {wide}, {ONES}"))
            }
            (ElemWidth::U16, false) => {
                let wide = self.value(format!("zext i16 {unit} to i64"));
                self.value(format!("mul i64 {wide}, {ONES_U16}"))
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
                        "getelementptr inbounds {}, ptr {}, i64 {at}",
                        pattern.elem.ty(),
                        pattern.data
                    ));
                    let block = self.value(format!(
                        "load {}, ptr {pointer}, align {}",
                        lanes.block(),
                        pattern.elem.align()
                    ));
                    loaded.push((*gap, block.clone()));
                    block
                }
            };
            let matched = if lanes.vector {
                self.value(format!("icmp eq {} {block}, {splat}", lanes.block()))
            } else {
                // Zero-lane detection in an `i64` SWAR word (Hacker's Delight 6-1): the top bit of each lane
                // (bit 7 for `i8`, bit 15 for `i16`) is set iff the lane is 0, with no carry across lanes.
                let low_mask = match lanes.elem {
                    ElemWidth::U8 => LOW_SEVEN,
                    ElemWidth::U16 => LOW_FIFTEEN,
                };
                let difference = self.value(format!("xor i64 {block}, {splat}"));
                let low = self.value(format!("and i64 {difference}, {low_mask}"));
                let carried = self.value(format!("add i64 {low}, {low_mask}"));
                let nonzero = self.value(format!("or i64 {carried}, {difference}"));
                let marked = self.value(format!("or i64 {nonzero}, {low_mask}"));
                self.value(format!("xor i64 {marked}, -1"))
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
    fn probe_unit(&mut self, pattern: &Pattern<'_>, position: &str) -> String {
        let mut result: Option<String> = None;
        for (gap, unit, _) in &pattern.tests {
            let at = match gap {
                Some(gap) => self.value(format!("add i64 {position}, {gap}")),
                None => position.to_owned(),
            };
            let pointer = self.value(format!(
                "getelementptr inbounds {}, ptr {}, i64 {at}",
                pattern.elem.ty(),
                pattern.data
            ));
            let value = self.value(format!("load {}, ptr {pointer}", pattern.elem.ty()));
            let matched = self.value(format!("icmp eq {} {value}, {unit}", pattern.elem.ty()));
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
        if lanes.vector {
            self.value(format!(
                "bitcast {} {mask} to {}",
                lanes.mask(),
                lanes.bits()
            ))
        } else {
            mask.to_owned()
        }
    }

    /// The first (or, `last`, the last) element that nonzero `bits` mark, as an `i64` from the block's first element.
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

    /// The joined bits (`i64` for 4×`<16 x i1>`, `i32` for 4×`<8 x i1>`) of four consecutive vector masks.
    fn joined_bits(&mut self, lanes: Lanes, masks: &[String]) -> String {
        let (quad_ty, _) = lanes.quad_bits();
        let lane_bits = lanes.bit_count();
        let mut joined: Option<String> = None;
        for (index, mask) in masks.iter().enumerate() {
            let bits = self.value(format!(
                "bitcast {} {mask} to {}",
                lanes.mask(),
                lanes.bits()
            ));
            let wide = self.value(format!("zext {} {bits} to {quad_ty}", lanes.bits()));
            let placed = if index == 0 {
                wide
            } else {
                self.value(format!(
                    "shl {quad_ty} {wide}, {}",
                    lane_bits * index as i64
                ))
            };
            joined = Some(match joined {
                None => placed,
                Some(previous) => self.value(format!("or {quad_ty} {previous}, {placed}")),
            });
        }
        joined.expect("four masks")
    }

    /// Whether any of the four vector masks has a set lane: one horizontal reduction of their union.
    fn any_lane(&mut self, lanes: Lanes, masks: &[String]) -> String {
        let mut union = masks[0].clone();
        for mask in &masks[1..] {
            union = self.value(format!("or {} {union}, {mask}", lanes.mask()));
        }
        let name = match lanes.elem {
            ElemWidth::U8 => "@llvm.vector.reduce.or.v16i1",
            ElemWidth::U16 => "@llvm.vector.reduce.or.v8i1",
        };
        self.intrinsics
            .insert(format!("declare i1 {name}({})", lanes.mask()));
        self.value(format!("call i1 {name}({} {union})", lanes.mask()))
    }

    /// Branches to `found` with the first position of `start .. end` where the pattern holds (each branch adds its
    /// position and block to `hits`), or to `missing`. A start at or past the end finds nothing. The probe of a block
    /// at `offset` reads `offset .. offset + width` of each test's elements, which the pattern's buffer holds whenever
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
        if lanes.vector {
            // Four blocks per step while `4 * width` positions remain, with one reduction of their union.
            let quad = 4 * width;
            let (quad_ty, quad_bits) = lanes.quad_bits();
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
            let more = self.value(format!("icmp sge i64 {rest}, {quad}"));
            self.branch(&more, &body, &exit);
            self.begin(&body);
            let mut masks = Vec::new();
            for block in 0..4 {
                let at = if block == 0 {
                    offset.clone()
                } else {
                    self.value(format!("add i64 {offset}, {}", width * block))
                };
                masks.push(self.probe_block(lanes, pattern, &at));
            }
            let any = self.any_lane(lanes, &masks);
            self.branch(&any, &hit, &step);
            self.begin(&hit);
            let bits = self.joined_bits(lanes, &masks);
            let first = self.marked_byte(quad_ty, quad_bits, 0, &bits, false);
            let index = self.value(format!("add i64 {offset}, {first}"));
            hits.push((index, self.block.clone()));
            self.jump(found);
            self.begin(&step);
            self.instruction(format!("{next} = add i64 {offset}, {quad}"));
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
        if lanes.vector {
            let quad = 4 * width;
            let (quad_ty, quad_bits) = lanes.quad_bits();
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
            let more = self.value(format!("icmp sge i64 {limit}, {quad}"));
            self.branch(&more, &body, &exit);
            self.begin(&body);
            self.instruction(format!("{base} = sub i64 {limit}, {quad}"));
            let mut masks = Vec::new();
            for block in 0..4 {
                let at = if block == 0 {
                    base.clone()
                } else {
                    self.value(format!("add i64 {base}, {}", width * block))
                };
                masks.push(self.probe_block(lanes, pattern, &at));
            }
            let any = self.any_lane(lanes, &masks);
            self.branch(&any, &hit, &step);
            self.begin(&hit);
            let bits = self.joined_bits(lanes, &masks);
            let last = self.marked_byte(quad_ty, quad_bits, 0, &bits, true);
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

    /// A count of elements (below the width) as the shift of their bits, in the type of a mask's bits.
    fn lane_bits(&mut self, lanes: Lanes, count: &str) -> String {
        match (lanes.elem, lanes.vector) {
            (ElemWidth::U8, true) => self.value(format!("trunc i64 {count} to i16")),
            (ElemWidth::U16, true) => self.value(format!("trunc i64 {count} to i8")),
            (ElemWidth::U8, false) => self.value(format!("shl i64 {count}, 3")),
            (ElemWidth::U16, false) => self.value(format!("shl i64 {count}, 4")),
        }
    }

    /// The positions `start .. end` one element at a time, forward, or from `end - 1` down to 0 (`backward`).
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
        let matched = self.probe_unit(pattern, &position);
        self.branch(&matched, &hit, &step);
        self.begin(&hit);
        hits.push((position.clone(), self.block.clone()));
        self.jump(found);
        self.begin(&step);
        let operation = if backward { "sub" } else { "add" };
        self.instruction(format!("{next} = {operation} i64 {position}, 1"));
        self.jump(&head);
    }

    /// PR40: appends one match position `hit_pos` into the dynamic offset buffer backed initially
    /// by `stack_buf` (64 `i64` entries) and grown via `@tz.alloc` / `@tz.realloc` on overflow.
    fn emit_push_offset(
        &mut self,
        stack_buf: &str,
        ptr_slot: &str,
        cap_slot: &str,
        count_slot: &str,
        hit_pos: &str,
    ) {
        self.intrinsics.insert(
            "declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)".into(),
        );
        let c = self.value(format!("load i64, ptr {count_slot}"));
        let cap = self.value(format!("load i64, ptr {cap_slot}"));
        let need_grow = self.value(format!("icmp eq i64 {c}, {cap}"));
        let grow = self.label();
        let grow_from_stack = self.label();
        let grow_from_heap = self.label();
        let grow_done = self.label();
        let store_hit = self.label();
        self.branch(&need_grow, &grow, &store_hit);

        self.begin(&grow);
        let new_cap = self.value(format!("shl i64 {cap}, 1"));
        let new_bytes = self.value(format!("shl i64 {new_cap}, 3"));
        let cur_ptr = self.value(format!("load ptr, ptr {ptr_slot}"));
        let is_stack = self.value(format!("icmp eq ptr {cur_ptr}, {stack_buf}"));
        self.branch(&is_stack, &grow_from_stack, &grow_from_heap);

        self.begin(&grow_from_stack);
        let alloc_ptr = self.value(format!("call ptr @tz.alloc(i64 {new_bytes})"));
        self.instruction(format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {alloc_ptr}, ptr {stack_buf}, i64 512, i1 false)"
        ));
        let stack_end = self.block.clone();
        self.jump(&grow_done);

        self.begin(&grow_from_heap);
        let old_bytes = self.value(format!("shl i64 {cap}, 3"));
        let realloc_ptr = self.value(format!(
            "call ptr @tz.realloc(ptr {cur_ptr}, i64 {old_bytes}, i64 {new_bytes})"
        ));
        let heap_end = self.block.clone();
        self.jump(&grow_done);

        self.begin(&grow_done);
        let next_ptr = self.value(format!(
            "phi ptr [ {alloc_ptr}, %{stack_end} ], [ {realloc_ptr}, %{heap_end} ]"
        ));
        self.instruction(format!("store ptr {next_ptr}, ptr {ptr_slot}"));
        self.instruction(format!("store i64 {new_cap}, ptr {cap_slot}"));
        self.jump(&store_hit);

        self.begin(&store_hit);
        let buf = self.value(format!("load ptr, ptr {ptr_slot}"));
        let off_ptr = self.value(format!("getelementptr inbounds i64, ptr {buf}, i64 {c}"));
        self.instruction(format!("store i64 {hit_pos}, ptr {off_ptr}"));
        let c_next = self.value(format!("add i64 {c}, 1"));
        self.instruction(format!("store i64 {c_next}, ptr {count_slot}"));
    }

    /// PR40: frees the overflow offset buffer when `offsets_ptr` outgrew `stack_buf`.
    fn free_overflow_offsets(&mut self, stack_buf: &str, offsets_ptr: &str) {
        let on_heap = self.value(format!("icmp ne ptr {offsets_ptr}, {stack_buf}"));
        let do_free = self.label();
        let after_free = self.label();
        self.branch(&on_heap, &do_free, &after_free);
        self.begin(&do_free);
        self.instruction(format!("call void @tz.free(ptr {offsets_ptr})"));
        self.jump(&after_free);
        self.begin(&after_free);
    }

    /// PR40: scans `0 .. txt_len` in 16-byte SIMD (or `i64` SWAR) blocks + scalar tail, recording
    /// every match position in a single pass into `offsets_buf: [64 x i64]` (spilling to a
    /// growable heap buffer only when more than 64 matches occur). Returns `(count, offsets_ptr)`.
    fn scan_single_unit_offsets(
        &mut self,
        lanes: Lanes,
        pattern: &Pattern<'_>,
        txt_len: &str,
        offsets_buf: &str,
    ) -> (String, String) {
        const STACK_CAP: i64 = 64;
        let width = lanes.width();
        let bits_ty = lanes.bits();
        let bits_type_ir = match bits_ty {
            "i8" => Type::Integer(8, false),
            "i16" => Type::Integer(16, false),
            _ => Type::I64,
        };
        let pos_slot = self.spill(&Type::I64, "0");
        let count_slot = self.spill(&Type::I64, "0");
        let cap_slot = self.spill(&Type::I64, &STACK_CAP.to_string());
        let ptr_slot = self.fresh();
        self.allocas
            .push(format!("{ptr_slot} = alloca ptr, align 8"));
        self.instruction(format!("store ptr {offsets_buf}, ptr {ptr_slot}"));
        let bits_slot = self.slot(&bits_type_ir);

        let vec_head = self.label();
        let vec_body = self.label();
        let vec_extract_init = self.label();
        let vec_extract = self.label();
        let vec_extract_one = self.label();
        let vec_step = self.label();
        let tail_head = self.label();
        let tail_body = self.label();
        let tail_hit = self.label();
        let tail_step = self.label();
        let done = self.label();

        self.jump(&vec_head);
        self.begin(&vec_head);
        let pos = self.value(format!("load i64, ptr {pos_slot}"));
        let rem = self.value(format!("sub i64 {txt_len}, {pos}"));
        let can_vec = self.value(format!("icmp uge i64 {rem}, {width}"));
        self.branch(&can_vec, &vec_body, &tail_head);

        self.begin(&vec_body);
        let mask = self.probe_block(lanes, pattern, &pos);
        let bits = self.mask_bits(lanes, &mask);
        let has_hit = self.value(format!("icmp ne {bits_ty} {bits}, 0"));
        self.branch(&has_hit, &vec_extract_init, &vec_step);

        self.begin(&vec_extract_init);
        self.instruction(format!("store {bits_ty} {bits}, ptr {bits_slot}"));
        self.jump(&vec_extract);

        self.begin(&vec_extract);
        let rem_bits = self.value(format!("load {bits_ty}, ptr {bits_slot}"));
        let more_bits = self.value(format!("icmp ne {bits_ty} {rem_bits}, 0"));
        self.branch(&more_bits, &vec_extract_one, &vec_step);

        self.begin(&vec_extract_one);
        let lane_idx =
            self.marked_byte(bits_ty, lanes.bit_count(), lanes.shift(), &rem_bits, false);
        let hit_pos = self.value(format!("add i64 {pos}, {lane_idx}"));
        self.emit_push_offset(offsets_buf, &ptr_slot, &cap_slot, &count_slot, &hit_pos);
        let bits_m1 = self.value(format!("sub {bits_ty} {rem_bits}, 1"));
        let cleared = self.value(format!("and {bits_ty} {rem_bits}, {bits_m1}"));
        self.instruction(format!("store {bits_ty} {cleared}, ptr {bits_slot}"));
        self.jump(&vec_extract);

        self.begin(&vec_step);
        let next_pos = self.value(format!("add i64 {pos}, {width}"));
        self.instruction(format!("store i64 {next_pos}, ptr {pos_slot}"));
        self.jump(&vec_head);

        self.begin(&tail_head);
        let tpos = self.value(format!("load i64, ptr {pos_slot}"));
        let more_tail = self.value(format!("icmp ult i64 {tpos}, {txt_len}"));
        self.branch(&more_tail, &tail_body, &done);

        self.begin(&tail_body);
        let matched = self.probe_unit(pattern, &tpos);
        self.branch(&matched, &tail_hit, &tail_step);

        self.begin(&tail_hit);
        self.emit_push_offset(offsets_buf, &ptr_slot, &cap_slot, &count_slot, &tpos);
        self.jump(&tail_step);

        self.begin(&tail_step);
        let tpos_next = self.value(format!("add i64 {tpos}, 1"));
        self.instruction(format!("store i64 {tpos_next}, ptr {pos_slot}"));
        self.jump(&tail_head);

        self.begin(&done);
        let count = self.value(format!("load i64, ptr {count_slot}"));
        let ptr = self.value(format!("load ptr, ptr {ptr_slot}"));
        (count, ptr)
    }

    /// PR40: body of `String.__split_single` (1-code-unit separator `%arg0`, text `%arg1`).
    fn string_split_single(&mut self) -> String {
        let sep_val = self.value("load %tz.string, ptr %arg0");
        let sep_word = self.value(format!("extractvalue %tz.string {sep_val}, 1"));
        let sep_data = self.string_data_from_ptr("%arg0", &sep_val, &sep_word);
        let txt_val = self.value("load %tz.string, ptr %arg1");
        let txt_word = self.value(format!("extractvalue %tz.string {txt_val}, 1"));
        let txt_data = self.string_data_from_ptr("%arg1", &txt_val, &txt_word);
        let txt_len = self.string_count(&Type::String, &txt_word);
        let sep_unit = if self.globals.strings == StringForm::Compact {
            self.string_unit(&sep_data, &sep_word, "0")
        } else {
            self.value(format!("load i16, ptr {sep_data}"))
        };
        if self.globals.strings == StringForm::Compact {
            let txt_latin1 = self.string_is_latin1(&txt_word);
            let is_latin1 = self.label();
            let no_match = self.label();
            let u8_scan = self.label();
            let is_utf16 = self.label();
            self.branch(&txt_latin1, &is_latin1, &is_utf16);

            self.begin(&is_latin1);
            let too_wide = self.value(format!("icmp ugt i16 {sep_unit}, 255"));
            self.branch(&too_wide, &no_match, &u8_scan);

            self.begin(&no_match);
            let (single_arr, single_data) = self.allocate_array(&Type::String, "1");
            let cloned = self.clone_value(&Type::String, &txt_val);
            self.instruction(format!("store %tz.string {cloned}, ptr {single_data}"));
            self.instruction(format!("ret %tz.array {single_arr}"));

            self.begin(&u8_scan);
            let sep_byte = self.value(format!("trunc i16 {sep_unit} to i8"));
            let u8_res = self.emit_single_unit_split(
                ElemWidth::U8,
                &txt_data,
                &txt_word,
                &txt_len,
                &sep_byte,
            );
            self.instruction(format!("ret %tz.array {u8_res}"));

            self.begin(&is_utf16);
            self.emit_single_unit_split(ElemWidth::U16, &txt_data, &txt_word, &txt_len, &sep_unit)
        } else {
            self.emit_single_unit_split(ElemWidth::U16, &txt_data, &txt_word, &txt_len, &sep_unit)
        }
    }

    fn emit_single_unit_split(
        &mut self,
        elem: ElemWidth,
        txt_data: &str,
        txt_word: &str,
        txt_len: &str,
        sep_val: &str,
    ) -> String {
        let vector = !(self.globals.wasm && !self.globals.wasm_simd128);
        let lanes = Lanes::new(elem, vector);
        let splat = self.splat(lanes, sep_val);
        let pattern = Pattern {
            data: txt_data,
            elem,
            tests: vec![(None, sep_val, splat)],
            all: false,
        };
        let offsets_buf = self.fresh();
        self.allocas
            .push(format!("{offsets_buf} = alloca [64 x i64], align 16"));

        let (total_matches, offsets_ptr) =
            self.scan_single_unit_offsets(lanes, &pattern, txt_len, &offsets_buf);
        let total_parts = self.value(format!("add i64 {total_matches}, 1"));
        let (result_arr, result_data) = self.allocate_array(&Type::String, &total_parts);

        let start_slot = self.spill(&Type::I64, "0");
        let k_slot = self.spill(&Type::I64, "0");
        let fill_head = self.label();
        let fill_body = self.label();
        let write_final = self.label();

        self.jump(&fill_head);
        self.begin(&fill_head);
        let k = self.value(format!("load i64, ptr {k_slot}"));
        let more_buf = self.value(format!("icmp ult i64 {k}, {total_matches}"));
        self.branch(&more_buf, &fill_body, &write_final);

        self.begin(&fill_body);
        let off_ptr = self.value(format!(
            "getelementptr inbounds i64, ptr {offsets_ptr}, i64 {k}"
        ));
        let end_pos = self.value(format!("load i64, ptr {off_ptr}"));
        let start_pos = self.value(format!("load i64, ptr {start_slot}"));
        let piece = self.value(format!(
            "call %tz.string @tz.string.slice(ptr {txt_data}, i64 {txt_word}, i64 {start_pos}, i64 {end_pos})"
        ));
        let out_ptr = self.value(format!(
            "getelementptr inbounds %tz.string, ptr {result_data}, i64 {k}"
        ));
        self.instruction(format!("store %tz.string {piece}, ptr {out_ptr}"));
        let next_start = self.value(format!("add i64 {end_pos}, 1"));
        self.instruction(format!("store i64 {next_start}, ptr {start_slot}"));
        let k_next = self.value(format!("add i64 {k}, 1"));
        self.instruction(format!("store i64 {k_next}, ptr {k_slot}"));
        self.jump(&fill_head);

        self.begin(&write_final);
        self.free_overflow_offsets(&offsets_buf, &offsets_ptr);
        let final_start = self.value(format!("load i64, ptr {start_slot}"));
        let final_piece = self.value(format!(
            "call %tz.string @tz.string.slice(ptr {txt_data}, i64 {txt_word}, i64 {final_start}, i64 {txt_len})"
        ));
        let last_ptr = self.value(format!(
            "getelementptr inbounds %tz.string, ptr {result_data}, i64 {total_matches}"
        ));
        self.instruction(format!("store %tz.string {final_piece}, ptr {last_ptr}"));
        result_arr
    }

    /// PR40: body of `String.__replace_single` (1-code-unit needle `%arg0`, replacement `%arg1`,
    /// text `%arg2`).
    fn string_replace_single(&mut self) -> String {
        let needle_val = self.value("load %tz.string, ptr %arg0");
        let needle_word = self.value(format!("extractvalue %tz.string {needle_val}, 1"));
        let needle_data = self.string_data_from_ptr("%arg0", &needle_val, &needle_word);
        let repl_val = self.value("load %tz.string, ptr %arg1");
        let repl_word = self.value(format!("extractvalue %tz.string {repl_val}, 1"));
        let repl_data = self.string_data_from_ptr("%arg1", &repl_val, &repl_word);
        let repl_len = self.string_count(&Type::String, &repl_word);
        let txt_val = self.value("load %tz.string, ptr %arg2");
        let txt_word = self.value(format!("extractvalue %tz.string {txt_val}, 1"));
        let txt_data = self.string_data_from_ptr("%arg2", &txt_val, &txt_word);
        let txt_len = self.string_count(&Type::String, &txt_word);
        let needle_unit = if self.globals.strings == StringForm::Compact {
            self.string_unit(&needle_data, &needle_word, "0")
        } else {
            self.value(format!("load i16, ptr {needle_data}"))
        };
        if self.globals.strings == StringForm::Compact {
            let txt_latin1 = self.string_is_latin1(&txt_word);
            let is_latin1 = self.label();
            let no_match = self.label();
            let u8_scan = self.label();
            let is_utf16 = self.label();
            self.branch(&txt_latin1, &is_latin1, &is_utf16);

            self.begin(&is_latin1);
            let too_wide = self.value(format!("icmp ugt i16 {needle_unit}, 255"));
            self.branch(&too_wide, &no_match, &u8_scan);

            self.begin(&no_match);
            let cloned = self.clone_value(&Type::String, &txt_val);
            self.instruction(format!("ret %tz.string {cloned}"));

            self.begin(&u8_scan);
            let needle_byte = self.value(format!("trunc i16 {needle_unit} to i8"));
            let u8_res = self.emit_single_unit_replace(
                ElemWidth::U8,
                (&txt_data, &txt_word, &txt_len),
                &needle_byte,
                (&repl_data, &repl_word, &repl_len),
            );
            self.instruction(format!("ret %tz.string {u8_res}"));

            self.begin(&is_utf16);
            self.emit_single_unit_replace(
                ElemWidth::U16,
                (&txt_data, &txt_word, &txt_len),
                &needle_unit,
                (&repl_data, &repl_word, &repl_len),
            )
        } else {
            self.emit_single_unit_replace(
                ElemWidth::U16,
                (&txt_data, &txt_word, &txt_len),
                &needle_unit,
                (&repl_data, &repl_word, &repl_len),
            )
        }
    }

    fn emit_single_unit_replace(
        &mut self,
        txt_elem: ElemWidth,
        (txt_data, txt_word, txt_len): (&str, &str, &str),
        needle_val: &str,
        (repl_data, repl_word, repl_len): (&str, &str, &str),
    ) -> String {
        let vector = !(self.globals.wasm && !self.globals.wasm_simd128);
        let lanes = Lanes::new(txt_elem, vector);
        let splat = self.splat(lanes, needle_val);
        let pattern = Pattern {
            data: txt_data,
            elem: txt_elem,
            tests: vec![(None, needle_val, splat)],
            all: false,
        };
        let offsets_buf = self.fresh();
        self.allocas
            .push(format!("{offsets_buf} = alloca [64 x i64], align 16"));

        let (total_matches, offsets_ptr) =
            self.scan_single_unit_offsets(lanes, &pattern, txt_len, &offsets_buf);
        let none_found = self.value(format!("icmp eq i64 {total_matches}, 0"));
        let ret_clone = self.label();
        let build = self.label();
        self.branch(&none_found, &ret_clone, &build);

        self.begin(&ret_clone);
        let cloned = self.value(format!(
            "call %tz.string @tz.string.new(ptr {txt_data}, i64 {txt_word})"
        ));
        self.instruction(format!("ret %tz.string {cloned}"));

        self.begin(&build);
        self.intrinsics
            .insert("declare { i64, i1 } @llvm.umul.with.overflow.i64(i64, i64)".into());
        let mul = self.value(format!(
            "call {{ i64, i1 }} @llvm.umul.with.overflow.i64(i64 {total_matches}, i64 {repl_len})"
        ));
        let inserted = self.value(format!("extractvalue {{ i64, i1 }} {mul}, 0"));
        let mul_ovf = self.value(format!("extractvalue {{ i64, i1 }} {mul}, 1"));
        let no_ovf = self.value(format!("xor i1 {mul_ovf}, true"));
        let ins_ok = self.value(format!("icmp ule i64 {inserted}, 9007199254740991"));
        let mul_ok = self.value(format!("and i1 {no_ovf}, {ins_ok}"));
        self.guard(&mul_ok, TrapKind::AllocationSize);
        let base_len = self.value(format!("sub i64 {txt_len}, {total_matches}"));
        let out_len = self.value(format!("add i64 {base_len}, {inserted}"));
        let len_ok = self.value(format!("icmp ule i64 {out_len}, 9007199254740991"));
        self.guard(&len_ok, TrapKind::AllocationSize);
        let empty_out = self.value(format!("icmp eq i64 {out_len}, 0"));
        let ret_empty = self.label();
        let write_out = self.label();
        self.branch(&empty_out, &ret_empty, &write_out);

        self.begin(&ret_empty);
        self.free_overflow_offsets(&offsets_buf, &offsets_ptr);
        self.instruction("ret %tz.string zeroinitializer");

        self.begin(&write_out);

        // Dispatch output encoding once outside all copy loops: Latin-1 when txt is U8 and repl
        // is Latin-1/empty; UTF-16 otherwise.
        if txt_elem == ElemWidth::U8 {
            let repl_latin1 = self.string_is_latin1(repl_word);
            let repl_empty = self.value(format!("icmp eq i64 {repl_len}, 0"));
            let out_latin1 = self.value(format!("or i1 {repl_latin1}, {repl_empty}"));
            let latin1_path = self.label();
            let wide_path = self.label();
            self.branch(&out_latin1, &latin1_path, &wide_path);

            self.begin(&latin1_path);
            let res_l1 = self.emit_replace_write(
                &offsets_buf,
                &offsets_ptr,
                &total_matches,
                &out_len,
                txt_data,
                txt_len,
                repl_data,
                repl_len,
                ElemWidth::U8,
                ElemWidth::U8,
                ElemWidth::U8,
            );
            self.instruction(format!("ret %tz.string {res_l1}"));

            self.begin(&wide_path);
            self.emit_replace_write(
                &offsets_buf,
                &offsets_ptr,
                &total_matches,
                &out_len,
                txt_data,
                txt_len,
                repl_data,
                repl_len,
                ElemWidth::U8,
                ElemWidth::U16,
                ElemWidth::U16,
            )
        } else if self.globals.strings == StringForm::Compact {
            let repl_latin1 = self.string_is_latin1(repl_word);
            let repl_l1 = self.label();
            let repl_u16 = self.label();
            self.branch(&repl_latin1, &repl_l1, &repl_u16);

            self.begin(&repl_l1);
            let res_a = self.emit_replace_write(
                &offsets_buf,
                &offsets_ptr,
                &total_matches,
                &out_len,
                txt_data,
                txt_len,
                repl_data,
                repl_len,
                ElemWidth::U16,
                ElemWidth::U8,
                ElemWidth::U16,
            );
            self.instruction(format!("ret %tz.string {res_a}"));

            self.begin(&repl_u16);
            self.emit_replace_write(
                &offsets_buf,
                &offsets_ptr,
                &total_matches,
                &out_len,
                txt_data,
                txt_len,
                repl_data,
                repl_len,
                ElemWidth::U16,
                ElemWidth::U16,
                ElemWidth::U16,
            )
        } else {
            self.emit_replace_write(
                &offsets_buf,
                &offsets_ptr,
                &total_matches,
                &out_len,
                txt_data,
                txt_len,
                repl_data,
                repl_len,
                ElemWidth::U16,
                ElemWidth::U16,
                ElemWidth::U16,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_replace_write(
        &mut self,
        offsets_buf: &str,
        offsets_ptr: &str,
        total_matches: &str,
        out_len: &str,
        txt_data: &str,
        txt_len: &str,
        repl_data: &str,
        repl_len: &str,
        txt_elem: ElemWidth,
        repl_elem: ElemWidth,
        out_elem: ElemWidth,
    ) -> String {
        let (out_str, out_data, sso_out) = if self.uses_sso() {
            let out_slot = self.fresh();
            self.allocas
                .push(format!("{out_slot} = alloca %tz.string, align 8"));
            let max_inl = if out_elem == ElemWidth::U8 {
                strings::INLINE_LATIN1_MAX
            } else {
                strings::INLINE_UTF16_MAX
            };
            let use_inl = self.value(format!("icmp ule i64 {out_len}, {max_inl}"));
            let alloc_inl = self.label();
            let alloc_heap = self.label();
            let alloc_done = self.label();
            self.branch(&use_inl, &alloc_inl, &alloc_heap);
            self.begin(&alloc_inl);
            self.instruction(format!(
                "store %tz.string zeroinitializer, ptr {out_slot}, align 8"
            ));
            let inl_end = self.block.clone();
            self.jump(&alloc_done);
            self.begin(&alloc_heap);
            let heap_str = if out_elem == ElemWidth::U8 {
                self.value(format!(
                    "call %tz.string @tz.string.allocate_latin1(i64 {out_len})"
                ))
            } else {
                self.value(format!(
                    "call %tz.string @tz.string.allocate(i64 {out_len})"
                ))
            };
            let heap_data = self.value(format!("extractvalue %tz.string {heap_str}, 0"));
            let heap_end = self.block.clone();
            self.jump(&alloc_done);
            self.begin(&alloc_done);
            let str_phi = self.value(format!(
                "phi %tz.string [ zeroinitializer, %{inl_end} ], [ {heap_str}, %{heap_end} ]"
            ));
            let data_phi = self.value(format!(
                "phi ptr [ {out_slot}, %{inl_end} ], [ {heap_data}, %{heap_end} ]"
            ));
            (str_phi, data_phi, Some((use_inl, out_slot)))
        } else {
            let out_str = if out_elem == ElemWidth::U8 {
                self.value(format!(
                    "call %tz.string @tz.string.allocate_latin1(i64 {out_len})"
                ))
            } else {
                self.value(format!(
                    "call %tz.string @tz.string.allocate(i64 {out_len})"
                ))
            };
            let out_data = self.value(format!("extractvalue %tz.string {out_str}, 0"));
            (out_str, out_data, None)
        };
        let start_slot = self.spill(&Type::I64, "0");
        let out_off_slot = self.spill(&Type::I64, "0");
        let k_slot = self.spill(&Type::I64, "0");

        let emit_copy = |emitter: &mut Self,
                         dst_base: &str,
                         dst_off: &str,
                         src_base: &str,
                         src_off: &str,
                         len: &str,
                         src_elem: ElemWidth,
                         dst_elem: ElemWidth| {
            let dst = emitter.value(format!(
                "getelementptr inbounds {}, ptr {dst_base}, i64 {dst_off}",
                dst_elem.ty()
            ));
            let src = emitter.value(format!(
                "getelementptr inbounds {}, ptr {src_base}, i64 {src_off}",
                src_elem.ty()
            ));
            match (src_elem, dst_elem) {
                (ElemWidth::U8, ElemWidth::U8) => {
                    emitter.instruction(format!(
                        "call void @tz.string.copy_bytes(ptr {dst}, ptr {src}, i64 {len})"
                    ));
                }
                (ElemWidth::U8, ElemWidth::U16) => {
                    emitter.instruction(format!(
                        "call void @tz.string.widen(ptr {dst}, ptr {src}, i64 {len})"
                    ));
                }
                (ElemWidth::U16, ElemWidth::U16) => {
                    emitter.instruction(format!(
                        "call void @tz.string.copy(ptr {dst}, ptr {src}, i64 {len})"
                    ));
                }
                (ElemWidth::U16, ElemWidth::U8) => unreachable!("U16 never narrows to U8"),
            }
        };

        let fill_head = self.label();
        let fill_body = self.label();
        let write_final = self.label();

        self.jump(&fill_head);
        self.begin(&fill_head);
        let k = self.value(format!("load i64, ptr {k_slot}"));
        let more_buf = self.value(format!("icmp ult i64 {k}, {total_matches}"));
        self.branch(&more_buf, &fill_body, &write_final);

        self.begin(&fill_body);
        let off_ptr = self.value(format!(
            "getelementptr inbounds i64, ptr {offsets_ptr}, i64 {k}"
        ));
        let end_pos = self.value(format!("load i64, ptr {off_ptr}"));
        let start_pos = self.value(format!("load i64, ptr {start_slot}"));
        let out_off = self.value(format!("load i64, ptr {out_off_slot}"));
        let span_len = self.value(format!("sub i64 {end_pos}, {start_pos}"));
        emit_copy(
            self, &out_data, &out_off, txt_data, &start_pos, &span_len, txt_elem, out_elem,
        );
        let after_span = self.value(format!("add i64 {out_off}, {span_len}"));
        emit_copy(
            self,
            &out_data,
            &after_span,
            repl_data,
            "0",
            repl_len,
            repl_elem,
            out_elem,
        );
        let after_repl = self.value(format!("add i64 {after_span}, {repl_len}"));
        let next_start = self.value(format!("add i64 {end_pos}, 1"));
        self.instruction(format!("store i64 {next_start}, ptr {start_slot}"));
        self.instruction(format!("store i64 {after_repl}, ptr {out_off_slot}"));
        let k_next = self.value(format!("add i64 {k}, 1"));
        self.instruction(format!("store i64 {k_next}, ptr {k_slot}"));
        self.jump(&fill_head);

        self.begin(&write_final);
        self.free_overflow_offsets(offsets_buf, offsets_ptr);
        let final_start = self.value(format!("load i64, ptr {start_slot}"));
        let final_off = self.value(format!("load i64, ptr {out_off_slot}"));
        let tail_len = self.value(format!("sub i64 {txt_len}, {final_start}"));
        emit_copy(
            self,
            &out_data,
            &final_off,
            txt_data,
            &final_start,
            &tail_len,
            txt_elem,
            out_elem,
        );
        if let Some((use_inl, out_slot)) = sso_out {
            let pack_inl = self.label();
            let done_out = self.label();
            let heap_from = self.block.clone();
            self.branch(&use_inl, &pack_inl, &done_out);
            self.begin(&pack_inl);
            let len8 = self.value(format!("trunc i64 {out_len} to i8"));
            let tag_base = if out_elem == ElemWidth::U8 { 96 } else { 32 };
            let tag = self.value(format!("or i8 {len8}, {tag_base}"));
            let tag_ptr = self.value(format!("getelementptr inbounds i8, ptr {out_slot}, i64 15"));
            self.instruction(format!("store i8 {tag}, ptr {tag_ptr}, align 1"));
            let packed = self.value(format!("load %tz.string, ptr {out_slot}, align 8"));
            let inl_from = self.block.clone();
            self.jump(&done_out);
            self.begin(&done_out);
            self.value(format!(
                "phi %tz.string [ {packed}, %{inl_from} ], [ {out_str}, %{heap_from} ]"
            ))
        } else {
            out_str
        }
    }
}

/// The needle or the haystack of a Two-Way search: its buffer, its last position, whether the search reads it from
/// the end, and its element width.
struct View<'a> {
    data: &'a str,
    last: &'a str,
    reverse: bool,
    elem: ElemWidth,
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
