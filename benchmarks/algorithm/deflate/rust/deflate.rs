#![forbid(unsafe_code)]

pub const WINDOW_SIZE: usize = 32768;
pub const HASH_BITS: usize = 15;
pub const HASH_SIZE: usize = 1 << HASH_BITS;
pub const BLOCK_SIZE: usize = 65535;

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
    35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
    3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
    257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
    7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
];
const PRECODE_ORDER: [u8; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

struct StaticTables {
    len_slot: [u8; 259],
    dist_slot: [u8; 512],
    crc_tab: [u32; 256],
    fixed_litlen: [u32; 512],
    fixed_dist: [u32; 32],
}

#[inline(always)]
const fn bitrev_n(code: u16, n: usize) -> u16 {
    code.reverse_bits() >> (16 - n)
}

const fn build_static_tables() -> StaticTables {
    let mut t = StaticTables {
        len_slot: [0; 259],
        dist_slot: [0; 512],
        crc_tab: [0; 256],
        fixed_litlen: [0; 512],
        fixed_dist: [0; 32],
    };
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if (c & 1) != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t.crc_tab[i] = c;
        i += 1;
    }
    let mut slot = 0;
    while slot < 28 {
        let n = 1usize << LEN_EXTRA[slot];
        let mut j = 0;
        while j < n {
            t.len_slot[LEN_BASE[slot] as usize + j] = slot as u8;
            j += 1;
        }
        slot += 1;
    }
    t.len_slot[258] = 28;

    slot = 0;
    while slot < 30 {
        let base = DIST_BASE[slot] as usize - 1;
        let n = 1usize << DIST_EXTRA[slot];
        if slot < 16 {
            let mut j = 0;
            while j < n {
                t.dist_slot[base + j] = slot as u8;
                j += 1;
            }
        } else {
            let mut k = base >> 7;
            let end = (base + n - 1) >> 7;
            while k <= end {
                t.dist_slot[256 + k] = slot as u8;
                k += 1;
            }
        }
        slot += 1;
    }

    let mut lens = [0u8; 288];
    i = 0;
    while i <= 143 { lens[i] = 8; i += 1; }
    while i <= 255 { lens[i] = 9; i += 1; }
    while i <= 279 { lens[i] = 7; i += 1; }
    while i <= 287 { lens[i] = 8; i += 1; }

    let count = [0i32, 0, 0, 0, 0, 0, 0, 24, 152, 112, 0, 0, 0, 0, 0, 0];
    let mut next_code = [0u16; 16];
    let mut code = 0u16;
    let mut b = 1;
    while b <= 9 {
        code = (code + count[b - 1] as u16) << 1;
        next_code[b] = code;
        b += 1;
    }
    let mut s = 0;
    while s < 288 {
        let l = lens[s] as usize;
        let c = next_code[l];
        next_code[l] += 1;
        let rev = bitrev_n(c, l) as usize;
        if s <= 285 {
            let entry = if s < 256 {
                ((s as u32) << 8) | (l as u32)
            } else if s == 256 {
                (2u32 << 29) | (l as u32)
            } else {
                let idx = s - 257;
                (1u32 << 29) | ((LEN_BASE[idx] as u32) << 8) | ((LEN_EXTRA[idx] as u32) << 4) | (l as u32)
            };
            let step = 1usize << l;
            let mut idx = rev;
            while idx < 512 {
                t.fixed_litlen[idx] = entry;
                idx += step;
            }
        }
        s += 1;
    }

    s = 0;
    while s < 30 {
        let rev = bitrev_n(s as u16, 5) as usize;
        t.fixed_dist[rev] = (1u32 << 29) | ((DIST_BASE[s] as u32) << 8) | ((DIST_EXTRA[s] as u32) << 4) | 5u32;
        s += 1;
    }
    t
}

static TABLES: StaticTables = build_static_tables();

pub struct Scratch {
    head: Vec<i16>,
    prev: Vec<u16>,
    tokens: Vec<u32>,
}

impl Scratch {
    pub fn new() -> Self {
        Self {
            head: vec![-1; HASH_SIZE],
            prev: vec![0xffff; WINDOW_SIZE],
            tokens: vec![0; BLOCK_SIZE],
        }
    }
}

#[inline(always)]
pub const fn max_compressed_size(src_len: usize) -> usize {
    src_len + (src_len / BLOCK_SIZE + 2) * 16 + 128
}

