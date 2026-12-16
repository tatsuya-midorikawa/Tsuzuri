// The GPU runtime of programs that run kernels on a non-CPU backend (F09 Phase 2). `Gpu.request
// Gpu.WebGpu` calls tsuzuri_gpu_open, and `Gpu.map`/`Gpu.init` on that device call
// tsuzuri_gpu_run, which runs the kernel that the compiler embedded for the call site. The
// driver links this file when the program declares them. The program never links a WebGPU
// library: the library is loaded here at run time, so a machine without one only sees status 1
// ("unavailable") from tsuzuri_gpu_open, and `Gpu.request` returns `Result.Error Gpu.Unavailable`.
//
// The ABI (the same for the WASM imports `tsuzuri_gpu.open` and `tsuzuri_gpu.run`):
//   int32_t tsuzuri_gpu_open(int32_t backend, int32_t features);
//   int32_t tsuzuri_gpu_run(int32_t backend, int32_t mode, int32_t flags, int32_t lanes,
//                           const void *wgsl, int32_t wgsl_length,
//                           const void *spirv, int32_t spirv_length,
//                           const void *input, int64_t count, void *output);
//   int32_t tsuzuri_gpu_select(int32_t mode, int32_t lanes, int32_t features,
//                              const void *spirv, int32_t spirv_length,
//                              int32_t weight, int64_t count);      // native only (F09 Phase 3)
// `backend` is the tag of `Gpu.Backend` (1 WebGpu, 2 Vulkan, ...). `features` and the kernel's
// `lanes` are described below. Every function returns a status: 0 success, 1 unavailable (no
// library, host, adapter), 2 unsupported (library version, missing feature, no kernel source for
// the backend), 3 limit exceeded, 4 failed (compilation, validation, out of memory, device lost).
// The buffers belong to the caller and are not kept; a run returns after the result is in
// `output`. The runtime prints one line to stderr before it returns a status of 2 or more from a
// run, and from `open` only when TSUZURI_GPU_DEBUG is set.
//
// Backends: this file holds the WebGPU backend, which loads wgpu-native (a C library that
// implements webgpu.h) with dlopen or LoadLibrary. TSUZURI_WEBGPU_LIBRARY names the library
// file; if it is set, only that file is tried, and an empty value disables the backend. The
// runtime declares the part of the C API it needs itself and checks `wgpuGetVersion`: only
// wgpu-native 29.x is accepted, whose headers this declaration copies (verified with 29.0.1.1).
// The Vulkan backend (backend 2, F09 Phase 3) is the file gpu-vulkan.c, which comes before this one
// in the translation unit of a program that names Vulkan or `Gpu.Auto`.
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
// getenv only reads the variables below; the UCRT declares it deprecated without this (G94).
#if defined(_WIN32) && !defined(_CRT_SECURE_NO_WARNINGS)
#define _CRT_SECURE_NO_WARNINGS
#endif

#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <dlfcn.h>
#include <pthread.h>
#include <time.h>
#endif
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(_WIN32)
#define TZ_GPU_API
#else
#define TZ_GPU_API __attribute__((weak, visibility("hidden")))
#endif

/* The blocking-call hooks (TZ08): os.c, io.c, net.c and gpu.c call them around a call that may wait
 * for the OS, and the scheduler sets them when it starts (tzr_init), so that a tzroutine in such a
 * call lets sysmon give its P away. The parts of the runtime are one translation unit, so the first
 * part that has this block defines them; a program without tzroutines leaves them null. */
#ifndef TSUZURI_BLOCKING_HOOKS_DEFINED
#define TSUZURI_BLOCKING_HOOKS_DEFINED
#if defined(TZ_NO_BLOCKING_HOOKS)
#define TZ_BLOCKING_ENTER() ((void)0)
#define TZ_BLOCKING_EXIT() ((void)0)
#else
#include <stdatomic.h>
/* Windows has no weak data: a selectany definition is shared by the units that define it (the runner of
 * `tsuzuri test` compiles each part of the runtime alone). */
#if defined(_WIN32)
__attribute__((selectany)) void (*_Atomic tsuzuri_blocking_enter_hook)(void) = 0;
__attribute__((selectany)) void (*_Atomic tsuzuri_blocking_exit_hook)(void) = 0;
#else
__attribute__((weak, visibility("hidden"))) void (*_Atomic tsuzuri_blocking_enter_hook)(void);
__attribute__((weak, visibility("hidden"))) void (*_Atomic tsuzuri_blocking_exit_hook)(void);
#endif
#define TZ_BLOCKING_CALL(hook)                                                                   \
    do {                                                                                         \
        void (*tz_blocking_hook)(void) = atomic_load_explicit(&(hook), memory_order_acquire);   \
        if (tz_blocking_hook != 0) tz_blocking_hook();                                          \
    } while (0)
#define TZ_BLOCKING_ENTER() TZ_BLOCKING_CALL(tsuzuri_blocking_enter_hook)
#define TZ_BLOCKING_EXIT() TZ_BLOCKING_CALL(tsuzuri_blocking_exit_hook)
#endif
#endif

enum {
    TZ_GPU_OK = 0,
    TZ_GPU_UNAVAILABLE = 1,
    TZ_GPU_UNSUPPORTED = 2,
    TZ_GPU_LIMIT = 3,
    TZ_GPU_FAILED = 4,
};

// Device features that a program's kernels need (the `features` of open and of a kernel).
#define TZ_GPU_FEATURE_F16 1

// Lane kinds of `lanes`: the input kind in bits 0 to 7, the output kind in bits 8 to 15.
#define TZ_GPU_LANE_32 1
#define TZ_GPU_LANE_F32 2
#define TZ_GPU_LANE_F16 3

#define TZ_GPU_RELAXED 1

// ---- Platform: the library, the lock, and the clock -------------------------------------------

// A library that the user names with TSUZURI_WEBGPU_LIBRARY is loaded as named. The libraries that the runtime tries
// by itself are never looked up by a bare name: on macOS dlopen searches the working directory for one, and the Windows
// search order has the application and the current directory, so a library planted there would run its initializers in
// every program that asks for a WebGPU device. A default is an absolute path in a system location (on Windows, a name
// that is looked up in the system directory only).
#if defined(_WIN32)
#ifndef LOAD_LIBRARY_SEARCH_SYSTEM32
#define LOAD_LIBRARY_SEARCH_SYSTEM32 0x00000800
#endif
typedef HMODULE tz_gpu_library;
static SRWLOCK tz_gpu_lock = SRWLOCK_INIT;
static void tz_gpu_acquire(void) { AcquireSRWLockExclusive(&tz_gpu_lock); }
static void tz_gpu_release(void) { ReleaseSRWLockExclusive(&tz_gpu_lock); }
static tz_gpu_library tz_gpu_open_library(const char *path) { return LoadLibraryA(path); }
static tz_gpu_library tz_gpu_open_default(const char *path) { return LoadLibraryExA(path, NULL, LOAD_LIBRARY_SEARCH_SYSTEM32); }
static void *tz_gpu_symbol(tz_gpu_library library, const char *name) {
    return (void *)GetProcAddress(library, name);
}
static uint64_t tz_gpu_microseconds(void) {
    LARGE_INTEGER counter, frequency;
    QueryPerformanceFrequency(&frequency);
    QueryPerformanceCounter(&counter);
    return (uint64_t)(counter.QuadPart / frequency.QuadPart) * 1000000 + (uint64_t)(counter.QuadPart % frequency.QuadPart) * 1000000 / (uint64_t)frequency.QuadPart;
}
static void tz_gpu_sleep(uint64_t microseconds) { Sleep((DWORD)((microseconds + 999) / 1000)); }
#define TZ_GPU_DEFAULT_LIBRARIES "wgpu_native.dll"
#else
typedef void *tz_gpu_library;
static pthread_mutex_t tz_gpu_lock = PTHREAD_MUTEX_INITIALIZER;
static void tz_gpu_acquire(void) { pthread_mutex_lock(&tz_gpu_lock); }
static void tz_gpu_release(void) { pthread_mutex_unlock(&tz_gpu_lock); }
static tz_gpu_library tz_gpu_open_library(const char *path) { return dlopen(path, RTLD_NOW | RTLD_LOCAL); }
static tz_gpu_library tz_gpu_open_default(const char *path) { return path[0] == '/' ? tz_gpu_open_library(path) : NULL; }
static void *tz_gpu_symbol(tz_gpu_library library, const char *name) { return dlsym(library, name); }
static uint64_t tz_gpu_microseconds(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (uint64_t)now.tv_sec * 1000000 + (uint64_t)now.tv_nsec / 1000;
}
static void tz_gpu_sleep(uint64_t microseconds) {
    struct timespec pause = {(time_t)(microseconds / 1000000), (long)(microseconds % 1000000) * 1000};
    nanosleep(&pause, NULL);
}
#if defined(__APPLE__)
#define TZ_GPU_DEFAULT_LIBRARIES "/opt/homebrew/lib/libwgpu_native.dylib", "/usr/local/lib/libwgpu_native.dylib"
#else
#define TZ_GPU_DEFAULT_LIBRARIES "/usr/local/lib/libwgpu_native.so", "/usr/lib/libwgpu_native.so", "/usr/lib64/libwgpu_native.so", "/usr/lib/x86_64-linux-gnu/libwgpu_native.so", "/usr/lib/aarch64-linux-gnu/libwgpu_native.so"
#endif
#endif
#ifndef TZ_DATA_CONST
#if defined(__APPLE__)
/* GA15: place relocated constant pointer tables in __DATA_CONST,__const so bundled Zig ld protects them too. */
#define TZ_DATA_CONST __attribute__((section("__DATA_CONST,__const")))
#else
#define TZ_DATA_CONST
#endif
#endif
// A build can name its own candidates with TZ_GPU_WGPU_DEFAULTS, a list of string literals (the tests do).
#ifdef TZ_GPU_WGPU_DEFAULTS
static const char *const tz_gpu_default_libraries[] TZ_DATA_CONST = {TZ_GPU_WGPU_DEFAULTS, NULL};
#else
static const char *const tz_gpu_default_libraries[] TZ_DATA_CONST = {TZ_GPU_DEFAULT_LIBRARIES, NULL};
#endif

static int tz_gpu_debug(void) {
    const char *value = getenv("TSUZURI_GPU_DEBUG");
    return value != NULL && value[0] != '\0';
}

static void tz_gpu_report(const char *action, const char *detail) {
    fprintf(stderr, "tsuzuri gpu: %s: %s\n", action, detail);
}

#if defined(__APPLE__)
#ifndef TZ_GPU_BUNDLE_LIBRARY_DEFINED
#define TZ_GPU_BUNDLE_LIBRARY_DEFINED
#include <limits.h>
#include <mach-o/dyld.h>
#include <unistd.h>
/* M12 Phase 1. gpu-vulkan.c and gpu.c both hold this block, and the first of them in the translation unit defines it.
   Writes to `out` the absolute path of the library `name` in Contents/Frameworks of the application bundle that holds
   the executable, and returns 1, when the real path of the executable (realpath resolves symbolic links and relative
   parts) is `<…>.app/Contents/MacOS/<file>`; otherwise, or when a path does not fit, it returns 0. So a candidate is
   always inside the bundle that its developer signed: never the `../Frameworks` of an executable elsewhere, the working
   directory, or a bare name. */
static int tz_gpu_bundle_library(const char *name, char *out, size_t size) {
    char launched[PATH_MAX];
    uint32_t length = (uint32_t)sizeof launched;
    if (_NSGetExecutablePath(launched, &length) != 0) return 0;
    char real[PATH_MAX];
    if (realpath(launched, real) == NULL) return 0;
    char *slash = strrchr(real, '/');
    if (slash == NULL || slash == real) return 0;
    *slash = '\0'; /* drops "/<file>" */
    slash = strrchr(real, '/');
    if (slash == NULL || slash == real || strcmp(slash + 1, "MacOS") != 0) return 0;
    *slash = '\0'; /* drops "/MacOS"; real is now "<…>.app/Contents" */
    slash = strrchr(real, '/');
    if (slash == NULL || strcmp(slash + 1, "Contents") != 0) return 0;
    if (slash - real < 5 || memcmp(slash - 4, ".app", 4) != 0) return 0;
    int written = snprintf(out, size, "%s/Frameworks/%s", real, name);
    return written > 0 && (size_t)written < size;
}
#endif

/* M12 Phase 1: wgpu-native in Contents/Frameworks of the application bundle, tried after TSUZURI_WEBGPU_LIBRARY and
   before the defaults, under their rules (the library that loads ends the search, and one that reports version 0 is
   refused). A file that exists but does not load (the library validation of the hardened runtime refuses a library
   signed by another team, for one) is reported with the reason of dlerror() when TSUZURI_GPU_DEBUG is set; a missing
   file is not reported. */
static tz_gpu_library tz_gpu_open_bundle(void) {
    char path[PATH_MAX];
    if (!tz_gpu_bundle_library("libwgpu_native.dylib", path, sizeof path)) return NULL;
    tz_gpu_library library = tz_gpu_open_library(path);
    if (library == NULL) {
        const char *reason = dlerror();
        if (tz_gpu_debug() && access(path, F_OK) == 0)
            fprintf(stderr, "tsuzuri gpu: webgpu: %s cannot be loaded: %s\n", path, reason != NULL ? reason : "unknown reason");
    }
    return library;
}
#endif

// ---- The part of webgpu.h that the runtime uses (wgpu-native 29) --------------------------------

typedef uint32_t WGPUBool;
typedef uint64_t WGPUFlags;
typedef WGPUFlags WGPUBufferUsage;
typedef WGPUFlags WGPUMapMode;
typedef struct WGPUInstanceImpl *WGPUInstance;
typedef struct WGPUAdapterImpl *WGPUAdapter;
typedef struct WGPUDeviceImpl *WGPUDevice;
typedef struct WGPUQueueImpl *WGPUQueue;
typedef struct WGPUBufferImpl *WGPUBuffer;
typedef struct WGPUShaderModuleImpl *WGPUShaderModule;
typedef struct WGPUComputePipelineImpl *WGPUComputePipeline;
typedef struct WGPUBindGroupLayoutImpl *WGPUBindGroupLayout;
typedef struct WGPUBindGroupImpl *WGPUBindGroup;
typedef struct WGPUCommandEncoderImpl *WGPUCommandEncoder;
typedef struct WGPUCommandBufferImpl *WGPUCommandBuffer;
typedef struct WGPUComputePassEncoderImpl *WGPUComputePassEncoder;
typedef struct WGPUPipelineLayoutImpl *WGPUPipelineLayout;
typedef struct WGPUSurfaceImpl *WGPUSurface;
typedef struct WGPUSamplerImpl *WGPUSampler;
typedef struct WGPUTextureViewImpl *WGPUTextureView;
typedef struct WGPUPassTimestampWrites WGPUPassTimestampWrites;
typedef struct WGPUConstantEntry WGPUConstantEntry;
typedef struct WGPUInstanceLimits WGPUInstanceLimits;

typedef struct WGPUStringView {
    const char *data;
    size_t length;
} WGPUStringView;
typedef struct WGPUChainedStruct {
    struct WGPUChainedStruct *next;
    uint32_t sType;
} WGPUChainedStruct;
typedef struct WGPUFuture {
    uint64_t id;
} WGPUFuture;

#define WGPU_STRLEN SIZE_MAX
#define WGPU_WHOLE_SIZE UINT64_MAX
#define WGPUSType_ShaderSourceWGSL 2u
#define WGPUCallbackMode_AllowProcessEvents 2u
#define WGPUFeatureName_ShaderF16 0x0000000Bu
#define WGPUPowerPreference_HighPerformance 2u
#define WGPURequestAdapterStatus_Success 1u
#define WGPURequestDeviceStatus_Success 1u
#define WGPUMapAsyncStatus_Success 1u
#define WGPUStatus_Success 1u
#define WGPUBufferUsage_MapRead 0x1u
#define WGPUBufferUsage_CopySrc 0x4u
#define WGPUBufferUsage_CopyDst 0x8u
#define WGPUBufferUsage_Uniform 0x40u
#define WGPUBufferUsage_Storage 0x80u
#define WGPUMapMode_Read 0x1u

typedef void (*WGPURequestAdapterCallback)(uint32_t status, WGPUAdapter adapter, WGPUStringView message, void *userdata1, void *userdata2);
typedef void (*WGPURequestDeviceCallback)(uint32_t status, WGPUDevice device, WGPUStringView message, void *userdata1, void *userdata2);
typedef void (*WGPUBufferMapCallback)(uint32_t status, WGPUStringView message, void *userdata1, void *userdata2);
typedef void (*WGPUDeviceLostCallback)(const WGPUDevice *device, uint32_t reason, WGPUStringView message, void *userdata1, void *userdata2);
typedef void (*WGPUUncapturedErrorCallback)(const WGPUDevice *device, uint32_t type, WGPUStringView message, void *userdata1, void *userdata2);

