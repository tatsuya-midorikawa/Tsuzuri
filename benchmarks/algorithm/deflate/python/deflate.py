# Idiomatic pure Python 3 RFC 1951 DEFLATE (zero external libraries / no C zlib).

from __future__ import annotations

WINDOW_SIZE = 32768
HASH_BITS = 15
HASH_SIZE = 1 << HASH_BITS
BLOCK_SIZE = 65535

LEN_BASE = (
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
    35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
)
LEN_EXTRA = (
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
    3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
)
DIST_BASE = (
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
    257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
)
DIST_EXTRA = (
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
    7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
)
PRECODE_ORDER = (
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
)


def _init_tables():
    bitrev8 = [0] * 256
    crc_tab = [0] * 256
    for i in range(256):
        r = 0
        for b in range(8):
            r = (r << 1) | ((i >> b) & 1)
        bitrev8[i] = r
        c = i
        for _ in range(8):
            c = (0xEDB88320 ^ (c >> 1)) if (c & 1) else (c >> 1)
        crc_tab[i] = c

    len_slot = [0] * 259
    for slot in range(28):
        base = LEN_BASE[slot]
        for j in range(1 << LEN_EXTRA[slot]):
            len_slot[base + j] = slot
    len_slot[258] = 28

    dist_slot = [0] * 512
    for slot in range(30):
        base = DIST_BASE[slot] - 1
        span = 1 << DIST_EXTRA[slot]
        if slot < 16:
            for j in range(span):
                dist_slot[base + j] = slot
        else:
            for k in range(base >> 7, ((base + span - 1) >> 7) + 1):
                dist_slot[256 + k] = slot

    return tuple(bitrev8), tuple(len_slot), tuple(dist_slot), tuple(crc_tab)


BITREV8, LEN_SLOT, DIST_SLOT, CRC_TAB = _init_tables()


def _bitrev_n(code: int, n: int) -> int:
    return ((BITREV8[code & 0xFF] << 8) | BITREV8[(code >> 8) & 0xFF]) >> (16 - n)


def build_decode_table(lens: list[int] | bytes, primary_bits: int, is_litlen: bool) -> list[int] | None:
    count = [0] * 16
    max_len = 0
    for l in lens:
        if l > 0:
            if l > 15:
                return None
            count[l] += 1
            if l > max_len:
                max_len = l
    primary_size = 1 << primary_bits
    tab = [0] * primary_size
    if max_len == 0:
        return tab

    next_code = [0] * 16
    code = 0
    for b in range(1, 16):
        code = (code + count[b - 1]) << 1
        next_code[b] = code
    if next_code[max_len] + count[max_len] > (1 << max_len):
        return None

    for s, l in enumerate(lens):
        if l == 0:
            continue
        c = next_code[l]
        next_code[l] = c + 1
        rev = _bitrev_n(c, l)
        if is_litlen:
            if s < 256:
                entry = (s << 8) | l
            elif s == 256:
                entry = (2 << 29) | l
            elif s <= 285:
                idx = s - 257
                entry = (1 << 29) | (LEN_BASE[idx] << 8) | (LEN_EXTRA[idx] << 4) | l
            else:
                continue
        elif s < 30:
            entry = (1 << 29) | (DIST_BASE[s] << 8) | (DIST_EXTRA[s] << 4) | l
        else:
            continue

        if l <= primary_bits:
            for idx in range(rev, primary_size, 1 << l):
                tab[idx] = entry
        else:
            p_idx = rev & (primary_size - 1)
            p_ent = tab[p_idx]
            if (p_ent & 0x80000000) == 0:
                sub_bits = max_len - primary_bits
                sub_size = 1 << sub_bits
                sub_base = len(tab)
                tab.extend([0] * sub_size)
                tab[p_idx] = 0x80000000 | (sub_base << 8) | (sub_bits << 4) | primary_bits
            else:
                sub_base = (p_ent >> 8) & 0x1FFFFF
                sub_bits = (p_ent >> 4) & 15
            sub_size = 1 << sub_bits
            step = 1 << (l - primary_bits)
            for idx in range(rev >> primary_bits, sub_size, step):
                tab[sub_base + idx] = entry
    return tab


