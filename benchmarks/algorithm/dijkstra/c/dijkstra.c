#include "dijkstra.h"
#include <stdlib.h>
#include <string.h>

static inline uint32_t fnv1a(uint32_t h, uint32_t v) {
    return (h ^ v) * 16777619u;
}

static inline uint64_t pack_key(int32_t dist, int32_t node) {
    return ((uint64_t)(uint32_t)dist << 32) | (uint64_t)(uint32_t)node;
}

static inline uint64_t pack_edge(int32_t dst, int32_t w) {
    return ((uint64_t)(uint32_t)w << 32) | (uint64_t)(uint32_t)dst;
}

static inline int32_t parse_dist100(const uint8_t *p, const uint8_t *end) {
    int32_t res = 0;
    int32_t place = 2;
    while (p < end) {
        uint8_t b = *p++;
        if (b == '.') break;
        res = res * 10 + (int32_t)(b - '0');
    }
    while (p < end && place > 0) {
        res = res * 10 + (int32_t)(*p++ - '0');
        place--;
    }
    while (place-- > 0) res *= 10;
    return res;
}

static void grow_id_table(DijkIdSlot **slots_ptr, uint32_t *mask_ptr, uint32_t *shift_ptr) {
    uint32_t old_cap = *mask_ptr + 1u;
    uint32_t next_log2 = (32u - *shift_ptr) + 1u;
    uint32_t cap = 1u << next_log2;
    uint32_t next_mask = cap - 1u;
    uint32_t next_shift = 32u - next_log2;
    DijkIdSlot *next = (DijkIdSlot *)malloc((size_t)cap * sizeof(DijkIdSlot));
    for (uint32_t i = 0; i < cap; i++) {
        next[i].key = 0;
        next[i].val = -1;
    }
    DijkIdSlot *old = *slots_ptr;
    for (uint32_t i = 0; i < old_cap; i++) {
        if (old[i].val >= 0) {
            uint32_t pos = (((uint32_t)old[i].key * 0x9E3779B9u) >> next_shift) & next_mask;
            while (next[pos].val >= 0) pos = (pos + 1u) & next_mask;
            next[pos] = old[i];
        }
    }
    free(old);
    *slots_ptr = next;
    *mask_ptr = next_mask;
    *shift_ptr = next_shift;
}

static inline int32_t intern_node(
    DijkIdSlot *restrict slots,
    uint32_t mask,
    uint32_t shift,
    int32_t key,
    int32_t next_id,
    int *inserted
) {
    uint32_t pos = (((uint32_t)key * 0x9E3779B9u) >> shift) & mask;
    for (;;) {
        int32_t v = slots[pos].val;
        if (v < 0) {
            slots[pos].key = key;
            slots[pos].val = next_id;
            *inserted = 1;
            return next_id;
        }
        if (slots[pos].key == key) {
            *inserted = 0;
            return v;
        }
        pos = (pos + 1u) & mask;
    }
}

static inline int32_t find_node(const DijkGraph *g, int32_t key) {
    if (g->num_nodes == 0) return -1;
    const DijkIdSlot *slots = g->id_slots;
    uint32_t mask = g->id_mask;
    uint32_t pos = (((uint32_t)key * 0x9E3779B9u) >> g->id_shift) & mask;
    for (;;) {
        int32_t v = slots[pos].val;
        if (v < 0) return -1;
        if (slots[pos].key == key) return v;
        pos = (pos + 1u) & mask;
    }
}