typedef struct WGPURequestAdapterCallbackInfo {
    WGPUChainedStruct *nextInChain;
    uint32_t mode;
    WGPURequestAdapterCallback callback;
    void *userdata1;
    void *userdata2;
} WGPURequestAdapterCallbackInfo;
typedef struct WGPURequestDeviceCallbackInfo {
    WGPUChainedStruct *nextInChain;
    uint32_t mode;
    WGPURequestDeviceCallback callback;
    void *userdata1;
    void *userdata2;
} WGPURequestDeviceCallbackInfo;
typedef struct WGPUBufferMapCallbackInfo {
    WGPUChainedStruct *nextInChain;
    uint32_t mode;
    WGPUBufferMapCallback callback;
    void *userdata1;
    void *userdata2;
} WGPUBufferMapCallbackInfo;
typedef struct WGPUDeviceLostCallbackInfo {
    WGPUChainedStruct *nextInChain;
    uint32_t mode;
    WGPUDeviceLostCallback callback;
    void *userdata1;
    void *userdata2;
} WGPUDeviceLostCallbackInfo;
typedef struct WGPUUncapturedErrorCallbackInfo {
    WGPUChainedStruct *nextInChain;
    WGPUUncapturedErrorCallback callback;
    void *userdata1;
    void *userdata2;
} WGPUUncapturedErrorCallbackInfo;

typedef struct WGPUInstanceDescriptor {
    WGPUChainedStruct *nextInChain;
    size_t requiredFeatureCount;
    const uint32_t *requiredFeatures;
    const WGPUInstanceLimits *requiredLimits;
} WGPUInstanceDescriptor;
typedef struct WGPURequestAdapterOptions {
    WGPUChainedStruct *nextInChain;
    uint32_t featureLevel;
    uint32_t powerPreference;
    WGPUBool forceFallbackAdapter;
    uint32_t backendType;
    WGPUSurface compatibleSurface;
} WGPURequestAdapterOptions;
typedef struct WGPUQueueDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
} WGPUQueueDescriptor;
typedef struct WGPULimits {
    WGPUChainedStruct *nextInChain;
    uint32_t maxTextureDimension1D;
    uint32_t maxTextureDimension2D;
    uint32_t maxTextureDimension3D;
    uint32_t maxTextureArrayLayers;
    uint32_t maxBindGroups;
    uint32_t maxBindGroupsPlusVertexBuffers;
    uint32_t maxBindingsPerBindGroup;
    uint32_t maxDynamicUniformBuffersPerPipelineLayout;
    uint32_t maxDynamicStorageBuffersPerPipelineLayout;
    uint32_t maxSampledTexturesPerShaderStage;
    uint32_t maxSamplersPerShaderStage;
    uint32_t maxStorageBuffersPerShaderStage;
    uint32_t maxStorageTexturesPerShaderStage;
    uint32_t maxUniformBuffersPerShaderStage;
    uint64_t maxUniformBufferBindingSize;
    uint64_t maxStorageBufferBindingSize;
    uint32_t minUniformBufferOffsetAlignment;
    uint32_t minStorageBufferOffsetAlignment;
    uint32_t maxVertexBuffers;
    uint64_t maxBufferSize;
    uint32_t maxVertexAttributes;
    uint32_t maxVertexBufferArrayStride;
    uint32_t maxInterStageShaderVariables;
    uint32_t maxColorAttachments;
    uint32_t maxColorAttachmentBytesPerSample;
    uint32_t maxComputeWorkgroupStorageSize;
    uint32_t maxComputeInvocationsPerWorkgroup;
    uint32_t maxComputeWorkgroupSizeX;
    uint32_t maxComputeWorkgroupSizeY;
    uint32_t maxComputeWorkgroupSizeZ;
    uint32_t maxComputeWorkgroupsPerDimension;
    uint32_t maxImmediateSize;
} WGPULimits;
typedef struct WGPUDeviceDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
    size_t requiredFeatureCount;
    const uint32_t *requiredFeatures;
    const WGPULimits *requiredLimits;
    WGPUQueueDescriptor defaultQueue;
    WGPUDeviceLostCallbackInfo deviceLostCallbackInfo;
    WGPUUncapturedErrorCallbackInfo uncapturedErrorCallbackInfo;
} WGPUDeviceDescriptor;
typedef struct WGPUShaderModuleDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
} WGPUShaderModuleDescriptor;
typedef struct WGPUShaderSourceWGSL {
    WGPUChainedStruct chain;
    WGPUStringView code;
} WGPUShaderSourceWGSL;
typedef struct WGPUComputeState {
    WGPUChainedStruct *nextInChain;
    WGPUShaderModule module;
    WGPUStringView entryPoint;
    size_t constantCount;
    const WGPUConstantEntry *constants;
} WGPUComputeState;
typedef struct WGPUComputePipelineDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
    WGPUPipelineLayout layout;
    WGPUComputeState compute;
} WGPUComputePipelineDescriptor;
typedef struct WGPUBufferDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
    WGPUBufferUsage usage;
    uint64_t size;
    WGPUBool mappedAtCreation;
} WGPUBufferDescriptor;
typedef struct WGPUBindGroupEntry {
    WGPUChainedStruct *nextInChain;
    uint32_t binding;
    WGPUBuffer buffer;
    uint64_t offset;
    uint64_t size;
    WGPUSampler sampler;
    WGPUTextureView textureView;
} WGPUBindGroupEntry;
typedef struct WGPUBindGroupDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
    WGPUBindGroupLayout layout;
    size_t entryCount;
    const WGPUBindGroupEntry *entries;
} WGPUBindGroupDescriptor;
typedef struct WGPUCommandEncoderDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
} WGPUCommandEncoderDescriptor;
typedef struct WGPUComputePassDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
    const WGPUPassTimestampWrites *timestampWrites;
} WGPUComputePassDescriptor;
typedef struct WGPUCommandBufferDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
} WGPUCommandBufferDescriptor;

// The functions, loaded by name. The names and signatures are those of webgpu.h and wgpu.h.
struct tz_wgpu_api {
    uint32_t (*get_version)(void);
    WGPUInstance (*create_instance)(const WGPUInstanceDescriptor *);
    void (*instance_release)(WGPUInstance);
    void (*instance_process_events)(WGPUInstance);
    WGPUFuture (*instance_request_adapter)(WGPUInstance, const WGPURequestAdapterOptions *, WGPURequestAdapterCallbackInfo);
    uint32_t (*adapter_get_limits)(WGPUAdapter, WGPULimits *);
    WGPUBool (*adapter_has_feature)(WGPUAdapter, uint32_t);
    WGPUFuture (*adapter_request_device)(WGPUAdapter, const WGPUDeviceDescriptor *, WGPURequestDeviceCallbackInfo);
    void (*adapter_release)(WGPUAdapter);
    WGPUQueue (*device_get_queue)(WGPUDevice);
    uint32_t (*device_get_limits)(WGPUDevice, WGPULimits *);
    WGPUShaderModule (*device_create_shader_module)(WGPUDevice, const WGPUShaderModuleDescriptor *);
    WGPUComputePipeline (*device_create_compute_pipeline)(WGPUDevice, const WGPUComputePipelineDescriptor *);
    WGPUBuffer (*device_create_buffer)(WGPUDevice, const WGPUBufferDescriptor *);
    WGPUBindGroup (*device_create_bind_group)(WGPUDevice, const WGPUBindGroupDescriptor *);
    WGPUCommandEncoder (*device_create_command_encoder)(WGPUDevice, const WGPUCommandEncoderDescriptor *);
    WGPUBool (*device_poll)(WGPUDevice, WGPUBool, const uint64_t *);
    void (*device_release)(WGPUDevice);
    WGPUBindGroupLayout (*pipeline_get_bind_group_layout)(WGPUComputePipeline, uint32_t);
    void (*pipeline_release)(WGPUComputePipeline);
    void (*shader_module_release)(WGPUShaderModule);
    void (*bind_group_layout_release)(WGPUBindGroupLayout);
    void (*bind_group_release)(WGPUBindGroup);
    WGPUComputePassEncoder (*encoder_begin_compute_pass)(WGPUCommandEncoder, const WGPUComputePassDescriptor *);
    void (*encoder_copy_buffer_to_buffer)(WGPUCommandEncoder, WGPUBuffer, uint64_t, WGPUBuffer, uint64_t, uint64_t);
    WGPUCommandBuffer (*encoder_finish)(WGPUCommandEncoder, const WGPUCommandBufferDescriptor *);
    void (*encoder_release)(WGPUCommandEncoder);
    void (*pass_set_pipeline)(WGPUComputePassEncoder, WGPUComputePipeline);
    void (*pass_set_bind_group)(WGPUComputePassEncoder, uint32_t, WGPUBindGroup, size_t, const uint32_t *);
    void (*pass_dispatch)(WGPUComputePassEncoder, uint32_t, uint32_t, uint32_t);
    void (*pass_end)(WGPUComputePassEncoder);
    void (*pass_release)(WGPUComputePassEncoder);
    void (*command_buffer_release)(WGPUCommandBuffer);
    void (*queue_submit)(WGPUQueue, size_t, const WGPUCommandBuffer *);
    void (*queue_write_buffer)(WGPUQueue, WGPUBuffer, uint64_t, const void *, size_t);
    void (*queue_release)(WGPUQueue);
    WGPUFuture (*buffer_map_async)(WGPUBuffer, WGPUMapMode, size_t, size_t, WGPUBufferMapCallbackInfo);
    const void *(*buffer_get_const_mapped_range)(WGPUBuffer, size_t, size_t);
    void (*buffer_unmap)(WGPUBuffer);
    void (*buffer_destroy)(WGPUBuffer);
    void (*buffer_release)(WGPUBuffer);
};

#define TZ_GPU_SYMBOLS(X) \
    X(get_version, "wgpuGetVersion") \
    X(create_instance, "wgpuCreateInstance") \
    X(instance_release, "wgpuInstanceRelease") \
    X(instance_process_events, "wgpuInstanceProcessEvents") \
    X(instance_request_adapter, "wgpuInstanceRequestAdapter") \
    X(adapter_get_limits, "wgpuAdapterGetLimits") \
    X(adapter_has_feature, "wgpuAdapterHasFeature") \
    X(adapter_request_device, "wgpuAdapterRequestDevice") \
    X(adapter_release, "wgpuAdapterRelease") \
    X(device_get_queue, "wgpuDeviceGetQueue") \
    X(device_get_limits, "wgpuDeviceGetLimits") \
    X(device_create_shader_module, "wgpuDeviceCreateShaderModule") \
    X(device_create_compute_pipeline, "wgpuDeviceCreateComputePipeline") \
    X(device_create_buffer, "wgpuDeviceCreateBuffer") \
    X(device_create_bind_group, "wgpuDeviceCreateBindGroup") \
    X(device_create_command_encoder, "wgpuDeviceCreateCommandEncoder") \
    X(device_poll, "wgpuDevicePoll") \
    X(device_release, "wgpuDeviceRelease") \
    X(pipeline_get_bind_group_layout, "wgpuComputePipelineGetBindGroupLayout") \
    X(pipeline_release, "wgpuComputePipelineRelease") \
    X(shader_module_release, "wgpuShaderModuleRelease") \
    X(bind_group_layout_release, "wgpuBindGroupLayoutRelease") \
    X(bind_group_release, "wgpuBindGroupRelease") \
    X(encoder_begin_compute_pass, "wgpuCommandEncoderBeginComputePass") \
    X(encoder_copy_buffer_to_buffer, "wgpuCommandEncoderCopyBufferToBuffer") \
    X(encoder_finish, "wgpuCommandEncoderFinish") \
    X(encoder_release, "wgpuCommandEncoderRelease") \
    X(pass_set_pipeline, "wgpuComputePassEncoderSetPipeline") \
    X(pass_set_bind_group, "wgpuComputePassEncoderSetBindGroup") \
    X(pass_dispatch, "wgpuComputePassEncoderDispatchWorkgroups") \
    X(pass_end, "wgpuComputePassEncoderEnd") \
    X(pass_release, "wgpuComputePassEncoderRelease") \
    X(command_buffer_release, "wgpuCommandBufferRelease") \
    X(queue_submit, "wgpuQueueSubmit") \
    X(queue_write_buffer, "wgpuQueueWriteBuffer") \
    X(queue_release, "wgpuQueueRelease") \
    X(buffer_map_async, "wgpuBufferMapAsync") \
    X(buffer_get_const_mapped_range, "wgpuBufferGetConstMappedRange") \
    X(buffer_unmap, "wgpuBufferUnmap") \
    X(buffer_destroy, "wgpuBufferDestroy") \
    X(buffer_release, "wgpuBufferRelease")

// ---- The WebGPU backend --------------------------------------------------------------------------

#define TZ_WGPU_MAJOR 29
#define TZ_WGPU_GROUP 256u
#define TZ_GPU_FLAG_MATMUL_WGSL_BLOCK64 4
// A device that does not answer within this time is given up on, so a lost device never hangs the program. The tests
// build the runtime with a shorter time.
#ifndef TZ_WGPU_TIMEOUT_MS
#define TZ_WGPU_TIMEOUT_MS 60000
#endif
// A wait polls without sleeping for this long (a small kernel is done sooner), then sleeps between polls.
#ifndef TZ_WGPU_SPIN_US
#define TZ_WGPU_SPIN_US 5000
#endif

struct tz_wgpu_program {
    const void *source;
    int32_t length;
    WGPUShaderModule module;
    WGPUComputePipeline pipeline[5];
    int ready;
};

struct tz_wgpu_state {
    int attempted;
    int status;
    tz_gpu_library library;
    struct tz_wgpu_api api;
    WGPUInstance instance;
    WGPUAdapter adapter;
    WGPUDevice device;
    WGPUQueue queue;
    int32_t features;
    // The limits of the opened device, which are the default limits (the device is created without required limits),
    // not those of the adapter: a dispatch or a binding over them is a validation error that wgpu-native turns into
    // a panic.
    uint64_t max_buffer;
    uint32_t max_groups;
    uint32_t max_workgroup_y;
    uint32_t max_workgroup_storage;
    char message[512];
    // An error was reported since the call began (a validation error, an out-of-memory, a lost device).
    int failed;
    // The device was lost, or a wait ran out of time and the device is not trusted to answer again: later runs fail at once.
    int lost;
    int hung;
    struct tz_wgpu_program *programs;
    size_t program_count, program_capacity;
};
static struct tz_wgpu_state tz_wgpu;

static void tz_wgpu_note(const char *message, size_t length) {
    if (tz_wgpu.message[0] != '\0') return;
    if (length >= sizeof tz_wgpu.message) length = sizeof tz_wgpu.message - 1;
    memcpy(tz_wgpu.message, message, length);
    tz_wgpu.message[length] = '\0';
    tz_wgpu.failed = 1;
}

static void tz_wgpu_uncaptured(const WGPUDevice *device, uint32_t type, WGPUStringView message, void *userdata1, void *userdata2) {
    (void)device; (void)type; (void)userdata1; (void)userdata2;
    tz_wgpu_note(message.data ? message.data : "unknown error", message.data ? message.length : 13);
}

static void tz_wgpu_lost(const WGPUDevice *device, uint32_t reason, WGPUStringView message, void *userdata1, void *userdata2) {
    (void)device; (void)userdata1; (void)userdata2;
    // Destroying the device at exit reports reason 2 (destroyed); a lost device is the failure.
    if (reason == 2) return;
    tz_wgpu.lost = 1;
    tz_wgpu_note(message.data ? message.data : "device lost", message.data ? message.length : 11);
}

// The one wait that is outstanding (the lock allows one call at a time). The callback of a request or a map that was
// given up on after the timeout stays registered and can run during a later call, so its state is static, not a
// local of the call that is gone, and each wait has a generation: a callback of an older generation touches nothing.
struct tz_wgpu_wait {
    uint64_t generation;
    int done;
    uint32_t status;
    void *object;
};
static struct tz_wgpu_wait tz_wgpu_slot;
static uint64_t tz_wgpu_generation;

// Starts a wait and returns its generation, which goes to the callback as `userdata2`.
static void *tz_wgpu_begin(void) {
    memset(&tz_wgpu_slot, 0, sizeof tz_wgpu_slot);
    tz_wgpu_slot.generation = ++tz_wgpu_generation;
    return (void *)(uintptr_t)tz_wgpu_slot.generation;
}

static int tz_wgpu_current(void *userdata2) {
    return (uintptr_t)userdata2 == (uintptr_t)tz_wgpu_slot.generation;
}

static void tz_wgpu_adapter_done(uint32_t status, WGPUAdapter adapter, WGPUStringView message, void *userdata1, void *userdata2) {
    (void)message; (void)userdata1;
    if (!tz_wgpu_current(userdata2)) {
        if (adapter) tz_wgpu.api.adapter_release(adapter);
        return;
    }
    tz_wgpu_slot.status = status;
    tz_wgpu_slot.object = adapter;
    tz_wgpu_slot.done = 1;
}

