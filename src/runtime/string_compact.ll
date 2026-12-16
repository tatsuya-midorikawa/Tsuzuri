; PM03 / PM16: the string functions for `TSUZURI_STRINGS=compact` with 16-byte inline SSO on 64-bit
; targets. Byte 15 of `%tz.string` (`word >> 56`) carries:
; - bit 63 = 1: `Maybe<string>::None` niche (PM01)
; - bit 62 = 1: Latin-1 (1 byte/unit); bit 62 = 0: UTF-16 (2 bytes/unit)
; - bit 61 = 1: inline SSO (bytes live at offset 0 of `%tz.string`, unused bytes 0, len in bits 59..56:
;   1..=15 Latin-1 bytes or 1..=7 UTF-16 units); bit 61 = 0: heap/static pointer (low 61 bits = len).
;
; Functions taking `(ptr %source, i64 %word)` expect `%source` to already be a readable pointer
; (callers spill inline SSO values into a local `alloca %tz.string` or pass the address of a
; borrowed `ref string` slot). Functions taking `%tz.string` by value resolve inline pointers inside.

; Copies the text of a string that is Latin-1 or UTF-16, given its word, as UTF-16 units.
define internal void @tz.string.copy_as_utf16(ptr %to, ptr %from, i64 %word) nounwind {
entry:
  %marked = and i64 %word, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  %length = call i64 @tz.string.word_count(i64 %word)
  br i1 %latin1, label %bytes, label %units
bytes:
  call void @tz.string.widen(ptr %to, ptr %from, i64 %length)
  ret void
units:
  call void @tz.string.copy(ptr %to, ptr %from, i64 %length)
  ret void
}

define internal %tz.string @tz.string.new(ptr %source, i64 %word) nounwind {
entry:
  %marked = and i64 %word, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  %length = call i64 @tz.string.word_count(i64 %word)
  br i1 %latin1, label %bytes, label %units
bytes:
  %result = call %tz.string @tz.string.make_latin1(ptr %source, i64 %length)
  ret %tz.string %result
units:
  %wide = call %tz.string @tz.string.make_utf16(ptr %source, i64 %length)
  ret %tz.string %wide
}

; ASCII text is Latin-1 text (inline SSO when 1..=15 bytes on 64-bit targets).
define internal %tz.string @tz.string.from_ascii(ptr %source, i64 %length) nounwind {
entry:
  %result = call %tz.string @tz.string.make_latin1(ptr %source, i64 %length)
  ret %tz.string %result
}

define internal %tz.string @tz.string.concat(%tz.string %left, %tz.string %right) nounwind {
entry:
  %left_slot = alloca %tz.string, align 8
  %right_slot = alloca %tz.string, align 8
  %out_slot = alloca %tz.string, align 8
  %a_raw = extractvalue %tz.string %left, 0
  %aw = extractvalue %tz.string %left, 1
  %b_raw = extractvalue %tz.string %right, 0
  %bw = extractvalue %tz.string %right, 1
  %any_flags = or i64 %aw, %bw
  %flags_masked = and i64 %any_flags, 6917529027641081856
  %none = icmp eq i64 %flags_masked, 0
  br i1 %none, label %check_plain, label %compact
check_plain:
  %plain_len = add i64 %aw, %bw
  %plain_ovf = icmp ult i64 %plain_len, %aw
  %plain_sso = call i1 @tz.string.sso_enabled()
  %plain_small = icmp ule i64 %plain_len, 7
  %plain_nonempty = icmp ne i64 %plain_len, 0
  %plain_no_ovf = xor i1 %plain_ovf, true
  %p1 = and i1 %plain_sso, %plain_small
  %p2 = and i1 %p1, %plain_nonempty
  %p3 = and i1 %p2, %plain_no_ovf
  br i1 %p3, label %compact, label %utf16
utf16:
  %legacy = call %tz.string @tz.string.concat.utf16(%tz.string %left, %tz.string %right)
  ret %tz.string %legacy
compact:
  %a_marked = and i64 %aw, 4611686018427387904
  %b_marked = and i64 %bw, 4611686018427387904
  %an = call i64 @tz.string.word_count(i64 %aw)
  %bn = call i64 @tz.string.word_count(i64 %bw)
  %length = add i64 %an, %bn
  %overflow = icmp ult i64 %length, %an
  br i1 %overflow, label %fail, label %form
fail:
  call void @llvm.trap()
  unreachable
form:
  %empty_out = icmp eq i64 %length, 0
  br i1 %empty_out, label %zero, label %resolve
zero:
  ret %tz.string zeroinitializer
resolve:
  store %tz.string %left, ptr %left_slot, align 8
  store %tz.string %right, ptr %right_slot, align 8
  %a_inl_bit = and i64 %aw, 2305843009213693952
  %a_inl = icmp ne i64 %a_inl_bit, 0
  %a = select i1 %a_inl, ptr %left_slot, ptr %a_raw
  %b_inl_bit = and i64 %bw, 2305843009213693952
  %b_inl = icmp ne i64 %b_inl_bit, 0
  %b = select i1 %b_inl, ptr %right_slot, ptr %b_raw
  %a_plain = icmp eq i64 %a_marked, 0
  %a_full = icmp ne i64 %aw, 0
  %a_utf16 = and i1 %a_plain, %a_full
  %b_plain = icmp eq i64 %b_marked, 0
  %b_full = icmp ne i64 %bw, 0
  %b_utf16 = and i1 %b_plain, %b_full
  %any_utf16 = or i1 %a_utf16, %b_utf16
  %sso = call i1 @tz.string.sso_enabled()
  br i1 %any_utf16, label %widen, label %bytes
bytes:
  %small_l1 = icmp ule i64 %length, 15
  %inl_l1 = and i1 %sso, %small_l1
  br i1 %inl_l1, label %bytes_inline, label %bytes_heap
bytes_inline:
  store %tz.string zeroinitializer, ptr %out_slot, align 8
  call void @tz.string.copy_bytes(ptr %out_slot, ptr %a, i64 %an)
  %inl_l1_second = getelementptr inbounds i8, ptr %out_slot, i64 %an
  call void @tz.string.copy_bytes(ptr %inl_l1_second, ptr %b, i64 %bn)
  %l1_len8 = trunc i64 %length to i8
  %l1_tag = or i8 %l1_len8, 96
  %l1_tag_ptr = getelementptr inbounds i8, ptr %out_slot, i64 15
  store i8 %l1_tag, ptr %l1_tag_ptr, align 1
  %l1_packed = load %tz.string, ptr %out_slot, align 8
  ret %tz.string %l1_packed
bytes_heap:
  %latin1 = call %tz.string @tz.string.allocate_latin1(i64 %length)
  %latin1_data = extractvalue %tz.string %latin1, 0
  call void @tz.string.copy_bytes(ptr %latin1_data, ptr %a, i64 %an)
  %latin1_second = getelementptr i8, ptr %latin1_data, i64 %an
  call void @tz.string.copy_bytes(ptr %latin1_second, ptr %b, i64 %bn)
  ret %tz.string %latin1
widen:
  %small_u16 = icmp ule i64 %length, 7
  %inl_u16 = and i1 %sso, %small_u16
  br i1 %inl_u16, label %widen_inline, label %widen_heap
widen_inline:
  store %tz.string zeroinitializer, ptr %out_slot, align 8
  call void @tz.string.copy_as_utf16(ptr %out_slot, ptr %a, i64 %aw)
  %inl_u16_second = getelementptr inbounds i16, ptr %out_slot, i64 %an
  call void @tz.string.copy_as_utf16(ptr %inl_u16_second, ptr %b, i64 %bw)
  %u16_len8 = trunc i64 %length to i8
  %u16_tag = or i8 %u16_len8, 32
  %u16_tag_ptr = getelementptr inbounds i8, ptr %out_slot, i64 15
  store i8 %u16_tag, ptr %u16_tag_ptr, align 1
  %u16_packed = load %tz.string, ptr %out_slot, align 8
  ret %tz.string %u16_packed
widen_heap:
  %result = call %tz.string @tz.string.allocate(i64 %length)
  %data = extractvalue %tz.string %result, 0
  call void @tz.string.copy_as_utf16(ptr %data, ptr %a, i64 %aw)
  %second = getelementptr i16, ptr %data, i64 %an
  call void @tz.string.copy_as_utf16(ptr %second, ptr %b, i64 %bw)
  ret %tz.string %result
}