DijkGraph *dijk_build_graph(const uint8_t *csv, size_t len) {
    size_t est_edges = len > 64 ? (len - 46) / 32 + 32 : 32;
    uint32_t log2 = 6;
    while ((size_t)(1u << log2) < est_edges * 2) log2++;
    uint32_t init_cap = 1u << log2;
    DijkIdSlot *id_slots = (DijkIdSlot *)malloc((size_t)init_cap * sizeof(DijkIdSlot));
    for (uint32_t i = 0; i < init_cap; i++) {
        id_slots[i].key = 0;
        id_slots[i].val = -1;
    }
    uint32_t id_mask = init_cap - 1u;
    uint32_t id_shift = 32u - log2;

    size_t node_cap = est_edges;
    size_t edge_cap = est_edges;
    int32_t *idx2id = (int32_t *)malloc(node_cap * sizeof(int32_t));
    int32_t *fwd_deg = (int32_t *)calloc(node_cap, sizeof(int32_t));
    int32_t *rev_deg = (int32_t *)calloc(node_cap, sizeof(int32_t));
    uint64_t *raw_uv = (uint64_t *)malloc(edge_cap * sizeof(uint64_t));
    int32_t *raw_w = (int32_t *)malloc(edge_cap * sizeof(int32_t));

    int32_t num_nodes = 0;
    int32_t num_edges = 0;

    const uint8_t *end = csv + len;
    const uint8_t *nl0 = (const uint8_t *)memchr(csv, '\n', len);
    const uint8_t *p = nl0 ? nl0 + 1 : end;

    while (p < end) {
        const uint8_t *nl = (const uint8_t *)memchr(p, '\n', (size_t)(end - p));
        const uint8_t *line_end = nl ? nl : end;
        const uint8_t *next_p = nl ? nl + 1 : end;
        while (line_end > p && line_end[-1] <= 32) line_end--;
        if (line_end > p) {
            const uint8_t *c = p;
            while (*c != ',') c++;
            c++;
            while (*c != ',') c++;
            c++;
            int32_t s_id = 0;
            while (*c != ',') s_id = s_id * 10 + (int32_t)(*c++ - '0');
            c++;
            int32_t e_id = 0;
            while (*c != ',') e_id = e_id * 10 + (int32_t)(*c++ - '0');
            c++;
            while (*c != ',') c++;
            c++;
            int32_t w = parse_dist100(c, line_end);

            if ((uint32_t)(num_nodes + 2) * 2u >= (id_mask + 1u)) {
                grow_id_table(&id_slots, &id_mask, &id_shift);
            }
            if ((size_t)(num_nodes + 2) >= node_cap) {
                size_t new_cap = node_cap * 2;
                idx2id = (int32_t *)realloc(idx2id, new_cap * sizeof(int32_t));
                fwd_deg = (int32_t *)realloc(fwd_deg, new_cap * sizeof(int32_t));
                rev_deg = (int32_t *)realloc(rev_deg, new_cap * sizeof(int32_t));
                memset(fwd_deg + node_cap, 0, (new_cap - node_cap) * sizeof(int32_t));
                memset(rev_deg + node_cap, 0, (new_cap - node_cap) * sizeof(int32_t));
                node_cap = new_cap;
            }
            int ins = 0;
            int32_t u = intern_node(id_slots, id_mask, id_shift, s_id, num_nodes, &ins);
            if (ins) idx2id[num_nodes++] = s_id;
            int32_t v = intern_node(id_slots, id_mask, id_shift, e_id, num_nodes, &ins);
            if (ins) idx2id[num_nodes++] = e_id;

            fwd_deg[u]++;
            rev_deg[v]++;
            if ((size_t)num_edges >= edge_cap) {
                edge_cap *= 2;
                raw_uv = (uint64_t *)realloc(raw_uv, edge_cap * sizeof(uint64_t));
                raw_w = (int32_t *)realloc(raw_w, edge_cap * sizeof(int32_t));
            }
            raw_uv[num_edges] = ((uint64_t)(uint32_t)u << 32) | (uint32_t)v;
            raw_w[num_edges] = w;
            num_edges++;
        }
        p = next_p;
    }

    int32_t *fwd_head = (int32_t *)malloc((size_t)(num_nodes + 1) * sizeof(int32_t));
    int32_t *rev_head = (int32_t *)malloc((size_t)(num_nodes + 1) * sizeof(int32_t));
    int32_t *f_cur = (int32_t *)malloc((size_t)(num_nodes + 1) * sizeof(int32_t));
    int32_t *r_cur = (int32_t *)malloc((size_t)(num_nodes + 1) * sizeof(int32_t));
    int32_t f_off = 0, r_off = 0;
    for (int32_t i = 0; i < num_nodes; i++) {
        fwd_head[i] = f_off;
        f_cur[i] = f_off;
        f_off += fwd_deg[i];
        rev_head[i] = r_off;
        r_cur[i] = r_off;
        r_off += rev_deg[i];
    }
    fwd_head[num_nodes] = f_off;
    rev_head[num_nodes] = r_off;

    size_t e_alloc = num_edges > 0 ? (size_t)num_edges : 1;
    uint64_t *fwd_edges = (uint64_t *)malloc(e_alloc * sizeof(uint64_t));
    uint64_t *rev_edges = (uint64_t *)malloc(e_alloc * sizeof(uint64_t));

    for (int32_t i = 0; i < num_edges; i++) {
        uint64_t uv = raw_uv[i];
        int32_t wt = raw_w[i];
        int32_t u = (int32_t)(uv >> 32);
        int32_t v = (int32_t)(uv & 0xffffffffu);
        fwd_edges[f_cur[u]++] = pack_edge(v, wt);
        rev_edges[r_cur[v]++] = pack_edge(u, wt);
    }

    free(fwd_deg);
    free(rev_deg);
    free(raw_uv);
    free(raw_w);
    free(f_cur);
    free(r_cur);

    DijkGraph *g = (DijkGraph *)malloc(sizeof(DijkGraph));
    g->num_nodes = num_nodes;
    g->num_edges = num_edges;
    g->idx2id = idx2id;
    g->id_slots = id_slots;
    g->id_mask = id_mask;
    g->id_shift = id_shift;
    g->fwd_head = fwd_head;
    g->fwd_edges = fwd_edges;
    g->rev_head = rev_head;
    g->rev_edges = rev_edges;
    return g;
}