static void tz_wgpu_device_done(uint32_t status, WGPUDevice device, WGPUStringView message, void *userdata1, void *userdata2) {
    (void)userdata1;
    if (!tz_wgpu_current(userdata2)) {
        if (device) tz_wgpu.api.device_release(device);
        return;
    }
    tz_wgpu_slot.status = status;
    tz_wgpu_slot.object = device;
    tz_wgpu_slot.done = 1;
    if (status != WGPURequestDeviceStatus_Success && message.data) tz_wgpu_note(message.data, message.length);
}

static void tz_wgpu_map_done(uint32_t status, WGPUStringView message, void *userdata1, void *userdata2) {
    (void)userdata1;
    if (!tz_wgpu_current(userdata2)) return;
    tz_wgpu_slot.status = status;
    tz_wgpu_slot.done = 1;
    if (status != WGPUMapAsyncStatus_Success && message.data) tz_wgpu_note(message.data, message.length);
}

// Processes events until the callback of the current wait ran. `poll_device` also drives the queue, which completes
// buffer maps. The poll never blocks, because a blocking poll cannot be given up on: for the first TZ_WGPU_SPIN_US the
// wait polls back to back (on wgpu-native 29 with Metal, a blocking poll added about 1.2 ms to a call of 0.35 ms, which
// is measured), then it sleeps between polls, so a long kernel does not keep a core busy. Gives up after a minute, so a
// lost device never hangs the program.
static int tz_wgpu_await(int poll_device) {
    uint64_t start = tz_gpu_microseconds();
    while (!tz_wgpu_slot.done) {
        tz_wgpu.api.instance_process_events(tz_wgpu.instance);
        if (tz_wgpu_slot.done) break;
        uint64_t elapsed = tz_gpu_microseconds() - start;
        if (poll_device && tz_wgpu.device) tz_wgpu.api.device_poll(tz_wgpu.device, 0, NULL);
        if (elapsed > (uint64_t)TZ_WGPU_TIMEOUT_MS * 1000) {
            // The request or the map is given up on, but its callback stays registered: from now on it is a late one.
            tz_wgpu_slot.generation = 0;
            // A readback that never completes means that the device does not answer.
            if (poll_device) tz_wgpu.hung = 1;
            return 0;
        }
        if (elapsed >= TZ_WGPU_SPIN_US) tz_gpu_sleep(elapsed < 50000 ? 100 : 1000);
    }
    return 1;
}

#if defined(TZ_GPU_SURFACE) && defined(__APPLE__)
// M12 Phase 2: the surfaces of the program, which go before the device (defined with them at the end of this file).
static void tz_wgpu_surfaces_close(void);
#endif

static void tz_wgpu_close(void) {
    struct tz_wgpu_api *api = &tz_wgpu.api;
    // Releasing a device that stopped answering can wait for it: leave it to the end of the process.
    if (tz_wgpu.hung) return;
#if defined(TZ_GPU_SURFACE) && defined(__APPLE__)
    tz_wgpu_surfaces_close();
#endif
    for (size_t index = 0; index < tz_wgpu.program_count; index++) {
        struct tz_wgpu_program *program = &tz_wgpu.programs[index];
        for (int mode = 0; mode < 5; mode++)
            if (program->pipeline[mode]) api->pipeline_release(program->pipeline[mode]);
        if (program->module) api->shader_module_release(program->module);
    }
    free(tz_wgpu.programs);
    tz_wgpu.programs = NULL;
    tz_wgpu.program_count = tz_wgpu.program_capacity = 0;
    if (tz_wgpu.queue) api->queue_release(tz_wgpu.queue);
    if (tz_wgpu.device) api->device_release(tz_wgpu.device);
    if (tz_wgpu.adapter) api->adapter_release(tz_wgpu.adapter);
    if (tz_wgpu.instance) api->instance_release(tz_wgpu.instance);
    tz_wgpu.queue = NULL;
    tz_wgpu.device = NULL;
    tz_wgpu.adapter = NULL;
    tz_wgpu.instance = NULL;
}