; Appends `%right` to `%left`, which the call consumes: its buffer is resized in place when it is
; a non-empty heap buffer. An inline SSO or empty `%left` delegates to `concat` (no heap buffer to
; realloc, and the result stays inline when short).
define internal %tz.string @tz.string.append(%tz.string %left, %tz.string %right) nounwind {
entry:
  %right_slot = alloca %tz.string, align 8
  %a = extractvalue %tz.string %left, 0
  %aw = extractvalue %tz.string %left, 1
  %b_raw = extractvalue %tz.string %right, 0
  %bw = extractvalue %tz.string %right, 1
  %a_inl_bit = and i64 %aw, 2305843009213693952
  %a_inl = icmp ne i64 %a_inl_bit, 0
  %a_empty = icmp eq i64 %aw, 0
  %no_realloc = or i1 %a_inl, %a_empty
  br i1 %no_realloc, label %via_concat, label %check_flags
via_concat:
  %concatenated = call %tz.string @tz.string.concat(%tz.string %left, %tz.string %right)
  br i1 %a_inl, label %via_concat_done, label %via_concat_free
via_concat_free:
  call void @tz.free(ptr %a)
  br label %via_concat_done
via_concat_done:
  ret %tz.string %concatenated
check_flags:
  %any_flags = or i64 %aw, %bw
  %flags_masked = and i64 %any_flags, 6917529027641081856
  %none = icmp eq i64 %flags_masked, 0
  br i1 %none, label %utf16, label %compact
utf16:
  %legacy = call %tz.string @tz.string.append.utf16(%tz.string %left, %tz.string %right)
  ret %tz.string %legacy
compact:
  %a_marked = and i64 %aw, 4611686018427387904
  %b_marked = and i64 %bw, 4611686018427387904
  %an = and i64 %aw, 2305843009213693951
  %bn = call i64 @tz.string.word_count(i64 %bw)
  %length = add i64 %an, %bn
  %overflow = icmp ult i64 %length, %an
  br i1 %overflow, label %fail, label %form
fail:
  call void @llvm.trap()
  unreachable
form:
  call void @tz.string.allocate.check(i64 %length)
  store %tz.string %right, ptr %right_slot, align 8
  %b_inl_bit = and i64 %bw, 2305843009213693952
  %b_inl = icmp ne i64 %b_inl_bit, 0
  %b = select i1 %b_inl, ptr %right_slot, ptr %b_raw
  %a_plain = icmp eq i64 %a_marked, 0
  %a_full = icmp ne i64 %aw, 0
  %a_utf16 = and i1 %a_plain, %a_full
  %b_plain = icmp eq i64 %b_marked, 0
  %b_full = icmp ne i64 %bw, 0
  %b_utf16 = and i1 %b_plain, %b_full
  %any_utf16 = or i1 %a_utf16, %b_utf16
  br i1 %any_utf16, label %widen, label %bytes
bytes:
  call void @tz.string.latin1_fits(i64 %length)
  %latin1_data = call ptr @tz.realloc(ptr %a, i64 %an, i64 %length)
  %latin1_second = getelementptr i8, ptr %latin1_data, i64 %an
  call void @tz.string.copy_bytes(ptr %latin1_second, ptr %b, i64 %bn)
  %latin1_word = or i64 %length, 4611686018427387904
  %latin1_a = insertvalue %tz.string zeroinitializer, ptr %latin1_data, 0
  %latin1 = insertvalue %tz.string %latin1_a, i64 %latin1_word, 1
  ret %tz.string %latin1
widen:
  %a_latin1 = icmp ne i64 %a_marked, 0
  %a_units = mul i64 %an, 2
  %old = select i1 %a_latin1, i64 %an, i64 %a_units
  %new = mul i64 %length, 2
  %data = call ptr @tz.realloc(ptr %a, i64 %old, i64 %new)
  br i1 %a_latin1, label %widen_left, label %append
widen_left:
  call void @tz.string.widen_in_place(ptr %data, i64 %an)
  br label %append
append:
  %second = getelementptr i16, ptr %data, i64 %an
  call void @tz.string.copy_as_utf16(ptr %second, ptr %b, i64 %bw)
  %result_a = insertvalue %tz.string zeroinitializer, ptr %data, 0
  %result = insertvalue %tz.string %result_a, i64 %length, 1
  ret %tz.string %result
}