pub fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c = TABLES.crc_tab[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

#[inline(always)]
fn load_u16_le(s: &[u8], pos: usize) -> u16 {
    u16::from_le_bytes(s[pos..pos + 2].try_into().unwrap())
}

#[inline(always)]
fn load_u32_le(s: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes(s[pos..pos + 4].try_into().unwrap())
}

#[inline(always)]
fn load_u64_le(s: &[u8], pos: usize) -> u64 {
    u64::from_le_bytes(s[pos..pos + 8].try_into().unwrap())
}

#[inline(always)]
fn store_u16_le(d: &mut [u8], pos: usize, v: u16) {
    d[pos..pos + 2].copy_from_slice(&v.to_le_bytes());
}

#[inline(always)]
fn store_u64_le(d: &mut [u8], pos: usize, v: u64) {
    d[pos..pos + 8].copy_from_slice(&v.to_le_bytes());
}

#[inline(always)]
fn hash4(v: u32) -> usize {
    (v.wrapping_mul(0x1e35_a7bd) >> (32 - HASH_BITS)) as usize
}

fn build_huffman_codes(freqs: &[u32], max_bits: usize, lens: &mut [u8], codes: &mut [u16]) {
    lens.fill(0);
    codes.fill(0);
    let mut syms = [0u16; 288];
    let mut active = 0usize;
    for (s, &f) in freqs.iter().enumerate() {
        if f > 0 {
            syms[active] = s as u16;
            active += 1;
        }
    }
    if active == 0 {
        return;
    }
    if active == 1 {
        let s0 = syms[0] as usize;
        let s1 = usize::from(s0 == 0);
        lens[s0] = 1;
        lens[s1] = 1;
        codes[0] = 0;
        codes[s0.max(s1)] = 1;
        return;
    }

    syms[..active].sort_unstable_by_key(|&s| (freqs[s as usize], s));

    let mut weight = [0u64; 576];
    let mut parent = [0u16; 576];
    let mut depth = [0u8; 576];
    for i in 0..active {
        weight[i] = freqs[syms[i] as usize] as u64;
    }

    let (mut leaf_i, mut node_i) = (0usize, active);
    for k in 0..(active - 1) {
        let internal = active + k;
        let a = if leaf_i < active && (node_i >= internal || weight[leaf_i] <= weight[node_i]) {
            let r = leaf_i; leaf_i += 1; r
        } else {
            let r = node_i; node_i += 1; r
        };
        let b = if leaf_i < active && (node_i >= internal || weight[leaf_i] <= weight[node_i]) {
            let r = leaf_i; leaf_i += 1; r
        } else {
            let r = node_i; node_i += 1; r
        };
        weight[internal] = weight[a] + weight[b];
        parent[a] = internal as u16;
        parent[b] = internal as u16;
    }

    let root = 2 * active - 2;
    depth[root] = 0;
    for node in (0..root).rev() {
        depth[node] = depth[parent[node] as usize] + 1;
    }

    let mut bl_count = [0i32; 16];
    let mut overflow = 0usize;
    for &d0 in &depth[..active] {
        let mut d = d0 as usize;
        if d > max_bits {
            d = max_bits;
            overflow += 1;
        }
        bl_count[d] += 1;
    }

    if overflow > 0 {
        let mut kraft = 0i32;
        for b in 1..=max_bits {
            kraft += bl_count[b] << (max_bits - b);
        }
        let target = 1i32 << max_bits;
        while kraft > target {
            let mut b = max_bits - 1;
            while bl_count[b] == 0 {
                b -= 1;
            }
            bl_count[b] -= 1;
            bl_count[b + 1] += 2;
            bl_count[max_bits] -= 1;
            kraft -= 1;
        }
    }

    let mut idx = active;
    for b in 1..=max_bits {
        for _ in 0..bl_count[b] {
            idx -= 1;
            lens[syms[idx] as usize] = b as u8;
        }
    }

    let mut next_code = [0u16; 16];
    let mut code = 0u16;
    bl_count[0] = 0;
    for b in 1..=max_bits {
        code = (code + bl_count[b - 1] as u16) << 1;
        next_code[b] = code;
    }
    for s in 0..freqs.len() {
        let l = lens[s] as usize;
        if l > 0 {
            let c = next_code[l];
            next_code[l] += 1;
            codes[s] = bitrev_n(c, l);
        }
    }
}

struct BitWriter<'a> {
    out: &'a mut [u8],
    pos: usize,
    bitbuf: u64,
    bitcnt: usize,
}

impl<'a> BitWriter<'a> {
    #[inline(always)]
    fn put(&mut self, val: u64, nbits: usize) {
        self.bitbuf |= val << self.bitcnt;
        self.bitcnt += nbits;
        store_u64_le(self.out, self.pos, self.bitbuf);
        let bytes = self.bitcnt >> 3;
        self.pos += bytes;
        self.bitbuf >>= bytes << 3;
        self.bitcnt &= 7;
    }

    #[inline(always)]
    fn align_byte(&mut self) {
        if self.bitcnt > 0 {
            self.out[self.pos] = self.bitbuf as u8;
            self.pos += 1;
            self.bitbuf = 0;
            self.bitcnt = 0;
        }
    }
}