static int tz_wgpu_load(void) {
    const char *requested = getenv("TSUZURI_WEBGPU_LIBRARY");
    tz_gpu_library library = NULL;
    if (requested != NULL) {
        if (requested[0] == '\0') {
            if (tz_gpu_debug()) tz_gpu_report("webgpu", "TSUZURI_WEBGPU_LIBRARY is empty; the backend is disabled");
            return TZ_GPU_UNAVAILABLE;
        }
        library = tz_gpu_open_library(requested);
    } else {
#if defined(__APPLE__)
        library = tz_gpu_open_bundle();
#endif
        for (const char *const *name = tz_gpu_default_libraries; *name && !library; name++) library = tz_gpu_open_default(*name);
    }
    if (!library) {
        if (tz_gpu_debug()) tz_gpu_report("webgpu", "no WebGPU library (wgpu-native) could be loaded; set TSUZURI_WEBGPU_LIBRARY");
        return TZ_GPU_UNAVAILABLE;
    }
    tz_wgpu.library = library;
    void *version = tz_gpu_symbol(library, "wgpuGetVersion");
    if (!version) {
        if (tz_gpu_debug()) tz_gpu_report("webgpu", "the library has no wgpuGetVersion; only wgpu-native 29 is supported");
        return TZ_GPU_UNSUPPORTED;
    }
    tz_wgpu.api.get_version = (uint32_t (*)(void))version;
    // A release reports major<<24 | minor<<16 | patch<<8 | build. A build from source (Homebrew's, for
    // one) reports 0, which the runtime accepts only for a library that TSUZURI_WEBGPU_LIBRARY names:
    // the user then vouches that it is wgpu-native 29.
    uint32_t number = tz_wgpu.api.get_version();
    if (number == 0 ? requested == NULL : (number >> 24) != TZ_WGPU_MAJOR) {
        if (tz_gpu_debug()) {
            if (number == 0) tz_gpu_report("webgpu", "the library reports no version; set TSUZURI_WEBGPU_LIBRARY to use a build of wgpu-native 29");
            else fprintf(stderr, "tsuzuri gpu: webgpu: wgpu-native %u.%u.%u.%u is not supported; the runtime needs major version %d\n", number >> 24, (number >> 16) & 255, (number >> 8) & 255, number & 255, TZ_WGPU_MAJOR);
        }
        return TZ_GPU_UNSUPPORTED;
    }
#define TZ_LOAD(field, name) \
    if (strcmp(#field, "get_version") != 0) { \
        void *symbol = tz_gpu_symbol(library, name); \
        if (!symbol) { \
            if (tz_gpu_debug()) tz_gpu_report("webgpu", "the library lacks " name); \
            return TZ_GPU_UNSUPPORTED; \
        } \
        memcpy(&tz_wgpu.api.field, &symbol, sizeof symbol); \
    }
    TZ_GPU_SYMBOLS(TZ_LOAD)
#undef TZ_LOAD
    return TZ_GPU_OK;
}

static int tz_wgpu_create(int32_t features) {
    struct tz_wgpu_api *api = &tz_wgpu.api;
    tz_wgpu.instance = api->create_instance(NULL);
    if (!tz_wgpu.instance) return TZ_GPU_UNAVAILABLE;
    WGPURequestAdapterOptions options;
    memset(&options, 0, sizeof options);
    options.powerPreference = WGPUPowerPreference_HighPerformance;
    WGPURequestAdapterCallbackInfo adapter_info = {NULL, WGPUCallbackMode_AllowProcessEvents, tz_wgpu_adapter_done, NULL, tz_wgpu_begin()};
    api->instance_request_adapter(tz_wgpu.instance, &options, adapter_info);
    if (!tz_wgpu_await(0) || tz_wgpu_slot.status != WGPURequestAdapterStatus_Success || !tz_wgpu_slot.object) {
        if (tz_gpu_debug()) tz_gpu_report("webgpu", "no adapter");
        return TZ_GPU_UNAVAILABLE;
    }
    tz_wgpu.adapter = tz_wgpu_slot.object;
    WGPULimits limits;
    memset(&limits, 0, sizeof limits);
    if (api->adapter_get_limits(tz_wgpu.adapter, &limits) != WGPUStatus_Success || limits.maxComputeInvocationsPerWorkgroup < TZ_WGPU_GROUP || limits.maxComputeWorkgroupSizeX < TZ_WGPU_GROUP) {
        if (tz_gpu_debug()) tz_gpu_report("webgpu", "the adapter does not support workgroups of 256 invocations");
        return TZ_GPU_UNSUPPORTED;
    }
    uint32_t required[1];
    size_t required_count = 0;
    if (features & TZ_GPU_FEATURE_F16) {
        if (!api->adapter_has_feature(tz_wgpu.adapter, WGPUFeatureName_ShaderF16)) {
            if (tz_gpu_debug()) tz_gpu_report("webgpu", "the adapter lacks shader-f16, which the program's kernels need");
            return TZ_GPU_UNSUPPORTED;
        }
        required[required_count++] = WGPUFeatureName_ShaderF16;
    }
    WGPUDeviceDescriptor description;
    memset(&description, 0, sizeof description);
    description.requiredFeatureCount = required_count;
    description.requiredFeatures = required_count ? required : NULL;
    description.deviceLostCallbackInfo.mode = WGPUCallbackMode_AllowProcessEvents;
    description.deviceLostCallbackInfo.callback = tz_wgpu_lost;
    description.uncapturedErrorCallbackInfo.callback = tz_wgpu_uncaptured;
    WGPURequestDeviceCallbackInfo device_info = {NULL, WGPUCallbackMode_AllowProcessEvents, tz_wgpu_device_done, NULL, tz_wgpu_begin()};
    api->adapter_request_device(tz_wgpu.adapter, &description, device_info);
    if (!tz_wgpu_await(0) || tz_wgpu_slot.status != WGPURequestDeviceStatus_Success || !tz_wgpu_slot.object) {
        if (tz_gpu_debug()) tz_gpu_report("webgpu", tz_wgpu.message[0] ? tz_wgpu.message : "no device");
        return TZ_GPU_UNAVAILABLE;
    }
    tz_wgpu.device = tz_wgpu_slot.object;
    tz_wgpu.queue = api->device_get_queue(tz_wgpu.device);
    // The device has the default limits, whatever the adapter offers, so the limits of a run come from the device.
    WGPULimits device_limits;
    memset(&device_limits, 0, sizeof device_limits);
    if (!tz_wgpu.queue || api->device_get_limits(tz_wgpu.device, &device_limits) != WGPUStatus_Success || device_limits.maxComputeInvocationsPerWorkgroup < TZ_WGPU_GROUP || device_limits.maxComputeWorkgroupSizeX < TZ_WGPU_GROUP) {
        if (tz_gpu_debug()) tz_gpu_report("webgpu", "the device has no queue or does not report workgroups of 256 invocations");
        return TZ_GPU_UNSUPPORTED;
    }
    tz_wgpu.features = features;
    tz_wgpu.max_buffer = device_limits.maxStorageBufferBindingSize < device_limits.maxBufferSize ? device_limits.maxStorageBufferBindingSize : device_limits.maxBufferSize;
    tz_wgpu.max_groups = device_limits.maxComputeWorkgroupsPerDimension;
    tz_wgpu.max_workgroup_y = device_limits.maxComputeWorkgroupSizeY;
    tz_wgpu.max_workgroup_storage = device_limits.maxComputeWorkgroupStorageSize;
    return TZ_GPU_OK;
}

static int tz_wgpu_open(int32_t features) {
    if (tz_wgpu.attempted) {
        if (tz_wgpu.status != TZ_GPU_OK) return tz_wgpu.status;
        if ((features & ~tz_wgpu.features) != 0) {
            if (tz_gpu_debug()) tz_gpu_report("webgpu", "the device was opened without a feature that the program's kernels need");
            return TZ_GPU_UNSUPPORTED;
        }
        return TZ_GPU_OK;
    }
    tz_wgpu.attempted = 1;
    tz_wgpu.status = tz_wgpu_load();
    if (tz_wgpu.status == TZ_GPU_OK) tz_wgpu.status = tz_wgpu_create(features);
    if (tz_wgpu.status != TZ_GPU_OK) {
        tz_wgpu_close();
    } else {
        atexit(tz_wgpu_close);
    }
    return tz_wgpu.status;
}

static size_t tz_gpu_lane_bytes(int kind) {
    if (kind == TZ_GPU_LANE_F16) return 2;
    if (kind == 1 || kind == 2) return 4;
    return 0;
}

// A program is a shader module with its two entry points; one per distinct kernel source.
static struct tz_wgpu_program *tz_wgpu_program(const void *source, int32_t length) {
    for (size_t index = 0; index < tz_wgpu.program_count; index++) {
        struct tz_wgpu_program *program = &tz_wgpu.programs[index];
        if (program->source == source && program->length == length) return program;
    }
    if (tz_wgpu.program_count == tz_wgpu.program_capacity) {
        size_t capacity = tz_wgpu.program_capacity ? tz_wgpu.program_capacity * 2 : 8;
        struct tz_wgpu_program *grown = realloc(tz_wgpu.programs, capacity * sizeof *grown);
        if (!grown) return NULL;
        tz_wgpu.programs = grown;
        tz_wgpu.program_capacity = capacity;
    }
    struct tz_wgpu_program *program = &tz_wgpu.programs[tz_wgpu.program_count++];
    memset(program, 0, sizeof *program);
    program->source = source;
    program->length = length;
    return program;
}

// A shader module or a pipeline that failed is released and never kept: wgpu-native hands out an invalid object after an
// error, and a later call that found it in the program would submit it, which panics inside the library.
static WGPUComputePipeline tz_wgpu_pipeline(struct tz_wgpu_program *program, int mode) {
    struct tz_wgpu_api *api = &tz_wgpu.api;
    if (!program->module) {
        WGPUShaderSourceWGSL wgsl;
        memset(&wgsl, 0, sizeof wgsl);
        wgsl.chain.sType = WGPUSType_ShaderSourceWGSL;
        wgsl.code.data = program->source;
        wgsl.code.length = (size_t)program->length;
        WGPUShaderModuleDescriptor description;
        memset(&description, 0, sizeof description);
        description.nextInChain = &wgsl.chain;
        WGPUShaderModule module = api->device_create_shader_module(tz_wgpu.device, &description);
        if (!module || tz_wgpu.failed) {
            if (module) api->shader_module_release(module);
            return NULL;
        }
        program->module = module;
    }
    if (!program->pipeline[mode]) {
        /* GA15: 2D char array avoids pointer relocations (__TEXT,__const on every linker). */
        static const char entries[5][12] = {
            "map_main", "init_main", "map2_main", "reduce_main", "matmul_main"
        };
        WGPUComputePipelineDescriptor description;
        memset(&description, 0, sizeof description);
        description.compute.module = program->module;
        description.compute.entryPoint.data = entries[mode];
        description.compute.entryPoint.length = WGPU_STRLEN;
        WGPUComputePipeline pipeline = api->device_create_compute_pipeline(tz_wgpu.device, &description);
        if (!pipeline || tz_wgpu.failed) {
            if (pipeline) api->pipeline_release(pipeline);
            return NULL;
        }
        program->pipeline[mode] = pipeline;
    }
    return program->pipeline[mode];
}

static WGPUBuffer tz_wgpu_buffer(uint64_t size, WGPUBufferUsage usage) {
    WGPUBufferDescriptor description;
    memset(&description, 0, sizeof description);
    description.usage = usage;
    description.size = size;
    return tz_wgpu.api.device_create_buffer(tz_wgpu.device, &description);
}

// Writes bytes to a buffer whose size is rounded up to a multiple of 4, as WebGPU requires.
static void tz_wgpu_write(WGPUBuffer buffer, const void *data, size_t bytes) {
    size_t whole = bytes & ~(size_t)3;
    if (whole) tz_wgpu.api.queue_write_buffer(tz_wgpu.queue, buffer, 0, data, whole);
    if (bytes != whole) {
        unsigned char tail[4] = {0, 0, 0, 0};
        memcpy(tail, (const unsigned char *)data + whole, bytes - whole);
        tz_wgpu.api.queue_write_buffer(tz_wgpu.queue, buffer, whole, tail, 4);
    }
}

static int tz_wgpu_run(int32_t mode, int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length, const void *input, int64_t count, void *output) {
    struct tz_wgpu_api *api = &tz_wgpu.api;
    (void)flags;
    if (!tz_wgpu.device) {
        tz_gpu_report("webgpu", "no device is open; a WebGPU device comes from Gpu.request Gpu.WebGpu");
        return TZ_GPU_UNAVAILABLE;
    }
    if (!wgsl || wgsl_length <= 0) {
        tz_gpu_report("webgpu", "this call has no WGSL kernel: a strict Gpu.map or Gpu.init runs on a WebGPU device only with i32 or i32u lanes; use Gpu.map_relaxed or Gpu.init_relaxed for f32 or f16");
        return TZ_GPU_UNSUPPORTED;
    }
    if (count == 0) return TZ_GPU_OK;
    if (tz_gpu_debug()) fprintf(stderr, "tsuzuri gpu: webgpu: %s %lld lanes, kinds 0x%04x\n", mode ? "init" : "map", (long long)count, (unsigned)lanes);
    // A loss that happened since the last call arrives with the events. A device that was lost, or that did not answer
    // in time, is not asked again: every later run fails at once with the reason.
    api->instance_process_events(tz_wgpu.instance);
    if (tz_wgpu.lost || tz_wgpu.hung) {
        tz_gpu_report("webgpu: run", tz_wgpu.lost && tz_wgpu.message[0] ? tz_wgpu.message : "the device did not answer in time; it is not used again");
        return TZ_GPU_FAILED;
    }
    // The sizes are computed in 64 bits, so no count wraps a 32-bit size_t.
    uint64_t input_bytes = (uint64_t)count * tz_gpu_lane_bytes(lanes & 255);
    uint64_t output_bytes = (uint64_t)count * tz_gpu_lane_bytes((lanes >> 8) & 255);
    uint64_t input_size = (input_bytes + 3) & ~(uint64_t)3;
    uint64_t output_size = (output_bytes + 3) & ~(uint64_t)3;
    uint64_t groups = ((uint64_t)count + TZ_WGPU_GROUP - 1) / TZ_WGPU_GROUP;
    // The limits are those of the opened device. A call over them is refused here, before anything is created or
    // submitted: a binding or a dispatch over a limit is a validation error that wgpu-native turns into a panic.
    if (input_size > tz_wgpu.max_buffer || output_size > tz_wgpu.max_buffer || groups > tz_wgpu.max_groups) {
        tz_gpu_report("webgpu", "the number of lanes exceeds the device limit");
        return TZ_GPU_LIMIT;
    }
    tz_wgpu.message[0] = '\0';
    tz_wgpu.failed = 0;
    struct tz_wgpu_program *program = tz_wgpu_program(wgsl, wgsl_length);
    WGPUComputePipeline pipeline = program ? tz_wgpu_pipeline(program, mode ? 1 : 0) : NULL;
    if (!pipeline) {
        tz_gpu_report("webgpu: shader", tz_wgpu.message[0] ? tz_wgpu.message : "the kernel could not be compiled");
        return TZ_GPU_FAILED;
    }
    WGPUBuffer input_buffer = NULL, output_buffer = NULL, uniform = NULL, readback = NULL;
    WGPUBindGroupLayout layout = NULL;
    WGPUBindGroup group = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPUComputePassEncoder pass = NULL;
    WGPUCommandBuffer commands = NULL;
    int status = TZ_GPU_FAILED;
    // After an error wgpu-native still hands out an object, an invalid one, and a call that names it (a write to an
    // invalid buffer, a submit of a command that uses an invalid bind group) panics inside the library, which aborts the
    // process. So every object is checked, with the error state, before the next call uses it, and a failure ends the
    // call with a status, never with a submit.
#define TZ_WGPU_USABLE(object) ((object) != NULL && !tz_wgpu.failed)
    if (mode == 0) {
        input_buffer = tz_wgpu_buffer(input_size, WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst);
        if (!TZ_WGPU_USABLE(input_buffer)) goto finish;
        tz_wgpu_write(input_buffer, input, (size_t)input_bytes);
    }
    output_buffer = tz_wgpu_buffer(output_size, WGPUBufferUsage_Storage | WGPUBufferUsage_CopySrc);
    if (!TZ_WGPU_USABLE(output_buffer)) goto finish;
    uniform = tz_wgpu_buffer(16, WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(uniform)) goto finish;
    readback = tz_wgpu_buffer(output_size, WGPUBufferUsage_MapRead | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(readback)) goto finish;
    uint32_t parameters[4] = {(uint32_t)count, 0, 0, 0};
    api->queue_write_buffer(tz_wgpu.queue, uniform, 0, parameters, sizeof parameters);
    layout = api->pipeline_get_bind_group_layout(pipeline, 0);
    if (!TZ_WGPU_USABLE(layout)) goto finish;
    WGPUBindGroupEntry entries[3];
    memset(entries, 0, sizeof entries);
    size_t entry_count = 0;
    if (mode == 0) {
        entries[entry_count].binding = 0;
        entries[entry_count].buffer = input_buffer;
        entries[entry_count].size = input_size;
        entry_count++;
    }
    entries[entry_count].binding = 1;
    entries[entry_count].buffer = output_buffer;
    entries[entry_count].size = output_size;
    entry_count++;
    entries[entry_count].binding = 2;
    entries[entry_count].buffer = uniform;
    entries[entry_count].size = 16;
    entry_count++;
    WGPUBindGroupDescriptor group_description;
    memset(&group_description, 0, sizeof group_description);
    group_description.layout = layout;
    group_description.entryCount = entry_count;
    group_description.entries = entries;
    group = api->device_create_bind_group(tz_wgpu.device, &group_description);
    if (!TZ_WGPU_USABLE(group)) goto finish;
    encoder = api->device_create_command_encoder(tz_wgpu.device, NULL);
    if (!TZ_WGPU_USABLE(encoder)) goto finish;
    pass = api->encoder_begin_compute_pass(encoder, NULL);
    if (!TZ_WGPU_USABLE(pass)) goto finish;
    api->pass_set_pipeline(pass, pipeline);
    api->pass_set_bind_group(pass, 0, group, 0, NULL);
    api->pass_dispatch(pass, (uint32_t)groups, 1, 1);
    api->pass_end(pass);
    api->encoder_copy_buffer_to_buffer(encoder, output_buffer, 0, readback, 0, output_size);
    commands = api->encoder_finish(encoder, NULL);
    if (!TZ_WGPU_USABLE(commands)) goto finish;
    api->queue_submit(tz_wgpu.queue, 1, &commands);
    WGPUBufferMapCallbackInfo map_info = {NULL, WGPUCallbackMode_AllowProcessEvents, tz_wgpu_map_done, NULL, tz_wgpu_begin()};
    api->buffer_map_async(readback, WGPUMapMode_Read, 0, (size_t)output_size, map_info);
    if (!tz_wgpu_await(1)) {
        static const char timeout[] = "the device did not finish the kernel in time";
        tz_wgpu_note(timeout, sizeof timeout - 1);
        goto finish;
    }
    if (tz_wgpu_slot.status != WGPUMapAsyncStatus_Success || tz_wgpu.failed) goto finish;
    const void *mapped = api->buffer_get_const_mapped_range(readback, 0, (size_t)output_size);
    if (!mapped) goto finish;
    memcpy(output, mapped, (size_t)output_bytes);
    api->buffer_unmap(readback);
    status = TZ_GPU_OK;
#undef TZ_WGPU_USABLE
finish:
    if (pass) api->pass_release(pass);
    if (commands) api->command_buffer_release(commands);
    if (encoder) api->encoder_release(encoder);
    if (group) api->bind_group_release(group);
    if (layout) api->bind_group_layout_release(layout);
    if (readback) { api->buffer_destroy(readback); api->buffer_release(readback); }
    if (uniform) { api->buffer_destroy(uniform); api->buffer_release(uniform); }
    if (output_buffer) { api->buffer_destroy(output_buffer); api->buffer_release(output_buffer); }
    if (input_buffer) { api->buffer_destroy(input_buffer); api->buffer_release(input_buffer); }
    if (status != TZ_GPU_OK) tz_gpu_report("webgpu: run", tz_wgpu.message[0] ? tz_wgpu.message : "the dispatch failed");
    return status;
}

static int tz_wgpu_run_map2(int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length,
    const void *left, int64_t left_len, const void *right, int64_t right_len, int64_t count, void *output) {
    struct tz_wgpu_api *api = &tz_wgpu.api;
    (void)flags;
    if (!tz_wgpu.device) {
        tz_gpu_report("webgpu", "no device is open; a WebGPU device comes from Gpu.request Gpu.WebGpu");
        return TZ_GPU_UNAVAILABLE;
    }
    if (!wgsl || wgsl_length <= 0) {
        tz_gpu_report("webgpu", "this call has no WGSL kernel: strict f32/f16/f64/i64 kernels are not available on WebGPU; use Gpu.map2_relaxed for f32 or f16");
        return TZ_GPU_UNSUPPORTED;
    }
    size_t left_elem = tz_gpu_lane_bytes(lanes & 255);
    size_t right_elem = tz_gpu_lane_bytes((lanes >> 8) & 255);
    size_t out_elem = tz_gpu_lane_bytes((lanes >> 16) & 255);
    if (!left_elem || !right_elem || !out_elem) {
        tz_gpu_report("webgpu", "unsupported lane kind for WebGPU");
        return TZ_GPU_UNSUPPORTED;
    }
    if (count < 0 || left_len < 0 || right_len < 0) return TZ_GPU_LIMIT;
    api->instance_process_events(tz_wgpu.instance);
    if (tz_wgpu.lost || tz_wgpu.hung) {
        tz_gpu_report("webgpu: run", tz_wgpu.lost && tz_wgpu.message[0] ? tz_wgpu.message : "the device did not answer in time; it is not used again");
        return TZ_GPU_FAILED;
    }
    tz_wgpu.message[0] = '\0';
    tz_wgpu.failed = 0;
    struct tz_wgpu_program *program = tz_wgpu_program(wgsl, wgsl_length);
    WGPUComputePipeline pipeline = program ? tz_wgpu_pipeline(program, 2) : NULL;
    if (!pipeline) {
        tz_gpu_report("webgpu: shader", tz_wgpu.message[0] ? tz_wgpu.message : "the kernel could not be compiled");
        return TZ_GPU_FAILED;
    }
    if (count == 0) return TZ_GPU_OK;
    if (left_len == 0 || right_len == 0 || !left || !right || !output) return TZ_GPU_FAILED;
    uint64_t left_bytes = (uint64_t)left_len * left_elem;
    uint64_t right_bytes = (uint64_t)right_len * right_elem;
    uint64_t output_bytes = (uint64_t)count * out_elem;
    uint64_t left_size = (left_bytes + 3) & ~(uint64_t)3;
    uint64_t right_size = (right_bytes + 3) & ~(uint64_t)3;
    uint64_t output_size = (output_bytes + 3) & ~(uint64_t)3;
    uint64_t groups = ((uint64_t)count + TZ_WGPU_GROUP - 1) / TZ_WGPU_GROUP;
    if (left_size > tz_wgpu.max_buffer || right_size > tz_wgpu.max_buffer || output_size > tz_wgpu.max_buffer
        || groups > tz_wgpu.max_groups) {
        tz_gpu_report("webgpu", "the number of lanes exceeds the device limit");
        return TZ_GPU_LIMIT;
    }
    WGPUBuffer left_buf = NULL, right_buf = NULL, output_buf = NULL, uniform = NULL, readback = NULL;
    WGPUBindGroupLayout layout = NULL;
    WGPUBindGroup group = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPUComputePassEncoder pass = NULL;
    WGPUCommandBuffer commands = NULL;
    int status = TZ_GPU_FAILED;
#define TZ_WGPU_USABLE(object) ((object) != NULL && !tz_wgpu.failed)
    left_buf = tz_wgpu_buffer(left_size, WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(left_buf)) goto finish_map2;
    tz_wgpu_write(left_buf, left, (size_t)left_bytes);
    right_buf = tz_wgpu_buffer(right_size, WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(right_buf)) goto finish_map2;
    tz_wgpu_write(right_buf, right, (size_t)right_bytes);
    output_buf = tz_wgpu_buffer(output_size, WGPUBufferUsage_Storage | WGPUBufferUsage_CopySrc);
    if (!TZ_WGPU_USABLE(output_buf)) goto finish_map2;
    uniform = tz_wgpu_buffer(16, WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(uniform)) goto finish_map2;
    readback = tz_wgpu_buffer(output_size, WGPUBufferUsage_MapRead | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(readback)) goto finish_map2;
    uint32_t left_stride = (left_len == 1 && count > 1) ? 0U : 1U;
    uint32_t right_stride = (right_len == 1 && count > 1) ? 0U : 1U;
    uint32_t parameters[4] = {(uint32_t)count, left_stride, right_stride, 0U};
    api->queue_write_buffer(tz_wgpu.queue, uniform, 0, parameters, sizeof parameters);
    layout = api->pipeline_get_bind_group_layout(pipeline, 0);
    if (!TZ_WGPU_USABLE(layout)) goto finish_map2;
    WGPUBindGroupEntry entries[4];
    memset(entries, 0, sizeof entries);
    entries[0].binding = 0; entries[0].buffer = left_buf; entries[0].size = left_size;
    entries[1].binding = 1; entries[1].buffer = right_buf; entries[1].size = right_size;
    entries[2].binding = 2; entries[2].buffer = output_buf; entries[2].size = output_size;
    entries[3].binding = 3; entries[3].buffer = uniform; entries[3].size = 16;
    WGPUBindGroupDescriptor group_description;
    memset(&group_description, 0, sizeof group_description);
    group_description.layout = layout;
    group_description.entryCount = 4;
    group_description.entries = entries;
    group = api->device_create_bind_group(tz_wgpu.device, &group_description);
    if (!TZ_WGPU_USABLE(group)) goto finish_map2;
    encoder = api->device_create_command_encoder(tz_wgpu.device, NULL);
    if (!TZ_WGPU_USABLE(encoder)) goto finish_map2;
    pass = api->encoder_begin_compute_pass(encoder, NULL);
    if (!TZ_WGPU_USABLE(pass)) goto finish_map2;
    api->pass_set_pipeline(pass, pipeline);
    api->pass_set_bind_group(pass, 0, group, 0, NULL);
    api->pass_dispatch(pass, (uint32_t)groups, 1, 1);
    api->pass_end(pass);
    api->encoder_copy_buffer_to_buffer(encoder, output_buf, 0, readback, 0, output_size);
    commands = api->encoder_finish(encoder, NULL);
    if (!TZ_WGPU_USABLE(commands)) goto finish_map2;
    api->queue_submit(tz_wgpu.queue, 1, &commands);
    WGPUBufferMapCallbackInfo map_info = {NULL, WGPUCallbackMode_AllowProcessEvents, tz_wgpu_map_done, NULL, tz_wgpu_begin()};
    api->buffer_map_async(readback, WGPUMapMode_Read, 0, (size_t)output_size, map_info);
    if (!tz_wgpu_await(1)) {
        static const char timeout[] = "the device did not finish the kernel in time";
        tz_wgpu_note(timeout, sizeof timeout - 1);
        goto finish_map2;
    }
    if (tz_wgpu_slot.status != WGPUMapAsyncStatus_Success || tz_wgpu.failed) goto finish_map2;
    const void *mapped = api->buffer_get_const_mapped_range(readback, 0, (size_t)output_size);
    if (!mapped) goto finish_map2;
    memcpy(output, mapped, (size_t)output_bytes);
    api->buffer_unmap(readback);
    status = TZ_GPU_OK;
#undef TZ_WGPU_USABLE
finish_map2:
    if (pass) api->pass_release(pass);
    if (commands) api->command_buffer_release(commands);
    if (encoder) api->encoder_release(encoder);
    if (group) api->bind_group_release(group);
    if (layout) api->bind_group_layout_release(layout);
    if (readback) { api->buffer_destroy(readback); api->buffer_release(readback); }
    if (uniform) { api->buffer_destroy(uniform); api->buffer_release(uniform); }
    if (output_buf) { api->buffer_destroy(output_buf); api->buffer_release(output_buf); }
    if (right_buf) { api->buffer_destroy(right_buf); api->buffer_release(right_buf); }
    if (left_buf) { api->buffer_destroy(left_buf); api->buffer_release(left_buf); }
    if (status != TZ_GPU_OK) tz_gpu_report("webgpu: run", tz_wgpu.message[0] ? tz_wgpu.message : "the dispatch failed");
    return status;
}

static int tz_wgpu_run_reduce(int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length,
    const void *input, int64_t count, void *output) {
    struct tz_wgpu_api *api = &tz_wgpu.api;
    (void)flags;
    if (!tz_wgpu.device) {
        tz_gpu_report("webgpu", "no device is open; a WebGPU device comes from Gpu.request Gpu.WebGpu");
        return TZ_GPU_UNAVAILABLE;
    }
    if (!wgsl || wgsl_length <= 0) {
        tz_gpu_report("webgpu", "this call has no WGSL kernel: strict f32/f16/f64/i64 kernels are not available on WebGPU; use Gpu.reduce_relaxed for f32 or f16");
        return TZ_GPU_UNSUPPORTED;
    }
    size_t lane_elem = tz_gpu_lane_bytes(lanes & 255);
    if (!lane_elem) {
        tz_gpu_report("webgpu", "unsupported lane kind for WebGPU");
        return TZ_GPU_UNSUPPORTED;
    }
    if (count < 0) return TZ_GPU_LIMIT;
    api->instance_process_events(tz_wgpu.instance);
    if (tz_wgpu.lost || tz_wgpu.hung) {
        tz_gpu_report("webgpu: run", tz_wgpu.lost && tz_wgpu.message[0] ? tz_wgpu.message : "the device did not answer in time; it is not used again");
        return TZ_GPU_FAILED;
    }
    tz_wgpu.message[0] = '\0';
    tz_wgpu.failed = 0;
    struct tz_wgpu_program *program = tz_wgpu_program(wgsl, wgsl_length);
    WGPUComputePipeline pipeline = program ? tz_wgpu_pipeline(program, 3) : NULL;
    if (!pipeline) {
        tz_gpu_report("webgpu: shader", tz_wgpu.message[0] ? tz_wgpu.message : "the kernel could not be compiled");
        return TZ_GPU_FAILED;
    }
    if (count == 0) return TZ_GPU_OK;
    if (!input || !output) return TZ_GPU_FAILED;
    uint64_t input_bytes = (uint64_t)count * lane_elem;
    uint64_t input_size = (input_bytes + 3) & ~(uint64_t)3;
    uint64_t groups0 = ((uint64_t)count + TZ_WGPU_GROUP - 1) / TZ_WGPU_GROUP;
    uint64_t a_size = ((groups0 * lane_elem) + 3) & ~(uint64_t)3;
    uint64_t groups1 = (groups0 + TZ_WGPU_GROUP - 1) / TZ_WGPU_GROUP;
    uint64_t b_size = ((groups1 * lane_elem) + 3) & ~(uint64_t)3;
    uint64_t out_size = (lane_elem + 3) & ~(uint64_t)3;
    if (input_size > tz_wgpu.max_buffer || a_size > tz_wgpu.max_buffer || groups0 > tz_wgpu.max_groups) {
        tz_gpu_report("webgpu", "the number of lanes exceeds the device limit");
        return TZ_GPU_LIMIT;
    }
    WGPUBuffer in_buf = NULL, buf_a = NULL, buf_b = NULL, readback = NULL;
    WGPUBuffer uniforms[8] = {0};
    WGPUBindGroup bind_groups[8] = {0};
    WGPUComputePassEncoder passes[8] = {0};
    size_t pass_count = 0;
    WGPUBindGroupLayout layout = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPUCommandBuffer commands = NULL;
    int status = TZ_GPU_FAILED;
#define TZ_WGPU_USABLE(object) ((object) != NULL && !tz_wgpu.failed)
    in_buf = tz_wgpu_buffer(input_size, WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(in_buf)) goto finish_reduce;
    tz_wgpu_write(in_buf, input, (size_t)input_bytes);
    buf_a = tz_wgpu_buffer(a_size, WGPUBufferUsage_Storage | WGPUBufferUsage_CopySrc);
    if (!TZ_WGPU_USABLE(buf_a)) goto finish_reduce;
    if (groups0 > 1) {
        buf_b = tz_wgpu_buffer(b_size, WGPUBufferUsage_Storage | WGPUBufferUsage_CopySrc);
        if (!TZ_WGPU_USABLE(buf_b)) goto finish_reduce;
    }
    readback = tz_wgpu_buffer(out_size, WGPUBufferUsage_MapRead | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(readback)) goto finish_reduce;
    layout = api->pipeline_get_bind_group_layout(pipeline, 0);
    if (!TZ_WGPU_USABLE(layout)) goto finish_reduce;
    encoder = api->device_create_command_encoder(tz_wgpu.device, NULL);
    if (!TZ_WGPU_USABLE(encoder)) goto finish_reduce;
    {
        uint64_t cur_len = (uint64_t)count;
        WGPUBuffer final_buf = buf_a;
        while (pass_count < 8) {
            size_t p = pass_count;
            uint64_t next_len = (cur_len + TZ_WGPU_GROUP - 1) / TZ_WGPU_GROUP;
            WGPUBuffer src_buf = p == 0 ? in_buf : ((p & 1) ? buf_a : buf_b);
            WGPUBuffer dst_buf = p == 0 ? buf_a : ((p & 1) ? buf_b : buf_a);
            uint64_t src_sz = ((cur_len * lane_elem) + 3) & ~(uint64_t)3;
            uint64_t dst_sz = ((next_len * lane_elem) + 3) & ~(uint64_t)3;
            uniforms[p] = tz_wgpu_buffer(16, WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst);
            if (!TZ_WGPU_USABLE(uniforms[p])) goto finish_reduce;
            uint32_t params[4] = {(uint32_t)cur_len, 0U, 0U, 0U};
            api->queue_write_buffer(tz_wgpu.queue, uniforms[p], 0, params, sizeof params);
            WGPUBindGroupEntry entries[3];
            memset(entries, 0, sizeof entries);
            entries[0].binding = 0; entries[0].buffer = src_buf; entries[0].size = src_sz;
            entries[1].binding = 1; entries[1].buffer = dst_buf; entries[1].size = dst_sz;
            entries[2].binding = 2; entries[2].buffer = uniforms[p]; entries[2].size = 16;
            WGPUBindGroupDescriptor gd;
            memset(&gd, 0, sizeof gd);
            gd.layout = layout;
            gd.entryCount = 3;
            gd.entries = entries;
            bind_groups[p] = api->device_create_bind_group(tz_wgpu.device, &gd);
            if (!TZ_WGPU_USABLE(bind_groups[p])) goto finish_reduce;
            passes[p] = api->encoder_begin_compute_pass(encoder, NULL);
            if (!TZ_WGPU_USABLE(passes[p])) goto finish_reduce;
            pass_count++;
            api->pass_set_pipeline(passes[p], pipeline);
            api->pass_set_bind_group(passes[p], 0, bind_groups[p], 0, NULL);
            api->pass_dispatch(passes[p], (uint32_t)next_len, 1, 1);
            api->pass_end(passes[p]);
            if (next_len == 1) {
                final_buf = dst_buf;
                break;
            }
            cur_len = next_len;
        }
        api->encoder_copy_buffer_to_buffer(encoder, final_buf, 0, readback, 0, out_size);
    }
    commands = api->encoder_finish(encoder, NULL);
    if (!TZ_WGPU_USABLE(commands)) goto finish_reduce;
    api->queue_submit(tz_wgpu.queue, 1, &commands);
    WGPUBufferMapCallbackInfo map_info = {NULL, WGPUCallbackMode_AllowProcessEvents, tz_wgpu_map_done, NULL, tz_wgpu_begin()};
    api->buffer_map_async(readback, WGPUMapMode_Read, 0, (size_t)out_size, map_info);
    if (!tz_wgpu_await(1)) {
        static const char timeout[] = "the device did not finish the kernel in time";
        tz_wgpu_note(timeout, sizeof timeout - 1);
        goto finish_reduce;
    }
    if (tz_wgpu_slot.status != WGPUMapAsyncStatus_Success || tz_wgpu.failed) goto finish_reduce;
    const void *mapped = api->buffer_get_const_mapped_range(readback, 0, (size_t)out_size);
    if (!mapped) goto finish_reduce;
    memcpy(output, mapped, lane_elem);
    api->buffer_unmap(readback);
    status = TZ_GPU_OK;
#undef TZ_WGPU_USABLE
finish_reduce:
    for (size_t i = 0; i < 8; i++) {
        if (passes[i]) api->pass_release(passes[i]);
        if (bind_groups[i]) api->bind_group_release(bind_groups[i]);
        if (uniforms[i]) { api->buffer_destroy(uniforms[i]); api->buffer_release(uniforms[i]); }
    }
    if (commands) api->command_buffer_release(commands);
    if (encoder) api->encoder_release(encoder);
    if (layout) api->bind_group_layout_release(layout);
    if (readback) { api->buffer_destroy(readback); api->buffer_release(readback); }
    if (buf_b) { api->buffer_destroy(buf_b); api->buffer_release(buf_b); }
    if (buf_a) { api->buffer_destroy(buf_a); api->buffer_release(buf_a); }
    if (in_buf) { api->buffer_destroy(in_buf); api->buffer_release(in_buf); }
    if (status != TZ_GPU_OK) tz_gpu_report("webgpu: run", tz_wgpu.message[0] ? tz_wgpu.message : "the dispatch failed");
    return status;
}

static int tz_wgpu_run_matmul(int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length,
    int64_t m, int64_t k, int64_t n, const void *left, const void *right, void *output) {
    struct tz_wgpu_api *api = &tz_wgpu.api;
    uint64_t block = (flags & TZ_GPU_FLAG_MATMUL_WGSL_BLOCK64) != 0 ? 64U : 16U;
    if (!tz_wgpu.device) {
        tz_gpu_report("webgpu", "no device is open; a WebGPU device comes from Gpu.request Gpu.WebGpu");
        return TZ_GPU_UNAVAILABLE;
    }
    if (!wgsl || wgsl_length <= 0) {
        tz_gpu_report("webgpu", "this call has no WGSL kernel: strict f32/f16/f64/i64 matmul is not available on WebGPU; use Gpu.matmul_relaxed for f32 or f16");
        return TZ_GPU_UNSUPPORTED;
    }
    if (tz_wgpu.max_workgroup_y > 0 && tz_wgpu.max_workgroup_y < 16) {
        tz_gpu_report("webgpu", "the device maxComputeWorkgroupSizeY is below 16");
        return TZ_GPU_UNSUPPORTED;
    }
    size_t lane_elem = tz_gpu_lane_bytes(lanes & 255);
    if (!lane_elem) {
        tz_gpu_report("webgpu", "unsupported lane kind for WebGPU");
        return TZ_GPU_UNSUPPORTED;
    }
    uint32_t required_shared = block == 64U ? (uint32_t)(2112U * lane_elem) : (uint32_t)(512U * lane_elem);
    if (tz_wgpu.max_workgroup_storage < required_shared) {
        tz_gpu_report("webgpu", "the device maxComputeWorkgroupStorageSize is below what the matmul kernel requires");
        return TZ_GPU_UNSUPPORTED;
    }
    if (m < 0 || k < 0 || n < 0) return TZ_GPU_LIMIT;
    api->instance_process_events(tz_wgpu.instance);
    if (tz_wgpu.lost || tz_wgpu.hung) {
        tz_gpu_report("webgpu: run", tz_wgpu.lost && tz_wgpu.message[0] ? tz_wgpu.message : "the device did not answer in time; it is not used again");
        return TZ_GPU_FAILED;
    }
    tz_wgpu.message[0] = '\0';
    tz_wgpu.failed = 0;
    struct tz_wgpu_program *program = tz_wgpu_program(wgsl, wgsl_length);
    WGPUComputePipeline pipeline = program ? tz_wgpu_pipeline(program, 4) : NULL;
    if (!pipeline) {
        tz_gpu_report("webgpu: shader", tz_wgpu.message[0] ? tz_wgpu.message : "the kernel could not be compiled");
        return TZ_GPU_FAILED;
    }
    if (m == 0 || n == 0) return TZ_GPU_OK;
    if (k == 0) {
        if (!output) return TZ_GPU_FAILED;
        memset(output, 0, (size_t)(m * n) * lane_elem);
        return TZ_GPU_OK;
    }
    if (!left || !right || !output) return TZ_GPU_FAILED;
    uint64_t left_bytes = (uint64_t)m * (uint64_t)k * lane_elem;
    uint64_t right_bytes = (uint64_t)k * (uint64_t)n * lane_elem;
    uint64_t output_bytes = (uint64_t)m * (uint64_t)n * lane_elem;
    uint64_t left_size = (left_bytes + 3) & ~(uint64_t)3;
    uint64_t right_size = (right_bytes + 3) & ~(uint64_t)3;
    uint64_t output_size = (output_bytes + 3) & ~(uint64_t)3;
    uint64_t groups_x = ((uint64_t)n + block - 1U) / block;
    uint64_t groups_y = ((uint64_t)m + block - 1U) / block;
    if (left_size > tz_wgpu.max_buffer || right_size > tz_wgpu.max_buffer || output_size > tz_wgpu.max_buffer
        || groups_x > tz_wgpu.max_groups || groups_y > tz_wgpu.max_groups) {
        tz_gpu_report("webgpu", "matrix dimensions exceed the device limit");
        return TZ_GPU_LIMIT;
    }
    WGPUBuffer left_buf = NULL, right_buf = NULL, output_buf = NULL, uniform = NULL, readback = NULL;
    WGPUBindGroupLayout layout = NULL;
    WGPUBindGroup group = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPUComputePassEncoder pass = NULL;
    WGPUCommandBuffer commands = NULL;
    int status = TZ_GPU_FAILED;
#define TZ_WGPU_USABLE(object) ((object) != NULL && !tz_wgpu.failed)
    left_buf = tz_wgpu_buffer(left_size, WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(left_buf)) goto finish_matmul;
    tz_wgpu_write(left_buf, left, (size_t)left_bytes);
    right_buf = tz_wgpu_buffer(right_size, WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(right_buf)) goto finish_matmul;
    tz_wgpu_write(right_buf, right, (size_t)right_bytes);
    output_buf = tz_wgpu_buffer(output_size, WGPUBufferUsage_Storage | WGPUBufferUsage_CopySrc);
    if (!TZ_WGPU_USABLE(output_buf)) goto finish_matmul;
    uniform = tz_wgpu_buffer(32, WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(uniform)) goto finish_matmul;
    readback = tz_wgpu_buffer(output_size, WGPUBufferUsage_MapRead | WGPUBufferUsage_CopyDst);
    if (!TZ_WGPU_USABLE(readback)) goto finish_matmul;
    uint32_t parameters[8] = {(uint32_t)m, (uint32_t)k, (uint32_t)n, 0U, 0U, 0U, 0U, 0U};
    api->queue_write_buffer(tz_wgpu.queue, uniform, 0, parameters, sizeof parameters);
    layout = api->pipeline_get_bind_group_layout(pipeline, 0);
    if (!TZ_WGPU_USABLE(layout)) goto finish_matmul;
    WGPUBindGroupEntry entries[4];
    memset(entries, 0, sizeof entries);
    entries[0].binding = 0; entries[0].buffer = left_buf; entries[0].size = left_size;
    entries[1].binding = 1; entries[1].buffer = right_buf; entries[1].size = right_size;
    entries[2].binding = 2; entries[2].buffer = output_buf; entries[2].size = output_size;
    entries[3].binding = 3; entries[3].buffer = uniform; entries[3].size = 32;
    WGPUBindGroupDescriptor group_description;
    memset(&group_description, 0, sizeof group_description);
    group_description.layout = layout;
    group_description.entryCount = 4;
    group_description.entries = entries;
    group = api->device_create_bind_group(tz_wgpu.device, &group_description);
    if (!TZ_WGPU_USABLE(group)) goto finish_matmul;
    encoder = api->device_create_command_encoder(tz_wgpu.device, NULL);
    if (!TZ_WGPU_USABLE(encoder)) goto finish_matmul;
    pass = api->encoder_begin_compute_pass(encoder, NULL);
    if (!TZ_WGPU_USABLE(pass)) goto finish_matmul;
    api->pass_set_pipeline(pass, pipeline);
    api->pass_set_bind_group(pass, 0, group, 0, NULL);
    api->pass_dispatch(pass, (uint32_t)groups_x, (uint32_t)groups_y, 1);
    api->pass_end(pass);
    api->encoder_copy_buffer_to_buffer(encoder, output_buf, 0, readback, 0, output_size);
    commands = api->encoder_finish(encoder, NULL);
    if (!TZ_WGPU_USABLE(commands)) goto finish_matmul;
    api->queue_submit(tz_wgpu.queue, 1, &commands);
    WGPUBufferMapCallbackInfo map_info = {NULL, WGPUCallbackMode_AllowProcessEvents, tz_wgpu_map_done, NULL, tz_wgpu_begin()};
    api->buffer_map_async(readback, WGPUMapMode_Read, 0, (size_t)output_size, map_info);
    if (!tz_wgpu_await(1)) {
        static const char timeout[] = "the device did not finish the kernel in time";
        tz_wgpu_note(timeout, sizeof timeout - 1);
        goto finish_matmul;
    }
    if (tz_wgpu_slot.status != WGPUMapAsyncStatus_Success || tz_wgpu.failed) goto finish_matmul;
    const void *mapped = api->buffer_get_const_mapped_range(readback, 0, (size_t)output_size);
    if (!mapped) goto finish_matmul;
    memcpy(output, mapped, (size_t)output_bytes);
    api->buffer_unmap(readback);
    status = TZ_GPU_OK;
#undef TZ_WGPU_USABLE
finish_matmul:
    if (pass) api->pass_release(pass);
    if (commands) api->command_buffer_release(commands);
    if (encoder) api->encoder_release(encoder);
    if (group) api->bind_group_release(group);
    if (layout) api->bind_group_layout_release(layout);
    if (readback) { api->buffer_destroy(readback); api->buffer_release(readback); }
    if (uniform) { api->buffer_destroy(uniform); api->buffer_release(uniform); }
    if (output_buf) { api->buffer_destroy(output_buf); api->buffer_release(output_buf); }
    if (right_buf) { api->buffer_destroy(right_buf); api->buffer_release(right_buf); }
    if (left_buf) { api->buffer_destroy(left_buf); api->buffer_release(left_buf); }
    if (status != TZ_GPU_OK) tz_gpu_report("webgpu: run", tz_wgpu.message[0] ? tz_wgpu.message : "the dispatch failed");
    return status;
}

// ---- The entry points -----------------------------------------------------------------------------

// The Vulkan backend (F09 Phase 3) is in src/runtime/gpu-vulkan.c, which the driver puts before this file
// in the same translation unit when the program names `Gpu.Vulkan` or `Gpu.Auto` and defines TZ_GPU_VULKAN. It
// has its own lock, so a Vulkan call does not wait for a WebGPU call.

static int32_t tz_gpu_open_now(int32_t backend, int32_t features) {
    int status = TZ_GPU_UNAVAILABLE;
#ifdef TZ_GPU_VULKAN
    if (backend == 2) return tz_vulkan_open(features);
#endif
    tz_gpu_acquire();
    if (backend == 1) status = tz_wgpu_open(features);
    tz_gpu_release();
    return status;
}

// TZ08: a tzroutine that waits for the device lets its P go.
TZ_GPU_API int32_t tsuzuri_gpu_open(int32_t backend, int32_t features) {
    TZ_BLOCKING_ENTER();
    int32_t status = tz_gpu_open_now(backend, features);
    TZ_BLOCKING_EXIT();
    return status;
}

static int32_t tz_gpu_run_now(int32_t backend, int32_t mode, int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length, const void *spirv, int32_t spirv_length, const void *input, int64_t count, void *output) {
    int status = TZ_GPU_UNAVAILABLE;
#ifdef TZ_GPU_VULKAN
    if (backend == 2) return tz_vulkan_run(mode, flags, lanes, wgsl, wgsl_length, spirv, spirv_length, input, count, output);
#endif
    (void)spirv;
    (void)spirv_length;
    tz_gpu_acquire();
    if (backend == 1) status = tz_wgpu_run(mode, flags, lanes, wgsl, wgsl_length, input, count, output);
    tz_gpu_release();
    return status;
}

// TZ08: a tzroutine that waits for the device lets its P go.
TZ_GPU_API int32_t tsuzuri_gpu_run(int32_t backend, int32_t mode, int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length, const void *spirv, int32_t spirv_length, const void *input, int64_t count, void *output) {
    TZ_BLOCKING_ENTER();
    int32_t status = tz_gpu_run_now(backend, mode, flags, lanes, wgsl, wgsl_length, spirv, spirv_length, input, count, output);
    TZ_BLOCKING_EXIT();
    return status;
}

// The backend that serves one call of a `Gpu.Auto` device (F09 Phase 3): 0 is the CPU reference and 2 is Vulkan.
// Only a backend with a measured cost rule is a candidate, and that is Vulkan alone: WebGPU has no such rule yet,
// so it never serves an `Auto` call. The arguments are the call's mode and its kernel descriptor.
TZ_GPU_API int32_t tsuzuri_gpu_select(int32_t mode, int32_t lanes, int32_t features, const void *spirv, int32_t spirv_length, int32_t weight, int64_t count) {
#ifdef TZ_GPU_VULKAN
    if (tz_vulkan_auto(mode, lanes, features, spirv, spirv_length, weight, count)) return 2;
#else
    (void)mode;
    (void)lanes;
    (void)features;
    (void)spirv;
    (void)spirv_length;
    (void)weight;
    (void)count;
#endif
    return 0;
}

TZ_GPU_API int32_t tsuzuri_gpu_select_op(int32_t mode, int32_t lanes, int32_t features, const void *spirv, int32_t spirv_length, int32_t weight, int64_t work, int64_t elements) {
#ifdef TZ_GPU_VULKAN
    if (tz_vulkan_auto_op(mode, lanes, features, spirv, spirv_length, weight, work, elements)) return 2;
#else
    (void)mode;
    (void)lanes;
    (void)features;
    (void)spirv;
    (void)spirv_length;
    (void)weight;
    (void)work;
    (void)elements;
#endif
    return 0;
}

static int32_t tz_gpu_run_map2_now(int32_t backend, int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length,
    const void *spirv, int32_t spirv_length, const void *left, int64_t left_len, const void *right, int64_t right_len,
    int64_t count, void *output) {
    int status = TZ_GPU_UNAVAILABLE;
#ifdef TZ_GPU_VULKAN
    if (backend == 2) {
        return tz_vulkan_run_map2(flags, lanes, spirv, spirv_length, left, left_len, right, right_len, count, output);
    }
#endif
    (void)spirv;
    (void)spirv_length;
    tz_gpu_acquire();
    if (backend == 1) status = tz_wgpu_run_map2(flags, lanes, wgsl, wgsl_length, left, left_len, right, right_len, count, output);
    tz_gpu_release();
    return status;
}

TZ_GPU_API int32_t tsuzuri_gpu_run_map2(int32_t backend, int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length,
    const void *spirv, int32_t spirv_length, const void *left, int64_t left_len, const void *right, int64_t right_len,
    int64_t count, void *output) {
    TZ_BLOCKING_ENTER();
    int32_t status = tz_gpu_run_map2_now(backend, flags, lanes, wgsl, wgsl_length, spirv, spirv_length, left, left_len, right, right_len, count, output);
    TZ_BLOCKING_EXIT();
    return status;
}

static int32_t tz_gpu_run_reduce_now(int32_t backend, int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length,
    const void *spirv, int32_t spirv_length, const void *input, int64_t count, void *output) {
    int status = TZ_GPU_UNAVAILABLE;
#ifdef TZ_GPU_VULKAN
    if (backend == 2) return tz_vulkan_run_reduce(flags, lanes, spirv, spirv_length, input, count, output);
#endif
    (void)spirv;
    (void)spirv_length;
    tz_gpu_acquire();
    if (backend == 1) status = tz_wgpu_run_reduce(flags, lanes, wgsl, wgsl_length, input, count, output);
    tz_gpu_release();
    return status;
}

TZ_GPU_API int32_t tsuzuri_gpu_run_reduce(int32_t backend, int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length,
    const void *spirv, int32_t spirv_length, const void *input, int64_t count, void *output) {
    TZ_BLOCKING_ENTER();
    int32_t status = tz_gpu_run_reduce_now(backend, flags, lanes, wgsl, wgsl_length, spirv, spirv_length, input, count, output);
    TZ_BLOCKING_EXIT();
    return status;
}

static int32_t tz_gpu_run_matmul_now(int32_t backend, int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length,
    const void *spirv, int32_t spirv_length, int64_t m, int64_t k, int64_t n, const void *left, const void *right, void *output) {
    int status = TZ_GPU_UNAVAILABLE;
#ifdef TZ_GPU_VULKAN
    if (backend == 2) return tz_vulkan_run_matmul(flags, lanes, spirv, spirv_length, m, k, n, left, right, output);
#endif
    (void)spirv;
    (void)spirv_length;
    tz_gpu_acquire();
    if (backend == 1) status = tz_wgpu_run_matmul(flags, lanes, wgsl, wgsl_length, m, k, n, left, right, output);
    tz_gpu_release();
    return status;
}

TZ_GPU_API int32_t tsuzuri_gpu_run_matmul(int32_t backend, int32_t flags, int32_t lanes, const void *wgsl, int32_t wgsl_length,
    const void *spirv, int32_t spirv_length, int64_t m, int64_t k, int64_t n, const void *left, const void *right, void *output) {
    TZ_BLOCKING_ENTER();
    int32_t status = tz_gpu_run_matmul_now(backend, flags, lanes, wgsl, wgsl_length, spirv, spirv_length, m, k, n, left, right, output);
    TZ_BLOCKING_EXIT();
    return status;
}

#ifdef TZ_GPU_SURFACE
// ---- Presenting to a CAMetalLayer (M12 Phase 2) -------------------------------------------------
//
// Only a program whose IR has the marker `; tsuzuri-gpu: surface` (it reaches Gpu.surface) is built with
// TZ_GPU_SURFACE, and only an Apple target links it (the driver refuses the others). The ABI:
//   int32_t tsuzuri_gpu_surface_create(int32_t backend, void *layer, int64_t width, int64_t height, int64_t *id);
//   int32_t tsuzuri_gpu_surface_resize(int64_t id, int64_t width, int64_t height);
//   int32_t tsuzuri_gpu_surface_present(int64_t id, const uint32_t *pixels, int64_t count);
//   void    tsuzuri_gpu_surface_release(int64_t id);
// with the statuses of the runs and one more: 0 success; 1 unavailable (the backend cannot present, the surface cannot
// present now), 2 unsupported and 3 over a limit, which `Gpu` turns into `Result.Error Gpu.Unavailable`; 4 failed (the
// device was lost) and 5 a broken contract (a layer that is not a CAMetalLayer, a size below 1, a pixel count that is
// not width * height, an id that is no surface), on which the generated code traps after the runtime said why. A pixel is
// one 32-bit value 0xAARRGGBB (B, G, R, A in memory: BGRA8Unorm), from the top left, row by row; both backends present
// it unconverted in the sRGB non-linear color space, FIFO. A surface holds a reference to its layer until it is released.
#define TZ_GPU_CONTRACT 5
#define TZ_GPU_SURFACES 256
// No GPU of the supported platforms has a texture larger than this; a size above it is refused before any work.
#define TZ_GPU_SURFACE_MAX 65536

#if defined(__APPLE__)
// ---- The WebGPU surface: the part of webgpu.h that it needs (wgpu-native 29) ----
typedef struct WGPUTextureImpl *WGPUTexture;
typedef struct WGPURenderPipelineImpl *WGPURenderPipeline;
typedef struct WGPURenderPassEncoderImpl *WGPURenderPassEncoder;
typedef WGPUFlags WGPUTextureUsage;
#define WGPUSType_SurfaceSourceMetalLayer 4u
#define WGPUTextureFormat_BGRA8Unorm 0x1Bu
#define WGPUTextureUsage_CopyDst 0x2u
#define WGPUTextureUsage_TextureBinding 0x4u
#define WGPUTextureUsage_RenderAttachment 0x10u
#define WGPUPresentMode_Fifo 1u
#define WGPUCompositeAlphaMode_Auto 0u
#define WGPUCompositeAlphaMode_Opaque 1u
#define WGPUSurfaceGetCurrentTextureStatus_SuccessOptimal 1u
#define WGPUSurfaceGetCurrentTextureStatus_SuccessSuboptimal 2u
#define WGPUSurfaceGetCurrentTextureStatus_Timeout 3u
#define WGPUSurfaceGetCurrentTextureStatus_Outdated 4u
#define WGPUSurfaceGetCurrentTextureStatus_Lost 5u
#define WGPUTextureDimension_2D 2u
#define WGPUTextureAspect_All 1u
#define WGPULoadOp_Clear 2u
#define WGPUStoreOp_Store 1u
#define WGPUPrimitiveTopology_TriangleList 4u
#define WGPUFrontFace_CCW 1u
#define WGPUCullMode_None 1u
#define WGPUColorWriteMask_All 0xFu
#define WGPU_DEPTH_SLICE_UNDEFINED UINT32_MAX

typedef struct WGPUSurfaceSourceMetalLayer {
    WGPUChainedStruct chain;
    void *layer;
} WGPUSurfaceSourceMetalLayer;
typedef struct WGPUSurfaceDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
} WGPUSurfaceDescriptor;
typedef struct WGPUSurfaceCapabilities {
    WGPUChainedStruct *nextInChain;
    WGPUTextureUsage usages;
    size_t formatCount;
    const uint32_t *formats;
    size_t presentModeCount;
    const uint32_t *presentModes;
    size_t alphaModeCount;
    const uint32_t *alphaModes;
} WGPUSurfaceCapabilities;
typedef struct WGPUSurfaceConfiguration {
    WGPUChainedStruct *nextInChain;
    WGPUDevice device;
    uint32_t format;
    WGPUTextureUsage usage;
    uint32_t width;
    uint32_t height;
    size_t viewFormatCount;
    const uint32_t *viewFormats;
    uint32_t alphaMode;
    uint32_t presentMode;
} WGPUSurfaceConfiguration;
typedef struct WGPUSurfaceTexture {
    WGPUChainedStruct *nextInChain;
    WGPUTexture texture;
    uint32_t status;
} WGPUSurfaceTexture;
typedef struct WGPUExtent3D {
    uint32_t width;
    uint32_t height;
    uint32_t depthOrArrayLayers;
} WGPUExtent3D;
typedef struct WGPUOrigin3D {
    uint32_t x;
    uint32_t y;
    uint32_t z;
} WGPUOrigin3D;
typedef struct WGPUTextureDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
    WGPUTextureUsage usage;
    uint32_t dimension;
    WGPUExtent3D size;
    uint32_t format;
    uint32_t mipLevelCount;
    uint32_t sampleCount;
    size_t viewFormatCount;
    const uint32_t *viewFormats;
} WGPUTextureDescriptor;
typedef struct WGPUTexelCopyTextureInfo {
    WGPUTexture texture;
    uint32_t mipLevel;
    WGPUOrigin3D origin;
    uint32_t aspect;
} WGPUTexelCopyTextureInfo;
typedef struct WGPUTexelCopyBufferLayout {
    uint64_t offset;
    uint32_t bytesPerRow;
    uint32_t rowsPerImage;
} WGPUTexelCopyBufferLayout;
typedef struct WGPUColor {
    double r;
    double g;
    double b;
    double a;
} WGPUColor;
typedef struct WGPURenderPassColorAttachment {
    WGPUChainedStruct *nextInChain;
    WGPUTextureView view;
    uint32_t depthSlice;
    WGPUTextureView resolveTarget;
    uint32_t loadOp;
    uint32_t storeOp;
    WGPUColor clearValue;
} WGPURenderPassColorAttachment;
typedef struct WGPURenderPassDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
    size_t colorAttachmentCount;
    const WGPURenderPassColorAttachment *colorAttachments;
    const void *depthStencilAttachment;
    void *occlusionQuerySet;
    const WGPUPassTimestampWrites *timestampWrites;
} WGPURenderPassDescriptor;
typedef struct WGPUVertexState {
    WGPUChainedStruct *nextInChain;
    WGPUShaderModule module;
    WGPUStringView entryPoint;
    size_t constantCount;
    const WGPUConstantEntry *constants;
    size_t bufferCount;
    const void *buffers;
} WGPUVertexState;
typedef struct WGPUPrimitiveState {
    WGPUChainedStruct *nextInChain;
    uint32_t topology;
    uint32_t stripIndexFormat;
    uint32_t frontFace;
    uint32_t cullMode;
    WGPUBool unclippedDepth;
} WGPUPrimitiveState;
typedef struct WGPUMultisampleState {
    WGPUChainedStruct *nextInChain;
    uint32_t count;
    uint32_t mask;
    WGPUBool alphaToCoverageEnabled;
} WGPUMultisampleState;
typedef struct WGPUColorTargetState {
    WGPUChainedStruct *nextInChain;
    uint32_t format;
    const void *blend;
    WGPUFlags writeMask;
} WGPUColorTargetState;
typedef struct WGPUFragmentState {
    WGPUChainedStruct *nextInChain;
    WGPUShaderModule module;
    WGPUStringView entryPoint;
    size_t constantCount;
    const WGPUConstantEntry *constants;
    size_t targetCount;
    const WGPUColorTargetState *targets;
} WGPUFragmentState;
typedef struct WGPUQueueWorkDoneCallbackInfo {
    WGPUChainedStruct *nextInChain;
    uint32_t mode;
    void (*callback)(uint32_t status, WGPUStringView message, void *userdata1, void *userdata2);
    void *userdata1;
    void *userdata2;
} WGPUQueueWorkDoneCallbackInfo;
typedef struct WGPURenderPipelineDescriptor {
    WGPUChainedStruct *nextInChain;
    WGPUStringView label;
    WGPUPipelineLayout layout;
    WGPUVertexState vertex;
    WGPUPrimitiveState primitive;
    const void *depthStencil;
    WGPUMultisampleState multisample;
    const WGPUFragmentState *fragment;
} WGPURenderPipelineDescriptor;