; The result is written into `%buffer`, which holds `%capacity` UTF-16 units (or twice as many
; Latin-1 bytes), when it fits, and is allocated otherwise.
define internal %tz.string @tz.string.concat_into(ptr %buffer, i64 %capacity, %tz.string %left, %tz.string %right) nounwind {
entry:
  %left_slot = alloca %tz.string, align 8
  %right_slot = alloca %tz.string, align 8
  %a_raw = extractvalue %tz.string %left, 0
  %aw = extractvalue %tz.string %left, 1
  %b_raw = extractvalue %tz.string %right, 0
  %bw = extractvalue %tz.string %right, 1
  %any_flags = or i64 %aw, %bw
  %flags_masked = and i64 %any_flags, 6917529027641081856
  %none = icmp eq i64 %flags_masked, 0
  br i1 %none, label %utf16, label %compact
utf16:
  %legacy = call %tz.string @tz.string.concat_into.utf16(ptr %buffer, i64 %capacity, %tz.string %left, %tz.string %right)
  ret %tz.string %legacy
compact:
  %a_marked = and i64 %aw, 4611686018427387904
  %b_marked = and i64 %bw, 4611686018427387904
  %an = call i64 @tz.string.word_count(i64 %aw)
  %bn = call i64 @tz.string.word_count(i64 %bw)
  %length = add i64 %an, %bn
  %overflow = icmp ult i64 %length, %an
  br i1 %overflow, label %fail, label %form
fail:
  call void @llvm.trap()
  unreachable
form:
  call void @tz.string.allocate.check(i64 %length)
  store %tz.string %left, ptr %left_slot, align 8
  store %tz.string %right, ptr %right_slot, align 8
  %a_inl_bit = and i64 %aw, 2305843009213693952
  %a_inl = icmp ne i64 %a_inl_bit, 0
  %a = select i1 %a_inl, ptr %left_slot, ptr %a_raw
  %b_inl_bit = and i64 %bw, 2305843009213693952
  %b_inl = icmp ne i64 %b_inl_bit, 0
  %b = select i1 %b_inl, ptr %right_slot, ptr %b_raw
  %a_plain = icmp eq i64 %a_marked, 0
  %a_full = icmp ne i64 %aw, 0
  %a_utf16 = and i1 %a_plain, %a_full
  %b_plain = icmp eq i64 %b_marked, 0
  %b_full = icmp ne i64 %bw, 0
  %b_utf16 = and i1 %b_plain, %b_full
  %any_utf16 = or i1 %a_utf16, %b_utf16
  br i1 %any_utf16, label %widen, label %bytes
bytes:
  %byte_capacity = mul i64 %capacity, 2
  %byte_fits = icmp ule i64 %length, %byte_capacity
  br i1 %byte_fits, label %byte_stack, label %byte_heap
byte_stack:
  br label %byte_copy
byte_heap:
  %byte_allocated = call %tz.string @tz.string.allocate_latin1(i64 %length)
  %byte_heap_data = extractvalue %tz.string %byte_allocated, 0
  br label %byte_copy
byte_copy:
  %byte_data = phi ptr [ %buffer, %byte_stack ], [ %byte_heap_data, %byte_heap ]
  call void @tz.string.copy_bytes(ptr %byte_data, ptr %a, i64 %an)
  %byte_second = getelementptr i8, ptr %byte_data, i64 %an
  call void @tz.string.copy_bytes(ptr %byte_second, ptr %b, i64 %bn)
  %byte_word = or i64 %length, 4611686018427387904
  %byte_a = insertvalue %tz.string zeroinitializer, ptr %byte_data, 0
  %byte_result = insertvalue %tz.string %byte_a, i64 %byte_word, 1
  ret %tz.string %byte_result
widen:
  %fits = icmp ule i64 %length, %capacity
  br i1 %fits, label %stack, label %heap
stack:
  br label %copy
heap:
  %allocated = call %tz.string @tz.string.allocate(i64 %length)
  %heap_data = extractvalue %tz.string %allocated, 0
  br label %copy
copy:
  %data = phi ptr [ %buffer, %stack ], [ %heap_data, %heap ]
  call void @tz.string.copy_as_utf16(ptr %data, ptr %a, i64 %aw)
  %second = getelementptr i16, ptr %data, i64 %an
  call void @tz.string.copy_as_utf16(ptr %second, ptr %b, i64 %bw)
  %result_a = insertvalue %tz.string zeroinitializer, ptr %data, 0
  %result = insertvalue %tz.string %result_a, i64 %length, 1
  ret %tz.string %result
}

; The ASCII bytes of a string, as @tz.string.to_ascii writes them.
define internal i1 @tz.string.to_ascii(ptr %destination, ptr %source, i64 %word) nounwind {
entry:
  %marked = and i64 %word, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  %length = call i64 @tz.string.word_count(i64 %word)
  br i1 %latin1, label %bytes, label %units
bytes:
  %result = call i1 @tz.string.to_ascii_latin1(ptr %destination, ptr %source, i64 %length)
  ret i1 %result
units:
  %legacy = call i1 @tz.string.to_ascii.utf16(ptr %destination, ptr %source, i64 %length)
  ret i1 %legacy
}

