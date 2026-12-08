#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#if defined(_WIN32)
#define _CRT_SECURE_NO_WARNINGS
#endif
#include <stdint.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* The kernels are Clang vector code: the vector extension, __builtin_reduce_*, and
   __builtin_elementwise_* become typed LLVM intrinsics on every target (F08 D3). */
#if !defined(__clang__) || !defined(__has_builtin)
#error "Tsuzuri CPU runtime requires Clang vector builtins"
#elif !__has_builtin(__builtin_reduce_add) || !__has_builtin(__builtin_reduce_min) \
    || !__has_builtin(__builtin_reduce_or) || !__has_builtin(__builtin_elementwise_min)
#error "Tsuzuri CPU runtime requires Clang vector builtins"
#endif

#if defined(__x86_64__) || defined(__i386__)
#define TZ_CPU_X86 1
#include <cpuid.h>
#else
#define TZ_CPU_X86 0
#endif

/* SVE is detected through the Linux auxiliary vector; other AArch64 systems report none. */
#if defined(__aarch64__) && defined(__linux__)
#define TZ_CPU_ARM_LINUX 1
unsigned long getauxval(unsigned long type);
#else
#define TZ_CPU_ARM_LINUX 0
#endif

#if defined(_WIN32)
#define TZ_CPU_API
#else
#define TZ_CPU_API __attribute__((weak, visibility("hidden")))
#endif

/* Levels: the value of tsuzuri_cpu_variant and the clone a kernel runs. */
#define TZ_CPU_BASELINE 0
#define TZ_CPU_SSE42 1
#define TZ_CPU_AVX2 2
#define TZ_CPU_AVX512 3
#define TZ_CPU_SVE 4
#define TZ_CPU_SVE2 5

/* Feature bits of tsuzuri_cpu_features. */
#define TZ_CPU_HAS_SSE42 UINT64_C(1)
#define TZ_CPU_HAS_AVX2 UINT64_C(2)
#define TZ_CPU_HAS_AVX512 UINT64_C(4)
#define TZ_CPU_HAS_SVE (UINT64_C(1) << 16)
#define TZ_CPU_HAS_SVE2 (UINT64_C(1) << 17)

/* Strict CPUID + XCR0 feature bit decoding for x86-64 levels (F08, NC13 Phase 1, F21):
   - Level 1 (sse4.2): CPUID.01H:ECX SSE4.2 (bit 20) and POPCNT (bit 23).
   - Level 2 (avx2, x86-64-v3): Level 1 plus FMA3 (01H:ECX bit 12), OSXSAVE (bit 27), AVX (bit 28),
     XCR0 XMM+YMM (0x6), CPUID.07H:EBX BMI1 (bit 3), AVX2 (bit 5), BMI2 (bit 8), and
     CPUID.80000001H:ECX LZCNT (bit 5).
   - Level 3 (avx512, x86-64-v4): Level 2 plus CPUID.07H:EBX AVX-512 F/DQ/CD/BW/VL and XCR0 0xE6. */
static uint64_t tz_cpu_decode(unsigned features, unsigned extended, unsigned ext_features, uint64_t xcr0) {
    unsigned sse42_bits = (1u << 20) | (1u << 23);
    if ((features & sse42_bits) != sse42_bits) return 0;
    uint64_t result = TZ_CPU_HAS_SSE42;
    unsigned avx_ecx = (1u << 12) | (1u << 27) | (1u << 28);
    unsigned avx2_ebx = (1u << 3) | (1u << 5) | (1u << 8);
    if ((features & avx_ecx) == avx_ecx
        && (xcr0 & 6) == 6
        && (extended & avx2_ebx) == avx2_ebx
        && (ext_features & (1u << 5)) != 0) {
        result |= TZ_CPU_HAS_AVX2;
        unsigned avx512 = (1u << 16) | (1u << 17) | (1u << 28) | (1u << 30) | (1u << 31);
        if ((extended & avx512) == avx512 && (xcr0 & 0xE6) == 0xE6) result |= TZ_CPU_HAS_AVX512;
    }
    return result;
}

/* Linux AArch64 HWCAP_SVE is bit 22 of AT_HWCAP; HWCAP2_SVE2 is bit 1 of AT_HWCAP2. */
__attribute__((unused)) static uint64_t tz_cpu_decode_arm(unsigned long hwcap, unsigned long hwcap2) {
    uint64_t result = 0;
    if (hwcap & (1ul << 22)) {
        result |= TZ_CPU_HAS_SVE;
        if (hwcap2 & (1ul << 1)) result |= TZ_CPU_HAS_SVE2;
    }
    return result;
}

TZ_CPU_API uint64_t tsuzuri_cpu_features(void) {
    static _Atomic uint64_t cached = UINT64_MAX;
    uint64_t value = atomic_load_explicit(&cached, memory_order_acquire);
    if (value != UINT64_MAX) return value;
    unsigned features = 0;
    unsigned extended = 0;
    unsigned ext_features = 0;
    uint64_t xcr0 = 0;
#if TZ_CPU_X86
    unsigned eax, ebx, ecx, edx;
    unsigned maximum = __get_cpuid_max(0, NULL);
    if (maximum >= 1) {
        __cpuid_count(1, 0, eax, ebx, ecx, edx);
        features = ecx;
        if ((ecx & (1u << 27)) && (ecx & (1u << 28))) {
            unsigned low, high;
            __asm__("xgetbv" : "=a"(low), "=d"(high) : "c"(0));
            xcr0 = ((uint64_t)high << 32) | low;
        }
    }
    if (maximum >= 7) { __cpuid_count(7, 0, eax, ebx, ecx, edx); extended = ebx; }
    unsigned ext_maximum = __get_cpuid_max(0x80000000u, NULL);
    if (ext_maximum >= 0x80000001u) {
        __cpuid_count(0x80000001u, 0, eax, ebx, ecx, edx);
        ext_features = ecx;
    }
#endif
    value = tz_cpu_decode(features, extended, ext_features, xcr0);
#if TZ_CPU_ARM_LINUX
    value |= tz_cpu_decode_arm(getauxval(16), getauxval(26));
#endif
    atomic_store_explicit(&cached, value, memory_order_release);
    return value;
}

#if defined(__APPLE__) && defined(TZ_REPORT_OSLOG)
/* M19, src/runtime/oslog-darwin.c: an Apple executable whose standard error is closed or /dev/null
   sends the report to unified logging. Only the driver's unit of an executable defines the macro. */
int32_t tsuzuri_report_to_log(void);
void tsuzuri_report_whole(int32_t category, const char *text, int64_t length);
#endif

