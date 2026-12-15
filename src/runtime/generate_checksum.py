#!/usr/bin/env python3
"""Deterministically generates `checksum_scalar.ll`, `checksum_v128.ll`, and `checksum_cpu.ll`
(D21: IEEE CRC-32, Castagnoli CRC-32C, and RFC 1950 Adler-32)."""

from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parent

POLY_CRC32 = 0xEDB88320
POLY_CRC32C = 0x82F63B78


def make_slice_by_8(poly: int) -> list[list[int]]:
    tables = [[0] * 256 for _ in range(8)]
    for i in range(256):
        c = i
        for _ in range(8):
            c = (c >> 1) ^ (poly if (c & 1) else 0)
        tables[0][i] = c
    for i in range(256):
        c = tables[0][i]
        for k in range(1, 8):
            c = (c >> 8) ^ tables[0][c & 0xFF]
            tables[k][i] = c
    return tables


def format_c_table(name: str, tables: list[list[int]]) -> str:
    rows = []
    for k in range(8):
        chunks = []
        for base in range(0, 256, 16):
            vals = ", ".join(f"0x{v:08x}u" for v in tables[k][base : base + 16])
            chunks.append(f"        {vals}")
        rows.append("    {\n" + ",\n".join(chunks) + "\n    }")
    return f"static const uint32_t {name}[8][256] = {{\n" + ",\n".join(rows) + "\n};\n"


