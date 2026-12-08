#!/usr/bin/env python3
"""Generate portable UTF vector IR from the retained scalar reference."""
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parent
PATTERN = re.compile(r"define internal [^\n]+ @([\w.]+)\([^\n]*\) nounwind \{\n.*?\n\}\n", re.S)


def constant(n, bits, value):
    return "<" + ", ".join(f"i{bits} {value}" for _ in range(n)) + ">"


def shuffle(n, bits, indexes):
    mask = "<" + ", ".join(f"i32 {i}" for i in indexes) + ">"
    return f"shufflevector <{n} x i{bits}> %v, <{n} x i{bits}> zeroinitializer, <{len(indexes)} x i32> {mask}"


def ascii_copy(utf8, width=16, suffix=""):
    ty, srcbits, dstbits = ("string", 8, 16) if utf8 else ("utf8string", 16, 8)
    cast = "zext" if utf8 else "trunc"
    return f"""define internal %tz.{ty} @tz.{ty}.from_ascii{suffix}(ptr %source, i64 %length) nounwind {{
entry:
  %result = call %tz.{ty} @tz.{ty}.allocate(i64 %length)
  %data = extractvalue %tz.{ty} %result, 0
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %vn, %vector ], [ %sn, %scalar ]
  %remaining = sub i64 %length, %i
  %enough = icmp uge i64 %remaining, {width}
  br i1 %enough, label %vector, label %tail
vector:
  %vp = getelementptr i{srcbits}, ptr %source, i64 %i
  %v = load <{width} x i{srcbits}>, ptr %vp, align {srcbits // 8}
  %converted = {cast} <{width} x i{srcbits}> %v to <{width} x i{dstbits}>
  %vq = getelementptr i{dstbits}, ptr %data, i64 %i
  store <{width} x i{dstbits}> %converted, ptr %vq, align {dstbits // 8}
  %vn = add i64 %i, {width}
  br label %loop
tail:
  %done = icmp eq i64 %i, %length
  br i1 %done, label %exit, label %scalar
scalar:
  %p = getelementptr i{srcbits}, ptr %source, i64 %i
  %a = load i{srcbits}, ptr %p, align {srcbits // 8}
  %b = {cast} i{srcbits} %a to i{dstbits}
  %q = getelementptr i{dstbits}, ptr %data, i64 %i
  store i{dstbits} %b, ptr %q, align {dstbits // 8}
  %sn = add i64 %i, 1
  br label %loop
exit:
  ret %tz.{ty} %result
}}
"""


def compare_vector(body, bits):
    width = 16 // (bits // 8)
    equality = ".equal(" in body
    byte_compare = not equality and bits == 8
    loop = "test" if byte_compare else "loop"
    a, b = ("%left_data", "%right_data") if byte_compare else ("%a", "%b")
    limit = "%an" if equality else "%length"
    count = width * 2
    body = body.replace(f"label %{loop}", "label %vector_loop", 1)
    body = body.replace("[ 0, %entry ]", "[ %vi, %vector_loop ]" +
                        ("" if equality else ", [ %vi, %vector_read ]"), 1)
    vector = f"""vector_loop:
  %vi = phi i64 [ 0, %entry ], [ %vector_next, %vector_advance ]
  %vector_remaining = sub i64 {limit}, %vi
  %vector_enough = icmp uge i64 %vector_remaining, {count}
  br i1 %vector_enough, label %vector_read, label %{loop}
vector_read:
  %vap = getelementptr i{bits}, ptr {a}, i64 %vi
  %vbp = getelementptr i{bits}, ptr {b}, i64 %vi
  %va = load <{width} x i{bits}>, ptr %vap, align {bits // 8}
  %vb = load <{width} x i{bits}>, ptr %vbp, align {bits // 8}
  %difference0 = xor <{width} x i{bits}> %va, %vb
"""
    if equality:
        vector += f"""  %second = add i64 %vi, {width}
  %va2p = getelementptr i{bits}, ptr {a}, i64 %second
  %vb2p = getelementptr i{bits}, ptr {b}, i64 %second
  %va2 = load <{width} x i{bits}>, ptr %va2p, align {bits // 8}
  %vb2 = load <{width} x i{bits}>, ptr %vb2p, align {bits // 8}
  %difference1 = xor <{width} x i{bits}> %va2, %vb2
  %difference = or <{width} x i{bits}> %difference0, %difference1
"""
    else:
        vector += f"  %difference = or <{width} x i{bits}> %difference0, zeroinitializer\n"
    vector += f"""  %vector_equal = icmp eq <{width} x i{bits}> %difference, zeroinitializer
  %vector_mask = bitcast <{width} x i1> %vector_equal to i{width}
  %vector_match = icmp eq i{width} %vector_mask, -1
  br i1 %vector_match, label %vector_advance, label %{ 'different' if equality else loop }
vector_advance:
  %vector_next = add i64 %vi, {count if equality else width}
  br label %vector_loop
"""
    return body.replace(loop + ":\n", vector + loop + ":\n", 1)