#[cold]
fn emit_block(
    bw: &mut BitWriter<'_>,
    block_raw: &[u8],
    tokens: &[u32],
    freq_ll: &mut [u32; 288],
    freq_d: &mut [u32; 32],
    is_final: bool,
) {
    freq_ll[256] = 1;
    let mut ll_lens = [0u8; 288];
    let mut ll_codes = [0u16; 288];
    let mut d_lens = [0u8; 32];
    let mut d_codes = [0u16; 32];
    build_huffman_codes(&freq_ll[..286], 15, &mut ll_lens[..286], &mut ll_codes[..286]);

    if freq_d[..30].iter().all(|&f| f == 0) {
        d_lens[0] = 1;
        d_lens[1] = 1;
        d_codes[0] = 0;
        d_codes[1] = 1;
    } else {
        build_huffman_codes(&freq_d[..30], 15, &mut d_lens[..30], &mut d_codes[..30]);
    }

    let mut hlit = 286usize;
    while hlit > 257 && ll_lens[hlit - 1] == 0 {
        hlit -= 1;
    }
    let mut hdist = 30usize;
    while hdist > 1 && d_lens[hdist - 1] == 0 {
        hdist -= 1;
    }

    let mut combined = [0u8; 320];
    combined[..hlit].copy_from_slice(&ll_lens[..hlit]);
    combined[hlit..hlit + hdist].copy_from_slice(&d_lens[..hdist]);
    let total_lens = hlit + hdist;

    let mut rle_sym = [0u8; 320];
    let mut rle_extra = [0u8; 320];
    let mut rle_ebits = [0u8; 320];
    let mut pre_freq = [0u32; 19];
    let mut rle_cnt = 0usize;
    let mut i = 0usize;
    while i < total_lens {
        let len = combined[i];
        let mut j = i + 1;
        while j < total_lens && combined[j] == len {
            j += 1;
        }
        let mut run = j - i;
        i = j;
        if len == 0 {
            while run >= 11 {
                let n = run.min(138);
                rle_sym[rle_cnt] = 18;
                rle_extra[rle_cnt] = (n - 11) as u8;
                rle_ebits[rle_cnt] = 7;
                pre_freq[18] += 1;
                rle_cnt += 1;
                run -= n;
            }
            if run >= 3 {
                rle_sym[rle_cnt] = 17;
                rle_extra[rle_cnt] = (run - 3) as u8;
                rle_ebits[rle_cnt] = 3;
                pre_freq[17] += 1;
                rle_cnt += 1;
                run = 0;
            }
            while run > 0 {
                rle_sym[rle_cnt] = 0;
                pre_freq[0] += 1;
                rle_cnt += 1;
                run -= 1;
            }
        } else {
            rle_sym[rle_cnt] = len;
            pre_freq[len as usize] += 1;
            rle_cnt += 1;
            run -= 1;
            while run >= 3 {
                let n = run.min(6);
                rle_sym[rle_cnt] = 16;
                rle_extra[rle_cnt] = (n - 3) as u8;
                rle_ebits[rle_cnt] = 2;
                pre_freq[16] += 1;
                rle_cnt += 1;
                run -= n;
            }
            while run > 0 {
                rle_sym[rle_cnt] = len;
                pre_freq[len as usize] += 1;
                rle_cnt += 1;
                run -= 1;
            }
        }
    }

    let mut pre_lens = [0u8; 19];
    let mut pre_codes = [0u16; 19];
    build_huffman_codes(&pre_freq, 7, &mut pre_lens, &mut pre_codes);
    let mut hclen = 19usize;
    while hclen > 4 && pre_lens[PRECODE_ORDER[hclen - 1] as usize] == 0 {
        hclen -= 1;
    }

    let mut dyn_bits = 17u64 + (hclen as u64) * 3;
    for k in 0..rle_cnt {
        dyn_bits += (pre_lens[rle_sym[k] as usize] + rle_ebits[k]) as u64;
    }
    for s in 0..286 {
        if freq_ll[s] > 0 {
            let eb = if s >= 257 { LEN_EXTRA[s - 257] } else { 0 };
            dyn_bits += (freq_ll[s] as u64) * ((ll_lens[s] + eb) as u64);
        }
    }
    for s in 0..30 {
        if freq_d[s] > 0 {
            dyn_bits += (freq_d[s] as u64) * ((d_lens[s] + DIST_EXTRA[s]) as u64);
        }
    }
    let pad_to_byte = ((8 - ((bw.bitcnt + 3) & 7)) & 7) as u64;
    let stored_bits = 35u64 + pad_to_byte + (block_raw.len() as u64) * 8;
    let bfinal = u64::from(is_final);

    if block_raw.len() <= 65535 && stored_bits <= dyn_bits {
        bw.put(bfinal, 3);
        bw.align_byte();
        let len16 = block_raw.len() as u16;
        store_u16_le(bw.out, bw.pos, len16);
        store_u16_le(bw.out, bw.pos + 2, !len16);
        bw.pos += 4;
        bw.out[bw.pos..bw.pos + block_raw.len()].copy_from_slice(block_raw);
        bw.pos += block_raw.len();
        return;
    }

    bw.put(bfinal | (2 << 1), 3);
    bw.put(((hlit - 257) | ((hdist - 1) << 5) | ((hclen - 4) << 10)) as u64, 14);
    for i in 0..hclen {
        bw.put(pre_lens[PRECODE_ORDER[i] as usize] as u64, 3);
    }
    for k in 0..rle_cnt {
        let sym = rle_sym[k] as usize;
        let nl = pre_lens[sym] as usize;
        bw.put((pre_codes[sym] as u64) | ((rle_extra[k] as u64) << nl), nl + rle_ebits[k] as usize);
    }

    for &tok in tokens {
        if (tok & 0x8000_0000) == 0 {
            let lit = tok as usize;
            bw.put(ll_codes[lit] as u64, ll_lens[lit] as usize);
        } else {
            let mlen = ((tok >> 16) & 0x1ff) as usize;
            let dist = (tok & 0xffff) as usize;
            let lslot = TABLES.len_slot[mlen] as usize;
            let lsym = 257 + lslot;
            let leb = LEN_EXTRA[lslot] as usize;
            let lex = (mlen - LEN_BASE[lslot] as usize) as u64;
            let dm1 = dist - 1;
            let dslot = if dm1 < 256 { TABLES.dist_slot[dm1] } else { TABLES.dist_slot[256 + (dm1 >> 7)] } as usize;
            let deb = DIST_EXTRA[dslot] as usize;
            let dex = (dist - DIST_BASE[dslot] as usize) as u64;

            let n1 = ll_lens[lsym] as usize;
            let n2 = n1 + leb;
            let n3 = n2 + d_lens[dslot] as usize;
            let packed = (ll_codes[lsym] as u64)
                | (lex << n1)
                | ((d_codes[dslot] as u64) << n2)
                | (dex << n3);
            bw.put(packed, n3 + deb);
        }
    }
    bw.put(ll_codes[256] as u64, ll_lens[256] as usize);
}