; Two inline SSO strings of the same form (both Latin-1 or both UTF-16) have zero-padded unused
; bytes, so equality is two 64-bit word compares with no stack spill.
define internal i1 @tz.string.equal(%tz.string %left, %tz.string %right) nounwind {
entry:
  %left_slot = alloca %tz.string, align 8
  %right_slot = alloca %tz.string, align 8
  %a_raw = extractvalue %tz.string %left, 0
  %aw = extractvalue %tz.string %left, 1
  %b_raw = extractvalue %tz.string %right, 0
  %bw = extractvalue %tz.string %right, 1
  %any_flags = or i64 %aw, %bw
  %flags_masked = and i64 %any_flags, 6917529027641081856
  %none = icmp eq i64 %flags_masked, 0
  br i1 %none, label %utf16, label %check_both_inline
utf16:
  %legacy = call i1 @tz.string.equal.utf16(%tz.string %left, %tz.string %right)
  ret i1 %legacy
check_both_inline:
  %a_marked = and i64 %aw, 4611686018427387904
  %b_marked = and i64 %bw, 4611686018427387904
  %both_inl_bits = and i64 %aw, %bw
  %both_inl_masked = and i64 %both_inl_bits, 2305843009213693952
  %both_inl = icmp ne i64 %both_inl_masked, 0
  %same_form_xor = xor i64 %a_marked, %b_marked
  %same_form = icmp eq i64 %same_form_xor, 0
  %inline_same = and i1 %both_inl, %same_form
  br i1 %inline_same, label %inline_eq, label %compact
inline_eq:
  %eq0 = icmp eq ptr %a_raw, %b_raw
  %eq1 = icmp eq i64 %aw, %bw
  %eq_both = and i1 %eq0, %eq1
  ret i1 %eq_both
compact:
  %an = call i64 @tz.string.word_count(i64 %aw)
  %bn = call i64 @tz.string.word_count(i64 %bw)
  %same = icmp eq i64 %an, %bn
  br i1 %same, label %forms, label %different
forms:
  store %tz.string %left, ptr %left_slot, align 8
  store %tz.string %right, ptr %right_slot, align 8
  %a_inl_bit = and i64 %aw, 2305843009213693952
  %a_inl = icmp ne i64 %a_inl_bit, 0
  %a = select i1 %a_inl, ptr %left_slot, ptr %a_raw
  %b_inl_bit = and i64 %bw, 2305843009213693952
  %b_inl = icmp ne i64 %b_inl_bit, 0
  %b = select i1 %b_inl, ptr %right_slot, ptr %b_raw
  %both_marked = and i64 %a_marked, %b_marked
  %both = icmp ne i64 %both_marked, 0
  br i1 %both, label %bytes, label %mixed
bytes:
  %left_bytes_a = insertvalue %tz.utf8string zeroinitializer, ptr %a, 0
  %left_bytes = insertvalue %tz.utf8string %left_bytes_a, i64 %an, 1
  %right_bytes_a = insertvalue %tz.utf8string zeroinitializer, ptr %b, 0
  %right_bytes = insertvalue %tz.utf8string %right_bytes_a, i64 %bn, 1
  %bytes_equal = call i1 @tz.utf8string.equal(%tz.utf8string %left_bytes, %tz.utf8string %right_bytes)
  ret i1 %bytes_equal
mixed:
  %a_latin1 = icmp ne i64 %a_marked, 0
  %b_latin1 = icmp ne i64 %b_marked, 0
  %any_latin1 = or i1 %a_latin1, %b_latin1
  br i1 %any_latin1, label %mixed_forms, label %both_utf16
both_utf16:
  %lu_a = insertvalue %tz.string zeroinitializer, ptr %a, 0
  %lu = insertvalue %tz.string %lu_a, i64 %an, 1
  %ru_a = insertvalue %tz.string zeroinitializer, ptr %b, 0
  %ru = insertvalue %tz.string %ru_a, i64 %bn, 1
  %u16_eq = call i1 @tz.string.equal.utf16(%tz.string %lu, %tz.string %ru)
  ret i1 %u16_eq
mixed_forms:
  %latin1_pointer = select i1 %a_latin1, ptr %a, ptr %b
  %units_pointer = select i1 %a_latin1, ptr %b, ptr %a
  %mixed_equal = call i1 @tz.string.equal_mixed(ptr %latin1_pointer, ptr %units_pointer, i64 %an)
  ret i1 %mixed_equal
different:
  ret i1 false
}

; The same order as @tz.string.compare: -1, 0, or 1, by the first unit that differs and then by length.
define internal i32 @tz.string.compare(%tz.string %left, %tz.string %right) nounwind {
entry:
  %left_slot = alloca %tz.string, align 8
  %right_slot = alloca %tz.string, align 8
  %a_raw = extractvalue %tz.string %left, 0
  %aw = extractvalue %tz.string %left, 1
  %b_raw = extractvalue %tz.string %right, 0
  %bw = extractvalue %tz.string %right, 1
  %any_flags = or i64 %aw, %bw
  %flags_masked = and i64 %any_flags, 6917529027641081856
  %none = icmp eq i64 %flags_masked, 0
  br i1 %none, label %utf16, label %compact
utf16:
  %legacy = call i32 @tz.string.compare.utf16(%tz.string %left, %tz.string %right)
  ret i32 %legacy
compact:
  %a_marked = and i64 %aw, 4611686018427387904
  %b_marked = and i64 %bw, 4611686018427387904
  %an = call i64 @tz.string.word_count(i64 %aw)
  %bn = call i64 @tz.string.word_count(i64 %bw)
  store %tz.string %left, ptr %left_slot, align 8
  store %tz.string %right, ptr %right_slot, align 8
  %a_inl_bit = and i64 %aw, 2305843009213693952
  %a_inl = icmp ne i64 %a_inl_bit, 0
  %a = select i1 %a_inl, ptr %left_slot, ptr %a_raw
  %b_inl_bit = and i64 %bw, 2305843009213693952
  %b_inl = icmp ne i64 %b_inl_bit, 0
  %b = select i1 %b_inl, ptr %right_slot, ptr %b_raw
  %both_marked = and i64 %a_marked, %b_marked
  %both = icmp ne i64 %both_marked, 0
  br i1 %both, label %bytes, label %mixed
bytes:
  %left_bytes_a = insertvalue %tz.utf8string zeroinitializer, ptr %a, 0
  %left_bytes = insertvalue %tz.utf8string %left_bytes_a, i64 %an, 1
  %right_bytes_a = insertvalue %tz.utf8string zeroinitializer, ptr %b, 0
  %right_bytes = insertvalue %tz.utf8string %right_bytes_a, i64 %bn, 1
  %bytes_order = call i32 @tz.utf8string.compare(%tz.utf8string %left_bytes, %tz.utf8string %right_bytes)
  ret i32 %bytes_order
mixed:
  %a_latin1 = icmp ne i64 %a_marked, 0
  %b_latin1 = icmp ne i64 %b_marked, 0
  %any_latin1 = or i1 %a_latin1, %b_latin1
  br i1 %any_latin1, label %mixed_forms, label %both_utf16
both_utf16:
  %lu_a = insertvalue %tz.string zeroinitializer, ptr %a, 0
  %lu = insertvalue %tz.string %lu_a, i64 %an, 1
  %ru_a = insertvalue %tz.string zeroinitializer, ptr %b, 0
  %ru = insertvalue %tz.string %ru_a, i64 %bn, 1
  %u16_ord = call i32 @tz.string.compare.utf16(%tz.string %lu, %tz.string %ru)
  ret i32 %u16_ord
mixed_forms:
  br i1 %a_latin1, label %left_bytes_first, label %right_bytes_first
left_bytes_first:
  %forward = call i32 @tz.string.compare_mixed(ptr %a, i64 %an, ptr %b, i64 %bn)
  ret i32 %forward
right_bytes_first:
  %backward = call i32 @tz.string.compare_mixed(ptr %b, i64 %bn, ptr %a, i64 %an)
  %reversed = sub i32 0, %backward
  ret i32 %reversed
}

