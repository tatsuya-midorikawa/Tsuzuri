// M23: the host of tests/objc_weak.mjs, compiled without ARC (`clang -fno-objc-arc -c`) so that
// one class can refuse weak references. `TzWeakProbe` counts its objects between init and dealloc
// (`tzweak_live`), so every line that the harness expects comes from the host, not from the
// compiler under test.
#import <Foundation/Foundation.h>
#include <stdatomic.h>

static atomic_long live;

@interface TzWeakProbe : NSObject {
    long _tag;
}
- (long)tag;
@end

@implementation TzWeakProbe
- (instancetype)initWithTag:(long)tag {
    self = [super init];
    if (self) {
        _tag = tag;
        atomic_fetch_add(&live, 1);
    }
    return self;
}
- (long)tag {
    return _tag;
}
- (void)dealloc {
    atomic_fetch_sub(&live, 1);
    [super dealloc];
}
@end

// A class whose objects refuse weak references, as libobjc asks `-allowsWeakReference`.
@interface TzNoWeak : NSObject
@end

@implementation TzNoWeak
- (BOOL)allowsWeakReference {
    return NO;
}
@end

long tzweak_live(void) { return atomic_load(&live); }

// +1 results: the declarations say `@returns_retained`.
TzWeakProbe *tzweak_make(long tag) { return [[TzWeakProbe alloc] initWithTag:tag]; }

TzNoWeak *tzweak_make_refusing(void) { return [[TzNoWeak alloc] init]; }

// A tagged pointer on arm64: no allocation, and no release ever frees it.
NSNumber *tzweak_tagged_number(void) { return [[NSNumber alloc] initWithLongLong:7]; }
