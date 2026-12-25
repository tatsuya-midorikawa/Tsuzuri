#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern int tsuzuri_soft_format(char *, const unsigned char *, int);
extern int tsuzuri_soft_format_spec(char *, const unsigned char *, int, int, int);
extern int tsuzuri_soft_format_fixed(char *, const unsigned char *, int, int, int);
extern int tsuzuri_soft_format_exponent(char *, const unsigned char *, int, int, int);
extern int tsuzuri_soft_format_fixed_small(char *, const unsigned char *, int, int, int);
extern int tsuzuri_soft_parse(unsigned char *, const char *, uint64_t, int);
extern int tz_base_format(char *, const unsigned char *, int);
extern int tz_base_parse(unsigned char *, const char *, uint64_t, int);

static uint64_t random_raw(uint64_t index) {
    uint64_t z = index + UINT64_C(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)) * UINT64_C(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)) * UINT64_C(0x94d049bb133111eb);
    return z ^ (z >> 31);
}

static int compare_spec_case(int kind, const unsigned char *input, int style, int plus, int precision, int check_small) {
    static char ref_buf[12288], got_buf[12288];
    int flags = (plus & 1) | ((style & 15) << 4);
    int len_ref = tsuzuri_soft_format_spec(ref_buf, input, kind, flags, precision);
    int len_got = style == 1
        ? tsuzuri_soft_format_fixed(got_buf, input, kind, flags, precision)
        : tsuzuri_soft_format_exponent(got_buf, input, kind, flags, precision);
    if (len_ref <= 0 || len_ref > (int)sizeof(ref_buf) || len_got != len_ref ||
        memcmp(ref_buf, got_buf, (size_t)len_ref) != 0) {
        return 1;
    }
    if (check_small) {
        int len_small = tsuzuri_soft_format_fixed_small(got_buf, input, kind, flags, precision);
        if (len_small != len_ref || memcmp(ref_buf, got_buf, (size_t)len_ref) != 0) {
            return 2;
        }
    }
    return 0;
}

