const std = @import("std");

pub const WINDOW_SIZE: usize = 32768;
pub const HASH_BITS: u5 = 15;
pub const HASH_SIZE: usize = 1 << HASH_BITS;
pub const BLOCK_SIZE: usize = 65535;

const LEN_BASE = [29]u16{
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
    35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
};
const LEN_EXTRA = [29]u8{
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
    3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
};
const DIST_BASE = [30]u16{
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
    257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
};
const DIST_EXTRA = [30]u8{
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
    7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
};
const PRECODE_ORDER = [19]u8{
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
};

const StaticTables = struct {
    len_slot: [259]u8,
    dist_slot: [512]u8,
    crc_tab: [256]u32,
    fixed_litlen: [512]u32,
    fixed_dist: [32]u32,
};

inline fn bitrevN(code: u16, n: usize) u16 {
    return @bitReverse(code) >> @intCast(16 - n);
}

const TABLES: StaticTables = blk: {
    @setEvalBranchQuota(200_000);
    var t: StaticTables = .{
        .len_slot = [_]u8{0} ** 259,
        .dist_slot = [_]u8{0} ** 512,
        .crc_tab = [_]u32{0} ** 256,
        .fixed_litlen = [_]u32{0} ** 512,
        .fixed_dist = [_]u32{0} ** 32,
    };
    for (0..256) |i| {
        var c: u32 = @intCast(i);
        for (0..8) |_| {
            c = if ((c & 1) != 0) 0xedb88320 ^ (c >> 1) else (c >> 1);
        }
        t.crc_tab[i] = c;
    }
    for (0..28) |slot| {
        const span: usize = @as(usize, 1) << @intCast(LEN_EXTRA[slot]);
        for (0..span) |j| t.len_slot[LEN_BASE[slot] + j] = @intCast(slot);
    }
    t.len_slot[258] = 28;
    for (0..30) |slot| {
        const base: usize = DIST_BASE[slot] - 1;
        const span: usize = @as(usize, 1) << @intCast(DIST_EXTRA[slot]);
        if (slot < 16) {
            for (0..span) |j| t.dist_slot[base + j] = @intCast(slot);
        } else {
            var k: usize = base >> 7;
            const end: usize = (base + span - 1) >> 7;
            while (k <= end) : (k += 1) t.dist_slot[256 + k] = @intCast(slot);
        }
    }
    var lens = [_]u8{0} ** 288;
    for (0..144) |i| lens[i] = 8;
    for (144..256) |i| lens[i] = 9;
    for (256..280) |i| lens[i] = 7;
    for (280..288) |i| lens[i] = 8;

    const count = [16]u16{ 0, 0, 0, 0, 0, 0, 0, 24, 152, 112, 0, 0, 0, 0, 0, 0 };
    var next_code = [_]u16{0} ** 16;
    var code: u16 = 0;
    for (1..10) |b| {
        code = (code + count[b - 1]) << 1;
        next_code[b] = code;
    }
    for (0..288) |s| {
        const l: usize = lens[s];
        const c = next_code[l];
        next_code[l] = c + 1;
        const rev: usize = bitrevN(c, l);
        if (s <= 285) {
            const entry: u32 = if (s < 256)
                (@as(u32, @intCast(s)) << 8) | @as(u32, @intCast(l))
            else if (s == 256)
                (@as(u32, 2) << 29) | @as(u32, @intCast(l))
            else blk2: {
                const idx = s - 257;
                break :blk2 (@as(u32, 1) << 29) | (@as(u32, LEN_BASE[idx]) << 8) | (@as(u32, LEN_EXTRA[idx]) << 4) | @as(u32, @intCast(l));
            };
            const step: usize = @as(usize, 1) << @intCast(l);
            var idx: usize = rev;
            while (idx < 512) : (idx += step) t.fixed_litlen[idx] = entry;
        }
    }
    for (0..30) |s| {
        const rev: usize = bitrevN(@intCast(s), 5);
        t.fixed_dist[rev] = (@as(u32, 1) << 29) | (@as(u32, DIST_BASE[s]) << 8) | (@as(u32, DIST_EXTRA[s]) << 4) | 5;
    }
    break :blk t;
};

pub const Scratch = struct {
    head: [HASH_SIZE]i16 = undefined,
    prev: [WINDOW_SIZE]u16 = undefined,
    tokens: [BLOCK_SIZE]u32 = undefined,
};

pub fn maxCompressedSize(src_len: usize) usize {
    return src_len + (src_len / BLOCK_SIZE + 2) * 16 + 128;
}

pub fn crc32(data: []const u8) u32 {
    var c: u32 = 0xffff_ffff;
    for (data) |b| c = TABLES.crc_tab[(c ^ b) & 0xff] ^ (c >> 8);
    return ~c;
}

inline fn loadU16Le(s: []const u8, pos: usize) u16 {
    return std.mem.readInt(u16, s[pos..][0..2], .little);
}

inline fn loadU32Le(s: []const u8, pos: usize) u32 {
    return std.mem.readInt(u32, s[pos..][0..4], .little);
}

