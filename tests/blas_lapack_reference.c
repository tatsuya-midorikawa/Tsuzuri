/* NC12: a reference BLAS and LAPACK for tests/blas_lapack.mjs.
 *
 * It defines the symbols that std/Blas.tz and std/Lapack.tz call, with the prototypes of cblas.h
 * and of the Fortran interface of LAPACK (LP64: 32-bit integers, every LAPACK argument by address,
 * column-major matrices, the hidden length of a character argument after the last argument). The
 * algorithms are the textbook ones, written for clarity: triple loops, Gaussian elimination with
 * partial pivoting, the Cholesky recurrence and the cyclic Jacobi method. Each routine asserts the
 * documented preconditions of its arguments, so a wrong leading dimension or a missing hidden
 * length fails here instead of reading the wrong memory.
 *
 * The probes at the end tell the test which storage the last gemm read, which is how the test
 * shows that a window is read in place. */
#undef NDEBUG
#include <assert.h>
#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

enum { ROW_MAJOR = 101, NO_TRANS = 111, TRANS = 112 };

static int64_t gemm_calls;
/* The computations (not the workspace queries) of the LAPACK routines so far. */
static int64_t lapack_calls;
/* What the next workspace queries answer instead of the documented minimum; 0 keeps the minimum. */
static double forced_workspace;
static const void *last_left, *last_right;
static int last_values[4];

static int at_least_one(int value) { return value > 1 ? value : 1; }

static void record(int order, int trans_a, int trans_b, int m, int n, int k, const void *a, int lda, const void *b,
                   int ldb, const void *c, int ldc) {
    assert(order == ROW_MAJOR);
    assert(trans_a == NO_TRANS || trans_a == TRANS);
    assert(trans_b == NO_TRANS || trans_b == TRANS);
    assert(m >= 0 && n >= 0 && k >= 0);
    /* cblas.h: for a row-major matrix the leading dimension is at least its number of columns. */
    assert(lda >= at_least_one(trans_a == NO_TRANS ? k : m));
    assert(ldb >= at_least_one(trans_b == NO_TRANS ? n : k));
    assert(ldc >= at_least_one(n));
    assert(a && b && c);
    gemm_calls++;
    last_left = a;
    last_right = b;
    last_values[0] = trans_a;
    last_values[1] = trans_b;
    last_values[2] = lda;
    last_values[3] = ldb;
}

#define REAL_GEMM(name, real)                                                                              \
    void name(int order, int trans_a, int trans_b, int m, int n, int k, real alpha, const real *a, int lda, \
              const real *b, int ldb, real beta, real *c, int ldc) {                                       \
        record(order, trans_a, trans_b, m, n, k, a, lda, b, ldb, c, ldc);                                  \
        for (int i = 0; i < m; i++) {                                                                      \
            for (int j = 0; j < n; j++) {                                                                  \
                real sum = 0;                                                                              \
                for (int p = 0; p < k; p++) {                                                              \
                    real left = trans_a == NO_TRANS ? a[(size_t)i * lda + p] : a[(size_t)p * lda + i];     \
                    real right = trans_b == NO_TRANS ? b[(size_t)p * ldb + j] : b[(size_t)j * ldb + p];    \
                    sum += left * right;                                                                   \
                }                                                                                          \
                c[(size_t)i * ldc + j] = alpha * sum + beta * c[(size_t)i * ldc + j];                      \
            }                                                                                              \
        }                                                                                                  \
    }

REAL_GEMM(cblas_sgemm, float)
REAL_GEMM(cblas_dgemm, double)

/* A complex number is two adjacent reals: the real part, then the imaginary part. */
#define COMPLEX_GEMM(name, real)                                                                            \
    void name(int order, int trans_a, int trans_b, int m, int n, int k, const void *alpha, const void *a,   \
              int lda, const void *b, int ldb, const void *beta, void *c, int ldc) {                        \
        const real *scale = alpha, *keep = beta, *left = a, *right = b;                                     \
        real *out = c;                                                                                      \
        record(order, trans_a, trans_b, m, n, k, a, lda, b, ldb, c, ldc);                                   \
        for (int i = 0; i < m; i++) {                                                                       \
            for (int j = 0; j < n; j++) {                                                                   \
                real re = 0, im = 0;                                                                        \
                for (int p = 0; p < k; p++) {                                                               \
                    const real *x = left + 2 * (trans_a == NO_TRANS ? (size_t)i * lda + p : (size_t)p * lda + i);  \
                    const real *y = right + 2 * (trans_b == NO_TRANS ? (size_t)p * ldb + j : (size_t)j * ldb + p); \
                    re += x[0] * y[0] - x[1] * y[1];                                                        \
                    im += x[0] * y[1] + x[1] * y[0];                                                        \
                }                                                                                           \
                real *slot = out + 2 * ((size_t)i * ldc + j);                                               \
                real old_re = slot[0], old_im = slot[1];                                                    \
                slot[0] = scale[0] * re - scale[1] * im + keep[0] * old_re - keep[1] * old_im;              \
                slot[1] = scale[0] * im + scale[1] * re + keep[0] * old_im + keep[1] * old_re;              \
            }                                                                                               \
        }                                                                                                   \
    }

