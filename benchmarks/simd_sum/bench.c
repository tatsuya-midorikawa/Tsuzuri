// PR22 (docs/benchmarks.md, "整数ベクトルの水平和（PR22）"): the time of one pass of each kernel of Main.tz over a buffer
// of random bytes (256 KiB by default), checked against a reference in C.
// Usage: tsuzuri build benchmarks/simd_sum --emit object -O3 -o m.o
//        clang -O2 benchmarks/simd_sum/bench.c m.o -o bench && ./bench [bytes] [passes] [samples]
// Each line is a shape and microseconds per pass: the fastest call with `passes` passes minus the fastest call with
// none (which converts the bytes to wider lanes), divided by `passes`. `--backend fast` cannot translate the barrier
// of `Bench.consume`; without optimization the line that calls it can be left out.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

int64_t tz_run(const uint8_t *arg0_ptr, int64_t arg0_len, int64_t arg1, int64_t arg2);

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec * 1e6 + (double)t.tv_nsec / 1e3;
}

static const char *names[] = {"i8ux16", "i8ux32", "i16x8", "i16x16", "i32x4", "i32x8", "i64x2", "i64x4"};
static const int widths[] = {1, 1, 2, 2, 4, 4, 8, 8};
static const int lanes[] = {16, 32, 8, 16, 4, 8, 2, 4};

// Kernel `kernel` over `data` in C: the lanes of each chunk added modulo 2^bits (a signed result for the
// signed shapes), and those sums added into an i64.
static int64_t reference(const uint8_t *data, int64_t count, int kernel) {
    int width = widths[kernel];
    int64_t words = count / width;
    uint64_t total = 0;
    uint64_t mask = width == 8 ? ~0ull : (1ull << (8 * width)) - 1;
    for (int64_t at = 0; at + lanes[kernel] <= words; at += lanes[kernel]) {
        uint64_t sum = 0;
        for (int lane = 0; lane < lanes[kernel]; ++lane) {
            uint64_t value = 0;
            for (int byte = 0; byte < width; ++byte) value |= (uint64_t)data[(at + lane) * width + byte] << (8 * byte);
            sum += value;
        }
        sum &= mask;
        if (width > 1 && width < 8 && (sum >> (8 * width - 1)) & 1) sum |= ~mask;
        total += sum;
    }
    return (int64_t)total;
}

int main(int argc, char **argv) {
    int64_t count = argc > 1 ? atoll(argv[1]) : 256 * 1024;
    int64_t passes = argc > 2 ? atoll(argv[2]) : 300;
    int samples = argc > 3 ? atoi(argv[3]) : 5;
    uint8_t *data = malloc((size_t)count);
    uint64_t state = 88172645463325252ull;
    for (int64_t i = 0; i < count; ++i) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        data[i] = (uint8_t)(state >> 24);
    }
    for (int kernel = 0; kernel < 8; ++kernel) {
        int64_t expected = reference(data, count, kernel);
        if (tz_run(data, count, kernel, 1) != expected || (uint64_t)tz_run(data, count, kernel, 3) != 3 * (uint64_t)expected) {
            fprintf(stderr, "%s: wrong result\n", names[kernel]);
            return 1;
        }
        double setup = 1e30, whole = 1e30;
        for (int sample = 0; sample < samples; ++sample) {
            double start = now();
            int64_t none = tz_run(data, count, kernel, 0);
            double middle = now();
            int64_t result = tz_run(data, count, kernel, passes);
            double end = now();
            if (none != 0 || (uint64_t)result != (uint64_t)passes * (uint64_t)expected) return 1;
            if (middle - start < setup) setup = middle - start;
            if (end - middle < whole) whole = end - middle;
        }
        printf("%s %.3f\n", names[kernel], (whole - setup) / (double)passes);
    }
    free(data);
    return 0;
}