CPU_C_CHECKSUM_BODY = """
static inline uint32_t tz_crc_sb8_raw(
    uint32_t c, const uint8_t *data, int64_t length, const uint32_t tab[8][256]
) {
    int64_t i = 0;
    for (; length - i >= 8; i += 8) {
        uint32_t w0, w1;
        memcpy(&w0, data + i, 4);
        memcpy(&w1, data + i + 4, 4);
        w0 ^= c;
        c = tab[7][w0 & 0xFFu] ^ tab[6][(w0 >> 8) & 0xFFu]
            ^ tab[5][(w0 >> 16) & 0xFFu] ^ tab[4][w0 >> 24]
            ^ tab[3][w1 & 0xFFu] ^ tab[2][(w1 >> 8) & 0xFFu]
            ^ tab[1][(w1 >> 16) & 0xFFu] ^ tab[0][w1 >> 24];
    }
    for (; i < length; ++i) {
        c = (c >> 8) ^ tab[0][(c ^ data[i]) & 0xFFu];
    }
    return c;
}

static uint32_t tz_crc32_raw_sb8(uint32_t c, const uint8_t *data, int64_t length) {
    return tz_crc_sb8_raw(c, data, length, tz_crc32_tab);
}

static uint32_t tz_crc32c_raw_sb8(uint32_t c, const uint8_t *data, int64_t length) {
    return tz_crc_sb8_raw(c, data, length, tz_crc32c_tab);
}

#define TZ_CRC_HW_PCLMUL 1u
#define TZ_CRC_HW_ARM_CRC 2u
#define TZ_CRC_HW_ARM_PMULL 4u
#define TZ_CRC_HW_READY (1u << 31)

static uint32_t tz_checksum_hw_flags(void) {
    /* PM22: mutable statics stay zero-initialized (0 = uncached; bit 31 marks ready). */
    static _Atomic uint32_t cached;
    uint32_t flags = atomic_load_explicit(&cached, memory_order_acquire);
    if (flags != 0) return flags & ~TZ_CRC_HW_READY;
    flags = 0;
#if defined(__x86_64__)
    unsigned eax, ebx, ecx, edx;
    if (__get_cpuid_max(0, NULL) >= 1) {
        __cpuid_count(1, 0, eax, ebx, ecx, edx);
        if (ecx & (1u << 1)) flags |= TZ_CRC_HW_PCLMUL;
    }
#elif defined(__aarch64__)
#if defined(__APPLE__)
    flags = TZ_CRC_HW_ARM_CRC | TZ_CRC_HW_ARM_PMULL;
#elif TZ_CPU_ARM_LINUX
    unsigned long hw = getauxval(16);
    if (hw & (1ul << 7)) flags |= TZ_CRC_HW_ARM_CRC;
    if (hw & (1ul << 4)) flags |= TZ_CRC_HW_ARM_PMULL;
#elif defined(_WIN32)
    if (IsProcessorFeaturePresent(PF_ARM_V8_CRC32_INSTRUCTIONS_AVAILABLE)) flags |= TZ_CRC_HW_ARM_CRC;
    if (IsProcessorFeaturePresent(PF_ARM_V8_CRYPTO_INSTRUCTIONS_AVAILABLE)) flags |= TZ_CRC_HW_ARM_PMULL;
#endif
#endif
    atomic_store_explicit(&cached, flags | TZ_CRC_HW_READY, memory_order_release);
    return flags;
}

#if defined(__x86_64__)
typedef long long tz_clmul_v2i64 __attribute__((__vector_size__(16)));
#define TZ_CPU_TARGET_SSE42_PCLMUL __attribute__((target("sse4.2,crc32,pclmul,popcnt"), noinline))
#define TZ_CPU_TARGET_AVX2_PCLMUL __attribute__((target("sse4.2,crc32,pclmul,popcnt,avx,avx2,fma,bmi,bmi2,lzcnt"), noinline))

TZ_CPU_TARGET_SSE42 static uint32_t tz_crc32c_raw_sse42(
    uint32_t c, const uint8_t *data, int64_t length
) {
    uint64_t crc = c;
    int64_t i = 0;
    for (; length - i >= 8; i += 8) {
        uint64_t w;
        memcpy(&w, data + i, 8);
        crc = __builtin_ia32_crc32di(crc, w);
    }
    uint32_t c32 = (uint32_t)crc;
    for (; i < length; ++i) {
        c32 = __builtin_ia32_crc32qi(c32, data[i]);
    }
    return c32;
}

#define TZ_X86_CRC_CLMUL(NAME, ATTR, K_LO, K_HI, TAIL_FN) \\
    ATTR static uint32_t NAME(uint32_t init, const uint8_t *data, int64_t length) { \\
        if (length <= 0) return init; \\
        uint32_t c = ~init; \\
        int64_t i = 0; \\
        if (length >= 128) { \\
            tz_clmul_v2i64 x0, x1, x2, x3; \\
            memcpy(&x0, data + 0, 16); \\
            memcpy(&x1, data + 16, 16); \\
            memcpy(&x2, data + 32, 16); \\
            memcpy(&x3, data + 48, 16); \\
            x0[0] ^= (long long)(uint64_t)c; \\
            const tz_clmul_v2i64 k = { (long long)(K_LO), (long long)(K_HI) }; \\
            for (i = 64; length - i >= 64; i += 64) { \\
                tz_clmul_v2i64 y0, y1, y2, y3; \\
                memcpy(&y0, data + i + 0, 16); \\
                memcpy(&y1, data + i + 16, 16); \\
                memcpy(&y2, data + i + 32, 16); \\
                memcpy(&y3, data + i + 48, 16); \\
                x0 = y0 ^ __builtin_ia32_pclmulqdq128(x0, k, 0x00) ^ __builtin_ia32_pclmulqdq128(x0, k, 0x11); \\
                x1 = y1 ^ __builtin_ia32_pclmulqdq128(x1, k, 0x00) ^ __builtin_ia32_pclmulqdq128(x1, k, 0x11); \\
                x2 = y2 ^ __builtin_ia32_pclmulqdq128(x2, k, 0x00) ^ __builtin_ia32_pclmulqdq128(x2, k, 0x11); \\
                x3 = y3 ^ __builtin_ia32_pclmulqdq128(x3, k, 0x00) ^ __builtin_ia32_pclmulqdq128(x3, k, 0x11); \\
            } \\
            uint8_t folded[64]; \\
            memcpy(folded + 0, &x0, 16); \\
            memcpy(folded + 16, &x1, 16); \\
            memcpy(folded + 32, &x2, 16); \\
            memcpy(folded + 48, &x3, 16); \\
            c = TAIL_FN(0u, folded, 64); \\
        } \\
        c = TAIL_FN(c, data + i, length - i); \\
        return ~c; \\
    }

TZ_X86_CRC_CLMUL(tz_crc32_sse42_pclmul, TZ_CPU_TARGET_SSE42_PCLMUL, UINT64_C(0x154442bd4), UINT64_C(0x1c6e41596), tz_crc32_raw_sb8)
TZ_X86_CRC_CLMUL(tz_crc32_avx2_pclmul, TZ_CPU_TARGET_AVX2_PCLMUL, UINT64_C(0x154442bd4), UINT64_C(0x1c6e41596), tz_crc32_raw_sb8)
TZ_X86_CRC_CLMUL(tz_crc32c_sse42_pclmul, TZ_CPU_TARGET_SSE42_PCLMUL, UINT64_C(0x0740eef02), UINT64_C(0x09e4addf8), tz_crc32c_raw_sse42)
TZ_X86_CRC_CLMUL(tz_crc32c_avx2_pclmul, TZ_CPU_TARGET_AVX2_PCLMUL, UINT64_C(0x0740eef02), UINT64_C(0x09e4addf8), tz_crc32c_raw_sse42)
#elif defined(__aarch64__)
#define TZ_CPU_TARGET_ARM_CRC __attribute__((target("crc"), noinline))
#define TZ_CPU_TARGET_ARM_PMULL __attribute__((target("crc,aes"), noinline))

TZ_CPU_TARGET_ARM_CRC static uint32_t tz_crc32_raw_arm(
    uint32_t c, const uint8_t *data, int64_t length
) {
    int64_t i = 0;
    for (; length - i >= 8; i += 8) {
        uint64_t w;
        memcpy(&w, data + i, 8);
        c = __builtin_arm_crc32d(c, w);
    }
    for (; i < length; ++i) {
        c = __builtin_arm_crc32b(c, data[i]);
    }
    return c;
}

TZ_CPU_TARGET_ARM_CRC static uint32_t tz_crc32c_raw_arm(
    uint32_t c, const uint8_t *data, int64_t length
) {
    int64_t i = 0;
    for (; length - i >= 8; i += 8) {
        uint64_t w;
        memcpy(&w, data + i, 8);
        c = __builtin_arm_crc32cd(c, w);
    }
    for (; i < length; ++i) {
        c = __builtin_arm_crc32cb(c, data[i]);
    }
    return c;
}

#define TZ_ARM_CRC_PMULL(NAME, K_LO, K_HI, TAIL_FN) \\
    TZ_CPU_TARGET_ARM_PMULL static uint32_t NAME( \\
        uint32_t init, const uint8_t *data, int64_t length \\
    ) { \\
        if (length <= 0) return init; \\
        uint32_t c = ~init; \\
        int64_t i = 0; \\
        if (length >= 128) { \\
            uint64_t lanes[8]; \\
            memcpy(lanes, data, 64); \\
            lanes[0] ^= (uint64_t)c; \\
            for (i = 64; length - i >= 64; i += 64) { \\
                uint64_t nxt[8]; \\
                memcpy(nxt, data + i, 64); \\
                for (int m = 0; m < 4; ++m) { \\
                    __extension__ unsigned __int128 p = \\
                        __builtin_neon_vmull_p64(lanes[2 * m], (K_LO)) \\
                        ^ __builtin_neon_vmull_p64(lanes[2 * m + 1], (K_HI)); \\
                    lanes[2 * m] = nxt[2 * m] ^ (uint64_t)p; \\
                    lanes[2 * m + 1] = nxt[2 * m + 1] ^ (uint64_t)(p >> 64); \\
                } \\
            } \\
            c = TAIL_FN(0u, (const uint8_t *)lanes, 64); \\
        } \\
        c = TAIL_FN(c, data + i, length - i); \\
        return ~c; \\
    }

TZ_ARM_CRC_PMULL(tz_crc32_pmull_arm, UINT64_C(0x154442bd4), UINT64_C(0x1c6e41596), tz_crc32_raw_arm)
TZ_ARM_CRC_PMULL(tz_crc32c_pmull_arm, UINT64_C(0x0740eef02), UINT64_C(0x09e4addf8), tz_crc32c_raw_arm)
#endif

static uint32_t tz_adler32_scalar(uint32_t init, const uint8_t *data, int64_t length) {
    uint32_t s1 = (init & 0xFFFFu) % 65521u;
    uint32_t s2 = ((init >> 16) & 0xFFFFu) % 65521u;
    int64_t pos = 0;
    while (pos < length) {
        int64_t rem = length - pos;
        int64_t chunk = rem > 5552 ? 5552 : rem;
        int64_t end = pos + chunk;
        for (; end - pos >= 16; pos += 16) {
            for (int k = 0; k < 16; ++k) {
                s1 += data[pos + k];
                s2 += s1;
            }
        }
        for (; pos < end; ++pos) {
            s1 += data[pos];
            s2 += s1;
        }
        s1 %= 65521u;
        s2 %= 65521u;
    }
    return (s2 << 16) | s1;
}

#define TZ_CPU_ADLER32(LEVEL, BYTES, ATTR) \\
    ATTR static uint32_t tz_cpu_adler32_##LEVEL( \\
        uint32_t init, const uint8_t *data, int64_t length \\
    ) { \\
        typedef uint8_t u8vec __attribute__((ext_vector_type(BYTES))); \\
        typedef uint16_t u16vec __attribute__((ext_vector_type(BYTES))); \\
        typedef uint32_t u32vec __attribute__((ext_vector_type(BYTES))); \\
        enum { max_blocks = (5552 / BYTES) < 255 ? (5552 / BYTES) : 255 }; \\
        uint32_t s1 = (init & 0xFFFFu) % 65521u; \\
        uint32_t s2 = ((init >> 16) & 0xFFFFu) % 65521u; \\
        if (length <= 0) return (s2 << 16) | s1; \\
        u32vec weights; \\
        for (int j = 0; j < BYTES; ++j) weights[j] = (uint32_t)(BYTES - j); \\
        int64_t pos = 0; \\
        while (length - pos >= BYTES) { \\
            int64_t avail = (length - pos) / BYTES; \\
            int64_t blocks = avail > max_blocks ? max_blocks : avail; \\
            u16vec vcol = (u16vec)0; \\
            u32vec vps = (u32vec)0; \\
            for (int64_t b = 0; b < blocks; ++b) { \\
                u8vec v; \\
                memcpy(&v, data + pos, BYTES); \\
                vps += __builtin_convertvector(vcol, u32vec); \\
                vcol += __builtin_convertvector(v, u16vec); \\
                pos += BYTES; \\
            } \\
            u32vec vcol32 = __builtin_convertvector(vcol, u32vec); \\
            uint64_t sum_bytes = (uint64_t)__builtin_reduce_add(vcol32); \\
            uint64_t sum_ps = (uint64_t)__builtin_reduce_add(vps); \\
            uint64_t sum_w = (uint64_t)__builtin_reduce_add(vcol32 * weights); \\
            uint64_t m = (uint64_t)(blocks * BYTES); \\
            s2 = (uint32_t)((s2 + m * s1 + (uint64_t)BYTES * sum_ps + sum_w) % 65521u); \\
            s1 = (uint32_t)((s1 + sum_bytes) % 65521u); \\
        } \\
        for (; pos < length; ++pos) { \\
            s1 += data[pos]; \\
            s2 += s1; \\
        } \\
        s1 %= 65521u; \\
        s2 %= 65521u; \\
        return (s2 << 16) | s1; \\
    }

TZ_CPU_ADLER32(baseline, 16, __attribute__((noinline)))
#if TZ_CPU_X86
TZ_CPU_ADLER32(sse42, 16, TZ_CPU_TARGET_SSE42)
TZ_CPU_ADLER32(avx2, 32, TZ_CPU_TARGET_AVX2)
TZ_CPU_ADLER32(avx512, 64, TZ_CPU_TARGET_AVX512)
#endif

TZ_CPU_API uint32_t tsuzuri_cpu_crc32(uint32_t init, const uint8_t *data, int64_t length) {
    int level = tz_cpu_level();
    if (length <= 0) return init;
    int forced = atomic_load_explicit(&tz_cpu_forced_cache, memory_order_acquire);
    if (forced == TZ_CPU_BASELINE) return ~tz_crc32_raw_sb8(~init, data, length);
#if defined(__x86_64__)
    uint32_t hw = tz_checksum_hw_flags();
    if (hw & TZ_CRC_HW_PCLMUL) {
        if (level >= TZ_CPU_AVX2) return tz_crc32_avx2_pclmul(init, data, length);
        if (level >= TZ_CPU_SSE42) return tz_crc32_sse42_pclmul(init, data, length);
    }
#elif defined(__aarch64__)
    (void)level;
    uint32_t hw = tz_checksum_hw_flags();
    if ((hw & (TZ_CRC_HW_ARM_CRC | TZ_CRC_HW_ARM_PMULL)) == (TZ_CRC_HW_ARM_CRC | TZ_CRC_HW_ARM_PMULL)) {
        return tz_crc32_pmull_arm(init, data, length);
    }
    if (hw & TZ_CRC_HW_ARM_CRC) {
        return ~tz_crc32_raw_arm(~init, data, length);
    }
#else
    (void)level;
#endif
    return ~tz_crc32_raw_sb8(~init, data, length);
}

TZ_CPU_API uint32_t tsuzuri_cpu_crc32c(uint32_t init, const uint8_t *data, int64_t length) {
    int level = tz_cpu_level();
    if (length <= 0) return init;
    int forced = atomic_load_explicit(&tz_cpu_forced_cache, memory_order_acquire);
    if (forced == TZ_CPU_BASELINE) return ~tz_crc32c_raw_sb8(~init, data, length);
#if defined(__x86_64__)
    uint32_t hw = tz_checksum_hw_flags();
    if ((hw & TZ_CRC_HW_PCLMUL) && length >= 128) {
        if (level >= TZ_CPU_AVX2) return tz_crc32c_avx2_pclmul(init, data, length);
        if (level >= TZ_CPU_SSE42) return tz_crc32c_sse42_pclmul(init, data, length);
    }
    if (level >= TZ_CPU_SSE42) return ~tz_crc32c_raw_sse42(~init, data, length);
#elif defined(__aarch64__)
    (void)level;
    uint32_t hw = tz_checksum_hw_flags();
    if ((hw & (TZ_CRC_HW_ARM_CRC | TZ_CRC_HW_ARM_PMULL)) == (TZ_CRC_HW_ARM_CRC | TZ_CRC_HW_ARM_PMULL) && length >= 128) {
        return tz_crc32c_pmull_arm(init, data, length);
    }
    if (hw & TZ_CRC_HW_ARM_CRC) {
        return ~tz_crc32c_raw_arm(~init, data, length);
    }
#else
    (void)level;
#endif
    return ~tz_crc32c_raw_sb8(~init, data, length);
}

TZ_CPU_API uint32_t tsuzuri_cpu_adler32(uint32_t init, const uint8_t *data, int64_t length) {
    (void)tz_cpu_level();
    int forced = atomic_load_explicit(&tz_cpu_forced_cache, memory_order_acquire);
    if (forced == TZ_CPU_BASELINE) return tz_adler32_scalar(init, data, length);
    TZ_CPU_PICK(tz_cpu_adler32, init, data, length);
}
"""


