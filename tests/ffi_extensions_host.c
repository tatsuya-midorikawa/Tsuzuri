// Host for the E12 end-to-end test (tests/ffi_extensions.mjs).
// Without E12_HOST_MAIN it only implements the fixture's externs, so it can be
// linked into an executable with --link, -l or the manifest's [native] section.
// With E12_HOST_MAIN it also checks every export against hand-computed values.
#undef NDEBUG
#include <assert.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    int64_t value;
} counter;

static _Atomic int64_t live_counters;

void *e12_counter_new(int64_t start) {
    counter *handle = malloc(sizeof *handle);
    assert(handle);
    handle->value = start;
    atomic_fetch_add(&live_counters, 1);
    return handle;
}

int64_t e12_counter_add(void *handle, int64_t amount) {
    return ((counter *)handle)->value += amount;
}

int64_t e12_counter_free(void *handle) {
    int64_t last = ((counter *)handle)->value;
    free(handle);
    atomic_fetch_sub(&live_counters, 1);
    return last;
}

int64_t e12_add_one(int64_t value) { return value + 1; }

// Declared as extern "env" "e12_host_now": native ignores the module.
int64_t e12_host_now(void) { return 40; }

int64_t e12_apply_twice(int64_t (*callback)(int64_t), int64_t value) {
    return callback(callback(value));
}

// total = callback(total, i) for i = 1..count, starting from 0.
int64_t e12_fold(int64_t (*callback)(int64_t, int64_t), int64_t count) {
    int64_t total = 0;
    for (int64_t item = 1; item <= count; item++) total = callback(total, item);
    return total;
}

int64_t e12_run(int64_t (*callback)(void)) { return callback(); }

int64_t e12_visit(int64_t (*callback)(void *), void *handle) { return callback(handle); }

typedef struct {
    int64_t x;
    int64_t y;
} e12_pair;

int64_t e12_text_units(int64_t (*callback)(int64_t), const uint16_t *units, int64_t length, int64_t extra) {
    (void)units;
    return callback(length) + extra;
}

int64_t e12_pair_mix(int64_t (*callback)(int64_t), const e12_pair *pair) {
    return callback(pair->x * 10 + pair->y);
}

int64_t e12_sum_with(int64_t (*callback)(int64_t), const int64_t *items, int64_t length) {
    int64_t sum = 0;
    for (int64_t index = 0; index < length; index++) sum += items[index];
    return callback(sum);
}

void *w18_id_new(int64_t seed) {
    return (void *)(intptr_t)(seed * 2 + 1);
}

int64_t w18_id_value(void *handle) {
    return ((int64_t)(intptr_t)handle - 1) / 2;
}

int64_t w18_id_borrow(void *handle) {
    return ((int64_t)(intptr_t)handle - 1) / 2 + 1;
}

int64_t w14_ffi_word(int64_t kind, int64_t value) {
    if (kind == 0) return value + 1;
    const int32_t *rect = (const int32_t *)(intptr_t)value;
    return rect[0];
}

typedef struct {
    int32_t left;
    int32_t right;
} w15_span;

static int64_t w15_sentinel = 77;

int32_t w15_is_null(void *pointer) {
    return pointer == NULL ? 1 : 0;
}

void *w15_maybe(int32_t kind) {
    return kind == 0 ? NULL : &w15_sentinel;
}

int32_t w15_width(const w15_span *span) {
    return span == NULL ? -1 : span->right - span->left;
}

int32_t w15_visit(int32_t (*callback)(void *), void *handle) {
    return callback(NULL) * 10 + callback(handle);
}

void *ns01_null_handle(void) {
    return NULL;
}

int32_t ns01_call_null(int32_t (*callback)(void *)) {
    return callback(NULL);
}

typedef struct {
    int32_t left;
    int32_t top;
    int32_t right;
    int32_t bottom;
} w13_rect;

typedef struct {
    int32_t a;
    uint32_t w;
    int32_t b;
} w13_narrow;

int32_t w13_inflate_rect(w13_rect *rc, int32_t dx, int32_t dy) {
    int32_t sum_in = rc->left + rc->top + rc->right + rc->bottom;
    rc->left -= dx;
    rc->top -= dy;
    rc->right += dx;
    rc->bottom += dy;
    return sum_in;
}

int32_t w13_mut_narrow(w13_narrow *rec, uint16_t *word, int32_t *flag) {
    int32_t initial = (int32_t)rec->a + (int32_t)rec->w + (rec->b ? 100 : 0) + (int32_t)(*word) + (*flag ? 1000 : 0);
    rec->a = -7;
    rec->w = 50000u;
    rec->b = 3; /* non-zero -> decoded to true */
    *word = (uint16_t)(*word + 1000u);
    *flag = 2;  /* non-zero -> decoded to true */
    return initial;
}

void w13_noop_rect(w13_rect *rc, int32_t *scalar) {
    (void)rc;
    (void)scalar;
}

