#include "dijkstra.hpp"
#include <algorithm>
#include <cstring>

namespace dijk {

namespace {

inline constexpr uint32_t fnv1a(uint32_t h, uint32_t v) noexcept {
    return (h ^ v) * 16777619u;
}

inline constexpr uint64_t pack_key(int32_t dist, int32_t node) noexcept {
    return (static_cast<uint64_t>(static_cast<uint32_t>(dist)) << 32) | static_cast<uint32_t>(node);
}

inline constexpr uint64_t pack_edge(int32_t dst, int32_t w) noexcept {
    return (static_cast<uint64_t>(static_cast<uint32_t>(w)) << 32) | static_cast<uint32_t>(dst);
}

inline int32_t parse_dist100(const uint8_t *p, const uint8_t *end) noexcept {
    int32_t res = 0;
    int32_t place = 2;
    while (p < end) {
        uint8_t b = *p++;
        if (b == '.') break;
        res = res * 10 + static_cast<int32_t>(b - '0');
    }
    while (p < end && place > 0) {
        res = res * 10 + static_cast<int32_t>(*p++ - '0');
        --place;
    }
    while (place-- > 0) res *= 10;
    return res;
}

void grow_id_table(std::vector<IdSlot> &slots, uint32_t &mask, uint32_t &shift) noexcept {
    uint32_t next_log2 = (32u - shift) + 1u;
    uint32_t cap = 1u << next_log2;
    uint32_t next_mask = cap - 1u;
    uint32_t next_shift = 32u - next_log2;
    std::vector<IdSlot> next(cap, IdSlot{0, -1});
    for (const IdSlot &s : slots) {
        if (s.val >= 0) {
            uint32_t pos = ((static_cast<uint32_t>(s.key) * 0x9E3779B9u) >> next_shift) & next_mask;
            while (next[pos].val >= 0) pos = (pos + 1u) & next_mask;
            next[pos] = s;
        }
    }
    slots.swap(next);
    mask = next_mask;
    shift = next_shift;
}

inline int32_t intern_node(IdSlot *__restrict slots, uint32_t mask, uint32_t shift, int32_t key, int32_t next_id, bool &inserted) noexcept {
    uint32_t pos = ((static_cast<uint32_t>(key) * 0x9E3779B9u) >> shift) & mask;
    for (;;) {
        int32_t v = slots[pos].val;
        if (v < 0) {
            slots[pos] = IdSlot{key, next_id};
            inserted = true;
            return next_id;
        }
        if (slots[pos].key == key) {
            inserted = false;
            return v;
        }
        pos = (pos + 1u) & mask;
    }
}

inline int32_t find_node(const Graph &g, int32_t key) noexcept {
    if (g.num_nodes == 0) return -1;
    const IdSlot *slots = g.id_slots.data();
    uint32_t mask = g.id_mask;
    uint32_t pos = ((static_cast<uint32_t>(key) * 0x9E3779B9u) >> g.id_shift) & mask;
    for (;;) {
        int32_t v = slots[pos].val;
        if (v < 0) return -1;
        if (slots[pos].key == key) return v;
        pos = (pos + 1u) & mask;
    }
}

inline void sift_up(uint64_t *__restrict data, size_t i, uint64_t key) noexcept {
    while (i > 0) {
        size_t p = (i - 1) >> 2;
        uint64_t pv = data[p];
        if (key >= pv) break;
        data[i] = pv;
        i = p;
    }
    data[i] = key;
}

inline uint64_t sift_down(uint64_t *__restrict data, size_t new_len) noexcept {
    uint64_t top = data[0];
    if (new_len > 0) {
        uint64_t moved = data[new_len];
        size_t i = 0;
        while ((i << 2) + 4 <= new_len) {
            size_t c0 = (i << 2) + 1;
            uint64_t v0 = data[c0], v1 = data[c0 + 1], v2 = data[c0 + 2], v3 = data[c0 + 3];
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
            for (size_t c = c0 + 1; c < new_len; ++c) {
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

int32_t sssp_core(
    const int32_t *__restrict head,
    const uint64_t *__restrict edges,
    int32_t *__restrict dist,
    int32_t *__restrict prev,
    uint64_t *__restrict heap,
    int32_t num_nodes,
    int32_t src
) noexcept {
    std::fill_n(dist, num_nodes, DIST_INF);
    dist[src] = 0;
    prev[src] = -1;
    heap[0] = pack_key(0, src);
    size_t hlen = 1;
    int32_t visited = 0;

    while (hlen > 0) {
        uint64_t top = sift_down(heap, --hlen);
        int32_t d = static_cast<int32_t>(top >> 32);
        int32_t u = static_cast<int32_t>(top & 0xffffffffu);
        if (d > dist[u]) continue;
        ++visited;
        int32_t beg = head[u], fin = head[u + 1];
        for (int32_t idx = beg; idx < fin; ++idx) {
            uint64_t e = edges[idx];
            int32_t to = static_cast<int32_t>(e & 0xffffffffu);
            int32_t nd = d + static_cast<int32_t>(e >> 32);
            if (nd < dist[to]) {
                dist[to] = nd;
                prev[to] = u;
                sift_up(heap, hlen++, pack_key(nd, to));
            }
        }
    }
    return visited;
}

int32_t extract_sssp_route(const int32_t *__restrict ids, const int32_t *__restrict prev, int32_t src, int32_t dst, int32_t *__restrict out_route) noexcept {
    int32_t len = 0;
    for (int32_t cur = dst; cur >= 0; cur = prev[cur]) {
        out_route[len++] = ids[cur];
        if (cur == src) break;
    }
    std::reverse(out_route, out_route + len);
    return len;
}

int32_t bidir_core(
    const Graph &g,
    uint64_t *__restrict st_f,
    uint64_t *__restrict st_b,
    int32_t *__restrict pf,
    int32_t *__restrict pb,
    uint64_t *__restrict hf,
    uint64_t *__restrict hb,
    uint32_t ep,
    int32_t s,
    int32_t t,
    int32_t &out_meet
) noexcept {
    const uint64_t ep64 = static_cast<uint64_t>(ep) << 32;
    st_f[s] = ep64;
    pf[s] = -1;
    st_b[t] = ep64;
    pb[t] = -1;

    hf[0] = pack_key(0, s);
    hb[0] = pack_key(0, t);
    size_t len_f = 1, len_b = 1;

    const int32_t *__restrict f_head = g.fwd_head.data();
    const uint64_t *__restrict f_edges = g.fwd_edges.data();
    const int32_t *__restrict r_head = g.rev_head.data();
    const uint64_t *__restrict r_edges = g.rev_edges.data();

    int64_t mu = DIST_INF;
    int32_t meet = -1;

    while (len_f > 0 && len_b > 0) {
        while (len_f > 0) {
            uint64_t top = hf[0];
            if (static_cast<int32_t>(top >> 32) <= static_cast<int32_t>(st_f[top & 0xffffffffu] & 0xffffffffu)) break;
            (void)sift_down(hf, --len_f);
        }
        if (len_f == 0) break;

        while (len_b > 0) {
            uint64_t top = hb[0];
            if (static_cast<int32_t>(top >> 32) <= static_cast<int32_t>(st_b[top & 0xffffffffu] & 0xffffffffu)) break;
            (void)sift_down(hb, --len_b);
        }
        if (len_b == 0) break;

        int64_t top_f = static_cast<int64_t>(hf[0] >> 32);
        int64_t top_b = static_cast<int64_t>(hb[0] >> 32);
        if (top_f + top_b >= mu) break;

        if (top_f <= top_b) {
            uint64_t top = sift_down(hf, --len_f);
            int32_t d = static_cast<int32_t>(top >> 32);
            int32_t u = static_cast<int32_t>(top & 0xffffffffu);
            int32_t beg = f_head[u], fin = f_head[u + 1];
            for (int32_t idx = beg; idx < fin; ++idx) {
                uint64_t e = f_edges[idx];
                int32_t to = static_cast<int32_t>(e & 0xffffffffu);
                int32_t nd = d + static_cast<int32_t>(e >> 32);
                uint64_t raw_f = st_f[to];
                int32_t cur_f = ((raw_f & 0xffffffff00000000ULL) == ep64) ? static_cast<int32_t>(raw_f & 0xffffffffu) : DIST_INF;
                if (nd < cur_f) {
                    st_f[to] = ep64 | static_cast<uint32_t>(nd);
                    pf[to] = u;
                    sift_up(hf, len_f++, pack_key(nd, to));
                    uint64_t raw_b = st_b[to];
                    if ((raw_b & 0xffffffff00000000ULL) == ep64) {
                        int64_t cand = static_cast<int64_t>(nd) + static_cast<int64_t>(raw_b & 0xffffffffu);
                        if (cand < mu) {
                            mu = cand;
                            meet = to;
                        }
                    }
                }
            }
        } else {
            uint64_t top = sift_down(hb, --len_b);
            int32_t d = static_cast<int32_t>(top >> 32);
            int32_t u = static_cast<int32_t>(top & 0xffffffffu);
            int32_t beg = r_head[u], fin = r_head[u + 1];
            for (int32_t idx = beg; idx < fin; ++idx) {
                uint64_t e = r_edges[idx];
                int32_t frm = static_cast<int32_t>(e & 0xffffffffu);
                int32_t nd = d + static_cast<int32_t>(e >> 32);
                uint64_t raw_b = st_b[frm];
                int32_t cur_b = ((raw_b & 0xffffffff00000000ULL) == ep64) ? static_cast<int32_t>(raw_b & 0xffffffffu) : DIST_INF;
                if (nd < cur_b) {
                    st_b[frm] = ep64 | static_cast<uint32_t>(nd);
                    pb[frm] = u;
                    sift_up(hb, len_b++, pack_key(nd, frm));
                    uint64_t raw_f = st_f[frm];
                    if ((raw_f & 0xffffffff00000000ULL) == ep64) {
                        int64_t cand = static_cast<int64_t>(raw_f & 0xffffffffu) + static_cast<int64_t>(nd);
                        if (cand < mu) {
                            mu = cand;
                            meet = frm;
                        }
                    }
                }
            }
        }
    }
    out_meet = meet;
    return meet < 0 ? -1 : static_cast<int32_t>(mu);
}

int32_t stitch_bidir_route(const int32_t *__restrict ids, const int32_t *__restrict pf, const int32_t *__restrict pb, int32_t meet, int32_t *__restrict out_route) noexcept {
    int32_t len = 0;
    for (int32_t cur = meet; cur >= 0; cur = pf[cur]) out_route[len++] = ids[cur];
    std::reverse(out_route, out_route + len);
    for (int32_t cur = pb[meet]; cur >= 0; cur = pb[cur]) out_route[len++] = ids[cur];
    return len;
}

inline uint32_t bump_epoch(Scratch &sc) noexcept {
    uint32_t ep = ++sc.epoch;
    if (ep == 0) [[unlikely]] {
        std::fill(sc.state_f.begin(), sc.state_f.end(), 0ULL);
        std::fill(sc.state_b.begin(), sc.state_b.end(), 0ULL);
        sc.epoch = 1;
        ep = 1;
    }
    return ep;
}

} // namespace

Scratch::Scratch(const Graph &g) {
    size_t v = g.num_nodes > 0 ? static_cast<size_t>(g.num_nodes) : 1;
    size_t hcap = std::max<size_t>(64, static_cast<size_t>(g.num_edges) + 16);
    dist.resize(v);
    prev.resize(v);
    state_f.assign(v, 0ULL);
    state_b.assign(v, 0ULL);
    prev_f.resize(v);
    prev_b.resize(v);
    heap_a.resize(hcap);
    heap_b.resize(hcap);
    route.resize(v);
}

Graph build_graph(std::span<const uint8_t> csv) noexcept {
    size_t len = csv.size();
    size_t est_edges = len > 64 ? (len - 46) / 32 + 32 : 32;
    uint32_t log2 = 6;
    while ((size_t(1) << log2) < est_edges * 2) ++log2;
    uint32_t init_cap = 1u << log2;

    Graph g;
    g.id_slots.assign(init_cap, IdSlot{0, -1});
    g.id_mask = init_cap - 1u;
    g.id_shift = 32u - log2;
    g.idx2id.reserve(est_edges);

    std::vector<int32_t> fwd_deg;
    std::vector<int32_t> rev_deg;
    std::vector<uint64_t> raw_uv;
    std::vector<int32_t> raw_w;
    fwd_deg.reserve(est_edges);
    rev_deg.reserve(est_edges);
    raw_uv.reserve(est_edges);
    raw_w.reserve(est_edges);

    const uint8_t *base = csv.data();
    const uint8_t *end = base + len;
    const uint8_t *nl0 = static_cast<const uint8_t *>(std::memchr(base, '\n', len));
    const uint8_t *p = nl0 ? nl0 + 1 : end;

    while (p < end) {
        const uint8_t *nl = static_cast<const uint8_t *>(std::memchr(p, '\n', static_cast<size_t>(end - p)));
        const uint8_t *line_end = nl ? nl : end;
        const uint8_t *next_p = nl ? nl + 1 : end;
        while (line_end > p && line_end[-1] <= 32) --line_end;
        if (line_end > p) {
            const uint8_t *c = p;
            while (*c != ',') ++c;
            ++c;
            while (*c != ',') ++c;
            ++c;
            int32_t s_id = 0;
            while (*c != ',') s_id = s_id * 10 + static_cast<int32_t>(*c++ - '0');
            ++c;
            int32_t e_id = 0;
            while (*c != ',') e_id = e_id * 10 + static_cast<int32_t>(*c++ - '0');
            ++c;
            while (*c != ',') ++c;
            ++c;
            int32_t w = parse_dist100(c, line_end);

            if (static_cast<uint32_t>(g.num_nodes + 2) * 2u >= static_cast<uint32_t>(g.id_slots.size())) [[unlikely]] {
                grow_id_table(g.id_slots, g.id_mask, g.id_shift);
            }
            bool ins = false;
            int32_t u = intern_node(g.id_slots.data(), g.id_mask, g.id_shift, s_id, g.num_nodes, ins);
            if (ins) {
                ++g.num_nodes;
                g.idx2id.push_back(s_id);
                fwd_deg.push_back(0);
                rev_deg.push_back(0);
            }
            int32_t v = intern_node(g.id_slots.data(), g.id_mask, g.id_shift, e_id, g.num_nodes, ins);
            if (ins) {
                ++g.num_nodes;
                g.idx2id.push_back(e_id);
                fwd_deg.push_back(0);
                rev_deg.push_back(0);
            }
            fwd_deg[u]++;
            rev_deg[v]++;
            raw_uv.push_back((static_cast<uint64_t>(static_cast<uint32_t>(u)) << 32) | static_cast<uint32_t>(v));
            raw_w.push_back(w);
            ++g.num_edges;
        }
        p = next_p;
    }

    size_t v_cnt = static_cast<size_t>(g.num_nodes);
    size_t e_cnt = static_cast<size_t>(g.num_edges);
    g.fwd_head.resize(v_cnt + 1);
    g.rev_head.resize(v_cnt + 1);
    std::vector<int32_t> f_cur(v_cnt + 1), r_cur(v_cnt + 1);

    int32_t f_off = 0, r_off = 0;
    for (size_t i = 0; i < v_cnt; ++i) {
        g.fwd_head[i] = f_cur[i] = f_off;
        f_off += fwd_deg[i];
        g.rev_head[i] = r_cur[i] = r_off;
        r_off += rev_deg[i];
    }
    g.fwd_head[v_cnt] = f_off;
    g.rev_head[v_cnt] = r_off;

    g.fwd_edges.resize(e_cnt);
    g.rev_edges.resize(e_cnt);
    for (size_t i = 0; i < e_cnt; ++i) {
        uint64_t uv = raw_uv[i];
        int32_t wt = raw_w[i];
        int32_t u = static_cast<int32_t>(uv >> 32);
        int32_t v = static_cast<int32_t>(uv & 0xffffffffu);
        g.fwd_edges[f_cur[u]++] = pack_edge(v, wt);
        g.rev_edges[r_cur[v]++] = pack_edge(u, wt);
    }
    return g;
}

uint32_t graph_checksum(const Graph &g) noexcept {
    uint32_t h = 0x811c9dc5u;
    h = fnv1a(h, static_cast<uint32_t>(g.num_nodes));
    h = fnv1a(h, static_cast<uint32_t>(g.num_edges));
    for (int32_t u = 0; u < g.num_nodes; ++u) {
        int32_t beg = g.fwd_head[u], fin = g.fwd_head[u + 1];
        uint32_t w_sum = 0;
        for (int32_t e = beg; e < fin; ++e) w_sum += static_cast<uint32_t>(g.fwd_edges[e] >> 32);
        h = fnv1a(h, static_cast<uint32_t>(g.idx2id[u]));
        h = fnv1a(h, static_cast<uint32_t>(fin - beg));
        h = fnv1a(h, w_sum);
    }
    return h;
}

int32_t query_sssp(const Graph &g, Scratch &sc, int32_t src_id, int32_t dst_id, int32_t &out_visited, int32_t &out_route_len) noexcept {
    int32_t s = find_node(g, src_id);
    int32_t t = find_node(g, dst_id);
    if (s < 0 || t < 0) {
        out_visited = 0;
        out_route_len = 0;
        return -1;
    }
    out_visited = sssp_core(g.fwd_head.data(), g.fwd_edges.data(), sc.dist.data(), sc.prev.data(), sc.heap_a.data(), g.num_nodes, s);
    int32_t ans = sc.dist[t];
    if (ans == DIST_INF) {
        out_route_len = 0;
        return -1;
    }
    out_route_len = extract_sssp_route(g.idx2id.data(), sc.prev.data(), s, t, sc.route.data());
    return ans;
}

int32_t query_bidir(const Graph &g, Scratch &sc, int32_t src_id, int32_t dst_id, int32_t &out_route_len) noexcept {
    int32_t s = find_node(g, src_id);
    int32_t t = find_node(g, dst_id);
    if (s < 0 || t < 0) {
        out_route_len = 0;
        return -1;
    }
    if (s == t) {
        sc.route[0] = src_id;
        out_route_len = 1;
        return 0;
    }
    uint32_t ep = bump_epoch(sc);
    int32_t meet = -1;
    int32_t ans = bidir_core(g, sc.state_f.data(), sc.state_b.data(), sc.prev_f.data(), sc.prev_b.data(), sc.heap_a.data(), sc.heap_b.data(), ep, s, t, meet);
    out_route_len = ans >= 0 ? stitch_bidir_route(g.idx2id.data(), sc.prev_f.data(), sc.prev_b.data(), meet, sc.route.data()) : 0;
    return ans;
}

BatchResult run_sssp_batch(const Graph &g, Scratch &sc) noexcept {
    if (g.num_nodes == 0) return {0, 0x811c9dc5u, 0};
    uint32_t h = 0x811c9dc5u;
    int64_t total_vis = 0, route_acc = 0;
    int32_t v_cnt = g.num_nodes;
    for (int32_t q = 0; q < SSSP_QUERIES; ++q) {
        int32_t s = (q * 997 + 17) % v_cnt;
        int32_t t = (q * 2027 + 521) % v_cnt;
        int32_t vis = sssp_core(g.fwd_head.data(), g.fwd_edges.data(), sc.dist.data(), sc.prev.data(), sc.heap_a.data(), v_cnt, s);
        int32_t d = sc.dist[t];
        total_vis += vis;
        h = fnv1a(h, static_cast<uint32_t>(vis));
        if (d < DIST_INF) {
            h = fnv1a(h, static_cast<uint32_t>(d));
            route_acc += extract_sssp_route(g.idx2id.data(), sc.prev.data(), s, t, sc.route.data());
        } else {
            h = fnv1a(h, 0xffffffffu);
        }
    }
    return {total_vis, h, route_acc};
}

BatchResult run_bidir_batch(const Graph &g, Scratch &sc) noexcept {
    if (g.num_nodes == 0) return {0, 0x811c9dc5u, 0};
    uint32_t h = 0x811c9dc5u;
    int64_t reachable = 0, route_acc = 0;
    int32_t v_cnt = g.num_nodes;
    for (int32_t q = 0; q < BIDIR_QUERIES; ++q) {
        int32_t s = (q * 613 + 7) % v_cnt;
        int32_t t = (q * 1493 + 311) % v_cnt;
        if (s == t) {
            sc.route[0] = g.idx2id[s];
            ++reachable;
            ++route_acc;
            h = fnv1a(h, 0u);
        } else {
            uint32_t ep = bump_epoch(sc);
            int32_t meet = -1;
            int32_t ans = bidir_core(g, sc.state_f.data(), sc.state_b.data(), sc.prev_f.data(), sc.prev_b.data(), sc.heap_a.data(), sc.heap_b.data(), ep, s, t, meet);
            if (ans >= 0) {
                ++reachable;
                h = fnv1a(h, static_cast<uint32_t>(ans));
                route_acc += stitch_bidir_route(g.idx2id.data(), sc.prev_f.data(), sc.prev_b.data(), meet, sc.route.data());
            } else {
                h = fnv1a(h, 0xffffffffu);
            }
        }
    }
    return {reachable, h, route_acc};
}

} // namespace dijk
