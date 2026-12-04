/* W26 E2E C host simulating OS COM calls across Phases 1, 2, and 3 on every native target.
 * Never puts tested calls inside `assert(...)` because `zig cc` defines `NDEBUG` at `-O1+`. */
#undef NDEBUG
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <process.h>
#else
#include <pthread.h>
#endif

typedef struct {
    uint32_t data1;
    uint16_t data2;
    uint16_t data3;
    uint8_t data4[8];
} TzGuid;

/* 00000000-0000-0000-c000-000000000046 */
static const TzGuid IID_IUNKNOWN = { 0x00000000u, 0x0000u, 0x0000u, { 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46 } };
/* 1c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e03 */
static const TzGuid IID_ITICKER = { 0x1c3f6a52u, 0x9b0du, 0x4e7au, { 0x8f, 0x21, 0x5d, 0x6c, 0x7b, 0x8a, 0x9e, 0x03 } };
/* 2c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e04 */
static const TzGuid IID_IEXTRA = { 0x2c3f6a52u, 0x9b0du, 0x4e7au, { 0x8f, 0x21, 0x5d, 0x6c, 0x7b, 0x8a, 0x9e, 0x04 } };
/* 3c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e05 */
static const TzGuid IID_IDROP_LIKE = { 0x3c3f6a52u, 0x9b0du, 0x4e7au, { 0x8f, 0x21, 0x5d, 0x6c, 0x7b, 0x8a, 0x9e, 0x05 } };
/* 4c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e06 */
static const TzGuid IID_ITEXT_LIKE = { 0x4c3f6a52u, 0x9b0du, 0x4e7au, { 0x8f, 0x21, 0x5d, 0x6c, 0x7b, 0x8a, 0x9e, 0x06 } };
/* 5c3f6a52-9b0d-4e7a-8f21-5d6c7b8a9e07 */
static const TzGuid IID_IEXTENDED = { 0x5c3f6a52u, 0x9b0du, 0x4e7au, { 0x8f, 0x21, 0x5d, 0x6c, 0x7b, 0x8a, 0x9e, 0x07 } };
/* 99999999-9999-4999-8999-999999999999 */
static const TzGuid IID_UNKNOWN = { 0x99999999u, 0x9999u, 0x4999u, { 0x89, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99 } };

#define E_POINTER_HR ((int32_t)0x80004003u)
#define E_NOINTERFACE_HR ((int32_t)0x80004002u)
#define RPC_E_DISCONNECTED_HR ((int32_t)0x80010108u)
#define RPC_E_WRONG_THREAD_HR ((int32_t)0x8001010Eu)
#define E_ILLEGAL_METHOD_CALL_HR ((int32_t)0x8000000Eu)

typedef struct ITicker ITicker;
typedef struct ITickerVtbl {
    int32_t (*QueryInterface)(ITicker *self, const TzGuid *riid, void **ppv);
    uint32_t (*AddRef)(ITicker *self);
    uint32_t (*Release)(ITicker *self);
    int32_t (*tick)(ITicker *self, int32_t step);
    int32_t (*last)(ITicker *self, int32_t *out);
    int32_t (*make_child)(ITicker *self, int32_t seed, ITicker **out_child);
    int32_t (*maybe_child)(ITicker *self, int32_t want, ITicker **out_child);
} ITickerVtbl;
struct ITicker { const ITickerVtbl *lpVtbl; };

typedef struct {
    uint16_t vt;
    uint16_t reserved1;
    uint16_t reserved2;
    uint16_t reserved3;
    int64_t data;
    int64_t extra;
} TzVariant;

typedef struct {
    int32_t x;
    int32_t y;
} TzPointL;

typedef struct {
    int64_t a;
    int64_t b;
} TzPair64;

typedef struct {
    uint32_t count;
    int32_t kind;
} TzRunInfo;