; UTF-8 text of which every scalar is at most U+00FF (ASCII and the Latin-1 letters) becomes a Latin-1
; string (inline SSO when 1..=15 units on 64-bit targets); any other text is decoded by the UTF-16
; function, and so is every invalid one.
define internal %tz.string @tz.string.from_utf8(ptr %source, i64 %byte_length) nounwind {
entry:
  %slot = alloca %tz.string, align 8
  %fits = icmp ule i64 %byte_length, 27021597764222973
  br i1 %fits, label %scan, label %fail
fail:
  call void @llvm.trap()
  unreachable
scan:
  %scanned = call { i64, i32 } @tz.string.utf8_scan(ptr %source, i64 %byte_length)
  %units = extractvalue { i64, i32 } %scanned, 0
  %latin1 = icmp sge i64 %units, 0
  br i1 %latin1, label %make, label %utf16
make:
  %ascii = icmp eq i64 %units, %byte_length
  br i1 %ascii, label %copy, label %transcode
copy:
  %ascii_res = call %tz.string @tz.string.make_latin1(ptr %source, i64 %units)
  ret %tz.string %ascii_res
transcode:
  %sso = call i1 @tz.string.sso_enabled()
  %small = icmp ule i64 %units, 15
  %inl = and i1 %sso, %small
  br i1 %inl, label %transcode_inline, label %transcode_heap
transcode_inline:
  store %tz.string zeroinitializer, ptr %slot, align 8
  call void @tz.string.utf8_to_latin1(ptr %source, i64 %byte_length, ptr %slot)
  %len8 = trunc i64 %units to i8
  %tag = or i8 %len8, 96
  %tag_ptr = getelementptr inbounds i8, ptr %slot, i64 15
  store i8 %tag, ptr %tag_ptr, align 1
  %packed = load %tz.string, ptr %slot, align 8
  ret %tz.string %packed
transcode_heap:
  %result = call %tz.string @tz.string.allocate_latin1(i64 %units)
  %data = extractvalue %tz.string %result, 0
  call void @tz.string.utf8_to_latin1(ptr %source, i64 %byte_length, ptr %data)
  ret %tz.string %result
utf16:
  %legacy = call %tz.string @tz.string.from_utf8.utf16(ptr %source, i64 %byte_length)
  ret %tz.string %legacy
}

define internal %tz.string @tz.string.from_valid_utf8(ptr %source, i64 %byte_length) nounwind {
entry:
  %slot = alloca %tz.string, align 8
  %fits = icmp ule i64 %byte_length, 27021597764222973
  br i1 %fits, label %scan, label %fail
fail:
  call void @llvm.trap()
  unreachable
scan:
  %units = call i64 @tz.string.valid_utf8_latin1_scan(ptr %source, i64 %byte_length)
  %latin1 = icmp sge i64 %units, 0
  br i1 %latin1, label %make, label %utf16
make:
  %ascii = icmp eq i64 %units, %byte_length
  br i1 %ascii, label %copy, label %transcode
copy:
  %ascii_res = call %tz.string @tz.string.make_latin1(ptr %source, i64 %units)
  ret %tz.string %ascii_res
transcode:
  %sso = call i1 @tz.string.sso_enabled()
  %small = icmp ule i64 %units, 15
  %inl = and i1 %sso, %small
  br i1 %inl, label %transcode_inline, label %transcode_heap
transcode_inline:
  store %tz.string zeroinitializer, ptr %slot, align 8
  call void @tz.string.utf8_to_latin1(ptr %source, i64 %byte_length, ptr %slot)
  %len8 = trunc i64 %units to i8
  %tag = or i8 %len8, 96
  %tag_ptr = getelementptr inbounds i8, ptr %slot, i64 15
  store i8 %tag, ptr %tag_ptr, align 1
  %packed = load %tz.string, ptr %slot, align 8
  ret %tz.string %packed
transcode_heap:
  %result = call %tz.string @tz.string.allocate_latin1(i64 %units)
  %data = extractvalue %tz.string %result, 0
  call void @tz.string.utf8_to_latin1(ptr %source, i64 %byte_length, ptr %data)
  ret %tz.string %result
utf16:
  %legacy = call %tz.string @tz.string.from_valid_utf8.utf16(ptr %source, i64 %byte_length)
  ret %tz.string %legacy
}

define internal %tz.string @tz.string.try_from_utf8(ptr %source, i64 %byte_length) nounwind {
entry:
  %slot = alloca %tz.string, align 8
  %fits = icmp ule i64 %byte_length, 27021597764222973
  br i1 %fits, label %scan, label %invalid
invalid:
  ret %tz.string { ptr null, i64 -1 }
scan:
  %scanned = call { i64, i32 } @tz.string.utf8_scan(ptr %source, i64 %byte_length)
  %units = extractvalue { i64, i32 } %scanned, 0
  %latin1 = icmp sge i64 %units, 0
  br i1 %latin1, label %check_units, label %utf16
check_units:
  %within = icmp ule i64 %units, 9007199254740991
  br i1 %within, label %make, label %invalid
make:
  %ascii = icmp eq i64 %units, %byte_length
  br i1 %ascii, label %copy, label %transcode
copy:
  %ascii_res = call %tz.string @tz.string.make_latin1(ptr %source, i64 %units)
  ret %tz.string %ascii_res
transcode:
  %sso = call i1 @tz.string.sso_enabled()
  %small = icmp ule i64 %units, 15
  %inl = and i1 %sso, %small
  br i1 %inl, label %transcode_inline, label %transcode_heap
transcode_inline:
  store %tz.string zeroinitializer, ptr %slot, align 8
  call void @tz.string.utf8_to_latin1(ptr %source, i64 %byte_length, ptr %slot)
  %len8 = trunc i64 %units to i8
  %tag = or i8 %len8, 96
  %tag_ptr = getelementptr inbounds i8, ptr %slot, i64 15
  store i8 %tag, ptr %tag_ptr, align 1
  %packed = load %tz.string, ptr %slot, align 8
  ret %tz.string %packed
transcode_heap:
  %result = call %tz.string @tz.string.allocate_latin1(i64 %units)
  %data = extractvalue %tz.string %result, 0
  call void @tz.string.utf8_to_latin1(ptr %source, i64 %byte_length, ptr %data)
  ret %tz.string %result
utf16:
  %legacy = call %tz.string @tz.string.try_from_utf8.utf16(ptr %source, i64 %byte_length)
  ret %tz.string %legacy
}