def format_ll_table(name: str, tables: list[list[int]]) -> str:
    rows = []
    for k in range(8):
        entries = ", ".join(f"i32 {v}" for v in tables[k])
        rows.append(f"  [256 x i32] [{entries}]")
    body = ",\n".join(rows)
    return f"@{name} = internal unnamed_addr constant [8 x [256 x i32]] [\n{body}\n], align 64\n"


def format_crc_fn(fn_name: str, table_name: str) -> str:
    return f"""
define internal i32 @{fn_name}(i32 %init, ptr readonly %data, i64 %length) nounwind {{
entry:
  %empty = icmp sle i64 %length, 0
  br i1 %empty, label %ret_init, label %start

ret_init:
  ret i32 %init

start:
  %c0 = xor i32 %init, -1
  br label %loop8.cond

loop8.cond:
  %i8 = phi i64 [ 0, %start ], [ %i8.next, %loop8.body ]
  %c8 = phi i32 [ %c0, %start ], [ %c8.next, %loop8.body ]
  %rem8 = sub i64 %length, %i8
  %has8 = icmp sge i64 %rem8, 8
  br i1 %has8, label %loop8.body, label %tail.cond

loop8.body:
  %p0 = getelementptr inbounds i8, ptr %data, i64 %i8
  %w0.raw = load i32, ptr %p0, align 1
  %i8.p4 = add nuw nsw i64 %i8, 4
  %p1 = getelementptr inbounds i8, ptr %data, i64 %i8.p4
  %w1 = load i32, ptr %p1, align 1
  %w0 = xor i32 %w0.raw, %c8

  %b0 = and i32 %w0, 255
  %s1 = lshr i32 %w0, 8
  %b1 = and i32 %s1, 255
  %s2 = lshr i32 %w0, 16
  %b2 = and i32 %s2, 255
  %b3 = lshr i32 %w0, 24

  %b4 = and i32 %w1, 255
  %s5 = lshr i32 %w1, 8
  %b5 = and i32 %s5, 255
  %s6 = lshr i32 %w1, 16
  %b6 = and i32 %s6, 255
  %b7 = lshr i32 %w1, 24

  %z0 = zext i32 %b0 to i64
  %z1 = zext i32 %b1 to i64
  %z2 = zext i32 %b2 to i64
  %z3 = zext i32 %b3 to i64
  %z4 = zext i32 %b4 to i64
  %z5 = zext i32 %b5 to i64
  %z6 = zext i32 %b6 to i64
  %z7 = zext i32 %b7 to i64

  %g0 = getelementptr inbounds [8 x [256 x i32]], ptr @{table_name}, i64 0, i64 7, i64 %z0
  %t0 = load i32, ptr %g0, align 4
  %g1 = getelementptr inbounds [8 x [256 x i32]], ptr @{table_name}, i64 0, i64 6, i64 %z1
  %t1 = load i32, ptr %g1, align 4
  %g2 = getelementptr inbounds [8 x [256 x i32]], ptr @{table_name}, i64 0, i64 5, i64 %z2
  %t2 = load i32, ptr %g2, align 4
  %g3 = getelementptr inbounds [8 x [256 x i32]], ptr @{table_name}, i64 0, i64 4, i64 %z3
  %t3 = load i32, ptr %g3, align 4
  %g4 = getelementptr inbounds [8 x [256 x i32]], ptr @{table_name}, i64 0, i64 3, i64 %z4
  %t4 = load i32, ptr %g4, align 4
  %g5 = getelementptr inbounds [8 x [256 x i32]], ptr @{table_name}, i64 0, i64 2, i64 %z5
  %t5 = load i32, ptr %g5, align 4
  %g6 = getelementptr inbounds [8 x [256 x i32]], ptr @{table_name}, i64 0, i64 1, i64 %z6
  %t6 = load i32, ptr %g6, align 4
  %g7 = getelementptr inbounds [8 x [256 x i32]], ptr @{table_name}, i64 0, i64 0, i64 %z7
  %t7 = load i32, ptr %g7, align 4

  %x01 = xor i32 %t0, %t1
  %x23 = xor i32 %t2, %t3
  %x45 = xor i32 %t4, %t5
  %x67 = xor i32 %t6, %t7
  %x0123 = xor i32 %x01, %x23
  %x4567 = xor i32 %x45, %x67
  %c8.next = xor i32 %x0123, %x4567
  %i8.next = add nuw nsw i64 %i8, 8
  br label %loop8.cond

tail.cond:
  %it = phi i64 [ %i8, %loop8.cond ], [ %it.next, %tail.body ]
  %ct = phi i32 [ %c8, %loop8.cond ], [ %ct.next, %tail.body ]
  %more = icmp slt i64 %it, %length
  br i1 %more, label %tail.body, label %done

tail.body:
  %bp = getelementptr inbounds i8, ptr %data, i64 %it
  %bv = load i8, ptr %bp, align 1
  %bz = zext i8 %bv to i32
  %cx = xor i32 %ct, %bz
  %ci = and i32 %cx, 255
  %cz = zext i32 %ci to i64
  %tg = getelementptr inbounds [8 x [256 x i32]], ptr @{table_name}, i64 0, i64 0, i64 %cz
  %tv = load i32, ptr %tg, align 4
  %cs = lshr i32 %ct, 8
  %ct.next = xor i32 %cs, %tv
  %it.next = add nuw nsw i64 %it, 1
  br label %tail.cond

done:
  %res = xor i32 %ct, -1
  ret i32 %res
}}
"""


