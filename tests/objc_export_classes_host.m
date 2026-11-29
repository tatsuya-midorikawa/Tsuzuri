// M03 Phase 1 + Phase 2: Objective-C ARC host for tests/objc_export_classes.mjs.
#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <objc/message.h>
#import <objc/runtime.h>
#include <math.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct TzRange {
    uint64_t location;
    uint64_t length;
} TzRange;

typedef struct TzBig6 {
    double a, b, c, d, e, f;
} TzBig6;

// Tracked Objective-C object for verifying +0 autorelease balance on object-returning IMPs.
static _Atomic int64_t g_tracked_live = 0;

@interface TzTracked : NSObject
@property (nonatomic, readonly) int64_t tag;
+ (instancetype)newWithTag:(int64_t)tag NS_RETURNS_RETAINED;
+ (int64_t)liveCount;
@end

@implementation TzTracked
+ (instancetype)newWithTag:(int64_t)tag {
    TzTracked *obj = [[self alloc] init];
    obj->_tag = tag;
    return obj;
}
- (instancetype)init {
    self = [super init];
    if (self) {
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

// Runtime protocol `TzCounting` materialized in the host binary so `objc_getProtocol("TzCounting")` finds it.
@protocol TzCounting <NSObject>
- (int64_t)countBy:(int64_t)delta;
@optional
- (void)resetCount;
@end

// Reference dummy protocol user so the linker keeps `TzCounting` in `__objc_protolist`.
@interface TzProtocolKeeper : NSObject <TzCounting>
@end
@implementation TzProtocolKeeper
- (int64_t)countBy:(int64_t)delta { return delta; }
@end

// Reference Objective-C class whose Clang-emitted `@encode` method signatures are compared byte-for-byte
// against Tsuzuri's `TzProbeExport` and `TzCanvasView` methods.
@interface TzEncodingReference : NSObject
- (double)mixFlag:(BOOL)flag
                f:(float)f
                s:(int16_t)s
                b:(uint8_t)b
              sel:(SEL)sel
              cls:(Class)cls
              obj:(id)obj
          outFlag:(BOOL *)outFlag
          outWord:(int64_t *)outWord;
- (id)makeTracked:(int64_t)tag;
- (TzRange)selectedRange;
- (TzBig6)transformBig:(TzBig6)big;
- (BOOL)isFlipped;
- (NSSize)intrinsicContentSize;
- (void)drawRect:(NSRect)rect;
@end

@implementation TzEncodingReference
- (double)mixFlag:(BOOL)flag f:(float)f s:(int16_t)s b:(uint8_t)b sel:(SEL)sel cls:(Class)cls obj:(id)obj outFlag:(BOOL *)outFlag outWord:(int64_t *)outWord {
    (void)flag; (void)f; (void)s; (void)b; (void)sel; (void)cls; (void)obj; (void)outFlag; (void)outWord;
    return 0.0;
}
- (id)makeTracked:(int64_t)tag { (void)tag; return nil; }
- (TzRange)selectedRange { return (TzRange){0, 0}; }
- (TzBig6)transformBig:(TzBig6)big { return big; }
- (BOOL)isFlipped { return NO; }
- (NSSize)intrinsicContentSize { return NSMakeSize(0, 0); }
- (void)drawRect:(NSRect)rect { (void)rect; }
@end

static int64_t g_last_reenter = 0;

int64_t tzobjc_host_reenter(id counter, int64_t delta) {
    SEL sel = sel_registerName("countBy:");
    g_last_reenter = ((int64_t (*)(id, SEL, int64_t))objc_msgSend)(counter, sel, delta);
    return g_last_reenter;
}

int64_t tzobjc_last_reenter(void) {
    return g_last_reenter;
}

int64_t tzobjc_drive_invoke(id probe) {
    SEL mixSel = sel_registerName("mixFlag:f:s:b:sel:cls:obj:outFlag:outWord:");
    BOOL outFlag = YES;
    int64_t outWord = -1;
    NSObject *sample = [NSObject new];
    double res = ((double (*)(id, SEL, BOOL, float, int16_t, uint8_t, SEL, Class, id, BOOL *, int64_t *))objc_msgSend)(
        probe, mixSel, YES, 3.25f, (int16_t)-10, (uint8_t)200, mixSel, [NSObject class], sample, &outFlag, &outWord);
    // Expected: outFlag = NO (0), outWord = 100 + (-10) + 200 + 1 = 291, res = 3.25*2 + 0.5 = 7.0
    if (outFlag != NO || outWord != 291 || fabs(res - 7.0) > 1e-6) {
        return -1;
    }

    // Also invoke through NSInvocation to exercise Objective-C runtime frame decoding!
    NSMethodSignature *sig = [probe methodSignatureForSelector:mixSel];
    if (!sig) return -2;
    NSInvocation *inv = [NSInvocation invocationWithMethodSignature:sig];
    inv.target = probe;
    inv.selector = mixSel;
    BOOL argFlag = NO;
    float argF = 1.5f;
    int16_t argS = 5;
    uint8_t argB = 12;
    SEL argSel = mixSel;
    Class argCls = [NSObject class];
    id argObj = nil;
    BOOL invOutFlag = NO;
    int64_t invOutWord = 0;
    BOOL *pFlag = &invOutFlag;
    int64_t *pWord = &invOutWord;
    [inv setArgument:&argFlag atIndex:2];
    [inv setArgument:&argF atIndex:3];
    [inv setArgument:&argS atIndex:4];
    [inv setArgument:&argB atIndex:5];
    [inv setArgument:&argSel atIndex:6];
    [inv setArgument:&argCls atIndex:7];
    [inv setArgument:&argObj atIndex:8];
    [inv setArgument:&pFlag atIndex:9];
    [inv setArgument:&pWord atIndex:10];
    [inv invoke];
    double invRes = 0.0;
    [inv getReturnValue:&invRes];
    // Expected: invOutFlag = YES (1), invOutWord = 100 + 5 + 12 + 0 = 117, invRes = 1.5*2 - 0.5 = 2.5
    if (invOutFlag != YES || invOutWord != 117 || fabs(invRes - 2.5) > 1e-6) {
        return -3;
    }

    // Phase 2 struct-by-value calls (`selectedRange` -> NSRange, `transformBig:` -> 48-byte sret TzBig6).
    SEL rangeSel = sel_registerName("selectedRange");
    NSRange r = ((NSRange (*)(id, SEL))objc_msgSend)(probe, rangeSel);
    if (r.location != 7 || r.length != 3) {
        return -4;
    }

    SEL bigSel = sel_registerName("transformBig:");
    TzBig6 inBig = {10.0, 20.0, 30.0, 40.0, 50.0, 60.0};
    TzBig6 outBig = ((TzBig6 (*)(id, SEL, TzBig6))objc_msgSend)(probe, bigSel, inBig);
    if (fabs(outBig.a - 11.0) > 1e-9 || fabs(outBig.b - 22.0) > 1e-9 ||
        fabs(outBig.c - 33.0) > 1e-9 || fabs(outBig.d - 44.0) > 1e-9 ||
        fabs(outBig.e - 55.0) > 1e-9 || fabs(outBig.f - 66.0) > 1e-9) {
        return -5;
    }
    return 1;
}

int64_t tzobjc_check_conforms(id counter) {
    Protocol *counting = @protocol(TzCounting);
    BOOL hasCounting = [counter conformsToProtocol:counting];
    Protocol *missing = objc_getProtocol("TzMissingRuntimeProto");
    BOOL hasMissing = missing != NULL ? [counter conformsToProtocol:missing] : NO;
    return (hasCounting ? 10 : 0) + (hasMissing ? 1 : 0);
}

int64_t tzobjc_drive_object_result(id probe) {
    SEL sel = sel_registerName("makeTracked:");
    int64_t tag_seen = 0;
    int64_t live_inside = 0;
    @autoreleasepool {
        TzTracked *t = ((id (*)(id, SEL, int64_t))objc_msgSend)(probe, sel, 77);
        id none = ((id (*)(id, SEL, int64_t))objc_msgSend)(probe, sel, -1);
        if (t == nil || none != nil) return -1;
        tag_seen = t.tag;
        live_inside = [TzTracked liveCount];
    }
    return (tag_seen == 77 && live_inside == 1 && [TzTracked liveCount] == 0) ? 1 : -2;
}

int64_t tzobjc_drive_wrong_thread(id counter) {
    __block int64_t res = 0;
    dispatch_semaphore_t sem = dispatch_semaphore_create(0);
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0), ^{
        SEL sel = sel_registerName("countBy:");
        res = ((int64_t (*)(id, SEL, int64_t))objc_msgSend)(counter, sel, 99);
        dispatch_semaphore_signal(sem);
    });
    dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);
    return res;
}