define internal %tz.string @tz.string.try_from_utf8.owned(ptr %source, i64 %byte_length) nounwind {
entry:
  %slot = alloca %tz.string, align 8
  %fits = icmp ule i64 %byte_length, 27021597764222973
  br i1 %fits, label %scan, label %invalid
invalid:
  call void @tz.free(ptr %source)
  ret %tz.string { ptr null, i64 -1 }
scan:
  %scanned = call { i64, i32 } @tz.string.utf8_scan(ptr %source, i64 %byte_length)
  %units = extractvalue { i64, i32 } %scanned, 0
  %latin1 = icmp sge i64 %units, 0
  br i1 %latin1, label %check_units, label %utf16
check_units:
  %within = icmp ule i64 %units, 9007199254740991
  br i1 %within, label %make, label %invalid
make:
  %ascii = icmp eq i64 %units, %byte_length
  br i1 %ascii, label %ascii_check, label %transcode
ascii_check:
  %empty = icmp eq i64 %units, 0
  br i1 %empty, label %ascii_empty, label %ascii_nonempty
ascii_empty:
  call void @tz.free(ptr %source)
  ret %tz.string zeroinitializer
ascii_nonempty:
  %ascii_sso = call i1 @tz.string.sso_enabled()
  %ascii_small = icmp ule i64 %units, 15
  %ascii_inl = and i1 %ascii_sso, %ascii_small
  br i1 %ascii_inl, label %ascii_inline, label %adopt
ascii_inline:
  %ascii_res = call %tz.string @tz.string.make_latin1(ptr %source, i64 %units)
  call void @tz.free(ptr %source)
  ret %tz.string %ascii_res
adopt:
  call void @tz.string.latin1_fits(i64 %units)
  %word = or i64 %units, 4611686018427387904
  %with_data = insertvalue %tz.string zeroinitializer, ptr %source, 0
  %adopted = insertvalue %tz.string %with_data, i64 %word, 1
  ret %tz.string %adopted
transcode:
  %sso = call i1 @tz.string.sso_enabled()
  %small = icmp ule i64 %units, 15
  %inl = and i1 %sso, %small
  br i1 %inl, label %transcode_inline, label %transcode_heap
transcode_inline:
  store %tz.string zeroinitializer, ptr %slot, align 8
  call void @tz.string.utf8_to_latin1(ptr %source, i64 %byte_length, ptr %slot)
  %len8 = trunc i64 %units to i8
  %tag = or i8 %len8, 96
  %tag_ptr = getelementptr inbounds i8, ptr %slot, i64 15
  store i8 %tag, ptr %tag_ptr, align 1
  %packed = load %tz.string, ptr %slot, align 8
  call void @tz.free(ptr %source)
  ret %tz.string %packed
transcode_heap:
  %result = call %tz.string @tz.string.allocate_latin1(i64 %units)
  %data = extractvalue %tz.string %result, 0
  call void @tz.string.utf8_to_latin1(ptr %source, i64 %byte_length, ptr %data)
  call void @tz.free(ptr %source)
  ret %tz.string %result
utf16:
  %legacy = call %tz.string @tz.string.try_from_utf8.utf16(ptr %source, i64 %byte_length)
  call void @tz.free(ptr %source)
  ret %tz.string %legacy
}

define internal %tz.utf8string @tz.utf8string.from_string(ptr %source, i64 %word) nounwind {
entry:
  %marked = and i64 %word, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  %length = call i64 @tz.string.word_count(i64 %word)
  br i1 %latin1, label %bytes, label %units
bytes:
  %result = call %tz.utf8string @tz.utf8string.from_latin1(ptr %source, i64 %length)
  ret %tz.utf8string %result
units:
  %legacy = call %tz.utf8string @tz.utf8string.from_string.utf16(ptr %source, i64 %length)
  ret %tz.utf8string %legacy
}

; Latin-1 text has no surrogate.
define internal i1 @tz.string.is_well_formed(ptr %source, i64 %word) nounwind {
entry:
  %marked = and i64 %word, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  br i1 %latin1, label %yes, label %units
yes:
  ret i1 true
units:
  %length = call i64 @tz.string.word_count(i64 %word)
  %legacy = call i1 @tz.string.is_well_formed.utf16(ptr %source, i64 %length)
  ret i1 %legacy
}

define internal %tz.string @tz.string.to_well_formed(ptr %source, i64 %word) nounwind {
entry:
  %marked = and i64 %word, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  br i1 %latin1, label %copy, label %units
copy:
  %clone = call %tz.string @tz.string.new(ptr %source, i64 %word)
  ret %tz.string %clone
units:
  %length = call i64 @tz.string.word_count(i64 %word)
  %legacy = call %tz.string @tz.string.to_well_formed.utf16(ptr %source, i64 %length)
  ret %tz.string %legacy
}

; The units of a string that the caller owns, as a heap UTF-16 string (C ABI / `to_code_units`):
; inline SSO strings (Latin-1 or UTF-16) materialize into a new heap UTF-16 buffer; heap Latin-1
; strings resize and widen in place; heap UTF-16 or empty strings pass through unchanged.
define internal %tz.string @tz.string.to_utf16(%tz.string %text) nounwind {
entry:
  %slot = alloca %tz.string, align 8
  %data = extractvalue %tz.string %text, 0
  %word = extractvalue %tz.string %text, 1
  %inl_bit = and i64 %word, 2305843009213693952
  %is_inl = icmp ne i64 %inl_bit, 0
  br i1 %is_inl, label %inline, label %check_latin1
inline:
  store %tz.string %text, ptr %slot, align 8
  %top = lshr i64 %word, 56
  %inl_len = and i64 %top, 15
  %inl_bytes = mul i64 %inl_len, 2
  %inl_heap = call ptr @tz.alloc(i64 %inl_bytes)
  call void @tz.string.copy_as_utf16(ptr %inl_heap, ptr %slot, i64 %word)
  %ia = insertvalue %tz.string zeroinitializer, ptr %inl_heap, 0
  %ib = insertvalue %tz.string %ia, i64 %inl_len, 1
  ret %tz.string %ib
check_latin1:
  %marked = and i64 %word, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  br i1 %latin1, label %widen, label %done
widen:
  %length = and i64 %word, 2305843009213693951
  %bytes = mul i64 %length, 2
  %grown = call ptr @tz.realloc(ptr %data, i64 %length, i64 %bytes)
  call void @tz.string.widen_in_place(ptr %grown, i64 %length)
  %a = insertvalue %tz.string zeroinitializer, ptr %grown, 0
  %b = insertvalue %tz.string %a, i64 %length, 1
  ret %tz.string %b
done:
  ret %tz.string %text
}