COMPLEX_GEMM(cblas_cgemm, float)
COMPLEX_GEMM(cblas_zgemm, double)

/* Column-major element (row, col) of a matrix with the leading dimension `ld`. */
#define AT(matrix, ld, row, col) ((matrix)[(size_t)(col) * (size_t)(ld) + (size_t)(row)])

/* Solves A X = B by Gaussian elimination with partial pivoting; B becomes X. */
void dgesv_(const int *n, const int *nrhs, double *a, const int *lda, int *ipiv, double *b, const int *ldb,
            int *info) {
    int order = *n, columns = *nrhs;
    assert(order >= 0 && columns >= 0 && *lda >= at_least_one(order) && *ldb >= at_least_one(order));
    lapack_calls++;
    *info = 0;
    for (int col = 0; col < order; col++) {
        int pivot = col;
        for (int row = col + 1; row < order; row++) {
            if (fabs(AT(a, *lda, row, col)) > fabs(AT(a, *lda, pivot, col))) pivot = row;
        }
        ipiv[col] = pivot + 1;
        if (AT(a, *lda, pivot, col) == 0.0) {
            *info = col + 1;
            return;
        }
        for (int j = 0; j < order; j++) {
            double held = AT(a, *lda, col, j);
            AT(a, *lda, col, j) = AT(a, *lda, pivot, j);
            AT(a, *lda, pivot, j) = held;
        }
        for (int j = 0; j < columns; j++) {
            double held = AT(b, *ldb, col, j);
            AT(b, *ldb, col, j) = AT(b, *ldb, pivot, j);
            AT(b, *ldb, pivot, j) = held;
        }
        for (int row = col + 1; row < order; row++) {
            double factor = AT(a, *lda, row, col) / AT(a, *lda, col, col);
            AT(a, *lda, row, col) = factor;
            for (int j = col + 1; j < order; j++) AT(a, *lda, row, j) -= factor * AT(a, *lda, col, j);
            for (int j = 0; j < columns; j++) AT(b, *ldb, row, j) -= factor * AT(b, *ldb, col, j);
        }
    }
    for (int j = 0; j < columns; j++) {
        for (int row = order - 1; row >= 0; row--) {
            double sum = AT(b, *ldb, row, j);
            for (int col = row + 1; col < order; col++) sum -= AT(a, *lda, row, col) * AT(b, *ldb, col, j);
            AT(b, *ldb, row, j) = sum / AT(a, *lda, row, row);
        }
    }
}

/* A = transpose(U) U with the upper triangle U, which replaces the upper triangle of A. */
void dpotrf_(const char *uplo, const int *n, double *a, const int *lda, int *info, size_t uplo_length) {
    int order = *n;
    assert(uplo_length == 1 && *uplo == 'U');
    assert(order >= 0 && *lda >= at_least_one(order));
    lapack_calls++;
    *info = 0;
    for (int col = 0; col < order; col++) {
        for (int row = 0; row < col; row++) {
            double sum = AT(a, *lda, row, col);
            for (int p = 0; p < row; p++) sum -= AT(a, *lda, p, row) * AT(a, *lda, p, col);
            AT(a, *lda, row, col) = sum / AT(a, *lda, row, row);
        }
        double pivot = AT(a, *lda, col, col);
        for (int p = 0; p < col; p++) pivot -= AT(a, *lda, p, col) * AT(a, *lda, p, col);
        if (!(pivot > 0.0)) {
            *info = col + 1;
            return;
        }
        AT(a, *lda, col, col) = sqrt(pivot);
    }
}

/* The cyclic Jacobi method on the symmetric `order` x `order` matrix `s` (column-major, packed).
   On return the diagonal of `s` holds the eigenvalues and the columns of `v` the eigenvectors. */
