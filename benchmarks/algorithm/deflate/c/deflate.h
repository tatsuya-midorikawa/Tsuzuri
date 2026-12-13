#ifndef TSUZURI_BENCH_DEFLATE_H
#define TSUZURI_BENCH_DEFLATE_H

#include <stddef.h>
#include <stdint.h>

#define DEFLATE_WINDOW_SIZE 32768
#define DEFLATE_HASH_BITS   15
#define DEFLATE_HASH_SIZE   (1 << DEFLATE_HASH_BITS)
#define DEFLATE_BLOCK_SIZE  65535

typedef struct {
    int16_t head[DEFLATE_HASH_SIZE];
    uint16_t prev[DEFLATE_WINDOW_SIZE];
    uint32_t tokens[DEFLATE_BLOCK_SIZE];
} DeflateScratch;

size_t deflate_bound(size_t src_len);
size_t deflate_compress_fast(const uint8_t *restrict src, size_t src_len,
                             uint8_t *restrict dst, size_t dst_cap,
                             DeflateScratch *restrict scratch);
size_t deflate_compress_default(const uint8_t *restrict src, size_t src_len,
                                uint8_t *restrict dst, size_t dst_cap,
                                DeflateScratch *restrict scratch);
ptrdiff_t deflate_decompress(const uint8_t *restrict src, size_t src_len,
                             uint8_t *restrict dst, size_t dst_cap);
uint32_t deflate_crc32(const uint8_t *data, size_t len);

#endif