#[inline(always)]
fn extend_match(src: &[u8], a: usize, b: usize, mut len: usize, max_len: usize) -> usize {
    while len + 8 <= max_len {
        let diff = load_u64_le(src, a + len) ^ load_u64_le(src, b + len);
        if diff != 0 {
            return len + (diff.trailing_zeros() as usize >> 3);
        }
        len += 8;
    }
    while len < max_len && src[a + len] == src[b + len] {
        len += 1;
    }
    len
}

pub fn compress_fast(src: &[u8], dst: &mut [u8], scratch: &mut Scratch) -> usize {
    let src_len = src.len();
    if dst.len() < max_compressed_size(src_len) {
        return 0;
    }
    let mut bw = BitWriter { out: dst, pos: 0, bitbuf: 0, bitcnt: 0 };
    if src_len == 0 {
        bw.put(3, 3);
        bw.put(0, 7);
        bw.align_byte();
        return bw.pos;
    }

    scratch.head.fill(-1);
    let mut freq_ll = [0u32; 288];
    let mut freq_d = [0u32; 32];
    let (mut block_start, mut tok_cnt, mut pos) = (0usize, 0usize, 0usize);

    while pos < src_len {
        if pos - block_start >= BLOCK_SIZE || tok_cnt >= BLOCK_SIZE {
            emit_block(&mut bw, &src[block_start..pos], &scratch.tokens[..tok_cnt], &mut freq_ll, &mut freq_d, false);
            freq_ll.fill(0);
            freq_d.fill(0);
            block_start = pos;
            tok_cnt = 0;
        }
        if pos + 4 <= src_len {
            let v = load_u32_le(src, pos);
            let h = hash4(v);
            let ref_low = scratch.head[h];
            scratch.head[h] = (pos & 0x7fff) as i16;
            if ref_low >= 0 {
                let mut cand = (pos & !0x7fff) | (ref_low as u16 as usize);
                if cand >= pos {
                    cand = if cand >= 0x8000 && pos >= 0x8000 { cand - 0x8000 } else { pos };
                }
                let dist = pos - cand;
                if (1..=WINDOW_SIZE).contains(&dist) && load_u32_le(src, cand) == v {
                    let max_l = 258.min(src_len - pos);
                    let mlen = extend_match(src, pos, cand, 4, max_l);
                    scratch.tokens[tok_cnt] = 0x8000_0000 | ((mlen as u32) << 16) | (dist as u32);
                    tok_cnt += 1;
                    freq_ll[257 + TABLES.len_slot[mlen] as usize] += 1;
                    let dm1 = dist - 1;
                    let dslot = if dm1 < 256 { TABLES.dist_slot[dm1] } else { TABLES.dist_slot[256 + (dm1 >> 7)] } as usize;
                    freq_d[dslot] += 1;
                    if pos + mlen + 4 <= src_len {
                        let mid = pos + (mlen >> 1);
                        scratch.head[hash4(load_u32_le(src, mid))] = (mid & 0x7fff) as i16;
                    }
                    pos += mlen;
                    continue;
                }
            }
        }
        let lit = src[pos];
        pos += 1;
        scratch.tokens[tok_cnt] = lit as u32;
        tok_cnt += 1;
        freq_ll[lit as usize] += 1;
    }

    emit_block(&mut bw, &src[block_start..pos], &scratch.tokens[..tok_cnt], &mut freq_ll, &mut freq_d, true);
    bw.align_byte();
    bw.pos
}