int64_t tzobjc_drive_by_name(id existing) {
    Class cls = NSClassFromString(@"TzCounter");
    if (cls == Nil || cls != [existing class]) return -1;
    id fresh = [cls new];
    SEL sel = sel_registerName("countBy:");
    int64_t stale = ((int64_t (*)(id, SEL, int64_t))objc_msgSend)(fresh, sel, 1);
    return stale;
}

int64_t tzobjc_drive_blocking(id counter, int64_t delta) {
    SEL sel = sel_registerName("countBy:");
    return ((int64_t (*)(id, SEL, int64_t))objc_msgSend)(counter, sel, delta);
}

static int encodings_match(Class a, Class b, const char *selName) {
    SEL sel = sel_registerName(selName);
    Method ma = class_getInstanceMethod(a, sel);
    Method mb = class_getInstanceMethod(b, sel);
    if (!ma || !mb) return 0;
    const char *ea = method_getTypeEncoding(ma);
    const char *eb = method_getTypeEncoding(mb);
    if (!ea || !eb) return 0;
    return strcmp(ea, eb) == 0;
}

int64_t tzobjc_check_encodings(id probe, id canvas) {
    Class refCls = [TzEncodingReference class];
    Class probeCls = [probe class];
    Class canvasCls = [canvas class];
    const char *probeSels[] = {
        "mixFlag:f:s:b:sel:cls:obj:outFlag:outWord:",
        "makeTracked:",
        "selectedRange",
        "transformBig:",
    };
    for (size_t i = 0; i < sizeof(probeSels) / sizeof(probeSels[0]); i++) {
        if (!encodings_match(probeCls, refCls, probeSels[i])) {
            fprintf(stderr, "encoding mismatch on %s: got %s vs ref %s\n",
                probeSels[i],
                method_getTypeEncoding(class_getInstanceMethod(probeCls, sel_registerName(probeSels[i]))),
                method_getTypeEncoding(class_getInstanceMethod(refCls, sel_registerName(probeSels[i]))));
            return -(int64_t)(i + 1);
        }
    }
    const char *canvasSels[] = {
        "isFlipped",
        "intrinsicContentSize",
        "drawRect:",
    };
    for (size_t i = 0; i < sizeof(canvasSels) / sizeof(canvasSels[0]); i++) {
        if (!encodings_match(canvasCls, refCls, canvasSels[i])) {
            fprintf(stderr, "encoding mismatch on %s: got %s vs ref %s\n",
                canvasSels[i],
                method_getTypeEncoding(class_getInstanceMethod(canvasCls, sel_registerName(canvasSels[i]))),
                method_getTypeEncoding(class_getInstanceMethod(refCls, sel_registerName(canvasSels[i]))));
            return -(int64_t)(10 + i + 1);
        }
    }
    return 7;
}