inline fn loadU64Le(s: []const u8, pos: usize) u64 {
    return std.mem.readInt(u64, s[pos..][0..8], .little);
}

inline fn storeU16Le(d: []u8, pos: usize, v: u16) void {
    std.mem.writeInt(u16, d[pos..][0..2], v, .little);
}

inline fn storeU64Le(d: []u8, pos: usize, v: u64) void {
    std.mem.writeInt(u64, d[pos..][0..8], v, .little);
}

inline fn hash4(v: u32) usize {
    return @intCast((v *% 0x1e35a7bd) >> (32 - @as(u6, HASH_BITS)));
}

fn buildHuffmanCodes(freqs: []const u32, max_bits: usize, lens: []u8, codes: []u16) void {
    @memset(lens, 0);
    @memset(codes, 0);
    var syms: [288]u16 = undefined;
    var active: usize = 0;
    for (freqs, 0..) |f, s| {
        if (f > 0) {
            syms[active] = @intCast(s);
            active += 1;
        }
    }
    if (active == 0) return;
    if (active == 1) {
        const s0: usize = syms[0];
        const s1: usize = if (s0 == 0) 1 else 0;
        lens[s0] = 1;
        lens[s1] = 1;
        codes[0] = 0;
        codes[@max(s0, s1)] = 1;
        return;
    }

    var gap: usize = active >> 1;
    while (gap > 0) : (gap >>= 1) {
        var i: usize = gap;
        while (i < active) : (i += 1) {
            const cur = syms[i];
            const cf = freqs[cur];
            var j = i;
            while (j >= gap) {
                const p = syms[j - gap];
                const pf = freqs[p];
                if (pf < cf or (pf == cf and p < cur)) break;
                syms[j] = p;
                j -= gap;
            }
            syms[j] = cur;
        }
    }

    var weight: [576]u64 = undefined;
    var parent: [576]u16 = undefined;
    var depth: [576]u8 = undefined;
    for (0..active) |i| weight[i] = freqs[syms[i]];

    var leaf_i: usize = 0;
    var node_i: usize = active;
    for (0..(active - 1)) |k| {
        const internal = active + k;
        const a = if (leaf_i < active and (node_i >= internal or weight[leaf_i] <= weight[node_i])) blk_a: {
            const r = leaf_i;
            leaf_i += 1;
            break :blk_a r;
        } else blk_a: {
            const r = node_i;
            node_i += 1;
            break :blk_a r;
        };
        const b = if (leaf_i < active and (node_i >= internal or weight[leaf_i] <= weight[node_i])) blk_b: {
            const r = leaf_i;
            leaf_i += 1;
            break :blk_b r;
        } else blk_b: {
            const r = node_i;
            node_i += 1;
            break :blk_b r;
        };
        weight[internal] = weight[a] + weight[b];
        parent[a] = @intCast(internal);
        parent[b] = @intCast(internal);
    }

    const root = 2 * active - 2;
    depth[root] = 0;
    var node: usize = root;
    while (node > 0) {
        node -= 1;
        depth[node] = depth[parent[node]] + 1;
    }

    var bl_count = [_]i32{0} ** 16;
    var overflow: usize = 0;
    for (0..active) |i| {
        var d: usize = depth[i];
        if (d > max_bits) {
            d = max_bits;
            overflow += 1;
        }
        bl_count[d] += 1;
    }

    if (overflow > 0) {
        var kraft: i32 = 0;
        for (1..(max_bits + 1)) |b| kraft += bl_count[b] << @intCast(max_bits - b);
        const target: i32 = @as(i32, 1) << @intCast(max_bits);
        while (kraft > target) {
            var b = max_bits - 1;
            while (bl_count[b] == 0) b -= 1;
            bl_count[b] -= 1;
            bl_count[b + 1] += 2;
            bl_count[max_bits] -= 1;
            kraft -= 1;
        }
    }

    var idx = active;
    for (1..(max_bits + 1)) |b| {
        var cnt = bl_count[b];
        while (cnt > 0) : (cnt -= 1) {
            idx -= 1;
            lens[syms[idx]] = @intCast(b);
        }
    }

    var next_code = [_]u16{0} ** 16;
    var code: u16 = 0;
    bl_count[0] = 0;
    for (1..(max_bits + 1)) |b| {
        code = (code + @as(u16, @intCast(bl_count[b - 1]))) << 1;
        next_code[b] = code;
    }
    for (0..freqs.len) |s| {
        const l: usize = lens[s];
        if (l > 0) {
            const c = next_code[l];
            next_code[l] = c + 1;
            codes[s] = bitrevN(c, l);
        }
    }
}

const BitWriter = struct {
    out: []u8,
    pos: usize = 0,
    bitbuf: u64 = 0,
    bitcnt: u6 = 0,

    inline fn put(self: *BitWriter, val: u64, nbits: u6) void {
        self.bitbuf |= val << self.bitcnt;
        const next_cnt: usize = @as(usize, self.bitcnt) + @as(usize, nbits);
        storeU64Le(self.out, self.pos, self.bitbuf);
        const bytes = next_cnt >> 3;
        self.pos += bytes;
        self.bitbuf >>= @intCast(bytes << 3);
        self.bitcnt = @intCast(next_cnt & 7);
    }

    inline fn alignByte(self: *BitWriter) void {
        if (self.bitcnt > 0) {
            self.out[self.pos] = @truncate(self.bitbuf);
            self.pos += 1;
            self.bitbuf = 0;
            self.bitcnt = 0;
        }
    }
};

