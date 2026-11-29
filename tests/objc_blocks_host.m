// M04 Phase 1 + Phase 2: Objective-C ARC host for tests/objc_blocks.mjs.
#import <Foundation/Foundation.h>
#import <objc/message.h>
#include <Block.h>
#include <dispatch/dispatch.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

extern void *_NSConcreteMallocBlock[];
extern const char *_Block_signature(void *);

struct TzBlockLiteralHeader {
    void *isa;
    int32_t flags;
    int32_t reserved;
    void *invoke;
    void *descriptor;
};

#define TZ_BLOCK_REFCOUNT_MASK 0xfffe

static _Atomic int64_t g_tracked_live = 0;

@interface TzBlkTracked : NSObject
@property (nonatomic, readonly) int64_t base;
- (instancetype)initWithBase:(int64_t)base;
+ (int64_t)liveCount;
@end

@implementation TzBlkTracked
- (instancetype)initWithBase:(int64_t)base {
    self = [super init];
    if (self) {
        _base = base;
        atomic_fetch_add_explicit(&g_tracked_live, 1, memory_order_relaxed);
    }
    return self;
}
- (void)dealloc {
    atomic_fetch_sub_explicit(&g_tracked_live, 1, memory_order_relaxed);
}
+ (int64_t)liveCount {
    return atomic_load_explicit(&g_tracked_live, memory_order_relaxed);
}
@end

void tzblk_dispatch_sync_main(void (^block)(void)) {
    dispatch_queue_t q = dispatch_queue_create("tz.m04.serial", DISPATCH_QUEUE_SERIAL);
    // Run on current thread via direct call after verifying GCD copy/release on serial queue?
    // Wait: `Anchor` belongs to the creating thread, and `dispatch_sync` on a non-concurrent serial
    // queue executes on the CALLING thread (documented libdispatch fast-path guarantee)!
    dispatch_sync(q, block);
}

void tzblk_call_now(void (^block)(int64_t)) {
    block(1);
    block(1);
    block(1);
}

static int64_t g_last_recorded = 0;

void tzblk_record(int64_t code) {
    g_last_recorded = code;
}

int64_t tzblk_last_recorded(void) {
    return g_last_recorded;
}

void tzblk_call_worker(void (^block)(int64_t)) {
    dispatch_semaphore_t sem = dispatch_semaphore_create(0);
    void (^copied)(int64_t) = [block copy];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0), ^{
        copied(99);
        dispatch_semaphore_signal(sem);
    });
    dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);
}

int64_t tzblk_enumerate(void (^block)(id, NSUInteger, BOOL *)) {
    NSArray *items = @[@"a", @"b", @"c"];
    [items enumerateObjectsUsingBlock:block];

    // Direct call with 7-byte sentinel guard after 1-byte `BOOL stop` (`M04` test plan).
    struct {
        BOOL stop;
        uint8_t guard[7];
    } s;
    s.stop = NO;
    memset(s.guard, 0xA5, sizeof(s.guard));
    block(@"b", 1, &s.stop);
    if (s.stop != YES) return -1;
    for (size_t i = 0; i < sizeof(s.guard); i++) {
        if (s.guard[i] != 0xA5) return -2;
    }
    return 1;
}

int64_t tzblk_check_signature(void *block) {
    const char *sig = _Block_signature(block);
    if (!sig) return -1;
    return strcmp(sig, "v32@?0@8Q16^B24") == 0 ? 1 : -2;
}

int64_t tzblk_refcount(void *block) {
    struct TzBlockLiteralHeader *hdr = (struct TzBlockLiteralHeader *)block;
    return (int64_t)(hdr->flags & TZ_BLOCK_REFCOUNT_MASK);
}

BOOL tzblk_is_malloc_block(void *block) {
    struct TzBlockLiteralHeader *hdr = (struct TzBlockLiteralHeader *)block;
    return hdr->isa == (void *)_NSConcreteMallocBlock;
}

int64_t tzblk_retain_raw(void *block) {
    void *copied = _Block_copy(block);
    return (int64_t)(intptr_t)copied;
}

void tzblk_release_raw(int64_t raw) {
    _Block_release((void *)(intptr_t)raw);
}

int64_t tzblk_drive_bool_result(BOOL (^block)(id)) {
    BOOL b1 = block([NSObject new]);
    BOOL b2 = block(nil);
    return (b1 == YES && b2 == NO) ? 10 : -1;
}

NSArray *tzblk_make_sample_array(void) {
    return @[@"x", @"y", @"z"];
}

