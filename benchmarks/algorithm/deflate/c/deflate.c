#include "deflate.h"
#include <string.h>

static inline uint16_t load_u16_le(const uint8_t *p) {
    uint16_t v;
    memcpy(&v, p, sizeof(v));
    return v;
}

static inline uint32_t load_u32_le(const uint8_t *p) {
    uint32_t v;
    memcpy(&v, p, sizeof(v));
    return v;
}

static inline uint64_t load_u64_le(const uint8_t *p) {
    uint64_t v;
    memcpy(&v, p, sizeof(v));
    return v;
}

static inline void store_u16_le(uint8_t *p, uint16_t v) { memcpy(p, &v, sizeof(v)); }
static inline void store_u64_le(uint8_t *p, uint64_t v) { memcpy(p, &v, sizeof(v)); }

static const uint16_t LEN_BASE[29] = {
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
    35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258
};
static const uint8_t LEN_EXTRA[29] = {
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
    3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0
};
static const uint16_t DIST_BASE[30] = {
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
    257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577
};
static const uint8_t DIST_EXTRA[30] = {
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
    7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13
};
static const uint8_t PRECODE_ORDER[19] = {
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15
};

static uint8_t g_tables_ready = 0;
static uint8_t g_len_slot[259];
static uint8_t g_dist_slot[512];
static uint8_t g_bitrev8[256];
static uint32_t g_crc_tab[256];
static uint32_t g_fixed_litlen[1536];
static uint32_t g_fixed_dist[512];

static inline uint16_t bitrev_n(uint16_t code, int n) {
    uint16_t r = (uint16_t)((g_bitrev8[code & 0xff] << 8) | g_bitrev8[(code >> 8) & 0xff]);
    return (uint16_t)(r >> (16 - n));
}

static int build_decode_table(const uint8_t *lens, int num_syms, int primary_bits,
                              uint32_t *tab, int tab_cap, int is_litlen) {
    int count[16] = {0};
    int max_len = 0;
    for (int s = 0; s < num_syms; s++) {
        int l = lens[s];
        if (l > 0) {
            if (l > 15) return -1;
            count[l]++;
            if (l > max_len) max_len = l;
        }
    }
    int primary_size = 1 << primary_bits;
    memset(tab, 0, (size_t)primary_size * sizeof(uint32_t));
    if (max_len == 0) return primary_size;

    int next_code[16];
    int code = 0;
    for (int b = 1; b <= 15; b++) {
        code = (code + count[b - 1]) << 1;
        next_code[b] = code;
    }
    if ((next_code[max_len] + count[max_len]) > (1 << max_len)) {
        return -1;
    }

    int sub_alloc = primary_size;
    for (int s = 0; s < num_syms; s++) {
        int l = lens[s];
        if (l == 0) continue;
        uint16_t rev = bitrev_n((uint16_t)next_code[l]++, l);
        uint32_t entry;
        if (is_litlen) {
            if (s < 256) {
                entry = ((uint32_t)s << 8) | (uint32_t)l;
            } else if (s == 256) {
                entry = (2u << 29) | (uint32_t)l;
            } else if (s <= 285) {
                int idx = s - 257;
                entry = (1u << 29) | ((uint32_t)LEN_BASE[idx] << 8) | ((uint32_t)LEN_EXTRA[idx] << 4) | (uint32_t)l;
            } else {
                continue;
            }
        } else {
            if (s >= 30) continue;
            entry = (1u << 29) | ((uint32_t)DIST_BASE[s] << 8) | ((uint32_t)DIST_EXTRA[s] << 4) | (uint32_t)l;
        }

        if (l <= primary_bits) {
            int step = 1 << l;
            for (int idx = rev; idx < primary_size; idx += step) {
                tab[idx] = entry;
            }
        } else {
            uint32_t p_idx = rev & (uint32_t)(primary_size - 1);
            uint32_t p_ent = tab[p_idx];
            int sub_base, sub_bits;
            if ((p_ent & 0x80000000u) == 0) {
                sub_bits = max_len - primary_bits;
                int sub_size = 1 << sub_bits;
                if (sub_alloc + sub_size > tab_cap) return -1;
                sub_base = sub_alloc;
                memset(tab + sub_base, 0, (size_t)sub_size * sizeof(uint32_t));
                sub_alloc += sub_size;
                tab[p_idx] = 0x80000000u | ((uint32_t)sub_base << 8) | ((uint32_t)sub_bits << 4) | (uint32_t)primary_bits;
            } else {
                sub_base = (int)((p_ent >> 8) & 0x1fffffu);
                sub_bits = (int)((p_ent >> 4) & 15u);
            }
            int sub_len = l - primary_bits;
            int step = 1 << sub_len;
            int sub_size = 1 << sub_bits;
            for (int idx = rev >> primary_bits; idx < sub_size; idx += step) {
                tab[sub_base + idx] = entry;
            }
        }
    }
    return sub_alloc;
}

