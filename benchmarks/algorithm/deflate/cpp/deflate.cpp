#include "deflate.hpp"
#include <algorithm>
#include <bit>
#include <cstring>

namespace tzbench::deflate {
namespace {

inline uint16_t load_u16_le(const uint8_t *p) noexcept {
    uint16_t v;
    std::memcpy(&v, p, sizeof(v));
    return v;
}

inline uint32_t load_u32_le(const uint8_t *p) noexcept {
    uint32_t v;
    std::memcpy(&v, p, sizeof(v));
    return v;
}

inline uint64_t load_u64_le(const uint8_t *p) noexcept {
    uint64_t v;
    std::memcpy(&v, p, sizeof(v));
    return v;
}

inline void store_u16_le(uint8_t *p, uint16_t v) noexcept { std::memcpy(p, &v, sizeof(v)); }
inline void store_u64_le(uint8_t *p, uint64_t v) noexcept { std::memcpy(p, &v, sizeof(v)); }

inline constexpr std::array<uint16_t, 29> kLenBase = {
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
    35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258
};
inline constexpr std::array<uint8_t, 29> kLenExtra = {
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
    3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0
};
inline constexpr std::array<uint16_t, 30> kDistBase = {
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
    257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577
};
inline constexpr std::array<uint8_t, 30> kDistExtra = {
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
    7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13
};
inline constexpr std::array<uint8_t, 19> kPrecodeOrder = {
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15
};

struct StaticTables {
    std::array<uint8_t, 256> bitrev8{};
    std::array<uint8_t, 259> len_slot{};
    std::array<uint8_t, 512> dist_slot{};
    std::array<uint32_t, 256> crc_tab{};
    std::array<uint32_t, 1536> fixed_litlen{};
    std::array<uint32_t, 512> fixed_dist{};
};

constexpr uint16_t bitrev_n_constexpr(const std::array<uint8_t, 256> &rev8, uint16_t code, int n) noexcept {
    uint16_t r = static_cast<uint16_t>((uint16_t(rev8[code & 0xff]) << 8) | rev8[(code >> 8) & 0xff]);
    return static_cast<uint16_t>(r >> (16 - n));
}

constexpr int build_decode_table(std::span<const uint8_t> lens, int primary_bits,
                                 std::span<uint32_t> tab, bool is_litlen,
                                 const std::array<uint8_t, 256> &rev8) noexcept {
    std::array<int, 16> count{};
    int max_len = 0;
    for (size_t s = 0; s < lens.size(); s++) {
        int l = lens[s];
        if (l > 0) {
            if (l > 15) return -1;
            count[l]++;
            if (l > max_len) max_len = l;
        }
    }
    int primary_size = 1 << primary_bits;
    for (int i = 0; i < primary_size; i++) tab[i] = 0;
    if (max_len == 0) return primary_size;

    std::array<int, 16> next_code{};
    int code = 0;
    for (int b = 1; b <= 15; b++) {
        code = (code + count[b - 1]) << 1;
        next_code[b] = code;
    }
    if ((next_code[max_len] + count[max_len]) > (1 << max_len)) return -1;

    int sub_alloc = primary_size;
    for (size_t s = 0; s < lens.size(); s++) {
        int l = lens[s];
        if (l == 0) continue;
        uint16_t rev = bitrev_n_constexpr(rev8, static_cast<uint16_t>(next_code[l]++), l);
        uint32_t entry = 0;
        if (is_litlen) {
            if (s < 256) entry = (static_cast<uint32_t>(s) << 8) | static_cast<uint32_t>(l);
            else if (s == 256) entry = (2u << 29) | static_cast<uint32_t>(l);
            else if (s <= 285) {
                size_t idx = s - 257;
                entry = (1u << 29) | (uint32_t(kLenBase[idx]) << 8) | (uint32_t(kLenExtra[idx]) << 4) | uint32_t(l);
            } else continue;
        } else {
            if (s >= 30) continue;
            entry = (1u << 29) | (uint32_t(kDistBase[s]) << 8) | (uint32_t(kDistExtra[s]) << 4) | uint32_t(l);
        }

        if (l <= primary_bits) {
            int step = 1 << l;
            for (int idx = rev; idx < primary_size; idx += step) tab[idx] = entry;
        } else {
            uint32_t p_idx = rev & uint32_t(primary_size - 1);
            uint32_t p_ent = tab[p_idx];
            int sub_base = 0, sub_bits = 0;
            if ((p_ent & 0x80000000u) == 0) {
                sub_bits = max_len - primary_bits;
                int sub_size = 1 << sub_bits;
                if (sub_alloc + sub_size > static_cast<int>(tab.size())) return -1;
                sub_base = sub_alloc;
                for (int i = 0; i < sub_size; i++) tab[sub_base + i] = 0;
                sub_alloc += sub_size;
                tab[p_idx] = 0x80000000u | (uint32_t(sub_base) << 8) | (uint32_t(sub_bits) << 4) | uint32_t(primary_bits);
            } else {
                sub_base = int((p_ent >> 8) & 0x1fffffu);
                sub_bits = int((p_ent >> 4) & 15u);
            }
            int sub_len = l - primary_bits;
            int step = 1 << sub_len;
            int sub_size = 1 << sub_bits;
            for (int idx = rev >> primary_bits; idx < sub_size; idx += step) tab[sub_base + idx] = entry;
        }
    }
    return sub_alloc;
}

consteval StaticTables make_static_tables() {
    StaticTables t{};
    for (int i = 0; i < 256; i++) {
        uint8_t r = 0;
        for (int b = 0; b < 8; b++) r = uint8_t((r << 1) | ((i >> b) & 1));
        t.bitrev8[i] = r;
        uint32_t c = uint32_t(i);
        for (int k = 0; k < 8; k++) c = (c & 1u) ? (0xedb88320u ^ (c >> 1)) : (c >> 1);
        t.crc_tab[i] = c;
    }
    for (int slot = 0; slot < 28; slot++) {
        int n = 1 << kLenExtra[slot];
        for (int j = 0; j < n; j++) t.len_slot[kLenBase[slot] + j] = uint8_t(slot);
    }
    t.len_slot[258] = 28;
    for (int slot = 0; slot < 30; slot++) {
        int base = kDistBase[slot] - 1;
        int n = 1 << kDistExtra[slot];
        if (slot < 16) {
            for (int j = 0; j < n; j++) t.dist_slot[base + j] = uint8_t(slot);
        } else {
            int start = base >> 7;
            int end = (base + n - 1) >> 7;
            for (int k = start; k <= end; k++) t.dist_slot[256 + k] = uint8_t(slot);
        }
    }
    std::array<uint8_t, 288> fixed_ll{};
    std::array<uint8_t, 32> fixed_d{};
    for (int i = 0; i <= 143; i++) fixed_ll[i] = 8;
    for (int i = 144; i <= 255; i++) fixed_ll[i] = 9;
    for (int i = 256; i <= 279; i++) fixed_ll[i] = 7;
    for (int i = 280; i <= 287; i++) fixed_ll[i] = 8;
    fixed_d.fill(5);
    build_decode_table(fixed_ll, 9, t.fixed_litlen, true, t.bitrev8);
    build_decode_table(fixed_d, 5, t.fixed_dist, false, t.bitrev8);
    return t;
}

inline constexpr StaticTables kTables = make_static_tables();

inline uint16_t bitrev_n(uint16_t code, int n) noexcept {
    return bitrev_n_constexpr(kTables.bitrev8, code, n);
}

void build_huffman_codes(std::span<const uint32_t> freqs, int max_bits,
                         std::span<uint8_t> lens, std::span<uint16_t> codes) noexcept {
    std::fill(lens.begin(), lens.end(), uint8_t{0});
    std::fill(codes.begin(), codes.end(), uint16_t{0});
    std::array<uint16_t, 288> syms{};
    int active = 0;
    for (size_t s = 0; s < freqs.size(); s++) {
        if (freqs[s] > 0) syms[active++] = static_cast<uint16_t>(s);
    }
    if (active == 0) return;
    if (active == 1) {
        uint16_t s0 = syms[0];
        uint16_t s1 = (s0 == 0) ? 1 : 0;
        lens[s0] = 1;
        lens[s1] = 1;
        codes[0] = 0;
        codes[std::max(s0, s1)] = 1;
        return;
    }

    std::sort(syms.begin(), syms.begin() + active, [&](uint16_t a, uint16_t b) {
        return freqs[a] != freqs[b] ? freqs[a] < freqs[b] : a < b;
    });

    std::array<uint64_t, 576> weight{};
    std::array<uint16_t, 576> parent{};
    std::array<uint8_t, 576> depth{};
    for (int i = 0; i < active; i++) weight[i] = freqs[syms[i]];

    int leaf_i = 0, node_i = active;
    for (int k = 0; k < active - 1; k++) {
        int a = (leaf_i < active && (node_i >= active + k || weight[leaf_i] <= weight[node_i])) ? leaf_i++ : node_i++;
        int b = (leaf_i < active && (node_i >= active + k || weight[leaf_i] <= weight[node_i])) ? leaf_i++ : node_i++;
        int internal = active + k;
        weight[internal] = weight[a] + weight[b];
        parent[a] = static_cast<uint16_t>(internal);
        parent[b] = static_cast<uint16_t>(internal);
    }

    int root = 2 * active - 2;
    depth[root] = 0;
    for (int node = root - 1; node >= 0; node--) depth[node] = uint8_t(depth[parent[node]] + 1);

    std::array<int, 16> bl_count{};
    int overflow = 0;
    for (int i = 0; i < active; i++) {
        int d = depth[i];
        if (d > max_bits) { d = max_bits; overflow++; }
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
        for (int c = bl_count[b]; c > 0; c--) lens[syms[--idx]] = uint8_t(b);
    }

    std::array<int, 16> next_code{};
    int code = 0;
    for (int b = 1; b <= max_bits; b++) {
        code = (code + bl_count[b - 1]) << 1;
        next_code[b] = code;
    }
    for (size_t s = 0; s < freqs.size(); s++) {
        int l = lens[s];
        if (l > 0) codes[s] = bitrev_n(static_cast<uint16_t>(next_code[l]++), l);
    }
}

struct BitWriter {
    uint8_t *out;
    size_t pos = 0;
    uint64_t bitbuf = 0;
    int bitcnt = 0;