fn emitBlock(
    bw: *BitWriter,
    block_raw: []const u8,
    tokens: []const u32,
    freq_ll: *[288]u32,
    freq_d: *[32]u32,
    is_final: bool,
) void {
    freq_ll[256] = 1;
    var ll_lens = [_]u8{0} ** 288;
    var ll_codes = [_]u16{0} ** 288;
    var d_lens = [_]u8{0} ** 32;
    var d_codes = [_]u16{0} ** 32;
    buildHuffmanCodes(freq_ll[0..286], 15, ll_lens[0..286], ll_codes[0..286]);

    var has_dist = false;
    for (freq_d[0..30]) |f| {
        if (f > 0) {
            has_dist = true;
            break;
        }
    }
    if (!has_dist) {
        d_lens[0] = 1;
        d_lens[1] = 1;
        d_codes[0] = 0;
        d_codes[1] = 1;
    } else {
        buildHuffmanCodes(freq_d[0..30], 15, d_lens[0..30], d_codes[0..30]);
    }

    var hlit: usize = 286;
    while (hlit > 257 and ll_lens[hlit - 1] == 0) hlit -= 1;
    var hdist: usize = 30;
    while (hdist > 1 and d_lens[hdist - 1] == 0) hdist -= 1;

    var combined = [_]u8{0} ** 320;
    @memcpy(combined[0..hlit], ll_lens[0..hlit]);
    @memcpy(combined[hlit .. hlit + hdist], d_lens[0..hdist]);
    const total_lens = hlit + hdist;

    var rle_sym = [_]u8{0} ** 320;
    var rle_extra = [_]u8{0} ** 320;
    var rle_ebits = [_]u8{0} ** 320;
    var pre_freq = [_]u32{0} ** 19;
    var rle_cnt: usize = 0;
    var i: usize = 0;
    while (i < total_lens) {
        const len = combined[i];
        var j = i + 1;
        while (j < total_lens and combined[j] == len) j += 1;
        var run = j - i;
        i = j;
        if (len == 0) {
            while (run >= 11) {
                const n = @min(run, 138);
                rle_sym[rle_cnt] = 18;
                rle_extra[rle_cnt] = @intCast(n - 11);
                rle_ebits[rle_cnt] = 7;
                pre_freq[18] += 1;
                rle_cnt += 1;
                run -= n;
            }
            if (run >= 3) {
                rle_sym[rle_cnt] = 17;
                rle_extra[rle_cnt] = @intCast(run - 3);
                rle_ebits[rle_cnt] = 3;
                pre_freq[17] += 1;
                rle_cnt += 1;
                run = 0;
            }
            while (run > 0) : (run -= 1) {
                rle_sym[rle_cnt] = 0;
                pre_freq[0] += 1;
                rle_cnt += 1;
            }
        } else {
            rle_sym[rle_cnt] = len;
            pre_freq[len] += 1;
            rle_cnt += 1;
            run -= 1;
            while (run >= 3) {
                const n = @min(run, 6);
                rle_sym[rle_cnt] = 16;
                rle_extra[rle_cnt] = @intCast(n - 3);
                rle_ebits[rle_cnt] = 2;
                pre_freq[16] += 1;
                rle_cnt += 1;
                run -= n;
            }
            while (run > 0) : (run -= 1) {
                rle_sym[rle_cnt] = len;
                pre_freq[len] += 1;
                rle_cnt += 1;
            }
        }
    }

    var pre_lens = [_]u8{0} ** 19;
    var pre_codes = [_]u16{0} ** 19;
    buildHuffmanCodes(&pre_freq, 7, &pre_lens, &pre_codes);
    var hclen: usize = 19;
    while (hclen > 4 and pre_lens[PRECODE_ORDER[hclen - 1]] == 0) hclen -= 1;

    var dyn_bits: u64 = 17 + @as(u64, hclen) * 3;
    for (0..rle_cnt) |k| dyn_bits += pre_lens[rle_sym[k]] + rle_ebits[k];
    for (0..286) |s| {
        if (freq_ll[s] > 0) {
            const eb: u64 = if (s >= 257) LEN_EXTRA[s - 257] else 0;
            dyn_bits += @as(u64, freq_ll[s]) * (@as(u64, ll_lens[s]) + eb);
        }
    }
    for (0..30) |s| {
        if (freq_d[s] > 0) dyn_bits += @as(u64, freq_d[s]) * (@as(u64, d_lens[s]) + DIST_EXTRA[s]);
    }
    const pad_to_byte: u64 = (8 - ((@as(usize, bw.bitcnt) + 3) & 7)) & 7;
    const stored_bits: u64 = 35 + pad_to_byte + @as(u64, block_raw.len) * 8;
    const bfinal: u64 = if (is_final) 1 else 0;

    if (block_raw.len <= 65535 and stored_bits <= dyn_bits) {
        bw.put(bfinal, 3);
        bw.alignByte();
        const len16: u16 = @intCast(block_raw.len);
        storeU16Le(bw.out, bw.pos, len16);
        storeU16Le(bw.out, bw.pos + 2, ~len16);
        bw.pos += 4;
        @memcpy(bw.out[bw.pos .. bw.pos + block_raw.len], block_raw);
        bw.pos += block_raw.len;
        return;
    }

    bw.put(bfinal | (2 << 1), 3);
    bw.put(@intCast((hlit - 257) | ((hdist - 1) << 5) | ((hclen - 4) << 10)), 14);
    for (0..hclen) |idx| bw.put(pre_lens[PRECODE_ORDER[idx]], 3);
    for (0..rle_cnt) |k| {
        const sym = rle_sym[k];
        const nl: u6 = @intCast(pre_lens[sym]);
        const eb: u6 = @intCast(rle_ebits[k]);
        bw.put(@as(u64, pre_codes[sym]) | (@as(u64, rle_extra[k]) << nl), nl + eb);
    }

    for (tokens) |tok| {
        if ((tok & 0x8000_0000) == 0) {
            bw.put(ll_codes[tok], @intCast(ll_lens[tok]));
        } else {
            const mlen: usize = (tok >> 16) & 0x1ff;
            const dist: usize = tok & 0xffff;
            const lslot: usize = TABLES.len_slot[mlen];
            const lsym = 257 + lslot;
            const leb: u6 = @intCast(LEN_EXTRA[lslot]);
            const lex: u64 = mlen - LEN_BASE[lslot];
            const dm1 = dist - 1;
            const dslot: usize = if (dm1 < 256) TABLES.dist_slot[dm1] else TABLES.dist_slot[256 + (dm1 >> 7)];
            const deb: u6 = @intCast(DIST_EXTRA[dslot]);
            const dex: u64 = dist - DIST_BASE[dslot];

            const n1: u6 = @intCast(ll_lens[lsym]);
            const n2: u6 = n1 + leb;
            const n3: u6 = n2 + @as(u6, @intCast(d_lens[dslot]));
            const packed_val: u64 = @as(u64, ll_codes[lsym]) |
                (lex << n1) |
                (@as(u64, d_codes[dslot]) << n2) |
                (dex << n3);
            bw.put(packed_val, n3 + deb);
        }
    }
    bw.put(ll_codes[256], @intCast(ll_lens[256]));
}