static int g_saw_expected_draw_rect = 0;

void tzobjc_fill_red_rect(NSRect rect) {
    if (fabs(rect.origin.x - 0.0) < 1e-6 && fabs(rect.origin.y - 0.0) < 1e-6 &&
        fabs(rect.size.width - 16.0) < 1e-6 && fabs(rect.size.height - 16.0) < 1e-6) {
        g_saw_expected_draw_rect = 1;
    }
    [[NSColor colorWithDeviceRed:1.0 green:0.0 blue:0.0 alpha:1.0] setFill];
    NSRectFill(rect);
}

int64_t tzobjc_drive_appkit(NSView *canvas, id target) {
    @autoreleasepool {
        NSApplication *app = [NSApplication sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyProhibited];

        if (![canvas isFlipped]) return -1;
        if (![canvas acceptsFirstResponder]) return -2;

        NSSize intrinsic = [canvas intrinsicContentSize];
        if (fabs(intrinsic.width - 12.5) > 1e-6 || fabs(intrinsic.height - 40.0) > 1e-6) return -3;

        NSSize fitting = [canvas fittingSize];
        // AppKit's Auto Layout rounds 12.5 up to 13 x 40!
        if (fabs(fitting.width - 13.0) > 1e-6 || fabs(fitting.height - 40.0) > 1e-6) return -4;

        NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 64, 64)
                                                       styleMask:NSWindowStyleMaskBorderless
                                                         backing:NSBackingStoreBuffered
                                                           defer:NO];
        window.releasedWhenClosed = NO;
        window.alphaValue = 0.0;
        [canvas setFrame:NSMakeRect(0, 0, 16, 16)];
        [window.contentView addSubview:canvas];

        g_saw_expected_draw_rect = 0;
        NSBitmapImageRep *rep = [canvas bitmapImageRepForCachingDisplayInRect:canvas.bounds];
        if (!rep) return -5;
        [canvas cacheDisplayInRect:canvas.bounds toBitmapImageRep:rep];
        NSColor *pixel = [[rep colorAtX:8 y:8] colorUsingColorSpace:[NSColorSpace deviceRGBColorSpace]];
        if (!g_saw_expected_draw_rect || !pixel ||
            pixel.redComponent < 0.85 || pixel.greenComponent > 0.35 || pixel.blueComponent > 0.35) {
            return -6;
        }

        NSButton *button = [[NSButton alloc] initWithFrame:NSMakeRect(0, 20, 40, 20)];
        [window.contentView addSubview:button];
        button.target = target;
        button.action = sel_registerName("onAction:");
        [button performClick:button];
        [button performClick:button];
        button.target = nil;
        [canvas removeFromSuperview];
        [button removeFromSuperview];
        [window close];
        return 1;
    }
}

static void * g_atexit_counter = NULL;
static void call_after_main_handler(void) {
    if (g_atexit_counter != NULL) {
        id obj = (__bridge id)g_atexit_counter;
        SEL sel = sel_registerName("countBy:");
        (void)((int64_t (*)(id, SEL, int64_t))objc_msgSend)(obj, sel, 1);
    }
}

void tzobjc_stash_for_atexit(id counter) {
    g_atexit_counter = (__bridge_retained void *)counter;
    atexit(call_after_main_handler);
}

static void *off_main_worker(void *arg) {
    NSView *canvas = (__bridge NSView *)arg;
    BOOL v = [canvas isFlipped];
    return (void *)(intptr_t)v;
}

int64_t tzobjc_call_canvas_off_main(NSView *canvas) {
    pthread_t th;
    void *out = NULL;
    pthread_create(&th, NULL, off_main_worker, (__bridge void *)canvas);
    pthread_join(th, &out);
    return (int64_t)(intptr_t)out;
}