; The units of a string that the caller keeps, as heap UTF-16, for a host call that only reads them:
; any Latin-1 or inline SSO string copies/widens into a new buffer, which the caller frees when
; `(word & COMPACT_FLAGS) != 0`; a heap UTF-16 or empty string returns as it is.
define internal %tz.string @tz.string.borrow_utf16(%tz.string %text) nounwind {
entry:
  %slot = alloca %tz.string, align 8
  %data = extractvalue %tz.string %text, 0
  %word = extractvalue %tz.string %text, 1
  %inl_bit = and i64 %word, 2305843009213693952
  %is_inl = icmp ne i64 %inl_bit, 0
  br i1 %is_inl, label %inline, label %check_latin1
inline:
  store %tz.string %text, ptr %slot, align 8
  %top = lshr i64 %word, 56
  %inl_len = and i64 %top, 15
  %inl_bytes = mul i64 %inl_len, 2
  %inl_copy = call ptr @tz.alloc(i64 %inl_bytes)
  call void @tz.string.copy_as_utf16(ptr %inl_copy, ptr %slot, i64 %word)
  %ia = insertvalue %tz.string zeroinitializer, ptr %inl_copy, 0
  %ib = insertvalue %tz.string %ia, i64 %inl_len, 1
  ret %tz.string %ib
check_latin1:
  %marked = and i64 %word, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  br i1 %latin1, label %widen, label %done
widen:
  %length = and i64 %word, 2305843009213693951
  %bytes = mul i64 %length, 2
  %copy = call ptr @tz.alloc(i64 %bytes)
  call void @tz.string.widen(ptr %copy, ptr %data, i64 %length)
  %a = insertvalue %tz.string zeroinitializer, ptr %copy, 0
  %b = insertvalue %tz.string %a, i64 %length, 1
  ret %tz.string %b
done:
  ret %tz.string %text
}

; A string from UTF-16 units that the caller owns and gives up. Units that are all at most 0xFF are
; narrowed to Latin-1 (and packed inline when <= 15 on 64-bit targets, freeing the old heap buffer);
; short non-Latin-1 strings (<= 7 units) pack inline as UTF-16; longer buffers stay in place.
define internal %tz.string @tz.string.from_units(ptr %data, i64 %length) nounwind {
entry:
  %empty = icmp eq i64 %length, 0
  br i1 %empty, label %zero, label %scan
zero:
  call void @tz.free(ptr %data)
  ret %tz.string zeroinitializer
scan:
  %fits = call i1 @tz.string.is_latin1_units(ptr %data, i64 %length)
  br i1 %fits, label %narrow, label %utf16
narrow:
  call void @tz.string.narrow_in_place(ptr %data, i64 %length)
  %sso_l1 = call i1 @tz.string.sso_enabled()
  %small_l1 = icmp ule i64 %length, 15
  %inl_l1 = and i1 %sso_l1, %small_l1
  br i1 %inl_l1, label %narrow_inline, label %narrow_heap
narrow_inline:
  %l1_packed = call %tz.string @tz.string.make_latin1(ptr %data, i64 %length)
  call void @tz.free(ptr %data)
  ret %tz.string %l1_packed
narrow_heap:
  %old = mul i64 %length, 2
  %shrunk = call ptr @tz.realloc(ptr %data, i64 %old, i64 %length)
  %word = or i64 %length, 4611686018427387904
  %a = insertvalue %tz.string zeroinitializer, ptr %shrunk, 0
  %b = insertvalue %tz.string %a, i64 %word, 1
  ret %tz.string %b
utf16:
  %sso_u16 = call i1 @tz.string.sso_enabled()
  %small_u16 = icmp ule i64 %length, 7
  %inl_u16 = and i1 %sso_u16, %small_u16
  br i1 %inl_u16, label %utf16_inline, label %utf16_heap
utf16_inline:
  %u16_packed = call %tz.string @tz.string.make_utf16(ptr %data, i64 %length)
  call void @tz.free(ptr %data)
  ret %tz.string %u16_packed
utf16_heap:
  %c = insertvalue %tz.string zeroinitializer, ptr %data, 0
  %d = insertvalue %tz.string %c, i64 %length, 1
  ret %tz.string %d
}

; Copies the text of a string, given as a pointer and a length word, to unit `%offset` of the data of
; a result that is UTF-16 when `%wide` and Latin-1 otherwise. A Latin-1 result only takes Latin-1 text.
define internal void @tz.string.put(ptr %output, i64 %offset, ptr %source, i64 %word, i1 %wide) nounwind {
entry:
  br i1 %wide, label %units, label %bytes
units:
  %unit_target = getelementptr inbounds i16, ptr %output, i64 %offset
  call void @tz.string.copy_as_utf16(ptr %unit_target, ptr %source, i64 %word)
  ret void
bytes:
  %byte_target = getelementptr inbounds i8, ptr %output, i64 %offset
  %count = call i64 @tz.string.word_count(i64 %word)
  call void @tz.string.copy_bytes(ptr %byte_target, ptr %source, i64 %count)
  ret void
}

