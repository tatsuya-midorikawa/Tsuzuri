; PM03 / PM16: the integer parsers for `TSUZURI_STRINGS=compact` with inline SSO length decoding
; (self-contained so modules that parse without calling `tz.string.*` stay linkable).

define internal i1 @tz.integer.parse(ptr %input, i64 %length, i32 %bits, i1 %signed, ptr %out) nounwind {
entry:
  %inl_bit = and i64 %length, 2305843009213693952
  %is_inl = icmp ne i64 %inl_bit, 0
  %heap_len = and i64 %length, 2305843009213693951
  %top = lshr i64 %length, 56
  %inl_len = and i64 %top, 15
  %count = select i1 %is_inl, i64 %inl_len, i64 %heap_len
  %marked = and i64 %length, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  br i1 %latin1, label %bytes, label %units
bytes:
  %parsed = call i1 @tz.integer.parse.latin1(ptr %input, i64 %count, i32 %bits, i1 %signed, ptr %out)
  ret i1 %parsed
units:
  %legacy = call i1 @tz.integer.parse.utf16(ptr %input, i64 %count, i32 %bits, i1 %signed, ptr %out)
  ret i1 %legacy
}

define internal i1 @tz.integer.parse128(ptr %input, i64 %length, i1 %signed, ptr %out) nounwind {
entry:
  %inl_bit = and i64 %length, 2305843009213693952
  %is_inl = icmp ne i64 %inl_bit, 0
  %heap_len = and i64 %length, 2305843009213693951
  %top = lshr i64 %length, 56
  %inl_len = and i64 %top, 15
  %count = select i1 %is_inl, i64 %inl_len, i64 %heap_len
  %marked = and i64 %length, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  br i1 %latin1, label %bytes, label %units
bytes:
  %parsed = call i1 @tz.integer.parse128.latin1(ptr %input, i64 %count, i1 %signed, ptr %out)
  ret i1 %parsed
units:
  %legacy = call i1 @tz.integer.parse128.utf16(ptr %input, i64 %count, i1 %signed, ptr %out)
  ret i1 %legacy
}