struct tz_wgpu_surface_api {
    WGPUSurface (*instance_create_surface)(WGPUInstance, const WGPUSurfaceDescriptor *);
    uint32_t (*surface_get_capabilities)(WGPUSurface, WGPUAdapter, WGPUSurfaceCapabilities *);
    void (*surface_capabilities_free_members)(WGPUSurfaceCapabilities);
    void (*surface_configure)(WGPUSurface, const WGPUSurfaceConfiguration *);
    void (*surface_unconfigure)(WGPUSurface);
    void (*surface_get_current_texture)(WGPUSurface, WGPUSurfaceTexture *);
    uint32_t (*surface_present)(WGPUSurface);
    void (*surface_release)(WGPUSurface);
    WGPUTexture (*device_create_texture)(WGPUDevice, const WGPUTextureDescriptor *);
    WGPUTextureView (*texture_create_view)(WGPUTexture, const void *);
    void (*texture_destroy)(WGPUTexture);
    void (*texture_release)(WGPUTexture);
    void (*texture_view_release)(WGPUTextureView);
    void (*queue_write_texture)(WGPUQueue, const WGPUTexelCopyTextureInfo *, const void *, size_t, const WGPUTexelCopyBufferLayout *, const WGPUExtent3D *);
    WGPURenderPipeline (*device_create_render_pipeline)(WGPUDevice, const WGPURenderPipelineDescriptor *);
    WGPUBindGroupLayout (*render_pipeline_get_bind_group_layout)(WGPURenderPipeline, uint32_t);
    void (*render_pipeline_release)(WGPURenderPipeline);
    WGPURenderPassEncoder (*encoder_begin_render_pass)(WGPUCommandEncoder, const WGPURenderPassDescriptor *);
    void (*render_pass_set_pipeline)(WGPURenderPassEncoder, WGPURenderPipeline);
    void (*render_pass_set_bind_group)(WGPURenderPassEncoder, uint32_t, WGPUBindGroup, size_t, const uint32_t *);
    void (*render_pass_draw)(WGPURenderPassEncoder, uint32_t, uint32_t, uint32_t, uint32_t);
    void (*render_pass_end)(WGPURenderPassEncoder);
    void (*render_pass_release)(WGPURenderPassEncoder);
    WGPUFuture (*queue_on_submitted_work_done)(WGPUQueue, WGPUQueueWorkDoneCallbackInfo);
};

