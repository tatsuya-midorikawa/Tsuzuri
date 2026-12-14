#ifndef TZ_REGEX_ENGINE_H
#define TZ_REGEX_ENGINE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define RX_MAX_GROUPS 16
#define RX_MAX_LITS 16
#define RX_MAX_LIT_LEN 32
#define RX_DFA_CAP 256
#define RX_DFA_TABLE_SIZE (RX_DFA_CAP * 256)

typedef struct RxRegex RxRegex;
typedef struct RxScratch RxScratch;

RxRegex *rx_compile(const uint8_t *pat, size_t pat_len);
void rx_free(RxRegex *re);
int rx_num_groups(const RxRegex *re);

RxScratch *rx_scratch_new(const RxRegex *re);
void rx_scratch_free(RxScratch *sc);

// Finds the leftmost-first match at or after `start_pos` (0 <= start_pos <= len).
// Returns 1 on match (setting *out_start, *out_end) or 0 if no match.
int rx_find_at(const RxRegex *re, const uint8_t *text, size_t len, size_t start_pos,
               RxScratch *sc, size_t *out_start, size_t *out_end);

// Finds the leftmost-first match with submatch capture slots (out_slots has 2 * num_groups entries, -1 for unmatched).
int rx_captures_at(const RxRegex *re, const uint8_t *text, size_t len, size_t start_pos,
                   RxScratch *sc, ptrdiff_t *out_slots);

// Scans all non-overlapping matches across `text[0..len]`, folding spans into FNV-1a `*out_checksum` and returning match count.
size_t rx_scan_stats(const RxRegex *re, const uint8_t *text, size_t len,
                     RxScratch *sc, int with_captures, uint32_t *out_checksum);

#endif