static int jacobi(int order, double *s, double *v) {
    for (int i = 0; i < order; i++) {
        for (int j = 0; j < order; j++) AT(v, order, i, j) = i == j ? 1.0 : 0.0;
    }
    for (int sweep = 0; sweep < 100; sweep++) {
        double off = 0.0, diagonal = 0.0;
        for (int p = 0; p < order; p++) {
            diagonal += AT(s, order, p, p) * AT(s, order, p, p);
            for (int q = p + 1; q < order; q++) off += AT(s, order, p, q) * AT(s, order, p, q);
        }
        if (off <= 1e-32 * diagonal || off == 0.0) return 0;
        for (int p = 0; p < order; p++) {
            for (int q = p + 1; q < order; q++) {
                double pq = AT(s, order, p, q);
                if (pq == 0.0) continue;
                double theta = (AT(s, order, q, q) - AT(s, order, p, p)) / (2.0 * pq);
                double t = (theta >= 0.0 ? 1.0 : -1.0) / (fabs(theta) + sqrt(theta * theta + 1.0));
                double c = 1.0 / sqrt(t * t + 1.0), sn = t * c;
                for (int k = 0; k < order; k++) {
                    double kp = AT(s, order, k, p), kq = AT(s, order, k, q);
                    AT(s, order, k, p) = c * kp - sn * kq;
                    AT(s, order, k, q) = sn * kp + c * kq;
                }
                for (int k = 0; k < order; k++) {
                    double pk = AT(s, order, p, k), qk = AT(s, order, q, k);
                    AT(s, order, p, k) = c * pk - sn * qk;
                    AT(s, order, q, k) = sn * pk + c * qk;
                }
                for (int k = 0; k < order; k++) {
                    double kp = AT(v, order, k, p), kq = AT(v, order, k, q);
                    AT(v, order, k, p) = c * kp - sn * kq;
                    AT(v, order, k, q) = sn * kp + c * kq;
                }
            }
        }
    }
    return 1;
}

/* The positions of the eigenvalues on the diagonal of `s`, ascending or descending. */
static void eigen_order(int order, const double *s, int descending, int *positions) {
    for (int i = 0; i < order; i++) positions[i] = i;
    for (int i = 1; i < order; i++) {
        int held = positions[i], j = i;
        while (j > 0) {
            double before = AT(s, order, positions[j - 1], positions[j - 1]), now = AT(s, order, held, held);
            if (descending ? before >= now : before <= now) break;
            positions[j] = positions[j - 1];
            j--;
        }
        positions[j] = held;
    }
}

/* Eigenvalues (ascending) and eigenvectors (the columns of A) of the symmetric matrix whose upper
   triangle is in A. */
void dsyevd_(const char *jobz, const char *uplo, const int *n, double *a, const int *lda, double *w, double *work,
             const int *lwork, int *iwork, const int *liwork, int *info, size_t jobz_length, size_t uplo_length) {
    int order = *n;
    assert(jobz_length == 1 && uplo_length == 1 && *jobz == 'V' && *uplo == 'U');
    assert(order >= 0 && *lda >= at_least_one(order));
    *info = 0;
    if (*lwork == -1 || *liwork == -1) {
        work[0] = forced_workspace > 0.0 ? forced_workspace : 1.0 + 6.0 * order + 2.0 * order * order;
        iwork[0] = 3 + 5 * order;
        return;
    }
    assert(*lwork >= 1 + 6 * order + 2 * order * order && *liwork >= 3 + 5 * order);
    lapack_calls++;
    double *s = malloc(sizeof(double) * (size_t)order * (size_t)order + 1);
    double *v = malloc(sizeof(double) * (size_t)order * (size_t)order + 1);
    int *positions = malloc(sizeof(int) * (size_t)order + 1);
    assert(s && v && positions);
    for (int i = 0; i < order; i++) {
        for (int j = 0; j < order; j++) AT(s, order, i, j) = i <= j ? AT(a, *lda, i, j) : AT(a, *lda, j, i);
    }
    if (jacobi(order, s, v)) *info = 1;
    eigen_order(order, s, 0, positions);
    for (int j = 0; j < order; j++) {
        w[j] = AT(s, order, positions[j], positions[j]);
        for (int i = 0; i < order; i++) AT(a, *lda, i, j) = AT(v, order, i, positions[j]);
    }
    free(s);
    free(v);
    free(positions);
}

/* A = U diag(S) VT of an m x n matrix, through the eigenvectors of transpose(A) A. The columns of U
   that no singular value gives are completed to an orthonormal basis. */