#define TZ_GPU_SURFACE_SYMBOLS(X) \
    X(instance_create_surface, "wgpuInstanceCreateSurface") \
    X(surface_get_capabilities, "wgpuSurfaceGetCapabilities") \
    X(surface_capabilities_free_members, "wgpuSurfaceCapabilitiesFreeMembers") \
    X(surface_configure, "wgpuSurfaceConfigure") \
    X(surface_unconfigure, "wgpuSurfaceUnconfigure") \
    X(surface_get_current_texture, "wgpuSurfaceGetCurrentTexture") \
    X(surface_present, "wgpuSurfacePresent") \
    X(surface_release, "wgpuSurfaceRelease") \
    X(device_create_texture, "wgpuDeviceCreateTexture") \
    X(texture_create_view, "wgpuTextureCreateView") \
    X(texture_destroy, "wgpuTextureDestroy") \
    X(texture_release, "wgpuTextureRelease") \
    X(texture_view_release, "wgpuTextureViewRelease") \
    X(queue_write_texture, "wgpuQueueWriteTexture") \
    X(device_create_render_pipeline, "wgpuDeviceCreateRenderPipeline") \
    X(render_pipeline_get_bind_group_layout, "wgpuRenderPipelineGetBindGroupLayout") \
    X(render_pipeline_release, "wgpuRenderPipelineRelease") \
    X(encoder_begin_render_pass, "wgpuCommandEncoderBeginRenderPass") \
    X(render_pass_set_pipeline, "wgpuRenderPassEncoderSetPipeline") \
    X(render_pass_set_bind_group, "wgpuRenderPassEncoderSetBindGroup") \
    X(render_pass_draw, "wgpuRenderPassEncoderDraw") \
    X(render_pass_end, "wgpuRenderPassEncoderEnd") \
    X(render_pass_release, "wgpuRenderPassEncoderRelease") \
    X(queue_on_submitted_work_done, "wgpuQueueOnSubmittedWorkDone")

