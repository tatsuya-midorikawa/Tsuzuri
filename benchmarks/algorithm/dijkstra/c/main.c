#include "dijkstra.h"
#include <inttypes.h>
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
    uint8_t *buf = (uint8_t *)malloc((size_t)(sz > 0 ? sz : 1));
    if (!buf) exit(1);
    if (sz > 0 && fread(buf, 1, (size_t)sz, f) != (size_t)sz) exit(1);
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
        int is_sssp = (buf[p] == 's');
        while (p < blen && buf[p] != ' ') p++;
        p++;
        int32_t src_id = 0, dst_id = 0;
        size_t clen = 0;
        while (p < blen && buf[p] != ' ') src_id = src_id * 10 + (int32_t)(buf[p++] - '0');
        p++;
        while (p < blen && buf[p] != ' ') dst_id = dst_id * 10 + (int32_t)(buf[p++] - '0');
        p++;
        while (p < blen && buf[p] != '\n') clen = clen * 10 + (size_t)(buf[p++] - '0');
        p++;

        const uint8_t *csv = buf + p;
        p += clen + 1;

        DijkGraph *g = dijk_build_graph(csv, clen);
        DijkScratch *sc = dijk_scratch_new(g);
        int32_t dist = -1, vis = 0, rlen = 0;
        if (is_sssp) dist = dijk_query_sssp(g, sc, src_id, dst_id, &vis, &rlen);
        else dist = dijk_query_bidir(g, sc, src_id, dst_id, &rlen);

        if (dist < 0) {
            fprintf(out, "UNREACHABLE\n");
        } else {
            int32_t hops = rlen > 0 ? rlen - 1 : 0;
            fprintf(out, "%" PRId32 " %" PRId32 " ", dist, hops);
            for (int32_t i = 0; i < rlen; i++) {
                if (i > 0) fprintf(out, "->");
                fprintf(out, "%" PRId32, sc->route[i]);
            }
            fprintf(out, "\n");
        }
        dijk_scratch_free(sc);
        dijk_free_graph(g);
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
        uint8_t *csv = read_file(argv[3], &len);
        int64_t expected = strtoll(argv[4], NULL, 10);
        DijkGraph *g = dijk_build_graph(csv, len);
        DijkScratch *sc = dijk_scratch_new(g);
        int64_t metric = 0, racc = 0;
        uint32_t csum = 0;
        if (strcmp(argv[2], "sssp") == 0) dijk_run_sssp_batch(g, sc, &metric, &csum, &racc);
        else dijk_run_bidir_batch(g, sc, &metric, &csum, &racc);
        g_sink ^= (uint64_t)csum ^ (uint64_t)racc;
        dijk_scratch_free(sc);
        dijk_free_graph(g);
        free(csv);
        return metric == expected ? 0 : 1;
    }
    if (strcmp(argv[1], "bench") == 0) {
        if (argc != 5) return 2;
        size_t len = 0;
        uint8_t *csv = read_file(argv[2], &len);
        int warmups = atoi(argv[3]);
        int samples = atoi(argv[4]);

        double *t_build = (double *)malloc((size_t)samples * sizeof(double));
        double *t_sssp  = (double *)malloc((size_t)samples * sizeof(double));
        double *t_bidir = (double *)malloc((size_t)samples * sizeof(double));

        DijkGraph *g = NULL;
        for (int i = -warmups; i < samples; i++) {
            if (g) dijk_free_graph(g);
            double t0 = now_ms();
            g = dijk_build_graph(csv, len);
            double t1 = now_ms();
            g_sink ^= (uint64_t)(uint32_t)g->num_nodes ^ (uint64_t)(uint32_t)g->num_edges;
            if (i >= 0) t_build[i] = t1 - t0;
        }
        uint32_t build_csum = dijk_graph_checksum(g);
        DijkScratch *sc = dijk_scratch_new(g);

        int64_t sssp_vis = 0, bidir_reach = 0, racc = 0;
        uint32_t sssp_csum = 0, bidir_csum = 0;

        for (int i = -warmups; i < samples; i++) {
            double t0 = now_ms();
            dijk_run_sssp_batch(g, sc, &sssp_vis, &sssp_csum, &racc);
            double t1 = now_ms();
            g_sink ^= (uint64_t)sssp_csum ^ (uint64_t)racc;
            if (i >= 0) t_sssp[i] = t1 - t0;
        }
        for (int i = -warmups; i < samples; i++) {
            double t0 = now_ms();
            dijk_run_bidir_batch(g, sc, &bidir_reach, &bidir_csum, &racc);
            double t1 = now_ms();
            g_sink ^= (uint64_t)bidir_csum ^ (uint64_t)racc;
            if (i >= 0) t_bidir[i] = t1 - t0;
        }

        printf("{\"raw_bytes\":%zu,\"num_nodes\":%" PRId32 ",\"num_edges\":%" PRId32
               ",\"build_checksum\":%" PRIu32 ",\"sssp_visited\":%" PRId64
               ",\"sssp_checksum\":%" PRIu32 ",\"bidir_reachable\":%" PRId64
               ",\"bidir_checksum\":%" PRIu32 ",\"build_ms\":",
               len, g->num_nodes, g->num_edges, build_csum, sssp_vis, sssp_csum, bidir_reach, bidir_csum);
        print_ms_array(t_build, samples);
        printf(",\"sssp_ms\":");
        print_ms_array(t_sssp, samples);
        printf(",\"bidir_ms\":");
        print_ms_array(t_bidir, samples);
        printf("}\n");

        free(t_build);
        free(t_sssp);
        free(t_bidir);
        dijk_scratch_free(sc);
        dijk_free_graph(g);
        free(csv);
        return 0;
    }
    return 2;
}