static _Noreturn void tz_cpu_unavailable(void) {
#if defined(__APPLE__) && defined(TZ_REPORT_OSLOG)
    if (tsuzuri_report_to_log()) {
        static const char message[] = "Tsuzuri CPU runtime: requested variant is unavailable or unknown\n";
        tsuzuri_report_whole(1, message, (int64_t)(sizeof message - 1));
        abort();
    }
#endif
    fputs("Tsuzuri CPU runtime: requested variant is unavailable or unknown\n", stderr);
    abort();
}

/* The feature a level needs; 0 for the baseline, which every CPU runs. */
static uint64_t tz_cpu_feature(int level) {
    switch (level) {
    case TZ_CPU_SSE42: return TZ_CPU_HAS_SSE42;
    case TZ_CPU_AVX2: return TZ_CPU_HAS_AVX2;
    case TZ_CPU_AVX512: return TZ_CPU_HAS_AVX512;
    case TZ_CPU_SVE: return TZ_CPU_HAS_SVE;
    case TZ_CPU_SVE2: return TZ_CPU_HAS_SVE2;
    default: return 0;
    }
}

/* The level TSUZURI_CPU_FORCE names, -2 when it is unset, or -1 when the CPU lacks it or the
   name is unknown. */
static int tz_cpu_forced_level(uint64_t features, const char *forced) {
    static const char *const names[] = { "baseline", "sse4.2", "avx2", "avx512", "sve", "sve2" };
    if (!forced) return -2;
    for (int level = TZ_CPU_BASELINE; level <= TZ_CPU_SVE2; ++level) {
        if (strcmp(forced, names[level]) == 0) {
            uint64_t feature = tz_cpu_feature(level);
            return (features & feature) == feature ? level : -1;
        }
    }
    return -1;
}

/* The kernels' level: TSUZURI_CPU_FORCE, or the best of SSE4.2 and AVX2. AVX-512 and SVE run
   only when forced, until they are measured (F08 D9). */
static int tz_cpu_select(uint64_t features, const char *forced) {
    int level = tz_cpu_forced_level(features, forced);
    if (level != -2) return level;
    if (features & TZ_CPU_HAS_AVX2) return TZ_CPU_AVX2;
    if (features & TZ_CPU_HAS_SSE42) return TZ_CPU_SSE42;
    return TZ_CPU_BASELINE;
}

/* TSUZURI_CPU_FORCE's level as tz_cpu_forced_level reported it, stored before the level is. */
static _Atomic int tz_cpu_forced_cache = -2;

/* Decided once: TSUZURI_CPU_FORCE is read on the first kernel call. */
static int tz_cpu_level(void) {
    static _Atomic int cached = -1;
    int level = atomic_load_explicit(&cached, memory_order_acquire);
    if (level >= 0) return level;
    uint64_t features = tsuzuri_cpu_features();
    const char *forced = getenv("TSUZURI_CPU_FORCE");
    level = tz_cpu_select(features, forced);
    if (level < 0) tz_cpu_unavailable();
    atomic_store_explicit(&tz_cpu_forced_cache, tz_cpu_forced_level(features, forced), memory_order_release);
    int expected = -1;
    if (!atomic_compare_exchange_strong_explicit(&cached, &expected, level, memory_order_acq_rel, memory_order_acquire)) level = expected;
    return level;
}

/* Whether code for `level` may run when TSUZURI_CPU_FORCE names `forced`: the same family
   (x86 or SVE), and no newer than the forced level. */
static int tz_cpu_within(int level, int forced) {
    int x86 = level >= TZ_CPU_SSE42 && level <= TZ_CPU_AVX512;
    int forced_x86 = forced >= TZ_CPU_SSE42 && forced <= TZ_CPU_AVX512;
    int arm = level >= TZ_CPU_SVE;
    int forced_arm = forced >= TZ_CPU_SVE;
    return ((x86 && forced_x86) || (arm && forced_arm)) && level <= forced;
}

/* A sum adds in the unsigned type, so it wraps without undefined behavior; addition is
   associative, so lane sums equal the left-to-right sum bit for bit. Blocks are read with
   memcpy only while a whole block remains. Four accumulators keep four blocks in flight, as
   one would wait for each add. */
#define TZ_CPU_SUM(NAME, T, U, BYTES, ATTR) \
    ATTR static T NAME(const T *values, int64_t length) { \
        typedef U tz_vector __attribute__((vector_size(BYTES))); \
        enum { lanes = BYTES / sizeof(T) }; \
        tz_vector first = {0}, second = {0}, third = {0}, fourth = {0}; \
        int64_t index = 0; \
        for (; length - index >= 4 * lanes; index += 4 * lanes) { \
            tz_vector block[4]; \
            memcpy(block, values + index, 4 * BYTES); \
            first += block[0]; \
            second += block[1]; \
            third += block[2]; \
            fourth += block[3]; \
        } \
        for (; length - index >= lanes; index += lanes) { \
            tz_vector value; \
            memcpy(&value, values + index, BYTES); \
            first += value; \
        } \
        U result = __builtin_reduce_add((first + second) + (third + fourth)); \
        for (; index < length; ++index) result += (U)values[index]; \
        return (T)result; \
    }

/* The first position of the minimum (BETTER `<`) or maximum (`>`): the value is unique whatever
   the order, so a second scan finds the same index as the strict left-to-right scan. The
   element type's signedness selects the signed or unsigned comparison. Both scans take four
   blocks at a time, like the sum. */
#define TZ_CPU_BEST(NAME, T, BYTES, ATTR, BETTER, ELEMENTWISE, REDUCE) \
    ATTR static int64_t NAME(const T *values, int64_t length) { \
        typedef T tz_vector __attribute__((vector_size(BYTES))); \
        enum { lanes = BYTES / sizeof(T) }; \
        if (length <= 0) return 0; \
        T best = values[0]; \
        int64_t index = 0; \
        if (length >= lanes) { \
            tz_vector first, second, third, fourth; \
            memcpy(&first, values, BYTES); \
            second = third = fourth = first; \
            for (index = lanes; length - index >= 4 * lanes; index += 4 * lanes) { \
                tz_vector block[4]; \
                memcpy(block, values + index, 4 * BYTES); \
                first = ELEMENTWISE(first, block[0]); \
                second = ELEMENTWISE(second, block[1]); \
                third = ELEMENTWISE(third, block[2]); \
                fourth = ELEMENTWISE(fourth, block[3]); \
            } \
            for (; length - index >= lanes; index += lanes) { \
                tz_vector value; \
                memcpy(&value, values + index, BYTES); \
                first = ELEMENTWISE(first, value); \
            } \
            best = REDUCE(ELEMENTWISE(ELEMENTWISE(first, second), ELEMENTWISE(third, fourth))); \
        } \
        for (; index < length; ++index) if (values[index] BETTER best) best = values[index]; \
        for (index = 0; length - index >= 4 * lanes; index += 4 * lanes) { \
            tz_vector block[4]; \
            memcpy(block, values + index, 4 * BYTES); \
            if (__builtin_reduce_or((block[0] == best) | (block[1] == best) | (block[2] == best) | (block[3] == best))) break; \
        } \
        for (; length - index >= lanes; index += lanes) { \
            tz_vector value; \
            memcpy(&value, values + index, BYTES); \
            if (__builtin_reduce_or(value == best)) break; \
        } \
        while (values[index] != best) ++index; \
        return index; \
    }