// The fixed pass that copies the source texture to the surface's texture: one triangle that covers the target, whose
// fragments read the texel at their own position (the surface's textures cannot be the destination of a copy: their
// usages are CopySrc and RenderAttachment). A BGRA8Unorm texel read and written as unorm is the same 4 bytes.
static const char tz_wgpu_blit_wgsl[] =
    "@group(0) @binding(0) var source: texture_2d<f32>;\n"
    "@vertex fn cover(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {\n"
    "    return vec4<f32>(f32((index << 1u) & 2u) * 2.0 - 1.0, f32(index & 2u) * 2.0 - 1.0, 0.0, 1.0);\n"
    "}\n"
    "@fragment fn copy(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {\n"
    "    return textureLoad(source, vec2<i32>(position.xy), 0);\n"
    "}\n";

struct tz_wgpu_surface {
    WGPUSurface surface;
    WGPUTexture source;
    WGPUTextureView source_view;
    WGPUBindGroup group;
    uint32_t width, height;
    int configured;
    struct tz_wgpu_surface *next;
};

static struct {
    struct tz_wgpu_surface_api api;
    int loaded; // 0 not tried, 1 complete, 2 a function is missing
    WGPUShaderModule module;
    WGPURenderPipeline pipeline;
    WGPUBindGroupLayout layout;
    struct tz_wgpu_surface *live;
} tz_wgpu_present;

static int tz_wgpu_surface_functions(void) {
    if (tz_wgpu_present.loaded == 0) {
        tz_wgpu_present.loaded = 1;
#define TZ_LOAD(field, name) \
        { \
            void *symbol = tz_gpu_symbol(tz_wgpu.library, name); \
            if (!symbol) { \
                if (tz_gpu_debug()) tz_gpu_report("webgpu: surface", "the library lacks " name); \
                tz_wgpu_present.loaded = 2; \
            } \
            memcpy(&tz_wgpu_present.api.field, &symbol, sizeof symbol); \
        }
        TZ_GPU_SURFACE_SYMBOLS(TZ_LOAD)
#undef TZ_LOAD
    }
    return tz_wgpu_present.loaded == 1;
}

// Releases what `s` holds, and keeps its memory. The WebGPU lock is held.
static void tz_wgpu_surface_destroy(struct tz_wgpu_surface *s) {
    struct tz_wgpu_surface_api *api = &tz_wgpu_present.api;
    if (s->group) tz_wgpu.api.bind_group_release(s->group);
    if (s->source_view) api->texture_view_release(s->source_view);
    if (s->source) {
        api->texture_destroy(s->source);
        api->texture_release(s->source);
    }
    if (s->surface) {
        if (s->configured) api->surface_unconfigure(s->surface);
        api->surface_release(s->surface);
    }
    struct tz_wgpu_surface *next = s->next;
    memset(s, 0, sizeof *s);
    s->next = next;
}

// The surfaces and the copy pass go before the device: tz_wgpu_close calls this with the lock held or at exit.
static void tz_wgpu_surfaces_close(void) {
    if (tz_wgpu_present.loaded != 1) return;
    for (struct tz_wgpu_surface *s = tz_wgpu_present.live; s; s = s->next) tz_wgpu_surface_destroy(s);
    if (tz_wgpu_present.layout) tz_wgpu.api.bind_group_layout_release(tz_wgpu_present.layout);
    if (tz_wgpu_present.pipeline) tz_wgpu_present.api.render_pipeline_release(tz_wgpu_present.pipeline);
    if (tz_wgpu_present.module) tz_wgpu.api.shader_module_release(tz_wgpu_present.module);
    tz_wgpu_present.layout = NULL;
    tz_wgpu_present.pipeline = NULL;
    tz_wgpu_present.module = NULL;
}

// The state of the device for a surface operation. The WebGPU lock is held.
static int tz_wgpu_surface_ready(void) {
    if (!tz_wgpu.device) return TZ_GPU_UNAVAILABLE;
    tz_wgpu.api.instance_process_events(tz_wgpu.instance);
    if (tz_wgpu.lost || tz_wgpu.hung) {
        tz_gpu_report("webgpu: surface", tz_wgpu.lost && tz_wgpu.message[0] ? tz_wgpu.message : "the device did not answer in time; it is not used again");
        return TZ_GPU_FAILED;
    }
    tz_wgpu.message[0] = '\0';
    tz_wgpu.failed = 0;
    return TZ_GPU_OK;
}

// An error that the library reported since the operation began: the objects made since then are not used.
static int tz_wgpu_surface_failed(const char *what) {
    if (!tz_wgpu.failed) return 0;
    tz_gpu_report(what, tz_wgpu.message[0] ? tz_wgpu.message : "the library reported an error");
    return 1;
}

// The copy pass, made once for the device. The WebGPU lock is held.
static int tz_wgpu_surface_pipeline(void) {
    struct tz_wgpu_surface_api *api = &tz_wgpu_present.api;
    if (tz_wgpu_present.pipeline) return TZ_GPU_OK;
    WGPUShaderSourceWGSL source;
    memset(&source, 0, sizeof source);
    source.chain.sType = WGPUSType_ShaderSourceWGSL;
    source.code.data = tz_wgpu_blit_wgsl;
    source.code.length = sizeof tz_wgpu_blit_wgsl - 1;
    WGPUShaderModuleDescriptor module_description;
    memset(&module_description, 0, sizeof module_description);
    module_description.nextInChain = &source.chain;
    WGPUShaderModule module = tz_wgpu.api.device_create_shader_module(tz_wgpu.device, &module_description);
    if (!module || tz_wgpu_surface_failed("webgpu: surface: shader")) {
        if (module) tz_wgpu.api.shader_module_release(module);
        return TZ_GPU_FAILED;
    }
    WGPUColorTargetState target;
    memset(&target, 0, sizeof target);
    target.format = WGPUTextureFormat_BGRA8Unorm;
    target.writeMask = WGPUColorWriteMask_All;
    WGPUFragmentState fragment;
    memset(&fragment, 0, sizeof fragment);
    fragment.module = module;
    fragment.entryPoint.data = "copy";
    fragment.entryPoint.length = WGPU_STRLEN;
    fragment.targetCount = 1;
    fragment.targets = &target;
    WGPURenderPipelineDescriptor description;
    memset(&description, 0, sizeof description);
    description.vertex.module = module;
    description.vertex.entryPoint.data = "cover";
    description.vertex.entryPoint.length = WGPU_STRLEN;
    description.primitive.topology = WGPUPrimitiveTopology_TriangleList;
    description.primitive.frontFace = WGPUFrontFace_CCW;
    description.primitive.cullMode = WGPUCullMode_None;
    description.multisample.count = 1;
    description.multisample.mask = 0xFFFFFFFFu;
    description.fragment = &fragment;
    WGPURenderPipeline pipeline = api->device_create_render_pipeline(tz_wgpu.device, &description);
    if (!pipeline || tz_wgpu_surface_failed("webgpu: surface: pipeline")) {
        if (pipeline) api->render_pipeline_release(pipeline);
        tz_wgpu.api.shader_module_release(module);
        return TZ_GPU_FAILED;
    }
    WGPUBindGroupLayout layout = api->render_pipeline_get_bind_group_layout(pipeline, 0);
    if (!layout || tz_wgpu_surface_failed("webgpu: surface: layout")) {
        if (layout) tz_wgpu.api.bind_group_layout_release(layout);
        api->render_pipeline_release(pipeline);
        tz_wgpu.api.shader_module_release(module);
        return TZ_GPU_FAILED;
    }
    tz_wgpu_present.module = module;
    tz_wgpu_present.pipeline = pipeline;
    tz_wgpu_present.layout = layout;
    return TZ_GPU_OK;
}

// Configures `s` at `width` x `height` and makes its source texture. The WebGPU lock is held.
static int tz_wgpu_surface_build(struct tz_wgpu_surface *s, uint32_t width, uint32_t height) {
    struct tz_wgpu_surface_api *api = &tz_wgpu_present.api;
    WGPULimits limits;
    memset(&limits, 0, sizeof limits);
    if (tz_wgpu.api.device_get_limits(tz_wgpu.device, &limits) == WGPUStatus_Success
        && (width > limits.maxTextureDimension2D || height > limits.maxTextureDimension2D)) {
        if (tz_gpu_debug()) fprintf(stderr, "tsuzuri gpu: webgpu: a surface of %ux%u exceeds the device's textures of %u\n", width, height, limits.maxTextureDimension2D);
        return TZ_GPU_LIMIT;
    }
    if (s->group) tz_wgpu.api.bind_group_release(s->group);
    if (s->source_view) api->texture_view_release(s->source_view);
    if (s->source) {
        api->texture_destroy(s->source);
        api->texture_release(s->source);
    }
    s->group = NULL;
    s->source_view = NULL;
    s->source = NULL;
    WGPUSurfaceConfiguration configuration;
    memset(&configuration, 0, sizeof configuration);
    configuration.device = tz_wgpu.device;
    configuration.format = WGPUTextureFormat_BGRA8Unorm;
    configuration.usage = WGPUTextureUsage_RenderAttachment;
    configuration.width = width;
    configuration.height = height;
    configuration.alphaMode = WGPUCompositeAlphaMode_Opaque;
    configuration.presentMode = WGPUPresentMode_Fifo;
    api->surface_configure(s->surface, &configuration);
    if (tz_wgpu_surface_failed("webgpu: surface: configure")) {
        s->configured = 0;
        return TZ_GPU_UNAVAILABLE;
    }
    s->configured = 1;
    WGPUTextureDescriptor texture;
    memset(&texture, 0, sizeof texture);
    texture.usage = WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopyDst;
    texture.dimension = WGPUTextureDimension_2D;
    texture.size.width = width;
    texture.size.height = height;
    texture.size.depthOrArrayLayers = 1;
    texture.format = WGPUTextureFormat_BGRA8Unorm;
    texture.mipLevelCount = 1;
    texture.sampleCount = 1;
    s->source = api->device_create_texture(tz_wgpu.device, &texture);
    if (!s->source || tz_wgpu_surface_failed("webgpu: surface: texture")) return TZ_GPU_FAILED;
    s->source_view = api->texture_create_view(s->source, NULL);
    if (!s->source_view || tz_wgpu_surface_failed("webgpu: surface: view")) return TZ_GPU_FAILED;
    WGPUBindGroupEntry entry;
    memset(&entry, 0, sizeof entry);
    entry.binding = 0;
    entry.textureView = s->source_view;
    WGPUBindGroupDescriptor group;
    memset(&group, 0, sizeof group);
    group.layout = tz_wgpu_present.layout;
    group.entryCount = 1;
    group.entries = &entry;
    s->group = tz_wgpu.api.device_create_bind_group(tz_wgpu.device, &group);
    if (!s->group || tz_wgpu_surface_failed("webgpu: surface: bind group")) return TZ_GPU_FAILED;
    s->width = width;
    s->height = height;
    return TZ_GPU_OK;
}

// Gpu.surface on a WebGPU device. The WebGPU lock is held.
static int tz_wgpu_surface_create(void *layer, uint32_t width, uint32_t height, void **out) {
    struct tz_wgpu_surface_api *api = &tz_wgpu_present.api;
    *out = NULL;
    int status = tz_wgpu_surface_ready();
    if (status != TZ_GPU_OK) return status;
    if (!tz_wgpu_surface_functions()) return TZ_GPU_UNAVAILABLE;
    status = tz_wgpu_surface_pipeline();
    if (status != TZ_GPU_OK) return status;
    struct tz_wgpu_surface *s = (struct tz_wgpu_surface *)calloc(1, sizeof *s);
    if (!s) {
        tz_gpu_report("webgpu: surface", "out of host memory");
        return TZ_GPU_FAILED;
    }
    WGPUSurfaceSourceMetalLayer metal;
    memset(&metal, 0, sizeof metal);
    metal.chain.sType = WGPUSType_SurfaceSourceMetalLayer;
    metal.layer = layer;
    WGPUSurfaceDescriptor description;
    memset(&description, 0, sizeof description);
    description.nextInChain = &metal.chain;
    s->surface = api->instance_create_surface(tz_wgpu.instance, &description);
    if (!s->surface || tz_wgpu_surface_failed("webgpu: surface")) {
        status = TZ_GPU_UNAVAILABLE;
    } else {
        // The format and the usage that the copy pass needs; a surface without them cannot be presented to.
        WGPUSurfaceCapabilities capabilities;
        memset(&capabilities, 0, sizeof capabilities);
        int usable = 0;
        if (api->surface_get_capabilities(s->surface, tz_wgpu.adapter, &capabilities) == WGPUStatus_Success) {
            for (size_t index = 0; index < capabilities.formatCount; index++) usable |= capabilities.formats[index] == WGPUTextureFormat_BGRA8Unorm;
            int fifo = 0, opaque = 0;
            for (size_t index = 0; index < capabilities.presentModeCount; index++) fifo |= capabilities.presentModes[index] == WGPUPresentMode_Fifo;
            for (size_t index = 0; index < capabilities.alphaModeCount; index++) opaque |= capabilities.alphaModes[index] == WGPUCompositeAlphaMode_Opaque;
            usable = usable && fifo && opaque && (capabilities.usages & WGPUTextureUsage_RenderAttachment) != 0;
            api->surface_capabilities_free_members(capabilities);
        }
        if (!usable) {
            if (tz_gpu_debug()) tz_gpu_report("webgpu: surface", "the surface has no BGRA8Unorm render attachment with the FIFO mode and an opaque alpha");
            status = TZ_GPU_UNAVAILABLE;
        } else {
            status = tz_wgpu_surface_build(s, width, height);
        }
    }
    if (status != TZ_GPU_OK) {
        tz_wgpu_surface_destroy(s);
        free(s);
        return status;
    }
    s->next = tz_wgpu_present.live;
    tz_wgpu_present.live = s;
    *out = s;
    return TZ_GPU_OK;
}