static void init_tables(void) {
    if (g_tables_ready) return;
    for (int i = 0; i < 256; i++) {
        uint8_t r = 0;
        for (int b = 0; b < 8; b++) r = (uint8_t)((r << 1) | ((i >> b) & 1));
        g_bitrev8[i] = r;
        uint32_t c = (uint32_t)i;
        for (int k = 0; k < 8; k++) c = (c & 1u) ? (0xedb88320u ^ (c >> 1)) : (c >> 1);
        g_crc_tab[i] = c;
    }
    for (int slot = 0; slot < 28; slot++) {
        int n = 1 << LEN_EXTRA[slot];
        for (int j = 0; j < n; j++) g_len_slot[LEN_BASE[slot] + j] = (uint8_t)slot;
    }
    g_len_slot[258] = 28;
    for (int slot = 0; slot < 30; slot++) {
        int base = DIST_BASE[slot] - 1;
        int n = 1 << DIST_EXTRA[slot];
        if (slot < 16) {
            for (int j = 0; j < n; j++) g_dist_slot[base + j] = (uint8_t)slot;
        } else {
            int start = base >> 7;
            int end = (base + n - 1) >> 7;
            for (int k = start; k <= end; k++) g_dist_slot[256 + k] = (uint8_t)slot;
        }
    }
    uint8_t fixed_ll[288], fixed_d[32];
    for (int i = 0; i <= 143; i++) fixed_ll[i] = 8;
    for (int i = 144; i <= 255; i++) fixed_ll[i] = 9;
    for (int i = 256; i <= 279; i++) fixed_ll[i] = 7;
    for (int i = 280; i <= 287; i++) fixed_ll[i] = 8;
    for (int i = 0; i < 32; i++) fixed_d[i] = 5;
    build_decode_table(fixed_ll, 288, 9, g_fixed_litlen, 1536, 1);
    build_decode_table(fixed_d, 32, 5, g_fixed_dist, 512, 0);
    g_tables_ready = 1;
}

uint32_t deflate_crc32(const uint8_t *data, size_t len) {
    init_tables();
    uint32_t c = 0xffffffffu;
    for (size_t i = 0; i < len; i++) c = g_crc_tab[(c ^ data[i]) & 0xffu] ^ (c >> 8);
    return c ^ 0xffffffffu;
}

size_t deflate_bound(size_t src_len) {
    size_t blocks = src_len / DEFLATE_BLOCK_SIZE + 2;
    return src_len + blocks * 16 + 128;
}

static void build_huffman_codes(const uint32_t *freqs, int num_syms, int max_bits,
                                uint8_t *lens, uint16_t *codes) {
    memset(lens, 0, (size_t)num_syms);
    memset(codes, 0, (size_t)num_syms * sizeof(uint16_t));
    uint16_t syms[288];
    int active = 0;
    for (int s = 0; s < num_syms; s++) {
        if (freqs[s] > 0) syms[active++] = (uint16_t)s;
    }
    if (active == 0) return;
    if (active == 1) {
        int s0 = syms[0];
        int s1 = (s0 == 0) ? 1 : 0;
        lens[s0] = 1;
        lens[s1] = 1;
        codes[0] = 0;
        codes[s0 > s1 ? s0 : s1] = 1;
        return;
    }

    // Shell sort ascending by (freq, sym) for <= 288 elements
    for (int gap = active >> 1; gap > 0; gap >>= 1) {
        for (int i = gap; i < active; i++) {
            uint16_t cur = syms[i];
            uint32_t cf = freqs[cur];
            int j = i;
            while (j >= gap) {
                uint16_t prev = syms[j - gap];
                uint32_t pf = freqs[prev];
                if (pf < cf || (pf == cf && prev < cur)) break;
                syms[j] = prev;
                j -= gap;
            }
            syms[j] = cur;
        }
    }

    uint64_t weight[576];
    uint16_t parent[576];
    uint8_t depth[576];
    for (int i = 0; i < active; i++) weight[i] = freqs[syms[i]];

    int leaf_i = 0, node_i = active;
    for (int k = 0; k < active - 1; k++) {
        int a, b;
        if (leaf_i < active && (node_i >= active + k || weight[leaf_i] <= weight[node_i])) a = leaf_i++;
        else a = node_i++;
        if (leaf_i < active && (node_i >= active + k || weight[leaf_i] <= weight[node_i])) b = leaf_i++;
        else b = node_i++;
        int internal = active + k;
        weight[internal] = weight[a] + weight[b];
        parent[a] = (uint16_t)internal;
        parent[b] = (uint16_t)internal;
    }

    int root = 2 * active - 2;
    depth[root] = 0;
    for (int node = root - 1; node >= 0; node--) {
        depth[node] = (uint8_t)(depth[parent[node]] + 1);
    }

    int bl_count[16] = {0};
    int overflow = 0;
    for (int i = 0; i < active; i++) {
        int d = depth[i];
        if (d > max_bits) {
            d = max_bits;
            overflow++;
        }
        bl_count[d]++;
    }

    if (overflow > 0) {
        int kraft = 0;
        for (int b = 1; b <= max_bits; b++) kraft += bl_count[b] << (max_bits - b);
        int target = 1 << max_bits;
        while (kraft > target) {
            int b = max_bits - 1;
            while (bl_count[b] == 0) b--;
            bl_count[b]--;
            bl_count[b + 1] += 2;
            bl_count[max_bits]--;
            kraft--;
        }
    }

    int idx = active;
    for (int b = 1; b <= max_bits; b++) {
        int cnt = bl_count[b];
        while (cnt-- > 0) {
            lens[syms[--idx]] = (uint8_t)b;
        }
    }

    int next_code[16];
    int code = 0;
    bl_count[0] = 0;
    for (int b = 1; b <= max_bits; b++) {
        code = (code + bl_count[b - 1]) << 1;
        next_code[b] = code;
    }
    for (int s = 0; s < num_syms; s++) {
        int l = lens[s];
        if (l > 0) codes[s] = bitrev_n((uint16_t)next_code[l]++, l);
    }
}

