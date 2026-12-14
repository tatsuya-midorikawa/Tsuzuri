#include "regex_engine.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static const char *PAT_PREFILTER = "\\b(?:ERROR|WARN|FATAL|CRITICAL|TIMEOUT|REFUSED)\\b";
static const char *PAT_DFA       = "[a-z]{3,12}_[a-z]{3,12}(?:_[0-9]{1,4})?";
static const char *PAT_CAPTURES  = "\\[(\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2})Z\\]\\s+(INFO|WARN|ERROR)\\s+svc=([a-z0-9-]+)\\s+lat=(\\d+)us";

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
    uint8_t *buf = (uint8_t *)malloc((size_t)(sz > 0 ? sz : 1) + 32);
    if (!buf) exit(1);
    if (sz > 0 && fread(buf, 1, (size_t)sz, f) != (size_t)sz) exit(1);
    memset(buf + sz, 0, 32);
    fclose(f);
    *out_len = (size_t)sz;
    return buf;
}

static volatile uint64_t g_sink = 0;

static int run_check_bundle(const char *bundle_path, const char *out_path) {
    size_t blen = 0;
    uint8_t *buf = read_file(bundle_path, &blen);
    FILE *out = fopen(out_path, "wb");
    if (!out) return 1;

    size_t p = 0;
    int num_cases = 0;
    while (p < blen && buf[p] != '\n') num_cases = num_cases * 10 + (buf[p++] - '0');
    if (p < blen) p++;

    for (int c = 0; c < num_cases; c++) {
        char mode[16];
        int mi = 0;
        while (p < blen && buf[p] != ' ') mode[mi++] = (char)buf[p++];
        mode[mi] = '\0';
        p++;
        size_t plen = 0, tlen = 0;
        while (p < blen && buf[p] != ' ') plen = plen * 10 + (size_t)(buf[p++] - '0');
        p++;
        while (p < blen && buf[p] != '\n') tlen = tlen * 10 + (size_t)(buf[p++] - '0');
        p++;
        const uint8_t *pat = buf + p;
        p += plen + 1;
        const uint8_t *text = buf + p;
        p += tlen + 1;

        RxRegex *re = rx_compile(pat, plen);
        RxScratch *sc = rx_scratch_new(re);
        if (strcmp(mode, "find") == 0) {
            size_t starts[256], ends[256];
            size_t cnt = 0, pos = 0, s = 0, e = 0;
            while (pos <= tlen && rx_find_at(re, text, tlen, pos, sc, &s, &e)) {
                starts[cnt] = s; ends[cnt] = e; cnt++;
                pos = (e > s) ? e : s + 1;
            }
            fprintf(out, "%zu", cnt);
            for (size_t i = 0; i < cnt; i++) fprintf(out, " %zu:%zu", starts[i], ends[i]);
            fprintf(out, "\n");
        } else {
            int ng = rx_num_groups(re);
            ptrdiff_t all_slots[256][RX_MAX_GROUPS * 2];
            size_t cnt = 0, pos = 0;
            while (pos <= tlen && rx_captures_at(re, text, tlen, pos, sc, all_slots[cnt])) {
                size_t s = (size_t)all_slots[cnt][0], e = (size_t)all_slots[cnt][1];
                cnt++;
                pos = (e > s) ? e : s + 1;
            }
            fprintf(out, "%zu", cnt);
            for (size_t i = 0; i < cnt; i++) {
                fprintf(out, " ");
                for (int g = 0; g < ng; g++) {
                    if (g > 0) fprintf(out, ",");
                    fprintf(out, "%td:%td", all_slots[i][2 * g], all_slots[i][2 * g + 1]);
                }
            }
            fprintf(out, "\n");
        }
        rx_scratch_free(sc);
        rx_free(re);
    }

    fclose(out);
    free(buf);
    return 0;
}