inline fn extendMatch(src: []const u8, a: usize, b: usize, start_len: usize, max_len: usize) usize {
    var len = start_len;
    while (len + 8 <= max_len) {
        const diff = loadU64Le(src, a + len) ^ loadU64Le(src, b + len);
        if (diff != 0) return len + (@as(usize, @ctz(diff)) >> 3);
        len += 8;
    }
    while (len < max_len and src[a + len] == src[b + len]) len += 1;
    return len;
}

pub fn compressFast(src: []const u8, dst: []u8, scratch: *Scratch) usize {
    const src_len = src.len;
    if (dst.len < maxCompressedSize(src_len)) return 0;
    var bw: BitWriter = .{ .out = dst };
    if (src_len == 0) {
        bw.put(3, 3);
        bw.put(0, 7);
        bw.alignByte();
        return bw.pos;
    }

    @memset(&scratch.head, -1);
    var freq_ll = [_]u32{0} ** 288;
    var freq_d = [_]u32{0} ** 32;
    var block_start: usize = 0;
    var tok_cnt: usize = 0;
    var pos: usize = 0;

    while (pos < src_len) {
        if (pos - block_start >= BLOCK_SIZE or tok_cnt >= BLOCK_SIZE) {
            emitBlock(&bw, src[block_start..pos], scratch.tokens[0..tok_cnt], &freq_ll, &freq_d, false);
            @memset(&freq_ll, 0);
            @memset(&freq_d, 0);
            block_start = pos;
            tok_cnt = 0;
        }
        if (pos + 4 <= src_len) {
            const v = loadU32Le(src, pos);
            const h = hash4(v);
            const ref_low = scratch.head[h];
            scratch.head[h] = @intCast(pos & 0x7fff);
            if (ref_low >= 0) {
                var cand = (pos & ~@as(usize, 0x7fff)) | @as(usize, @intCast(ref_low));
                if (cand >= pos) cand = if (cand >= 0x8000 and pos >= 0x8000) cand - 0x8000 else pos;
                const dist = pos - cand;
                if (dist >= 1 and dist <= WINDOW_SIZE and loadU32Le(src, cand) == v) {
                    const max_l = @min(@as(usize, 258), src_len - pos);
                    const mlen = extendMatch(src, pos, cand, 4, max_l);
                    scratch.tokens[tok_cnt] = 0x8000_0000 | (@as(u32, @intCast(mlen)) << 16) | @as(u32, @intCast(dist));
                    tok_cnt += 1;
                    freq_ll[257 + @as(usize, TABLES.len_slot[mlen])] += 1;
                    const dm1 = dist - 1;
                    const dslot: usize = if (dm1 < 256) TABLES.dist_slot[dm1] else TABLES.dist_slot[256 + (dm1 >> 7)];
                    freq_d[dslot] += 1;
                    if (pos + mlen + 4 <= src_len) {
                        const mid = pos + (mlen >> 1);
                        scratch.head[hash4(loadU32Le(src, mid))] = @intCast(mid & 0x7fff);
                    }
                    pos += mlen;
                    continue;
                }
            }
        }
        const lit = src[pos];
        pos += 1;
        scratch.tokens[tok_cnt] = lit;
        tok_cnt += 1;
        freq_ll[lit] += 1;
    }

    emitBlock(&bw, src[block_start..pos], scratch.tokens[0..tok_cnt], &freq_ll, &freq_d, true);
    bw.alignByte();
    return bw.pos;
}

