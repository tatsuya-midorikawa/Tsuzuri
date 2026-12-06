// Drives the presentation of the GPU runtime (M12 Phase 2) against a CAMetalLayer that is in no window, for
// tests/gpu_present.mjs. The runtime (src/runtime/gpu.c, after src/runtime/gpu-vulkan.c for Vulkan) is built with
// TZ_GPU_SURFACE in a translation unit of its own and linked with this host.
//
//   gpu_present_host <backend>     1 WebGPU, 2 Vulkan
//
// The layer counts its drawables and keeps the last one, whose texture the host copies into a shared buffer after each
// present (when the layer allows it: framebufferOnly is NO) and compares with the pixels it gave, 0xAARRGGBB from the
// top left, row by row. Each line of the output is `<check>: ok`, `<check>: FAILED <why>`, or `note: <text>`.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

extern int32_t tsuzuri_gpu_open(int32_t backend, int32_t features);
extern int32_t tsuzuri_gpu_surface_create(int32_t backend, void *layer, int64_t width, int64_t height, int64_t *id);
extern int32_t tsuzuri_gpu_surface_resize(int64_t id, int64_t width, int64_t height);
extern int32_t tsuzuri_gpu_surface_present(int64_t id, const uint32_t *pixels, int64_t count);
extern void tsuzuri_gpu_surface_release(int64_t id);

@interface TZCountingLayer : CAMetalLayer
@property(nonatomic) int drawables;
@property(nonatomic, strong) id<CAMetalDrawable> last;
@end

@implementation TZCountingLayer
- (id<CAMetalDrawable>)nextDrawable {
    id<CAMetalDrawable> drawable = [super nextDrawable];
    if (drawable != nil) {
        self.drawables += 1;
        self.last = drawable;
    }
    return drawable;
}
@end

static int failures = 0;

static void verdict(const char *check, int ok, NSString *why) {
    if (ok) {
        printf("%s: ok\n", check);
    } else {
        printf("%s: FAILED %s\n", check, why.UTF8String);
        failures++;
    }
}

// A layer as a view would hold it: bounds of the surface's size at scale 1. MoltenVK compares the size of the swapchain
// with the bounds times the scale, and reports a present to a layer of other bounds as suboptimal (Unavailable).
static TZCountingLayer *sized_layer(CGFloat width, CGFloat height) {
    TZCountingLayer *layer = [TZCountingLayer layer];
    layer.contentsScale = 1.0;
    layer.frame = CGRectMake(0, 0, width, height);
    return layer;
}

// wgpu-native configures a surface whose usage is RenderAttachment alone as framebufferOnly, whose textures a blit
// cannot read. The host turns that off after the runtime configured the surface: the runtime draws the same way, and
// the drawables it draws into can then be read.
static void make_readable(TZCountingLayer *layer) { layer.framebufferOnly = NO; }

// The pixels of the last drawable, or nil with the reason in `why` when they cannot be read.
static NSData *read_back(TZCountingLayer *layer, NSUInteger width, NSUInteger height, NSString **why) {
    id<CAMetalDrawable> drawable = layer.last;
    if (drawable == nil) {
        *why = @"no drawable";
        return nil;
    }
    if (layer.framebufferOnly) {
        *why = @"the layer is framebufferOnly, so its textures cannot be read";
        return nil;
    }
    id<MTLTexture> texture = drawable.texture;
    if (texture.width != width || texture.height != height || texture.pixelFormat != MTLPixelFormatBGRA8Unorm) {
        *why = [NSString stringWithFormat:@"the drawable is %lux%lu of pixel format %lu", (unsigned long)texture.width,
                                          (unsigned long)texture.height, (unsigned long)texture.pixelFormat];
        return nil;
    }
    id<MTLDevice> device = layer.device;
    id<MTLBuffer> buffer = [device newBufferWithLength:width * height * 4 options:MTLResourceStorageModeShared];
    id<MTLCommandQueue> queue = [device newCommandQueue];
    id<MTLCommandBuffer> commands = [queue commandBuffer];
    id<MTLBlitCommandEncoder> blit = [commands blitCommandEncoder];
    [blit copyFromTexture:texture sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0)
               sourceSize:MTLSizeMake(width, height, 1) toBuffer:buffer destinationOffset:0
      destinationBytesPerRow:width * 4 destinationBytesPerImage:width * height * 4];
    [blit endEncoding];
    [commands commit];
    [commands waitUntilCompleted];
    return [NSData dataWithBytes:buffer.contents length:width * height * 4];
}