#ifdef TZOBJ_COUNTING
extern void tsuzuri_alloc_stats(int64_t *out);
static int g_leak_check_registered = 0;
static void tzobj_atexit_check_live(void) {
    int64_t stats[4] = { 0, 0, -1, 0 };
    tsuzuri_alloc_stats(stats);
    if (stats[0] <= 0 || stats[0] != stats[1] || stats[2] != 0) {
        fprintf(stderr, "W26 counting leak: allocs=%lld frees=%lld live=%lld peak=%lld\n",
            (long long)stats[0], (long long)stats[1], (long long)stats[2], (long long)stats[3]);
        _Exit(99);
    }
}
#endif

typedef struct IExtra IExtra;
typedef struct IExtraVtbl {
    int32_t (*QueryInterface)(IExtra *self, const TzGuid *riid, void **ppv);
    uint32_t (*AddRef)(IExtra *self);
    uint32_t (*Release)(IExtra *self);
    int32_t (*transform_variant)(IExtra *self, const TzVariant *in_v, TzVariant *out_v);
    int32_t (*tag)(IExtra *self, int32_t *out_tag);
} IExtraVtbl;
struct IExtra { const IExtraVtbl *lpVtbl; };

typedef struct IExtended IExtended;
typedef struct IExtendedVtbl {
    int32_t (*QueryInterface)(IExtended *self, const TzGuid *riid, void **ppv);
    uint32_t (*AddRef)(IExtended *self);
    uint32_t (*Release)(IExtended *self);
    int32_t (*tick)(IExtended *self, int32_t step);
    int32_t (*last)(IExtended *self, int32_t *out);
    int32_t (*make_child)(IExtended *self, int32_t seed, ITicker **out_child);
    int32_t (*maybe_child)(IExtended *self, int32_t want, ITicker **out_child);
    int32_t (*bonus)(IExtended *self, int32_t amount);
} IExtendedVtbl;
struct IExtended { const IExtendedVtbl *lpVtbl; };

typedef struct IDropLike IDropLike;
typedef struct IDropLikeVtbl {
    int32_t (*QueryInterface)(IDropLike *self, const TzGuid *riid, void **ppv);
    uint32_t (*AddRef)(IDropLike *self);
    uint32_t (*Release)(IDropLike *self);
    int32_t (*drag_enter)(IDropLike *self, ITicker *data_obj, uint32_t key_state, TzPointL pt, uint32_t *effect);
    TzPointL *(*offset_point)(IDropLike *self, TzPointL *ret, TzPointL pt, int32_t dx, int32_t dy);
    TzVariant *(*make_variant)(IDropLike *self, TzVariant *ret, uint16_t vt, int64_t data);
    int32_t (*drag_maybe)(IDropLike *self, ITicker *opt_obj);
    int64_t (*four_then_pair)(IDropLike *self, int64_t a, int64_t b, int64_t c, TzPair64 p);
    int64_t (*five_then_pair)(IDropLike *self, int64_t a, int64_t b, int64_t c, int64_t d, TzPair64 p);
} IDropLikeVtbl;
struct IDropLike { const IDropLikeVtbl *lpVtbl; };

typedef struct ITextLike ITextLike;
typedef struct ITextLikeVtbl {
    int32_t (*QueryInterface)(ITextLike *self, const TzGuid *riid, void **ppv);
    uint32_t (*AddRef)(ITextLike *self);
    uint32_t (*Release)(ITextLike *self);
    int32_t (*get_text)(
        ITextLike *self,
        int32_t start,
        int32_t end,
        uint16_t *plain,
        uint32_t plain_req,
        uint32_t *plain_ret,
        TzRunInfo *runs,
        uint32_t runs_req,
        uint32_t *runs_ret
    );
    int32_t (*sum_text)(
        ITextLike *self,
        const uint16_t *plain,
        uint32_t plain_len,
        const TzRunInfo *runs,
        uint32_t runs_len,
        int32_t *out_sum
    );
} ITextLikeVtbl;
struct ITextLike { const ITextLikeVtbl *lpVtbl; };