FIXED_LITLEN = build_decode_table([8] * 144 + [9] * 112 + [7] * 24 + [8] * 8, 9, True)
FIXED_DIST = build_decode_table([5] * 32, 5, False)
SINGLE_BYTES = tuple(bytes([i]) for i in range(256))


class Scratch:
    __slots__ = ("head", "prev", "tokens")

    def __init__(self) -> None:
        self.head = [-1] * HASH_SIZE
        self.prev = [0xFFFF] * WINDOW_SIZE
        self.tokens = [0] * BLOCK_SIZE


def max_compressed_size(src_len: int) -> int:
    return src_len + (src_len // BLOCK_SIZE + 2) * 16 + 128


def crc32(data: bytes | bytearray) -> int:
    tab = CRC_TAB
    c = 0xFFFFFFFF
    for b in data:
        c = tab[(c ^ b) & 0xFF] ^ (c >> 8)
    return (c ^ 0xFFFFFFFF) & 0xFFFFFFFF


def _build_huffman_codes(freqs: list[int], max_bits: int) -> tuple[list[int], list[int]]:
    num_syms = len(freqs)
    lens = [0] * num_syms
    codes = [0] * num_syms
    active_pairs = [(f, s) for s, f in enumerate(freqs) if f > 0]
    active = len(active_pairs)
    if active == 0:
        return lens, codes
    if active == 1:
        s0 = active_pairs[0][1]
        s1 = 1 if s0 == 0 else 0
        lens[s0] = 1
        lens[s1] = 1
        codes[0] = 0
        codes[s0 if s0 > s1 else s1] = 1
        return lens, codes

    active_pairs.sort()
    syms = [s for _, s in active_pairs]
    weight = [f for f, _ in active_pairs] + [0] * (active - 1)
    parent = [0] * (2 * active - 1)
    depth = [0] * (2 * active - 1)

    leaf_i = 0
    node_i = active
    for k in range(active - 1):
        internal = active + k
        if leaf_i < active and (node_i >= internal or weight[leaf_i] <= weight[node_i]):
            a = leaf_i
            leaf_i += 1
        else:
            a = node_i
            node_i += 1
        if leaf_i < active and (node_i >= internal or weight[leaf_i] <= weight[node_i]):
            b = leaf_i
            leaf_i += 1
        else:
            b = node_i
            node_i += 1
        weight[internal] = weight[a] + weight[b]
        parent[a] = internal
        parent[b] = internal

    root = 2 * active - 2
    for node in range(root - 1, -1, -1):
        depth[node] = depth[parent[node]] + 1

    bl_count = [0] * 16
    overflow = 0
    for i in range(active):
        d = depth[i]
        if d > max_bits:
            d = max_bits
            overflow += 1
        bl_count[d] += 1

    if overflow > 0:
        kraft = 0
        for b in range(1, max_bits + 1):
            kraft += bl_count[b] << (max_bits - b)
        target = 1 << max_bits
        while kraft > target:
            b = max_bits - 1
            while bl_count[b] == 0:
                b -= 1
            bl_count[b] -= 1
            bl_count[b + 1] += 2
            bl_count[max_bits] -= 1
            kraft -= 1

    idx = active
    for b in range(1, max_bits + 1):
        for _ in range(bl_count[b]):
            idx -= 1
            lens[syms[idx]] = b

    next_code = [0] * 16
    code = 0
    for b in range(1, max_bits + 1):
        code = (code + bl_count[b - 1]) << 1
        next_code[b] = code
    for s in range(num_syms):
        l = lens[s]
        if l > 0:
            c = next_code[l]
            next_code[l] = c + 1
            codes[s] = _bitrev_n(c, l)
    return lens, codes


def _emit_block(
    src: bytes,
    block_start: int,
    block_len: int,
    tokens: list[int],
    tok_cnt: int,
    freq_ll: list[int],
    freq_d: list[int],
    is_final: bool,
    out: bytearray,
    pos: int,
    bitbuf: int,
    bitcnt: int,
) -> tuple[int, int, int]:
    freq_ll[256] = 1
    ll_lens, ll_codes = _build_huffman_codes(freq_ll[:286], 15)
    if any(freq_d[:30]):
        d_lens, d_codes = _build_huffman_codes(freq_d[:30], 15)
    else:
        d_lens = [1, 1] + [0] * 28
        d_codes = [0, 1] + [0] * 28

    hlit = 286
    while hlit > 257 and ll_lens[hlit - 1] == 0:
        hlit -= 1
    hdist = 30
    while hdist > 1 and d_lens[hdist - 1] == 0:
        hdist -= 1

    combined = ll_lens[:hlit] + d_lens[:hdist]
    total_lens = hlit + hdist
    rle_sym: list[int] = []
    rle_extra: list[int] = []
    rle_ebits: list[int] = []
    pre_freq = [0] * 19

    i = 0
    while i < total_lens:
        ln = combined[i]
        j = i + 1
        while j < total_lens and combined[j] == ln:
            j += 1
        run = j - i
        i = j
        if ln == 0:
            while run >= 11:
                n = 138 if run > 138 else run
                rle_sym.append(18)
                rle_extra.append(n - 11)
                rle_ebits.append(7)
                pre_freq[18] += 1
                run -= n
            if run >= 3:
                rle_sym.append(17)
                rle_extra.append(run - 3)
                rle_ebits.append(3)
                pre_freq[17] += 1
                run = 0
            while run > 0:
                rle_sym.append(0)
                rle_extra.append(0)
                rle_ebits.append(0)
                pre_freq[0] += 1
                run -= 1
        else:
            rle_sym.append(ln)
            rle_extra.append(0)
            rle_ebits.append(0)
            pre_freq[ln] += 1
            run -= 1
            while run >= 3:
                n = 6 if run > 6 else run
                rle_sym.append(16)
                rle_extra.append(n - 3)
                rle_ebits.append(2)
                pre_freq[16] += 1
                run -= n
            while run > 0:
                rle_sym.append(ln)
                rle_extra.append(0)
                rle_ebits.append(0)
                pre_freq[ln] += 1
                run -= 1

    pre_lens, pre_codes = _build_huffman_codes(pre_freq, 7)
    hclen = 19
    while hclen > 4 and pre_lens[PRECODE_ORDER[hclen - 1]] == 0:
        hclen -= 1

    dyn_bits = 17 + hclen * 3
    for k, sym in enumerate(rle_sym):
        dyn_bits += pre_lens[sym] + rle_ebits[k]
    for s in range(286):
        f = freq_ll[s]
        if f > 0:
            dyn_bits += f * (ll_lens[s] + (LEN_EXTRA[s - 257] if s >= 257 else 0))
    for s in range(30):
        f = freq_d[s]
        if f > 0:
            dyn_bits += f * (d_lens[s] + DIST_EXTRA[s])

    pad_to_byte = (8 - ((bitcnt + 3) & 7)) & 7
    stored_bits = 35 + pad_to_byte + block_len * 8
    bfinal = 1 if is_final else 0

    if block_len <= 65535 and stored_bits <= dyn_bits:
        bitbuf |= bfinal << bitcnt
        bitcnt += 3
        while bitcnt >= 8:
            out[pos] = bitbuf & 0xFF
            pos += 1
            bitbuf >>= 8
            bitcnt -= 8
        if bitcnt > 0:
            out[pos] = bitbuf & 0xFF
            pos += 1
            bitbuf = 0
            bitcnt = 0
        out[pos : pos + 2] = block_len.to_bytes(2, "little")
        out[pos + 2 : pos + 4] = ((~block_len) & 0xFFFF).to_bytes(2, "little")
        pos += 4
        out[pos : pos + block_len] = src[block_start : block_start + block_len]
        pos += block_len
        return pos, bitbuf, bitcnt

    bitbuf |= (bfinal | 4) << bitcnt
    bitcnt += 3
    bitbuf |= ((hlit - 257) | ((hdist - 1) << 5) | ((hclen - 4) << 10)) << bitcnt
    bitcnt += 14
    for idx in range(hclen):
        bitbuf |= pre_lens[PRECODE_ORDER[idx]] << bitcnt
        bitcnt += 3
    for k, sym in enumerate(rle_sym):
        nl = pre_lens[sym]
        bitbuf |= (pre_codes[sym] | (rle_extra[k] << nl)) << bitcnt
        bitcnt += nl + rle_ebits[k]
        if bitcnt >= 64:
            out[pos : pos + 8] = (bitbuf & 0xFFFFFFFFFFFFFFFF).to_bytes(8, "little")
            pos += 8
            bitbuf >>= 64
            bitcnt -= 64

    len_slot = LEN_SLOT
    len_base = LEN_BASE
    len_extra = LEN_EXTRA
    dist_slot = DIST_SLOT
    dist_base = DIST_BASE
    dist_extra = DIST_EXTRA

    for t_idx in range(tok_cnt):
        tok = tokens[t_idx]
        if tok < 0x80000000:
            bitbuf |= ll_codes[tok] << bitcnt
            bitcnt += ll_lens[tok]
        else:
            mlen = (tok >> 16) & 0x1FF
            dist = tok & 0xFFFF
            lslot = len_slot[mlen]
            lsym = 257 + lslot
            leb = len_extra[lslot]
            lex = mlen - len_base[lslot]
            dm1 = dist - 1
            dslot = dist_slot[dm1] if dm1 < 256 else dist_slot[256 + (dm1 >> 7)]
            deb = dist_extra[dslot]
            dex = dist - dist_base[dslot]

            n1 = ll_lens[lsym]
            n2 = n1 + leb
            n3 = n2 + d_lens[dslot]
            packed = ll_codes[lsym] | (lex << n1) | (d_codes[dslot] << n2) | (dex << n3)
            bitbuf |= packed << bitcnt
            bitcnt += n3 + deb

        if bitcnt >= 64:
            out[pos : pos + 8] = (bitbuf & 0xFFFFFFFFFFFFFFFF).to_bytes(8, "little")
            pos += 8
            bitbuf >>= 64
            bitcnt -= 64

    bitbuf |= ll_codes[256] << bitcnt
    bitcnt += ll_lens[256]
    while bitcnt >= 8:
        out[pos] = bitbuf & 0xFF
        pos += 1
        bitbuf >>= 8
        bitcnt -= 8
    return pos, bitbuf, bitcnt


def compress_fast(src: bytes, dst: bytearray, scratch: Scratch) -> int:
    src_len = len(src)
    if len(dst) < max_compressed_size(src_len):
        return 0
    if src_len == 0:
        dst[0] = 0x03
        dst[1] = 0x00
        return 2

    head = scratch.head
    for i in range(HASH_SIZE):
        head[i] = -1
    tokens = scratch.tokens
    freq_ll = [0] * 288
    freq_d = [0] * 32
    len_slot = LEN_SLOT
    dist_slot = DIST_SLOT

    out_pos = 0
    bitbuf = 0
    bitcnt = 0
    block_start = 0
    tok_cnt = 0
    pos = 0
    limit4 = src_len - 4

    while pos < src_len:
        if pos - block_start >= BLOCK_SIZE or tok_cnt >= BLOCK_SIZE:
            out_pos, bitbuf, bitcnt = _emit_block(
                src, block_start, pos - block_start, tokens, tok_cnt, freq_ll, freq_d, False, dst, out_pos, bitbuf, bitcnt
            )
            freq_ll = [0] * 288
            freq_d = [0] * 32
            block_start = pos
            tok_cnt = 0

        if pos <= limit4:
            b0 = src[pos]
            b1 = src[pos + 1]
            b2 = src[pos + 2]
            b3 = src[pos + 3]
            v = b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)
            h = ((v * 0x1E35A7BD) & 0xFFFFFFFF) >> 17
            ref_low = head[h]
            head[h] = pos & 0x7FFF
            if ref_low >= 0:
                cand = (pos & ~0x7FFF) | ref_low
                if cand >= pos:
                    cand = (cand - 0x8000) if (cand >= 0x8000 and pos >= 0x8000) else pos
                dist = pos - cand
                if 1 <= dist <= WINDOW_SIZE and src[cand] == b0 and src[cand + 1] == b1 and src[cand + 2] == b2 and src[cand + 3] == b3:
                    max_l = src_len - pos
                    if max_l > 258:
                        max_l = 258
                    if src[pos + 4 : pos + max_l] == src[cand + 4 : cand + max_l]:
                        mlen = max_l
                    else:
                        mlen = 4
                        while mlen < max_l and src[pos + mlen] == src[cand + mlen]:
                            mlen += 1
                    tokens[tok_cnt] = 0x80000000 | (mlen << 16) | dist
                    tok_cnt += 1
                    freq_ll[257 + len_slot[mlen]] += 1
                    dm1 = dist - 1
                    freq_d[dist_slot[dm1] if dm1 < 256 else dist_slot[256 + (dm1 >> 7)]] += 1
                    mid = pos + (mlen >> 1)
                    if mid <= limit4:
                        mv = src[mid] | (src[mid + 1] << 8) | (src[mid + 2] << 16) | (src[mid + 3] << 24)
                        head[((mv * 0x1E35A7BD) & 0xFFFFFFFF) >> 17] = mid & 0x7FFF
                    pos += mlen
                    continue

        lit = src[pos]
        pos += 1
        tokens[tok_cnt] = lit
        tok_cnt += 1
        freq_ll[lit] += 1

    out_pos, bitbuf, bitcnt = _emit_block(
        src, block_start, pos - block_start, tokens, tok_cnt, freq_ll, freq_d, True, dst, out_pos, bitbuf, bitcnt
    )
    if bitcnt > 0:
        dst[out_pos] = bitbuf & 0xFF
        out_pos += 1
    return out_pos


