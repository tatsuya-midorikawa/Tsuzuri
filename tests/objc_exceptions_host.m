// M05: the host of tests/objc_exceptions.mjs. TzThrower's methods throw what the cases catch:
// an NSException, a string that is no NSException, an NSException that a global keeps (whose
// retain count tzhost_rc_now reads), and a C++ exception (tests/objc_exceptions_cxx.cpp). The names
// and reasons are the expected lines of the cases.
#import <Foundation/Foundation.h>
#include <stdint.h>
#include <stdio.h>

void tzhost_throw_cxx(void);

// The record that a `ref mut` argument passes: the host writes it before it throws.
struct TzPair {
    int64_t a;
    int64_t b;
};

static NSException *last;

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