/* Phase 1: drive (1..5 -> 15) */
int32_t tzobj_drive(ITicker *t, int32_t n) {
#ifdef TZOBJ_COUNTING
    if (!g_leak_check_registered) {
        g_leak_check_registered = 1;
        atexit(tzobj_atexit_check_live);
    }
#endif
    for (int32_t i = 1; i <= n; i++) {
        int32_t hr = t->lpVtbl->tick(t, i);
        if (hr != 0) return -100 - hr;
    }
    int32_t out = -1;
    int32_t hr = t->lpVtbl->last(t, &out);
    if (hr != 0) return -200;
    return out;
}

/* Phase 1: counts (AddRef -> 2, QI(IUnknown) -> same ptr & 3, Release -> 2, unknown IID -> E_NOINTERFACE & NULL, ppv=NULL -> E_POINTER, riid=NULL -> E_POINTER) */
int32_t tzobj_counts(ITicker *t) {
    uint32_t r1 = t->lpVtbl->AddRef(t);
    if (r1 != 2) return 1;

    void *unk = (void *)0x1234;
    int32_t hr_unk = t->lpVtbl->QueryInterface(t, &IID_IUNKNOWN, &unk);
    if (hr_unk != 0 || unk != (void *)t) return 2;

    uint32_t r2 = t->lpVtbl->Release(t);
    if (r2 != 2) return 3;

    void *bad = (void *)0x5678;
    int32_t hr_no = t->lpVtbl->QueryInterface(t, &IID_UNKNOWN, &bad);
    if (hr_no != E_NOINTERFACE_HR || bad != NULL) return 4;

    int32_t hr_ppv = t->lpVtbl->QueryInterface(t, &IID_IUNKNOWN, NULL);
    if (hr_ppv != E_POINTER_HR) return 5;

    void *bad2 = (void *)0x9abc;
    int32_t hr_riid = t->lpVtbl->QueryInterface(t, NULL, &bad2);
    if (hr_riid != E_POINTER_HR || bad2 != NULL) return 6;

    uint32_t r3 = t->lpVtbl->Release(t);
    if (r3 != 1) return 7;
    return 0;
}

/* Phase 1: hold and release after Tsuzuri drops its own reference */
static ITicker *g_held = NULL;
int32_t tzobj_hold(ITicker *t) {
    uint32_t rc = t->lpVtbl->AddRef(t);
    g_held = t;
    return (int32_t)rc;
}

int32_t tzobj_call_held_tick(int32_t step) {
    if (!g_held) return -1;
    return g_held->lpVtbl->tick(g_held, step);
}

int32_t tzobj_release_held(void) {
    if (!g_held) return -1;
    ITicker *t = g_held;
    g_held = NULL;
    return (int32_t)t->lpVtbl->Release(t);
}

/* Phase 1: null_out */
int32_t tzobj_null_out(ITicker *t) {
    int32_t hr = t->lpVtbl->last(t, NULL);
    return hr == E_POINTER_HR ? 0 : 1;
}

/* Phase 1: wrong_thread */
typedef struct {
    ITicker *t;
    int32_t hr;
} ThreadArg;

#ifdef _WIN32
static unsigned __stdcall worker_tick(void *p) {
    ThreadArg *arg = (ThreadArg *)p;
    arg->hr = arg->t->lpVtbl->tick(arg->t, 99);
    return 0;
}
#else
static void *worker_tick(void *p) {
    ThreadArg *arg = (ThreadArg *)p;
    arg->hr = arg->t->lpVtbl->tick(arg->t, 99);
    return NULL;
}
#endif

int32_t tzobj_wrong_thread(ITicker *t) {
    ThreadArg arg;
    arg.t = t;
    arg.hr = 0;
#ifdef _WIN32
    HANDLE th = (HANDLE)_beginthreadex(NULL, 0, worker_tick, &arg, 0, NULL);
    if (!th) return -1;
    WaitForSingleObject(th, INFINITE);
    CloseHandle(th);
#else
    pthread_t th;
    if (pthread_create(&th, NULL, worker_tick, &arg) != 0) return -1;
    pthread_join(th, NULL);
#endif
    return arg.hr;
}