def _find_chain_match(
    src: bytes, src_len: int, pos: int, head_entry: int, prev: list[int], prev_len: int, max_chain: int, nice_len: int
) -> tuple[int, int]:
    best_len = 3 if prev_len < 3 else prev_len
    best_dist = 0
    max_l = src_len - pos
    if max_l > 258:
        max_l = 258
    if max_l < 4 or best_len >= max_l or head_entry < 0:
        return 0, 0

    limit = pos - WINDOW_SIZE if pos > WINDOW_SIZE else 0
    cand = (pos & ~0x7FFF) | head_entry
    if cand >= pos:
        if cand < 0x8000:
            return 0, 0
        cand -= 0x8000

    b0 = src[pos]
    b1 = src[pos + 1]
    be0 = src[pos + best_len - 1]
    be1 = src[pos + best_len]
    step = 0

    while step < max_chain and cand >= limit:
        if src[cand + best_len - 1] == be0 and src[cand + best_len] == be1 and src[cand] == b0 and src[cand + 1] == b1:
            if src[pos + 2] == src[cand + 2] and src[pos + 3] == src[cand + 3]:
                if src[pos + 4 : pos + max_l] == src[cand + 4 : cand + max_l]:
                    mlen = max_l
                else:
                    mlen = 4
                    while mlen < max_l and src[pos + mlen] == src[cand + mlen]:
                        mlen += 1
                if mlen > best_len:
                    best_len = mlen
                    best_dist = pos - cand
                    if best_len >= nice_len or best_len == max_l:
                        break
                    be0 = src[pos + best_len - 1]
                    be1 = src[pos + best_len]
        next_low = prev[cand & 0x7FFF]
        if next_low == 0xFFFF:
            break
        prev_cand = (cand & ~0x7FFF) | next_low
        if prev_cand >= cand:
            if prev_cand < 0x8000:
                break
            prev_cand -= 0x8000
        if prev_cand == cand:
            break
        cand = prev_cand
        step += 1

    return (best_len, best_dist) if best_dist > 0 else (0, 0)


