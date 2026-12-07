// PR15 の計測（docs/benchmarks.md「可変ステップのループの余裕の窓（PR15）」）: Main.tz の `decode` を 4 MiB の乱数の
// バイト列へ `passes` 回かけた時間（7 回の最小）と、C で独立に書いた参照とのチェックサムの照合。`regular` を付けると、
// レコードの種類を 0・1・2・3 の順に並べ（種類 3 の長さは 16）、分岐の予測が当たる列にする。
// 使い方: tsuzuri build benchmarks/stream_window --emit object -O3 -o m.o
//         clang -O2 benchmarks/stream_window/bench.c m.o -o bench && ./bench [passes] [regular]
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

int64_t tz_run(const uint8_t *arg0_ptr, int64_t arg0_len, int64_t arg1);

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1e3 + t.tv_nsec / 1e6;
}

// `decode` of Main.tz, written again in C.
static uint64_t reference(const uint8_t *d, int64_t n) {
    uint64_t total = 0;
    int64_t pos = 0;
    while (pos >= 0 && pos <= n - 18) {
        int kind = d[pos] & 3;
        if (kind == 0) {
            total += (uint64_t)d[pos + 1] | (uint64_t)d[pos + 2] << 8;
            pos += 3;
        } else if (kind == 1) {
            total += (uint64_t)d[pos + 1] << 24 | (uint64_t)d[pos + 2] << 16 | (uint64_t)d[pos + 3] << 8 | d[pos + 4];
            pos += 5;
        } else if (kind == 2) {
            uint64_t word = 0;
            for (int k = 0; k < 8; ++k) word |= (uint64_t)d[pos + 1 + k] << (8 * k);
            total += word;
            pos += 9;
        } else {
            int64_t length = (d[pos + 1] & 15) + 1;
            int64_t zeros = 0;
            for (int k = 0; k < 16; ++k) zeros += d[pos + 2 + k] == 0;
            total += (uint64_t)(zeros * length);
            pos += 2 + length;
        }
    }
    while (pos >= 0 && pos < n) total += d[pos++];
    return total;
}

int main(int argc, char **argv) {
    int64_t passes = argc > 1 ? atoll(argv[1]) : 4;
    int regular = argc > 2;
    int64_t count = 1 << 22;
    uint8_t *data = malloc((size_t)count);
    uint64_t state = 88172645463325252ull;
    for (int64_t i = 0; i < count; ++i) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        // One byte in eight is zero, so the runs have some zeros to count.
        data[i] = (state >> 61) == 0 ? 0 : (uint8_t)(state >> 24);
    }
    // Records of the kinds 0, 1, 2, 3 in turn, of 3, 5, 9 and 18 bytes; the other bits stay random.
    for (int64_t at = 0, record = 0; regular && at < count; ++record) {
        int kind = (int)(record & 3);
        data[at] = (uint8_t)((data[at] & ~3) | kind);
        if (kind == 3 && at + 1 < count) data[at + 1] |= 15;
        at += kind == 0 ? 3 : kind == 1 ? 5 : kind == 2 ? 9 : 18;
    }
    uint64_t expected = reference(data, count) * (uint64_t)passes;
    for (int pass = 0; pass < 2; ++pass) {
        double best = 1e30;
        for (int round = 0; round < 7; ++round) {
            double start = now();
            int64_t result = tz_run(data, count, passes);
            double elapsed = now() - start;
            if ((uint64_t)result != expected) {
                printf("wrong checksum %lld, expected %lld\n", (long long)result, (long long)expected);
                return 1;
            }
            if (elapsed < best) best = elapsed;
        }
        printf("run %8.3f ms per pass (checksum %lld)\n", best / passes, (long long)expected);
    }
    free(data);
    return 0;
}