typedef struct {
    uint8_t *out;
    size_t pos;
    uint64_t bitbuf;
    int bitcnt;
} BitWriter;

static inline void bw_put(BitWriter *bw, uint64_t val, int nbits) {
    bw->bitbuf |= val << bw->bitcnt;
    bw->bitcnt += nbits;
    store_u64_le(bw->out + bw->pos, bw->bitbuf);
    int bytes = bw->bitcnt >> 3;
    bw->pos += (size_t)bytes;
    bw->bitbuf >>= (bytes << 3);
    bw->bitcnt &= 7;
}

static inline void bw_align_byte(BitWriter *bw) {
    if (bw->bitcnt > 0) {
        bw->out[bw->pos++] = (uint8_t)bw->bitbuf;
        bw->bitbuf = 0;
        bw->bitcnt = 0;
    }
}

static void emit_block(BitWriter *bw, const uint8_t *block_raw, size_t block_len,
                       const uint32_t *tokens, size_t num_tokens,
                       uint32_t *freq_ll, uint32_t *freq_d, int is_final) {
    freq_ll[256] = 1;
    uint8_t ll_lens[288], d_lens[32];
    uint16_t ll_codes[288], d_codes[32];
    build_huffman_codes(freq_ll, 286, 15, ll_lens, ll_codes);

    int has_dist = 0;
    for (int i = 0; i < 30; i++) if (freq_d[i] > 0) { has_dist = 1; break; }
    if (!has_dist) {
        memset(d_lens, 0, sizeof(d_lens));
        memset(d_codes, 0, sizeof(d_codes));
        d_lens[0] = 1; d_lens[1] = 1;
        d_codes[0] = 0; d_codes[1] = 1;
    } else {
        build_huffman_codes(freq_d, 30, 15, d_lens, d_codes);
    }

    int hlit = 286;
    while (hlit > 257 && ll_lens[hlit - 1] == 0) hlit--;
    int hdist = 30;
    while (hdist > 1 && d_lens[hdist - 1] == 0) hdist--;

    uint8_t combined[320];
    memcpy(combined, ll_lens, (size_t)hlit);
    memcpy(combined + hlit, d_lens, (size_t)hdist);
    int total_lens = hlit + hdist;

    uint8_t rle_sym[320], rle_extra[320], rle_ebits[320];
    uint32_t pre_freq[19] = {0};
    int rle_cnt = 0;
    for (int i = 0; i < total_lens; ) {
        uint8_t len = combined[i];
        int j = i + 1;
        while (j < total_lens && combined[j] == len) j++;
        int run = j - i;
        i = j;
        if (len == 0) {
            while (run >= 11) {
                int n = run > 138 ? 138 : run;
                rle_sym[rle_cnt] = 18; rle_extra[rle_cnt] = (uint8_t)(n - 11); rle_ebits[rle_cnt] = 7;
                pre_freq[18]++; rle_cnt++; run -= n;
            }
            if (run >= 3) {
                rle_sym[rle_cnt] = 17; rle_extra[rle_cnt] = (uint8_t)(run - 3); rle_ebits[rle_cnt] = 3;
                pre_freq[17]++; rle_cnt++; run = 0;
            }
            while (run-- > 0) {
                rle_sym[rle_cnt] = 0; rle_extra[rle_cnt] = 0; rle_ebits[rle_cnt] = 0;
                pre_freq[0]++; rle_cnt++;
            }
        } else {
            rle_sym[rle_cnt] = len; rle_extra[rle_cnt] = 0; rle_ebits[rle_cnt] = 0;
            pre_freq[len]++; rle_cnt++; run--;
            while (run >= 3) {
                int n = run > 6 ? 6 : run;
                rle_sym[rle_cnt] = 16; rle_extra[rle_cnt] = (uint8_t)(n - 3); rle_ebits[rle_cnt] = 2;
                pre_freq[16]++; rle_cnt++; run -= n;
            }
            while (run-- > 0) {
                rle_sym[rle_cnt] = len; rle_extra[rle_cnt] = 0; rle_ebits[rle_cnt] = 0;
                pre_freq[len]++; rle_cnt++;
            }
        }
    }

    uint8_t pre_lens[19];
    uint16_t pre_codes[19];
    build_huffman_codes(pre_freq, 19, 7, pre_lens, pre_codes);
    int hclen = 19;
    while (hclen > 4 && pre_lens[PRECODE_ORDER[hclen - 1]] == 0) hclen--;

    // Estimate dynamic bit cost vs stored block cost
    uint64_t dyn_bits = 3 + 5 + 5 + 4 + (uint64_t)hclen * 3;
    for (int k = 0; k < rle_cnt; k++) dyn_bits += pre_lens[rle_sym[k]] + rle_ebits[k];
    for (int s = 0; s < 286; s++) {
        if (freq_ll[s] > 0) {
            int eb = (s >= 257) ? LEN_EXTRA[s - 257] : 0;
            dyn_bits += (uint64_t)freq_ll[s] * (uint64_t)(ll_lens[s] + eb);
        }
    }
    for (int s = 0; s < 30; s++) {
        if (freq_d[s] > 0) dyn_bits += (uint64_t)freq_d[s] * (uint64_t)(d_lens[s] + DIST_EXTRA[s]);
    }
    uint64_t pad_to_byte = (8 - ((bw->bitcnt + 3) & 7)) & 7;
    uint64_t stored_bits = 3 + pad_to_byte + 32 + (uint64_t)block_len * 8;

    if (block_len <= 65535 && stored_bits <= dyn_bits) {
        bw_put(bw, (uint64_t)(is_final ? 1 : 0), 3);
        bw_align_byte(bw);
        uint16_t len16 = (uint16_t)block_len;
        store_u16_le(bw->out + bw->pos, len16);
        store_u16_le(bw->out + bw->pos + 2, (uint16_t)~len16);
        bw->pos += 4;
        if (block_len > 0) memcpy(bw->out + bw->pos, block_raw, block_len);
        bw->pos += block_len;
        return;
    }

    bw_put(bw, (uint64_t)((is_final ? 1 : 0) | (2 << 1)), 3);
    bw_put(bw, (uint64_t)((hlit - 257) | ((hdist - 1) << 5) | ((hclen - 4) << 10)), 14);
    for (int i = 0; i < hclen; i++) bw_put(bw, pre_lens[PRECODE_ORDER[i]], 3);
    for (int k = 0; k < rle_cnt; k++) {
        uint8_t sym = rle_sym[k];
        int nl = pre_lens[sym];
        bw_put(bw, (uint64_t)pre_codes[sym] | ((uint64_t)rle_extra[k] << nl), nl + rle_ebits[k]);
    }

    for (size_t i = 0; i < num_tokens; i++) {
        uint32_t tok = tokens[i];
        if ((tok & 0x80000000u) == 0) {
            bw_put(bw, ll_codes[tok], ll_lens[tok]);
        } else {
            uint32_t mlen = (tok >> 16) & 0x1ffu;
            uint32_t dist = tok & 0xffffu;
            int lslot = g_len_slot[mlen];
            int lsym = 257 + lslot;
            int leb = LEN_EXTRA[lslot];
            uint32_t lex = mlen - LEN_BASE[lslot];
            uint32_t dm1 = dist - 1;
            int dslot = dm1 < 256 ? g_dist_slot[dm1] : g_dist_slot[256 + (dm1 >> 7)];
            int deb = DIST_EXTRA[dslot];
            uint32_t dex = dist - DIST_BASE[dslot];

            int n1 = ll_lens[lsym];
            int n2 = n1 + leb;
            int n3 = n2 + d_lens[dslot];
            uint64_t packed = (uint64_t)ll_codes[lsym]
                            | ((uint64_t)lex << n1)
                            | ((uint64_t)d_codes[dslot] << n2)
                            | ((uint64_t)dex << n3);
            bw_put(bw, packed, n3 + deb);
        }
    }
    bw_put(bw, ll_codes[256], ll_lens[256]);
}