const Match = struct { len: usize, dist: usize };

inline fn findChainMatch(
    src: []const u8,
    pos: usize,
    head_entry: i16,
    prev: *const [WINDOW_SIZE]u16,
    prev_len: usize,
    max_chain: usize,
    nice_len: usize,
) Match {
    const src_len = src.len;
    var best_len: usize = @max(@as(usize, 3), prev_len);
    var best_dist: usize = 0;
    const max_l = @min(@as(usize, 258), src_len - pos);
    if (max_l < 4 or best_len >= max_l or head_entry < 0) return .{ .len = 0, .dist = 0 };

    const limit = pos -| WINDOW_SIZE;
    var cand = (pos & ~@as(usize, 0x7fff)) | @as(usize, @intCast(head_entry));
    if (cand >= pos) {
        if (cand < 0x8000) return .{ .len = 0, .dist = 0 };
        cand -= 0x8000;
    }

    var best_end = loadU16Le(src, pos + best_len - 1);
    const head4 = loadU32Le(src, pos);

    var step: usize = 0;
    while (step < max_chain and cand >= limit) : (step += 1) {
        if (loadU16Le(src, cand + best_len - 1) == best_end and loadU32Le(src, cand) == head4) {
            const mlen = extendMatch(src, pos, cand, 4, max_l);
            if (mlen > best_len) {
                best_len = mlen;
                best_dist = pos - cand;
                if (best_len >= nice_len or best_len == max_l) break;
                best_end = loadU16Le(src, pos + best_len - 1);
            }
        }
        const next_low = prev[cand & 0x7fff];
        if (next_low == 0xffff) break;
        var prev_cand = (cand & ~@as(usize, 0x7fff)) | @as(usize, next_low);
        if (prev_cand >= cand) {
            if (prev_cand < 0x8000) break;
            prev_cand -= 0x8000;
        }
        if (prev_cand == cand) break;
        cand = prev_cand;
    }
    return if (best_dist > 0) .{ .len = best_len, .dist = best_dist } else .{ .len = 0, .dist = 0 };
}

pub fn compressDefault(src: []const u8, dst: []u8, scratch: *Scratch) usize {
    const src_len = src.len;
    if (dst.len < maxCompressedSize(src_len)) return 0;
    var bw: BitWriter = .{ .out = dst };
    if (src_len == 0) {
        bw.put(3, 3);
        bw.put(0, 7);
        bw.alignByte();
        return bw.pos;
    }

    @memset(&scratch.head, -1);
    @memset(&scratch.prev, 0xffff);
    var freq_ll = [_]u32{0} ** 288;
    var freq_d = [_]u32{0} ** 32;
    var block_start: usize = 0;
    var tok_cnt: usize = 0;
    var pos: usize = 0;

    while (pos < src_len) {
        if (pos - block_start >= BLOCK_SIZE or tok_cnt >= BLOCK_SIZE) {
            emitBlock(&bw, src[block_start..pos], scratch.tokens[0..tok_cnt], &freq_ll, &freq_d, false);
            @memset(&freq_ll, 0);
            @memset(&freq_d, 0);
            block_start = pos;
            tok_cnt = 0;
        }

        var m: Match = .{ .len = 0, .dist = 0 };
        if (pos + 4 <= src_len) {
            const h = hash4(loadU32Le(src, pos));
            const prev_head = scratch.head[h];
            scratch.prev[pos & 0x7fff] = if (prev_head < 0) 0xffff else @intCast(prev_head);
            scratch.head[h] = @intCast(pos & 0x7fff);
            m = findChainMatch(src, pos, prev_head, &scratch.prev, 3, 24, 64);
        }

        if (m.len >= 4) {
            if (m.len < 32 and pos + 5 <= src_len) {
                const h2 = hash4(loadU32Le(src, pos + 1));
                const ph2 = scratch.head[h2];
                const m2 = findChainMatch(src, pos + 1, ph2, &scratch.prev, m.len, 12, 64);
                if (m2.len > m.len + 1) {
                    const lit = src[pos];
                    pos += 1;
                    scratch.tokens[tok_cnt] = lit;
                    tok_cnt += 1;
                    freq_ll[lit] += 1;
                    scratch.prev[pos & 0x7fff] = if (ph2 < 0) 0xffff else @intCast(ph2);
                    scratch.head[h2] = @intCast(pos & 0x7fff);
                    m = m2;
                }
            }
            scratch.tokens[tok_cnt] = 0x8000_0000 | (@as(u32, @intCast(m.len)) << 16) | @as(u32, @intCast(m.dist));
            tok_cnt += 1;
            freq_ll[257 + @as(usize, TABLES.len_slot[m.len])] += 1;
            const dm1 = m.dist - 1;
            const dslot: usize = if (dm1 < 256) TABLES.dist_slot[dm1] else TABLES.dist_slot[256 + (dm1 >> 7)];
            freq_d[dslot] += 1;

            const end_ins = pos + m.len;
            pos += 1;
            while (pos < end_ins) : (pos += 1) {
                if (pos + 4 <= src_len) {
                    const hk = hash4(loadU32Le(src, pos));
                    const ph = scratch.head[hk];
                    scratch.prev[pos & 0x7fff] = if (ph < 0) 0xffff else @intCast(ph);
                    scratch.head[hk] = @intCast(pos & 0x7fff);
                }
            }
            continue;
        }
        const lit = src[pos];
        pos += 1;
        scratch.tokens[tok_cnt] = lit;
        tok_cnt += 1;
        freq_ll[lit] += 1;
    }

    emitBlock(&bw, src[block_start..pos], scratch.tokens[0..tok_cnt], &freq_ll, &freq_d, true);
    bw.alignByte();
    return bw.pos;
}

