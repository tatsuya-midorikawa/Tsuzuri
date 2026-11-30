#undef NDEBUG
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
static void sleep_200ms(void) { Sleep(200); }
#else
#include <time.h>
static void sleep_200ms(void) {
    struct timespec ts;
    ts.tv_sec = 0;
    ts.tv_nsec = 200 * 1000 * 1000L;
    nanosleep(&ts, NULL);
}
#endif

typedef struct tzcom_guid {
    uint32_t data1;
    uint16_t data2;
    uint16_t data3;
    uint8_t data4[8];
} tzcom_guid;

/* Independent C GUID constants matching Main.tz IIDs. */
static const tzcom_guid IID_UNK = {
    0x00000000u, 0x0000u, 0x0000u, { 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46 }
};
static const tzcom_guid IID_COUNTER = {
    0x6f1d8a2eu, 0x4c1bu, 0x4f7eu, { 0x9d, 0x38, 0x2b, 0x5a, 0x7c, 0x90, 0xe0, 0x11 }
};
static const tzcom_guid IID_OTHER = {
    0xa1b2c3d4u, 0xe5f6u, 0x4789u, { 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67 }
};

typedef struct tzcom_point2f {
    float x;
    float y;
} tzcom_point2f;

typedef struct tzcom_size2f {
    float width;
    float height;
} tzcom_size2f;

typedef struct tzcom_other_sub {
    const struct tzcom_other_vtbl *vtbl;
    int32_t tag_bonus;
} tzcom_other_sub;

typedef struct tzcom_counter_obj {
    const struct tzcom_counter_vtbl *vtbl;
    int32_t refs;
    int64_t value;
    float width;
    float height;
    /* Offset subobject to verify QueryInterface pointer adjustment (`this` != object start). */
    tzcom_other_sub other;
} tzcom_counter_obj;

static int64_t g_tzcom_live = 0;
static int64_t g_tzcom_garbage_releases = 0;

struct tzcom_counter_vtbl {
    int32_t (*query_interface)(void *self, const tzcom_guid *riid, void **out);
    uint32_t (*add_ref)(void *self);
    uint32_t (*release)(void *self);
    int32_t (*add)(void *self, int32_t delta);
    int64_t (*count)(void *self);
    int32_t (*twin)(void *self, void **out);
    int32_t (*sleep_add)(void *self, int32_t delta);
    tzcom_size2f *(*get_size)(void *self, tzcom_size2f *ret);
    int32_t (*draw_line)(void *self, tzcom_point2f p0, tzcom_point2f p1);
    int32_t (*measure_text)(void *self, const uint16_t *text, uint32_t len);
};

struct tzcom_other_vtbl {
    int32_t (*query_interface)(void *self, const tzcom_guid *riid, void **out);
    uint32_t (*add_ref)(void *self);
    uint32_t (*release)(void *self);
    int64_t (*scaled)(void *self, int32_t factor);
};

static tzcom_counter_obj *from_other(void *self) {
    uint8_t *p = (uint8_t *)self;
    return (tzcom_counter_obj *)(p - offsetof(tzcom_counter_obj, other));
}

static uint32_t counter_add_ref(void *self) {
    tzcom_counter_obj *obj = (tzcom_counter_obj *)self;
    obj->refs += 1;
    return (uint32_t)obj->refs;
}

static uint32_t counter_release(void *self) {
    tzcom_counter_obj *obj = (tzcom_counter_obj *)self;
    obj->refs -= 1;
    uint32_t rem = (uint32_t)obj->refs;
    if (obj->refs == 0) {
        g_tzcom_live -= 1;
        free(obj);
    }
    return rem;
}

static int32_t counter_qi(void *self, const tzcom_guid *riid, void **out) {
    tzcom_counter_obj *obj = (tzcom_counter_obj *)self;
    if (!riid || !out) return (int32_t)0x80004003;
    if (memcmp(riid, &IID_UNK, 16) == 0 || memcmp(riid, &IID_COUNTER, 16) == 0) {
        counter_add_ref(obj);
        *out = obj;
        return 0;
    }
    if (memcmp(riid, &IID_OTHER, 16) == 0) {
        counter_add_ref(obj);
        *out = &obj->other;
        return 0;
    }
    *out = NULL;
    return (int32_t)0x80004002; /* E_NOINTERFACE = -2147467262 */
}

static uint32_t other_add_ref(void *self) {
    return counter_add_ref(from_other(self));
}

static uint32_t other_release(void *self) {
    return counter_release(from_other(self));
}