def compare_dispatch(body, bits):
    header = body[:body.index("entry:\n")]
    signature = re.fullmatch(
        r"define internal i32 @([\w.]+)\((%[\w.]+) %left, (%[\w.]+) %right\) nounwind \{\n",
        header,
    )
    if signature is None:
        raise ValueError(f"unexpected compare signature: {header.strip()}")
    name, left_type, right_type = signature.groups()
    threshold = (16 // (bits // 8)) * 2
    scalar = body.replace(f"@{name}(", f"@{name}.scalar(", 1)
    scalar = scalar.replace(" nounwind {", " nounwind alwaysinline {", 1)
    bulk = compare_vector(body, bits).replace(f"@{name}(", f"@{name}.bulk(", 1)
    bulk = bulk.replace(" nounwind {", " nounwind noinline {", 1)
    wrapper = header.replace(" nounwind {", " nounwind noinline {", 1) + f"""entry:
  %left_length = extractvalue {left_type} %left, 1
  %right_length = extractvalue {right_type} %right, 1
  %shorter = icmp ult i64 %left_length, %right_length
  %length = select i1 %shorter, i64 %left_length, i64 %right_length
  %bulk = icmp uge i64 %length, {threshold}
  br i1 %bulk, label %compare_bulk, label %compare_scalar
compare_scalar:
  %scalar = call i32 @{name}.scalar({left_type} %left, {right_type} %right)
  ret i32 %scalar
compare_bulk:
  %result = call i32 @{name}.bulk({left_type} %left, {right_type} %right)
  ret i32 %result
}}
"""
    return scalar + bulk + wrapper


def utf8_dfa_global():
    # 32-bit Shift-DFA (PR29): 12 valid states (ACC=2, SYNC=16) + 20 closed error states.
    entries = []
    for b in range(256):
        if b <= 0x7f:
            v = 0xcae2bb8a
        elif b <= 0x8f:
            v = 0xaef05f22
        elif b <= 0x9f:
            v = 0xbff05f22
        elif b <= 0xbf:
            v = 0xbf905f22
        elif b <= 0xc1:
            v = 0xc6318cbb
        elif b <= 0xdf:
            v = 0xcb8dc637
        elif b == 0xe0:
            v = 0xc6565dd9
        elif b <= 0xec:
            v = 0xc8c7771d
        elif b == 0xed:
            v = 0xc63318cc
        elif b <= 0xef:
            v = 0xc8c7771d
        elif b == 0xf0:
            v = 0xcbbaeeeb
        elif b <= 0xf3:
            v = 0xc8c97725
        elif b == 0xf4:
            v = 0xc6546551
        else:
            v = 0xc6318cbb
        entries.append(v)
    rows = []
    for i in range(0, 256, 8):
        chunk = ", ".join(f"i32 {entries[i + j]}" for j in range(8))
        rows.append("  " + chunk + ("," if i + 8 < 256 else ""))
    return "@tz.utf8.dfa = internal unnamed_addr constant [256 x i32] [\n" + "\n".join(rows) + "\n]\n"


def utf8_block():
    # Each block starts at a scalar boundary.
    # For validation/counting (output == null), mixed validates all legal non-ASCII blocks and trims
    # any incomplete 1-3 byte trailing lead sequence so the caller continues SIMD from its start;
    # returning zero means the 16-byte window contains an invalid UTF-8 sequence.
    # For writing (output != null), uniform ASCII/2B/3B/4B blocks convert in bulk and mixed blocks
    # return zero so the caller decodes one local 16-byte scalar window before resuming SIMD.
    text = """define internal { i64, i64 } @tz.utf8.block(ptr %source, ptr %output) nounwind {
entry:
  %v = load <16 x i8>, ptr %source, align 1
  %ascii = icmp ult <16 x i8> %v, """ + constant(16, 8, 128) + """
  %am = bitcast <16 x i1> %ascii to i16
  %all = icmp eq i16 %am, -1
  br i1 %all, label %ascii_write, label %non_ascii
ascii_write:
  %astore = icmp ne ptr %output, null
  br i1 %astore, label %ascii_store, label %ascii_done
ascii_store:
  %aw = zext <16 x i8> %v to <16 x i16>
  store <16 x i16> %aw, ptr %output, align 2
  br label %ascii_done
ascii_done:
  ret { i64, i64 } { i64 16, i64 16 }
non_ascii:
  %count_only = icmp eq ptr %output, null
  br i1 %count_only, label %mixed, label %write_classify
write_classify:
  %first_byte = extractelement <16 x i8> %v, i32 0
  %first_ascii = icmp ult i8 %first_byte, 128
  br i1 %first_ascii, label %no_block, label %test2
"""
    for width, n in [(2, 8), (3, 4), (4, 4)]:
        text += f"test{width}:\n"
        for j in range(width):
            text += f"  %b{width}_{j} = " + shuffle(16, 8, [i * width + j for i in range(n)]) + "\n"
        lo, hi = {2: (194, 223), 3: (224, 239), 4: (240, 244)}[width]
        text += f"  %lo{width} = icmp uge <{n} x i8> %b{width}_0, {constant(n,8,lo)}\n"
        text += f"  %hi{width} = icmp ule <{n} x i8> %b{width}_0, {constant(n,8,hi)}\n"
        text += f"  %ok{width}_0 = and <{n} x i1> %lo{width}, %hi{width}\n"
        for j in range(1, width):
            text += f"  %tag{width}_{j} = and <{n} x i8> %b{width}_{j}, {constant(n,8,192)}\n"
            text += f"  %cont{width}_{j} = icmp eq <{n} x i8> %tag{width}_{j}, {constant(n,8,128)}\n"
            text += f"  %ok{width}_{j} = and <{n} x i1> %ok{width}_{j-1}, %cont{width}_{j}\n"
        for j in range(width):
            mask = (127 >> width) if j == 0 else 63
            text += f"  %payload{width}_{j} = and <{n} x i8> %b{width}_{j}, {constant(n,8,mask)}\n"
            text += f"  %wide{width}_{j} = zext <{n} x i8> %payload{width}_{j} to <{n} x i32>\n"
        text += f"  %scalar{width}_0 = shl <{n} x i32> %wide{width}_0, {constant(n,32,6*(width-1))}\n"
        for j in range(1, width):
            text += f"  %shift{width}_{j} = shl <{n} x i32> %wide{width}_{j}, {constant(n,32,6*(width-1-j))}\n"
            text += f"  %scalar{width}_{j} = or <{n} x i32> %scalar{width}_{j-1}, %shift{width}_{j}\n"
        scalar = f"%scalar{width}_{width-1}"
        minimum = {2: 128, 3: 2048, 4: 65536}[width]
        text += f"  %shortest{width} = icmp uge <{n} x i32> {scalar}, {constant(n,32,minimum)}\n"
        text += f"  %range{width} = icmp ule <{n} x i32> {scalar}, {constant(n,32,0x10ffff)}\n"
        text += f"  %offset{width} = sub <{n} x i32> {scalar}, {constant(n,32,0xd800)}\n"
        text += f"  %nosurrogate{width} = icmp uge <{n} x i32> %offset{width}, {constant(n,32,2048)}\n"
        text += f"  %legal{width}a = and <{n} x i1> %shortest{width}, %range{width}\n"
        text += f"  %legal{width}b = and <{n} x i1> %legal{width}a, %nosurrogate{width}\n"
        text += f"  %legal{width} = and <{n} x i1> %legal{width}b, %ok{width}_{width-1}\n"
        text += f"  %mask{width} = bitcast <{n} x i1> %legal{width} to i{n}\n"
        text += f"  %all{width} = icmp eq i{n} %mask{width}, -1\n"
        following = f"test{width+1}" if width < 4 else "no_block"
        text += f"  br i1 %all{width}, label %store{width}, label %{following}\nstore{width}:\n"
        if width == 4:
            text += f"  %remainder4 = sub <4 x i32> {scalar}, {constant(4,32,65536)}\n"
            text += f"  %high4a = lshr <4 x i32> %remainder4, {constant(4,32,10)}\n"
            text += f"  %high4b = add <4 x i32> %high4a, {constant(4,32,0xd800)}\n"
            text += f"  %low4a = and <4 x i32> %remainder4, {constant(4,32,1023)}\n"
            text += f"  %low4b = add <4 x i32> %low4a, {constant(4,32,0xdc00)}\n"
            text += "  %high4 = trunc <4 x i32> %high4b to <4 x i16>\n  %low4 = trunc <4 x i32> %low4b to <4 x i16>\n"
            text += "  %units4 = shufflevector <4 x i16> %high4, <4 x i16> %low4, <8 x i32> <i32 0, i32 4, i32 1, i32 5, i32 2, i32 6, i32 3, i32 7>\n"
            text += "  store <8 x i16> %units4, ptr %output, align 2\n"
        else:
            text += f"  %units{width} = trunc <{n} x i32> {scalar} to <{n} x i16>\n"
            text += f"  store <{n} x i16> %units{width}, ptr %output, align 2\n"
        text += f"  ret {{ i64, i64 }} {{ i64 {n*width}, i64 {n*(2 if width==4 else 1)} }}\n"
    return text + utf8_mixed()


def utf8_mixed():
    text = """mixed:
"""
    for distance, minimum in [(1,194),(2,224),(3,240)]:
        indexes = [0] * distance + list(range(16,32-distance))
        mask = "<" + ", ".join(f"i32 {i}" for i in indexes) + ">"
        text += f"  %previous{distance} = shufflevector <16 x i8> zeroinitializer, <16 x i8> %v, <16 x i32> {mask}\n"
        text += f"  %lead_offset{distance} = sub <16 x i8> %previous{distance}, {constant(16,8,minimum)}\n"
        text += f"  %lead{distance} = icmp ult <16 x i8> %lead_offset{distance}, {constant(16,8,245-minimum)}\n"
    text += """  %expected12 = or <16 x i1> %lead1, %lead2
  %expected = or <16 x i1> %expected12, %lead3
  %tags = and <16 x i8> %v, """ + constant(16,8,192) + """
  %continuation = icmp eq <16 x i8> %tags, """ + constant(16,8,128) + """
  %bad_structure = xor <16 x i1> %expected, %continuation
  %legal_offset = sub <16 x i8> %v, """ + constant(16,8,194) + """
  %legal_lead = icmp ult <16 x i8> %legal_offset, """ + constant(16,8,51) + """
  %small_byte = icmp ult <16 x i8> %v, """ + constant(16,8,192) + """
  %legal_byte = or <16 x i1> %legal_lead, %small_byte
  %illegal_byte = xor <16 x i1> %legal_byte, """ + constant(16,1,1) + """
  %bad0 = or <16 x i1> %bad_structure, %illegal_byte
"""
    for j, (lead, limit, comparison) in enumerate([(224,160,"ult"),(237,160,"uge"),(240,144,"ult"),(244,144,"uge")],1):
        text += f"  %special{j} = icmp eq <16 x i8> %previous1, {constant(16,8,lead)}\n"
        text += f"  %outside{j} = icmp {comparison} <16 x i8> %v, {constant(16,8,limit)}\n"
        text += f"  %special_bad{j} = and <16 x i1> %special{j}, %outside{j}\n"
        text += f"  %bad{j} = or <16 x i1> %bad{j-1}, %special_bad{j}\n"
    text += """  %bad_mask = bitcast <16 x i1> %bad4 to i16
  %mixed_legal = icmp eq i16 %bad_mask, 0
  br i1 %mixed_legal, label %mixed_count, label %no_block
mixed_count:
  %tail15 = extractelement <16 x i8> %v, i32 15
  %tail14 = extractelement <16 x i8> %v, i32 14
  %tail13 = extractelement <16 x i8> %v, i32 13
  %inc15 = icmp uge i8 %tail15, 194
  %inc14 = icmp uge i8 %tail14, 224
  %inc13 = icmp uge i8 %tail13, 240
  %trim3 = select i1 %inc13, i64 3, i64 0
  %trim2 = select i1 %inc14, i64 2, i64 %trim3
  %trim = select i1 %inc15, i64 1, i64 %trim2
  %consumed = sub i64 16, %trim
  %trim16 = trunc i64 %trim to i16
  %keep_mask = lshr i16 -1, %trim16
  %starts = xor <16 x i1> %continuation, """ + constant(16,1,1) + """
  %four_leads = icmp uge <16 x i8> %v, """ + constant(16,8,240) + """
  %start_raw = bitcast <16 x i1> %starts to i16
  %four_raw = bitcast <16 x i1> %four_leads to i16
  %start_mask = and i16 %start_raw, %keep_mask
  %four_mask = and i16 %four_raw, %keep_mask
"""
    for name in ["start", "four"]:
        text += f"""  %{name}_half = lshr i16 %{name}_mask, 1
  %{name}_odd = and i16 %{name}_half, 21845
  %{name}_a = sub i16 %{name}_mask, %{name}_odd
  %{name}_shift2 = lshr i16 %{name}_a, 2
  %{name}_even2 = and i16 %{name}_a, 13107
  %{name}_odd2 = and i16 %{name}_shift2, 13107
  %{name}_b = add i16 %{name}_even2, %{name}_odd2
  %{name}_shift4 = lshr i16 %{name}_b, 4
  %{name}_c0 = add i16 %{name}_b, %{name}_shift4
  %{name}_c = and i16 %{name}_c0, 3855
  %{name}_shift8 = lshr i16 %{name}_c, 8
  %{name}_d = add i16 %{name}_c, %{name}_shift8
  %{name}_count = and i16 %{name}_d, 31
"""
    text += """  %unit_count = add i16 %start_count, %four_count
  %units = zext i16 %unit_count to i64
  %count0 = insertvalue { i64, i64 } zeroinitializer, i64 %consumed, 0
  %count1 = insertvalue { i64, i64 } %count0, i64 %units, 1
  ret { i64, i64 } %count1
no_block:
  ret { i64, i64 } zeroinitializer
}
"""
    return text


def utf16_block():
    text = """define internal { i64, i64 } @tz.utf16.block(ptr %source, ptr %output) nounwind {
entry:
  %v = load <8 x i16>, ptr %source, align 2
  %count_only = icmp eq ptr %output, null
  br i1 %count_only, label %count_ascii, label %test1
count_ascii:
  %count_ascii_lanes = icmp ult <8 x i16> %v, """ + constant(8, 16, 128) + """
  %count_ascii_mask = bitcast <8 x i1> %count_ascii_lanes to i8
  %count_all_ascii = icmp eq i8 %count_ascii_mask, -1
  br i1 %count_all_ascii, label %count_ascii_done, label %count_bmp
count_ascii_done:
  ret { i64, i64 } { i64 8, i64 8 }
count_bmp:
  %count_masked = and <8 x i16> %v, """ + constant(8, 16, 0xf800) + """
  %count_surrogates = icmp eq <8 x i16> %count_masked, """ + constant(8, 16, 0xd800) + """
  %count_mask = bitcast <8 x i1> %count_surrogates to i8
  %count_none = icmp eq i8 %count_mask, 0
  br i1 %count_none, label %count_widths, label %fallback
count_widths:
  %count_two = icmp uge <8 x i16> %v, """ + constant(8, 16, 128) + """
  %count_three = icmp uge <8 x i16> %v, """ + constant(8, 16, 2048) + """
  %count_twos = zext <8 x i1> %count_two to <8 x i16>
  %count_threes = zext <8 x i1> %count_three to <8 x i16>
  %count_extra = add <8 x i16> %count_twos, %count_threes
  %count_sum = call i16 @llvm.vector.reduce.add.v8i16(<8 x i16> %count_extra)
  %count_wide = zext i16 %count_sum to i64
  %count_bytes = add i64 %count_wide, 8
  %count_a = insertvalue { i64, i64 } zeroinitializer, i64 8, 0
  %count_b = insertvalue { i64, i64 } %count_a, i64 %count_bytes, 1
  ret { i64, i64 } %count_b
test1:
"""
    for width, lo, hi in [(1, 0, 127), (2, 128, 2047), (3, 2048, 65535)]:
        if width > 1:
            text += f"test{width}:\n"
        text += f"  %lo{width} = icmp uge <8 x i16> %v, {constant(8,16,lo)}\n"
        text += f"  %hi{width} = icmp ule <8 x i16> %v, {constant(8,16,hi)}\n"
        text += f"  %range{width} = and <8 x i1> %lo{width}, %hi{width}\n"
        if width == 3:
            text += f"  %offset = sub <8 x i16> %v, {constant(8,16,0xd800)}\n  %nonsurrogate = icmp uge <8 x i16> %offset, {constant(8,16,2048)}\n  %legal3 = and <8 x i1> %range3, %nonsurrogate\n"
        mask = "%legal3" if width == 3 else f"%range{width}"
        text += f"  %mask{width} = bitcast <8 x i1> {mask} to i8\n  %all{width} = icmp eq i8 %mask{width}, -1\n"
        following = f"test{width+1}" if width < 3 else "fallback"
        text += f"  br i1 %all{width}, label %write{width}, label %{following}\nwrite{width}:\n  %do_store{width} = icmp ne ptr %output, null\n  br i1 %do_store{width}, label %store{width}, label %done{width}\nstore{width}:\n"
        for j in range(width):
            shift = 6 * (width - j - 1)
            mask = 127 if width == 1 else ((31 if width == 2 else 15) if j == 0 else 63)
            tag = 0 if width == 1 else ((192 if width == 2 else 224) if j == 0 else 128)
            text += f"  %shift{width}_{j} = lshr <8 x i16> %v, {constant(8,16,shift)}\n"
            text += f"  %payload{width}_{j} = and <8 x i16> %shift{width}_{j}, {constant(8,16,mask)}\n"
            text += f"  %tag{width}_{j} = or <8 x i16> %payload{width}_{j}, {constant(8,16,tag)}\n"
            text += f"  %byte{width}_{j} = trunc <8 x i16> %tag{width}_{j} to <8 x i8>\n"
        if width == 1:
            text += "  store <8 x i8> %byte1_0, ptr %output, align 1\n"
        elif width == 2:
            indexes = ", ".join(f"i32 {i}" for j in range(8) for i in (j, j+8))
            text += f"  %bytes2 = shufflevector <8 x i8> %byte2_0, <8 x i8> %byte2_1, <16 x i32> <{indexes}>\n  store <16 x i8> %bytes2, ptr %output, align 1\n"
        else:
            # Three 8-byte stores keep the exact 24-byte allocation boundary.
            text += "  %joined = shufflevector <8 x i8> %byte3_0, <8 x i8> %byte3_1, <16 x i32> <" + ", ".join(f"i32 {i}" for i in range(16)) + ">\n"
            text += "  %third = shufflevector <8 x i8> %byte3_2, <8 x i8> zeroinitializer, <16 x i32> <" + ", ".join(f"i32 {i}" for i in range(16)) + ">\n"
            for group in range(3):
                indexes = [((i // 3) + (0, 8, 16)[i % 3]) for i in range(group*8, group*8+8)]
                text += f"  %part{group} = shufflevector <16 x i8> %joined, <16 x i8> %third, <8 x i32> <" + ", ".join(f"i32 {i}" for i in indexes) + ">\n"
                text += f"  %out{group} = getelementptr i8, ptr %output, i64 {group*8}\n  store <8 x i8> %part{group}, ptr %out{group}, align 1\n"
        text += f"  br label %done{width}\ndone{width}:\n  ret {{ i64, i64 }} {{ i64 8, i64 {8*width} }}\n"
    return text + "fallback:\n  ret { i64, i64 } zeroinitializer\n}\n"


def utf8_simd_carry_body(counting):
    # Keiser-Lemire carry-over 16B SIMD loop (Method B, PR29):
    # Fixed 16B stride with <16 x i8> %prev carry, zero per-block trim overhead,
    # and a single boundary back-up before the tail when %may_inc is true.
    p1_mask = "<" + ", ".join(f"i32 {i}" for i in ([15] + list(range(16, 31)))) + ">"
    p2_mask = "<" + ", ".join(f"i32 {i}" for i in ([14, 15] + list(range(16, 30)))) + ">"
    p3_mask = "<" + ", ".join(f"i32 {i}" for i in ([13, 14, 15] + list(range(16, 29)))) + ">"
    fail_label = "fail" if counting else "invalid"
    text = """block_loop:
  %block_i = phi i64 [ 0, %entry ], [ %ascii_next, %ascii_advance ], [ %ascii_reset_next, %ascii_reset ], [ %simd_next, %simd_advance ]
  %prev = phi <16 x i8> [ zeroinitializer, %entry ], [ %prev, %ascii_advance ], [ zeroinitializer, %ascii_reset ], [ %v, %simd_advance ]
  %may_inc = phi i1 [ false, %entry ], [ false, %ascii_advance ], [ false, %ascii_reset ], [ true, %simd_advance ]
"""
    if counting:
        text += """  %block_total = phi i64 [ 0, %entry ], [ %ascii_total, %ascii_advance ], [ %ascii_reset_total, %ascii_reset ], [ %simd_total, %simd_advance ]
"""
    text += f"""  %remaining = sub i64 %byte_length, %block_i
  %enough = icmp uge i64 %remaining, 16
  br i1 %enough, label %block_read, label %block_scalar_start
block_read:
  %p = getelementptr i8, ptr %source, i64 %block_i
  %v = load <16 x i8>, ptr %p, align 1
  %high = icmp slt <16 x i8> %v, zeroinitializer
  %high_mask = bitcast <16 x i1> %high to i16
  %all_ascii = icmp eq i16 %high_mask, 0
  br i1 %all_ascii, label %ascii_check, label %simd_check
ascii_check:
  br i1 %may_inc, label %ascii_prev_check, label %ascii_advance
ascii_prev_check:
  %pt1 = extractelement <16 x i8> %prev, i32 15
  %pt2 = extractelement <16 x i8> %prev, i32 14
  %pt3 = extractelement <16 x i8> %prev, i32 13
  %pi1 = icmp uge i8 %pt1, 194
  %pi2 = icmp uge i8 %pt2, 224
  %pi3 = icmp uge i8 %pt3, 240
  %pi12 = or i1 %pi1, %pi2
  %prev_inc = or i1 %pi12, %pi3
  br i1 %prev_inc, label %{fail_label}, label %ascii_reset
ascii_reset:
  %ascii_reset_next = add i64 %block_i, 16
"""
    if counting:
        text += """  %ascii_reset_total = add i64 %block_total, 16
  %ascii_reset_fits = icmp ule i64 %ascii_reset_total, 9007199254740991
  br i1 %ascii_reset_fits, label %block_loop, label %fail
"""
    else:
        text += "  br label %block_loop\n"
    text += """ascii_advance:
  %ascii_next = add i64 %block_i, 16
"""
    if counting:
        text += """  %ascii_total = add i64 %block_total, 16
  %ascii_fits = icmp ule i64 %ascii_total, 9007199254740991
  br i1 %ascii_fits, label %block_loop, label %fail
"""
    else:
        text += "  br label %block_loop\n"
    text += f"""simd_check:
  %p1 = shufflevector <16 x i8> %prev, <16 x i8> %v, <16 x i32> {p1_mask}
  %p2 = shufflevector <16 x i8> %prev, <16 x i8> %v, <16 x i32> {p2_mask}
  %p3 = shufflevector <16 x i8> %prev, <16 x i8> %v, <16 x i32> {p3_mask}
  %lead1 = icmp uge <16 x i8> %p1, {constant(16, 8, 194)}
  %lead2 = icmp uge <16 x i8> %p2, {constant(16, 8, 224)}
  %lead3 = icmp uge <16 x i8> %p3, {constant(16, 8, 240)}
  %expected12 = or <16 x i1> %lead1, %lead2
  %expected = or <16 x i1> %expected12, %lead3
  %continuation = icmp slt <16 x i8> %v, {constant(16, 8, -64)}
  %bad_struct = xor <16 x i1> %expected, %continuation
  %c0c1_bits = and <16 x i8> %v, {constant(16, 8, 254)}
  %is_c0c1 = icmp eq <16 x i8> %c0c1_bits, {constant(16, 8, 192)}
  %is_f5ff = icmp uge <16 x i8> %v, {constant(16, 8, 245)}
  %illegal = or <16 x i1> %is_c0c1, %is_f5ff
  %bad0 = or <16 x i1> %bad_struct, %illegal
"""
    for j, (lead, limit, comparison) in enumerate([(224, 160, "ult"), (237, 160, "uge"), (240, 144, "ult"), (244, 144, "uge")], 1):
        text += f"  %special{j} = icmp eq <16 x i8> %p1, {constant(16, 8, lead)}\n"
        text += f"  %outside{j} = icmp {comparison} <16 x i8> %v, {constant(16, 8, limit)}\n"
        text += f"  %special_bad{j} = and <16 x i1> %special{j}, %outside{j}\n"
        text += f"  %bad{j} = or <16 x i1> %bad{j - 1}, %special_bad{j}\n"
    text += f"""  %bad_mask = bitcast <16 x i1> %bad4 to i16
  %simd_ok = icmp eq i16 %bad_mask, 0
  br i1 %simd_ok, label %simd_advance, label %{fail_label}
simd_advance:
  %simd_next = add i64 %block_i, 16
"""
    if counting:
        text += f"""  %starts = xor <16 x i1> %continuation, {constant(16, 1, 1)}
  %fours = icmp uge <16 x i8> %v, {constant(16, 8, 240)}
  %start_mask = bitcast <16 x i1> %starts to i16
  %four_mask = bitcast <16 x i1> %fours to i16
"""
        for name in ["start", "four"]:
            text += f"""  %{name}_half = lshr i16 %{name}_mask, 1
  %{name}_odd = and i16 %{name}_half, 21845
  %{name}_a = sub i16 %{name}_mask, %{name}_odd
  %{name}_shift2 = lshr i16 %{name}_a, 2
  %{name}_even2 = and i16 %{name}_a, 13107
  %{name}_odd2 = and i16 %{name}_shift2, 13107
  %{name}_b = add i16 %{name}_even2, %{name}_odd2
  %{name}_shift4 = lshr i16 %{name}_b, 4
  %{name}_c0 = add i16 %{name}_b, %{name}_shift4
  %{name}_c = and i16 %{name}_c0, 3855
  %{name}_shift8 = lshr i16 %{name}_c, 8
  %{name}_d = add i16 %{name}_c, %{name}_shift8
  %{name}_count = and i16 %{name}_d, 31
"""
        text += """  %unit_count = add i16 %start_count, %four_count
  %units = zext i16 %unit_count to i64
  %simd_total = add i64 %block_total, %units
  %simd_fits = icmp ule i64 %simd_total, 9007199254740991
  br i1 %simd_fits, label %block_loop, label %fail
"""
    else:
        text += "  br label %block_loop\n"
    text += """block_scalar_start:
  br i1 %may_inc, label %tail_adjust, label %tail_ready
tail_adjust:
  %tb1 = extractelement <16 x i8> %prev, i32 15
  %tb2 = extractelement <16 x i8> %prev, i32 14
  %tb3 = extractelement <16 x i8> %prev, i32 13
  %ti1 = icmp uge i8 %tb1, 194
  %ti2 = icmp uge i8 %tb2, 224
  %ti3 = icmp uge i8 %tb3, 240
  %t3 = select i1 %ti3, i64 3, i64 0
  %t2 = select i1 %ti2, i64 2, i64 %t3
  %trim = select i1 %ti1, i64 1, i64 %t2
  %adj_i = sub i64 %block_i, %trim
"""
    if counting:
        text += """  %has_trim = icmp ne i64 %trim, 0
  %tlead2 = select i1 %ti2, i8 %tb2, i8 %tb3
  %tlead = select i1 %ti1, i8 %tb1, i8 %tlead2
  %tfour = icmp uge i8 %tlead, 240
  %t_one = zext i1 %has_trim to i64
  %t_extra_cond = and i1 %has_trim, %tfour
  %t_extra = zext i1 %t_extra_cond to i64
  %t_sub = add i64 %t_one, %t_extra
  %adj_total = sub i64 %block_total, %t_sub
"""
    text += "  br label %tail_ready\ntail_ready:\n"
    text += "  %start_i = phi i64 [ %block_i, %block_scalar_start ], [ %adj_i, %tail_adjust ]\n"
    if counting:
        text += "  %start_total = phi i64 [ %block_total, %block_scalar_start ], [ %adj_total, %tail_adjust ]\n"
    return text


def vector_loop(body, utf8, counting):
    if utf8 and counting:
        body = body.replace("label %count", "label %block_loop", 1)
        body = body.replace("[ 0, %entry ]", "[ %start_i, %tail_ready ]", 1)
        body = body.replace("[ 0, %entry ]", "[ %start_total, %tail_ready ]", 1)
        probe = utf8_simd_carry_body(True) + "  br label %count\n"
        return body.replace("count:\n", probe + "count:\n", 1)
    width = 16 if utf8 else 8
    srcbits, dstbits = (8, 16) if utf8 else (16, 8)
    loop, entry = ("count", "entry") if counting else ("write", "unicode")
    limit = "byte_length" if utf8 else "unit_length"
    body = body.replace(f"label %{loop}", "label %block_loop", 1)
    body = body.replace(f"[ 0, %{entry} ]", "[ %block_i, %block_scalar_start ]", 1)
    body = body.replace(f"[ 0, %{entry} ]", "[ %block_total, %block_scalar_start ]", 1)
    if utf8 and not counting:
        # On a mixed 16-byte window, decode scalars through one 16-byte window and return to SIMD.
        probe = f"""block_loop:
  %block_i = phi i64 [ 0, %{entry} ], [ %block_next, %block_advance ], [ %mi, %mixed_loop ]
  %block_total = phi i64 [ 0, %{entry} ], [ %block_total_next, %block_advance ], [ %mo, %mixed_loop ]
  %block_done = icmp eq i64 %block_i, %{limit}
  br i1 %block_done, label %block_scalar_start, label %block_width
block_width:
  %block_remaining = sub i64 %{limit}, %block_i
  %block_enough = icmp uge i64 %block_remaining, {width}
  br i1 %block_enough, label %block_read, label %block_scalar_start
block_read:
  %block_source = getelementptr i{srcbits}, ptr %source, i64 %block_i
  %block_destination = getelementptr inbounds i{dstbits}, ptr %data, i64 %block_total
  %block = call {{ i64, i64 }} @tz.utf8.block(ptr %block_source, ptr %block_destination)
  %block_consumed = extractvalue {{ i64, i64 }} %block, 0
  %block_produced = extractvalue {{ i64, i64 }} %block, 1
  %block_success = icmp ne i64 %block_consumed, 0
  br i1 %block_success, label %block_advance, label %mixed_start
block_advance:
  %block_next = add i64 %block_i, %block_consumed
  %block_total_next = add i64 %block_total, %block_produced
  br label %block_loop
mixed_start:
  %mixed_end = add i64 %block_i, 16
  br label %mixed_loop
mixed_loop:
  %mi = phi i64 [ %block_i, %mixed_start ], [ %mi_next, %mixed_single ], [ %mi_next, %mixed_double ]
  %mo = phi i64 [ %block_total, %mixed_start ], [ %mo_single, %mixed_single ], [ %mo_double, %mixed_double ]
  %mixed_done = icmp uge i64 %mi, %mixed_end
  br i1 %mixed_done, label %block_loop, label %mixed_decode
mixed_decode:
  %mitem = call {{ i32, i64 }} @tz.string.decode_utf8(ptr %source, i64 %byte_length, i64 %mi, i1 true)
  %mval = extractvalue {{ i32, i64 }} %mitem, 0
  %mi_next = extractvalue {{ i32, i64 }} %mitem, 1
  %mp = getelementptr inbounds i16, ptr %data, i64 %mo
  %mo_single = add i64 %mo, 1
  %msup = icmp uge i32 %mval, 65536
  br i1 %msup, label %mixed_double, label %mixed_single
mixed_single:
  %munit = trunc i32 %mval to i16
  store i16 %munit, ptr %mp
  br label %mixed_loop
mixed_double:
  %moff = sub i32 %mval, 65536
  %mhb = lshr i32 %moff, 10
  %mlb = and i32 %moff, 1023
  %mh = add i32 %mhb, 55296
  %ml = add i32 %mlb, 56320
  %mhu = trunc i32 %mh to i16
  %mlu = trunc i32 %ml to i16
  store i16 %mhu, ptr %mp
  %mlp = getelementptr inbounds i16, ptr %data, i64 %mo_single
  store i16 %mlu, ptr %mlp
  %mo_double = add i64 %mo, 2
  br label %mixed_loop
block_scalar_start:
  br label %{loop}
"""
        return body.replace(f"{loop}:\n", probe + f"{loop}:\n", 1)
    probe = f"""block_loop:
  %block_i = phi i64 [ 0, %{entry} ], [ %block_next, %block_advance ]
  %block_total = phi i64 [ 0, %{entry} ], [ %block_total_next, %block_advance ]
  %block_done = icmp eq i64 %block_i, %{limit}
  br i1 %block_done, label %block_scalar_start, label %block_width
block_width:
  %block_remaining = sub i64 %{limit}, %block_i
  %block_enough = icmp uge i64 %block_remaining, {width}
  br i1 %block_enough, label %block_read, label %block_scalar_start
block_read:
  %block_source = getelementptr i{srcbits}, ptr %source, i64 %block_i
"""
    out = "null"
    if not counting:
        probe += f"  %block_destination = getelementptr inbounds i{dstbits}, ptr %data, i64 %block_total\n"
        out = "%block_destination"
    fail_target = "fail" if (counting and utf8) else "block_scalar_start"
    probe += f"""  %block = call {{ i64, i64 }} @tz.utf{8 if utf8 else 16}.block(ptr %block_source, ptr {out})
  %block_consumed = extractvalue {{ i64, i64 }} %block, 0
  %block_produced = extractvalue {{ i64, i64 }} %block, 1
  %block_success = icmp ne i64 %block_consumed, 0
  br i1 %block_success, label %block_advance, label %{fail_target}
block_advance:
  %block_next = add i64 %block_i, %block_consumed
  %block_total_next = add i64 %block_total, %block_produced
"""
    if counting and utf8:
        probe += "  %block_fits = icmp ule i64 %block_total_next, 9007199254740991\n  br i1 %block_fits, label %block_loop, label %fail\n"
    else:
        probe += "  br label %block_loop\n"
    probe += f"block_scalar_start:\n  br label %{loop}\n"
    return body.replace(f"{loop}:\n", probe + f"{loop}:\n", 1)


def validation_vector(body):
    body = body.replace("label %loop", "label %bulk", 1)
    body = body.replace("[ 0, %entry ]", "[ %bulk_i, %scalar_start ]", 1)
    return body.replace("loop:\n", """bulk:
  %bulk_i = phi i64 [ 0, %entry ], [ %bulk_next, %bulk_advance ]
  %remaining = sub i64 %unit_length, %bulk_i
  %enough = icmp uge i64 %remaining, 8
  br i1 %enough, label %bulk_read, label %scalar_start
bulk_read:
  %vp = getelementptr i16, ptr %source, i64 %bulk_i
  %v = load <8 x i16>, ptr %vp, align 2
  %masked = and <8 x i16> %v, """ + constant(8,16,0xf800) + """
  %surrogates = icmp eq <8 x i16> %masked, """ + constant(8,16,0xd800) + """
  %mask = bitcast <8 x i1> %surrogates to i8
  %none = icmp eq i8 %mask, 0
  br i1 %none, label %bulk_advance, label %scalar_start
bulk_advance:
  %bulk_next = add i64 %bulk_i, 8
  br label %bulk
scalar_start:
  br label %loop
loop:
""", 1)


def validation_utf8_detail(_body):
    # D32: SIMD carry-over skips valid 16B windows, backs up across any trailing 1..3B lead on
    # boundary/error exit, and finishes with Shift-DFA + packed partial(s) to compute
    # { valid_up_to, error_code } (0 = valid, -1 = incomplete EOF, 1..3 = invalid maximal subpart).
    simd = utf8_simd_carry_body(False).replace("label %invalid", "label %block_scalar_start")
    for old, new in [
        ("block_read", "detail_block_read"),
        ("block_scalar_start", "detail_scalar_start"),
    ]:
        simd = simd.replace(old, new)
    return ("""define internal { i64, i64 } @tz.utf8string.validate_detail(ptr %source, i64 %byte_length) nounwind {
entry:
  br label %block_loop
""" + simd + """  br label %dfa_loop
dfa_loop:
  %k = phi i64 [ %start_i, %tail_ready ], [ %k_next, %dfa_advance ]
  %s = phi i32 [ 2, %tail_ready ], [ %t, %dfa_advance ]
  %done = icmp eq i64 %k, %byte_length
  br i1 %done, label %eof_check, label %dfa_step
dfa_step:
  %bp = getelementptr inbounds i8, ptr %source, i64 %k
  %b = load i8, ptr %bp, align 1
  %idx = zext i8 %b to i64
  %ep = getelementptr inbounds [256 x i32], ptr @tz.utf8.dfa, i64 0, i64 %idx
  %w = load i32, ptr %ep, align 4
  %sh = and i32 %s, 31
  %t = lshr i32 %w, %sh
  %tm = and i32 %t, 31
  %vm = lshr i32 1146724997, %tm
  %vbit = and i32 %vm, 1
  %ok = icmp ne i32 %vbit, 0
  br i1 %ok, label %dfa_advance, label %dfa_err
dfa_advance:
  %k_next = add i64 %k, 1
  br label %dfa_loop
dfa_err:
  %s64 = zext i32 %sh to i64
  %psh = shl i64 %s64, 1
  %p_raw = lshr i64 2310365577631514627, %psh
  %plen = and i64 %p_raw, 3
  %p_zero = icmp eq i64 %plen, 0
  %k_back = sub i64 %k, %plen
  %up_to = select i1 %p_zero, i64 %k, i64 %k_back
  %elen = select i1 %p_zero, i64 1, i64 %plen
  %r0 = insertvalue { i64, i64 } zeroinitializer, i64 %up_to, 0
  %r1 = insertvalue { i64, i64 } %r0, i64 %elen, 1
  ret { i64, i64 } %r1
eof_check:
  %s_end = and i32 %s, 31
  %at_acc = icmp eq i32 %s_end, 2
  br i1 %at_acc, label %valid_all, label %eof_inc
valid_all:
  %va0 = insertvalue { i64, i64 } zeroinitializer, i64 %byte_length, 0
  ret { i64, i64 } %va0
eof_inc:
  %se64 = zext i32 %s_end to i64
  %epsh = shl i64 %se64, 1
  %ep_raw = lshr i64 2310365577631514627, %epsh
  %ep_len = and i64 %ep_raw, 3
  %eup_to = sub i64 %byte_length, %ep_len
  %ei0 = insertvalue { i64, i64 } zeroinitializer, i64 %eup_to, 0
  %ei1 = insertvalue { i64, i64 } %ei0, i64 -1, 1
  ret { i64, i64 } %ei1
}
""")


def validation_utf8(_body):
    return ("""define internal i1 @tz.string.validate_utf8(ptr %source, i64 %byte_length) nounwind {
entry:
  br label %block_loop
""" + utf8_simd_carry_body(False) + """  br label %tail_loop
tail_loop:
  %i = phi i64 [ %start_i, %tail_ready ], [ %next, %tail_step ]
  %state = phi i32 [ 2, %tail_ready ], [ %state_next, %tail_step ]
  %done = icmp eq i64 %i, %byte_length
  br i1 %done, label %finish, label %tail_step
tail_step:
  %bp = getelementptr inbounds i8, ptr %source, i64 %i
  %byte = load i8, ptr %bp, align 1
  %idx = zext i8 %byte to i64
  %entry_p = getelementptr inbounds [256 x i32], ptr @tz.utf8.dfa, i64 0, i64 %idx
  %word = load i32, ptr %entry_p, align 4
  %shift = and i32 %state, 31
  %state_next = lshr i32 %word, %shift
  %next = add i64 %i, 1
  br label %tail_loop
finish:
  %final = and i32 %state, 31
  %valid = icmp eq i32 %final, 2
  ret i1 %valid
invalid:
  ret i1 false
}
""")


def latin1_tail(body, name):
    """The scalar reference that finishes a vector kernel: `<name>.scalar`, always inlined."""
    return body.replace(f"@{name}(", f"@{name}.scalar(", 1).replace(" nounwind {", " nounwind alwaysinline {", 1)


def latin1_is_latin1_units():
    return """define internal i1 @tz.string.is_latin1_units(ptr %data, i64 %length) nounwind {
entry:
  br label %vector
vector:
  %i = phi i64 [ 0, %entry ], [ %next, %advance ]
  %remaining = sub i64 %length, %i
  %enough = icmp uge i64 %remaining, 16
  br i1 %enough, label %read, label %tail
read:
  %first_pointer = getelementptr inbounds i16, ptr %data, i64 %i
  %first = load <8 x i16>, ptr %first_pointer, align 2
  %second_index = add i64 %i, 8
  %second_pointer = getelementptr inbounds i16, ptr %data, i64 %second_index
  %second = load <8 x i16>, ptr %second_pointer, align 2
  %either = or <8 x i16> %first, %second
  %high = and <8 x i16> %either, """ + constant(8, 16, -256) + """
  %clean = icmp eq <8 x i16> %high, zeroinitializer
  %mask = bitcast <8 x i1> %clean to i8
  %all = icmp eq i8 %mask, -1
  br i1 %all, label %advance, label %no
advance:
  %next = add i64 %i, 16
  br label %vector
tail:
  %tail_pointer = getelementptr inbounds i16, ptr %data, i64 %i
  %result = call i1 @tz.string.is_latin1_units.scalar(ptr %tail_pointer, i64 %remaining)
  ret i1 %result
no:
  ret i1 false
}
"""


def latin1_widen():
    return """define internal void @tz.string.widen(ptr %to, ptr %from, i64 %length) nounwind {
entry:
  br label %vector
vector:
  %i = phi i64 [ 0, %entry ], [ %next, %block ]
  %remaining = sub i64 %length, %i
  %enough = icmp uge i64 %remaining, 16
  br i1 %enough, label %block, label %tail
block:
  %source = getelementptr inbounds i8, ptr %from, i64 %i
  %bytes = load <16 x i8>, ptr %source, align 1
  %units = zext <16 x i8> %bytes to <16 x i16>
  %destination = getelementptr inbounds i16, ptr %to, i64 %i
  store <16 x i16> %units, ptr %destination, align 2
  %next = add i64 %i, 16
  br label %vector
tail:
  %tail_from = getelementptr inbounds i8, ptr %from, i64 %i
  %tail_to = getelementptr inbounds i16, ptr %to, i64 %i
  call void @tz.string.widen.scalar(ptr %tail_to, ptr %tail_from, i64 %remaining)
  ret void
}
"""


def latin1_widen_in_place():
    # From the end, so that the 32 bytes of a block are written over bytes that no block below reads.
    return """define internal void @tz.string.widen_in_place(ptr %data, i64 %length) nounwind {
entry:
  br label %vector
vector:
  %remaining = phi i64 [ %length, %entry ], [ %start, %block ]
  %enough = icmp uge i64 %remaining, 16
  br i1 %enough, label %block, label %tail
block:
  %start = sub i64 %remaining, 16
  %source = getelementptr inbounds i8, ptr %data, i64 %start
  %bytes = load <16 x i8>, ptr %source, align 1
  %units = zext <16 x i8> %bytes to <16 x i16>
  %destination = getelementptr inbounds i16, ptr %data, i64 %start
  store <16 x i16> %units, ptr %destination, align 2
  br label %vector
tail:
  call void @tz.string.widen_in_place.scalar(ptr %data, i64 %remaining)
  ret void
}
"""


def latin1_narrow_in_place():
    # The bytes of a block are written below the units of the next block, which is read after the store.
    return """define internal void @tz.string.narrow_in_place(ptr %data, i64 %length) nounwind {
entry:
  br label %vector
vector:
  %i = phi i64 [ 0, %entry ], [ %next, %block ]
  %remaining = sub i64 %length, %i
  %enough = icmp uge i64 %remaining, 16
  br i1 %enough, label %block, label %tail
block:
  %source = getelementptr inbounds i16, ptr %data, i64 %i
  %units = load <16 x i16>, ptr %source, align 2
  %bytes = trunc <16 x i16> %units to <16 x i8>
  %destination = getelementptr inbounds i8, ptr %data, i64 %i
  store <16 x i8> %bytes, ptr %destination, align 1
  %next = add i64 %i, 16
  br label %vector
tail:
  %j = phi i64 [ %i, %vector ], [ %j_next, %tail_copy ]
  %done = icmp eq i64 %j, %length
  br i1 %done, label %exit, label %tail_copy
tail_copy:
  %tail_source = getelementptr inbounds i16, ptr %data, i64 %j
  %unit = load i16, ptr %tail_source
  %byte = trunc i16 %unit to i8
  %tail_destination = getelementptr inbounds i8, ptr %data, i64 %j
  store i8 %byte, ptr %tail_destination
  %j_next = add i64 %j, 1
  br label %tail
exit:
  ret void
}
"""


def latin1_equal_mixed():
    return """define internal i1 @tz.string.equal_mixed(ptr %bytes, ptr %units, i64 %length) nounwind {
entry:
  br label %vector
vector:
  %i = phi i64 [ 0, %entry ], [ %next, %advance ]
  %remaining = sub i64 %length, %i
  %enough = icmp uge i64 %remaining, 16
  br i1 %enough, label %read, label %tail
read:
  %byte_pointer = getelementptr inbounds i8, ptr %bytes, i64 %i
  %byte_vector = load <16 x i8>, ptr %byte_pointer, align 1
  %unit_pointer = getelementptr inbounds i16, ptr %units, i64 %i
  %unit_vector = load <16 x i16>, ptr %unit_pointer, align 2
  %widened = zext <16 x i8> %byte_vector to <16 x i16>
  %same = icmp eq <16 x i16> %widened, %unit_vector
  %mask = bitcast <16 x i1> %same to i16
  %all = icmp eq i16 %mask, -1
  br i1 %all, label %advance, label %different
advance:
  %next = add i64 %i, 16
  br label %vector
tail:
  %tail_bytes = getelementptr inbounds i8, ptr %bytes, i64 %i
  %tail_units = getelementptr inbounds i16, ptr %units, i64 %i
  %result = call i1 @tz.string.equal_mixed.scalar(ptr %tail_bytes, ptr %tail_units, i64 %remaining)
  ret i1 %result
different:
  ret i1 false
}
"""


def latin1_compare_mixed():
    # A block that is not equal, and the end, go to the scalar reference, which finds the first
    # difference or compares the lengths; the blocks before it were equal.
    return """define internal i32 @tz.string.compare_mixed(ptr %bytes, i64 %byte_length, ptr %units, i64 %unit_length) nounwind {
entry:
  %shorter = icmp ult i64 %byte_length, %unit_length
  %length = select i1 %shorter, i64 %byte_length, i64 %unit_length
  br label %vector
vector:
  %i = phi i64 [ 0, %entry ], [ %next, %advance ]
  %remaining = sub i64 %length, %i
  %enough = icmp uge i64 %remaining, 16
  br i1 %enough, label %read, label %tail
read:
  %byte_pointer = getelementptr inbounds i8, ptr %bytes, i64 %i
  %byte_vector = load <16 x i8>, ptr %byte_pointer, align 1
  %unit_pointer = getelementptr inbounds i16, ptr %units, i64 %i
  %unit_vector = load <16 x i16>, ptr %unit_pointer, align 2
  %widened = zext <16 x i8> %byte_vector to <16 x i16>
  %same = icmp eq <16 x i16> %widened, %unit_vector
  %mask = bitcast <16 x i1> %same to i16
  %all = icmp eq i16 %mask, -1
  br i1 %all, label %advance, label %tail
advance:
  %next = add i64 %i, 16
  br label %vector
tail:
  %tail_bytes = getelementptr inbounds i8, ptr %bytes, i64 %i
  %tail_units = getelementptr inbounds i16, ptr %units, i64 %i
  %tail_byte_length = sub i64 %byte_length, %i
  %tail_unit_length = sub i64 %unit_length, %i
  %result = call i32 @tz.string.compare_mixed.scalar(ptr %tail_bytes, i64 %tail_byte_length, ptr %tail_units, i64 %tail_unit_length)
  ret i32 %result
}
"""


def latin1_encode_run():
    return """define internal i64 @tz.utf8string.encode_latin1_run(ptr %source, ptr %data, i64 %count) nounwind {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %i_next, %advance ]
  %o = phi i64 [ 0, %entry ], [ %o_next, %advance ]
  %done = icmp eq i64 %i, %count
  br i1 %done, label %exit, label %unit
unit:
  %from = getelementptr inbounds i8, ptr %source, i64 %i
  %byte = load i8, ptr %from
  %to = getelementptr inbounds i8, ptr %data, i64 %o
  %high = icmp slt i8 %byte, 0
  br i1 %high, label %pair, label %single
single:
  store i8 %byte, ptr %to
  %single_o = add i64 %o, 1
  br label %advance
pair:
  %lead_bits = lshr i8 %byte, 6
  %lead = or i8 %lead_bits, -64
  %tail_bits = and i8 %byte, 63
  %tail = or i8 %tail_bits, -128
  store i8 %lead, ptr %to
  %tail_to = getelementptr inbounds i8, ptr %to, i64 1
  store i8 %tail, ptr %tail_to
  %pair_o = add i64 %o, 2
  br label %advance
advance:
  %o_next = phi i64 [ %single_o, %single ], [ %pair_o, %pair ]
  %i_next = add i64 %i, 1
  br label %loop
exit:
  ret i64 %o
}
"""


def latin1_from_latin1():
    return """define internal %tz.utf8string @tz.utf8string.from_latin1(ptr %source, i64 %length) nounwind {
entry:
  br label %count
count:
  %counted = phi i64 [ 0, %entry ], [ %counted_next, %count_block ]
  %highs = phi i64 [ 0, %entry ], [ %highs_next, %count_block ]
  %count_remaining = sub i64 %length, %counted
  %count_enough = icmp uge i64 %count_remaining, 16
  br i1 %count_enough, label %count_block, label %count_tail
count_block:
  %count_pointer = getelementptr inbounds i8, ptr %source, i64 %counted
  %count_vector = load <16 x i8>, ptr %count_pointer, align 1
  %count_high = icmp slt <16 x i8> %count_vector, zeroinitializer
  %count_mask = bitcast <16 x i1> %count_high to i16
  %count_ones = call i16 @llvm.ctpop.i16(i16 %count_mask)
  %count_wide = zext i16 %count_ones to i64
  %highs_next = add i64 %highs, %count_wide
  %counted_next = add i64 %counted, 16
  br label %count
count_tail:
  %tail_index = phi i64 [ %counted, %count ], [ %tail_next, %tail_step ]
  %tail_highs = phi i64 [ %highs, %count ], [ %tail_highs_next, %tail_step ]
  %tail_done = icmp eq i64 %tail_index, %length
  br i1 %tail_done, label %allocate, label %tail_step
tail_step:
  %tail_pointer = getelementptr inbounds i8, ptr %source, i64 %tail_index
  %tail_byte = load i8, ptr %tail_pointer
  %tail_high = icmp slt i8 %tail_byte, 0
  %tail_increment = zext i1 %tail_high to i64
  %tail_highs_next = add i64 %tail_highs, %tail_increment
  %tail_next = add i64 %tail_index, 1
  br label %count_tail
allocate:
  %bytes = add i64 %length, %tail_highs
  %result = call %tz.utf8string @tz.utf8string.allocate(i64 %bytes)
  %data = extractvalue %tz.utf8string %result, 0
  %ascii = icmp eq i64 %bytes, %length
  br i1 %ascii, label %copy, label %write
copy:
  call void @tz.string.copy_bytes(ptr %data, ptr %source, i64 %length)
  ret %tz.utf8string %result
write:
  %w_i = phi i64 [ 0, %allocate ], [ %w_i_next, %w_continue ]
  %w_o = phi i64 [ 0, %allocate ], [ %w_o_next, %w_continue ]
  %w_remaining = sub i64 %length, %w_i
  %w_enough = icmp uge i64 %w_remaining, 16
  br i1 %w_enough, label %w_probe, label %w_tail
w_probe:
  %w_pointer = getelementptr inbounds i8, ptr %source, i64 %w_i
  %w_vector = load <16 x i8>, ptr %w_pointer, align 1
  %w_high = icmp slt <16 x i8> %w_vector, zeroinitializer
  %w_mask = bitcast <16 x i1> %w_high to i16
  %w_clean = icmp eq i16 %w_mask, 0
  %w_out = getelementptr inbounds i8, ptr %data, i64 %w_o
  br i1 %w_clean, label %w_ascii, label %w_encode
w_ascii:
  store <16 x i8> %w_vector, ptr %w_out, align 1
  %w_ascii_o = add i64 %w_o, 16
  br label %w_continue
w_encode:
  %w_written = call i64 @tz.utf8string.encode_latin1_run(ptr %w_pointer, ptr %w_out, i64 16)
  %w_encode_o = add i64 %w_o, %w_written
  br label %w_continue
w_continue:
  %w_o_next = phi i64 [ %w_ascii_o, %w_ascii ], [ %w_encode_o, %w_encode ]
  %w_i_next = add i64 %w_i, 16
  br label %write
w_tail:
  %w_tail_pointer = getelementptr inbounds i8, ptr %source, i64 %w_i
  %w_tail_out = getelementptr inbounds i8, ptr %data, i64 %w_o
  %w_tail_written = call i64 @tz.utf8string.encode_latin1_run(ptr %w_tail_pointer, ptr %w_tail_out, i64 %w_remaining)
  ret %tz.utf8string %result
}
"""


def latin1_to_ascii():
    return """define internal i1 @tz.string.to_ascii_latin1(ptr %to, ptr %from, i64 %length) nounwind {
entry:
  %fits = icmp ule i64 %length, 4096
  br i1 %fits, label %vector, label %invalid
vector:
  %i = phi i64 [ 0, %entry ], [ %next, %block ]
  %remaining = sub i64 %length, %i
  %enough = icmp uge i64 %remaining, 16
  br i1 %enough, label %read, label %tail
read:
  %source = getelementptr inbounds i8, ptr %from, i64 %i
  %bytes = load <16 x i8>, ptr %source, align 1
  %high = icmp slt <16 x i8> %bytes, zeroinitializer
  %mask = bitcast <16 x i1> %high to i16
  %clean = icmp eq i16 %mask, 0
  br i1 %clean, label %block, label %invalid
block:
  %destination = getelementptr inbounds i8, ptr %to, i64 %i
  store <16 x i8> %bytes, ptr %destination, align 1
  %next = add i64 %i, 16
  br label %vector
tail:
  %tail_to = getelementptr inbounds i8, ptr %to, i64 %i
  %tail_from = getelementptr inbounds i8, ptr %from, i64 %i
  %result = call i1 @tz.string.to_ascii_latin1.scalar(ptr %tail_to, ptr %tail_from, i64 %remaining)
  ret i1 %result
invalid:
  ret i1 false
}
"""


def latin1_utf8_scan():
    # 16 bytes at a time, each classified as ASCII, a continuation byte (0x80 to 0xBF), or a lead byte
    # (0xC2 or 0xC3) whose next byte is a continuation. Text is accepted when no byte is anything else and
    # there are as many leads as continuations, which is when the bytes are ASCII and pairs of a lead and
    # a continuation, as the scalar reference reads them. A block needs the byte after it, so the last
    # 16 bytes or fewer are classified one at a time.
    return """define internal { i64, i32 } @tz.string.utf8_scan(ptr %source, i64 %byte_length) nounwind {
entry:
  br label %vector
vector:
  %i = phi i64 [ 0, %entry ], [ %i_next, %advance ]
  %leads = phi i64 [ 0, %entry ], [ %leads_next, %advance ]
  %conts = phi i64 [ 0, %entry ], [ %conts_next, %advance ]
  %lanes = phi <16 x i8> [ zeroinitializer, %entry ], [ %lanes_next, %advance ]
  %remaining = sub i64 %byte_length, %i
  %enough = icmp uge i64 %remaining, 17
  br i1 %enough, label %read, label %tail
read:
  %pointer = getelementptr inbounds i8, ptr %source, i64 %i
  %v = load <16 x i8>, ptr %pointer, align 1
  %high = icmp slt <16 x i8> %v, zeroinitializer
  %high_mask = bitcast <16 x i1> %high to i16
  %ascii_block = icmp eq i16 %high_mask, 0
  br i1 %ascii_block, label %ascii, label %classify
ascii:
  %ascii_greater = icmp ugt <16 x i8> %v, %lanes
  %ascii_lanes = select <16 x i1> %ascii_greater, <16 x i8> %v, <16 x i8> %lanes
  br label %advance
classify:
  %follow_pointer = getelementptr inbounds i8, ptr %pointer, i64 1
  %n = load <16 x i8>, ptr %follow_pointer, align 1
  %lead_bits = and <16 x i8> %v, """ + constant(16, 8, 254) + """
  %is_lead = icmp eq <16 x i8> %lead_bits, """ + constant(16, 8, 194) + """
  %cont_bits = and <16 x i8> %v, """ + constant(16, 8, 192) + """
  %is_cont = icmp eq <16 x i8> %cont_bits, """ + constant(16, 8, 128) + """
  %next_bits = and <16 x i8> %n, """ + constant(16, 8, 192) + """
  %next_cont = icmp eq <16 x i8> %next_bits, """ + constant(16, 8, 128) + """
  %lead_ready = and <16 x i1> %is_lead, %next_cont
  %low = xor <16 x i1> %high, """ + constant(16, 1, "true") + """
  %fine_low = or <16 x i1> %low, %is_cont
  %fine = or <16 x i1> %fine_low, %lead_ready
  %fine_mask = bitcast <16 x i1> %fine to i16
  %all_fine = icmp eq i16 %fine_mask, -1
  br i1 %all_fine, label %counted, label %fail
counted:
  %lead_mask = bitcast <16 x i1> %is_lead to i16
  %cont_mask = bitcast <16 x i1> %is_cont to i16
  %lead_ones = call i16 @llvm.ctpop.i16(i16 %lead_mask)
  %cont_ones = call i16 @llvm.ctpop.i16(i16 %cont_mask)
  %lead_wide = zext i16 %lead_ones to i64
  %cont_wide = zext i16 %cont_ones to i64
  %classified_leads = add i64 %leads, %lead_wide
  %classified_conts = add i64 %conts, %cont_wide
  %high_part = and <16 x i8> %v, """ + constant(16, 8, 3) + """
  %high_shifted = shl <16 x i8> %high_part, """ + constant(16, 8, 6) + """
  %low_part = and <16 x i8> %n, """ + constant(16, 8, 63) + """
  %candidate = or <16 x i8> %high_shifted, %low_part
  %ascii_value = select <16 x i1> %low, <16 x i8> %v, <16 x i8> zeroinitializer
  %lane_value = select <16 x i1> %is_lead, <16 x i8> %candidate, <16 x i8> %ascii_value
  %lane_greater = icmp ugt <16 x i8> %lane_value, %lanes
  %classified_lanes = select <16 x i1> %lane_greater, <16 x i8> %lane_value, <16 x i8> %lanes
  br label %advance
advance:
  %leads_next = phi i64 [ %leads, %ascii ], [ %classified_leads, %counted ]
  %conts_next = phi i64 [ %conts, %ascii ], [ %classified_conts, %counted ]
  %lanes_next = phi <16 x i8> [ %ascii_lanes, %ascii ], [ %classified_lanes, %counted ]
  %i_next = add i64 %i, 16
  br label %vector
tail:
  %reduced = call i8 @llvm.vector.reduce.umax.v16i8(<16 x i8> %lanes)
  %reduced_wide = zext i8 %reduced to i32
  br label %tail_loop
tail_loop:
  %j = phi i64 [ %i, %tail ], [ %j_next, %tail_step ]
  %t_leads = phi i64 [ %leads, %tail ], [ %t_leads_next, %tail_step ]
  %t_conts = phi i64 [ %conts, %tail ], [ %t_conts_next, %tail_step ]
  %t_max = phi i32 [ %reduced_wide, %tail ], [ %t_max_next, %tail_step ]
  %t_done = icmp eq i64 %j, %byte_length
  br i1 %t_done, label %finish, label %t_read
t_read:
  %t_pointer = getelementptr inbounds i8, ptr %source, i64 %j
  %t_byte = load i8, ptr %t_pointer
  %t_ascii = icmp sge i8 %t_byte, 0
  br i1 %t_ascii, label %t_single, label %t_class
t_single:
  %t_single_value = zext i8 %t_byte to i32
  br label %tail_step
t_class:
  %t_cont_bits = and i8 %t_byte, -64
  %t_is_cont = icmp eq i8 %t_cont_bits, -128
  br i1 %t_is_cont, label %t_cont, label %t_lead_test
t_cont:
  %t_conts_counted = add i64 %t_conts, 1
  br label %tail_step
t_lead_test:
  %t_lead_bits = and i8 %t_byte, -2
  %t_is_lead = icmp eq i8 %t_lead_bits, -62
  br i1 %t_is_lead, label %t_pair, label %fail
t_pair:
  %t_follow_index = add i64 %j, 1
  %t_has_follow = icmp ult i64 %t_follow_index, %byte_length
  br i1 %t_has_follow, label %t_follow, label %fail
t_follow:
  %t_follow_pointer = getelementptr inbounds i8, ptr %source, i64 %t_follow_index
  %t_follow_byte = load i8, ptr %t_follow_pointer
  %t_follow_bits = and i8 %t_follow_byte, -64
  %t_follow_cont = icmp eq i8 %t_follow_bits, -128
  br i1 %t_follow_cont, label %t_lead, label %fail
t_lead:
  %t_high_bits = and i8 %t_byte, 3
  %t_high_wide = zext i8 %t_high_bits to i32
  %t_high_shifted = shl i32 %t_high_wide, 6
  %t_low_bits = and i8 %t_follow_byte, 63
  %t_low_wide = zext i8 %t_low_bits to i32
  %t_pair_value = or i32 %t_high_shifted, %t_low_wide
  %t_leads_counted = add i64 %t_leads, 1
  br label %tail_step
tail_step:
  %t_value = phi i32 [ %t_single_value, %t_single ], [ 0, %t_cont ], [ %t_pair_value, %t_lead ]
  %t_leads_next = phi i64 [ %t_leads, %t_single ], [ %t_leads, %t_cont ], [ %t_leads_counted, %t_lead ]
  %t_conts_next = phi i64 [ %t_conts, %t_single ], [ %t_conts_counted, %t_cont ], [ %t_conts, %t_lead ]
  %t_greater = icmp ugt i32 %t_value, %t_max
  %t_max_next = select i1 %t_greater, i32 %t_value, i32 %t_max
  %j_next = add i64 %j, 1
  br label %tail_loop
finish:
  %balanced = icmp eq i64 %t_leads, %t_conts
  br i1 %balanced, label %success, label %fail
success:
  %units = sub i64 %byte_length, %t_leads
  %result_units = insertvalue { i64, i32 } zeroinitializer, i64 %units, 0
  %result = insertvalue { i64, i32 } %result_units, i32 %t_max, 1
  ret { i64, i32 } %result
fail:
  ret { i64, i32 } { i64 -1, i32 0 }
}
"""


def valid_utf8_length_vector():
    # PR30: Lane-independent UTF-16 unit counting for already-validated UTF-8:
    # units = count(sbyte >= -64) + count(ubyte >= 240), accumulated across up to
    # 127 x 16B blocks per epoch without shuffles, carries, or boundary fallback.
    lo_mask = "<" + ", ".join(f"i32 {i}" for i in range(8)) + ">"
    hi_mask = "<" + ", ".join(f"i32 {i}" for i in range(8, 16)) + ">"
    return f"""define internal i64 @tz.string.valid_utf8_to_utf16_length(ptr %source, i64 %byte_length) nounwind {{
entry:
  %fits = icmp ule i64 %byte_length, 27021597764222973
  br i1 %fits, label %epoch_check, label %fail
epoch_check:
  %has_vec = icmp uge i64 %byte_length, 16
  br i1 %has_vec, label %epoch_loop, label %tail_loop
epoch_loop:
  %ei = phi i64 [ 0, %epoch_check ], [ %vi_after, %epoch_reduce ]
  %etotal = phi i64 [ 0, %epoch_check ], [ %etotal_next, %epoch_reduce ]
  br label %vec_loop
vec_loop:
  %vi = phi i64 [ %ei, %epoch_loop ], [ %vi_next, %vec_step ]
  %blocks = phi i64 [ 0, %epoch_loop ], [ %blocks_next, %vec_step ]
  %acc = phi <16 x i8> [ zeroinitializer, %epoch_loop ], [ %acc_next, %vec_step ]
  %vrem = sub i64 %byte_length, %vi
  %venough = icmp uge i64 %vrem, 16
  %not_full = icmp ult i64 %blocks, 127
  %cont_vec = and i1 %venough, %not_full
  br i1 %cont_vec, label %vec_step, label %epoch_reduce
vec_step:
  %vp = getelementptr inbounds i8, ptr %source, i64 %vi
  %v = load <16 x i8>, ptr %vp, align 1
  %nc_cmp = icmp sgt <16 x i8> %v, {constant(16, 8, -65)}
  %f4_cmp = icmp uge <16 x i8> %v, {constant(16, 8, -16)}
  %nc_ext = sext <16 x i1> %nc_cmp to <16 x i8>
  %f4_ext = sext <16 x i1> %f4_cmp to <16 x i8>
  %acc1 = sub <16 x i8> %acc, %nc_ext
  %acc_next = sub <16 x i8> %acc1, %f4_ext
  %vi_next = add i64 %vi, 16
  %blocks_next = add i64 %blocks, 1
  br label %vec_loop
epoch_reduce:
  %lo8 = shufflevector <16 x i8> %acc, <16 x i8> zeroinitializer, <8 x i32> {lo_mask}
  %hi8 = shufflevector <16 x i8> %acc, <16 x i8> zeroinitializer, <8 x i32> {hi_mask}
  %lo16 = zext <8 x i8> %lo8 to <8 x i16>
  %hi16 = zext <8 x i8> %hi8 to <8 x i16>
  %pair16 = add <8 x i16> %lo16, %hi16
  %sum16 = call i16 @llvm.vector.reduce.add.v8i16(<8 x i16> %pair16)
  %sum64 = zext i16 %sum16 to i64
  %etotal_next = add i64 %etotal, %sum64
  %vi_after = add i64 %vi, 0
  %more_epochs = icmp uge i64 %vrem, 16
  br i1 %more_epochs, label %epoch_loop, label %tail_loop
tail_loop:
  %ti = phi i64 [ 0, %epoch_check ], [ %vi_after, %epoch_reduce ], [ %ti_next, %tail_step ]
  %ttotal = phi i64 [ 0, %epoch_check ], [ %etotal_next, %epoch_reduce ], [ %ttotal_next, %tail_step ]
  %tdone = icmp eq i64 %ti, %byte_length
  br i1 %tdone, label %check_units, label %tail_step
tail_step:
  %tp = getelementptr inbounds i8, ptr %source, i64 %ti
  %tb = load i8, ptr %tp, align 1
  %tnc = icmp sge i8 %tb, -64
  %tf4 = icmp uge i8 %tb, -16
  %tnc_i = zext i1 %tnc to i64
  %tf4_i = zext i1 %tf4 to i64
  %tu = add i64 %tnc_i, %tf4_i
  %ttotal_next = add i64 %ttotal, %tu
  %ti_next = add i64 %ti, 1
  br label %tail_loop
check_units:
  %within = icmp ule i64 %ttotal, 9007199254740991
  br i1 %within, label %done_ok, label %fail
done_ok:
  ret i64 %ttotal
fail:
  ret i64 -1
}}
"""


def latin1_valid_utf8_scan():
    # PR30: In well-formed UTF-8, every scalar is <= U+00FF iff every unsigned byte is < 0xC4 (-60 signed),
    # and then units = byte_length - count(sbyte < -64). Single-latch loop lets LLVM unroll ASCII runs, and
    # non-ASCII Latin-1 blocks accumulate continuation counts in <16 x i8> (up to 255 blocks = 4,080 B per epoch)
    # without per-block bitmask extraction or scalar popcount.
    lo_mask = "<" + ", ".join(f"i32 {i}" for i in range(8)) + ">"
    hi_mask = "<" + ", ".join(f"i32 {i}" for i in range(8, 16)) + ">"
    return f"""define internal i64 @tz.string.valid_utf8_latin1_scan(ptr %source, i64 %byte_length) nounwind {{
entry:
  br label %epoch
epoch:
  %ei = phi i64 [ 0, %entry ], [ %i, %reduce_done ]
  %econts = phi i64 [ 0, %entry ], [ %econts_next, %reduce_done ]
  br label %vector
vector:
  %i = phi i64 [ %ei, %epoch ], [ %i_next, %advance ]
  %blocks = phi i64 [ 0, %epoch ], [ %blocks_next, %advance ]
  %acc = phi <16 x i8> [ zeroinitializer, %epoch ], [ %acc_next, %advance ]
  %remaining = sub i64 %byte_length, %i
  %enough = icmp uge i64 %remaining, 16
  %not_full = icmp ult i64 %blocks, 255
  %keep_going = and i1 %enough, %not_full
  br i1 %keep_going, label %read, label %reduce
read:
  %pointer = getelementptr inbounds i8, ptr %source, i64 %i
  %v = load <16 x i8>, ptr %pointer, align 1
  %high = icmp slt <16 x i8> %v, zeroinitializer
  %high_mask = bitcast <16 x i1> %high to i16
  %ascii_block = icmp eq i16 %high_mask, 0
  br i1 %ascii_block, label %advance, label %classify
classify:
  %above = icmp uge <16 x i8> %v, {constant(16, 8, -60)}
  %above_mask = bitcast <16 x i1> %above to i16
  %all_latin1 = icmp eq i16 %above_mask, 0
  br i1 %all_latin1, label %counted, label %fail
counted:
  %is_cont = icmp slt <16 x i8> %v, {constant(16, 8, -64)}
  %cont_ext = sext <16 x i1> %is_cont to <16 x i8>
  %acc_counted = sub <16 x i8> %acc, %cont_ext
  %blocks_counted = add i64 %blocks, 1
  br label %advance
advance:
  %blocks_next = phi i64 [ %blocks, %read ], [ %blocks_counted, %counted ]
  %acc_next = phi <16 x i8> [ %acc, %read ], [ %acc_counted, %counted ]
  %i_next = add i64 %i, 16
  br label %vector
reduce:
  %has_conts = icmp ne i64 %blocks, 0
  br i1 %has_conts, label %reduce_sum, label %reduce_done
reduce_sum:
  %lo8 = shufflevector <16 x i8> %acc, <16 x i8> zeroinitializer, <8 x i32> {lo_mask}
  %hi8 = shufflevector <16 x i8> %acc, <16 x i8> zeroinitializer, <8 x i32> {hi_mask}
  %lo16 = zext <8 x i8> %lo8 to <8 x i16>
  %hi16 = zext <8 x i8> %hi8 to <8 x i16>
  %pair16 = add <8 x i16> %lo16, %hi16
  %s0 = extractelement <8 x i16> %pair16, i32 0
  %s1 = extractelement <8 x i16> %pair16, i32 1
  %s2 = extractelement <8 x i16> %pair16, i32 2
  %s3 = extractelement <8 x i16> %pair16, i32 3
  %s4 = extractelement <8 x i16> %pair16, i32 4
  %s5 = extractelement <8 x i16> %pair16, i32 5
  %s6 = extractelement <8 x i16> %pair16, i32 6
  %s7 = extractelement <8 x i16> %pair16, i32 7
  %s01 = add i16 %s0, %s1
  %s23 = add i16 %s2, %s3
  %s45 = add i16 %s4, %s5
  %s67 = add i16 %s6, %s7
  %s0123 = add i16 %s01, %s23
  %s4567 = add i16 %s45, %s67
  %sum16 = add i16 %s0123, %s4567
  %sum64 = zext i16 %sum16 to i64
  %econts_sum = add i64 %econts, %sum64
  br label %reduce_done
reduce_done:
  %econts_next = phi i64 [ %econts, %reduce ], [ %econts_sum, %reduce_sum ]
  %more_epochs = icmp uge i64 %remaining, 16
  br i1 %more_epochs, label %epoch, label %tail_loop
tail_loop:
  %j = phi i64 [ %i, %reduce_done ], [ %j_next, %tail_step ]
  %t_conts = phi i64 [ %econts_next, %reduce_done ], [ %t_conts_next, %tail_step ]
  %t_done = icmp eq i64 %j, %byte_length
  br i1 %t_done, label %success, label %t_read
t_read:
  %t_pointer = getelementptr inbounds i8, ptr %source, i64 %j
  %t_byte = load i8, ptr %t_pointer
  %t_latin1 = icmp ult i8 %t_byte, -60
  br i1 %t_latin1, label %tail_step, label %fail
tail_step:
  %t_cont = icmp slt i8 %t_byte, -64
  %t_inc = zext i1 %t_cont to i64
  %t_conts_next = add i64 %t_conts, %t_inc
  %j_next = add i64 %j, 1
  br label %tail_loop
success:
  %units = sub i64 %byte_length, %t_conts
  ret i64 %units
fail:
  ret i64 -1
}}
"""


def latin1_decode_run():
    return """define internal { i64, i64 } @tz.string.utf8_to_latin1_run(ptr %source, ptr %data, i64 %limit) nounwind {
entry:
  br label %loop
loop:
  %j = phi i64 [ 0, %entry ], [ %j_next, %advance ]
  %k = phi i64 [ 0, %entry ], [ %k_next, %advance ]
  %done = icmp uge i64 %j, %limit
  br i1 %done, label %exit, label %read
read:
  %pointer = getelementptr inbounds i8, ptr %source, i64 %j
  %byte = load i8, ptr %pointer
  %ascii = icmp sge i8 %byte, 0
  br i1 %ascii, label %single, label %pair
single:
  %single_next = add i64 %j, 1
  br label %advance
pair:
  %follow_index = add i64 %j, 1
  %follow_pointer = getelementptr inbounds i8, ptr %source, i64 %follow_index
  %follow = load i8, ptr %follow_pointer
  %high_bits = and i8 %byte, 3
  %high_shifted = shl i8 %high_bits, 6
  %low_bits = and i8 %follow, 63
  %pair_value = or i8 %high_shifted, %low_bits
  %pair_next = add i64 %j, 2
  br label %advance
advance:
  %value = phi i8 [ %byte, %single ], [ %pair_value, %pair ]
  %j_next = phi i64 [ %single_next, %single ], [ %pair_next, %pair ]
  %destination = getelementptr inbounds i8, ptr %data, i64 %k
  store i8 %value, ptr %destination
  %k_next = add i64 %k, 1
  br label %loop
exit:
  %consumed = insertvalue { i64, i64 } zeroinitializer, i64 %j, 0
  %result = insertvalue { i64, i64 } %consumed, i64 %k, 1
  ret { i64, i64 } %result
}
"""


def latin1_utf8_to_latin1():
    # Blocks of 16 ASCII bytes are copied whole; a block with a byte above 0x7F is decoded by the scalar run,
    # which ends at the first scalar that starts at or after the block and so may take one byte of the next.
    return """define internal void @tz.string.utf8_to_latin1(ptr %source, i64 %byte_length, ptr %data) nounwind {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %i_next, %continue ]
  %o = phi i64 [ 0, %entry ], [ %o_next, %continue ]
  %remaining = sub i64 %byte_length, %i
  %enough = icmp uge i64 %remaining, 16
  br i1 %enough, label %probe, label %tail
probe:
  %pointer = getelementptr inbounds i8, ptr %source, i64 %i
  %v = load <16 x i8>, ptr %pointer, align 1
  %high = icmp slt <16 x i8> %v, zeroinitializer
  %mask = bitcast <16 x i1> %high to i16
  %clean = icmp eq i16 %mask, 0
  %out = getelementptr inbounds i8, ptr %data, i64 %o
  br i1 %clean, label %ascii, label %decode
ascii:
  store <16 x i8> %v, ptr %out, align 1
  %ascii_i = add i64 %i, 16
  %ascii_o = add i64 %o, 16
  br label %continue
decode:
  %run = call { i64, i64 } @tz.string.utf8_to_latin1_run(ptr %pointer, ptr %out, i64 16)
  %consumed = extractvalue { i64, i64 } %run, 0
  %written = extractvalue { i64, i64 } %run, 1
  %decode_i = add i64 %i, %consumed
  %decode_o = add i64 %o, %written
  br label %continue
continue:
  %i_next = phi i64 [ %ascii_i, %ascii ], [ %decode_i, %decode ]
  %o_next = phi i64 [ %ascii_o, %ascii ], [ %decode_o, %decode ]
  br label %loop
tail:
  %tail_pointer = getelementptr inbounds i8, ptr %source, i64 %i
  %tail_out = getelementptr inbounds i8, ptr %data, i64 %o
  %tail_run = call { i64, i64 } @tz.string.utf8_to_latin1_run(ptr %tail_pointer, ptr %tail_out, i64 %remaining)
  ret void
}
"""


# The Latin-1 kernels that have a 128-bit vector form: the scalar reference is kept beside it, as
# `<name>.scalar`, when the vector form ends in it.
LATIN1_VECTOR = {
    "tz.string.is_latin1_units": (True, latin1_is_latin1_units),
    "tz.string.widen": (True, latin1_widen),
    "tz.string.widen_in_place": (True, latin1_widen_in_place),
    "tz.string.narrow_in_place": (False, latin1_narrow_in_place),
    "tz.string.equal_mixed": (True, latin1_equal_mixed),
    "tz.string.compare_mixed": (True, latin1_compare_mixed),
    "tz.utf8string.from_latin1": (False, latin1_from_latin1),
    "tz.string.to_ascii_latin1": (True, latin1_to_ascii),
    "tz.string.utf8_scan": (False, latin1_utf8_scan),
    "tz.string.valid_utf8_latin1_scan": (False, latin1_valid_utf8_scan),
    "tz.string.utf8_to_latin1": (False, latin1_utf8_to_latin1),
}


def latin1_v128(reference):
    """The text of string_latin1_v128.ll: the reference, with the vector form of each kernel that has one."""
    functions = {m[1]: m[0] for m in PATTERN.finditer(reference)}
    missing = sorted(set(LATIN1_VECTOR) - set(functions))
    if missing:
        raise ValueError(f"string_latin1.ll does not define {missing}")
    pieces = []
    for name, body in functions.items():
        if name not in LATIN1_VECTOR:
            pieces.append(body)
            continue
        tail, build = LATIN1_VECTOR[name]
        if tail:
            pieces.append(latin1_tail(body, name))
        pieces.append(build())
    pieces.append(latin1_encode_run())
    pieces.append(latin1_decode_run())
    return ("; Generated by generate_utf.py; retain string_latin1.ll as reference.\n\n" + "\n".join(pieces) +
            "\ndeclare i16 @llvm.ctpop.i16(i16)\ndeclare i8 @llvm.vector.reduce.umax.v16i8(<16 x i8>)\n")


def write_lf(path, text):
    # LF on every host: Path.write_text would write CRLF on Windows, and the committed files are LF.
    with open(path, "w", encoding="utf-8", newline="\n") as file:
        file.write(text)


def main(output=ROOT):
    scalar_path = ROOT / "string_scalar.ll"
    scalar = scalar_path.read_text(encoding="utf-8")
    dfa_table = utf8_dfa_global()
    if not scalar.startswith(dfa_table):
        raise ValueError("string_scalar.ll @tz.utf8.dfa table drifted from generate_utf.py")
    functions = {m[1]: m[0] for m in PATTERN.finditer(scalar)}
    vector = []
    for name, body in functions.items():
        if name.endswith(".from_ascii"):
            body = ascii_copy(name == "tz.string.from_ascii")
        elif name.endswith(".equal"):
            body = compare_vector(body, 8 if "utf8string" in name else 16)
        elif name.endswith(".compare"):
            body = compare_dispatch(body, 8 if "utf8string" in name else 16)
        elif name == "tz.string.valid_utf8_to_utf16_length":
            body = valid_utf8_length_vector()
        elif name.endswith("_length"):
            body = vector_loop(body, name == "tz.string.utf8_to_utf16_length", True)
        elif name in ("tz.string.from_valid_utf8", "tz.string.try_from_utf8"):
            valid_only = name == "tz.string.from_valid_utf8"
            length_name = "tz.string.valid_utf8_to_utf16_length" if valid_only else "tz.string.utf8_to_utf16_length"
            fail_body = (
                "fail:\n  call void @llvm.trap()\n  unreachable\n"
                if valid_only
                else "fail:\n  ret %tz.string { ptr null, i64 -1 }\n"
            )
            body = f"""define internal %tz.string @{name}(ptr %source, i64 %byte_length) nounwind {{
entry:
  %short = icmp ult i64 %byte_length, 16
  br i1 %short, label %scalar_short, label %vector_entry
scalar_short:
  %short_result = call %tz.string @{name}.short(ptr %source, i64 %byte_length)
  ret %tz.string %short_result
vector_entry:
  %length = call i64 @{length_name}(ptr %source, i64 %byte_length)
  %valid = icmp sge i64 %length, 0
  br i1 %valid, label %write_entry, label %fail
write_entry:
  %written = call %tz.string @tz.string.write_utf8(ptr %source, i64 %byte_length, i64 %length)
  ret %tz.string %written
{fail_body}}}
"""
        elif name.endswith(".from_utf8") or name.endswith(".from_string"):
            utf8 = name.endswith(".from_utf8")
            length_name = "tz.string.utf8_to_utf16_length" if utf8 else "tz.utf8string.utf16_to_utf8_length"
            limit = "byte_length" if utf8 else "unit_length"
            body = body[:body.index("entry:")] + f"entry:\n  %length = call i64 @{length_name}(ptr %source, i64 %{limit})\n  %valid = icmp sge i64 %length, 0\n  br i1 %valid, label %allocate, label %fail\n" + body[body.index("allocate:"):]
            if utf8:
                write_utf8 = """define internal %tz.string @tz.string.write_utf8(ptr %source, i64 %byte_length, i64 %length) nounwind alwaysinline {
entry:
  br label %allocate
""" + body[body.index("allocate:\n"):body.index("fail:\n")] + "}\n"
                vector.append(vector_loop(write_utf8, True, False))
                body = body[:body.index("allocate:\n")] + """allocate:
  %result = call %tz.string @tz.string.write_utf8(ptr %source, i64 %byte_length, i64 %length)
  ret %tz.string %result
""" + body[body.index("fail:\n"):]
            else:
                write = """define internal void @tz.utf8string.write_utf16(ptr %source, i64 %unit_length, ptr nonnull %data) nounwind alwaysinline {
unicode:
  br label %write
""" + body[body.index("write:\n"):body.index("exit:\n")] + "exit:\n  ret void\n}\n"
                vector.append(vector_loop(write, False, False))
                body = body[:body.index("write:\n")].replace(
                    "  br label %write\n",
                    "  call void @tz.utf8string.write_utf16(ptr %source, i64 %unit_length, ptr %data)\n"
                    "  ret %tz.utf8string %result\n",
                ) + body[body.index("fail:\n"):]
            if utf8:
                # Re-enter the original count path only on failure to preserve
                # its encoding/size trap classification and evaluation order.
                body = body.replace(
                    "fail:\n  call void @llvm.trap()\n  unreachable\n",
                    "fail:\n  %legacy = call %tz.string @tz.string.from_utf8.scalar_failure(ptr %source, i64 %byte_length)\n  ret %tz.string %legacy\n",
                )
            header, implementation = body.split("entry:\n", 1)
            if utf8:
                body = header + """entry:
  %short = icmp ult i64 %byte_length, 16
  br i1 %short, label %scalar_short, label %vector_entry
scalar_short:
  %short_result = call %tz.string @tz.string.from_utf8.short(ptr %source, i64 %byte_length)
  ret %tz.string %short_result
vector_entry:
""" + implementation
            else:
                vector.append((header + "entry:\n" + implementation)
                              .replace("@tz.utf8string.from_string(", "@tz.utf8string.from_string.bulk(", 1)
                              .replace(" nounwind {", " nounwind noinline {", 1))
                body = header.replace(" nounwind {", " nounwind alwaysinline {") + """entry:
  %prefix_long = icmp uge i64 %unit_length, 16
  br i1 %prefix_long, label %prefix_fits_check, label %scalar
scalar:
  %scalar_result = call %tz.utf8string @tz.utf8string.from_string.short(ptr %source, i64 %unit_length)
  ret %tz.utf8string %scalar_result
prefix_fits_check:
  %prefix_fits = icmp ule i64 %unit_length, 9007199254740991
  br i1 %prefix_fits, label %prefix_read, label %fail
prefix_read:  %prefix = load <8 x i16>, ptr %source, align 2
  %prefix_masked = and <8 x i16> %prefix, """ + constant(8, 16, 0xf800) + """
  %prefix_surrogates = icmp eq <8 x i16> %prefix_masked, """ + constant(8, 16, 0xd800) + """
  %prefix_mask = bitcast <8 x i1> %prefix_surrogates to i8
  %prefix_none = icmp eq i8 %prefix_mask, 0
  br i1 %prefix_none, label %bulk, label %scalar
bulk:
  %bulk_result = call %tz.utf8string @tz.utf8string.from_string.bulk(ptr %source, i64 %unit_length)
  ret %tz.utf8string %bulk_result
fail:
  call void @llvm.trap()
  unreachable
}
"""
        elif name.endswith(".is_well_formed") or name.endswith(".to_well_formed"):
            body = validation_vector(body)
        elif name.endswith(".validate_utf8"):
            body = validation_utf8(body)
        elif name == "tz.utf8string.validate_detail":
            body = validation_utf8_detail(body)
        vector.append(body)
    for name in ["tz.string.from_ascii", "tz.utf8string.from_ascii",
                 "tz.string.from_utf8", "tz.string.from_valid_utf8",
                 "tz.string.try_from_utf8", "tz.utf8string.from_string"]:
        if name in ("tz.string.from_ascii", "tz.utf8string.from_ascii", "tz.string.from_utf8"):
            suffix = ".scalar_failure" if name == "tz.string.from_utf8" else ".scalar"
            body = functions[name].replace(f"@{name}(", f"@{name}{suffix}(", 1)
            for ascii_name in ["tz.string.from_ascii", "tz.utf8string.from_ascii"]:
                body = body.replace(f"@{ascii_name}(", f"@{ascii_name}.scalar(")
            vector.append(body.replace(" nounwind {", " nounwind alwaysinline {"))
        if not name.endswith(".from_ascii"):
            short = functions[name].replace(f"@{name}(", f"@{name}.short(", 1)
            for ascii_name in ["tz.string.from_ascii", "tz.utf8string.from_ascii"]:
                short = short.replace(f"@{ascii_name}(", f"@{ascii_name}.short(")
            vector.append(short.replace(" nounwind {", " nounwind alwaysinline {"))
    for utf8 in [True, False]:
        vector.append(ascii_copy(utf8, 8, ".short").replace(" nounwind {", " nounwind alwaysinline {"))
    write_lf(output / "string_v128.ll", "; Generated by generate_utf.py; retain string_scalar.ll as reference.\n\n" +
             dfa_table + "\n" + "\n".join(vector) + "\n" + utf8_block() + "\n" +
             utf16_block().replace(" nounwind {", " nounwind alwaysinline {") +
             "\ndeclare i16 @llvm.vector.reduce.add.v8i16(<8 x i16>)\n")
    write_lf(output / "string_latin1_v128.ll", latin1_v128((ROOT / "string_latin1.ll").read_text(encoding="utf-8")))


if __name__ == "__main__":
    import sys
    main(Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT)
