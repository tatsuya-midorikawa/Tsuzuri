#include "deflate.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static double now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1000000.0;
}

static uint8_t *read_file(const char *path, size_t *out_len) {
    FILE *f = fopen(path, "rb");
    if (!f) { perror(path); exit(1); }
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    uint8_t *buf = (uint8_t *)malloc((size_t)(sz > 0 ? sz : 1) + 16);
    if (!buf) exit(1);
    if (sz > 0 && fread(buf, 1, (size_t)sz, f) != (size_t)sz) exit(1);
    fclose(f);
    *out_len = (size_t)sz;
    return buf;
}

static void write_file(const char *path, const uint8_t *data, size_t len) {
    FILE *f = fopen(path, "wb");
    if (!f) { perror(path); exit(1); }
    if (len > 0 && fwrite(data, 1, len, f) != len) exit(1);
    fclose(f);
}

static volatile uint64_t g_sink = 0;

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    if (strcmp(argv[1], "check") == 0) {
        if (argc != 7) return 2;
        size_t raw_len = 0, can_len = 0;
        uint8_t *raw = read_file(argv[2], &raw_len);
        uint8_t *can = read_file(argv[5], &can_len);
        size_t cap = deflate_bound(raw_len);
        uint8_t *out_fast = (uint8_t *)malloc(cap);
        uint8_t *out_def = (uint8_t *)malloc(cap);
        uint8_t *out_dec = (uint8_t *)malloc((raw_len > 0 ? raw_len : 1) + 16);
        DeflateScratch *scratch = (DeflateScratch *)malloc(sizeof(DeflateScratch));
        size_t fast_n = deflate_compress_fast(raw, raw_len, out_fast, cap, scratch);
        size_t def_n = deflate_compress_default(raw, raw_len, out_def, cap, scratch);
        ptrdiff_t dec_n = deflate_decompress(can, can_len, out_dec, raw_len);
        if (fast_n == 0 || def_n == 0 || dec_n != (ptrdiff_t)raw_len) return 1;
        write_file(argv[3], out_fast, fast_n);
        write_file(argv[4], out_def, def_n);
        write_file(argv[6], out_dec, (size_t)dec_n);
        free(scratch); free(out_dec); free(out_def); free(out_fast); free(can); free(raw);
        return 0;
    }
    if (strcmp(argv[1], "rss") == 0) {
        if (argc != 5) return 2;
        size_t in_len = 0;
        uint8_t *in_buf = read_file(argv[3], &in_len);
        size_t expected = (size_t)strtoull(argv[4], NULL, 10);
        if (strcmp(argv[2], "decompress") == 0) {
            uint8_t *out = (uint8_t *)malloc((expected > 0 ? expected : 1) + 16);
            ptrdiff_t n = deflate_decompress(in_buf, in_len, out, expected);
            if (n != (ptrdiff_t)expected) return 1;
            g_sink ^= n > 0 ? out[n >> 1] : 0;
            free(out);
        } else {
            size_t cap = deflate_bound(in_len);
            uint8_t *out = (uint8_t *)malloc(cap);
            DeflateScratch *scratch = (DeflateScratch *)malloc(sizeof(DeflateScratch));
            size_t n = strcmp(argv[2], "fast") == 0
                ? deflate_compress_fast(in_buf, in_len, out, cap, scratch)
                : deflate_compress_default(in_buf, in_len, out, cap, scratch);
            if (n == 0) return 1;
            g_sink ^= out[n >> 1] ^ n;
            free(scratch); free(out);
        }
        free(in_buf);
        return 0;
    }
    if (strcmp(argv[1], "bench") == 0) {
        if (argc != 6) return 2;
        size_t raw_len = 0, can_len = 0;
        uint8_t *raw = read_file(argv[2], &raw_len);
        uint8_t *can = read_file(argv[3], &can_len);
        int warmups = atoi(argv[4]);
        int samples = atoi(argv[5]);
        size_t cap = deflate_bound(raw_len);
        uint8_t *out_fast = (uint8_t *)malloc(cap);
        uint8_t *out_def = (uint8_t *)malloc(cap);
        uint8_t *out_dec = (uint8_t *)malloc((raw_len > 0 ? raw_len : 1) + 16);
        DeflateScratch *scratch = (DeflateScratch *)malloc(sizeof(DeflateScratch));

        size_t fast_n = deflate_compress_fast(raw, raw_len, out_fast, cap, scratch);
        if (deflate_decompress(out_fast, fast_n, out_dec, raw_len) != (ptrdiff_t)raw_len || memcmp(raw, out_dec, raw_len) != 0) return 1;
        size_t def_n = deflate_compress_default(raw, raw_len, out_def, cap, scratch);
        if (deflate_decompress(out_def, def_n, out_dec, raw_len) != (ptrdiff_t)raw_len || memcmp(raw, out_dec, raw_len) != 0) return 1;
        if (deflate_decompress(can, can_len, out_dec, raw_len) != (ptrdiff_t)raw_len || memcmp(raw, out_dec, raw_len) != 0) return 1;

        double *t_fast = (double *)malloc((size_t)samples * sizeof(double));
        double *t_def = (double *)malloc((size_t)samples * sizeof(double));
        double *t_dec = (double *)malloc((size_t)samples * sizeof(double));

        for (int i = -warmups; i < samples; i++) {
            double t0 = now_ms();
            size_t n = deflate_compress_fast(raw, raw_len, out_fast, cap, scratch);
            double dt = now_ms() - t0;
            g_sink ^= out_fast[n >> 1] ^ n;
            if (i >= 0) t_fast[i] = dt;
        }
        for (int i = -warmups; i < samples; i++) {
            double t0 = now_ms();
            size_t n = deflate_compress_default(raw, raw_len, out_def, cap, scratch);
            double dt = now_ms() - t0;
            g_sink ^= out_def[n >> 1] ^ n;
            if (i >= 0) t_def[i] = dt;
        }
        for (int i = -warmups; i < samples; i++) {
            double t0 = now_ms();
            ptrdiff_t n = deflate_decompress(can, can_len, out_dec, raw_len);
            double dt = now_ms() - t0;
            if (n != (ptrdiff_t)raw_len) return 1;
            g_sink ^= (n > 0 ? out_dec[n >> 1] : 0);
            if (i >= 0) t_dec[i] = dt;
        }

        uint32_t crc = deflate_crc32(raw, raw_len);
        printf("{\"raw_bytes\":%zu,\"raw_crc32\":%u,\"fast_compressed_bytes\":%zu,\"default_compressed_bytes\":%zu,",
               raw_len, crc, fast_n, def_n);
        printf("\"compress_fast_ms\":[");
        for (int i = 0; i < samples; i++) printf("%s%.6f", i ? "," : "", t_fast[i]);
        printf("],\"compress_default_ms\":[");
        for (int i = 0; i < samples; i++) printf("%s%.6f", i ? "," : "", t_def[i]);
        printf("],\"decompress_ms\":[");
        for (int i = 0; i < samples; i++) printf("%s%.6f", i ? "," : "", t_dec[i]);
        printf("]}\n");

        free(t_dec); free(t_def); free(t_fast);
        free(scratch); free(out_dec); free(out_def); free(out_fast); free(can); free(raw);
        return 0;
    }
    return 2;
}