#[inline(always)]
fn find_chain_match(
    src: &[u8],
    pos: usize,
    head_entry: i16,
    prev: &[u16],
    prev_len: usize,
    max_chain: usize,
    nice_len: usize,
) -> (usize, usize) {
    let src_len = src.len();
    let mut best_len = prev_len.max(3);
    let mut best_dist = 0usize;
    let max_l = 258.min(src_len - pos);
    if max_l < 4 || best_len >= max_l || head_entry < 0 {
        return (0, 0);
    }

    let limit = pos.saturating_sub(WINDOW_SIZE);
    let mut cand = (pos & !0x7fff) | (head_entry as u16 as usize);
    if cand >= pos {
        if cand < 0x8000 {
            return (0, 0);
        }
        cand -= 0x8000;
    }

    let mut best_end = load_u16_le(src, pos + best_len - 1);
    let head4 = load_u32_le(src, pos);

    for _ in 0..max_chain {
        if cand < limit {
            break;
        }
        if load_u16_le(src, cand + best_len - 1) == best_end && load_u32_le(src, cand) == head4 {
            let mlen = extend_match(src, pos, cand, 4, max_l);
            if mlen > best_len {
                best_len = mlen;
                best_dist = pos - cand;
                if best_len >= nice_len || best_len == max_l {
                    break;
                }
                best_end = load_u16_le(src, pos + best_len - 1);
            }
        }
        let next_low = prev[cand & 0x7fff];
        if next_low == 0xffff {
            break;
        }
        let mut prev_cand = (cand & !0x7fff) | (next_low as usize);
        if prev_cand >= cand {
            if prev_cand < 0x8000 {
                break;
            }
            prev_cand -= 0x8000;
        }
        if prev_cand == cand {
            break;
        }
        cand = prev_cand;
    }
    if best_dist > 0 { (best_len, best_dist) } else { (0, 0) }
}

pub fn compress_default(src: &[u8], dst: &mut [u8], scratch: &mut Scratch) -> usize {
    let src_len = src.len();
    if dst.len() < max_compressed_size(src_len) {
        return 0;
    }
    let mut bw = BitWriter { out: dst, pos: 0, bitbuf: 0, bitcnt: 0 };
    if src_len == 0 {
        bw.put(3, 3);
        bw.put(0, 7);
        bw.align_byte();
        return bw.pos;
    }

    scratch.head.fill(-1);
    scratch.prev.fill(0xffff);
    let mut freq_ll = [0u32; 288];
    let mut freq_d = [0u32; 32];
    let (mut block_start, mut tok_cnt, mut pos) = (0usize, 0usize, 0usize);

    while pos < src_len {
        if pos - block_start >= BLOCK_SIZE || tok_cnt >= BLOCK_SIZE {
            emit_block(&mut bw, &src[block_start..pos], &scratch.tokens[..tok_cnt], &mut freq_ll, &mut freq_d, false);
            freq_ll.fill(0);
            freq_d.fill(0);
            block_start = pos;
            tok_cnt = 0;
        }

        let (mut mlen, mut mdist) = (0usize, 0usize);
        if pos + 4 <= src_len {
            let h = hash4(load_u32_le(src, pos));
            let prev_head = scratch.head[h];
            scratch.prev[pos & 0x7fff] = if prev_head < 0 { 0xffff } else { prev_head as u16 };
            scratch.head[h] = (pos & 0x7fff) as i16;
            (mlen, mdist) = find_chain_match(src, pos, prev_head, &scratch.prev, 3, 24, 64);
        }

        if mlen >= 4 {
            if mlen < 32 && pos + 5 <= src_len {
                let h2 = hash4(load_u32_le(src, pos + 1));
                let ph2 = scratch.head[h2];
                let (next_len, next_dist) = find_chain_match(src, pos + 1, ph2, &scratch.prev, mlen, 12, 64);
                if next_len > mlen + 1 {
                    let lit = src[pos];
                    pos += 1;
                    scratch.tokens[tok_cnt] = lit as u32;
                    tok_cnt += 1;
                    freq_ll[lit as usize] += 1;
                    scratch.prev[pos & 0x7fff] = if ph2 < 0 { 0xffff } else { ph2 as u16 };
                    scratch.head[h2] = (pos & 0x7fff) as i16;
                    mlen = next_len;
                    mdist = next_dist;
                }
            }
            scratch.tokens[tok_cnt] = 0x8000_0000 | ((mlen as u32) << 16) | (mdist as u32);
            tok_cnt += 1;
            freq_ll[257 + TABLES.len_slot[mlen] as usize] += 1;
            let dm1 = mdist - 1;
            let dslot = if dm1 < 256 { TABLES.dist_slot[dm1] } else { TABLES.dist_slot[256 + (dm1 >> 7)] } as usize;
            freq_d[dslot] += 1;

            let end_ins = pos + mlen;
            pos += 1;
            while pos < end_ins {
                if pos + 4 <= src_len {
                    let hk = hash4(load_u32_le(src, pos));
                    let ph = scratch.head[hk];
                    scratch.prev[pos & 0x7fff] = if ph < 0 { 0xffff } else { ph as u16 };
                    scratch.head[hk] = (pos & 0x7fff) as i16;
                }
                pos += 1;
            }
            continue;
        }
        let lit = src[pos];
        pos += 1;
        scratch.tokens[tok_cnt] = lit as u32;
        tok_cnt += 1;
        freq_ll[lit as usize] += 1;
    }

    emit_block(&mut bw, &src[block_start..pos], &scratch.tokens[..tok_cnt], &mut freq_ll, &mut freq_d, true);
    bw.align_byte();
    bw.pos
}