fn buildDecodeTable(lens: []const u8, primary_bits: u5, is_litlen: bool, tab: []u32) ?usize {
    var count = [_]i32{0} ** 16;
    var max_len: usize = 0;
    for (lens) |l0| {
        const l: usize = l0;
        if (l > 0) {
            if (l > 15) return null;
            count[l] += 1;
            if (l > max_len) max_len = l;
        }
    }
    const primary_size: usize = @as(usize, 1) << primary_bits;
    @memset(tab[0..primary_size], 0);
    if (max_len == 0) return primary_size;

    var next_code = [_]i32{0} ** 16;
    var code: i32 = 0;
    for (1..16) |b| {
        code = (code + count[b - 1]) << 1;
        next_code[b] = code;
    }
    if ((next_code[max_len] + count[max_len]) > (@as(i32, 1) << @intCast(max_len))) return null;

    var sub_alloc = primary_size;
    for (lens, 0..) |l0, s| {
        const l: usize = l0;
        if (l == 0) continue;
        const c: u16 = @intCast(next_code[l]);
        next_code[l] += 1;
        const rev: usize = bitrevN(c, l);
        const entry: u32 = if (is_litlen) blk_e: {
            if (s < 256) break :blk_e (@as(u32, @intCast(s)) << 8) | @as(u32, @intCast(l));
            if (s == 256) break :blk_e (@as(u32, 2) << 29) | @as(u32, @intCast(l));
            if (s <= 285) {
                const idx = s - 257;
                break :blk_e (@as(u32, 1) << 29) | (@as(u32, LEN_BASE[idx]) << 8) | (@as(u32, LEN_EXTRA[idx]) << 4) | @as(u32, @intCast(l));
            }
            continue;
        } else blk_d: {
            if (s < 30) break :blk_d (@as(u32, 1) << 29) | (@as(u32, DIST_BASE[s]) << 8) | (@as(u32, DIST_EXTRA[s]) << 4) | @as(u32, @intCast(l));
            continue;
        };

        if (l <= primary_bits) {
            const step: usize = @as(usize, 1) << @intCast(l);
            var idx = rev;
            while (idx < primary_size) : (idx += step) tab[idx] = entry;
        } else {
            const p_idx = rev & (primary_size - 1);
            const p_ent = tab[p_idx];
            var sub_base: usize = 0;
            var sub_bits: usize = 0;
            if ((p_ent & 0x8000_0000) == 0) {
                sub_bits = max_len - primary_bits;
                const sub_size: usize = @as(usize, 1) << @intCast(sub_bits);
                if (sub_alloc + sub_size > tab.len) return null;
                sub_base = sub_alloc;
                @memset(tab[sub_base .. sub_base + sub_size], 0);
                sub_alloc += sub_size;
                tab[p_idx] = 0x8000_0000 | (@as(u32, @intCast(sub_base)) << 8) | (@as(u32, @intCast(sub_bits)) << 4) | @as(u32, primary_bits);
            } else {
                sub_base = (p_ent >> 8) & 0x1f_ffff;
                sub_bits = (p_ent >> 4) & 15;
            }
            const sub_len = l - primary_bits;
            const step: usize = @as(usize, 1) << @intCast(sub_len);
            const sub_size: usize = @as(usize, 1) << @intCast(sub_bits);
            var idx = rev >> primary_bits;
            while (idx < sub_size) : (idx += step) tab[sub_base + idx] = entry;
        }
    }
    return sub_alloc;
}

