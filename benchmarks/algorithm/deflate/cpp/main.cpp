#include "deflate.hpp"
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <memory>
#include <string_view>
#include <vector>

namespace {

std::vector<uint8_t> read_file(const char *path) {
    std::ifstream f(path, std::ios::binary | std::ios::ate);
    if (!f) std::exit(1);
    auto sz = static_cast<size_t>(f.tellg());
    f.seekg(0);
    std::vector<uint8_t> buf(sz);
    if (sz > 0 && !f.read(reinterpret_cast<char *>(buf.data()), static_cast<std::streamsize>(sz))) std::exit(1);
    return buf;
}

void write_file(const char *path, std::span<const uint8_t> data) {
    std::ofstream f(path, std::ios::binary | std::ios::trunc);
    if (!f) std::exit(1);
    if (!data.empty() && !f.write(reinterpret_cast<const char *>(data.data()), static_cast<std::streamsize>(data.size()))) std::exit(1);
}

double now_ms() {
    using clock = std::chrono::steady_clock;
    return std::chrono::duration<double, std::milli>(clock::now().time_since_epoch()).count();
}

volatile uint64_t g_sink = 0;

} // namespace

int main(int argc, char **argv) {
    using namespace tzbench::deflate;
    if (argc < 2) return 2;
    std::string_view cmd = argv[1];

    if (cmd == "check") {
        if (argc != 7) return 2;
        auto raw = read_file(argv[2]);
        auto can = read_file(argv[5]);
        std::vector<uint8_t> out_fast(max_compressed_size(raw.size()));
        std::vector<uint8_t> out_def(max_compressed_size(raw.size()));
        std::vector<uint8_t> out_dec(raw.size() + 16);
        auto scratch = std::make_unique<Scratch>();
        size_t fn = compress_fast(raw, out_fast, *scratch);
        size_t dn = compress_default(raw, out_def, *scratch);
        auto dec = decompress(can, std::span(out_dec).first(raw.size()));
        if (fn == 0 || dn == 0 || !dec || *dec != raw.size()) return 1;
        write_file(argv[3], std::span(out_fast).first(fn));
        write_file(argv[4], std::span(out_def).first(dn));
        write_file(argv[6], std::span(out_dec).first(*dec));
        return 0;
    }

    if (cmd == "rss") {
        if (argc != 5) return 2;
        std::string_view mode = argv[2];
        auto in_buf = read_file(argv[3]);
        size_t expected = std::strtoull(argv[4], nullptr, 10);
        if (mode == "decompress") {
            std::vector<uint8_t> out(expected + 16);
            auto dec = decompress(in_buf, std::span(out).first(expected));
            if (!dec || *dec != expected) return 1;
            g_sink ^= expected > 0 ? out[expected >> 1] : 0;
        } else {
            std::vector<uint8_t> out(max_compressed_size(in_buf.size()));
            auto scratch = std::make_unique<Scratch>();
            size_t n = (mode == "fast")
                ? compress_fast(in_buf, out, *scratch)
                : compress_default(in_buf, out, *scratch);
            if (n == 0) return 1;
            g_sink ^= out[n >> 1] ^ n;
        }
        return 0;
    }

    if (cmd == "bench") {
        if (argc != 6) return 2;
        auto raw = read_file(argv[2]);
        auto can = read_file(argv[3]);
        int warmups = std::atoi(argv[4]);
        int samples = std::atoi(argv[5]);
        std::vector<uint8_t> out_fast(max_compressed_size(raw.size()));
        std::vector<uint8_t> out_def(max_compressed_size(raw.size()));
        std::vector<uint8_t> out_dec(raw.size() + 16);
        auto scratch = std::make_unique<Scratch>();

        size_t fn = compress_fast(raw, out_fast, *scratch);
        auto rt1 = decompress(std::span(out_fast).first(fn), std::span(out_dec).first(raw.size()));
        if (!rt1 || *rt1 != raw.size() || std::memcmp(raw.data(), out_dec.data(), raw.size()) != 0) return 1;
        size_t dn = compress_default(raw, out_def, *scratch);
        auto rt2 = decompress(std::span(out_def).first(dn), std::span(out_dec).first(raw.size()));
        if (!rt2 || *rt2 != raw.size() || std::memcmp(raw.data(), out_dec.data(), raw.size()) != 0) return 1;
        auto rt3 = decompress(can, std::span(out_dec).first(raw.size()));
        if (!rt3 || *rt3 != raw.size() || std::memcmp(raw.data(), out_dec.data(), raw.size()) != 0) return 1;

        std::vector<double> t_fast(samples), t_def(samples), t_dec(samples);
        for (int i = -warmups; i < samples; i++) {
            double t0 = now_ms();
            size_t n = compress_fast(raw, out_fast, *scratch);
            double dt = now_ms() - t0;
            g_sink ^= out_fast[n >> 1] ^ n;
            if (i >= 0) t_fast[i] = dt;
        }
        for (int i = -warmups; i < samples; i++) {
            double t0 = now_ms();
            size_t n = compress_default(raw, out_def, *scratch);
            double dt = now_ms() - t0;
            g_sink ^= out_def[n >> 1] ^ n;
            if (i >= 0) t_def[i] = dt;
        }
        for (int i = -warmups; i < samples; i++) {
            double t0 = now_ms();
            auto dec = decompress(can, std::span(out_dec).first(raw.size()));
            double dt = now_ms() - t0;
            if (!dec || *dec != raw.size()) return 1;
            g_sink ^= raw.size() > 0 ? out_dec[raw.size() >> 1] : 0;
            if (i >= 0) t_dec[i] = dt;
        }

        uint32_t c = crc32(raw);
        std::printf("{\"raw_bytes\":%zu,\"raw_crc32\":%u,\"fast_compressed_bytes\":%zu,\"default_compressed_bytes\":%zu,",
                    raw.size(), c, fn, dn);
        auto print_arr = [](const char *key, const std::vector<double> &v, bool comma) {
            std::printf("\"%s\":[", key);
            for (size_t i = 0; i < v.size(); i++) std::printf("%s%.6f", i ? "," : "", v[i]);
            std::printf("]%s", comma ? "," : "");
        };
        print_arr("compress_fast_ms", t_fast, true);
        print_arr("compress_default_ms", t_def, true);
        print_arr("decompress_ms", t_dec, false);
        std::printf("}\n");
        return 0;
    }
    return 2;
}