void dgesdd_(const char *jobz, const int *m, const int *n, double *a, const int *lda, double *s, double *u,
             const int *ldu, double *vt, const int *ldvt, double *work, const int *lwork, int *iwork, int *info,
             size_t jobz_length) {
    int rows = *m, cols = *n;
    int least = rows < cols ? rows : cols, most = rows < cols ? cols : rows;
    assert(jobz_length == 1 && (*jobz == 'A' || *jobz == 'S'));
    int u_cols = *jobz == 'A' ? rows : least, vt_rows = *jobz == 'A' ? cols : least;
    assert(rows >= 0 && cols >= 0 && *lda >= at_least_one(rows));
    assert(*ldu >= at_least_one(rows) && *ldvt >= at_least_one(vt_rows));
    *info = 0;
    if (*lwork == -1) {
        work[0] = forced_workspace > 0.0 ? forced_workspace : 4.0 * least * least + 7.0 * least + most;
        return;
    }
    assert(*lwork >= 4 * least * least + 7 * least + most);
    lapack_calls++;
    assert(iwork);
    double *gram = malloc(sizeof(double) * (size_t)cols * (size_t)cols + 1);
    double *v = malloc(sizeof(double) * (size_t)cols * (size_t)cols + 1);
    int *positions = malloc(sizeof(int) * (size_t)cols + 1);
    assert(gram && v && positions);
    for (int i = 0; i < cols; i++) {
        for (int j = 0; j < cols; j++) {
            double sum = 0.0;
            for (int p = 0; p < rows; p++) sum += AT(a, *lda, p, i) * AT(a, *lda, p, j);
            AT(gram, cols, i, j) = sum;
        }
    }
    if (jacobi(cols, gram, v)) *info = 1;
    eigen_order(cols, gram, 1, positions);
    for (int i = 0; i < vt_rows; i++) {
        for (int j = 0; j < cols; j++) AT(vt, *ldvt, i, j) = AT(v, cols, j, positions[i]);
    }
    double largest = 0.0;
    for (int i = 0; i < least; i++) {
        double value = AT(gram, cols, positions[i], positions[i]);
        s[i] = value > 0.0 ? sqrt(value) : 0.0;
        if (s[i] > largest) largest = s[i];
    }
    int filled = 0;
    for (int i = 0; i < least && i < u_cols; i++, filled++) {
        if (!(s[i] > 1e-12 * largest)) break;
        for (int p = 0; p < rows; p++) {
            double sum = 0.0;
            for (int j = 0; j < cols; j++) sum += AT(a, *lda, p, j) * AT(v, cols, j, positions[i]);
            AT(u, *ldu, p, filled) = sum / s[i];
        }
    }
    /* Gram-Schmidt over the unit vectors, twice for each, gives the remaining columns. */
    for (int unit = 0; unit < rows && filled < u_cols; unit++) {
        for (int p = 0; p < rows; p++) AT(u, *ldu, p, filled) = p == unit ? 1.0 : 0.0;
        for (int pass = 0; pass < 2; pass++) {
            for (int before = 0; before < filled; before++) {
                double dot = 0.0;
                for (int p = 0; p < rows; p++) dot += AT(u, *ldu, p, before) * AT(u, *ldu, p, filled);
                for (int p = 0; p < rows; p++) AT(u, *ldu, p, filled) -= dot * AT(u, *ldu, p, before);
            }
        }
        double norm = 0.0;
        for (int p = 0; p < rows; p++) norm += AT(u, *ldu, p, filled) * AT(u, *ldu, p, filled);
        if (norm > 1e-8) {
            norm = sqrt(norm);
            for (int p = 0; p < rows; p++) AT(u, *ldu, p, filled) /= norm;
            filled++;
        }
    }
    assert(filled == u_cols);
    free(gram);
    free(v);
    free(positions);
}

/* The probes of the test. */
int64_t reference_gemm_calls(void) { return gemm_calls; }
int32_t reference_left_is(const void *storage) { return storage == last_left; }
int32_t reference_right_is(const void *storage) { return storage == last_right; }
/* 0: the transposition of the left operand, 1: of the right operand, 2 and 3: their leading dimensions. */
int32_t reference_last(int32_t which) { return last_values[which]; }
int64_t reference_lapack_calls(void) { return lapack_calls; }
/* Makes the workspace queries of dgesdd_ and dsyevd_ answer `size`; 0 restores the documented minimum. */
void reference_set_workspace(double size) { forced_workspace = size; }