static inline uint32_t hash4(uint32_t v) {
    return (v * 0x1e35a7bdu) >> (32 - DEFLATE_HASH_BITS);
}

static inline size_t extend_match(const uint8_t *a, const uint8_t *b, size_t len, size_t max_len) {
    while (len + 8 <= max_len) {
        uint64_t diff = load_u64_le(a + len) ^ load_u64_le(b + len);
        if (diff != 0) return len + (size_t)(__builtin_ctzll(diff) >> 3);
        len += 8;
    }
    while (len < max_len && a[len] == b[len]) len++;
    return len;
}

size_t deflate_compress_fast(const uint8_t *restrict src, size_t src_len,
                             uint8_t *restrict dst, size_t dst_cap,
                             DeflateScratch *restrict scratch) {
    init_tables();
    if (dst_cap < deflate_bound(src_len)) return 0;
    BitWriter bw = { .out = dst, .pos = 0, .bitbuf = 0, .bitcnt = 0 };
    if (src_len == 0) {
        bw_put(&bw, 1u | (1u << 1), 3); // final fixed empty block (EOB = 0000000)
        bw_put(&bw, 0, 7);
        bw_align_byte(&bw);
        return bw.pos;
    }

    for (int i = 0; i < DEFLATE_HASH_SIZE; i++) scratch->head[i] = -1;
    uint32_t freq_ll[288] = {0}, freq_d[32] = {0};
    size_t block_start = 0, tok_cnt = 0, pos = 0;

    while (pos < src_len) {
        if (pos - block_start >= DEFLATE_BLOCK_SIZE || tok_cnt >= DEFLATE_BLOCK_SIZE) {
            emit_block(&bw, src + block_start, pos - block_start, scratch->tokens, tok_cnt, freq_ll, freq_d, 0);
            memset(freq_ll, 0, sizeof(freq_ll));
            memset(freq_d, 0, sizeof(freq_d));
            block_start = pos;
            tok_cnt = 0;
        }
        if (pos + 4 <= src_len) {
            uint32_t v = load_u32_le(src + pos);
            uint32_t h = hash4(v);
            int16_t ref_low = scratch->head[h];
            scratch->head[h] = (int16_t)(pos & 0x7fff);
            if (ref_low >= 0) {
                size_t cand = (pos & ~(size_t)0x7fff) | (size_t)(uint16_t)ref_low;
                if (cand >= pos) {
                    if (cand >= 0x8000 && pos >= 0x8000) cand -= 0x8000;
                    else cand = pos;
                }
                size_t dist = pos - cand;
                if (dist >= 1 && dist <= DEFLATE_WINDOW_SIZE && load_u32_le(src + cand) == v) {
                    size_t max_l = src_len - pos;
                    if (max_l > 258) max_l = 258;
                    size_t mlen = extend_match(src + pos, src + cand, 4, max_l);
                    scratch->tokens[tok_cnt++] = 0x80000000u | ((uint32_t)mlen << 16) | (uint32_t)dist;
                    freq_ll[257 + g_len_slot[mlen]]++;
                    uint32_t dm1 = (uint32_t)dist - 1;
                    freq_d[dm1 < 256 ? g_dist_slot[dm1] : g_dist_slot[256 + (dm1 >> 7)]]++;
                    if (pos + mlen + 4 <= src_len) {
                        size_t mid = pos + (mlen >> 1);
                        scratch->head[hash4(load_u32_le(src + mid))] = (int16_t)(mid & 0x7fff);
                    }
                    pos += mlen;
                    continue;
                }
            }
        }
        uint8_t lit = src[pos++];
        scratch->tokens[tok_cnt++] = lit;
        freq_ll[lit]++;
    }

    emit_block(&bw, src + block_start, pos - block_start, scratch->tokens, tok_cnt, freq_ll, freq_d, 1);
    bw_align_byte(&bw);
    return bw.pos;
}