def compress_default(src: bytes, dst: bytearray, scratch: Scratch) -> int:
    src_len = len(src)
    if len(dst) < max_compressed_size(src_len):
        return 0
    if src_len == 0:
        dst[0] = 0x03
        dst[1] = 0x00
        return 2

    head = scratch.head
    prev = scratch.prev
    for i in range(HASH_SIZE):
        head[i] = -1
    for i in range(WINDOW_SIZE):
        prev[i] = 0xFFFF
    tokens = scratch.tokens
    freq_ll = [0] * 288
    freq_d = [0] * 32
    len_slot = LEN_SLOT
    dist_slot = DIST_SLOT

    out_pos = 0
    bitbuf = 0
    bitcnt = 0
    block_start = 0
    tok_cnt = 0
    pos = 0
    limit4 = src_len - 4

    while pos < src_len:
        if pos - block_start >= BLOCK_SIZE or tok_cnt >= BLOCK_SIZE:
            out_pos, bitbuf, bitcnt = _emit_block(
                src, block_start, pos - block_start, tokens, tok_cnt, freq_ll, freq_d, False, dst, out_pos, bitbuf, bitcnt
            )
            freq_ll = [0] * 288
            freq_d = [0] * 32
            block_start = pos
            tok_cnt = 0

        mlen = 0
        mdist = 0
        if pos <= limit4:
            v = src[pos] | (src[pos + 1] << 8) | (src[pos + 2] << 16) | (src[pos + 3] << 24)
            h = ((v * 0x1E35A7BD) & 0xFFFFFFFF) >> 17
            prev_head = head[h]
            prev[pos & 0x7FFF] = 0xFFFF if prev_head < 0 else prev_head
            head[h] = pos & 0x7FFF
            mlen, mdist = _find_chain_match(src, src_len, pos, prev_head, prev, 3, 24, 64)

        if mlen >= 4:
            if mlen < 32 and pos + 1 <= limit4:
                p1 = pos + 1
                v2 = src[p1] | (src[p1 + 1] << 8) | (src[p1 + 2] << 16) | (src[p1 + 3] << 24)
                h2 = ((v2 * 0x1E35A7BD) & 0xFFFFFFFF) >> 17
                ph2 = head[h2]
                next_len, next_dist = _find_chain_match(src, src_len, p1, ph2, prev, mlen, 12, 64)
                if next_len > mlen + 1:
                    lit = src[pos]
                    pos += 1
                    tokens[tok_cnt] = lit
                    tok_cnt += 1
                    freq_ll[lit] += 1
                    prev[pos & 0x7FFF] = 0xFFFF if ph2 < 0 else ph2
                    head[h2] = pos & 0x7FFF
                    mlen = next_len
                    mdist = next_dist

            tokens[tok_cnt] = 0x80000000 | (mlen << 16) | mdist
            tok_cnt += 1
            freq_ll[257 + len_slot[mlen]] += 1
            dm1 = mdist - 1
            freq_d[dist_slot[dm1] if dm1 < 256 else dist_slot[256 + (dm1 >> 7)]] += 1

            end_ins = pos + mlen
            pos += 1
            while pos < end_ins:
                if pos <= limit4:
                    vk = src[pos] | (src[pos + 1] << 8) | (src[pos + 2] << 16) | (src[pos + 3] << 24)
                    hk = ((vk * 0x1E35A7BD) & 0xFFFFFFFF) >> 17
                    ph = head[hk]
                    prev[pos & 0x7FFF] = 0xFFFF if ph < 0 else ph
                    head[hk] = pos & 0x7FFF
                pos += 1
            continue

        lit = src[pos]
        pos += 1
        tokens[tok_cnt] = lit
        tok_cnt += 1
        freq_ll[lit] += 1

    out_pos, bitbuf, bitcnt = _emit_block(
        src, block_start, pos - block_start, tokens, tok_cnt, freq_ll, freq_d, True, dst, out_pos, bitbuf, bitcnt
    )
    if bitcnt > 0:
        dst[out_pos] = bitbuf & 0xFF
        out_pos += 1
    return out_pos


