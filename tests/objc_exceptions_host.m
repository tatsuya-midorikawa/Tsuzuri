// M05: the host of tests/objc_exceptions.mjs. TzThrower's methods throw what the cases catch:
// an NSException, a string that is no NSException, an NSException that a global keeps (whose
// retain count tzhost_rc_now reads), and a C++ exception (tests/objc_exceptions_cxx.cpp). The names
// and reasons are the expected lines of the cases.
#import <Foundation/Foundation.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>

void tzhost_throw_cxx(void);

// The record that a `ref mut` argument passes: the host writes it before it throws.
struct TzPair {
    int64_t a;
    int64_t b;
};

// The records that `-pointFor:` and `-bigFor:` return: in floating-point registers and in memory.
struct TzPoint {
    double x;
    double y;
};

struct TzBig {
    double a, b, c, d, e, f;
};

// The owned buffer of a `string` result, allocated with the program's allocator.
typedef struct {
    uint16_t *ptr;
    int64_t len;
} TzTextBuffer;

void *tsuzuri_alloc(uint64_t size);

static NSException *last;

// M23 with M05: the objects that an out-parameter receives, counted between init and dealloc.
static atomic_long counted_live;

@interface TzCounted : NSObject
@property(nonatomic) long tag;
@end

@implementation TzCounted
- (instancetype)init {
    self = [super init];
    if (self) atomic_fetch_add(&counted_live, 1);
    return self;
}
- (void)dealloc {
    atomic_fetch_sub(&counted_live, 1);
}
@end

long tzhost_counted_live(void) { return atomic_load(&counted_live); }

long tzhost_tag(TzCounted *counted) { return counted.tag; }

@interface TzThrower : NSObject
@end

@implementation TzThrower
- (void)boom {
    @throw [NSException exceptionWithName:@"TzProbe" reason:@"from host" userInfo:nil];
}
- (void)boomString {
    @throw @"a string, not an NSException";
}
- (void)boomKept {
    if (last == nil) {
        last = [NSException exceptionWithName:@"TzKept" reason:@"kept by the host" userInfo:nil];
    }
    @throw last;
}
- (void)boomCxx {
    tzhost_throw_cxx();
}
- (long)value {
    return 7;
}
- (NSObject *)made {
    return [NSObject new];
}
- (void)takeText:(const uint16_t *)text length:(long)length record:(struct TzPair *)pair {
    pair->a = 99;
    pair->b = length;
    @throw [NSException exceptionWithName:@"TzTemporaries"
                                   reason:[NSString stringWithCharacters:text length:(NSUInteger)length]
                                 userInfo:nil];
}
- (struct TzPoint)pointFor:(long)kind {
    if (kind == 1) @throw [NSException exceptionWithName:@"TzRecord" reason:@"point" userInfo:nil];
    return (struct TzPoint){1.5, 2.5};
}
- (struct TzBig)bigFor:(long)kind {
    if (kind == 1) @throw [NSException exceptionWithName:@"TzRecord" reason:@"big" userInfo:nil];
    return (struct TzBig){1.25, 2, 3, 4, 5, 6.75};
}
// Writes a new object to the out-parameter (autoreleased, as ARC writes `TzCounted **`), then
// throws when `kind` is 1 or returns YES.
- (BOOL)write:(long)kind error:(TzCounted **)error {
    TzCounted *counted = [TzCounted new];
    counted.tag = 40 + kind;
    *error = counted;
    if (kind == 1) @throw [NSException exceptionWithName:@"TzOut" reason:@"written, then thrown" userInfo:nil];
    return YES;
}
- (TzCounted *)counted:(long)tag {
    TzCounted *counted = [TzCounted new];
    counted.tag = tag;
    return counted;
}
- (void)nilReason {
    @throw [NSException exceptionWithName:@"TzNil" reason:nil userInfo:nil];
}
@end

// The retain count of the exception that -boomKept throws.
long tzhost_rc_now(void) {
    return last == nil ? 0 : (long)CFGetRetainCount((__bridge CFTypeRef)last);
}

// A C function that throws or returns.
long tzhost_value(long kind) {
    if (kind == 1) @throw [NSException exceptionWithName:@"TzExtern" reason:@"from a C function" userInfo:nil];
    return kind * 2;
}

// An owned `string` result written to the out descriptor, or an exception before anything is
// allocated.
void tzhost_text(TzTextBuffer *out, long kind) {
    if (kind == 1) @throw [NSException exceptionWithName:@"TzText" reason:@"owned buffer" userInfo:nil];
    out->ptr = tsuzuri_alloc(4);
    out->len = 2;
    out->ptr[0] = 'o';
    out->ptr[1] = 'k';
}

// Calls a Tsuzuri callback inside the host's @try (the reproduction of the ticket).
int tzhost_try(void (*callback)(void)) {
    @try {
        callback();
        return 0;
    } @catch (id e) {
        return 1;
    }
}

// Throws without any declaration that catches it.
void tzhost_throw_plain(void) {
    @throw [NSException exceptionWithName:@"TzPlain" reason:@"no boundary" userInfo:nil];
}