/* Phase 1: reentry */
int32_t tzobj_reenter(ITicker *t) {
    return t->lpVtbl->tick(t, 100);
}

/* Phase 1: child (Result<ITicker, i32> & Result<Maybe<ITicker>, i32>) */
int32_t tzobj_test_child(ITicker *t) {
    ITicker *child = NULL;
    int32_t hr = t->lpVtbl->make_child(t, 10, &child);
    if (hr != 0 || child == NULL) return 1;
    int32_t hr2 = child->lpVtbl->tick(child, 5);
    if (hr2 != 0) return 2;
    int32_t out = 0;
    int32_t hr3 = child->lpVtbl->last(child, &out);
    if (hr3 != 0 || out != 15) return 3;
    uint32_t rc = child->lpVtbl->Release(child);
    if (rc != 0) return 4;

    /* NULL out parameter returns E_POINTER */
    int32_t hr_null = t->lpVtbl->make_child(t, 1, NULL);
    if (hr_null != E_POINTER_HR) return 5;

    /* Result<Maybe<ITicker>, i32>: want=0 -> Ok None (hr=0, *out=NULL) */
    ITicker *opt = (ITicker *)0x1234;
    int32_t hr_none = t->lpVtbl->maybe_child(t, 0, &opt);
    if (hr_none != 0 || opt != NULL) return 6;

    /* Result<Maybe<ITicker>, i32>: want=1 -> Ok (Some self clone) */
    ITicker *some = NULL;
    int32_t hr_some = t->lpVtbl->maybe_child(t, 1, &some);
    if (hr_some != 0 || some != t) return 7;
    uint32_t rc2 = some->lpVtbl->Release(some);
    if (rc2 != 1) return 8;
    return 0;
}

/* Phase 2: multi-interface identity, cross-QI, @c_layout ref/ref mut Variant, Release on iface 1 */
int32_t tzobj_test_multi(ITicker *t) {
    void *unk0 = NULL;
    if (t->lpVtbl->QueryInterface(t, &IID_IUNKNOWN, &unk0) != 0 || unk0 != (void *)t) return 1;

    IExtra *extra = NULL;
    if (t->lpVtbl->QueryInterface(t, &IID_IEXTRA, (void **)&extra) != 0 || extra == NULL) return 2;
    if ((void *)extra == (void *)t) return 3; /* Distinct vtable pointer at offset +8 */

    /* COM identity: QI(IUnknown) from interface 1 must return exact same pointer as interface 0 */
    void *unk1 = NULL;
    if (extra->lpVtbl->QueryInterface(extra, &IID_IUNKNOWN, &unk1) != 0 || unk1 != unk0) return 4;

    /* QI back to ITicker from interface 1 */
    ITicker *back = NULL;
    if (extra->lpVtbl->QueryInterface(extra, &IID_ITICKER, (void **)&back) != 0 || back != t) return 5;

    /* Test @c_layout ref Variant and ref mut Variant */
    TzVariant in_v = { 8u, 1u, 2u, 3u, 1000, 2000 };
    TzVariant out_v = { 0u, 0u, 0u, 0u, 0, 0 };
    if (extra->lpVtbl->transform_variant(extra, &in_v, &out_v) != 0) return 6;
    if (out_v.vt != 8u || out_v.data != 1042 || out_v.extra != 2000) return 7;

    /* NULL @c_layout ref / ref mut -> E_POINTER */
    if (extra->lpVtbl->transform_variant(extra, NULL, &out_v) != E_POINTER_HR) return 8;
    if (extra->lpVtbl->transform_variant(extra, &in_v, NULL) != E_POINTER_HR) return 9;

    int32_t tag = 0;
    if (extra->lpVtbl->tag(extra, &tag) != 0 || tag != 77) return 10;

    /* Release via all acquired pointers, returning refcount back to 1 (extra still held until last) */
    if (back->lpVtbl->Release(back) != 4) return 11;
    if (((ITicker *)unk1)->lpVtbl->Release((ITicker *)unk1) != 3) return 12;
    if (((ITicker *)unk0)->lpVtbl->Release((ITicker *)unk0) != 2) return 13;
    /* AddRef + Release twice via extra to verify `AddRef`/`Release` adjust `this - 8` properly */
    if (extra->lpVtbl->AddRef(extra) != 3) return 14;
    if (extra->lpVtbl->Release(extra) != 2) return 15;
    if (extra->lpVtbl->Release(extra) != 1) return 16;
    return 0;
}