inline fn refill(src: []const u8, in_pos: *usize, bitbuf: *u64, bitcnt: *usize) void {
    if (bitcnt.* < 56) {
        if (in_pos.* + 8 <= src.len) {
            bitbuf.* |= loadU64Le(src, in_pos.*) << @intCast(bitcnt.*);
            in_pos.* += (63 - bitcnt.*) >> 3;
            bitcnt.* |= 56;
        } else {
            while (bitcnt.* <= 56 and in_pos.* < src.len) {
                bitbuf.* |= @as(u64, src[in_pos.*]) << @intCast(bitcnt.*);
                in_pos.* += 1;
                bitcnt.* += 8;
            }
        }
    }
}

inline fn decodeHuffmanBlock(
    src: []const u8,
    in_pos: *usize,
    bitbuf: *u64,
    bitcnt: *usize,
    ll_tab: []const u32,
    ll_bits: u5,
    d_tab: []const u32,
    d_bits: u5,
    dst: []u8,
    out_pos: *usize,
    out_limit: usize,
) bool {
    const ll_mask: u64 = (@as(u64, 1) << ll_bits) - 1;
    const d_mask: u64 = (@as(u64, 1) << d_bits) - 1;
    var ip = in_pos.*;
    var bb = bitbuf.*;
    var bc = bitcnt.*;
    var op = out_pos.*;

    while (true) {
        if (bc < 30) refill(src, &ip, &bb, &bc);
        var entry = ll_tab[@intCast(bb & ll_mask)];
        if (entry < 0x2000_0000) {
            var nb: usize = entry & 15;
            if (nb == 0 or bc < nb or op >= out_limit) return false;
            dst[op] = @truncate(entry >> 8);
            op += 1;
            bb >>= @intCast(nb);
            bc -= nb;
            entry = ll_tab[@intCast(bb & ll_mask)];
            if (entry > 0 and entry < 0x2000_0000) {
                nb = entry & 15;
                if (bc >= nb and op < out_limit) {
                    dst[op] = @truncate(entry >> 8);
                    op += 1;
                    bb >>= @intCast(nb);
                    bc -= nb;
                }
            }
            continue;
        }
        if ((entry & 0x8000_0000) != 0) {
            const sub_base: usize = (entry >> 8) & 0x1f_ffff;
            const sub_bits: u5 = @intCast((entry >> 4) & 15);
            const sub_mask: u64 = (@as(u64, 1) << sub_bits) - 1;
            entry = ll_tab[sub_base + @as(usize, @intCast((bb >> ll_bits) & sub_mask))];
            if (entry < 0x2000_0000) {
                const nb: usize = entry & 15;
                if (nb == 0 or bc < nb or op >= out_limit) return false;
                dst[op] = @truncate(entry >> 8);
                op += 1;
                bb >>= @intCast(nb);
                bc -= nb;
                continue;
            }
        }
        const nb: usize = entry & 15;
        if (nb == 0 or bc < nb) return false;
        bb >>= @intCast(nb);
        bc -= nb;
        if ((entry & 0x4000_0000) != 0) {
            in_pos.* = ip;
            bitbuf.* = bb;
            bitcnt.* = bc;
            out_pos.* = op;
            return true;
        }

        const leb: u5 = @intCast((entry >> 4) & 15);
        if (bc < @as(usize, leb) + 28) refill(src, &ip, &bb, &bc);
        if (bc < leb) return false;
        const mlen: usize = ((entry >> 8) & 0x1f_ffff) + @as(usize, @intCast(bb & ((@as(u64, 1) << leb) - 1)));
        bb >>= leb;
        bc -= leb;

        var de = d_tab[@intCast(bb & d_mask)];
        if ((de & 0x8000_0000) != 0) {
            const sub_base: usize = (de >> 8) & 0x1f_ffff;
            const sub_bits: u5 = @intCast((de >> 4) & 15);
            const sub_mask: u64 = (@as(u64, 1) << sub_bits) - 1;
            de = d_tab[sub_base + @as(usize, @intCast((bb >> d_bits) & sub_mask))];
        }
        const dnb: usize = de & 15;
        const deb: u5 = @intCast((de >> 4) & 15);
        if (dnb == 0) return false;
        if (bc < dnb + deb) {
            refill(src, &ip, &bb, &bc);
            if (bc < dnb + deb) return false;
        }
        bb >>= @intCast(dnb);
        const dist: usize = ((de >> 8) & 0x1f_ffff) + @as(usize, @intCast(bb & ((@as(u64, 1) << deb) - 1)));
        bb >>= deb;
        bc -= dnb + deb;

        if (dist == 0 or dist > op or op + mlen > out_limit) return false;
        if (dist >= 8 and op + mlen + 8 <= dst.len) {
            const src_base = op - dist;
            var copied: usize = 0;
            while (copied < mlen) : (copied += 8) {
                storeU64Le(dst, op + copied, loadU64Le(dst, src_base + copied));
            }
        } else if (dist == 1) {
            @memset(dst[op .. op + mlen], dst[op - 1]);
        } else {
            for (0..mlen) |k| dst[op + k] = dst[op - dist + k];
        }
        op += mlen;
    }
}