void dijk_free_graph(DijkGraph *g) {
    if (!g) return;
    free(g->idx2id);
    free(g->id_slots);
    free(g->fwd_head);
    free(g->fwd_edges);
    free(g->rev_head);
    free(g->rev_edges);
    free(g);
}

uint32_t dijk_graph_checksum(const DijkGraph *g) {
    uint32_t h = 0x811c9dc5u;
    h = fnv1a(h, (uint32_t)g->num_nodes);
    h = fnv1a(h, (uint32_t)g->num_edges);
    for (int32_t u = 0; u < g->num_nodes; u++) {
        int32_t beg = g->fwd_head[u];
        int32_t fin = g->fwd_head[u + 1];
        uint32_t w_sum = 0;
        for (int32_t e = beg; e < fin; e++) {
            w_sum += (uint32_t)(g->fwd_edges[e] >> 32);
        }
        h = fnv1a(h, (uint32_t)g->idx2id[u]);
        h = fnv1a(h, (uint32_t)(fin - beg));
        h = fnv1a(h, w_sum);
    }
    return h;
}

DijkScratch *dijk_scratch_new(const DijkGraph *g) {
    size_t v = g->num_nodes > 0 ? (size_t)g->num_nodes : 1;
    size_t hcap = (size_t)g->num_edges + 16 > 64 ? (size_t)g->num_edges + 16 : 64;
    DijkScratch *sc = (DijkScratch *)malloc(sizeof(DijkScratch));
    sc->dist = (int32_t *)malloc(v * sizeof(int32_t));
    sc->prev = (int32_t *)malloc(v * sizeof(int32_t));
    sc->state_f = (uint64_t *)calloc(v, sizeof(uint64_t));
    sc->state_b = (uint64_t *)calloc(v, sizeof(uint64_t));
    sc->prev_f = (int32_t *)malloc(v * sizeof(int32_t));
    sc->prev_b = (int32_t *)malloc(v * sizeof(int32_t));
    sc->epoch = 0;
    sc->heap_a = (uint64_t *)malloc(hcap * sizeof(uint64_t));
    sc->heap_b = (uint64_t *)malloc(hcap * sizeof(uint64_t));
    sc->route = (int32_t *)malloc(v * sizeof(int32_t));
    return sc;
}

void dijk_scratch_free(DijkScratch *sc) {
    if (!sc) return;
    free(sc->dist);
    free(sc->prev);
    free(sc->state_f);
    free(sc->state_b);
    free(sc->prev_f);
    free(sc->prev_b);
    free(sc->heap_a);
    free(sc->heap_b);
    free(sc->route);
    free(sc);
}

static inline void sift_up(uint64_t *restrict data, size_t i, uint64_t key) {
    while (i > 0) {
        size_t p = (i - 1) >> 2;
        uint64_t pv = data[p];
        if (key >= pv) break;
        data[i] = pv;
        i = p;
    }
    data[i] = key;
}