static inline void find_chain_match(const uint8_t *src, size_t src_len, size_t pos,
                                    int16_t head_entry, const uint16_t *prev,
                                    size_t prev_len, size_t max_chain, size_t nice_len,
                                    size_t *out_len, size_t *out_dist) {
    size_t best_len = prev_len < 3 ? 3 : prev_len;
    size_t best_dist = 0;
    size_t max_l = src_len - pos;
    if (max_l > 258) max_l = 258;
    if (max_l < 4 || best_len >= max_l || head_entry < 0) {
        *out_len = 0;
        *out_dist = 0;
        return;
    }

    size_t limit = pos > DEFLATE_WINDOW_SIZE ? pos - DEFLATE_WINDOW_SIZE : 0;
    size_t cand = (pos & ~(size_t)0x7fff) | (size_t)(uint16_t)head_entry;
    if (cand >= pos) {
        if (cand < 0x8000) { *out_len = 0; *out_dist = 0; return; }
        cand -= 0x8000;
    }

    uint16_t best_end = load_u16_le(src + pos + best_len - 1);
    uint32_t head4 = load_u32_le(src + pos);

    for (size_t step = 0; step < max_chain && cand >= limit; step++) {
        if (load_u16_le(src + cand + best_len - 1) == best_end && load_u32_le(src + cand) == head4) {
            size_t mlen = extend_match(src + pos, src + cand, 4, max_l);
            if (mlen > best_len) {
                best_len = mlen;
                best_dist = pos - cand;
                if (best_len >= nice_len || best_len == max_l) break;
                best_end = load_u16_le(src + pos + best_len - 1);
            }
        }
        uint16_t next_low = prev[cand & 0x7fff];
        if (next_low == 0xffffu) break;
        size_t prev_cand = (cand & ~(size_t)0x7fff) | (size_t)next_low;
        if (prev_cand >= cand) {
            if (prev_cand < 0x8000) break;
            prev_cand -= 0x8000;
        }
        if (prev_cand == cand) break;
        cand = prev_cand;
    }

    *out_len = best_dist > 0 ? best_len : 0;
    *out_dist = best_dist;
}