ADLER32_SCALAR = """
define internal i32 @tz.checksum.adler32(i32 %init, ptr readonly %data, i64 %length) nounwind {
entry:
  %s1.init = and i32 %init, 65535
  %s2.init = lshr i32 %init, 16
  %empty = icmp sle i64 %length, 0
  br i1 %empty, label %finish, label %outer.cond

outer.cond:
  %pos = phi i64 [ 0, %entry ], [ %pos.end, %outer.reduce ]
  %s1 = phi i32 [ %s1.init, %entry ], [ %s1.mod, %outer.reduce ]
  %s2 = phi i32 [ %s2.init, %entry ], [ %s2.mod, %outer.reduce ]
  %rem = sub i64 %length, %pos
  %has_rem = icmp sgt i64 %rem, 0
  br i1 %has_rem, label %outer.chunk, label %finish.loop

outer.chunk:
  %gt_max = icmp sgt i64 %rem, 5552
  %chunk = select i1 %gt_max, i64 5552, i64 %rem
  %pos.end = add nuw nsw i64 %pos, %chunk
  br label %inner.cond

inner.cond:
  %idx = phi i64 [ %pos, %outer.chunk ], [ %idx.next, %inner.body ]
  %a1 = phi i32 [ %s1, %outer.chunk ], [ %a1.next, %inner.body ]
  %a2 = phi i32 [ %s2, %outer.chunk ], [ %a2.next, %inner.body ]
  %in_chunk = icmp slt i64 %idx, %pos.end
  br i1 %in_chunk, label %inner.body, label %outer.reduce

inner.body:
  %bp = getelementptr inbounds i8, ptr %data, i64 %idx
  %bv = load i8, ptr %bp, align 1
  %bz = zext i8 %bv to i32
  %a1.next = add nuw i32 %a1, %bz
  %a2.next = add nuw i32 %a2, %a1.next
  %idx.next = add nuw nsw i64 %idx, 1
  br label %inner.cond

outer.reduce:
  %s1.mod = urem i32 %a1, 65521
  %s2.mod = urem i32 %a2, 65521
  br label %outer.cond

finish.loop:
  %s2.sh = shl i32 %s2, 16
  %out.loop = or i32 %s2.sh, %s1
  ret i32 %out.loop

finish:
  %s1.f = urem i32 %s1.init, 65521
  %s2.f = urem i32 %s2.init, 65521
  %s2.fsh = shl i32 %s2.f, 16
  %out.f = or i32 %s2.fsh, %s1.f
  ret i32 %out.f
}
"""


