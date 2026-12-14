#include "regex_engine.hpp"
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string_view>
#include <vector>

using tzbench::regex_engine::Regex;
using tzbench::regex_engine::Scratch;
using tzbench::regex_engine::kMaxGroups;

namespace {

constexpr std::string_view kPatPrefilter = R"(\b(?:ERROR|WARN|FATAL|CRITICAL|TIMEOUT|REFUSED)\b)";
constexpr std::string_view kPatDfa       = R"([a-z]{3,12}_[a-z]{3,12}(?:_[0-9]{1,4})?)";
constexpr std::string_view kPatCaptures  = R"(\[(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})Z\]\s+(INFO|WARN|ERROR)\s+svc=([a-z0-9-]+)\s+lat=(\d+)us)";

volatile uint64_t g_sink = 0;

std::vector<uint8_t> read_file(const char *path) {
    FILE *f = std::fopen(path, "rb");
    if (!f) std::exit(1);
    std::fseek(f, 0, SEEK_END);
    long sz = std::ftell(f);
    std::fseek(f, 0, SEEK_SET);
    std::vector<uint8_t> buf(size_t(sz > 0 ? sz : 0));
    if (sz > 0 && std::fread(buf.data(), 1, size_t(sz), f) != size_t(sz)) std::exit(1);
    std::fclose(f);
    return buf;
}

std::span<const uint8_t> as_bytes(std::string_view sv) {
    return {reinterpret_cast<const uint8_t *>(sv.data()), sv.size()};
}

int run_check(const char *bundle_path, const char *out_path) {
    auto buf = read_file(bundle_path);
    FILE *out = std::fopen(out_path, "wb");
    if (!out) return 1;

    size_t p = 0, blen = buf.size();
    int num_cases = 0;
    while (p < blen && buf[p] != '\n') num_cases = num_cases * 10 + (buf[p++] - '0');
    if (p < blen) p++;

    for (int c = 0; c < num_cases; c++) {
        bool is_find = buf[p] == 'f';
        while (p < blen && buf[p] != ' ') p++;
        p++;
        size_t plen = 0, tlen = 0;
        while (p < blen && buf[p] != ' ') plen = plen * 10 + size_t(buf[p++] - '0');
        p++;
        while (p < blen && buf[p] != '\n') tlen = tlen * 10 + size_t(buf[p++] - '0');
        p++;
        std::span<const uint8_t> pat(buf.data() + p, plen);
        p += plen + 1;
        std::span<const uint8_t> text(buf.data() + p, tlen);
        p += tlen + 1;

        Regex re = Regex::compile(pat);
        Scratch sc(re);
        if (is_find) {
            std::vector<std::pair<size_t, size_t>> spans;
            size_t pos = 0, s = 0, e = 0;
            while (pos <= tlen && re.find_at(text, pos, sc, s, e)) {
                spans.emplace_back(s, e);
                pos = (e > s) ? e : s + 1;
            }
            std::fprintf(out, "%zu", spans.size());
            for (auto [ms, me] : spans) std::fprintf(out, " %zu:%zu", ms, me);
            std::fprintf(out, "\n");
        } else {
            int ng = re.num_groups();
            std::vector<std::vector<ptrdiff_t>> matches;
            std::vector<ptrdiff_t> slots(size_t(ng * 2));
            size_t pos = 0;
            while (pos <= tlen && re.captures_at(text, pos, sc, slots)) {
                matches.push_back(slots);
                size_t s = size_t(slots[0]), e = size_t(slots[1]);
                pos = (e > s) ? e : s + 1;
            }
            std::fprintf(out, "%zu", matches.size());
            for (const auto &m : matches) {
                std::fprintf(out, " ");
                for (int g = 0; g < ng; g++) {
                    if (g > 0) std::fprintf(out, ",");
                    std::fprintf(out, "%td:%td", m[2 * g], m[2 * g + 1]);
                }
            }
            std::fprintf(out, "\n");
        }
    }
    std::fclose(out);
    return 0;
}

void print_ms(const std::vector<double> &v) {
    std::printf("[");
    for (size_t i = 0; i < v.size(); i++) {
        if (i > 0) std::printf(",");
        std::printf("%.6f", v[i]);
    }
    std::printf("]");
}

} // namespace

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    std::string_view cmd = argv[1];
    if (cmd == "check") {
        if (argc != 4) return 2;
        return run_check(argv[2], argv[3]);
    }
    if (cmd == "rss") {
        if (argc != 5) return 2;
        bool is_caps = std::string_view(argv[2]) == "captures";
        auto text = read_file(argv[3]);
        size_t expected = std::strtoull(argv[4], nullptr, 10);
        Regex re = Regex::compile(as_bytes(is_caps ? kPatCaptures : kPatDfa));
        Scratch sc(re);
        uint32_t csum = 0;
        size_t cnt = re.scan_stats(text, sc, is_caps, csum);
        if (cnt != expected) return 1;
        g_sink ^= csum ^ cnt;
        return 0;
    }
    if (cmd == "bench") {
        if (argc != 5) return 2;
        auto text = read_file(argv[2]);
        int warmups = std::atoi(argv[3]);
        int samples = std::atoi(argv[4]);

        Regex re_pre = Regex::compile(as_bytes(kPatPrefilter));
        Regex re_dfa = Regex::compile(as_bytes(kPatDfa));
        Regex re_cap = Regex::compile(as_bytes(kPatCaptures));
        Scratch sc_pre(re_pre), sc_dfa(re_dfa), sc_cap(re_cap);

        std::vector<double> t_pre(samples), t_dfa(samples), t_cap(samples);
        size_t pre_cnt = 0, dfa_cnt = 0, cap_cnt = 0;
        uint32_t pre_sum = 0, dfa_sum = 0, cap_sum = 0;
        using Clock = std::chrono::steady_clock;

        for (int i = -warmups; i < samples; i++) {
            auto t0 = Clock::now();
            pre_cnt = re_pre.scan_stats(text, sc_pre, false, pre_sum);
            auto t1 = Clock::now();
            g_sink ^= pre_sum;
            if (i >= 0) t_pre[i] = std::chrono::duration<double, std::milli>(t1 - t0).count();
        }
        for (int i = -warmups; i < samples; i++) {
            auto t0 = Clock::now();
            dfa_cnt = re_dfa.scan_stats(text, sc_dfa, false, dfa_sum);
            auto t1 = Clock::now();
            g_sink ^= dfa_sum;
            if (i >= 0) t_dfa[i] = std::chrono::duration<double, std::milli>(t1 - t0).count();
        }
        for (int i = -warmups; i < samples; i++) {
            auto t0 = Clock::now();
            cap_cnt = re_cap.scan_stats(text, sc_cap, true, cap_sum);
            auto t1 = Clock::now();
            g_sink ^= cap_sum;
            if (i >= 0) t_cap[i] = std::chrono::duration<double, std::milli>(t1 - t0).count();
        }

        std::printf("{\"raw_bytes\":%zu,\"prefilter_matches\":%zu,\"prefilter_checksum\":%u,"
                    "\"dfa_matches\":%zu,\"dfa_checksum\":%u,\"captures_matches\":%zu,\"captures_checksum\":%u,"
                    "\"prefilter_ms\":",
                    text.size(), pre_cnt, pre_sum, dfa_cnt, dfa_sum, cap_cnt, cap_sum);
        print_ms(t_pre);
        std::printf(",\"dfa_ms\":");
        print_ms(t_dfa);
        std::printf(",\"captures_ms\":");
        print_ms(t_cap);
        std::printf("}\n");
        return 0;
    }
    return 2;
}
