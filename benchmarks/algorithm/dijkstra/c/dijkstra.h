#ifndef TSUZURI_BENCH_DIJKSTRA_H
#define TSUZURI_BENCH_DIJKSTRA_H

#include <stddef.h>
#include <stdint.h>

#define DIJK_DIST_INF      0x7fffffff
#define DIJK_SSSP_QUERIES  16
#define DIJK_BIDIR_QUERIES 64

typedef struct {
    int32_t key;
    int32_t val;
} DijkIdSlot;

typedef struct {
    int32_t num_nodes;
    int32_t num_edges;
    int32_t *idx2id;
    DijkIdSlot *id_slots;
    uint32_t id_mask;
    uint32_t id_shift;
    int32_t *fwd_head;
    uint64_t *fwd_edges;
    int32_t *rev_head;
    uint64_t *rev_edges;
} DijkGraph;

typedef struct {
    int32_t *dist;
    int32_t *prev;
    uint64_t *state_f;
    uint64_t *state_b;
    int32_t *prev_f;
    int32_t *prev_b;
    uint32_t epoch;
    uint64_t *heap_a;
    uint64_t *heap_b;
    int32_t *route;
} DijkScratch;

DijkGraph *dijk_build_graph(const uint8_t *csv, size_t len);
void dijk_free_graph(DijkGraph *g);
uint32_t dijk_graph_checksum(const DijkGraph *g);

DijkScratch *dijk_scratch_new(const DijkGraph *g);
void dijk_scratch_free(DijkScratch *sc);

int32_t dijk_query_sssp(const DijkGraph *g, DijkScratch *sc, int32_t src_id, int32_t dst_id, int32_t *out_visited, int32_t *out_route_len);
int32_t dijk_query_bidir(const DijkGraph *g, DijkScratch *sc, int32_t src_id, int32_t dst_id, int32_t *out_route_len);

void dijk_run_sssp_batch(const DijkGraph *g, DijkScratch *sc, int64_t *out_visited, uint32_t *out_checksum, int64_t *out_route_acc);
void dijk_run_bidir_batch(const DijkGraph *g, DijkScratch *sc, int64_t *out_reachable, uint32_t *out_checksum, int64_t *out_route_acc);

#endif