ADLER32_V128 = """
define internal i32 @tz.checksum.adler32.hsum16(<16 x i32> %v) nounwind alwaysinline {
entry:
  %q0 = shufflevector <16 x i32> %v, <16 x i32> poison, <4 x i32> <i32 0, i32 1, i32 2, i32 3>
  %q1 = shufflevector <16 x i32> %v, <16 x i32> poison, <4 x i32> <i32 4, i32 5, i32 6, i32 7>
  %q2 = shufflevector <16 x i32> %v, <16 x i32> poison, <4 x i32> <i32 8, i32 9, i32 10, i32 11>
  %q3 = shufflevector <16 x i32> %v, <16 x i32> poison, <4 x i32> <i32 12, i32 13, i32 14, i32 15>
  %s01 = add <4 x i32> %q0, %q1
  %s23 = add <4 x i32> %q2, %q3
  %s4 = add <4 x i32> %s01, %s23
  %p0 = shufflevector <4 x i32> %s4, <4 x i32> poison, <2 x i32> <i32 0, i32 1>
  %p1 = shufflevector <4 x i32> %s4, <4 x i32> poison, <2 x i32> <i32 2, i32 3>
  %s2 = add <2 x i32> %p0, %p1
  %e0 = extractelement <2 x i32> %s2, i32 0
  %e1 = extractelement <2 x i32> %s2, i32 1
  %sum = add i32 %e0, %e1
  ret i32 %sum
}

define internal i32 @tz.checksum.adler32(i32 %init, ptr readonly %data, i64 %length) nounwind {
entry:
  %s1.raw = and i32 %init, 65535
  %s2.raw = lshr i32 %init, 16
  %s1.init = urem i32 %s1.raw, 65521
  %s2.init = urem i32 %s2.raw, 65521
  %empty = icmp sle i64 %length, 0
  br i1 %empty, label %done.empty, label %simd.epoch

done.empty:
  %s2.esh = shl i32 %s2.init, 16
  %out.e = or i32 %s2.esh, %s1.init
  ret i32 %out.e

simd.epoch:
  %pos = phi i64 [ 0, %entry ], [ %pos.next, %simd.reduce ]
  %s1 = phi i32 [ %s1.init, %entry ], [ %s1.next, %simd.reduce ]
  %s2 = phi i32 [ %s2.init, %entry ], [ %s2.next, %simd.reduce ]
  %rem = sub i64 %length, %pos
  %blocks.avail = sdiv i64 %rem, 16
  %has.simd = icmp sgt i64 %blocks.avail, 0
  br i1 %has.simd, label %simd.setup, label %tail.cond

simd.setup:
  %gt255 = icmp sgt i64 %blocks.avail, 255
  %blocks = select i1 %gt255, i64 255, i64 %blocks.avail
  br label %simd.loop

simd.loop:
  %blk = phi i64 [ 0, %simd.setup ], [ %blk.next, %simd.loop ]
  %pcur = phi i64 [ %pos, %simd.setup ], [ %pcur.next, %simd.loop ]
  %vcol = phi <16 x i16> [ zeroinitializer, %simd.setup ], [ %vcol.next, %simd.loop ]
  %vps = phi <16 x i32> [ zeroinitializer, %simd.setup ], [ %vps.next, %simd.loop ]
  %vp = getelementptr inbounds i8, ptr %data, i64 %pcur
  %vb = load <16 x i8>, ptr %vp, align 1
  %vw16 = zext <16 x i8> %vb to <16 x i16>
  %vcol.z32 = zext <16 x i16> %vcol to <16 x i32>
  %vps.next = add <16 x i32> %vps, %vcol.z32
  %vcol.next = add <16 x i16> %vcol, %vw16
  %pcur.next = add nuw nsw i64 %pcur, 16
  %blk.next = add nuw nsw i64 %blk, 1
  %cont = icmp slt i64 %blk.next, %blocks
  br i1 %cont, label %simd.loop, label %simd.reduce

simd.reduce:
  %pos.next = phi i64 [ %pcur.next, %simd.loop ]
  %vcol.fin = zext <16 x i16> %vcol.next to <16 x i32>
  %sum.bytes = call i32 @tz.checksum.adler32.hsum16(<16 x i32> %vcol.fin)
  %sum.ps = call i32 @tz.checksum.adler32.hsum16(<16 x i32> %vps.next)
  %vw = mul <16 x i32> %vcol.fin, <i32 16, i32 15, i32 14, i32 13, i32 12, i32 11, i32 10, i32 9, i32 8, i32 7, i32 6, i32 5, i32 4, i32 3, i32 2, i32 1>
  %sum.w = call i32 @tz.checksum.adler32.hsum16(<16 x i32> %vw)

  %m.bytes = shl nuw nsw i64 %blocks, 4
  %s1.64 = zext i32 %s1 to i64
  %s2.64 = zext i32 %s2 to i64
  %sum.bytes.64 = zext i32 %sum.bytes to i64
  %sum.ps.64 = zext i32 %sum.ps to i64
  %sum.w.64 = zext i32 %sum.w to i64

  %term.ms1 = mul nuw i64 %m.bytes, %s1.64
  %term.16ps = shl nuw i64 %sum.ps.64, 4
  %t0 = add nuw i64 %s2.64, %term.ms1
  %t1 = add nuw i64 %t0, %term.16ps
  %t2 = add nuw i64 %t1, %sum.w.64
  %s2.rem64 = urem i64 %t2, 65521
  %s2.next = trunc i64 %s2.rem64 to i32

  %s1.sum64 = add nuw i64 %s1.64, %sum.bytes.64
  %s1.rem64 = urem i64 %s1.sum64, 65521
  %s1.next = trunc i64 %s1.rem64 to i32
  br label %simd.epoch

tail.cond:
  %it = phi i64 [ %pos, %simd.epoch ], [ %it.next, %tail.body ]
  %ts1 = phi i32 [ %s1, %simd.epoch ], [ %ts1.next, %tail.body ]
  %ts2 = phi i32 [ %s2, %simd.epoch ], [ %ts2.next, %tail.body ]
  %tmore = icmp slt i64 %it, %length
  br i1 %tmore, label %tail.body, label %tail.done

tail.body:
  %tbp = getelementptr inbounds i8, ptr %data, i64 %it
  %tbv = load i8, ptr %tbp, align 1
  %tbz = zext i8 %tbv to i32
  %ts1.next = add nuw i32 %ts1, %tbz
  %ts2.next = add nuw i32 %ts2, %ts1.next
  %it.next = add nuw nsw i64 %it, 1
  br label %tail.cond

tail.done:
  %fs1 = urem i32 %ts1, 65521
  %fs2 = urem i32 %ts2, 65521
  %fs2.sh = shl i32 %fs2, 16
  %fout = or i32 %fs2.sh, %fs1
  ret i32 %fout
}
"""