static inline uint64_t sift_down(uint64_t *restrict data, size_t new_len) {
    uint64_t top = data[0];
    if (new_len > 0) {
        uint64_t moved = data[new_len];
        size_t i = 0;
        while ((i << 2) + 4 <= new_len) {
            size_t c0 = (i << 2) + 1;
            uint64_t v0 = data[c0];
            uint64_t v1 = data[c0 + 1];
            uint64_t v2 = data[c0 + 2];
            uint64_t v3 = data[c0 + 3];
            uint64_t m01_v = v1 < v0 ? v1 : v0;
            size_t m01_i = v1 < v0 ? c0 + 1 : c0;
            uint64_t m23_v = v3 < v2 ? v3 : v2;
            size_t m23_i = v3 < v2 ? c0 + 3 : c0 + 2;
            uint64_t best_v = m23_v < m01_v ? m23_v : m01_v;
            size_t best_i = m23_v < m01_v ? m23_i : m01_i;
            if (moved <= best_v) {
                data[i] = moved;
                return top;
            }
            data[i] = best_v;
            i = best_i;
        }
        size_t c0 = (i << 2) + 1;
        if (c0 < new_len) {
            size_t best_i = c0;
            uint64_t best_v = data[c0];
            for (size_t c = c0 + 1; c < new_len; c++) {
                if (data[c] < best_v) {
                    best_v = data[c];
                    best_i = c;
                }
            }
            if (moved > best_v) {
                data[i] = best_v;
                i = best_i;
            }
        }
        data[i] = moved;
    }
    return top;
}

static int32_t sssp_core(
    const int32_t *restrict head,
    const uint64_t *restrict edges,
    int32_t *restrict dist,
    int32_t *restrict prev,
    uint64_t *restrict heap,
    int32_t num_nodes,
    int32_t src
) {
    for (int32_t i = 0; i < num_nodes; i++) dist[i] = DIJK_DIST_INF;
    dist[src] = 0;
    prev[src] = -1;
    heap[0] = pack_key(0, src);
    size_t hlen = 1;
    int32_t visited = 0;

    while (hlen > 0) {
        uint64_t top = sift_down(heap, --hlen);
        int32_t d = (int32_t)(top >> 32);
        int32_t u = (int32_t)(top & 0xffffffffu);
        if (d > dist[u]) continue;
        visited++;
        int32_t beg = head[u];
        int32_t fin = head[u + 1];
        for (int32_t idx = beg; idx < fin; idx++) {
            uint64_t e = edges[idx];
            int32_t to = (int32_t)(e & 0xffffffffu);
            int32_t nd = d + (int32_t)(e >> 32);
            if (nd < dist[to]) {
                dist[to] = nd;
                prev[to] = u;
                sift_up(heap, hlen++, pack_key(nd, to));
            }
        }
    }
    return visited;
}

static int32_t extract_sssp_route(
    const int32_t *restrict ids,
    const int32_t *restrict prev,
    int32_t src,
    int32_t dst,
    int32_t *restrict out_route
) {
    int32_t len = 0;
    int32_t cur = dst;
    while (cur >= 0) {
        out_route[len++] = ids[cur];
        if (cur == src) break;
        cur = prev[cur];
    }
    for (int32_t lo = 0, hi = len - 1; lo < hi; lo++, hi--) {
        int32_t tmp = out_route[lo];
        out_route[lo] = out_route[hi];
        out_route[hi] = tmp;
    }
    return len;
}

int32_t dijk_query_sssp(const DijkGraph *g, DijkScratch *sc, int32_t src_id, int32_t dst_id, int32_t *out_visited, int32_t *out_route_len) {
    int32_t s = find_node(g, src_id);
    int32_t t = find_node(g, dst_id);
    if (s < 0 || t < 0) {
        *out_visited = 0;
        *out_route_len = 0;
        return -1;
    }
    int32_t vis = sssp_core(g->fwd_head, g->fwd_edges, sc->dist, sc->prev, sc->heap_a, g->num_nodes, s);
    *out_visited = vis;
    int32_t ans = sc->dist[t];
    if (ans == DIJK_DIST_INF) {
        *out_route_len = 0;
        return -1;
    }
    *out_route_len = extract_sssp_route(g->idx2id, sc->prev, s, t, sc->route);
    return ans;
}

