#include "dijkstra.hpp"
#include <chrono>
#include <cinttypes>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>

static std::vector<uint8_t> read_file(const char *path) {
    FILE *f = std::fopen(path, "rb");
    if (!f) { std::perror(path); std::exit(1); }
    std::fseek(f, 0, SEEK_END);
    long sz = std::ftell(f);
    std::fseek(f, 0, SEEK_SET);
    std::vector<uint8_t> buf(sz > 0 ? static_cast<size_t>(sz) : 0);
    if (sz > 0 && std::fread(buf.data(), 1, static_cast<size_t>(sz), f) != static_cast<size_t>(sz)) std::exit(1);
    std::fclose(f);
    return buf;
}

static volatile uint64_t g_sink = 0;

static int run_check_bundle(const char *bundle_path, const char *out_path) {
    std::vector<uint8_t> buf = read_file(bundle_path);
    FILE *out = std::fopen(out_path, "wb");
    if (!out) return 1;

    size_t blen = buf.size(), p = 0;
    int num_cases = 0;
    while (p < blen && buf[p] != '\n') num_cases = num_cases * 10 + (buf[p++] - '0');
    if (p < blen) ++p;

    for (int c = 0; c < num_cases; ++c) {
        bool is_sssp = (buf[p] == 's');
        while (p < blen && buf[p] != ' ') ++p;
        ++p;
        int32_t src_id = 0, dst_id = 0;
        size_t clen = 0;
        while (p < blen && buf[p] != ' ') src_id = src_id * 10 + static_cast<int32_t>(buf[p++] - '0');
        ++p;
        while (p < blen && buf[p] != ' ') dst_id = dst_id * 10 + static_cast<int32_t>(buf[p++] - '0');
        ++p;
        while (p < blen && buf[p] != '\n') clen = clen * 10 + static_cast<size_t>(buf[p++] - '0');
        ++p;

        std::span<const uint8_t> csv(buf.data() + p, clen);
        p += clen + 1;

        dijk::Graph g = dijk::build_graph(csv);
        dijk::Scratch sc(g);
        int32_t vis = 0, rlen = 0;
        int32_t dist = is_sssp
            ? dijk::query_sssp(g, sc, src_id, dst_id, vis, rlen)
            : dijk::query_bidir(g, sc, src_id, dst_id, rlen);

        if (dist < 0) {
            std::fprintf(out, "UNREACHABLE\n");
        } else {
            int32_t hops = rlen > 0 ? rlen - 1 : 0;
            std::fprintf(out, "%" PRId32 " %" PRId32 " ", dist, hops);
            for (int32_t i = 0; i < rlen; ++i) {
                if (i > 0) std::fprintf(out, "->");
                std::fprintf(out, "%" PRId32, sc.route[i]);
            }
            std::fprintf(out, "\n");
        }
    }
    std::fclose(out);
    return 0;
}

static void print_ms_array(const std::vector<double> &vals) {
    std::printf("[");
    for (size_t i = 0; i < vals.size(); ++i) {
        if (i > 0) std::printf(",");
        std::printf("%.6f", vals[i]);
    }
    std::printf("]");
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    if (std::strcmp(argv[1], "check") == 0) {
        return argc == 4 ? run_check_bundle(argv[2], argv[3]) : 2;
    }
    if (std::strcmp(argv[1], "rss") == 0) {
        if (argc != 5) return 2;
        std::vector<uint8_t> csv = read_file(argv[3]);
        int64_t expected = std::strtoll(argv[4], nullptr, 10);
        dijk::Graph g = dijk::build_graph(csv);
        dijk::Scratch sc(g);
        dijk::BatchResult r = std::strcmp(argv[2], "sssp") == 0
            ? dijk::run_sssp_batch(g, sc)
            : dijk::run_bidir_batch(g, sc);
        g_sink ^= r.checksum ^ static_cast<uint64_t>(r.route_acc);
        return r.primary == expected ? 0 : 1;
    }
    if (std::strcmp(argv[1], "bench") == 0) {
        if (argc != 5) return 2;
        std::vector<uint8_t> csv = read_file(argv[2]);
        int warmups = std::atoi(argv[3]);
        int samples = std::atoi(argv[4]);

        std::vector<double> t_build(samples), t_sssp(samples), t_bidir(samples);
        dijk::Graph g;
        using Clock = std::chrono::steady_clock;

        for (int i = -warmups; i < samples; ++i) {
            auto t0 = Clock::now();
            g = dijk::build_graph(csv);
            double dt = std::chrono::duration<double, std::milli>(Clock::now() - t0).count();
            g_sink ^= static_cast<uint64_t>(g.num_nodes) ^ static_cast<uint64_t>(g.num_edges);
            if (i >= 0) t_build[i] = dt;
        }
        uint32_t build_csum = dijk::graph_checksum(g);
        dijk::Scratch sc(g);
        dijk::BatchResult r_sssp{}, r_bidir{};

        for (int i = -warmups; i < samples; ++i) {
            auto t0 = Clock::now();
            r_sssp = dijk::run_sssp_batch(g, sc);
            double dt = std::chrono::duration<double, std::milli>(Clock::now() - t0).count();
            g_sink ^= r_sssp.checksum ^ static_cast<uint64_t>(r_sssp.route_acc);
            if (i >= 0) t_sssp[i] = dt;
        }
        for (int i = -warmups; i < samples; ++i) {
            auto t0 = Clock::now();
            r_bidir = dijk::run_bidir_batch(g, sc);
            double dt = std::chrono::duration<double, std::milli>(Clock::now() - t0).count();
            g_sink ^= r_bidir.checksum ^ static_cast<uint64_t>(r_bidir.route_acc);
            if (i >= 0) t_bidir[i] = dt;
        }

        std::printf("{\"raw_bytes\":%zu,\"num_nodes\":%" PRId32 ",\"num_edges\":%" PRId32
                    ",\"build_checksum\":%" PRIu32 ",\"sssp_visited\":%" PRId64
                    ",\"sssp_checksum\":%" PRIu32 ",\"bidir_reachable\":%" PRId64
                    ",\"bidir_checksum\":%" PRIu32 ",\"build_ms\":",
                    csv.size(), g.num_nodes, g.num_edges, build_csum,
                    r_sssp.primary, r_sssp.checksum, r_bidir.primary, r_bidir.checksum);
        print_ms_array(t_build);
        std::printf(",\"sssp_ms\":");
        print_ms_array(t_sssp);
        std::printf(",\"bidir_ms\":");
        print_ms_array(t_bidir);
        std::printf("}\n");
        return 0;
    }
    return 2;
}