fn build_decode_table(lens: &[u8], primary_bits: usize, is_litlen: bool, tab: &mut [u32]) -> Option<usize> {
    let mut count = [0i32; 16];
    let mut max_len = 0usize;
    for &l0 in lens {
        let l = l0 as usize;
        if l > 0 {
            if l > 15 {
                return None;
            }
            count[l] += 1;
            if l > max_len {
                max_len = l;
            }
        }
    }
    let primary_size = 1usize << primary_bits;
    tab[..primary_size].fill(0);
    if max_len == 0 {
        return Some(primary_size);
    }

    let mut next_code = [0i32; 16];
    let mut code = 0i32;
    for b in 1..=15 {
        code = (code + count[b - 1]) << 1;
        next_code[b] = code;
    }
    if (next_code[max_len] + count[max_len]) > (1i32 << max_len) {
        return None;
    }

    let mut sub_alloc = primary_size;
    for (s, &l0) in lens.iter().enumerate() {
        let l = l0 as usize;
        if l == 0 {
            continue;
        }
        let c = next_code[l] as u16;
        next_code[l] += 1;
        let rev = bitrev_n(c, l) as usize;
        let entry = if is_litlen {
            if s < 256 {
                ((s as u32) << 8) | (l as u32)
            } else if s == 256 {
                (2u32 << 29) | (l as u32)
            } else if s <= 285 {
                let idx = s - 257;
                (1u32 << 29) | ((LEN_BASE[idx] as u32) << 8) | ((LEN_EXTRA[idx] as u32) << 4) | (l as u32)
            } else {
                continue;
            }
        } else if s < 30 {
            (1u32 << 29) | ((DIST_BASE[s] as u32) << 8) | ((DIST_EXTRA[s] as u32) << 4) | (l as u32)
        } else {
            continue;
        };

        if l <= primary_bits {
            let step = 1usize << l;
            let mut idx = rev;
            while idx < primary_size {
                tab[idx] = entry;
                idx += step;
            }
        } else {
            let p_idx = rev & (primary_size - 1);
            let p_ent = tab[p_idx];
            let (sub_base, sub_bits) = if (p_ent & 0x8000_0000) == 0 {
                let sb = max_len - primary_bits;
                let sub_size = 1usize << sb;
                if sub_alloc + sub_size > tab.len() {
                    return None;
                }
                let base = sub_alloc;
                tab[base..base + sub_size].fill(0);
                sub_alloc += sub_size;
                tab[p_idx] = 0x8000_0000 | ((base as u32) << 8) | ((sb as u32) << 4) | (primary_bits as u32);
                (base, sb)
            } else {
                (((p_ent >> 8) & 0x1f_ffff) as usize, ((p_ent >> 4) & 15) as usize)
            };
            let sub_len = l - primary_bits;
            let step = 1usize << sub_len;
            let sub_size = 1usize << sub_bits;
            let mut idx = rev >> primary_bits;
            while idx < sub_size {
                tab[sub_base + idx] = entry;
                idx += step;
            }
        }
    }
    Some(sub_alloc)
}

#[inline(always)]
fn refill(src: &[u8], in_pos: &mut usize, bitbuf: &mut u64, bitcnt: &mut usize) {
    if *bitcnt < 56 {
        if *in_pos + 8 <= src.len() {
            *bitbuf |= load_u64_le(src, *in_pos) << *bitcnt;
            *in_pos += (63 - *bitcnt) >> 3;
            *bitcnt |= 56;
        } else {
            while *bitcnt <= 56 && *in_pos < src.len() {
                *bitbuf |= (src[*in_pos] as u64) << *bitcnt;
                *in_pos += 1;
                *bitcnt += 8;
            }
        }
    }
}