size_t deflate_compress_default(const uint8_t *restrict src, size_t src_len,
                                uint8_t *restrict dst, size_t dst_cap,
                                DeflateScratch *restrict scratch) {
    init_tables();
    if (dst_cap < deflate_bound(src_len)) return 0;
    BitWriter bw = { .out = dst, .pos = 0, .bitbuf = 0, .bitcnt = 0 };
    if (src_len == 0) {
        bw_put(&bw, 1u | (1u << 1), 3);
        bw_put(&bw, 0, 7);
        bw_align_byte(&bw);
        return bw.pos;
    }

    for (int i = 0; i < DEFLATE_HASH_SIZE; i++) scratch->head[i] = -1;
    memset(scratch->prev, 0xff, sizeof(scratch->prev));
    uint32_t freq_ll[288] = {0}, freq_d[32] = {0};
    size_t block_start = 0, tok_cnt = 0, pos = 0;

    while (pos < src_len) {
        if (pos - block_start >= DEFLATE_BLOCK_SIZE || tok_cnt >= DEFLATE_BLOCK_SIZE) {
            emit_block(&bw, src + block_start, pos - block_start, scratch->tokens, tok_cnt, freq_ll, freq_d, 0);
            memset(freq_ll, 0, sizeof(freq_ll));
            memset(freq_d, 0, sizeof(freq_d));
            block_start = pos;
            tok_cnt = 0;
        }

        size_t mlen = 0, mdist = 0;
        if (pos + 4 <= src_len) {
            uint32_t h = hash4(load_u32_le(src + pos));
            int16_t prev_head = scratch->head[h];
            scratch->prev[pos & 0x7fff] = prev_head < 0 ? 0xffffu : (uint16_t)prev_head;
            scratch->head[h] = (int16_t)(pos & 0x7fff);
            find_chain_match(src, src_len, pos, prev_head, scratch->prev, 3, 24, 64, &mlen, &mdist);
        }

        if (mlen >= 4) {
            // 1-step lazy match check when match < good_len (32)
            if (mlen < 32 && pos + 5 <= src_len) {
                uint32_t h2 = hash4(load_u32_le(src + pos + 1));
                int16_t prev_head2 = scratch->head[h2];
                size_t next_len = 0, next_dist = 0;
                find_chain_match(src, src_len, pos + 1, prev_head2, scratch->prev, mlen, 12, 64, &next_len, &next_dist);
                if (next_len > mlen + 1) {
                    uint8_t lit = src[pos++];
                    scratch->tokens[tok_cnt++] = lit;
                    freq_ll[lit]++;
                    scratch->prev[pos & 0x7fff] = prev_head2 < 0 ? 0xffffu : (uint16_t)prev_head2;
                    scratch->head[h2] = (int16_t)(pos & 0x7fff);
                    mlen = next_len;
                    mdist = next_dist;
                }
            }

            scratch->tokens[tok_cnt++] = 0x80000000u | ((uint32_t)mlen << 16) | (uint32_t)mdist;
            freq_ll[257 + g_len_slot[mlen]]++;
            uint32_t dm1 = (uint32_t)mdist - 1;
            freq_d[dm1 < 256 ? g_dist_slot[dm1] : g_dist_slot[256 + (dm1 >> 7)]]++;

            size_t end_ins = pos + mlen;
            pos++;
            while (pos < end_ins) {
                if (pos + 4 <= src_len) {
                    uint32_t hk = hash4(load_u32_le(src + pos));
                    int16_t ph = scratch->head[hk];
                    scratch->prev[pos & 0x7fff] = ph < 0 ? 0xffffu : (uint16_t)ph;
                    scratch->head[hk] = (int16_t)(pos & 0x7fff);
                }
                pos++;
            }
            continue;
        }

        uint8_t lit = src[pos++];
        scratch->tokens[tok_cnt++] = lit;
        freq_ll[lit]++;
    }

    emit_block(&bw, src + block_start, pos - block_start, scratch->tokens, tok_cnt, freq_ll, freq_d, 1);
    bw_align_byte(&bw);
    return bw.pos;
}