static void pattern(uint32_t *pixels, NSUInteger count, uint32_t seed) {
    for (NSUInteger index = 0; index < count; index++) {
        // Distinct bytes in every channel, alpha included, so that a swap of channels, rows or columns shows.
        uint32_t value = (uint32_t)(index * 0x01030507u + seed * 0x11111111u);
        pixels[index] = value;
    }
}

int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc != 2) {
            fprintf(stderr, "usage: gpu_present_host <backend>\n");
            return 2;
        }
        int32_t backend = (int32_t)atoi(argv[1]);
        int32_t opened = tsuzuri_gpu_open(backend, 0);
        if (opened != 0) {
            printf("unavailable: the device of backend %d does not open (status %d)\n", backend, opened);
            return 0;
        }
        TZCountingLayer *layer = sized_layer(4, 2);
        int64_t id = 0;
        int32_t status = tsuzuri_gpu_surface_create(backend, (__bridge void *)layer, 4, 2, &id);
        verdict("create", status == 0 && id > 0, [NSString stringWithFormat:@"status %d, id %lld", status, (long long)id]);
        if (status != 0) return 1;
        printf("note: framebufferOnly after create=%d\n", layer.framebufferOnly);
        make_readable(layer);
        printf("note: framebufferOnly=%d drawableSize=%gx%g pixelFormat=%lu\n", layer.framebufferOnly,
               layer.drawableSize.width, layer.drawableSize.height, (unsigned long)layer.pixelFormat);
        int readable = 1;
        for (uint32_t frame = 0; frame < 3; frame++) {
            uint32_t pixels[8];
            pattern(pixels, 8, frame);
            int before = layer.drawables;
            status = tsuzuri_gpu_surface_present(id, pixels, 8);
            char check[32];
            snprintf(check, sizeof check, "present %u", frame);
            verdict(check, status == 0 && layer.drawables == before + 1,
                    [NSString stringWithFormat:@"status %d, drawables %d -> %d", status, before, layer.drawables]);
            NSString *why = nil;
            NSData *read = readable ? read_back(layer, 4, 2, &why) : nil;
            if (read == nil) {
                if (readable) printf("note: the pixels are not read back: %s\n", why.UTF8String);
                readable = 0;
                continue;
            }
            snprintf(check, sizeof check, "pixels %u", frame);
            verdict(check, memcmp(read.bytes, pixels, sizeof pixels) == 0,
                    [NSString stringWithFormat:@"first texel 0x%08x, expected 0x%08x", ((const uint32_t *)read.bytes)[0], pixels[0]]);
        }
        printf("note: readable=%d\n", readable);
        // A new size: the next present has the new count of pixels, and the old count is a broken contract.
        // A present to bounds that the surface does not match is suboptimal on MoltenVK: Unavailable, which a resize to
        // the new size answers (wgpu-native 29 does not report it).
        layer.frame = CGRectMake(0, 0, 3, 3);
        uint32_t eight[8];
        pattern(eight, 8, 5);
        status = tsuzuri_gpu_surface_present(id, eight, 8);
        verdict("a present to bounds of another size", status == 0 || status == 1, [NSString stringWithFormat:@"status %d", status]);
        printf("note: a present to bounds of another size: status %d\n", status);
        status = tsuzuri_gpu_surface_resize(id, 3, 3);
        verdict("resize", status == 0, [NSString stringWithFormat:@"status %d", status]);
        make_readable(layer);
        uint32_t nine[9];
        pattern(nine, 9, 7);
        status = tsuzuri_gpu_surface_present(id, nine, 9);
        verdict("present after resize", status == 0, [NSString stringWithFormat:@"status %d", status]);
        if (readable) {
            NSString *why = nil;
            NSData *read = read_back(layer, 3, 3, &why);
            verdict("pixels after resize", read != nil && memcmp(read.bytes, nine, sizeof nine) == 0, why ?: @"the pixels differ");
        }
        // A failed resize leaves the surface presenting nothing until a resize succeeds, on both backends.
        status = tsuzuri_gpu_surface_resize(id, 70000, 2);
        verdict("a resize over the limit", status == 3, [NSString stringWithFormat:@"status %d", status]);
        status = tsuzuri_gpu_surface_present(id, nine, 9);
        verdict("no present after a failed resize", status == 1, [NSString stringWithFormat:@"status %d", status]);
        status = tsuzuri_gpu_surface_resize(id, 3, 3);
        int32_t again = status == 0 ? tsuzuri_gpu_surface_present(id, nine, 9) : status;
        verdict("a present after the resize that succeeds", status == 0 && again == 0, [NSString stringWithFormat:@"resize %d, present %d", status, again]);
        status = tsuzuri_gpu_surface_present(id, nine, 8);
        verdict("a count that is not width * height", status == 5, [NSString stringWithFormat:@"status %d", status]);
        status = tsuzuri_gpu_surface_resize(id, 0, 3);
        verdict("a resize below 1", status == 5, [NSString stringWithFormat:@"status %d", status]);
        tsuzuri_gpu_surface_release(id);
        status = tsuzuri_gpu_surface_present(id, nine, 9);
        verdict("a released surface", status == 5, [NSString stringWithFormat:@"status %d", status]);
        // The contract of the layer and of the size, and a backend without surfaces.
        int64_t other = 0;
        status = tsuzuri_gpu_surface_create(backend, (__bridge void *)[CALayer layer], 4, 2, &other);
        verdict("a layer that is not a CAMetalLayer", status == 5 && other == 0, [NSString stringWithFormat:@"status %d", status]);
        status = tsuzuri_gpu_surface_create(backend, (__bridge void *)[NSObject new], 4, 2, &other);
        verdict("an object that is no layer", status == 5 && other == 0, [NSString stringWithFormat:@"status %d", status]);
        status = tsuzuri_gpu_surface_create(backend, (__bridge void *)layer, 0, 2, &other);
        verdict("a size below 1", status == 5 && other == 0, [NSString stringWithFormat:@"status %d", status]);
        status = tsuzuri_gpu_surface_create(backend, (__bridge void *)layer, 70000, 2, &other);
        verdict("a size over the limit", status == 3 && other == 0, [NSString stringWithFormat:@"status %d", status]);
        status = tsuzuri_gpu_surface_create(0, (__bridge void *)layer, 4, 2, &other);
        verdict("the CPU reference", status == 1 && other == 0, [NSString stringWithFormat:@"status %d", status]);
        // The layer is held by the surface: a surface outlives the last reference of the program to its layer.
        int64_t held = 0;
        @autoreleasepool {
            TZCountingLayer *temporary = sized_layer(2, 2);
            status = tsuzuri_gpu_surface_create(backend, (__bridge void *)temporary, 2, 2, &held);
        }
        uint32_t four[4] = {1, 2, 3, 4};
        int32_t presented = status == 0 ? tsuzuri_gpu_surface_present(held, four, 4) : status;
        verdict("the surface holds its layer", status == 0 && presented == 0, [NSString stringWithFormat:@"status %d, present %d", status, presented]);
        if (held) tsuzuri_gpu_surface_release(held);
        printf("summary: %d failed\n", failures);
    }
    return failures == 0 ? 0 : 1;
}