#[inline(always)]
fn decode_huffman_block(
    src: &[u8],
    in_pos: &mut usize,
    bitbuf: &mut u64,
    bitcnt: &mut usize,
    ll_tab: &[u32],
    ll_bits: usize,
    d_tab: &[u32],
    d_bits: usize,
    dst: &mut [u8],
    out_pos: &mut usize,
    out_limit: usize,
) -> bool {
    let ll_mask = (1u64 << ll_bits) - 1;
    let d_mask = (1u64 << d_bits) - 1;
    let mut ip = *in_pos;
    let mut bb = *bitbuf;
    let mut bc = *bitcnt;
    let mut op = *out_pos;

    loop {
        if bc < 30 {
            refill(src, &mut ip, &mut bb, &mut bc);
        }
        let mut entry = ll_tab[(bb & ll_mask) as usize];
        if entry < 0x2000_0000 {
            let mut nb = (entry & 15) as usize;
            if nb == 0 || bc < nb || op >= out_limit {
                return false;
            }
            dst[op] = (entry >> 8) as u8;
            op += 1;
            bb >>= nb;
            bc -= nb;
            entry = ll_tab[(bb & ll_mask) as usize];
            if entry > 0 && entry < 0x2000_0000 {
                nb = (entry & 15) as usize;
                if bc >= nb && op < out_limit {
                    dst[op] = (entry >> 8) as u8;
                    op += 1;
                    bb >>= nb;
                    bc -= nb;
                }
            }
            continue;
        }
        if (entry & 0x8000_0000) != 0 {
            let sub_base = ((entry >> 8) & 0x1f_ffff) as usize;
            let sub_bits = ((entry >> 4) & 15) as usize;
            entry = ll_tab[sub_base + ((bb >> ll_bits) as usize & ((1usize << sub_bits) - 1))];
            if entry < 0x2000_0000 {
                let nb = (entry & 15) as usize;
                if nb == 0 || bc < nb || op >= out_limit {
                    return false;
                }
                dst[op] = (entry >> 8) as u8;
                op += 1;
                bb >>= nb;
                bc -= nb;
                continue;
            }
        }
        let nb = (entry & 15) as usize;
        if nb == 0 || bc < nb {
            return false;
        }
        bb >>= nb;
        bc -= nb;
        if (entry & 0x4000_0000) != 0 {
            *in_pos = ip;
            *bitbuf = bb;
            *bitcnt = bc;
            *out_pos = op;
            return true;
        }

        let leb = ((entry >> 4) & 15) as usize;
        if bc < leb + 28 {
            refill(src, &mut ip, &mut bb, &mut bc);
        }
        if bc < leb {
            return false;
        }
        let mlen = (((entry >> 8) & 0x1f_ffff) as usize) + ((bb as usize) & ((1usize << leb) - 1));
        bb >>= leb;
        bc -= leb;

        let mut de = d_tab[(bb & d_mask) as usize];
        if (de & 0x8000_0000) != 0 {
            let sub_base = ((de >> 8) & 0x1f_ffff) as usize;
            let sub_bits = ((de >> 4) & 15) as usize;
            de = d_tab[sub_base + ((bb >> d_bits) as usize & ((1usize << sub_bits) - 1))];
        }
        let dnb = (de & 15) as usize;
        let deb = ((de >> 4) & 15) as usize;
        if dnb == 0 {
            return false;
        }
        if bc < dnb + deb {
            refill(src, &mut ip, &mut bb, &mut bc);
            if bc < dnb + deb {
                return false;
            }
        }
        bb >>= dnb;
        let dist = (((de >> 8) & 0x1f_ffff) as usize) + ((bb as usize) & ((1usize << deb) - 1));
        bb >>= deb;
        bc -= dnb + deb;

        if dist == 0 || dist > op || op + mlen > out_limit {
            return false;
        }
        if dist >= 8 && op + mlen + 8 <= dst.len() {
            let src_base = op - dist;
            let mut copied = 0usize;
            while copied < mlen {
                let w = load_u64_le(dst, src_base + copied);
                store_u64_le(dst, op + copied, w);
                copied += 8;
            }
        } else if dist == 1 {
            let b = dst[op - 1];
            dst[op..op + mlen].fill(b);
        } else {
            for k in 0..mlen {
                dst[op + k] = dst[op - dist + k];
            }
        }
        op += mlen;
    }
}