; The units [`%first`, `%last`) of a string, which the caller has checked to be in range, as a string
; of the same form: inline SSO when short on 64-bit targets, or one heap allocation otherwise.
define internal %tz.string @tz.string.slice(ptr %data, i64 %word, i64 %first, i64 %last) nounwind {
entry:
  %length = sub i64 %last, %first
  %empty = icmp eq i64 %length, 0
  br i1 %empty, label %zero, label %copy
zero:
  ret %tz.string zeroinitializer
copy:
  %marked = and i64 %word, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  br i1 %latin1, label %bytes, label %units
bytes:
  %byte_source = getelementptr inbounds i8, ptr %data, i64 %first
  %byte_result = call %tz.string @tz.string.make_latin1(ptr %byte_source, i64 %length)
  ret %tz.string %byte_result
units:
  %unit_source = getelementptr inbounds i16, ptr %data, i64 %first
  %unit_result = call %tz.string @tz.string.make_utf16(ptr %unit_source, i64 %length)
  ret %tz.string %unit_result
}

; The strings of an array of `%count` strings with `%separator` between them, as String.join makes
; them: Latin-1 when the separator, if it is used, and every part are Latin-1 or empty, and UTF-16
; otherwise; inline SSO when the joined result fits on 64-bit targets.
define internal %tz.string @tz.string.join(ptr %separator, i64 %separator_word, ptr %parts, i64 %count) nounwind {
entry:
  %out_slot = alloca %tz.string, align 8
  %separator_length = call i64 @tz.string.word_count(i64 %separator_word)
  %separator_marked = and i64 %separator_word, 4611686018427387904
  %separator_plain = icmp eq i64 %separator_marked, 0
  %separator_full = icmp ne i64 %separator_word, 0
  %separator_utf16 = and i1 %separator_plain, %separator_full
  %several = icmp ugt i64 %count, 1
  %separator_wide = and i1 %separator_utf16, %several
  br label %size_test
size_test:
  %size_index = phi i64 [ 0, %entry ], [ %size_next, %size_step ]
  %total = phi i64 [ 0, %entry ], [ %grown, %size_step ]
  %wide = phi i1 [ %separator_wide, %entry ], [ %wide_next, %size_step ]
  %size_more = icmp ult i64 %size_index, %count
  br i1 %size_more, label %size_body, label %allocate
size_body:
  %size_pointer = getelementptr inbounds %tz.string, ptr %parts, i64 %size_index
  %size_part = load %tz.string, ptr %size_pointer
  %size_word = extractvalue %tz.string %size_part, 1
  %size_length = call i64 @tz.string.word_count(i64 %size_word)
  %size_marked = and i64 %size_word, 4611686018427387904
  %size_plain = icmp eq i64 %size_marked, 0
  %size_full = icmp ne i64 %size_word, 0
  %size_utf16 = and i1 %size_plain, %size_full
  %wide_next = or i1 %wide, %size_utf16
  %not_first = icmp ne i64 %size_index, 0
  %extra = select i1 %not_first, i64 %separator_length, i64 0
  %with_separator = add i64 %total, %extra
  %grown = add i64 %with_separator, %size_length
  %fits = icmp ule i64 %grown, 9007199254740991
  br i1 %fits, label %size_step, label %fail
size_step:
  %size_next = add i64 %size_index, 1
  br label %size_test
fail:
  call void @llvm.trap()
  unreachable
allocate:
  %total_empty = icmp eq i64 %total, 0
  br i1 %total_empty, label %ret_empty, label %check_inline
ret_empty:
  ret %tz.string zeroinitializer
check_inline:
  %sso = call i1 @tz.string.sso_enabled()
  %max_inl = select i1 %wide, i64 7, i64 15
  %fits_inl = icmp ule i64 %total, %max_inl
  %use_inline = and i1 %sso, %fits_inl
  br i1 %use_inline, label %allocate_inline, label %allocate_heap
allocate_inline:
  store %tz.string zeroinitializer, ptr %out_slot, align 8
  br label %write
allocate_heap:
  br i1 %wide, label %allocate_units, label %allocate_bytes
allocate_units:
  %unit_result = call %tz.string @tz.string.allocate(i64 %total)
  %unit_out = extractvalue %tz.string %unit_result, 0
  br label %write
allocate_bytes:
  %byte_result = call %tz.string @tz.string.allocate_latin1(i64 %total)
  %byte_out = extractvalue %tz.string %byte_result, 0
  br label %write
write:
  %result = phi %tz.string [ zeroinitializer, %allocate_inline ], [ %unit_result, %allocate_units ], [ %byte_result, %allocate_bytes ]
  %output = phi ptr [ %out_slot, %allocate_inline ], [ %unit_out, %allocate_units ], [ %byte_out, %allocate_bytes ]
  br label %write_test
write_test:
  %index = phi i64 [ 0, %write ], [ %next, %write_step ]
  %offset = phi i64 [ 0, %write ], [ %after_part, %write_step ]
  %more = icmp ult i64 %index, %count
  br i1 %more, label %write_body, label %done
write_body:
  %first = icmp eq i64 %index, 0
  br i1 %first, label %write_part, label %write_separator
write_separator:
  call void @tz.string.put(ptr %output, i64 %offset, ptr %separator, i64 %separator_word, i1 %wide)
  %after_separator = add i64 %offset, %separator_length
  br label %write_part
write_part:
  %part_offset = phi i64 [ %offset, %write_body ], [ %after_separator, %write_separator ]
  %part_pointer = getelementptr inbounds %tz.string, ptr %parts, i64 %index
  %part = load %tz.string, ptr %part_pointer
  %part_raw_data = extractvalue %tz.string %part, 0
  %part_word = extractvalue %tz.string %part, 1
  %part_inl_bit = and i64 %part_word, 2305843009213693952
  %part_inl = icmp ne i64 %part_inl_bit, 0
  %part_data = select i1 %part_inl, ptr %part_pointer, ptr %part_raw_data
  %part_length = call i64 @tz.string.word_count(i64 %part_word)
  call void @tz.string.put(ptr %output, i64 %part_offset, ptr %part_data, i64 %part_word, i1 %wide)
  %after_part = add i64 %part_offset, %part_length
  br label %write_step
write_step:
  %next = add i64 %index, 1
  br label %write_test
done:
  br i1 %use_inline, label %done_inline, label %done_heap
done_inline:
  %tot8 = trunc i64 %total to i8
  %tag_base = select i1 %wide, i8 32, i8 96
  %tag = or i8 %tot8, %tag_base
  %tag_ptr = getelementptr inbounds i8, ptr %out_slot, i64 15
  store i8 %tag, ptr %tag_ptr, align 1
  %packed = load %tz.string, ptr %out_slot, align 8
  ret %tz.string %packed
done_heap:
  ret %tz.string %result
}
