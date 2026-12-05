// The hand-written header of tests/bindgen_objc.mjs (M07). tests/bindgen_objc.mjs copies it into a
// framework (Fixture.framework/Headers/Fixture.h) and generates from api.txt. No SDK struct appears
// in a signature, so the expected Fixture.tz does not depend on the SDK's version.
#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

typedef struct TzPoint { double x; double y; } TzPoint;
typedef struct TzSize { double width; double height; } TzSize;
typedef struct TzRect { TzPoint origin; TzSize size; } TzRect;

typedef NS_ENUM(NSInteger, TzMode) {
    TzModeIdle = 0,
    TzModeBusy = 2,
};

@protocol TzDelegate <NSObject>
- (void)thingDidStart:(id)thing;
@optional
- (void)thingDidChange:(id)thing;
@end

NS_SWIFT_UI_ACTOR
@interface TzResponder : NSObject
- (BOOL)becomeFirstResponder;
@end

API_AVAILABLE(macos(13.0))
@interface TzThing : TzResponder <TzDelegate>
- (nullable instancetype)initWithName:(NSString *)name count:(NSInteger)count;
- (NSString *)copyLabel NS_RETURNS_NOT_RETAINED;
- (NSString *)makeLabel NS_RETURNS_RETAINED;
+ (void)runWithBlock:(void (^)(BOOL finished))block API_AVAILABLE(macos(14.0));
- (BOOL)writeTo:(NSString *)path error:(NSError **)error;
- (BOOL)readFrom:(NSString *)path strongError:(NSError * __strong _Nullable * _Nullable)error;
- (void)log:(NSString *)format, ...;
- (TzRect)frame;
- (void)setFrame:(TzRect)frame;
- (void)useCString:(const char *)text;
- (TzMode)mode;
@property (copy) NSString *title;
@property (nullable, weak) id<TzDelegate> delegate;
@end

NS_SWIFT_SENDABLE
@interface TzValue : NSObject
- (NSInteger)integerValue;
@end

@interface TzThing (TzExtras)
- (void)extraWithMode:(TzMode)mode;
@end

FOUNDATION_EXPORT NSString * const TzNotificationName;
FOUNDATION_EXPORT TzRect TzRectMake(double x, double y);
FOUNDATION_EXPORT BOOL TzCheck(id _Nullable object) API_AVAILABLE(macos(15.0));

NS_ASSUME_NONNULL_END
