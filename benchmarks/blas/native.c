/* NC12: the work of `Blas.matmul` and `Lapack.solve` in benchmarks/blas/Main.tz, written in C against the same
   library: a zeroed result and one cblas_dgemm, and the column-major copies and one dgesv_. A size runs `rounds`
   times; the first round is not printed. `node benchmarks/run-blas.mjs` builds and runs it. */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

void cblas_dgemm(int order, int trans_a, int trans_b, int m, int n, int k, double alpha, const double *a, int lda,
                 const double *b, int ldb, double beta, double *c, int ldc);
void dgesv_(int *n, int *nrhs, double *a, int *lda, int *ipiv, double *b, int *ldb, int *info);

static int64_t now(void) {
    struct timespec stamp;
    clock_gettime(CLOCK_MONOTONIC, &stamp);
    return (int64_t)stamp.tv_sec * 1000000000 + stamp.tv_nsec;
}

static double *wave(int64_t count) {
    double *values = malloc(sizeof(double) * (size_t)count);
    for (int64_t i = 0; i < count; i++) values[i] = sin((double)(i * i + 1));
    return values;
}

int main(void) {
    static const int sizes[] = {64, 256, 512, 1024};
    double checksum = 0;
    for (int s = 0; s < 4; s++) {
        int n = sizes[s];
        double *a = wave((int64_t)n * n), *b = wave((int64_t)n * n);
        for (int64_t i = 0; i < (int64_t)n * n; i++) b[i] = b[i] * 0.5 + 0.25;
        int rounds = n <= 256 ? 10 : n <= 512 ? 6 : 4;
        for (int round = 0; round < rounds; round++) {
            int64_t start = now();
            double *c = calloc((size_t)n * (size_t)n, sizeof(double));
            cblas_dgemm(101, 111, 111, n, n, n, 1.0, a, n, b, n, 0.0, c, n);
            int64_t stop = now();
            checksum += c[(size_t)n * (size_t)n - 1];
            free(c);
            if (round > 0) printf("matmul n=%d: c %lld ns\n", n, (long long)(stop - start));
        }
        free(a);
        free(b);
    }
    static const int orders[] = {128, 512};
    for (int s = 0; s < 2; s++) {
        int n = orders[s];
        double *a = wave((int64_t)n * n), *b = wave(n);
        for (int i = 0; i < n; i++) a[(size_t)i * n + i] += n;
        for (int round = 0; round < 6; round++) {
            int64_t start = now();
            /* The transpose of the row-major matrix is its column-major form; the right-hand side is copied. */
            double *turned = malloc(sizeof(double) * (size_t)n * (size_t)n), *x = malloc(sizeof(double) * (size_t)n);
            int *pivots = malloc(sizeof(int) * (size_t)n);
            for (int i = 0; i < n; i++) {
                for (int j = 0; j < n; j++) turned[(size_t)j * n + i] = a[(size_t)i * n + j];
                x[i] = b[i];
            }
            int order = n, columns = 1, info = 0;
            dgesv_(&order, &columns, turned, &order, pivots, x, &order, &info);
            int64_t stop = now();
            checksum += x[n - 1] + info;
            free(turned);
            free(x);
            free(pivots);
            if (round > 0) printf("solve n=%d: c %lld ns\n", n, (long long)(stop - start));
        }
        free(a);
        free(b);
    }
    printf("checksum %g\n", checksum);
    return 0;
}