pub fn decompress(src: []const u8, dst: []u8, out_limit: usize) ?usize {
    if (out_limit > dst.len) return null;
    var in_pos: usize = 0;
    var out_pos: usize = 0;
    var bitbuf: u64 = 0;
    var bitcnt: usize = 0;

    var dyn_litlen = [_]u32{0} ** 2048;
    var dyn_dist = [_]u32{0} ** 1024;
    var pre_tab = [_]u32{0} ** 128;

    var is_final = false;
    while (!is_final) {
        if (bitcnt < 3) refill(src, &in_pos, &bitbuf, &bitcnt);
        if (bitcnt < 3) return null;
        is_final = (bitbuf & 1) != 0;
        const btype: u2 = @truncate(bitbuf >> 1);
        bitbuf >>= 3;
        bitcnt -= 3;

        switch (btype) {
            0 => {
                const skip = bitcnt & 7;
                bitbuf >>= @intCast(skip);
                bitcnt -= skip;
                in_pos -= bitcnt >> 3;
                bitbuf = 0;
                bitcnt = 0;
                if (in_pos + 4 > src.len) return null;
                const blen = loadU16Le(src, in_pos);
                const nlen = loadU16Le(src, in_pos + 2);
                in_pos += 4;
                if (~blen != nlen) return null;
                const n: usize = blen;
                if (in_pos + n > src.len or out_pos + n > out_limit) return null;
                @memcpy(dst[out_pos .. out_pos + n], src[in_pos .. in_pos + n]);
                in_pos += n;
                out_pos += n;
            },
            1 => {
                if (!decodeHuffmanBlock(src, &in_pos, &bitbuf, &bitcnt, &TABLES.fixed_litlen, 9, &TABLES.fixed_dist, 5, dst, &out_pos, out_limit)) return null;
            },
            2 => {
                if (bitcnt < 14) refill(src, &in_pos, &bitbuf, &bitcnt);
                if (bitcnt < 14) return null;
                const hlit: usize = @as(usize, @intCast(bitbuf & 31)) + 257;
                const hdist: usize = @as(usize, @intCast((bitbuf >> 5) & 31)) + 1;
                const hclen: usize = @as(usize, @intCast((bitbuf >> 10) & 15)) + 4;
                bitbuf >>= 14;
                bitcnt -= 14;
                if (hlit > 286 or hdist > 30) return null;

                var pre_lens = [_]u8{0} ** 19;
                for (0..hclen) |i| {
                    if (bitcnt < 3) refill(src, &in_pos, &bitbuf, &bitcnt);
                    if (bitcnt < 3) return null;
                    pre_lens[PRECODE_ORDER[i]] = @truncate(bitbuf & 7);
                    bitbuf >>= 3;
                    bitcnt -= 3;
                }
                _ = buildDecodeTable(&pre_lens, 7, true, &pre_tab) orelse return null;

                var lens = [_]u8{0} ** 320;
                const total = hlit + hdist;
                var idx: usize = 0;
                while (idx < total) {
                    if (bitcnt < 15) refill(src, &in_pos, &bitbuf, &bitcnt);
                    const pe = pre_tab[@intCast(bitbuf & 127)];
                    const pb: usize = pe & 15;
                    if (pb == 0 or bitcnt < pb) return null;
                    const sym: usize = (pe >> 8) & 0xff;
                    bitbuf >>= @intCast(pb);
                    bitcnt -= pb;
                    if (sym < 16) {
                        lens[idx] = @intCast(sym);
                        idx += 1;
                    } else if (sym == 16) {
                        if (idx == 0 or bitcnt < 2) return null;
                        const rep: usize = 3 + @as(usize, @intCast(bitbuf & 3));
                        bitbuf >>= 2;
                        bitcnt -= 2;
                        if (idx + rep > total) return null;
                        @memset(lens[idx .. idx + rep], lens[idx - 1]);
                        idx += rep;
                    } else if (sym == 17) {
                        if (bitcnt < 3) return null;
                        const rep: usize = 3 + @as(usize, @intCast(bitbuf & 7));
                        bitbuf >>= 3;
                        bitcnt -= 3;
                        if (idx + rep > total) return null;
                        idx += rep;
                    } else {
                        if (bitcnt < 7) return null;
                        const rep: usize = 11 + @as(usize, @intCast(bitbuf & 127));
                        bitbuf >>= 7;
                        bitcnt -= 7;
                        if (idx + rep > total) return null;
                        idx += rep;
                    }
                }
                _ = buildDecodeTable(lens[0..hlit], 10, true, &dyn_litlen) orelse return null;
                _ = buildDecodeTable(lens[hlit..total], 8, false, &dyn_dist) orelse return null;
                if (!decodeHuffmanBlock(src, &in_pos, &bitbuf, &bitcnt, &dyn_litlen, 10, &dyn_dist, 8, dst, &out_pos, out_limit)) return null;
            },
            3 => return null,
        }
    }
    return out_pos;
}