static int32_t other_qi(void *self, const tzcom_guid *riid, void **out) {
    return counter_qi(from_other(self), riid, out);
}

static int64_t other_scaled(void *self, int32_t factor) {
    tzcom_other_sub *sub = (tzcom_other_sub *)self;
    tzcom_counter_obj *obj = from_other(self);
    return obj->value * (int64_t)factor + (int64_t)sub->tag_bonus;
}

static const struct tzcom_other_vtbl OTHER_VTBL = {
    other_qi,
    other_add_ref,
    other_release,
    other_scaled,
};

static int32_t tzcom_make_counter(int64_t initial, void **out);

static int32_t counter_add(void *self, int32_t delta) {
    tzcom_counter_obj *obj = (tzcom_counter_obj *)self;
    obj->value += delta;
    return (int32_t)obj->value;
}

static int64_t counter_count(void *self) {
    tzcom_counter_obj *obj = (tzcom_counter_obj *)self;
    return obj->value;
}

static int32_t counter_twin(void *self, void **out) {
    tzcom_counter_obj *obj = (tzcom_counter_obj *)self;
    return tzcom_make_counter(obj->value * 2, out);
}

static int32_t counter_sleep_add(void *self, int32_t delta) {
    tzcom_counter_obj *obj = (tzcom_counter_obj *)self;
    sleep_200ms();
    obj->value += delta;
    return (int32_t)obj->value;
}

static tzcom_size2f *counter_get_size(void *self, tzcom_size2f *ret) {
    tzcom_counter_obj *obj = (tzcom_counter_obj *)self;
    ret->width = obj->width;
    ret->height = obj->height;
    return ret;
}

static int32_t counter_draw_line(void *self, tzcom_point2f p0, tzcom_point2f p1) {
    tzcom_counter_obj *obj = (tzcom_counter_obj *)self;
    obj->width = p1.x - p0.x;
    obj->height = p1.y - p0.y;
    return 0;
}

static int32_t counter_measure_text(void *self, const uint16_t *text, uint32_t len) {
    (void)self;
    int32_t sum = 0;
    for (uint32_t i = 0; i < len; i++) {
        sum += (int32_t)text[i];
    }
    return sum * 10 + (int32_t)len;
}

static const struct tzcom_counter_vtbl COUNTER_VTBL = {
    counter_qi,
    counter_add_ref,
    counter_release,
    counter_add,
    counter_count,
    counter_twin,
    counter_sleep_add,
    counter_get_size,
    counter_draw_line,
    counter_measure_text,
};

static int32_t tzcom_make_counter(int64_t initial, void **out) {
    tzcom_counter_obj *obj = (tzcom_counter_obj *)calloc(1, sizeof(tzcom_counter_obj));
    if (!obj) return (int32_t)0x8007000E;
    obj->vtbl = &COUNTER_VTBL;
    obj->refs = 1;
    obj->value = initial;
    obj->width = 12.5f;
    obj->height = 7.5f;
    obj->other.vtbl = &OTHER_VTBL;
    obj->other.tag_bonus = 7;
    g_tzcom_live += 1;
    *out = obj;
    return 0;
}

int32_t tzcom_counter_create(void **out) {
    return tzcom_make_counter(0, out);
}

int32_t tzcom_create_by_iid(int64_t initial, const tzcom_guid *riid, void **out) {
    void *base = NULL;
    int32_t hr = tzcom_make_counter(initial, &base);
    if (hr < 0) return hr;
    int32_t qhr = counter_qi(base, riid, out);
    counter_release(base);
    return qhr;
}

int32_t tzcom_null_success(void **out) {
    *out = NULL;
    return 0; /* S_OK with NULL pointer */
}

/* Garbage object whose Release increments `g_tzcom_garbage_releases` if erroneously called on failure. */
static uint32_t garbage_release(void *self) {
    (void)self;
    g_tzcom_garbage_releases += 1;
    return 0;
}

static const struct tzcom_counter_vtbl GARBAGE_VTBL = {
    NULL, NULL, garbage_release, NULL, NULL, NULL, NULL, NULL, NULL, NULL
};

static tzcom_counter_obj GARBAGE_OBJ = { &GARBAGE_VTBL, 1, 999, 0.0f, 0.0f, { NULL, 0 } };

int32_t tzcom_failure_with_garbage(void **out) {
    *out = &GARBAGE_OBJ;
    return (int32_t)0x80004005; /* E_FAIL = -2147467259 */
}

int64_t tzcom_live_count(void) {
    return g_tzcom_live;
}

int64_t tzcom_garbage_release_count(void) {
    return g_tzcom_garbage_releases;
}