int32_t w13_fill_window(uint16_t *ptr, int64_t len, uint16_t base) {
    if (len == 0) return ptr == NULL || ptr != NULL ? 0 : -1;
    for (int64_t i = 0; i < len; i++) {
        ptr[i] = (uint16_t)(base + (uint16_t)(i * 10));
    }
    return (int32_t)len;
}

int64_t w13_sum_counts(const int32_t *a, int32_t a_len, const uint32_t *b, uint32_t b_len) {
    int64_t s = 0;
    for (int32_t i = 0; i < a_len; i++) s += a[i];
    for (uint32_t j = 0; j < b_len; j++) s += (int64_t)b[j];
    return s;
}

void w13_write_counted_none(int32_t n, int32_t *buf) {
    for (int32_t i = 0; i < n; i++) {
        buf[i] = (i + 1) * 11;
    }
}

/* NC12: functions with the prototypes of cblas_sgemm, cblas_dgemm and cblas_zgemm, written as
   the naive triple loop (row-major, `NoTrans` or `Trans`). They read and write the storage of the
   Tsuzuri arrays in place. */
enum { NC12_ROW_MAJOR = 101, NC12_NO_TRANS = 111, NC12_TRANS = 112 };

#define NC12_REAL_GEMM(name, real)                                                                 \
    void name(int order, int trans_a, int trans_b, int m, int n, int k, real alpha, const real *a, \
              int lda, const real *b, int ldb, real beta, real *c, int ldc) {                      \
        assert(order == NC12_ROW_MAJOR);                                                           \
        assert(trans_a == NC12_NO_TRANS || trans_a == NC12_TRANS);                                 \
        assert(trans_b == NC12_NO_TRANS || trans_b == NC12_TRANS);                                 \
        for (int i = 0; i < m; i++) {                                                              \
            for (int j = 0; j < n; j++) {                                                          \
                real sum = 0;                                                                      \
                for (int p = 0; p < k; p++) {                                                      \
                    real left = trans_a == NC12_NO_TRANS ? a[i * lda + p] : a[p * lda + i];        \
                    real right = trans_b == NC12_NO_TRANS ? b[p * ldb + j] : b[j * ldb + p];       \
                    sum += left * right;                                                           \
                }                                                                                  \
                c[i * ldc + j] = alpha * sum + beta * c[i * ldc + j];                              \
            }                                                                                      \
        }                                                                                          \
    }

NC12_REAL_GEMM(nc12_sgemm, float)
NC12_REAL_GEMM(nc12_dgemm, double)

void nc12_zgemm(int order, int trans_a, int trans_b, int m, int n, int k, const void *alpha, const void *a,
                int lda, const void *b, int ldb, const void *beta, void *c, int ldc) {
    const double *al = alpha, *be = beta, *left = a, *right = b;
    double *out = c;
    assert(order == NC12_ROW_MAJOR && trans_a == NC12_NO_TRANS && trans_b == NC12_NO_TRANS);
    for (int i = 0; i < m; i++) {
        for (int j = 0; j < n; j++) {
            double re = 0, im = 0;
            for (int p = 0; p < k; p++) {
                const double *x = left + 2 * (i * lda + p), *y = right + 2 * (p * ldb + j);
                re += x[0] * y[0] - x[1] * y[1];
                im += x[0] * y[1] + x[1] * y[0];
            }
            double *slot = out + 2 * (i * ldc + j);
            double old_re = slot[0], old_im = slot[1];
            slot[0] = al[0] * re - al[1] * im + be[0] * old_re - be[1] * old_im;
            slot[1] = al[0] * im + al[1] * re + be[0] * old_im + be[1] * old_re;
        }
    }
}

/* Writes the conjugate of each number of `in`, doubled, and returns the sum of the real parts. */
float nc12_conj_c32(const float *in, int64_t len, float *out, int64_t out_len) {
    float sum = 0;
    assert(len == out_len);
    for (int64_t i = 0; i < len; i++) {
        sum += in[2 * i];
        out[2 * i] = 2 * in[2 * i];
        out[2 * i + 1] = -2 * in[2 * i + 1];
    }
    return sum;
}

/* Negates `i8`, halves `i16` and adds one to `i64u` in place; returns what it read. */
int64_t nc12_integers(const int8_t *a, int64_t a_len, const int16_t *b, int64_t b_len, const uint64_t *c,
                      int64_t c_len, int8_t *x, int64_t x_len, int16_t *y, int64_t y_len, uint64_t *z,
                      int64_t z_len) {
    int64_t sum = 0;
    assert(a_len == x_len && b_len == y_len && c_len == z_len);
    for (int64_t i = 0; i < a_len; i++) {
        sum += a[i];
        x[i] = (int8_t)-a[i];
    }
    for (int64_t i = 0; i < b_len; i++) {
        sum += b[i];
        y[i] = (int16_t)(b[i] / 2);
    }
    for (int64_t i = 0; i < c_len; i++) {
        /* The top bit is set: an unsigned element is not sign-extended anywhere. */
        sum += (int64_t)(c[i] >> 60);
        z[i] = c[i] + 1;
    }
    return sum;
}

