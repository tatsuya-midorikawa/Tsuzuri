; PM03 / PM16: the character functions for `TSUZURI_STRINGS=compact` with inline SSO support.

; A character up to U+00FF is a one-byte Latin-1 string (inline SSO on 64-bit targets); any other
; delegates to the UTF-16 display (which calls `@tz.string.new` -> inline UTF-16 SSO on 64-bit).
define internal %tz.string @tz.character.display(i32 %value) nounwind {
entry:
  %buf = alloca i8, align 1
  %small = icmp ule i32 %value, 255
  br i1 %small, label %latin1, label %utf16
latin1:
  %byte = trunc i32 %value to i8
  store i8 %byte, ptr %buf, align 1
  %result = call %tz.string @tz.string.make_latin1(ptr %buf, i64 1)
  ret %tz.string %result
utf16:
  %legacy = call %tz.string @tz.character.display.utf16(i32 %value)
  ret %tz.string %legacy
}

; `%source` points at a string. One Latin-1 byte is a character that is no surrogate; two Latin-1
; units are never a surrogate pair. Handles both heap and inline SSO strings.
define internal i32 @tz.character.parse(ptr %source, i1 %scalar) nounwind {
entry:
  %tmp = alloca %tz.string, align 8
  %text = load %tz.string, ptr %source
  %raw_data = extractvalue %tz.string %text, 0
  %word = extractvalue %tz.string %text, 1
  %inl_bit = and i64 %word, 2305843009213693952
  %is_inl = icmp ne i64 %inl_bit, 0
  %data = select i1 %is_inl, ptr %source, ptr %raw_data
  %heap_len = and i64 %word, 2305843009213693951
  %top = lshr i64 %word, 56
  %inl_len = and i64 %top, 15
  %len = select i1 %is_inl, i64 %inl_len, i64 %heap_len
  %marked = and i64 %word, 4611686018427387904
  %latin1 = icmp ne i64 %marked, 0
  br i1 %latin1, label %bytes, label %units
bytes:
  %single = icmp eq i64 %len, 1
  br i1 %single, label %byte, label %invalid
byte:
  %unit = load i8, ptr %data
  %value = zext i8 %unit to i32
  ret i32 %value
invalid:
  ret i32 -1
units:
  %norm0 = insertvalue %tz.string zeroinitializer, ptr %data, 0
  %norm = insertvalue %tz.string %norm0, i64 %len, 1
  store %tz.string %norm, ptr %tmp, align 8
  %legacy = call i32 @tz.character.parse.utf16(ptr %tmp, i1 %scalar)
  ret i32 %legacy
}