/* Release multi-interface object specifically via interface 1 (offset +8) to verify `free(base)` */
static IExtra *g_held_extra = NULL;
int32_t tzobj_hold_extra(ITicker *t) {
    IExtra *extra = NULL;
    int32_t hr = t->lpVtbl->QueryInterface(t, &IID_IEXTRA, (void **)&extra);
    if (hr != 0 || !extra) return -1;
    g_held_extra = extra;
    return 0;
}
int32_t tzobj_release_held_extra(void) {
    if (!g_held_extra) return -1;
    IExtra *e = g_held_extra;
    g_held_extra = NULL;
    return (int32_t)e->lpVtbl->Release(e);
}

/* Phase 3: IDropTarget-shaped by-value PointL + ref mut i32u, by-value PointL & 24-byte Variant (sret) return, and Maybe<ref J> */
int32_t tzobj_test_drop(IDropLike *drop, ITicker *ticker) {
    TzPointL pt = { 12, 30 };
    uint32_t effect = 3u;
    int32_t hr = drop->lpVtbl->drag_enter(drop, ticker, 5u, pt, &effect);
    if (hr != 0 || effect != 47u) return 1;
    /* NULL non-optional interface ref or NULL ref mut -> E_POINTER */
    if (drop->lpVtbl->drag_enter(drop, NULL, 5u, pt, &effect) != E_POINTER_HR) return 20;
    if (drop->lpVtbl->drag_enter(drop, ticker, 5u, pt, NULL) != E_POINTER_HR) return 2;
    /* Small (8-byte) by-value @c_layout record return (W25 MSVC C++ member-function convention: (self, &ret, ...)) */
    TzPointL moved = { 0, 0 };
    if (drop->lpVtbl->offset_point(drop, &moved, pt, 100, -10) != &moved) return 30;
    if (moved.x != 112 || moved.y != 20) return 3;
    /* Large (24-byte) by-value @c_layout record return (exercises sret inside callback wrapper + MSVC member return) */
    TzVariant made = { 0, 0, 0, 0, 0, 0 };
    if (drop->lpVtbl->make_variant(drop, &made, 19u, 9001) != &made) return 40;
    if (made.vt != 19u || made.reserved1 != 1u || made.data != 9001 || made.extra != 9002) return 4;
    /* Maybe<ref ITicker>: NULL -> None (returns 0), non-NULL -> Some (returns 1) */
    if (drop->lpVtbl->drag_maybe(drop, NULL) != 0) return 5;
    if (drop->lpVtbl->drag_maybe(drop, ticker) != 1) return 6;
    /* System V register-exhaustion regression: 16-byte Pair64 after 3 and 4 i64 args */
    TzPair64 pair = { 1000, 20000 };
    if (drop->lpVtbl->four_then_pair(drop, 1, 2, 3, pair) != 21006) return 7;
    if (drop->lpVtbl->five_then_pair(drop, 1, 2, 3, 4, pair) != 21010) return 8;
    return 0;
}

typedef int64_t (*tzobj_reg_cb_t)(int64_t, int64_t, int64_t, int64_t, int64_t, TzPair64);
int64_t tzobj_call_reg_cb(tzobj_reg_cb_t cb) {
    TzPair64 pair = { 1000, 20000 };
    return cb(1, 2, 3, 4, 5, pair);
}