static int tz_wgpu_surface_resize(void *handle, uint32_t width, uint32_t height) {
    struct tz_wgpu_surface *s = (struct tz_wgpu_surface *)handle;
    int status = tz_wgpu_surface_ready();
    if (status == TZ_GPU_OK && !s->surface) status = TZ_GPU_UNAVAILABLE;
    if (status == TZ_GPU_OK) status = tz_wgpu_surface_build(s, width, height);
    return status;
}

static int tz_wgpu_surface_present(void *handle, const uint32_t *pixels) {
    struct tz_wgpu_surface_api *api = &tz_wgpu_present.api;
    struct tz_wgpu_surface *s = (struct tz_wgpu_surface *)handle;
    int status = tz_wgpu_surface_ready();
    if (status == TZ_GPU_OK && !s->group) status = TZ_GPU_UNAVAILABLE;
    if (status != TZ_GPU_OK) return status;
    WGPUTexelCopyTextureInfo destination;
    memset(&destination, 0, sizeof destination);
    destination.texture = s->source;
    destination.aspect = WGPUTextureAspect_All;
    WGPUTexelCopyBufferLayout layout;
    memset(&layout, 0, sizeof layout);
    layout.bytesPerRow = s->width * 4;
    layout.rowsPerImage = s->height;
    WGPUExtent3D size = {s->width, s->height, 1};
    api->queue_write_texture(tz_wgpu.queue, &destination, pixels, (size_t)s->width * s->height * 4, &layout, &size);
    if (tz_wgpu_surface_failed("webgpu: surface: write")) return TZ_GPU_FAILED;
    WGPUSurfaceTexture current;
    memset(&current, 0, sizeof current);
    api->surface_get_current_texture(s->surface, &current);
    if (current.status != WGPUSurfaceGetCurrentTextureStatus_SuccessOptimal && current.status != WGPUSurfaceGetCurrentTextureStatus_SuccessSuboptimal) {
        if (current.texture) api->texture_release(current.texture);
        if (current.status == WGPUSurfaceGetCurrentTextureStatus_Timeout || current.status == WGPUSurfaceGetCurrentTextureStatus_Outdated || current.status == WGPUSurfaceGetCurrentTextureStatus_Lost) {
            if (tz_gpu_debug()) fprintf(stderr, "tsuzuri gpu: webgpu: surface: the surface cannot present now (status %u)\n", current.status);
            tz_wgpu.failed = 0;
            return TZ_GPU_UNAVAILABLE;
        }
        tz_gpu_report("webgpu: surface", tz_wgpu.message[0] ? tz_wgpu.message : "the surface has no texture");
        return TZ_GPU_FAILED;
    }
    WGPUTextureView view = api->texture_create_view(current.texture, NULL);
    WGPUCommandEncoder encoder = NULL;
    WGPURenderPassEncoder pass = NULL;
    WGPUCommandBuffer commands = NULL;
    status = TZ_GPU_FAILED;
    if (view && !tz_wgpu_surface_failed("webgpu: surface: view")) {
        WGPUCommandEncoderDescriptor encoder_description;
        memset(&encoder_description, 0, sizeof encoder_description);
        encoder = tz_wgpu.api.device_create_command_encoder(tz_wgpu.device, &encoder_description);
    }
    if (encoder && !tz_wgpu_surface_failed("webgpu: surface: encoder")) {
        WGPURenderPassColorAttachment attachment;
        memset(&attachment, 0, sizeof attachment);
        attachment.view = view;
        attachment.depthSlice = WGPU_DEPTH_SLICE_UNDEFINED;
        attachment.loadOp = WGPULoadOp_Clear;
        attachment.storeOp = WGPUStoreOp_Store;
        WGPURenderPassDescriptor pass_description;
        memset(&pass_description, 0, sizeof pass_description);
        pass_description.colorAttachmentCount = 1;
        pass_description.colorAttachments = &attachment;
        pass = api->encoder_begin_render_pass(encoder, &pass_description);
    }
    if (pass && !tz_wgpu_surface_failed("webgpu: surface: pass")) {
        api->render_pass_set_pipeline(pass, tz_wgpu_present.pipeline);
        api->render_pass_set_bind_group(pass, 0, s->group, 0, NULL);
        api->render_pass_draw(pass, 3, 1, 0, 0);
        api->render_pass_end(pass);
        WGPUCommandBufferDescriptor command_description;
        memset(&command_description, 0, sizeof command_description);
        if (!tz_wgpu_surface_failed("webgpu: surface: pass")) commands = tz_wgpu.api.encoder_finish(encoder, &command_description);
    }
    if (commands && !tz_wgpu_surface_failed("webgpu: surface: commands")) {
        tz_wgpu.api.queue_submit(tz_wgpu.queue, 1, &commands);
        // The copy is done before the present, as in the Vulkan backend: a present returns with the pixels on the
        // surface's texture. The wait is the one of the runs (polls that never block, given up after the timeout).
        int done = 0;
        if (!tz_wgpu_surface_failed("webgpu: surface: submit")) {
            // A work-done callback has the shape of a map callback, and both report success as 1.
            WGPUQueueWorkDoneCallbackInfo work_info = {NULL, WGPUCallbackMode_AllowProcessEvents, tz_wgpu_map_done, NULL, tz_wgpu_begin()};
            api->queue_on_submitted_work_done(tz_wgpu.queue, work_info);
            if (!tz_wgpu_await(1)) {
                tz_gpu_report("webgpu: surface", "the device did not finish the copy in time; it is not used again");
            } else if (tz_wgpu_slot.status != WGPUMapAsyncStatus_Success || tz_wgpu.failed) {
                tz_gpu_report("webgpu: surface", tz_wgpu.message[0] ? tz_wgpu.message : "the copy failed");
            } else {
                done = 1;
            }
        }
        if (done) {
            status = api->surface_present(s->surface) == WGPUStatus_Success ? TZ_GPU_OK : TZ_GPU_UNAVAILABLE;
            if (status == TZ_GPU_OK && current.status == WGPUSurfaceGetCurrentTextureStatus_SuccessSuboptimal) status = TZ_GPU_UNAVAILABLE;
            if (status != TZ_GPU_OK && tz_gpu_debug()) tz_gpu_report("webgpu: surface", "the surface cannot present now");
        }
    }
    if (commands) tz_wgpu.api.command_buffer_release(commands);
    if (pass) api->render_pass_release(pass);
    if (encoder) tz_wgpu.api.encoder_release(encoder);
    if (view) api->texture_view_release(view);
    api->texture_release(current.texture);
    return status;
}

static void tz_wgpu_surface_release(void *handle) {
    struct tz_wgpu_surface *s = (struct tz_wgpu_surface *)handle;
    for (struct tz_wgpu_surface **link = &tz_wgpu_present.live; *link; link = &(*link)->next) {
        if (*link == s) {
            *link = s->next;
            break;
        }
    }
    s->next = NULL;
    if (tz_wgpu_present.loaded == 1) tz_wgpu_surface_destroy(s);
    free(s);
}

// ---- The surfaces of the program ----

struct tz_gpu_surface {
    int32_t backend; // 0 a free slot, -1 a slot being made
    void *layer;     // retained
    void *impl;
    int64_t width, height;
    int stale; // a resize failed: nothing is presented until one succeeds, on either backend
};
static struct tz_gpu_surface tz_gpu_surfaces[TZ_GPU_SURFACES];
static pthread_mutex_t tz_gpu_surface_lock = PTHREAD_MUTEX_INITIALIZER;

// The Objective-C runtime, found where the process has it: the layer comes from Objective-C code, and the WebGPU and
// Vulkan libraries (MoltenVK, wgpu-native) link it, so a program never links it for its surfaces.
static void *tz_gpu_objc(const char *name) { return dlsym(RTLD_DEFAULT, name); }

static int tz_gpu_metal_layer(void *layer) {
    void *get_class = tz_gpu_objc("objc_getClass"), *register_name = tz_gpu_objc("sel_registerName"), *send = tz_gpu_objc("objc_msgSend");
    if (!layer || !get_class || !register_name || !send) return 0;
    void *(*class_named)(const char *);
    void *(*selector)(const char *);
    unsigned char (*is_kind)(void *, void *, void *);
    memcpy(&class_named, &get_class, sizeof get_class);
    memcpy(&selector, &register_name, sizeof register_name);
    memcpy(&is_kind, &send, sizeof send);
    void *metal = class_named("CAMetalLayer");
    return metal != NULL && is_kind(layer, selector("isKindOfClass:"), metal) != 0;
}

static void tz_gpu_objc_call(const char *name, void *object) {
    void *symbol = tz_gpu_objc(name);
    void *(*function)(void *);
    if (!symbol) return;
    memcpy(&function, &symbol, sizeof symbol);
    function(object);
}

static struct tz_gpu_surface *tz_gpu_surface_at(int64_t id) {
    if (id < 1 || id > TZ_GPU_SURFACES || tz_gpu_surfaces[id - 1].backend <= 0) {
        fprintf(stderr, "tsuzuri gpu: surface: %lld is not a surface\n", (long long)id);
        return NULL;
    }
    return &tz_gpu_surfaces[id - 1];
}

static int32_t tz_gpu_surface_size(int64_t width, int64_t height) {
    if (width < 1 || height < 1) {
        fprintf(stderr, "tsuzuri gpu: surface: a surface of %lld x %lld pixels is smaller than 1 x 1\n", (long long)width, (long long)height);
        return TZ_GPU_CONTRACT;
    }
    if (width > TZ_GPU_SURFACE_MAX || height > TZ_GPU_SURFACE_MAX) {
        if (tz_gpu_debug()) fprintf(stderr, "tsuzuri gpu: surface: a surface of %lld x %lld pixels exceeds %d x %d\n", (long long)width, (long long)height, TZ_GPU_SURFACE_MAX, TZ_GPU_SURFACE_MAX);
        return TZ_GPU_LIMIT;
    }
    return TZ_GPU_OK;
}

static int32_t tz_gpu_surface_create_now(int32_t backend, void *layer, int64_t width, int64_t height, int64_t *id) {
    *id = 0;
    int32_t status = tz_gpu_surface_size(width, height);
    if (status == TZ_GPU_CONTRACT) return status;
    if (!tz_gpu_metal_layer(layer)) {
        fprintf(stderr, "tsuzuri gpu: surface: the layer is not a CAMetalLayer\n");
        return TZ_GPU_CONTRACT;
    }
    if (status != TZ_GPU_OK) return status;
    if (backend != 1 && backend != 2) return TZ_GPU_UNAVAILABLE;
    pthread_mutex_lock(&tz_gpu_surface_lock);
    int64_t slot = -1;
    for (int64_t index = 0; index < TZ_GPU_SURFACES && slot < 0; index++) {
        if (tz_gpu_surfaces[index].backend == 0) slot = index;
    }
    if (slot >= 0) tz_gpu_surfaces[slot].backend = -1;
    pthread_mutex_unlock(&tz_gpu_surface_lock);
    if (slot < 0) {
        if (tz_gpu_debug()) fprintf(stderr, "tsuzuri gpu: surface: the program has %d surfaces already\n", TZ_GPU_SURFACES);
        return TZ_GPU_LIMIT;
    }
    void *impl = NULL;
    status = TZ_GPU_UNAVAILABLE;
    if (backend == 2) {
#ifdef TZ_GPU_VULKAN
        status = tz_vulkan_surface_create(layer, (uint32_t)width, (uint32_t)height, &impl);
#endif
    } else {
        tz_gpu_acquire();
        status = tz_wgpu_surface_create(layer, (uint32_t)width, (uint32_t)height, &impl);
        tz_gpu_release();
    }
    pthread_mutex_lock(&tz_gpu_surface_lock);
    if (status == TZ_GPU_OK) {
        tz_gpu_objc_call("objc_retain", layer);
        tz_gpu_surfaces[slot].layer = layer;
        tz_gpu_surfaces[slot].impl = impl;
        tz_gpu_surfaces[slot].width = width;
        tz_gpu_surfaces[slot].height = height;
        tz_gpu_surfaces[slot].backend = backend;
        *id = slot + 1;
    } else {
        tz_gpu_surfaces[slot].backend = 0;
    }
    pthread_mutex_unlock(&tz_gpu_surface_lock);
    return status;
}

static int32_t tz_gpu_surface_resize_now(int64_t id, int64_t width, int64_t height) {
    struct tz_gpu_surface *s = tz_gpu_surface_at(id);
    if (!s) return TZ_GPU_CONTRACT;
    int32_t status = tz_gpu_surface_size(width, height);
    if (status != TZ_GPU_OK) {
        if (status != TZ_GPU_CONTRACT) s->stale = 1;
        return status;
    }
    if (s->backend == 2) {
#ifdef TZ_GPU_VULKAN
        status = tz_vulkan_surface_resize(s->impl, (uint32_t)width, (uint32_t)height);
#endif
    } else {
        tz_gpu_acquire();
        status = tz_wgpu_surface_resize(s->impl, (uint32_t)width, (uint32_t)height);
        tz_gpu_release();
    }
    if (status == TZ_GPU_OK) {
        s->width = width;
        s->height = height;
    }
    s->stale = status != TZ_GPU_OK;
    return status;
}

static int32_t tz_gpu_surface_present_now(int64_t id, const uint32_t *pixels, int64_t count) {
    struct tz_gpu_surface *s = tz_gpu_surface_at(id);
    if (!s) return TZ_GPU_CONTRACT;
    if (count != s->width * s->height || (count > 0 && !pixels)) {
        fprintf(stderr, "tsuzuri gpu: surface: %lld pixels for a surface of %lld x %lld\n", (long long)count, (long long)s->width, (long long)s->height);
        return TZ_GPU_CONTRACT;
    }
    int32_t status = TZ_GPU_UNAVAILABLE;
    if (s->stale) {
        if (tz_gpu_debug()) fprintf(stderr, "tsuzuri gpu: surface: the last resize failed; resize again before presenting\n");
    } else if (s->backend == 2) {
#ifdef TZ_GPU_VULKAN
        status = tz_vulkan_surface_present(s->impl, pixels);
#endif
    } else {
        tz_gpu_acquire();
        status = tz_wgpu_surface_present(s->impl, pixels);
        tz_gpu_release();
    }
    return status;
}

TZ_GPU_API int32_t tsuzuri_gpu_surface_create(int32_t backend, void *layer, int64_t width, int64_t height, int64_t *id) {
    TZ_BLOCKING_ENTER();
    int32_t status = tz_gpu_surface_create_now(backend, layer, width, height, id);
    TZ_BLOCKING_EXIT();
    return status;
}

TZ_GPU_API int32_t tsuzuri_gpu_surface_resize(int64_t id, int64_t width, int64_t height) {
    TZ_BLOCKING_ENTER();
    int32_t status = tz_gpu_surface_resize_now(id, width, height);
    TZ_BLOCKING_EXIT();
    return status;
}

// A present waits for a drawable of the layer (at most about one frame in the FIFO mode) and for the copy.
TZ_GPU_API int32_t tsuzuri_gpu_surface_present(int64_t id, const uint32_t *pixels, int64_t count) {
    TZ_BLOCKING_ENTER();
    int32_t status = tz_gpu_surface_present_now(id, pixels, count);
    TZ_BLOCKING_EXIT();
    return status;
}

TZ_GPU_API void tsuzuri_gpu_surface_release(int64_t id) {
    if (id < 1 || id > TZ_GPU_SURFACES) return;
    pthread_mutex_lock(&tz_gpu_surface_lock);
    struct tz_gpu_surface taken = tz_gpu_surfaces[id - 1];
    if (taken.backend > 0) memset(&tz_gpu_surfaces[id - 1], 0, sizeof taken);
    pthread_mutex_unlock(&tz_gpu_surface_lock);
    if (taken.backend <= 0) return;
    if (taken.backend == 2) {
#ifdef TZ_GPU_VULKAN
        tz_vulkan_surface_release(taken.impl);
#endif
    } else {
        tz_gpu_acquire();
        tz_wgpu_surface_release(taken.impl);
        tz_gpu_release();
    }
    tz_gpu_objc_call("objc_release", taken.layer);
}
#endif
#endif