pub fn decompress(src: &[u8], dst: &mut [u8], out_limit: usize) -> Option<usize> {
    if out_limit > dst.len() {
        return None;
    }
    let (mut in_pos, mut out_pos, mut bitbuf, mut bitcnt) = (0usize, 0usize, 0u64, 0usize);
    let mut dyn_litlen = [0u32; 2048];
    let mut dyn_dist = [0u32; 1024];
    let mut pre_tab = [0u32; 128];

    let mut is_final = false;
    while !is_final {
        if bitcnt < 3 {
            refill(src, &mut in_pos, &mut bitbuf, &mut bitcnt);
        }
        if bitcnt < 3 {
            return None;
        }
        is_final = (bitbuf & 1) != 0;
        let btype = ((bitbuf >> 1) & 3) as usize;
        bitbuf >>= 3;
        bitcnt -= 3;

        match btype {
            0 => {
                let skip = bitcnt & 7;
                bitcnt -= skip;
                in_pos -= bitcnt >> 3;
                bitbuf = 0;
                bitcnt = 0;
                if in_pos + 4 > src.len() {
                    return None;
                }
                let blen = load_u16_le(src, in_pos);
                let nlen = load_u16_le(src, in_pos + 2);
                in_pos += 4;
                if !blen != nlen {
                    return None;
                }
                let n = blen as usize;
                if in_pos + n > src.len() || out_pos + n > out_limit {
                    return None;
                }
                dst[out_pos..out_pos + n].copy_from_slice(&src[in_pos..in_pos + n]);
                in_pos += n;
                out_pos += n;
            }
            1 => {
                if !decode_huffman_block(
                    src, &mut in_pos, &mut bitbuf, &mut bitcnt,
                    &TABLES.fixed_litlen, 9, &TABLES.fixed_dist, 5,
                    dst, &mut out_pos, out_limit,
                ) {
                    return None;
                }
            }
            2 => {
                if bitcnt < 14 {
                    refill(src, &mut in_pos, &mut bitbuf, &mut bitcnt);
                }
                if bitcnt < 14 {
                    return None;
                }
                let hlit = ((bitbuf & 31) as usize) + 257;
                let hdist = (((bitbuf >> 5) & 31) as usize) + 1;
                let hclen = (((bitbuf >> 10) & 15) as usize) + 4;
                bitbuf >>= 14;
                bitcnt -= 14;
                if hlit > 286 || hdist > 30 {
                    return None;
                }

                let mut pre_lens = [0u8; 19];
                for i in 0..hclen {
                    if bitcnt < 3 {
                        refill(src, &mut in_pos, &mut bitbuf, &mut bitcnt);
                    }
                    if bitcnt < 3 {
                        return None;
                    }
                    pre_lens[PRECODE_ORDER[i] as usize] = (bitbuf & 7) as u8;
                    bitbuf >>= 3;
                    bitcnt -= 3;
                }
                build_decode_table(&pre_lens, 7, true, &mut pre_tab)?;

                let mut lens = [0u8; 320];
                let total = hlit + hdist;
                let mut idx = 0usize;
                while idx < total {
                    if bitcnt < 15 {
                        refill(src, &mut in_pos, &mut bitbuf, &mut bitcnt);
                    }
                    let pe = pre_tab[(bitbuf & 127) as usize];
                    let pb = (pe & 15) as usize;
                    if pb == 0 || bitcnt < pb {
                        return None;
                    }
                    let sym = ((pe >> 8) & 0xff) as usize;
                    bitbuf >>= pb;
                    bitcnt -= pb;
                    match sym {
                        0..=15 => {
                            lens[idx] = sym as u8;
                            idx += 1;
                        }
                        16 => {
                            if idx == 0 || bitcnt < 2 {
                                return None;
                            }
                            let rep = 3 + ((bitbuf & 3) as usize);
                            bitbuf >>= 2;
                            bitcnt -= 2;
                            if idx + rep > total {
                                return None;
                            }
                            let prev = lens[idx - 1];
                            lens[idx..idx + rep].fill(prev);
                            idx += rep;
                        }
                        17 => {
                            if bitcnt < 3 {
                                return None;
                            }
                            let rep = 3 + ((bitbuf & 7) as usize);
                            bitbuf >>= 3;
                            bitcnt -= 3;
                            if idx + rep > total {
                                return None;
                            }
                            idx += rep;
                        }
                        _ => {
                            if bitcnt < 7 {
                                return None;
                            }
                            let rep = 11 + ((bitbuf & 127) as usize);
                            bitbuf >>= 7;
                            bitcnt -= 7;
                            if idx + rep > total {
                                return None;
                            }
                            idx += rep;
                        }
                    }
                }
                build_decode_table(&lens[..hlit], 10, true, &mut dyn_litlen)?;
                build_decode_table(&lens[hlit..total], 8, false, &mut dyn_dist)?;
                if !decode_huffman_block(
                    src, &mut in_pos, &mut bitbuf, &mut bitcnt,
                    &dyn_litlen, 10, &dyn_dist, 8,
                    dst, &mut out_pos, out_limit,
                ) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(out_pos)
}