static inline void copy_match_bytes(uint8_t *dst, size_t out_pos, size_t dist, size_t mlen, size_t dst_cap) {
    uint8_t *p = dst + out_pos;
    const uint8_t *s = p - dist;
    if (dist >= 8 && out_pos + mlen + 8 <= dst_cap) {
        size_t copied = 0;
        do {
            uint64_t w;
            memcpy(&w, s + copied, 8);
            memcpy(p + copied, &w, 8);
            copied += 8;
        } while (copied < mlen);
    } else if (dist == 1) {
        memset(p, *s, mlen);
    } else {
        for (size_t i = 0; i < mlen; i++) p[i] = s[i];
    }
}

ptrdiff_t deflate_decompress(const uint8_t *restrict src, size_t src_len,
                             uint8_t *restrict dst, size_t dst_cap) {
    init_tables();
    size_t in_pos = 0, out_pos = 0;
    uint64_t bitbuf = 0;
    int bitcnt = 0;

    #define REFILL() do { \
        if (bitcnt < 56) { \
            if (in_pos + 8 <= src_len) { \
                bitbuf |= load_u64_le(src + in_pos) << bitcnt; \
                int adv = (63 - bitcnt) >> 3; \
                in_pos += (size_t)adv; \
                bitcnt |= 56; \
            } else { \
                while (bitcnt <= 56 && in_pos < src_len) { \
                    bitbuf |= (uint64_t)src[in_pos++] << bitcnt; \
                    bitcnt += 8; \
                } \
            } \
        } \
    } while (0)

    uint32_t dyn_litlen[2048], dyn_dist[1024], pre_tab[128];

    int is_final = 0;
    while (!is_final) {
        if (bitcnt < 3) REFILL();
        if (bitcnt < 3) return -1;
        is_final = (int)(bitbuf & 1u);
        int btype = (int)((bitbuf >> 1) & 3u);
        bitbuf >>= 3;
        bitcnt -= 3;

        if (btype == 0) {
            int skip = bitcnt & 7;
            bitbuf >>= skip;
            bitcnt -= skip;
            size_t rewind = (size_t)(bitcnt >> 3);
            in_pos -= rewind;
            bitbuf = 0;
            bitcnt = 0;
            if (in_pos + 4 > src_len) return -1;
            uint16_t blen = load_u16_le(src + in_pos);
            uint16_t nlen = load_u16_le(src + in_pos + 2);
            in_pos += 4;
            if ((uint16_t)~blen != nlen) return -1;
            if (in_pos + blen > src_len || out_pos + blen > dst_cap) return -1;
            if (blen > 0) memcpy(dst + out_pos, src + in_pos, blen);
            in_pos += blen;
            out_pos += blen;
            continue;
        }

        const uint32_t *ll_tab;
        const uint32_t *d_tab;
        int ll_bits, d_bits;

        if (btype == 1) {
            ll_tab = g_fixed_litlen;
            d_tab = g_fixed_dist;
            ll_bits = 9;
            d_bits = 5;
        } else if (btype == 2) {
            if (bitcnt < 14) REFILL();
            if (bitcnt < 14) return -1;
            int hlit = (int)(bitbuf & 31u) + 257;
            int hdist = (int)((bitbuf >> 5) & 31u) + 1;
            int hclen = (int)((bitbuf >> 10) & 15u) + 4;
            bitbuf >>= 14;
            bitcnt -= 14;
            if (hlit > 286 || hdist > 30) return -1;

            uint8_t pre_lens[19] = {0};
            for (int i = 0; i < hclen; i++) {
                if (bitcnt < 3) REFILL();
                if (bitcnt < 3) return -1;
                pre_lens[PRECODE_ORDER[i]] = (uint8_t)(bitbuf & 7u);
                bitbuf >>= 3;
                bitcnt -= 3;
            }
            if (build_decode_table(pre_lens, 19, 7, pre_tab, 128, 1) < 0) return -1;

            uint8_t lens[320] = {0};
            int total = hlit + hdist;
            int idx = 0;
            while (idx < total) {
                if (bitcnt < 15) REFILL();
                uint32_t pe = pre_tab[bitbuf & 127u];
                int pb = (int)(pe & 15u);
                if (pb == 0 || bitcnt < pb) return -1;
                int sym = (int)((pe >> 8) & 0xffu);
                bitbuf >>= pb;
                bitcnt -= pb;
                if (sym < 16) {
                    lens[idx++] = (uint8_t)sym;
                } else if (sym == 16) {
                    if (idx == 0 || bitcnt < 2) return -1;
                    int rep = 3 + (int)(bitbuf & 3u);
                    bitbuf >>= 2; bitcnt -= 2;
                    if (idx + rep > total) return -1;
                    uint8_t prev = lens[idx - 1];
                    while (rep-- > 0) lens[idx++] = prev;
                } else if (sym == 17) {
                    if (bitcnt < 3) return -1;
                    int rep = 3 + (int)(bitbuf & 7u);
                    bitbuf >>= 3; bitcnt -= 3;
                    if (idx + rep > total) return -1;
                    while (rep-- > 0) lens[idx++] = 0;
                } else {
                    if (bitcnt < 7) return -1;
                    int rep = 11 + (int)(bitbuf & 127u);
                    bitbuf >>= 7; bitcnt -= 7;
                    if (idx + rep > total) return -1;
                    while (rep-- > 0) lens[idx++] = 0;
                }
            }
            ll_bits = 10;
            d_bits = 8;
            if (build_decode_table(lens, hlit, ll_bits, dyn_litlen, 2048, 1) < 0) return -1;
            if (build_decode_table(lens + hlit, hdist, d_bits, dyn_dist, 1024, 0) < 0) return -1;
            ll_tab = dyn_litlen;
            d_tab = dyn_dist;
        } else {
            return -1;
        }

        uint32_t ll_mask = (1u << ll_bits) - 1u;
        uint32_t d_mask = (1u << d_bits) - 1u;

        for (;;) {
            if (bitcnt < 30) REFILL();
            uint32_t entry = ll_tab[bitbuf & ll_mask];
            if (entry < 0x20000000u) {
                int nb = (int)(entry & 15u);
                if (nb == 0 || bitcnt < nb || out_pos >= dst_cap) return -1;
                dst[out_pos++] = (uint8_t)(entry >> 8);
                bitbuf >>= nb;
                bitcnt -= nb;
                // Decode a second literal back-to-back if available without re-checking refill
                entry = ll_tab[bitbuf & ll_mask];
                if (entry > 0 && entry < 0x20000000u) {
                    nb = (int)(entry & 15u);
                    if (bitcnt >= nb && out_pos < dst_cap) {
                        dst[out_pos++] = (uint8_t)(entry >> 8);
                        bitbuf >>= nb;
                        bitcnt -= nb;
                    }
                }
                continue;
            }
            if ((entry & 0x80000000u) != 0) {
                uint32_t sub_base = (entry >> 8) & 0x1fffffu;
                uint32_t sub_bits = (entry >> 4) & 15u;
                entry = ll_tab[sub_base + ((bitbuf >> ll_bits) & ((1u << sub_bits) - 1u))];
                if (entry < 0x20000000u) {
                    int nb = (int)(entry & 15u);
                    if (nb == 0 || bitcnt < nb || out_pos >= dst_cap) return -1;
                    dst[out_pos++] = (uint8_t)(entry >> 8);
                    bitbuf >>= nb;
                    bitcnt -= nb;
                    continue;
                }
            }
            int nb = (int)(entry & 15u);
            if (nb == 0 || bitcnt < nb) return -1;
            bitbuf >>= nb;
            bitcnt -= nb;
            if ((entry & 0x40000000u) != 0) {
                break; // EOB
            }
            int leb = (int)((entry >> 4) & 15u);
            if (bitcnt < leb + 28) REFILL();
            if (bitcnt < leb) return -1;
            size_t mlen = (size_t)((entry >> 8) & 0x1fffffu) + (size_t)(bitbuf & ((1u << leb) - 1u));
            bitbuf >>= leb;
            bitcnt -= leb;

            uint32_t de = d_tab[bitbuf & d_mask];
            if ((de & 0x80000000u) != 0) {
                uint32_t sub_base = (de >> 8) & 0x1fffffu;
                uint32_t sub_bits = (de >> 4) & 15u;
                de = d_tab[sub_base + ((bitbuf >> d_bits) & ((1u << sub_bits) - 1u))];
            }
            int dnb = (int)(de & 15u);
            int deb = (int)((de >> 4) & 15u);
            if (dnb == 0 || bitcnt < dnb + deb) {
                REFILL();
                if (bitcnt < dnb + deb) return -1;
            }
            bitbuf >>= dnb;
            size_t dist = (size_t)((de >> 8) & 0x1fffffu) + (size_t)(bitbuf & ((1u << deb) - 1u));
            bitbuf >>= deb;
            bitcnt -= dnb + deb;

            if (dist == 0 || dist > out_pos || out_pos + mlen > dst_cap) return -1;
            copy_match_bytes(dst, out_pos, dist, mlen, dst_cap);
            out_pos += mlen;
        }
    }

    #undef REFILL
    return (ptrdiff_t)out_pos;
}