void dijk_run_sssp_batch(const DijkGraph *g, DijkScratch *sc, int64_t *out_visited, uint32_t *out_checksum, int64_t *out_route_acc) {
    if (g->num_nodes == 0) {
        *out_visited = 0;
        *out_checksum = 0x811c9dc5u;
        *out_route_acc = 0;
        return;
    }
    uint32_t h = 0x811c9dc5u;
    int64_t total_vis = 0;
    int64_t route_acc = 0;
    int32_t v_cnt = g->num_nodes;

    for (int32_t q = 0; q < DIJK_SSSP_QUERIES; q++) {
        int32_t s = (q * 997 + 17) % v_cnt;
        int32_t t = (q * 2027 + 521) % v_cnt;
        int32_t vis = sssp_core(g->fwd_head, g->fwd_edges, sc->dist, sc->prev, sc->heap_a, v_cnt, s);
        int32_t d = sc->dist[t];
        total_vis += vis;
        h = fnv1a(h, (uint32_t)vis);
        if (d < DIJK_DIST_INF) {
            h = fnv1a(h, (uint32_t)d);
            route_acc += extract_sssp_route(g->idx2id, sc->prev, s, t, sc->route);
        } else {
            h = fnv1a(h, 0xffffffffu);
        }
    }
    *out_visited = total_vis;
    *out_checksum = h;
    *out_route_acc = route_acc;
}

static int32_t bidir_core(
    const DijkGraph *restrict g,
    uint64_t *restrict st_f,
    uint64_t *restrict st_b,
    int32_t *restrict pf,
    int32_t *restrict pb,
    uint64_t *restrict hf,
    uint64_t *restrict hb,
    uint32_t ep,
    int32_t s,
    int32_t t,
    int32_t *out_meet
) {
    uint64_t ep64 = (uint64_t)ep << 32;
    st_f[s] = ep64;
    pf[s] = -1;
    st_b[t] = ep64;
    pb[t] = -1;

    hf[0] = pack_key(0, s);
    hb[0] = pack_key(0, t);
    size_t len_f = 1, len_b = 1;

    const int32_t *restrict f_head = g->fwd_head;
    const uint64_t *restrict f_edges = g->fwd_edges;
    const int32_t *restrict r_head = g->rev_head;
    const uint64_t *restrict r_edges = g->rev_edges;

    int64_t mu = DIJK_DIST_INF;
    int32_t meet = -1;

    while (len_f > 0 && len_b > 0) {
        while (len_f > 0) {
            uint64_t top = hf[0];
            if ((int32_t)(top >> 32) <= (int32_t)(st_f[top & 0xffffffffu] & 0xffffffffu)) break;
            (void)sift_down(hf, --len_f);
        }
        if (len_f == 0) break;

        while (len_b > 0) {
            uint64_t top = hb[0];
            if ((int32_t)(top >> 32) <= (int32_t)(st_b[top & 0xffffffffu] & 0xffffffffu)) break;
            (void)sift_down(hb, --len_b);
        }
        if (len_b == 0) break;

        int64_t top_f = (int64_t)(hf[0] >> 32);
        int64_t top_b = (int64_t)(hb[0] >> 32);
        if (top_f + top_b >= mu) break;

        if (top_f <= top_b) {
            uint64_t top = sift_down(hf, --len_f);
            int32_t d = (int32_t)(top >> 32);
            int32_t u = (int32_t)(top & 0xffffffffu);
            int32_t beg = f_head[u], fin = f_head[u + 1];
            for (int32_t idx = beg; idx < fin; idx++) {
                uint64_t e = f_edges[idx];
                int32_t to = (int32_t)(e & 0xffffffffu);
                int32_t nd = d + (int32_t)(e >> 32);
                uint64_t raw_f = st_f[to];
                int32_t cur_f = ((raw_f & 0xffffffff00000000ULL) == ep64) ? (int32_t)(raw_f & 0xffffffffu) : DIJK_DIST_INF;
                if (nd < cur_f) {
                    st_f[to] = ep64 | (uint32_t)nd;
                    pf[to] = u;
                    sift_up(hf, len_f++, pack_key(nd, to));
                    uint64_t raw_b = st_b[to];
                    if ((raw_b & 0xffffffff00000000ULL) == ep64) {
                        int64_t cand = (int64_t)nd + (int64_t)(raw_b & 0xffffffffu);
                        if (cand < mu) {
                            mu = cand;
                            meet = to;
                        }
                    }
                }
            }
        } else {
            uint64_t top = sift_down(hb, --len_b);
            int32_t d = (int32_t)(top >> 32);
            int32_t u = (int32_t)(top & 0xffffffffu);
            int32_t beg = r_head[u], fin = r_head[u + 1];
            for (int32_t idx = beg; idx < fin; idx++) {
                uint64_t e = r_edges[idx];
                int32_t frm = (int32_t)(e & 0xffffffffu);
                int32_t nd = d + (int32_t)(e >> 32);
                uint64_t raw_b = st_b[frm];
                int32_t cur_b = ((raw_b & 0xffffffff00000000ULL) == ep64) ? (int32_t)(raw_b & 0xffffffffu) : DIJK_DIST_INF;
                if (nd < cur_b) {
                    st_b[frm] = ep64 | (uint32_t)nd;
                    pb[frm] = u;
                    sift_up(hb, len_b++, pack_key(nd, frm));
                    uint64_t raw_f = st_f[frm];
                    if ((raw_f & 0xffffffff00000000ULL) == ep64) {
                        int64_t cand = (int64_t)(raw_f & 0xffffffffu) + (int64_t)nd;
                        if (cand < mu) {
                            mu = cand;
                            meet = frm;
                        }
                    }
                }
            }
        }
    }
    *out_meet = meet;
    return meet < 0 ? -1 : (int32_t)mu;
}