#define TZ_CPU_MIN(NAME, T, BYTES, ATTR) TZ_CPU_BEST(NAME, T, BYTES, ATTR, <, __builtin_elementwise_min, __builtin_reduce_min)
#define TZ_CPU_MAX(NAME, T, BYTES, ATTR) TZ_CPU_BEST(NAME, T, BYTES, ATTR, >, __builtin_elementwise_max, __builtin_reduce_max)

/* The 20 kernels of one level, named tz_cpu_<operation>_<type>_<level>. */
#define TZ_CPU_LEVEL_KERNELS(LEVEL, BYTES, ATTR) \
    TZ_CPU_SUM(tz_cpu_sum_i8_##LEVEL, int8_t, uint8_t, BYTES, ATTR) \
    TZ_CPU_SUM(tz_cpu_sum_i16_##LEVEL, int16_t, uint16_t, BYTES, ATTR) \
    TZ_CPU_SUM(tz_cpu_sum_i32_##LEVEL, int32_t, uint32_t, BYTES, ATTR) \
    TZ_CPU_SUM(tz_cpu_sum_i64_##LEVEL, int64_t, uint64_t, BYTES, ATTR) \
    TZ_CPU_MIN(tz_cpu_min_i8_##LEVEL, int8_t, BYTES, ATTR) \
    TZ_CPU_MIN(tz_cpu_min_i16_##LEVEL, int16_t, BYTES, ATTR) \
    TZ_CPU_MIN(tz_cpu_min_i32_##LEVEL, int32_t, BYTES, ATTR) \
    TZ_CPU_MIN(tz_cpu_min_i64_##LEVEL, int64_t, BYTES, ATTR) \
    TZ_CPU_MIN(tz_cpu_min_i8u_##LEVEL, uint8_t, BYTES, ATTR) \
    TZ_CPU_MIN(tz_cpu_min_i16u_##LEVEL, uint16_t, BYTES, ATTR) \
    TZ_CPU_MIN(tz_cpu_min_i32u_##LEVEL, uint32_t, BYTES, ATTR) \
    TZ_CPU_MIN(tz_cpu_min_i64u_##LEVEL, uint64_t, BYTES, ATTR) \
    TZ_CPU_MAX(tz_cpu_max_i8_##LEVEL, int8_t, BYTES, ATTR) \
    TZ_CPU_MAX(tz_cpu_max_i16_##LEVEL, int16_t, BYTES, ATTR) \
    TZ_CPU_MAX(tz_cpu_max_i32_##LEVEL, int32_t, BYTES, ATTR) \
    TZ_CPU_MAX(tz_cpu_max_i64_##LEVEL, int64_t, BYTES, ATTR) \
    TZ_CPU_MAX(tz_cpu_max_i8u_##LEVEL, uint8_t, BYTES, ATTR) \
    TZ_CPU_MAX(tz_cpu_max_i16u_##LEVEL, uint16_t, BYTES, ATTR) \
    TZ_CPU_MAX(tz_cpu_max_i32u_##LEVEL, uint32_t, BYTES, ATTR) \
    TZ_CPU_MAX(tz_cpu_max_i64u_##LEVEL, uint64_t, BYTES, ATTR)

/* The baseline is the target's own 128-bit vectors: NEON on AArch64, SSE2 (SSE4.1 on macOS)
   on x86-64. */
TZ_CPU_LEVEL_KERNELS(baseline, 16, __attribute__((noinline)))

#if TZ_CPU_X86
#define TZ_CPU_TARGET_SSE42 __attribute__((target("sse4.2,popcnt"), noinline))
#define TZ_CPU_TARGET_AVX2 __attribute__((target("sse4.2,popcnt,avx,avx2,fma,bmi,bmi2,lzcnt"), noinline))
#define TZ_CPU_TARGET_AVX512 __attribute__((target("sse4.2,popcnt,avx,avx2,fma,bmi,bmi2,lzcnt,avx512f,avx512bw,avx512cd,avx512dq,avx512vl"), noinline))
TZ_CPU_LEVEL_KERNELS(sse42, 16, TZ_CPU_TARGET_SSE42)
TZ_CPU_LEVEL_KERNELS(avx2, 32, TZ_CPU_TARGET_AVX2)
TZ_CPU_LEVEL_KERNELS(avx512, 64, TZ_CPU_TARGET_AVX512)

/* Returns the kernel of the current level. */
#define TZ_CPU_PICK(name, ...) \
    switch (tz_cpu_level()) { \
    case TZ_CPU_AVX512: return name##_avx512(__VA_ARGS__); \
    case TZ_CPU_AVX2: return name##_avx2(__VA_ARGS__); \
    case TZ_CPU_SSE42: return name##_sse42(__VA_ARGS__); \
    default: return name##_baseline(__VA_ARGS__); \
    }
#else
/* The level still validates TSUZURI_CPU_FORCE; SVE has no kernel of its own yet. */
#define TZ_CPU_PICK(name, ...) \
    do { \
        (void)tz_cpu_level(); \
        return name##_baseline(__VA_ARGS__); \
    } while (0)
#endif

TZ_CPU_API int tsuzuri_cpu_variant(void) {
    return tz_cpu_level();
}

#define TZ_CPU_ENTRY(OPERATION, TYPE, T, RESULT) \
    TZ_CPU_API RESULT tsuzuri_cpu_##OPERATION##_##TYPE(const T *values, int64_t length) { \
        if (length < 0) abort(); \
        TZ_CPU_PICK(tz_cpu_##OPERATION##_##TYPE, values, length); \
    }

TZ_CPU_ENTRY(sum, i8, int8_t, int8_t)
TZ_CPU_ENTRY(sum, i16, int16_t, int16_t)
TZ_CPU_ENTRY(sum, i32, int32_t, int32_t)
TZ_CPU_ENTRY(sum, i64, int64_t, int64_t)
TZ_CPU_ENTRY(min, i8, int8_t, int64_t)
TZ_CPU_ENTRY(min, i16, int16_t, int64_t)
TZ_CPU_ENTRY(min, i32, int32_t, int64_t)
TZ_CPU_ENTRY(min, i64, int64_t, int64_t)
TZ_CPU_ENTRY(min, i8u, uint8_t, int64_t)
TZ_CPU_ENTRY(min, i16u, uint16_t, int64_t)
TZ_CPU_ENTRY(min, i32u, uint32_t, int64_t)
TZ_CPU_ENTRY(min, i64u, uint64_t, int64_t)
TZ_CPU_ENTRY(max, i8, int8_t, int64_t)
TZ_CPU_ENTRY(max, i16, int16_t, int64_t)
TZ_CPU_ENTRY(max, i32, int32_t, int64_t)
TZ_CPU_ENTRY(max, i64, int64_t, int64_t)
TZ_CPU_ENTRY(max, i8u, uint8_t, int64_t)
TZ_CPU_ENTRY(max, i16u, uint16_t, int64_t)
TZ_CPU_ENTRY(max, i32u, uint32_t, int64_t)
TZ_CPU_ENTRY(max, i64u, uint64_t, int64_t)

/* 32-bit Shift-DFA for UTF-8 validation (PR29): 12 valid states (ACC=2, SYNC=16) + 20 closed error states. */
static const uint32_t tz_utf8_dfa[256] = {
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au, 0xcae2bb8au,
    0xaef05f22u, 0xaef05f22u, 0xaef05f22u, 0xaef05f22u, 0xaef05f22u, 0xaef05f22u, 0xaef05f22u, 0xaef05f22u,
    0xaef05f22u, 0xaef05f22u, 0xaef05f22u, 0xaef05f22u, 0xaef05f22u, 0xaef05f22u, 0xaef05f22u, 0xaef05f22u,
    0xbff05f22u, 0xbff05f22u, 0xbff05f22u, 0xbff05f22u, 0xbff05f22u, 0xbff05f22u, 0xbff05f22u, 0xbff05f22u,
    0xbff05f22u, 0xbff05f22u, 0xbff05f22u, 0xbff05f22u, 0xbff05f22u, 0xbff05f22u, 0xbff05f22u, 0xbff05f22u,
    0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u,
    0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u,
    0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u,
    0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u, 0xbf905f22u,
    0xc6318cbbu, 0xc6318cbbu, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u,
    0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u,
    0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u,
    0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u, 0xcb8dc637u,
    0xc6565dd9u, 0xc8c7771du, 0xc8c7771du, 0xc8c7771du, 0xc8c7771du, 0xc8c7771du, 0xc8c7771du, 0xc8c7771du,
    0xc8c7771du, 0xc8c7771du, 0xc8c7771du, 0xc8c7771du, 0xc8c7771du, 0xc63318ccu, 0xc8c7771du, 0xc8c7771du,
    0xcbbaeeebu, 0xc8c97725u, 0xc8c97725u, 0xc8c97725u, 0xc6546551u, 0xc6318cbbu, 0xc6318cbbu, 0xc6318cbbu,
    0xc6318cbbu, 0xc6318cbbu, 0xc6318cbbu, 0xc6318cbbu, 0xc6318cbbu, 0xc6318cbbu, 0xc6318cbbu, 0xc6318cbbu,
};

static inline int tz_utf8_validate_dfa(const uint8_t *s, uint64_t n) {
    uint32_t state = 2u;
    for (uint64_t i = 0; i < n; ++i) {
        state = tz_utf8_dfa[s[i]] >> (state & 31u);
    }
    return (state & 31u) == 2u;
}

/* UTF conversions share one validating/counting pass and one writing pass.
   output == NULL never writes; a conversion allocates only after validation.
   Validation/counting carry incomplete trailing bytes across SIMD windows (PR29);
   writing decodes mixed windows locally before resuming SIMD. */
static inline int tz_utf8_decode_one(
    const uint8_t *s, uint64_t n, uint64_t *index, uint16_t *output, uint64_t *count
) {
    uint64_t i = *index;
    uint32_t b0 = s[i];
    if (b0 < 128u) {
        if (output) output[*count] = (uint16_t)b0;
        *index = i + 1;
        *count += 1;
        return 1;
    }
    if (b0 >= 194u && b0 <= 223u) {
        if (n - i < 2u) return 0;
        uint32_t b1 = s[i + 1];
        if ((b1 & 192u) != 128u) return 0;
        if (output) output[*count] = (uint16_t)(((b0 & 31u) << 6) | (b1 & 63u));
        *index = i + 2;
        *count += 1;
        return 1;
    }
    if (b0 >= 224u && b0 <= 239u) {
        if (n - i < 3u) return 0;
        uint32_t b1 = s[i + 1], b2 = s[i + 2];
        if (((b1 & 192u) != 128u) | ((b2 & 192u) != 128u)) return 0;
        uint32_t scalar = ((b0 & 15u) << 12) | ((b1 & 63u) << 6) | (b2 & 63u);
        if (scalar < 2048u || (scalar - 0xd800u) < 2048u) return 0;
        if (output) output[*count] = (uint16_t)scalar;
        *index = i + 3;
        *count += 1;
        return 1;
    }
    if (b0 >= 240u && b0 <= 244u) {
        if (n - i < 4u) return 0;
        uint32_t b1 = s[i + 1], b2 = s[i + 2], b3 = s[i + 3];
        if (((b1 & 192u) != 128u) | ((b2 & 192u) != 128u) | ((b3 & 192u) != 128u)) return 0;
        uint32_t scalar = ((b0 & 7u) << 18) | ((b1 & 63u) << 12) | ((b2 & 63u) << 6) | (b3 & 63u);
        if (scalar < 65536u || scalar > 0x10ffffu) return 0;
        if (output) {
            scalar -= 65536u;
            output[*count] = (uint16_t)(0xd800u + (scalar >> 10));
            output[*count + 1] = (uint16_t)(0xdc00u + (scalar & 1023u));
        }
        *index = i + 4;
        *count += 2;
        return 1;
    }
    return 0;
}

#define TZ_CPU_UTF8_SCAN(NAME, BYTES, ATTR, VALIDATE) \
    ATTR static int64_t NAME(const uint8_t *source, uint64_t length) { \
        typedef uint8_t vector __attribute__((ext_vector_type(BYTES))); \
        typedef int8_t svector __attribute__((ext_vector_type(BYTES))); \
        const int validate = (VALIDATE); \
        uint64_t i = 0, count = 0; \
        if (!validate && length > UINT64_C(27021597764222973)) return -1; \
        svector sprev = (svector)(-128); \
        int may_inc = 0; \
        while (length - i >= BYTES) { \
            vector v; memcpy(&v, source + i, BYTES); \
            if (!__builtin_reduce_or((vector)((svector)v < (svector)0))) { \
                if (may_inc) { \
                    uint8_t t1 = source[i - 1], t2 = source[i - 2], t3 = source[i - 3]; \
                    if (t1 >= 194 || t2 >= 224 || t3 >= 240) return -1; \
                    sprev = (svector)(-128); \
                    may_inc = 0; \
                } \
                i += BYTES; \
                if (!validate) { \
                    count += BYTES; \
                    if (count > UINT64_C(9007199254740991)) return -1; \
                } \
                continue; \
            } \
            svector sv = (svector)(v ^ (vector)0x80); \
            svector sp1, sp2, sp3; \
            sp1[0] = sprev[BYTES - 1]; \
            for (unsigned j = 1; j < BYTES; ++j) sp1[j] = sv[j - 1]; \
            sp2[0] = sprev[BYTES - 2]; sp2[1] = sprev[BYTES - 1]; \
            for (unsigned j = 2; j < BYTES; ++j) sp2[j] = sv[j - 2]; \
            sp3[0] = sprev[BYTES - 3]; sp3[1] = sprev[BYTES - 2]; sp3[2] = sprev[BYTES - 1]; \
            for (unsigned j = 3; j < BYTES; ++j) sp3[j] = sv[j - 3]; \
            svector expected = (svector)(sp1 > (svector)65) \
                | (svector)(sp2 > (svector)95) \
                | (svector)(sp3 > (svector)111); \
            svector actual = (svector)((svector)v < (svector)(-64)); \
            svector bad = expected ^ actual; \
            bad |= (svector)((sv & (svector)(-2)) == (svector)64) | (svector)(sv > (svector)116); \
            bad |= (svector)(sp1 == (svector)96) & (svector)(sv < (svector)32); \
            bad |= (svector)(sp1 == (svector)109) & (svector)(sv > (svector)31); \
            bad |= (svector)(sp1 == (svector)112) & (svector)(sv < (svector)16); \
            bad |= (svector)(sp1 == (svector)116) & (svector)(sv > (svector)15); \
            if (__builtin_reduce_or((vector)bad)) return -1; \
            if (!validate) { \
                vector widths = (vector)((svector)1 + actual - (svector)(sv > (svector)111)); \
                count += __builtin_reduce_add(widths); \
                if (count > UINT64_C(9007199254740991)) return -1; \
            } \
            sprev = sv; \
            may_inc = 1; \
            i += BYTES; \
        } \
        if (may_inc) { \
            uint8_t t1 = source[i - 1], t2 = source[i - 2], t3 = source[i - 3]; \
            unsigned trim = t1 >= 194 ? 1 : t2 >= 224 ? 2 : t3 >= 240 ? 3 : 0; \
            if (trim) { \
                i -= trim; \
                if (!validate) count -= 1u + (source[i] >= 240); \
            } \
        } \
        if (validate) return tz_utf8_validate_dfa(source + i, length - i) ? 0 : -1; \
        while (i < length) { \
            if (!tz_utf8_decode_one(source, length, &i, NULL, &count)) return -1; \
            if (count > UINT64_C(9007199254740991)) return -1; \
        } \
        return (int64_t)count; \
    }

#define TZ_CPU_UTF8(NAME, BYTES, ATTR) \
    TZ_CPU_UTF8_SCAN(NAME##_count, BYTES, ATTR, 0) \
    TZ_CPU_UTF8_SCAN(NAME##_check, BYTES, ATTR, 1) \
    ATTR static int64_t NAME##_write(const uint8_t *source, uint64_t length, uint16_t *output) { \
        typedef uint8_t vector __attribute__((ext_vector_type(BYTES))); \
        typedef int8_t svector __attribute__((ext_vector_type(BYTES))); \
        uint64_t i = 0, count = 0; \
        if (length > UINT64_C(27021597764222973)) return -1; \
        while (length - i >= BYTES) { \
            vector v; memcpy(&v, source + i, BYTES); \
            if (!__builtin_reduce_or((vector)((svector)v < (svector)0))) { \
                typedef uint16_t wide __attribute__((ext_vector_type(BYTES))); \
                wide units = __builtin_convertvector(v, wide); \
                memcpy(output + count, &units, 2 * BYTES); \
                i += BYTES; count += BYTES; \
                if (count > UINT64_C(9007199254740991)) return -1; \
                continue; \
            } \
            uint8_t first = source[i]; \
            if (first >= 194 && first <= 223) { \
                typedef uint16_t pairs __attribute__((ext_vector_type(BYTES / 2))); \
                pairs lead, tail; \
                for (unsigned j = 0; j < BYTES / 2; ++j) { lead[j] = v[2*j]; tail[j] = v[2*j+1]; } \
                if (__builtin_reduce_and((lead >= (pairs)194) & (lead <= (pairs)223) \
                    & ((tail & (pairs)192) == (pairs)128))) { \
                    pairs units = ((lead & (pairs)31) << 6) | (tail & (pairs)63); \
                    memcpy(output + count, &units, BYTES); \
                    i += BYTES; count += BYTES / 2; \
                    if (count > UINT64_C(9007199254740991)) return -1; \
                    continue; \
                } \
            } else if (first >= 224 && first <= 239) { \
                typedef uint32_t triples __attribute__((ext_vector_type(BYTES / 4))); \
                triples a, b, c; \
                for (unsigned j = 0; j < BYTES / 4; ++j) { a[j] = v[3*j]; b[j] = v[3*j+1]; c[j] = v[3*j+2]; } \
                triples scalars = ((a & (triples)15) << 12) | ((b & (triples)63) << 6) | (c & (triples)63); \
                if (__builtin_reduce_and((a >= (triples)224) & (a <= (triples)239) \
                    & ((b & (triples)192) == (triples)128) & ((c & (triples)192) == (triples)128) \
                    & (scalars >= (triples)2048) & ((scalars - (triples)0xd800) >= (triples)2048))) { \
                    typedef uint16_t units __attribute__((ext_vector_type(BYTES / 4))); \
                    units converted = __builtin_convertvector(scalars, units); \
                    memcpy(output + count, &converted, BYTES / 2); \
                    i += 3 * BYTES / 4; count += BYTES / 4; \
                    if (count > UINT64_C(9007199254740991)) return -1; \
                    continue; \
                } \
            } else if (first >= 240 && first <= 244) { \
                typedef uint32_t quads __attribute__((ext_vector_type(BYTES / 4))); \
                quads a, b, c, d; \
                for (unsigned j = 0; j < BYTES / 4; ++j) { \
                    a[j] = v[4*j]; b[j] = v[4*j+1]; c[j] = v[4*j+2]; d[j] = v[4*j+3]; \
                } \
                quads scalars = ((a & (quads)7) << 18) | ((b & (quads)63) << 12) \
                    | ((c & (quads)63) << 6) | (d & (quads)63); \
                if (__builtin_reduce_and((a >= (quads)240) & (a <= (quads)244) \
                    & ((b & (quads)192) == (quads)128) & ((c & (quads)192) == (quads)128) \
                    & ((d & (quads)192) == (quads)128) \
                    & (scalars >= (quads)65536) & (scalars <= (quads)0x10ffff))) { \
                    quads off = scalars - (quads)65536; \
                    typedef uint16_t wide __attribute__((ext_vector_type(BYTES / 2))); \
                    wide out_units; \
                    for (unsigned j = 0; j < BYTES / 4; ++j) { \
                        out_units[2*j] = (uint16_t)(0xd800u + (off[j] >> 10)); \
                        out_units[2*j+1] = (uint16_t)(0xdc00u + (off[j] & 1023u)); \
                    } \
                    memcpy(output + count, &out_units, BYTES); \
                    i += BYTES; count += BYTES / 2; \
                    if (count > UINT64_C(9007199254740991)) return -1; \
                    continue; \
                } \
            } \
            uint64_t end = i + BYTES; \
            while (i < end) { \
                if (!tz_utf8_decode_one(source, length, &i, output, &count)) return -1; \
                if (count > UINT64_C(9007199254740991)) return -1; \
            } \
        } \
        while (i < length) { \
            if (!tz_utf8_decode_one(source, length, &i, output, &count)) return -1; \
            if (count > UINT64_C(9007199254740991)) return -1; \
        } \
        return (int64_t)count; \
    } \
    static inline int64_t NAME(const uint8_t *source, uint64_t length, uint16_t *output, int validate) { \
        return output ? NAME##_write(source, length, output) : (validate ? NAME##_check(source, length) : NAME##_count(source, length)); \
    }

#define TZ_CPU_UTF16(NAME, BYTES, ATTR) \
    ATTR static int64_t NAME(const uint16_t *source, uint64_t length, uint8_t *output) { \
        enum { lanes = BYTES / 2 }; \
        typedef uint16_t vector __attribute__((ext_vector_type(lanes))); \
        typedef uint8_t narrow __attribute__((ext_vector_type(lanes))); \
        uint64_t i = 0, count = 0; \
        if (length > UINT64_C(9007199254740991)) return -1; \
        while (i < length) { \
            if (length - i >= lanes) { \
                vector v; memcpy(&v, source + i, BYTES); \
                if (!__builtin_reduce_or(v & (vector)0xff80)) { \
                    if (output) { narrow b = __builtin_convertvector(v, narrow); memcpy(output + count, &b, lanes); } \
                    i += lanes; count += lanes; continue; \
                } \
                if (__builtin_reduce_and((v & (vector)0xf800) != (vector)0xd800)) { \
                    vector widths = (vector)1 + (vector)((v >= (vector)128) & (vector)1) \
                        + (vector)((v >= (vector)2048) & (vector)1); \
                    if (!output) { count += __builtin_reduce_add(widths); i += lanes; continue; } \
                    unsigned width = __builtin_reduce_and((v >= (vector)128) & (v < (vector)2048)) ? 2 \
                        : __builtin_reduce_and(v >= (vector)2048) ? 3 : 0; \
                    if (width) { \
                        narrow first = __builtin_convertvector((v >> (width == 2 ? 6 : 12)) \
                            | (vector)(width == 2 ? 192 : 224), narrow); \
                        narrow middle = __builtin_convertvector(((v >> 6) & (vector)63) | (vector)128, narrow); \
                        narrow last = __builtin_convertvector((v & (vector)63) | (vector)128, narrow); \
                        uint8_t packed[3 * lanes]; \
                        if (width == 2) { \
                            for (unsigned j = 0; j < lanes; ++j) { \
                                packed[2*j] = first[j]; packed[2*j+1] = last[j]; \
                            } \
                        } else { \
                            for (unsigned j = 0; j < lanes; ++j) { \
                                packed[3*j] = first[j]; packed[3*j+1] = middle[j]; packed[3*j+2] = last[j]; \
                            } \
                        } \
                        memcpy(output + count, packed, width * lanes); \
                        count += width * lanes; i += lanes; continue; \
                    } \
                } \
            } \
            break; \
        } \
        while (i < length) { \
                uint32_t scalar = source[i++]; \
                if (scalar - 0xd800 < 2048) { \
                    if (scalar >= 0xdc00 || i == length || (uint32_t)source[i] - 0xdc00 >= 1024) return -1; \
                    scalar = 65536 + ((scalar - 0xd800) << 10) + (source[i++] - 0xdc00); \
                } \
                unsigned width = scalar < 128 ? 1 : scalar < 2048 ? 2 : scalar < 65536 ? 3 : 4; \
                if (output) { \
                    uint32_t bits = scalar; \
                    for (unsigned j = width - 1; j; --j) { output[count + j] = (uint8_t)(128 | (bits & 63)); bits >>= 6; } \
                    output[count] = (uint8_t)(bits | (width == 1 ? 0 : width == 2 ? 192 : width == 3 ? 224 : 240)); \
                } \
                count += width; \
        } \
        return (int64_t)count; \
    }

static inline void tz_utf8_decode_one_valid(
    const uint8_t *s, uint64_t *index, uint16_t *output, uint64_t *count
) {
    uint64_t i = *index;
    uint32_t b0 = s[i];
    if (b0 < 128u) {
        output[(*count)++] = (uint16_t)b0;
        *index = i + 1;
        return;
    }
    if (b0 < 224u) {
        output[(*count)++] = (uint16_t)(((b0 & 31u) << 6) | (s[i + 1] & 63u));
        *index = i + 2;
        return;
    }
    if (b0 < 240u) {
        output[(*count)++] = (uint16_t)(((b0 & 15u) << 12) | ((s[i + 1] & 63u) << 6) | (s[i + 2] & 63u));
        *index = i + 3;
        return;
    }
    uint32_t off = (((b0 & 7u) << 18) | ((s[i + 1] & 63u) << 12)
        | ((s[i + 2] & 63u) << 6) | (s[i + 3] & 63u)) - 65536u;
    output[*count] = (uint16_t)(0xd800u + (off >> 10));
    output[*count + 1] = (uint16_t)(0xdc00u + (off & 1023u));
    *count += 2;
    *index = i + 4;
}

#define TZ_CPU_VALID_UTF8(LEVEL, BYTES, ATTR) \
    ATTR static int64_t tz_cpu_valid_utf8_count_##LEVEL(const uint8_t *source, uint64_t length) { \
        typedef uint8_t vector __attribute__((ext_vector_type(BYTES))); \
        typedef int8_t svector __attribute__((ext_vector_type(BYTES))); \
        typedef uint16_t u16vec __attribute__((ext_vector_type(BYTES))); \
        if (length > UINT64_C(27021597764222973)) return -1; \
        uint64_t i = 0, count = 0; \
        while (length - i >= BYTES) { \
            vector acc = (vector)0; \
            unsigned blocks = 0; \
            do { \
                vector v; memcpy(&v, source + i, BYTES); \
                acc -= (vector)((svector)v > (svector)(-65)); \
                acc -= (vector)(v >= (vector)240); \
                i += BYTES; \
            } while (++blocks < 127u && length - i >= BYTES); \
            count += __builtin_reduce_add(__builtin_convertvector(acc, u16vec)); \
        } \
        while (i < length) { \
            uint8_t b = source[i++]; \
            count += (uint64_t)((int8_t)b >= -64) + (uint64_t)(b >= 240u); \
        } \
        return count > UINT64_C(9007199254740991) ? -1 : (int64_t)count; \
    } \
    ATTR static int tz_cpu_valid_utf8_write_##LEVEL( \
        const uint8_t *source, uint64_t length, uint64_t units, uint16_t *output \
    ) { \
        typedef uint8_t vector __attribute__((ext_vector_type(BYTES))); \
        typedef int8_t svector __attribute__((ext_vector_type(BYTES))); \
        typedef uint16_t wide __attribute__((ext_vector_type(BYTES))); \
        uint64_t i = 0; \
        if (units == length) { \
            while (length - i >= BYTES) { \
                vector v; memcpy(&v, source + i, BYTES); \
                wide w = __builtin_convertvector(v, wide); \
                memcpy(output + i, &w, 2 * BYTES); \
                i += BYTES; \
            } \
            while (i < length) { output[i] = source[i]; ++i; } \
            return 0; \
        } \
        uint64_t count = 0; \
        while (length - i >= BYTES) { \
            vector v; memcpy(&v, source + i, BYTES); \
            if (!__builtin_reduce_or((vector)((svector)v < (svector)0))) { \
                wide w = __builtin_convertvector(v, wide); \
                memcpy(output + count, &w, 2 * BYTES); \
                i += BYTES; count += BYTES; continue; \
            } \
            uint8_t first = source[i]; \
            if (first >= 194u && first <= 223u) { \
                typedef uint16_t pairs __attribute__((ext_vector_type(BYTES / 2))); \
                pairs lead, tail; \
                for (unsigned j = 0; j < BYTES / 2; ++j) { lead[j] = v[2*j]; tail[j] = v[2*j+1]; } \
                if (__builtin_reduce_and((lead >= (pairs)194) & (lead <= (pairs)223))) { \
                    pairs u = ((lead & (pairs)31) << 6) | (tail & (pairs)63); \
                    memcpy(output + count, &u, BYTES); \
                    i += BYTES; count += BYTES / 2; continue; \
                } \
            } else if (first >= 224u && first <= 239u) { \
                typedef uint32_t triples __attribute__((ext_vector_type(BYTES / 4))); \
                triples a, b, c; \
                for (unsigned j = 0; j < BYTES / 4; ++j) { a[j] = v[3*j]; b[j] = v[3*j+1]; c[j] = v[3*j+2]; } \
                if (__builtin_reduce_and((a >= (triples)224) & (a <= (triples)239))) { \
                    triples scalars = ((a & (triples)15) << 12) | ((b & (triples)63) << 6) | (c & (triples)63); \
                    typedef uint16_t uvec __attribute__((ext_vector_type(BYTES / 4))); \
                    uvec converted = __builtin_convertvector(scalars, uvec); \
                    memcpy(output + count, &converted, BYTES / 2); \
                    i += 3 * BYTES / 4; count += BYTES / 4; continue; \
                } \
            } else if (first >= 240u) { \
                typedef uint32_t quads __attribute__((ext_vector_type(BYTES / 4))); \
                quads a, b, c, d; \
                for (unsigned j = 0; j < BYTES / 4; ++j) { \
                    a[j] = v[4*j]; b[j] = v[4*j+1]; c[j] = v[4*j+2]; d[j] = v[4*j+3]; \
                } \
                if (__builtin_reduce_and(a >= (quads)240)) { \
                    quads off = (((a & (quads)7) << 18) | ((b & (quads)63) << 12) \
                        | ((c & (quads)63) << 6) | (d & (quads)63)) - (quads)65536; \
                    typedef uint16_t qwide __attribute__((ext_vector_type(BYTES / 2))); \
                    qwide out_units; \
                    for (unsigned j = 0; j < BYTES / 4; ++j) { \
                        out_units[2*j] = (uint16_t)(0xd800u + (off[j] >> 10)); \
                        out_units[2*j+1] = (uint16_t)(0xdc00u + (off[j] & 1023u)); \
                    } \
                    memcpy(output + count, &out_units, BYTES); \
                    i += BYTES; count += BYTES / 2; continue; \
                } \
            } \
            uint64_t end = i + BYTES; \
            while (i < end) tz_utf8_decode_one_valid(source, &i, output, &count); \
        } \
        while (i < length) tz_utf8_decode_one_valid(source, &i, output, &count); \
        return 0; \
    }

static inline int64_t tz_utf8_detail_dfa(
    const uint8_t *source, uint64_t length, uint64_t start, int64_t *out_code
) {
    uint32_t s = 2u;
    for (uint64_t k = start; k < length; ++k) {
        uint32_t sh = s & 31u;
        uint32_t t = tz_utf8_dfa[source[k]] >> sh;
        if (((0x4459a285u >> (t & 31u)) & 1u) == 0u) {
            uint64_t p = (UINT64_C(0x2010114084044003) >> (2u * sh)) & 3u;
            *out_code = p == 0u ? 1 : (int64_t)p;
            return (int64_t)(p == 0u ? k : k - p);
        }
        s = t;
    }
    uint32_t end_s = s & 31u;
    if (end_s == 2u) {
        *out_code = 0;
        return (int64_t)length;
    }
    uint64_t p = (UINT64_C(0x2010114084044003) >> (2u * end_s)) & 3u;
    *out_code = -1;
    return (int64_t)(length - p);
}

#define TZ_CPU_UTF8_DETAIL(LEVEL, BYTES, ATTR) \
    ATTR static int64_t tz_cpu_utf8_detail_##LEVEL( \
        const uint8_t *source, uint64_t length, int64_t *out_code \
    ) { \
        typedef uint8_t vector __attribute__((ext_vector_type(BYTES))); \
        typedef int8_t svector __attribute__((ext_vector_type(BYTES))); \
        uint64_t i = 0; \
        svector sprev = (svector)(-128); \
        int may_inc = 0; \
        while (length - i >= BYTES) { \
            vector v; memcpy(&v, source + i, BYTES); \
            if (!__builtin_reduce_or((vector)((svector)v < (svector)0))) { \
                if (may_inc) { \
                    uint8_t t1 = source[i - 1], t2 = source[i - 2], t3 = source[i - 3]; \
                    if (t1 >= 194 || t2 >= 224 || t3 >= 240) break; \
                    sprev = (svector)(-128); \
                    may_inc = 0; \
                } \
                i += BYTES; \
                continue; \
            } \
            svector sv = (svector)(v ^ (vector)0x80); \
            svector sp1, sp2, sp3; \
            sp1[0] = sprev[BYTES - 1]; \
            for (unsigned j = 1; j < BYTES; ++j) sp1[j] = sv[j - 1]; \
            sp2[0] = sprev[BYTES - 2]; sp2[1] = sprev[BYTES - 1]; \
            for (unsigned j = 2; j < BYTES; ++j) sp2[j] = sv[j - 2]; \
            sp3[0] = sprev[BYTES - 3]; sp3[1] = sprev[BYTES - 2]; sp3[2] = sprev[BYTES - 1]; \
            for (unsigned j = 3; j < BYTES; ++j) sp3[j] = sv[j - 3]; \
            svector expected = (svector)(sp1 > (svector)65) \
                | (svector)(sp2 > (svector)95) \
                | (svector)(sp3 > (svector)111); \
            svector actual = (svector)((svector)v < (svector)(-64)); \
            svector bad = expected ^ actual; \
            bad |= (svector)((sv & (svector)(-2)) == (svector)64) | (svector)(sv > (svector)116); \
            bad |= (svector)(sp1 == (svector)96) & (svector)(sv < (svector)32); \
            bad |= (svector)(sp1 == (svector)109) & (svector)(sv > (svector)31); \
            bad |= (svector)(sp1 == (svector)112) & (svector)(sv < (svector)16); \
            bad |= (svector)(sp1 == (svector)116) & (svector)(sv > (svector)15); \
            if (__builtin_reduce_or((vector)bad)) break; \
            sprev = sv; \
            may_inc = 1; \
            i += BYTES; \
        } \
        if (may_inc) { \
            uint8_t t1 = source[i - 1], t2 = source[i - 2], t3 = source[i - 3]; \
            unsigned trim = t1 >= 194 ? 1 : t2 >= 224 ? 2 : t3 >= 240 ? 3 : 0; \
            i -= trim; \
        } \
        return tz_utf8_detail_dfa(source, length, i, out_code); \
    }

#define TZ_CPU_UTF_LEVEL(LEVEL, BYTES, ATTR) \
    TZ_CPU_UTF8(tz_cpu_utf8_to_utf16_##LEVEL, BYTES, ATTR) \
    TZ_CPU_VALID_UTF8(LEVEL, BYTES, ATTR) \
    TZ_CPU_UTF8_DETAIL(LEVEL, BYTES, ATTR) \
    TZ_CPU_UTF16(tz_cpu_utf16_to_utf8_##LEVEL, BYTES, ATTR) \
    ATTR static int tz_cpu_utf8_validate_##LEVEL(const uint8_t *source, uint64_t length) { \
        return tz_cpu_utf8_to_utf16_##LEVEL(source, length, NULL, 1) >= 0; \
    }

TZ_CPU_UTF_LEVEL(baseline, 16, __attribute__((noinline, aligned(64))))
#if TZ_CPU_X86
TZ_CPU_UTF_LEVEL(sse42, 16, TZ_CPU_TARGET_SSE42)
TZ_CPU_UTF_LEVEL(avx2, 32, TZ_CPU_TARGET_AVX2)
TZ_CPU_UTF_LEVEL(avx512, 64, TZ_CPU_TARGET_AVX512)
#endif

TZ_CPU_API int64_t tsuzuri_cpu_utf8_to_utf16(const uint8_t *source, uint64_t length, uint16_t *output) {
    TZ_CPU_PICK(tz_cpu_utf8_to_utf16, source, length, output, 0);
}
TZ_CPU_API int64_t tsuzuri_cpu_valid_utf8_count(const uint8_t *source, uint64_t length) {
    TZ_CPU_PICK(tz_cpu_valid_utf8_count, source, length);
}
TZ_CPU_API int tsuzuri_cpu_valid_utf8_write(
    const uint8_t *source, uint64_t length, uint64_t units, uint16_t *output
) {
    TZ_CPU_PICK(tz_cpu_valid_utf8_write, source, length, units, output);
}
TZ_CPU_API int64_t tsuzuri_cpu_utf16_to_utf8(const uint16_t *source, uint64_t length, uint8_t *output) {
    TZ_CPU_PICK(tz_cpu_utf16_to_utf8, source, length, output);
}
TZ_CPU_API int tsuzuri_cpu_utf8_validate(const uint8_t *source, uint64_t length) {
    TZ_CPU_PICK(tz_cpu_utf8_validate, source, length);
}
TZ_CPU_API int64_t tsuzuri_cpu_utf8_detail(
    const uint8_t *source, uint64_t length, int64_t *out_code
) {
    TZ_CPU_PICK(tz_cpu_utf8_detail, source, length, out_code);
}

/* The version of a multiversioned function to run (F08 Phase 3). Bit L of `clones` is set for
   each level L the function was compiled for; the result is the newest of them that the CPU
   supports, no newer than TSUZURI_CPU_FORCE, or 0 for the portable version. */
TZ_CPU_API int tsuzuri_cpu_pick(uint64_t clones) {
    static const int newest_first[] = { TZ_CPU_SVE2, TZ_CPU_SVE, TZ_CPU_AVX512, TZ_CPU_AVX2, TZ_CPU_SSE42 };
    (void)tz_cpu_level(); /* validates TSUZURI_CPU_FORCE as the kernels do */
    int forced = atomic_load_explicit(&tz_cpu_forced_cache, memory_order_acquire);
    uint64_t features = tsuzuri_cpu_features();
    for (size_t index = 0; index < sizeof(newest_first) / sizeof(newest_first[0]); ++index) {
        int level = newest_first[index];
        uint64_t feature = tz_cpu_feature(level);
        if (!(clones & (UINT64_C(1) << level)) || (features & feature) != feature) continue;
        if (forced != -2 && !tz_cpu_within(level, forced)) continue;
        return level;
    }
    return TZ_CPU_BASELINE;
}