    inline void put(uint64_t val, int nbits) noexcept {
        bitbuf |= val << bitcnt;
        bitcnt += nbits;
        store_u64_le(out + pos, bitbuf);
        int bytes = bitcnt >> 3;
        pos += size_t(bytes);
        bitbuf >>= (bytes << 3);
        bitcnt &= 7;
    }

    inline void align_byte() noexcept {
        if (bitcnt > 0) {
            out[pos++] = uint8_t(bitbuf);
            bitbuf = 0;
            bitcnt = 0;
        }
    }
};

void emit_block(BitWriter &bw, const uint8_t *block_raw, size_t block_len,
                std::span<const uint32_t> tokens,
                std::array<uint32_t, 288> &freq_ll,
                std::array<uint32_t, 32> &freq_d,
                bool is_final) noexcept {
    freq_ll[256] = 1;
    std::array<uint8_t, 288> ll_lens{};
    std::array<uint16_t, 288> ll_codes{};
    std::array<uint8_t, 32> d_lens{};
    std::array<uint16_t, 32> d_codes{};
    build_huffman_codes(std::span(freq_ll).first(286), 15, std::span(ll_lens).first(286), std::span(ll_codes).first(286));

    bool has_dist = std::any_of(freq_d.begin(), freq_d.begin() + 30, [](uint32_t f) { return f > 0; });
    if (!has_dist) {
        d_lens[0] = 1; d_lens[1] = 1;
        d_codes[0] = 0; d_codes[1] = 1;
    } else {
        build_huffman_codes(std::span(freq_d).first(30), 15, std::span(d_lens).first(30), std::span(d_codes).first(30));
    }

    int hlit = 286;
    while (hlit > 257 && ll_lens[hlit - 1] == 0) hlit--;
    int hdist = 30;
    while (hdist > 1 && d_lens[hdist - 1] == 0) hdist--;

    std::array<uint8_t, 320> combined{};
    std::memcpy(combined.data(), ll_lens.data(), size_t(hlit));
    std::memcpy(combined.data() + hlit, d_lens.data(), size_t(hdist));
    int total_lens = hlit + hdist;

    std::array<uint8_t, 320> rle_sym{}, rle_extra{}, rle_ebits{};
    std::array<uint32_t, 19> pre_freq{};
    int rle_cnt = 0;
    for (int i = 0; i < total_lens;) {
        uint8_t len = combined[i];
        int j = i + 1;
        while (j < total_lens && combined[j] == len) j++;
        int run = j - i;
        i = j;
        if (len == 0) {
            while (run >= 11) {
                int n = std::min(run, 138);
                rle_sym[rle_cnt] = 18; rle_extra[rle_cnt] = uint8_t(n - 11); rle_ebits[rle_cnt] = 7;
                pre_freq[18]++; rle_cnt++; run -= n;
            }
            if (run >= 3) {
                rle_sym[rle_cnt] = 17; rle_extra[rle_cnt] = uint8_t(run - 3); rle_ebits[rle_cnt] = 3;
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
                int n = std::min(run, 6);
                rle_sym[rle_cnt] = 16; rle_extra[rle_cnt] = uint8_t(n - 3); rle_ebits[rle_cnt] = 2;
                pre_freq[16]++; rle_cnt++; run -= n;
            }
            while (run-- > 0) {
                rle_sym[rle_cnt] = len; rle_extra[rle_cnt] = 0; rle_ebits[rle_cnt] = 0;
                pre_freq[len]++; rle_cnt++;
            }
        }
    }

    std::array<uint8_t, 19> pre_lens{};
    std::array<uint16_t, 19> pre_codes{};
    build_huffman_codes(pre_freq, 7, pre_lens, pre_codes);
    int hclen = 19;
    while (hclen > 4 && pre_lens[kPrecodeOrder[hclen - 1]] == 0) hclen--;

    uint64_t dyn_bits = 17 + uint64_t(hclen) * 3;
    for (int k = 0; k < rle_cnt; k++) dyn_bits += pre_lens[rle_sym[k]] + rle_ebits[k];
    for (int s = 0; s < 286; s++) {
        if (freq_ll[s] > 0) dyn_bits += uint64_t(freq_ll[s]) * uint64_t(ll_lens[s] + (s >= 257 ? kLenExtra[s - 257] : 0));
    }
    for (int s = 0; s < 30; s++) {
        if (freq_d[s] > 0) dyn_bits += uint64_t(freq_d[s]) * uint64_t(d_lens[s] + kDistExtra[s]);
    }
    uint64_t pad_to_byte = (8 - ((bw.bitcnt + 3) & 7)) & 7;
    uint64_t stored_bits = 3 + pad_to_byte + 32 + uint64_t(block_len) * 8;

    if (block_len <= 65535 && stored_bits <= dyn_bits) {
        bw.put(is_final ? 1u : 0u, 3);
        bw.align_byte();
        uint16_t len16 = static_cast<uint16_t>(block_len);
        store_u16_le(bw.out + bw.pos, len16);
        store_u16_le(bw.out + bw.pos + 2, static_cast<uint16_t>(~len16));
        bw.pos += 4;
        if (block_len > 0) std::memcpy(bw.out + bw.pos, block_raw, block_len);
        bw.pos += block_len;
        return;
    }

    bw.put((is_final ? 1u : 0u) | (2u << 1), 3);
    bw.put(uint64_t((hlit - 257) | ((hdist - 1) << 5) | ((hclen - 4) << 10)), 14);
    for (int i = 0; i < hclen; i++) bw.put(pre_lens[kPrecodeOrder[i]], 3);
    for (int k = 0; k < rle_cnt; k++) {
        uint8_t sym = rle_sym[k];
        int nl = pre_lens[sym];
        bw.put(uint64_t(pre_codes[sym]) | (uint64_t(rle_extra[k]) << nl), nl + rle_ebits[k]);
    }

    for (uint32_t tok : tokens) {
        if ((tok & 0x80000000u) == 0) {
            bw.put(ll_codes[tok], ll_lens[tok]);
        } else {
            uint32_t mlen = (tok >> 16) & 0x1ffu;
            uint32_t dist = tok & 0xffffu;
            int lslot = kTables.len_slot[mlen];
            int lsym = 257 + lslot;
            int leb = kLenExtra[lslot];
            uint32_t lex = mlen - kLenBase[lslot];
            uint32_t dm1 = dist - 1;
            int dslot = dm1 < 256 ? kTables.dist_slot[dm1] : kTables.dist_slot[256 + (dm1 >> 7)];
            int deb = kDistExtra[dslot];
            uint32_t dex = dist - kDistBase[dslot];

            int n1 = ll_lens[lsym];
            int n2 = n1 + leb;
            int n3 = n2 + d_lens[dslot];
            uint64_t packed = uint64_t(ll_codes[lsym])
                            | (uint64_t(lex) << n1)
                            | (uint64_t(d_codes[dslot]) << n2)
                            | (uint64_t(dex) << n3);
            bw.put(packed, n3 + deb);
        }
    }
    bw.put(ll_codes[256], ll_lens[256]);
}

inline uint32_t hash4(uint32_t v) noexcept {
    return (v * 0x1e35a7bdu) >> (32 - kHashBits);
}

inline size_t extend_match(const uint8_t *a, const uint8_t *b, size_t len, size_t max_len) noexcept {
    while (len + 8 <= max_len) {
        uint64_t diff = load_u64_le(a + len) ^ load_u64_le(b + len);
        if (diff != 0) return len + size_t(std::countr_zero(diff) >> 3);
        len += 8;
    }
    while (len < max_len && a[len] == b[len]) len++;
    return len;
}

inline std::pair<size_t, size_t> find_chain_match(
    const uint8_t *src, size_t src_len, size_t pos, int16_t head_entry,
    const std::array<uint16_t, kWindowSize> &prev,
    size_t prev_len, size_t max_chain, size_t nice_len) noexcept {
    size_t best_len = std::max<size_t>(3, prev_len);
    size_t best_dist = 0;
    size_t max_l = std::min<size_t>(258, src_len - pos);
    if (max_l < 4 || best_len >= max_l || head_entry < 0) return {0, 0};

    size_t limit = pos > kWindowSize ? pos - kWindowSize : 0;
    size_t cand = (pos & ~size_t(0x7fff)) | size_t(uint16_t(head_entry));
    if (cand >= pos) {
        if (cand < 0x8000) return {0, 0};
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
        size_t prev_cand = (cand & ~size_t(0x7fff)) | size_t(next_low);
        if (prev_cand >= cand) {
            if (prev_cand < 0x8000) break;
            prev_cand -= 0x8000;
        }
        if (prev_cand == cand) break;
        cand = prev_cand;
    }
    return best_dist > 0 ? std::pair{best_len, best_dist} : std::pair<size_t, size_t>{0, 0};
}

} // namespace

uint32_t crc32(std::span<const uint8_t> data) noexcept {
    uint32_t c = 0xffffffffu;
    for (uint8_t b : data) c = kTables.crc_tab[(c ^ b) & 0xffu] ^ (c >> 8);
    return c ^ 0xffffffffu;
}

size_t compress_fast(std::span<const uint8_t> src, std::span<uint8_t> dst, Scratch &scratch) noexcept {
    if (dst.size() < max_compressed_size(src.size())) return 0;
    BitWriter bw{dst.data()};
    if (src.empty()) {
        bw.put(1u | (1u << 1), 3);
        bw.put(0, 7);
        bw.align_byte();
        return bw.pos;
    }

    scratch.head.fill(-1);
    std::array<uint32_t, 288> freq_ll{};
    std::array<uint32_t, 32> freq_d{};
    const uint8_t *p = src.data();
    const size_t n = src.size();
    size_t block_start = 0, tok_cnt = 0, pos = 0;

    while (pos < n) {
        if (pos - block_start >= kBlockSize || tok_cnt >= kBlockSize) {
            emit_block(bw, p + block_start, pos - block_start, std::span(scratch.tokens).first(tok_cnt), freq_ll, freq_d, false);
            freq_ll.fill(0);
            freq_d.fill(0);
            block_start = pos;
            tok_cnt = 0;
        }
        if (pos + 4 <= n) {
            uint32_t v = load_u32_le(p + pos);
            uint32_t h = hash4(v);
            int16_t ref_low = scratch.head[h];
            scratch.head[h] = int16_t(pos & 0x7fff);
            if (ref_low >= 0) {
                size_t cand = (pos & ~size_t(0x7fff)) | size_t(uint16_t(ref_low));
                if (cand >= pos) cand = (cand >= 0x8000 && pos >= 0x8000) ? cand - 0x8000 : pos;
                size_t dist = pos - cand;
                if (dist >= 1 && dist <= kWindowSize && load_u32_le(p + cand) == v) {
                    size_t max_l = std::min<size_t>(258, n - pos);
                    size_t mlen = extend_match(p + pos, p + cand, 4, max_l);
                    scratch.tokens[tok_cnt++] = 0x80000000u | (uint32_t(mlen) << 16) | uint32_t(dist);
                    freq_ll[257 + kTables.len_slot[mlen]]++;
                    uint32_t dm1 = uint32_t(dist) - 1;
                    freq_d[dm1 < 256 ? kTables.dist_slot[dm1] : kTables.dist_slot[256 + (dm1 >> 7)]]++;
                    if (pos + mlen + 4 <= n) {
                        size_t mid = pos + (mlen >> 1);
                        scratch.head[hash4(load_u32_le(p + mid))] = int16_t(mid & 0x7fff);
                    }
                    pos += mlen;
                    continue;
                }
            }
        }
        uint8_t lit = p[pos++];
        scratch.tokens[tok_cnt++] = lit;
        freq_ll[lit]++;
    }

    emit_block(bw, p + block_start, pos - block_start, std::span(scratch.tokens).first(tok_cnt), freq_ll, freq_d, true);
    bw.align_byte();
    return bw.pos;
}

size_t compress_default(std::span<const uint8_t> src, std::span<uint8_t> dst, Scratch &scratch) noexcept {
    if (dst.size() < max_compressed_size(src.size())) return 0;
    BitWriter bw{dst.data()};
    if (src.empty()) {
        bw.put(1u | (1u << 1), 3);
        bw.put(0, 7);
        bw.align_byte();
        return bw.pos;
    }

    scratch.head.fill(-1);
    scratch.prev.fill(0xffffu);
    std::array<uint32_t, 288> freq_ll{};
    std::array<uint32_t, 32> freq_d{};
    const uint8_t *p = src.data();
    const size_t n = src.size();
    size_t block_start = 0, tok_cnt = 0, pos = 0;

    while (pos < n) {
        if (pos - block_start >= kBlockSize || tok_cnt >= kBlockSize) {
            emit_block(bw, p + block_start, pos - block_start, std::span(scratch.tokens).first(tok_cnt), freq_ll, freq_d, false);
            freq_ll.fill(0);
            freq_d.fill(0);
            block_start = pos;
            tok_cnt = 0;
        }

        size_t mlen = 0, mdist = 0;
        if (pos + 4 <= n) {
            uint32_t h = hash4(load_u32_le(p + pos));
            int16_t prev_head = scratch.head[h];
            scratch.prev[pos & 0x7fff] = prev_head < 0 ? 0xffffu : uint16_t(prev_head);
            scratch.head[h] = int16_t(pos & 0x7fff);
            std::tie(mlen, mdist) = find_chain_match(p, n, pos, prev_head, scratch.prev, 3, 24, 64);
        }

        if (mlen >= 4) {
            if (mlen < 32 && pos + 5 <= n) {
                uint32_t h2 = hash4(load_u32_le(p + pos + 1));
                int16_t ph2 = scratch.head[h2];
                auto [next_len, next_dist] = find_chain_match(p, n, pos + 1, ph2, scratch.prev, mlen, 12, 64);
                if (next_len > mlen + 1) {
                    uint8_t lit = p[pos++];
                    scratch.tokens[tok_cnt++] = lit;
                    freq_ll[lit]++;
                    scratch.prev[pos & 0x7fff] = ph2 < 0 ? 0xffffu : uint16_t(ph2);
                    scratch.head[h2] = int16_t(pos & 0x7fff);
                    mlen = next_len;
                    mdist = next_dist;
                }
            }
            scratch.tokens[tok_cnt++] = 0x80000000u | (uint32_t(mlen) << 16) | uint32_t(mdist);
            freq_ll[257 + kTables.len_slot[mlen]]++;
            uint32_t dm1 = uint32_t(mdist) - 1;
            freq_d[dm1 < 256 ? kTables.dist_slot[dm1] : kTables.dist_slot[256 + (dm1 >> 7)]]++;

            size_t end_ins = pos + mlen;
            pos++;
            while (pos < end_ins) {
                if (pos + 4 <= n) {
                    uint32_t hk = hash4(load_u32_le(p + pos));
                    int16_t ph = scratch.head[hk];
                    scratch.prev[pos & 0x7fff] = ph < 0 ? 0xffffu : uint16_t(ph);
                    scratch.head[hk] = int16_t(pos & 0x7fff);
                }
                pos++;
            }
            continue;
        }
        uint8_t lit = p[pos++];
        scratch.tokens[tok_cnt++] = lit;
        freq_ll[lit]++;
    }

    emit_block(bw, p + block_start, pos - block_start, std::span(scratch.tokens).first(tok_cnt), freq_ll, freq_d, true);
    bw.align_byte();
    return bw.pos;
}

std::optional<size_t> decompress(std::span<const uint8_t> src, std::span<uint8_t> dst) noexcept {
    const uint8_t *in = src.data();
    const size_t src_len = src.size();
    uint8_t *out = dst.data();
    const size_t dst_cap = dst.size();

    size_t in_pos = 0, out_pos = 0;
    uint64_t bitbuf = 0;
    int bitcnt = 0;

    auto refill = [&]() noexcept {
        if (bitcnt < 56) {
            if (in_pos + 8 <= src_len) {
                bitbuf |= load_u64_le(in + in_pos) << bitcnt;
                int adv = (63 - bitcnt) >> 3;
                in_pos += size_t(adv);
                bitcnt |= 56;
            } else {
                while (bitcnt <= 56 && in_pos < src_len) {
                    bitbuf |= uint64_t(in[in_pos++]) << bitcnt;
                    bitcnt += 8;
                }
            }
        }
    };

    std::array<uint32_t, 2048> dyn_litlen{};
    std::array<uint32_t, 1024> dyn_dist{};
    std::array<uint32_t, 128> pre_tab{};

    bool is_final = false;
    while (!is_final) {
        if (bitcnt < 3) refill();
        if (bitcnt < 3) return std::nullopt;
        is_final = (bitbuf & 1u) != 0;
        int btype = int((bitbuf >> 1) & 3u);
        bitbuf >>= 3;
        bitcnt -= 3;

        if (btype == 0) {
            int skip = bitcnt & 7;
            bitbuf >>= skip;
            bitcnt -= skip;
            in_pos -= size_t(bitcnt >> 3);
            bitbuf = 0;
            bitcnt = 0;
            if (in_pos + 4 > src_len) return std::nullopt;
            uint16_t blen = load_u16_le(in + in_pos);
            uint16_t nlen = load_u16_le(in + in_pos + 2);
            in_pos += 4;
            if (uint16_t(~blen) != nlen || in_pos + blen > src_len || out_pos + blen > dst_cap) return std::nullopt;
            if (blen > 0) std::memcpy(out + out_pos, in + in_pos, blen);
            in_pos += blen;
            out_pos += blen;
            continue;
        }

        const uint32_t *ll_tab = nullptr;
        const uint32_t *d_tab = nullptr;
        int ll_bits = 0, d_bits = 0;

        if (btype == 1) {
            ll_tab = kTables.fixed_litlen.data();
            d_tab = kTables.fixed_dist.data();
            ll_bits = 9;
            d_bits = 5;
        } else if (btype == 2) {
            if (bitcnt < 14) refill();
            if (bitcnt < 14) return std::nullopt;
            int hlit = int(bitbuf & 31u) + 257;
            int hdist = int((bitbuf >> 5) & 31u) + 1;
            int hclen = int((bitbuf >> 10) & 15u) + 4;
            bitbuf >>= 14;
            bitcnt -= 14;
            if (hlit > 286 || hdist > 30) return std::nullopt;

            std::array<uint8_t, 19> pre_lens{};
            for (int i = 0; i < hclen; i++) {
                if (bitcnt < 3) refill();
                if (bitcnt < 3) return std::nullopt;
                pre_lens[kPrecodeOrder[i]] = uint8_t(bitbuf & 7u);
                bitbuf >>= 3;
                bitcnt -= 3;
            }
            if (build_decode_table(pre_lens, 7, pre_tab, true, kTables.bitrev8) < 0) return std::nullopt;

            std::array<uint8_t, 320> lens{};
            int total = hlit + hdist, idx = 0;
            while (idx < total) {
                if (bitcnt < 15) refill();
                uint32_t pe = pre_tab[bitbuf & 127u];
                int pb = int(pe & 15u);
                if (pb == 0 || bitcnt < pb) return std::nullopt;
                int sym = int((pe >> 8) & 0xffu);
                bitbuf >>= pb;
                bitcnt -= pb;
                if (sym < 16) {
                    lens[idx++] = uint8_t(sym);
                } else if (sym == 16) {
                    if (idx == 0 || bitcnt < 2) return std::nullopt;
                    int rep = 3 + int(bitbuf & 3u);
                    bitbuf >>= 2; bitcnt -= 2;
                    if (idx + rep > total) return std::nullopt;
                    uint8_t prev = lens[idx - 1];
                    while (rep-- > 0) lens[idx++] = prev;
                } else if (sym == 17) {
                    if (bitcnt < 3) return std::nullopt;
                    int rep = 3 + int(bitbuf & 7u);
                    bitbuf >>= 3; bitcnt -= 3;
                    if (idx + rep > total) return std::nullopt;
                    while (rep-- > 0) lens[idx++] = 0;
                } else {
                    if (bitcnt < 7) return std::nullopt;
                    int rep = 11 + int(bitbuf & 127u);
                    bitbuf >>= 7; bitcnt -= 7;
                    if (idx + rep > total) return std::nullopt;
                    while (rep-- > 0) lens[idx++] = 0;
                }
            }
            ll_bits = 10;
            d_bits = 8;
            if (build_decode_table(std::span(lens).first(hlit), ll_bits, dyn_litlen, true, kTables.bitrev8) < 0) return std::nullopt;
            if (build_decode_table(std::span(lens).subspan(hlit, hdist), d_bits, dyn_dist, false, kTables.bitrev8) < 0) return std::nullopt;
            ll_tab = dyn_litlen.data();
            d_tab = dyn_dist.data();
        } else {
            return std::nullopt;
        }

        uint32_t ll_mask = (1u << ll_bits) - 1u;
        uint32_t d_mask = (1u << d_bits) - 1u;

        for (;;) {
            if (bitcnt < 30) refill();
            uint32_t entry = ll_tab[bitbuf & ll_mask];
            if (entry < 0x20000000u) {
                int nb = int(entry & 15u);
                if (nb == 0 || bitcnt < nb || out_pos >= dst_cap) return std::nullopt;
                out[out_pos++] = uint8_t(entry >> 8);
                bitbuf >>= nb;
                bitcnt -= nb;
                entry = ll_tab[bitbuf & ll_mask];
                if (entry > 0 && entry < 0x20000000u) {
                    nb = int(entry & 15u);
                    if (bitcnt >= nb && out_pos < dst_cap) {
                        out[out_pos++] = uint8_t(entry >> 8);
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
                    int nb = int(entry & 15u);
                    if (nb == 0 || bitcnt < nb || out_pos >= dst_cap) return std::nullopt;
                    out[out_pos++] = uint8_t(entry >> 8);
                    bitbuf >>= nb;
                    bitcnt -= nb;
                    continue;
                }
            }
            int nb = int(entry & 15u);
            if (nb == 0 || bitcnt < nb) return std::nullopt;
            bitbuf >>= nb;
            bitcnt -= nb;
            if ((entry & 0x40000000u) != 0) break;

            int leb = int((entry >> 4) & 15u);
            if (bitcnt < leb + 28) refill();
            if (bitcnt < leb) return std::nullopt;
            size_t mlen = size_t((entry >> 8) & 0x1fffffu) + size_t(bitbuf & ((1u << leb) - 1u));
            bitbuf >>= leb;
            bitcnt -= leb;

            uint32_t de = d_tab[bitbuf & d_mask];
            if ((de & 0x80000000u) != 0) {
                uint32_t sub_base = (de >> 8) & 0x1fffffu;
                uint32_t sub_bits = (de >> 4) & 15u;
                de = d_tab[sub_base + ((bitbuf >> d_bits) & ((1u << sub_bits) - 1u))];
            }
            int dnb = int(de & 15u);
            int deb = int((de >> 4) & 15u);
            if (dnb == 0 || bitcnt < dnb + deb) {
                refill();
                if (bitcnt < dnb + deb) return std::nullopt;
            }
            bitbuf >>= dnb;
            size_t dist = size_t((de >> 8) & 0x1fffffu) + size_t(bitbuf & ((1u << deb) - 1u));
            bitbuf >>= deb;
            bitcnt -= dnb + deb;

            if (dist == 0 || dist > out_pos || out_pos + mlen > dst_cap) return std::nullopt;
            uint8_t *p = out + out_pos;
            const uint8_t *s = p - dist;
            if (dist >= 8 && out_pos + mlen + 8 <= dst_cap) {
                size_t copied = 0;
                do {
                    uint64_t w = load_u64_le(s + copied);
                    store_u64_le(p + copied, w);
                    copied += 8;
                } while (copied < mlen);
            } else if (dist == 1) {
                std::memset(p, *s, mlen);
            } else {
                for (size_t i = 0; i < mlen; i++) p[i] = s[i];
            }
            out_pos += mlen;
        }
    }
    return out_pos;
}

} // namespace tzbench::deflate