/* The same storage twice: the address of a shared buffer is the address of the array. */
int32_t nc12_same_storage(const float *first, int64_t first_len, const float *second, int64_t second_len) {
    return first == second && first_len == second_len && ((uintptr_t)first % _Alignof(float)) == 0;
}

int64_t w20_zlen(const uint16_t *s) {
    if (s == NULL) return -1;
    int64_t n = 0;
    while (s[n] != 0) n++;
    return n;
}

typedef struct {
    pthread_t owner;
    int64_t total;
    uint64_t magic;
} w19_thread_slot;

void *w19_open_local(void) {
    w19_thread_slot *slot = malloc(sizeof *slot);
    assert(slot != NULL);
    slot->owner = pthread_self();
    slot->total = 0;
    slot->magic = UINT64_C(0x571910ca1);
    return slot;
}

int64_t w19_use_local(w19_thread_slot *slot, int64_t delta) {
    assert(slot != NULL && slot->magic == UINT64_C(0x571910ca1));
    assert(pthread_equal(slot->owner, pthread_self()) != 0);
    slot->total += delta;
    return slot->total;
}

int64_t w19_close_local(w19_thread_slot *slot) {
    assert(slot != NULL && slot->magic == UINT64_C(0x571910ca1));
    assert(pthread_equal(slot->owner, pthread_self()) != 0);
    int64_t out = slot->total;
    slot->magic = 0;
    free(slot);
    return out;
}

// The callback runs on a thread the host started and joins before it returns.
struct threaded_call {
    int64_t (*callback)(int64_t);
    int64_t value;
    int64_t result;
};

static void *threaded_main(void *argument) {
    struct threaded_call *call = argument;
    call->result = call->callback(call->value);
    return NULL;
}

int64_t e12_apply_threaded(int64_t (*callback)(int64_t), int64_t value) {
    struct threaded_call call = { callback, value, 0 };
    pthread_t thread;
    assert(pthread_create(&thread, NULL, threaded_main, &call) == 0);
    assert(pthread_join(thread, NULL) == 0);
    return call.result;
}

#ifdef E12_HOST_MAIN
#include "tz-ffi.h"

static _Atomic uint64_t live;

void *tracked_alloc(uint64_t size) {
    uint64_t *value = malloc((size_t)size + 16);
    assert(value);
    value[0] = size;
    value[1] = UINT64_C(0x51a110ca7e);
    atomic_fetch_add(&live, size);
    return value + 2;
}

void *tracked_calloc(uint64_t count, uint64_t size) { uint64_t total = count * size; void *p = tracked_alloc(total); if (p) memset(p, 0, (size_t)total); return p; }
void tracked_free(void *pointer) {
    if (!pointer) return;
    uint64_t *value = (uint64_t *)pointer - 2;
    assert(value[1] == UINT64_C(0x51a110ca7e));
    atomic_fetch_sub(&live, value[0]);
    value[1] = 0;
    free(value);
}

void *tracked_realloc(void *pointer, uint64_t size) {
    if (!pointer) return tracked_alloc(size);
    uint64_t old = ((uint64_t *)pointer)[-2];
    void *next = tracked_alloc(size);
    memcpy(next, pointer, (size_t)(old < size ? old : size));
    tracked_free(pointer);
    return next;
}

static void clean(void) {
    assert(atomic_load(&live) == 0);
    assert(atomic_load(&live_counters) == 0);
}

// Exports and callbacks keep no state, so several host threads may call them at once, and a
// callback may run on a thread other than the one that called the extern.
static void *hammer(void *argument) {
    int64_t seed = (int64_t)(intptr_t)argument;
    for (int64_t round = 0; round < 200; round++) {
        assert(tz_counters(seed + round) == 3 * (seed + round) + 29);
        assert(tz_callbacks(round) == 9 * round + 3);
        assert(tz_threaded(seed + round) == 3 * (seed + round));
    }
    return NULL;
}

int main(int argc, char **argv) {
    // A trap inside a callback ends the process abnormally.
    if (argc > 1) {
        tz_callback_trap(1);
        return 0;
    }
    assert(tz_counters(10) == 59);
    clean();
    assert(tz_callbacks(4) == 39);
    clean();
    assert(tz_callback_shapes(10) == 82);
    clean();
    assert(tz_misc(2.25) == 40);
    assert(tz_misc(2.0) == 0);
    clean();
    assert(tz_threaded(5) == 15);
    clean();
    assert(tz_temporaries(4) == 204);
    clean();
    assert(tz_temporary_then_raise(3) == 27);
    clean();
    assert(tz_temporary_then_raise(3037000500LL) == -1);
    clean();
    assert(tz_copy_handles(10) == 66);
    clean();
    pthread_t threads[8];
    for (intptr_t index = 0; index < 8; index++) assert(pthread_create(&threads[index], NULL, hammer, (void *)(index * 1000)) == 0);
    for (int index = 0; index < 8; index++) assert(pthread_join(threads[index], NULL) == 0);
    clean();
    void *handle = e12_counter_new(7);
    assert(tz_pass_through(handle) == handle);
    assert(e12_counter_free(handle) == 7);
    clean();
    return 0;
}
#endif