int main(int argc, char **argv) {
    if (argc != 4) return 2;
    int mode = atoi(argv[1]);
    uint64_t start = strtoull(argv[2], 0, 10), count = strtoull(argv[3], 0, 10);
    if (mode == 4) {
        /* PM25 Phase 2: exhaustive f16 (all 65,536 bit patterns) x precisions 0..22. */
        uint64_t mismatches = 0;
        for (uint64_t i = 0; i < count; ++i) {
            uint32_t raw = (uint32_t)(start + i);
            unsigned char input[16] = { (unsigned char)raw, (unsigned char)(raw >> 8) };
            for (int precision = 0; precision <= 22; ++precision) {
                int plus = (int)((raw + (uint32_t)precision) & 1U);
                int rc = compare_spec_case(0, input, 1, plus, precision, 1);
                if (rc) {
                    fprintf(stderr, "f16 raw=%04x plus=%d prec=%d rc=%d\n", raw, plus, precision, rc);
                    if (++mismatches == 10) goto done_f16;
                }
            }
            int exp_rc = compare_spec_case(0, input, 2, (int)(raw & 1U), (int)(raw % 24U), 0);
            if (exp_rc) {
                fprintf(stderr, "f16 exp raw=%04x rc=%d\n", raw, exp_rc);
                if (++mismatches == 10) goto done_f16;
            }
        }
    done_f16:
        printf("%" PRIu64 " %" PRIu64 "\n", count, mismatches);
        return mismatches ? 1 : 0;
    }
    if (mode == 5) {
        /* PM25: random bit patterns across f16(0), f32(1), f64(2), f128(3), d128(6). */
        static const int kinds[5] = { 0, 1, 2, 3, 6 };
        static const int widths[5] = { 2, 4, 8, 16, 16 };
        uint64_t mismatches = 0;
        for (uint64_t i = 0; i < count; ++i) {
            uint64_t idx = start + i;
            for (int ki = 0; ki < 5; ++ki) {
                /* f128/d128 use 1400-limb tzrt_big (~100x slower) and share the same thin
                   wrapper as f16/f32/f64, so stride them by 50 to keep CI fast while still
                   testing thousands of random wide bit patterns (200k at 10^7 locally). */
                if (ki >= 3 && (idx % 50) != 0) continue;
                int kind = kinds[ki], width = widths[ki];
                uint64_t lo = random_raw(idx * 10 + (uint64_t)(ki * 2));
                uint64_t hi = width == 16 ? random_raw(idx * 10 + (uint64_t)(ki * 2 + 1)) : 0;
                unsigned char input[16] = {0};
                for (int b = 0; b < 8 && b < width; ++b) input[b] = (unsigned char)(lo >> (8 * b));
                for (int b = 8; b < width; ++b) input[b] = (unsigned char)(hi >> (8 * (b - 8)));
                uint64_t sel = (ki >= 3 ? idx / 50 : idx) + (uint64_t)ki;
                int style = (sel & 1U) ? 2 : 1;
                int plus = (int)((sel >> 1) & 1U);
                int precision = (int)((sel >> 2) % 24U);
                int check_small = (style == 1 && kind <= 2 && precision <= 22) ? 1 : 0;
                int rc = compare_spec_case(kind, input, style, plus, precision, check_small);
                if (rc) {
                    fprintf(stderr, "spec kind=%d lo=%016" PRIx64 " hi=%016" PRIx64
                            " style=%d plus=%d prec=%d rc=%d\n",
                            kind, lo, hi, style, plus, precision, rc);
                    if (++mismatches == 10) goto done_spec;
                }
            }
        }
    done_spec:
        printf("%" PRIu64 " %" PRIu64 "\n", count, mismatches);
        return mismatches ? 1 : 0;
    }
    int kind = mode == 2 ? 2 : 1, width = kind == 1 ? 4 : 8;
    static const uint32_t boundaries[] = {
        0, 0x80000000, 0x7f800000, 0xff800000, 0x7fc00000, 0xffc00000,
        1, 0x80000001, 0x007fffff, 0x00800000, 0x00800001,
        0x3dcccccd, 0x3f800000, 0x3f800001, 0x7f7fffff, 0xff7fffff,
    };
    uint64_t mismatches = 0;
    for (uint64_t i = 0; i < count; ++i) {
        uint64_t raw = mode == 1 ? start + i : random_raw(start + i);
        if (mode == 3) raw = start + i < sizeof(boundaries) / sizeof(boundaries[0])
            ? boundaries[start + i] : (uint32_t)raw;
        unsigned char input[16] = {0}, parsed[16] = {0}, old_parsed[16] = {0};
        for (int byte = 0; byte < width; ++byte) input[byte] = (unsigned char)(raw >> (8 * byte));
        char text[128], old_text[128];
        int length = tsuzuri_soft_format(text, input, kind);
        int old_length = tz_base_format(old_text, input, kind);
        int valid_length = length > 0 && length <= 128 && old_length > 0 && old_length <= 128;
        int same_text = valid_length && length == old_length && !memcmp(text, old_text, (size_t)length);
        int ok = valid_length ? tsuzuri_soft_parse(parsed, text, (uint64_t)length, kind) : 0;
        int old_ok = valid_length ? tz_base_parse(old_parsed, text, (uint64_t)length, kind) : 0;
        int nan = kind == 1 ? (raw & UINT64_C(0x7fffffff)) > UINT64_C(0x7f800000)
                            : (raw & UINT64_C(0x7fffffffffffffff)) > UINT64_C(0x7ff0000000000000);
        uint64_t expected = nan ? (kind == 1 ? UINT64_C(0x7fc00000) : UINT64_C(0x7ff8000000000000)) : raw;
        int round_trip = 1;
        for (int byte = 0; byte < width; ++byte)
            if (parsed[byte] != (unsigned char)(expected >> (8 * byte))) round_trip = 0;
        if (!same_text || !ok || ok != old_ok || memcmp(parsed, old_parsed, (size_t)width) || !round_trip) {
            fprintf(stderr, "f%d raw=%016" PRIx64 " format=%d parse=%d/%d round-trip=%d\n",
                    kind == 1 ? 32 : 64, raw, same_text, ok, old_ok, round_trip);
            if (++mismatches == 10) break;
        }
    }
    printf("%" PRIu64 " %" PRIu64 "\n", count, mismatches);
    return mismatches ? 1 : 0;
}
