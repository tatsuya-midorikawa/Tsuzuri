// M23: the host of tests/objc_out_params.mjs, compiled with ARC (`clang -fobjc-arc -c`). `TzErr`
// counts its objects between init and dealloc (`tzout_live`), so every line that the harness
// expects comes from the host, not from the compiler under test. The out-parameters are ARC's
// default `TzErr **`, which is `TzErr * __autoreleasing *`: an object written to one is
// autoreleased, as Cocoa writes its `NSError **`.
#import <Foundation/Foundation.h>
#include <stdatomic.h>

static atomic_long live;

@interface TzErr : NSObject
@property(nonatomic) long tag;
@end

@implementation TzErr
- (instancetype)init {
    self = [super init];
    if (self) atomic_fetch_add(&live, 1);
    return self;
}
- (void)dealloc {
    atomic_fetch_sub(&live, 1);
}
@end

static TzErr *made(long tag) {
    TzErr *error = [TzErr new];
    error.tag = tag;
    return error;
}

long tzout_live(void) { return atomic_load(&live); }

long tzout_tag(TzErr *error) { return error.tag; }

// The C functions.
BOOL tzout_fail(long tag, TzErr **out) {
    *out = made(tag);
    return NO;
}

BOOL tzout_succeed(TzErr **out) {
    (void)out;
    return YES;
}

long tzout_peek(TzErr **out) { return *out == nil ? 0 : (*out).tag; }

BOOL tzout_write_nil(TzErr **out) {
    *out = nil;
    return NO;
}

// The same four as class methods, which a member sends with objc_msgSend.
@interface TzOut : NSObject
+ (BOOL)fail:(long)tag error:(TzErr **)out;
+ (BOOL)succeed:(TzErr **)out;
+ (long)peek:(TzErr **)out;
+ (BOOL)writeNil:(TzErr **)out;
@end

@implementation TzOut
+ (BOOL)fail:(long)tag error:(TzErr **)out {
    return tzout_fail(tag, out);
}
+ (BOOL)succeed:(TzErr **)out {
    return tzout_succeed(out);
}
+ (long)peek:(TzErr **)out {
    return tzout_peek(out);
}
+ (BOOL)writeNil:(TzErr **)out {
    return tzout_write_nil(out);
}
@end