def decompress(src: bytes, dst: bytearray, out_limit: int) -> int:
    if out_limit > len(dst):
        return -1
    src_len = len(src)
    in_pos = 0
    out_pos = 0
    bitbuf = 0
    bitcnt = 0
    int_from_bytes = int.from_bytes
    single_bytes = SINGLE_BYTES

    is_final = 0
    while not is_final:
        if bitcnt < 3:
            while bitcnt < 32 and in_pos < src_len:
                bitbuf |= src[in_pos] << bitcnt
                in_pos += 1
                bitcnt += 8
            if bitcnt < 3:
                return -1
        is_final = bitbuf & 1
        btype = (bitbuf >> 1) & 3
        bitbuf >>= 3
        bitcnt -= 3

        if btype == 0:
            skip = bitcnt & 7
            bitcnt -= skip
            in_pos -= bitcnt >> 3
            bitbuf = 0
            bitcnt = 0
            if in_pos + 4 > src_len:
                return -1
            blen = int_from_bytes(src[in_pos : in_pos + 2], "little")
            nlen = int_from_bytes(src[in_pos + 2 : in_pos + 4], "little")
            in_pos += 4
            if ((~blen) & 0xFFFF) != nlen:
                return -1
            if in_pos + blen > src_len or out_pos + blen > out_limit:
                return -1
            dst[out_pos : out_pos + blen] = src[in_pos : in_pos + blen]
            in_pos += blen
            out_pos += blen
            continue

        if btype == 1:
            ll_tab = FIXED_LITLEN
            d_tab = FIXED_DIST
            ll_bits = 9
            d_bits = 5
        elif btype == 2:
            while bitcnt < 14 and in_pos < src_len:
                bitbuf |= src[in_pos] << bitcnt
                in_pos += 1
                bitcnt += 8
            if bitcnt < 14:
                return -1
            hlit = (bitbuf & 31) + 257
            hdist = ((bitbuf >> 5) & 31) + 1
            hclen = ((bitbuf >> 10) & 15) + 4
            bitbuf >>= 14
            bitcnt -= 14
            if hlit > 286 or hdist > 30:
                return -1

            pre_lens = [0] * 19
            for i in range(hclen):
                while bitcnt < 3 and in_pos < src_len:
                    bitbuf |= src[in_pos] << bitcnt
                    in_pos += 1
                    bitcnt += 8
                if bitcnt < 3:
                    return -1
                pre_lens[PRECODE_ORDER[i]] = bitbuf & 7
                bitbuf >>= 3
                bitcnt -= 3
            pre_tab = build_decode_table(pre_lens, 7, True)
            if pre_tab is None:
                return -1

            total = hlit + hdist
            lens = [0] * total
            idx = 0
            while idx < total:
                while bitcnt < 15 and in_pos < src_len:
                    bitbuf |= src[in_pos] << bitcnt
                    in_pos += 1
                    bitcnt += 8
                pe = pre_tab[bitbuf & 127]
                pb = pe & 15
                if pb == 0 or bitcnt < pb:
                    return -1
                sym = (pe >> 8) & 0xFF
                bitbuf >>= pb
                bitcnt -= pb
                if sym < 16:
                    lens[idx] = sym
                    idx += 1
                elif sym == 16:
                    if idx == 0 or bitcnt < 2:
                        return -1
                    rep = 3 + (bitbuf & 3)
                    bitbuf >>= 2
                    bitcnt -= 2
                    if idx + rep > total:
                        return -1
                    prev_l = lens[idx - 1]
                    for k in range(rep):
                        lens[idx + k] = prev_l
                    idx += rep
                elif sym == 17:
                    if bitcnt < 3:
                        return -1
                    rep = 3 + (bitbuf & 7)
                    bitbuf >>= 3
                    bitcnt -= 3
                    if idx + rep > total:
                        return -1
                    idx += rep
                else:
                    if bitcnt < 7:
                        return -1
                    rep = 11 + (bitbuf & 127)
                    bitbuf >>= 7
                    bitcnt -= 7
                    if idx + rep > total:
                        return -1
                    idx += rep

            ll_bits = 10
            d_bits = 8
            ll_tab = build_decode_table(lens[:hlit], ll_bits, True)
            d_tab = build_decode_table(lens[hlit:], d_bits, False)
            if ll_tab is None or d_tab is None:
                return -1
        else:
            return -1

        assert ll_tab is not None and d_tab is not None
        ll_mask = (1 << ll_bits) - 1
        d_mask = (1 << d_bits) - 1
        limit8 = src_len - 8

        while True:
            if bitcnt < 48:
                if in_pos <= limit8:
                    bitbuf |= int_from_bytes(src[in_pos : in_pos + 8], "little") << bitcnt
                    in_pos += 8
                    bitcnt += 64
                else:
                    while in_pos < src_len:
                        bitbuf |= src[in_pos] << bitcnt
                        in_pos += 1
                        bitcnt += 8

            entry = ll_tab[bitbuf & ll_mask]
            if entry < 0x20000000:
                nb = entry & 15
                if nb == 0 or bitcnt < nb or out_pos >= out_limit:
                    return -1
                dst[out_pos] = (entry >> 8) & 0xFF
                out_pos += 1
                bitbuf >>= nb
                bitcnt -= nb
                entry = ll_tab[bitbuf & ll_mask]
                if 0 < entry < 0x20000000:
                    nb = entry & 15
                    if bitcnt >= nb and out_pos < out_limit:
                        dst[out_pos] = (entry >> 8) & 0xFF
                        out_pos += 1
                        bitbuf >>= nb
                        bitcnt -= nb
                continue

            if entry & 0x80000000:
                sub_base = (entry >> 8) & 0x1FFFFF
                sub_bits = (entry >> 4) & 15
                entry = ll_tab[sub_base + ((bitbuf >> ll_bits) & ((1 << sub_bits) - 1))]
                if entry < 0x20000000:
                    nb = entry & 15
                    if nb == 0 or bitcnt < nb or out_pos >= out_limit:
                        return -1
                    dst[out_pos] = (entry >> 8) & 0xFF
                    out_pos += 1
                    bitbuf >>= nb
                    bitcnt -= nb
                    continue

            nb = entry & 15
            if nb == 0 or bitcnt < nb:
                return -1
            bitbuf >>= nb
            bitcnt -= nb
            if entry & 0x40000000:
                break

            leb = (entry >> 4) & 15
            if bitcnt < leb:
                return -1
            mlen = ((entry >> 8) & 0x1FFFFF) + (bitbuf & ((1 << leb) - 1))
            bitbuf >>= leb
            bitcnt -= leb

            if bitcnt < 32 and in_pos < src_len:
                if in_pos <= limit8:
                    bitbuf |= int_from_bytes(src[in_pos : in_pos + 8], "little") << bitcnt
                    in_pos += 8
                    bitcnt += 64
                else:
                    while in_pos < src_len:
                        bitbuf |= src[in_pos] << bitcnt
                        in_pos += 1
                        bitcnt += 8

            de = d_tab[bitbuf & d_mask]
            if de & 0x80000000:
                sub_base = (de >> 8) & 0x1FFFFF
                sub_bits = (de >> 4) & 15
                de = d_tab[sub_base + ((bitbuf >> d_bits) & ((1 << sub_bits) - 1))]
            dnb = de & 15
            deb = (de >> 4) & 15
            if dnb == 0 or bitcnt < dnb + deb:
                return -1
            bitbuf >>= dnb
            dist = ((de >> 8) & 0x1FFFFF) + (bitbuf & ((1 << deb) - 1))
            bitbuf >>= deb
            bitcnt -= dnb + deb

            if dist == 0 or dist > out_pos or out_pos + mlen > out_limit:
                return -1
            if dist >= mlen:
                src_base = out_pos - dist
                dst[out_pos : out_pos + mlen] = dst[src_base : src_base + mlen]
            elif dist == 1:
                dst[out_pos : out_pos + mlen] = single_bytes[dst[out_pos - 1]] * mlen
            else:
                pat = dst[out_pos - dist : out_pos]
                dst[out_pos : out_pos + mlen] = (pat * ((mlen // dist) + 1))[:mlen]
            out_pos += mlen

    return out_pos