static int64_t g_completion_total = 0;

// Deliberately construct and pass a stack Block (`__NSConcreteStackBlock`) via non-ARC helper style
// (under ARC, passing a capturing block literal directly to an `objc_msgSend` C function pointer cast
// passes the raw `_NSConcreteStackBlock` on the stack without copying it!) to verify Tsuzuri's
// `ObjC.copy_block` promotes the stack Block to the heap before the C frame returns!
__attribute__((noinline))
static void pass_stack_block_inner(id fetcher, int64_t seed) {
    SEL sel = sel_registerName("fetchWithCompletion:");
    int64_t local_multiplier = seed;
    ((void (*)(id, SEL, void (^)(int64_t)))objc_msgSend)(fetcher, sel, ^(int64_t v) {
        g_completion_total += v * local_multiplier;
    });
}

__attribute__((noinline))
static void clobber_stack(void) {
    volatile uint64_t trash[64];
    for (int i = 0; i < 64; i++) trash[i] = 0xdeadbeefcafebabeULL;
    (void)trash;
}

int64_t tzblk_drive_stack_completion(id fetcher) {
    g_completion_total = 0;
    pass_stack_block_inner(fetcher, 2);
    clobber_stack();
    return 1;
}

int64_t tzblk_completion_total(void) {
    return g_completion_total;
}

void tzblk_invoke_i64_block(void (^block)(int64_t), int64_t arg) {
    block(arg);
}

typedef int64_t (^TzI64Block)(int64_t);

TzI64Block tzblk_make_plus0(int64_t base) {
    TzBlkTracked *tracked = [[TzBlkTracked alloc] initWithBase:base];
    TzI64Block blk = ^int64_t(int64_t x) {
        return tracked.base + x;
    };
    return blk; // Under ARC, returns autoreleased (+0) heap block!
}

TzI64Block tzblk_new_plus1(int64_t base) NS_RETURNS_RETAINED;
TzI64Block tzblk_new_plus1(int64_t base) {
    TzBlkTracked *tracked = [[TzBlkTracked alloc] initWithBase:base];
    TzI64Block blk = ^int64_t(int64_t x) {
        return tracked.base + x;
    };
    return blk; // NS_RETURNS_RETAINED returns +1 block without autoreleasing!
}

@interface TzBlkFactory : NSObject {
@public
    TzI64Block _held;
}
+ (instancetype)holderWithBase:(int64_t)base;
+ (TzI64Block)copyAdderWithBase:(int64_t)base;
@end

@implementation TzBlkFactory
+ (instancetype)holderWithBase:(int64_t)base {
    TzBlkFactory *h = [[TzBlkFactory alloc] init];
    TzBlkTracked *tracked = [[TzBlkTracked alloc] initWithBase:base];
    h->_held = ^int64_t(int64_t x) {
        return tracked.base + x;
    };
    return h;
}
+ (TzI64Block)copyAdderWithBase:(int64_t)base {
    TzBlkTracked *tracked = [[TzBlkTracked alloc] initWithBase:base];
    return ^int64_t(int64_t x) {
        return tracked.base + x;
    };
}
@end

// Returns the raw unretained Block pointer held solely by `*slot` and clears `*slot = nil`
// without autoreleasing the Block: if the caller released its previous `slot` value before calling
// `objc_retainBlock` on the return value, the Block and its `TzBlkTracked` capture would be freed
// before `objc_retainBlock` runs!
void *tzblk_take_unretained_clearing_slot(void **slot) {
    TzBlkFactory *holder = (__bridge TzBlkFactory *)(*slot);
    void *raw_blk = (__bridge void *)(holder->_held);
    *slot = NULL;
    return raw_blk;
}

int64_t tzblk_tracked_live(void) {
    return [TzBlkTracked liveCount];
}

typedef int64_t (^TzMutAdderBlock)(int64_t, BOOL *);

TzMutAdderBlock tzblk_make_mut_adder(int64_t base) {
    return ^int64_t(int64_t x, BOOL *flipped) {
        *flipped = !(*flipped);
        return base + x;
    };
}

static void *g_atexit_block = NULL;
static void call_block_after_main(void) {
    if (g_atexit_block != NULL) {
        void (^blk)(void) = (__bridge void (^)(void))g_atexit_block;
        blk();
    }
}

void tzblk_stash_for_atexit(void *block) {
    g_atexit_block = _Block_copy(block);
    atexit(call_block_after_main);
}