static void print_ms_array(const double *vals, int n) {
    printf("[");
    for (int i = 0; i < n; i++) {
        if (i > 0) printf(",");
        printf("%.6f", vals[i]);
    }
    printf("]");
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    if (strcmp(argv[1], "check") == 0) {
        if (argc != 4) return 2;
        return run_check_bundle(argv[2], argv[3]);
    }
    if (strcmp(argv[1], "rss") == 0) {
        if (argc != 5) return 2;
        size_t len = 0;
        uint8_t *text = read_file(argv[3], &len);
        size_t expected = (size_t)strtoull(argv[4], NULL, 10);
        int is_caps = strcmp(argv[2], "captures") == 0;
        const char *pat = is_caps ? PAT_CAPTURES : PAT_DFA;
        RxRegex *re = rx_compile((const uint8_t *)pat, strlen(pat));
        RxScratch *sc = rx_scratch_new(re);
        uint32_t csum = 0;
        size_t cnt = rx_scan_stats(re, text, len, sc, is_caps, &csum);
        if (cnt != expected) return 1;
        g_sink ^= csum ^ cnt;
        rx_scratch_free(sc);
        rx_free(re);
        free(text);
        return 0;
    }
    if (strcmp(argv[1], "bench") == 0) {
        if (argc != 5) return 2;
        size_t len = 0;
        uint8_t *text = read_file(argv[2], &len);
        int warmups = atoi(argv[3]);
        int samples = atoi(argv[4]);

        RxRegex *re_pre = rx_compile((const uint8_t *)PAT_PREFILTER, strlen(PAT_PREFILTER));
        RxRegex *re_dfa = rx_compile((const uint8_t *)PAT_DFA, strlen(PAT_DFA));
        RxRegex *re_cap = rx_compile((const uint8_t *)PAT_CAPTURES, strlen(PAT_CAPTURES));
        RxScratch *sc_pre = rx_scratch_new(re_pre);
        RxScratch *sc_dfa = rx_scratch_new(re_dfa);
        RxScratch *sc_cap = rx_scratch_new(re_cap);

        double *t_pre = (double *)malloc((size_t)samples * sizeof(double));
        double *t_dfa = (double *)malloc((size_t)samples * sizeof(double));
        double *t_cap = (double *)malloc((size_t)samples * sizeof(double));

        size_t pre_cnt = 0, dfa_cnt = 0, cap_cnt = 0;
        uint32_t pre_sum = 0, dfa_sum = 0, cap_sum = 0;

        for (int i = -warmups; i < samples; i++) {
            double t0 = now_ms();
            pre_cnt = rx_scan_stats(re_pre, text, len, sc_pre, 0, &pre_sum);
            double t1 = now_ms();
            g_sink ^= pre_sum;
            if (i >= 0) t_pre[i] = t1 - t0;
        }
        for (int i = -warmups; i < samples; i++) {
            double t0 = now_ms();
            dfa_cnt = rx_scan_stats(re_dfa, text, len, sc_dfa, 0, &dfa_sum);
            double t1 = now_ms();
            g_sink ^= dfa_sum;
            if (i >= 0) t_dfa[i] = t1 - t0;
        }
        for (int i = -warmups; i < samples; i++) {
            double t0 = now_ms();
            cap_cnt = rx_scan_stats(re_cap, text, len, sc_cap, 1, &cap_sum);
            double t1 = now_ms();
            g_sink ^= cap_sum;
            if (i >= 0) t_cap[i] = t1 - t0;
        }

        printf("{\"raw_bytes\":%zu,\"prefilter_matches\":%zu,\"prefilter_checksum\":%u,"
               "\"dfa_matches\":%zu,\"dfa_checksum\":%u,\"captures_matches\":%zu,\"captures_checksum\":%u,"
               "\"prefilter_ms\":",
               len, pre_cnt, pre_sum, dfa_cnt, dfa_sum, cap_cnt, cap_sum);
        print_ms_array(t_pre, samples);
        printf(",\"dfa_ms\":");
        print_ms_array(t_dfa, samples);
        printf(",\"captures_ms\":");
        print_ms_array(t_cap, samples);
        printf("}\n");

        free(t_cap); free(t_dfa); free(t_pre);
        rx_scratch_free(sc_cap); rx_scratch_free(sc_dfa); rx_scratch_free(sc_pre);
        rx_free(re_cap); rx_free(re_dfa); rx_free(re_pre);
        free(text);
        return 0;
    }
    return 2;
}