CHECKSUM_CPU = """\
; Generated by src/runtime/generate_checksum.py (D21). Do not edit by hand.

declare i32 @tsuzuri_cpu_crc32(i32, ptr, i64) nounwind readonly
declare i32 @tsuzuri_cpu_crc32c(i32, ptr, i64) nounwind readonly
declare i32 @tsuzuri_cpu_adler32(i32, ptr, i64) nounwind readonly

define internal i32 @tz.checksum.crc32(i32 %init, ptr readonly %data, i64 %length) nounwind alwaysinline {
entry:
  %r = call i32 @tsuzuri_cpu_crc32(i32 %init, ptr %data, i64 %length)
  ret i32 %r
}

define internal i32 @tz.checksum.crc32c(i32 %init, ptr readonly %data, i64 %length) nounwind alwaysinline {
entry:
  %r = call i32 @tsuzuri_cpu_crc32c(i32 %init, ptr %data, i64 %length)
  ret i32 %r
}

define internal i32 @tz.checksum.adler32(i32 %init, ptr readonly %data, i64 %length) nounwind alwaysinline {
entry:
  %r = call i32 @tsuzuri_cpu_adler32(i32 %init, ptr %data, i64 %length)
  ret i32 %r
}
"""


def main() -> None:
    out_dir = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT
    out_dir.mkdir(parents=True, exist_ok=True)
    header = "; Generated by src/runtime/generate_checksum.py (D21). Do not edit by hand.\n\n"
    t_ieee = make_slice_by_8(POLY_CRC32)
    t_cast = make_slice_by_8(POLY_CRC32C)
    common = (
        header
        + format_ll_table("tz.checksum.crc32_table", t_ieee)
        + "\n"
        + format_ll_table("tz.checksum.crc32c_table", t_cast)
        + format_crc_fn("tz.checksum.crc32", "tz.checksum.crc32_table")
        + format_crc_fn("tz.checksum.crc32c", "tz.checksum.crc32c_table")
    )
    (out_dir / "checksum_scalar.ll").write_text(common + ADLER32_SCALAR, encoding="utf-8", newline="\n")
    (out_dir / "checksum_v128.ll").write_text(common + ADLER32_V128, encoding="utf-8", newline="\n")
    (out_dir / "checksum_cpu.ll").write_text(CHECKSUM_CPU, encoding="utf-8", newline="\n")

    cpu_text = (ROOT / "cpu.c").read_text(encoding="utf-8")
    begin_marker = "/* BEGIN GENERATED CHECKSUM (D21) */"
    end_marker = "/* END GENERATED CHECKSUM (D21) */"
    c_section = (
        begin_marker
        + "\n"
        + format_c_table("tz_crc32_tab", t_ieee)
        + "\n"
        + format_c_table("tz_crc32c_tab", t_cast)
        + CPU_C_CHECKSUM_BODY
        + end_marker
        + "\n"
    )
    if begin_marker in cpu_text and end_marker in cpu_text:
        pre = cpu_text.split(begin_marker)[0]
        post = cpu_text.split(end_marker)[1].lstrip("\n")
        cpu_text = pre + c_section + post
    else:
        cpu_text = cpu_text.rstrip() + "\n\n" + c_section
    (out_dir / "cpu.c").write_text(cpu_text, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
