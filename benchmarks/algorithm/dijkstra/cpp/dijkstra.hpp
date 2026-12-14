#pragma once

#include <cstddef>
#include <cstdint>
#include <span>
#include <vector>

namespace dijk {

inline constexpr int32_t DIST_INF = 0x7fffffff;
inline constexpr int32_t SSSP_QUERIES = 16;
inline constexpr int32_t BIDIR_QUERIES = 64;

struct IdSlot {
    int32_t key;
    int32_t val;
};

struct Graph {
    int32_t num_nodes = 0;
    int32_t num_edges = 0;
    std::vector<int32_t> idx2id;
    std::vector<IdSlot> id_slots;
    uint32_t id_mask = 0;
    uint32_t id_shift = 0;
    std::vector<int32_t> fwd_head;
    std::vector<uint64_t> fwd_edges;
    std::vector<int32_t> rev_head;
    std::vector<uint64_t> rev_edges;
};

struct Scratch {
    std::vector<int32_t> dist;
    std::vector<int32_t> prev;
    std::vector<uint64_t> state_f;
    std::vector<uint64_t> state_b;
    std::vector<int32_t> prev_f;
    std::vector<int32_t> prev_b;
    uint32_t epoch = 0;
    std::vector<uint64_t> heap_a;
    std::vector<uint64_t> heap_b;
    std::vector<int32_t> route;

    explicit Scratch(const Graph &g);
};

struct BatchResult {
    int64_t primary = 0;
    uint32_t checksum = 0;
    int64_t route_acc = 0;
};

Graph build_graph(std::span<const uint8_t> csv) noexcept;
uint32_t graph_checksum(const Graph &g) noexcept;

int32_t query_sssp(const Graph &g, Scratch &sc, int32_t src_id, int32_t dst_id, int32_t &out_visited, int32_t &out_route_len) noexcept;
int32_t query_bidir(const Graph &g, Scratch &sc, int32_t src_id, int32_t dst_id, int32_t &out_route_len) noexcept;

BatchResult run_sssp_batch(const Graph &g, Scratch &sc) noexcept;
BatchResult run_bidir_batch(const Graph &g, Scratch &sc) noexcept;

} // namespace dijk
