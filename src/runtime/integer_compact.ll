; PM03 / PM16 / PR44: the integer parsers for compact strings with inline SSO length decoding
; and 8-digit SWAR base-10 Latin-1 parsing (self-contained so modules that parse without calling
; `tz.string.*` stay linkable).

define internal i1 @tz.integer.parse.latin1(ptr %input, i64 %length, i32 %bits, i1 %signed, ptr %out) nounwind {
entry:
  %meta = call i64 @tz.integer.scan.latin1(ptr %input, i64 %length, i1 %signed)
  %rejected = icmp eq i64 %meta, -1
  br i1 %rejected, label %fail, label %start
start:
  %first = and i64 %meta, 4294967295
  %base.shifted = lshr i64 %meta, 32
  %base = and i64 %base.shifted, 255
  %negative.shifted = lshr i64 %meta, 40
  %negative = trunc i64 %negative.shifted to i1
  %sign.bit = zext i1 %signed to i32
  %width = sub i32 %bits, %sign.bit
  %spare = sub i32 64, %width
  %spare.wide = zext i32 %spare to i64
  %ceiling = lshr i64 -1, %spare.wide
  %extra = and i1 %signed, %negative
  %extra.wide = zext i1 %extra to i64
  %limit = add i64 %ceiling, %extra.wide
  %decimal = icmp eq i64 %base, 10
  %reach = add i64 %first, 19
  %short = icmp ult i64 %reach, %length
  %lead.end = select i1 %short, i64 %reach, i64 %length
  br i1 %decimal, label %swar, label %prepare
swar:
  %swar.index = phi i64 [ %first, %start ], [ %swar.next, %swar.digits ]
  %swar.value = phi i64 [ 0, %start ], [ %swar.grown, %swar.digits ]
  %swar.next = add i64 %swar.index, 8
  %swar.has8 = icmp ule i64 %swar.next, %lead.end
  br i1 %swar.has8, label %swar.body, label %lead
swar.body:
  %swar.at = getelementptr inbounds i8, ptr %input, i64 %swar.index
  %swar.word = load i64, ptr %swar.at, align 1
  %swar.sub0 = sub i64 %swar.word, 3472328296227680304
  %swar.sub9 = sub i64 4123389851770370361, %swar.word
  %swar.borrows = or i64 %swar.sub0, %swar.sub9
  %swar.bad = and i64 %swar.borrows, -9187201950435737472
  %swar.ok = icmp eq i64 %swar.bad, 0
  br i1 %swar.ok, label %swar.digits, label %lead
swar.digits:
  %swar.m1 = mul i64 %swar.sub0, 2561
  %swar.s1 = lshr i64 %swar.m1, 8
  %swar.p1 = and i64 %swar.s1, 71777214294589695
  %swar.m2 = mul i64 %swar.p1, 6553601
  %swar.s2 = lshr i64 %swar.m2, 16
  %swar.p2 = and i64 %swar.s2, 281470681808895
  %swar.m3 = mul i64 %swar.p2, 42949672960001
  %swar.chunk = lshr i64 %swar.m3, 32
  %swar.scaled = mul i64 %swar.value, 100000000
  %swar.grown = add i64 %swar.scaled, %swar.chunk
  br label %swar
lead:
  %lead.index = phi i64 [ %swar.index, %swar ], [ %swar.index, %swar.body ], [ %lead.next, %lead.digit ]
  %lead.value = phi i64 [ %swar.value, %swar ], [ %swar.value, %swar.body ], [ %lead.grown, %lead.digit ]
  %lead.more = icmp ult i64 %lead.index, %lead.end
  br i1 %lead.more, label %lead.body, label %lead.exit
lead.body:
  %lead.at = getelementptr inbounds i8, ptr %input, i64 %lead.index
  %lead.char.byte = load i8, ptr %lead.at
  %lead.char = zext i8 %lead.char.byte to i16
  %lead.offset = sub i16 %lead.char, 48
  %lead.is = icmp ult i16 %lead.offset, 10
  br i1 %lead.is, label %lead.digit, label %lead.exit
lead.digit:
  %lead.digit.wide = zext i16 %lead.offset to i64
  %lead.scaled = mul i64 %lead.value, 10
  %lead.grown = add i64 %lead.scaled, %lead.digit.wide
  %lead.next = add i64 %lead.index, 1
  br label %lead
lead.exit:
  %lead.over = icmp ugt i64 %lead.value, %limit
  br i1 %lead.over, label %fail, label %lead.check
lead.check:
  %lead.complete = icmp eq i64 %lead.index, %length
  %lead.entered = icmp ne i64 %lead.index, %first
  br i1 %lead.complete, label %finish, label %lead.check20
lead.check20:
  %next20 = add i64 %lead.index, 1
  %one.more = icmp eq i64 %next20, %length
  %at.nineteen = icmp eq i64 %lead.index, %lead.end
  %try20 = and i1 %one.more, %at.nineteen
  br i1 %try20, label %lead.last, label %prepare
lead.last:
  %last.at = getelementptr inbounds i8, ptr %input, i64 %lead.index
  %last.char.byte = load i8, ptr %last.at
  %last.char = zext i8 %last.char.byte to i16
  %last.offset = sub i16 %last.char, 48
  %last.is = icmp ult i16 %last.offset, 10
  br i1 %last.is, label %lead.last.check, label %fail
lead.last.check:
  %last.digit = zext i16 %last.offset to i64
  %c10 = udiv i64 %limit, 10
  %c10.times = mul i64 %c10, 10
  %r10 = sub i64 %limit, %c10.times
  %over10 = icmp ugt i64 %lead.value, %c10
  %eq10 = icmp eq i64 %lead.value, %c10
  %past10 = icmp ugt i64 %last.digit, %r10
  %edge10 = and i1 %eq10, %past10
  %ovf10 = or i1 %over10, %edge10
  br i1 %ovf10, label %fail, label %lead.last.ok
lead.last.ok:
  %scaled10 = mul i64 %lead.value, 10
  %final20 = add i64 %scaled10, %last.digit
  br label %finish
prepare:
  %slow.index = phi i64 [ %first, %start ], [ %lead.index, %lead.check20 ]
  %slow.value = phi i64 [ 0, %start ], [ %lead.value, %lead.check20 ]
  %slow.previous = phi i1 [ false, %start ], [ %lead.entered, %lead.check20 ]
  %cutoff = udiv i64 %limit, %base
  %cutoff.times = mul i64 %cutoff, %base
  %last = sub i64 %limit, %cutoff.times
  br label %loop
loop:
  %index = phi i64 [ %slow.index, %prepare ], [ %after, %separator ], [ %next, %accumulate ]
  %value = phi i64 [ %slow.value, %prepare ], [ %value, %separator ], [ %grown, %accumulate ]
  %previous = phi i1 [ %slow.previous, %prepare ], [ false, %separator ], [ true, %accumulate ]
  %done = icmp eq i64 %index, %length
  br i1 %done, label %finish, label %body
body:
  %at = getelementptr inbounds i8, ptr %input, i64 %index
  %char.byte = load i8, ptr %at
  %char = zext i8 %char.byte to i16
  %underscore = icmp eq i16 %char, 95
  br i1 %underscore, label %separator, label %digit
separator:
  %after = add i64 %index, 1
  %trailing = icmp eq i64 %after, %length
  %lonely = xor i1 %previous, true
  %misplaced = or i1 %trailing, %lonely
  br i1 %misplaced, label %fail, label %loop
digit:
  %value.of = call i64 @tz.integer.digit(i16 %char)
  %valid = icmp ult i64 %value.of, %base
  %beyond = icmp ugt i64 %value, %cutoff
  %at.cutoff = icmp eq i64 %value, %cutoff
  %past.last = icmp ugt i64 %value.of, %last
  %edge = and i1 %at.cutoff, %past.last
  %overflow = or i1 %beyond, %edge
  %in.range = xor i1 %overflow, true
  %accepted = and i1 %valid, %in.range
  br i1 %accepted, label %accumulate, label %fail
accumulate:
  %scaled = mul i64 %value, %base
  %grown = add i64 %scaled, %value.of
  %next = add i64 %index, 1
  br label %loop
finish:
  %final = phi i64 [ %value, %loop ], [ %lead.value, %lead.check ], [ %final20, %lead.last.ok ]
  %negated = sub i64 0, %final
  %result = select i1 %negative, i64 %negated, i64 %final
  store i64 %result, ptr %out
  ret i1 true
fail:
  ret i1 false
}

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