static int32_t stitch_bidir_route(
    const int32_t *restrict ids,
    const int32_t *restrict pf,
    const int32_t *restrict pb,
    int32_t meet,
    int32_t *restrict out_route
) {
    int32_t len = 0;
    for (int32_t cur = meet; cur >= 0; cur = pf[cur]) {
        out_route[len++] = ids[cur];
    }
    for (int32_t lo = 0, hi = len - 1; lo < hi; lo++, hi--) {
        int32_t tmp = out_route[lo];
        out_route[lo] = out_route[hi];
        out_route[hi] = tmp;
    }
    for (int32_t cur = pb[meet]; cur >= 0; cur = pb[cur]) {
        out_route[len++] = ids[cur];
    }
    return len;
}

static inline uint32_t bump_epoch(DijkScratch *sc, int32_t v_cnt) {
    uint32_t ep = ++sc->epoch;
    if (ep == 0) {
        size_t n = v_cnt > 0 ? (size_t)v_cnt : 1;
        memset(sc->state_f, 0, n * sizeof(uint64_t));
        memset(sc->state_b, 0, n * sizeof(uint64_t));
        sc->epoch = 1;
        ep = 1;
    }
    return ep;
}

int32_t dijk_query_bidir(const DijkGraph *g, DijkScratch *sc, int32_t src_id, int32_t dst_id, int32_t *out_route_len) {
    int32_t s = find_node(g, src_id);
    int32_t t = find_node(g, dst_id);
    if (s < 0 || t < 0) {
        *out_route_len = 0;
        return -1;
    }
    if (s == t) {
        sc->route[0] = src_id;
        *out_route_len = 1;
        return 0;
    }
    uint32_t ep = bump_epoch(sc, g->num_nodes);
    int32_t meet = -1;
    int32_t ans = bidir_core(g, sc->state_f, sc->state_b, sc->prev_f, sc->prev_b, sc->heap_a, sc->heap_b, ep, s, t, &meet);
    *out_route_len = ans >= 0 ? stitch_bidir_route(g->idx2id, sc->prev_f, sc->prev_b, meet, sc->route) : 0;
    return ans;
}

void dijk_run_bidir_batch(const DijkGraph *g, DijkScratch *sc, int64_t *out_reachable, uint32_t *out_checksum, int64_t *out_route_acc) {
    if (g->num_nodes == 0) {
        *out_reachable = 0;
        *out_checksum = 0x811c9dc5u;
        *out_route_acc = 0;
        return;
    }
    uint32_t h = 0x811c9dc5u;
    int64_t reachable = 0;
    int64_t route_acc = 0;
    int32_t v_cnt = g->num_nodes;

    for (int32_t q = 0; q < DIJK_BIDIR_QUERIES; q++) {
        int32_t s = (q * 613 + 7) % v_cnt;
        int32_t t = (q * 1493 + 311) % v_cnt;
        if (s == t) {
            sc->route[0] = g->idx2id[s];
            reachable++;
            route_acc++;
            h = fnv1a(h, 0u);
        } else {
            uint32_t ep = bump_epoch(sc, v_cnt);
            int32_t meet = -1;
            int32_t ans = bidir_core(g, sc->state_f, sc->state_b, sc->prev_f, sc->prev_b, sc->heap_a, sc->heap_b, ep, s, t, &meet);
            if (ans >= 0) {
                reachable++;
                h = fnv1a(h, (uint32_t)ans);
                route_acc += stitch_bidir_route(g->idx2id, sc->prev_f, sc->prev_b, meet, sc->route);
            } else {
                h = fnv1a(h, 0xffffffffu);
            }
        }
    }
    *out_reachable = reachable;
    *out_checksum = h;
    *out_route_acc = route_acc;
}