/* Phase 3: ITextStoreACP-shaped @count(3, i32u) ref mut [i16u] + @count(5, i32u) ref mut [TsRunInfo] + read-only @count */
int32_t tzobj_test_text(ITextLike *text) {
    uint16_t plain[8] = { 0 };
    uint32_t plain_ret = 0;
    TzRunInfo runs[4] = { { 0, 0 }, { 0, 0 }, { 0, 0 }, { 0, 0 } };
    uint32_t runs_ret = 0;
    int32_t hr = text->lpVtbl->get_text(text, 0, 4, plain, 8u, &plain_ret, runs, 4u, &runs_ret);
    if (hr != 0) return 1;
    if (plain_ret != 4u || plain[0] != 'T' || plain[1] != 'z' || plain[2] != 'O' || plain[3] != 'K') return 2;
    if (runs_ret != 2u || runs[0].count != 2u || runs[0].kind != 1 || runs[1].count != 2u || runs[1].kind != 2) return 3;

    /* NULL buffer with count == 0 succeeds; NULL buffer with count > 0 returns E_POINTER */
    plain_ret = 99u;
    runs_ret = 99u;
    if (text->lpVtbl->get_text(text, 0, 4, NULL, 0u, &plain_ret, NULL, 0u, &runs_ret) != 0) return 4;
    if (plain_ret != 0u || runs_ret != 0u) return 5;
    if (text->lpVtbl->get_text(text, 0, 4, NULL, 4u, &plain_ret, runs, 4u, &runs_ret) != E_POINTER_HR) return 6;
    if (text->lpVtbl->get_text(text, 0, 4, plain, 8u, &plain_ret, NULL, 2u, &runs_ret) != E_POINTER_HR) return 7;

    /* Read-only @count ref [i16u] + ref [TsRunInfo] */
    int32_t sum = 0;
    if (text->lpVtbl->sum_text(text, plain, 4u, runs, 2u, &sum) != 0) return 8;
    /* 'T'(84)+'z'(122)+'O'(79)+'K'(75) = 360; runs: (2+1)+(2+2) = 7 -> 367 */
    if (sum != 367) return 9;
    if (text->lpVtbl->sum_text(text, NULL, 0u, NULL, 0u, &sum) != 0 || sum != 0) return 10;
    if (text->lpVtbl->sum_text(text, NULL, 1u, runs, 2u, &sum) != E_POINTER_HR) return 11;
    return 0;
}

/* Phase 2: inherited interface (IExtended : ITicker) + IExtra multi-interface QI */
int32_t tzobj_test_inherited(IExtended *ext) {
    ITicker *base = NULL;
    if (ext->lpVtbl->QueryInterface(ext, &IID_ITICKER, (void **)&base) != 0 || (void *)base != (void *)ext) return 1;
    IExtra *extra = NULL;
    if (ext->lpVtbl->QueryInterface(ext, &IID_IEXTRA, (void **)&extra) != 0 || extra == NULL) return 2;
    void *u0 = NULL, *u1 = NULL;
    if (ext->lpVtbl->QueryInterface(ext, &IID_IUNKNOWN, &u0) != 0) return 3;
    if (extra->lpVtbl->QueryInterface(extra, &IID_IUNKNOWN, &u1) != 0 || u0 != u1 || u0 != (void *)ext) return 4;
    if (base->lpVtbl->tick(base, 3) != 0) return 5;
    if (ext->lpVtbl->bonus(ext, 7) != 0) return 6;
    int32_t cur = 0;
    if (base->lpVtbl->last(base, &cur) != 0 || cur != 10) return 7;
    if (((ITicker *)u1)->lpVtbl->Release((ITicker *)u1) != 4) return 8;
    if (((ITicker *)u0)->lpVtbl->Release((ITicker *)u0) != 3) return 9;
    if (extra->lpVtbl->Release(extra) != 2) return 10;
    if (base->lpVtbl->Release(base) != 1) return 11;
    return 0;
}
