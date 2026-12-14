#include "regex_engine.h"
#include <stdlib.h>
#include <string.h>

#if defined(__ARM_NEON) || defined(__ARM_NEON__)
#include <arm_neon.h>
#define RX_HAVE_NEON 1
#elif defined(__SSSE3__)
#include <immintrin.h>
#include <tmmintrin.h>
#define RX_HAVE_SSSE3 1
#endif

#if defined(__GNUC__) || defined(__clang__)
#define RX_LIKELY(x)   __builtin_expect(!!(x), 1)
#define RX_UNLIKELY(x) __builtin_expect(!!(x), 0)
#if defined(RX_HAVE_SSSE3)
static inline int rx_ctz32(uint32_t x) { return __builtin_ctz(x); }
#endif
#else
#define RX_LIKELY(x)   (x)
#define RX_UNLIKELY(x) (x)
#if defined(RX_HAVE_SSSE3)
static inline int rx_ctz32(uint32_t x) {
    int n = 0;
    while ((x & 1u) == 0u) { x >>= 1; n++; }
    return n;
}
#endif
#endif

enum {
    AST_EMPTY = 0,
    AST_BYTE = 1,
    AST_CLASS = 2,
    AST_ASSERT = 3,
    AST_CONCAT = 4,
    AST_ALT = 5,
    AST_REPEAT = 6,
    AST_GROUP = 7
};

enum {
    ASSERT_BOL = 1,
    ASSERT_EOL = 2,
    ASSERT_WORD = 4,
    ASSERT_NOT_WORD = 8,
    ASSERT_BOS = 16,
    ASSERT_EOS = 32
};

enum {
    OP_MATCH = 0,
    OP_BYTE = 1,
    OP_CLASS = 2,
    OP_SPLIT = 3,
    OP_JMP = 4,
    OP_SAVE = 5,
    OP_ASSERT = 6
};

enum {
    PRE_NONE = 0,
    PRE_EXACT_LIT = 1,
    PRE_MULTI_LIT = 2,
    PRE_FIXED_INNER = 3
};

#define DFA_UNCOMPILED (-1)
#define DFA_DEAD       (-2)
#define DFA_STOP_MATCH (-3)
#define DFA_MATCH_BASE 0x10000

typedef struct { uint64_t w[4]; } Bitmap256;

static inline void bm_clear(Bitmap256 *b) { memset(b->w, 0, sizeof(b->w)); }
static inline void bm_set(Bitmap256 *b, uint8_t c) { b->w[c >> 6] |= (uint64_t)1u << (c & 63); }
static inline int bm_test(const Bitmap256 *b, uint8_t c) { return (int)((b->w[c >> 6] >> (c & 63)) & 1u); }
static inline void bm_invert(Bitmap256 *b) {
    for (int i = 0; i < 4; i++) b->w[i] = ~b->w[i];
}

static inline int is_word_byte(uint8_t c) {
    return (unsigned)(c - 'a') < 26u || (unsigned)(c - 'A') < 26u || (unsigned)(c - '0') < 10u || c == '_';
}

typedef struct {
    int kind;
    uint8_t byte_val;
    uint8_t assert_kind;
    uint8_t greedy;
    uint8_t group_id;
    int rep_min;
    int rep_max; // -1 for unbounded
    Bitmap256 cls;
    int child_start;
    int child_count;
} AstNode;

typedef struct {
    const uint8_t *pat;
    size_t len;
    size_t pos;
    int case_insens;
    int num_groups;
    AstNode *nodes;
    int node_len;
    int node_cap;
    int *children;
    int child_len;
    int child_cap;
} Parser;

static int alloc_node(Parser *p, int kind) {
    if (p->node_len == p->node_cap) {
        p->node_cap = p->node_cap ? p->node_cap * 2 : 64;
        p->nodes = (AstNode *)realloc(p->nodes, (size_t)p->node_cap * sizeof(AstNode));
    }
    int id = p->node_len++;
    memset(&p->nodes[id], 0, sizeof(AstNode));
    p->nodes[id].kind = kind;
    return id;
}

static int push_child_list(Parser *p, const int *items, int count) {
    if (p->child_len + count > p->child_cap) {
        while (p->child_len + count > p->child_cap) p->child_cap = p->child_cap ? p->child_cap * 2 : 64;
        p->children = (int *)realloc(p->children, (size_t)p->child_cap * sizeof(int));
    }
    int start = p->child_len;
    if (count > 0) memcpy(&p->children[start], items, (size_t)count * sizeof(int));
    p->child_len += count;
    return start;
}

static void add_byte_ci(Bitmap256 *bm, uint8_t c, int ci) {
    bm_set(bm, c);
    if (ci) {
        if (c >= 'a' && c <= 'z') bm_set(bm, (uint8_t)(c - 32));
        else if (c >= 'A' && c <= 'Z') bm_set(bm, (uint8_t)(c + 32));
    }
}

static void fill_shorthand(Bitmap256 *bm, uint8_t esc) {
    Bitmap256 tmp;
    bm_clear(&tmp);
    uint8_t lo = esc | 32u;
    if (lo == 'd') {
        for (int c = '0'; c <= '9'; c++) bm_set(&tmp, (uint8_t)c);
    } else if (lo == 'w') {
        for (int c = 'a'; c <= 'z'; c++) bm_set(&tmp, (uint8_t)c);
        for (int c = 'A'; c <= 'Z'; c++) bm_set(&tmp, (uint8_t)c);
        for (int c = '0'; c <= '9'; c++) bm_set(&tmp, (uint8_t)c);
        bm_set(&tmp, '_');
    } else if (lo == 's') {
        bm_set(&tmp, ' '); bm_set(&tmp, '\t'); bm_set(&tmp, '\n');
        bm_set(&tmp, '\r'); bm_set(&tmp, '\f'); bm_set(&tmp, '\v');
    }
    if (esc >= 'A' && esc <= 'Z') bm_invert(&tmp);
    for (int i = 0; i < 4; i++) bm->w[i] |= tmp.w[i];
}

static int hex_val(uint8_t c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static uint8_t parse_escape_byte(Parser *p, int *is_shorthand) {
    *is_shorthand = 0;
    if (p->pos >= p->len) return '\\';
    uint8_t c = p->pat[p->pos++];
    switch (c) {
        case 'n': return '\n';
        case 'r': return '\r';
        case 't': return '\t';
        case 'f': return '\f';
        case 'v': return '\v';
        case 'd': case 'D': case 'w': case 'W': case 's': case 'S':
            *is_shorthand = 1;
            return c;
        case 'x':
            if (p->pos + 2 <= p->len) {
                int hi = hex_val(p->pat[p->pos]);
                int lo = hex_val(p->pat[p->pos + 1]);
                if (hi >= 0 && lo >= 0) {
                    p->pos += 2;
                    return (uint8_t)((hi << 4) | lo);
                }
            }
            return 'x';
        default:
            return c;
    }
}

static int parse_alt(Parser *p);

static int parse_char_class(Parser *p) {
    int id = alloc_node(p, AST_CLASS);
    Bitmap256 bm;
    bm_clear(&bm);
    int neg = 0;
    if (p->pos < p->len && p->pat[p->pos] == '^') {
        neg = 1;
        p->pos++;
    }
    int first = 1;
    int have_prev = 0;
    uint8_t prev_b = 0;

    while (p->pos < p->len) {
        uint8_t c = p->pat[p->pos];
        if (c == ']' && !first) {
            p->pos++;
            break;
        }
        first = 0;
        if (c == '-' && have_prev && p->pos + 1 < p->len && p->pat[p->pos + 1] != ']') {
            p->pos++;
            int is_sh = 0;
            uint8_t end_b = p->pat[p->pos] == '\\' ? (p->pos++, parse_escape_byte(p, &is_sh)) : p->pat[p->pos++];
            if (is_sh) {
                add_byte_ci(&bm, '-', p->case_insens);
                fill_shorthand(&bm, end_b);
            } else {
                if (prev_b <= end_b) {
                    for (int b = prev_b; b <= end_b; b++) add_byte_ci(&bm, (uint8_t)b, p->case_insens);
                }
            }
            have_prev = 0;
            continue;
        }
        p->pos++;
        if (c == '\\') {
            int is_sh = 0;
            uint8_t eb = parse_escape_byte(p, &is_sh);
            if (is_sh) {
                fill_shorthand(&bm, eb);
                have_prev = 0;
            } else {
                add_byte_ci(&bm, eb, p->case_insens);
                prev_b = eb;
                have_prev = 1;
            }
        } else {
            add_byte_ci(&bm, c, p->case_insens);
            prev_b = c;
            have_prev = 1;
        }
    }
    if (neg) bm_invert(&bm);
    p->nodes[id].cls = bm;
    return id;
}

static int make_byte_or_ci(Parser *p, uint8_t b) {
    if (p->case_insens && ((b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z'))) {
        int id = alloc_node(p, AST_CLASS);
        add_byte_ci(&p->nodes[id].cls, b, 1);
        return id;
    }
    int id = alloc_node(p, AST_BYTE);
    p->nodes[id].byte_val = b;
    return id;
}

static int parse_atom(Parser *p) {
    if (p->pos >= p->len) return alloc_node(p, AST_EMPTY);
    uint8_t c = p->pat[p->pos++];
    switch (c) {
        case '.': {
            int id = alloc_node(p, AST_CLASS);
            bm_clear(&p->nodes[id].cls);
            bm_invert(&p->nodes[id].cls);
            p->nodes[id].cls.w[0] &= ~((uint64_t)1u << '\n');
            return id;
        }
        case '^': {
            int id = alloc_node(p, AST_ASSERT);
            p->nodes[id].assert_kind = ASSERT_BOL;
            return id;
        }
        case '$': {
            int id = alloc_node(p, AST_ASSERT);
            p->nodes[id].assert_kind = ASSERT_EOL;
            return id;
        }
        case '[':
            return parse_char_class(p);
        case '(': {
            int saved_ci = p->case_insens;
            int is_cap = 1;
            int gid = 0;
            if (p->pos < p->len && p->pat[p->pos] == '?') {
                p->pos++;
                is_cap = 0;
                while (p->pos < p->len && p->pat[p->pos] != ':' && p->pat[p->pos] != ')') {
                    if (p->pat[p->pos] == 'i') p->case_insens = 1;
                    p->pos++;
                }
                if (p->pos < p->len && p->pat[p->pos] == ')') {
                    p->pos++;
                    return alloc_node(p, AST_EMPTY);
                }
                if (p->pos < p->len && p->pat[p->pos] == ':') p->pos++;
            } else {
                gid = ++p->num_groups;
            }
            int inner = parse_alt(p);
            if (p->pos < p->len && p->pat[p->pos] == ')') p->pos++;
            p->case_insens = saved_ci;
            if (!is_cap) return inner;
            int id = alloc_node(p, AST_GROUP);
            p->nodes[id].group_id = (uint8_t)gid;
            p->nodes[id].child_start = inner;
            return id;
        }
        case '\\': {
            if (p->pos < p->len) {
                uint8_t pk = p->pat[p->pos];
                if (pk == 'b' || pk == 'B' || pk == 'A' || pk == 'z') {
                    p->pos++;
                    int id = alloc_node(p, AST_ASSERT);
                    p->nodes[id].assert_kind = pk == 'b' ? ASSERT_WORD
                        : pk == 'B' ? ASSERT_NOT_WORD
                        : pk == 'A' ? ASSERT_BOS : ASSERT_EOS;
                    return id;
                }
            }
            int is_sh = 0;
            uint8_t eb = parse_escape_byte(p, &is_sh);
            if (is_sh) {
                int id = alloc_node(p, AST_CLASS);
                fill_shorthand(&p->nodes[id].cls, eb);
                return id;
            }
            return make_byte_or_ci(p, eb);
        }
        default:
            return make_byte_or_ci(p, c);
    }
}

static int parse_quantified(Parser *p) {
    int atom = parse_atom(p);
    if (p->pos >= p->len) return atom;
    uint8_t q = p->pat[p->pos];
    int rmin = -1, rmax = -2;
    if (q == '*') { rmin = 0; rmax = -1; p->pos++; }
    else if (q == '+') { rmin = 1; rmax = -1; p->pos++; }
    else if (q == '?') { rmin = 0; rmax = 1; p->pos++; }
    else if (q == '{') {
        size_t save = p->pos + 1;
        size_t cur = save;
        int m = 0, has_m = 0;
        while (cur < p->len && p->pat[cur] >= '0' && p->pat[cur] <= '9') {
            m = m * 10 + (p->pat[cur++] - '0');
            has_m = 1;
        }
        if (has_m && cur < p->len) {
            if (p->pat[cur] == '}') {
                rmin = m; rmax = m; p->pos = cur + 1;
            } else if (p->pat[cur] == ',') {
                cur++;
                int n = 0, has_n = 0;
                while (cur < p->len && p->pat[cur] >= '0' && p->pat[cur] <= '9') {
                    n = n * 10 + (p->pat[cur++] - '0');
                    has_n = 1;
                }
                if (cur < p->len && p->pat[cur] == '}') {
                    rmin = m;
                    rmax = has_n ? n : -1;
                    p->pos = cur + 1;
                }
            }
        }
    }
    if (rmin < 0) return atom;
    int greedy = 1;
    if (p->pos < p->len && p->pat[p->pos] == '?') {
        greedy = 0;
        p->pos++;
    }
    int id = alloc_node(p, AST_REPEAT);
    p->nodes[id].child_start = atom;
    p->nodes[id].rep_min = rmin;
    p->nodes[id].rep_max = rmax;
    p->nodes[id].greedy = (uint8_t)greedy;
    return id;
}

static int parse_concat(Parser *p) {
    int stack_buf[64];
    int *items = stack_buf;
    int count = 0, cap = 64;
    while (p->pos < p->len && p->pat[p->pos] != '|' && p->pat[p->pos] != ')') {
        int sub = parse_quantified(p);
        if (p->nodes[sub].kind == AST_EMPTY) continue;
        if (count == cap) {
            cap *= 2;
            int *next = (int *)malloc((size_t)cap * sizeof(int));
            memcpy(next, items, (size_t)count * sizeof(int));
            if (items != stack_buf) free(items);
            items = next;
        }
        items[count++] = sub;
    }
    int res;
    if (count == 0) res = alloc_node(p, AST_EMPTY);
    else if (count == 1) res = items[0];
    else {
        int start = push_child_list(p, items, count);
        res = alloc_node(p, AST_CONCAT);
        p->nodes[res].child_start = start;
        p->nodes[res].child_count = count;
    }
    if (items != stack_buf) free(items);
    return res;
}

static int parse_alt(Parser *p) {
    int stack_buf[32];
    int *branches = stack_buf;
    int count = 0, cap = 32;
    for (;;) {
        int br = parse_concat(p);
        if (count == cap) {
            cap *= 2;
            int *next = (int *)malloc((size_t)cap * sizeof(int));
            memcpy(next, branches, (size_t)count * sizeof(int));
            if (branches != stack_buf) free(branches);
            branches = next;
        }
        branches[count++] = br;
        if (p->pos < p->len && p->pat[p->pos] == '|') p->pos++;
        else break;
    }
    int res;
    if (count == 1) res = branches[0];
    else {
        int start = push_child_list(p, branches, count);
        res = alloc_node(p, AST_ALT);
        p->nodes[res].child_start = start;
        p->nodes[res].child_count = count;
    }
    if (branches != stack_buf) free(branches);
    return res;
}

typedef struct {
    uint8_t op;
    uint8_t byte_val;
    uint16_t slot_or_cls;
    int32_t out1;
    int32_t out2;
} NfaInst;

typedef struct {
    NfaInst *insts;
    int len;
    int cap;
    Bitmap256 *classes;
    int cls_len;
    int cls_cap;
} NfaBuilder;

static int nfa_emit(NfaBuilder *b, uint8_t op, int32_t out1, int32_t out2) {
    if (b->len == b->cap) {
        b->cap = b->cap ? b->cap * 2 : 128;
        b->insts = (NfaInst *)realloc(b->insts, (size_t)b->cap * sizeof(NfaInst));
    }
    int id = b->len++;
    b->insts[id].op = op;
    b->insts[id].byte_val = 0;
    b->insts[id].slot_or_cls = 0;
    b->insts[id].out1 = out1;
    b->insts[id].out2 = out2;
    return id;
}

static uint16_t nfa_add_class(NfaBuilder *b, const Bitmap256 *bm) {
    for (int i = 0; i < b->cls_len; i++) {
        if (memcmp(&b->classes[i], bm, sizeof(Bitmap256)) == 0) return (uint16_t)i;
    }
    if (b->cls_len == b->cls_cap) {
        b->cls_cap = b->cls_cap ? b->cls_cap * 2 : 16;
        b->classes = (Bitmap256 *)realloc(b->classes, (size_t)b->cls_cap * sizeof(Bitmap256));
    }
    int id = b->cls_len++;
    b->classes[id] = *bm;
    return (uint16_t)id;
}

typedef struct { int start; int end; } Frag;

// Compiles AST into Thompson NFA (`reverse == 1` reverses concatenations and omits SAVE/ASSERT for reverse start-finding).
static Frag compile_ast(const Parser *p, NfaBuilder *b, int node_id, int reverse, int with_saves) {
    const AstNode *n = &p->nodes[node_id];
    switch (n->kind) {
        case AST_EMPTY: {
            int s = nfa_emit(b, OP_JMP, -1, -1);
            return (Frag){s, s};
        }
        case AST_BYTE: {
            int s = nfa_emit(b, OP_BYTE, -1, -1);
            b->insts[s].byte_val = n->byte_val;
            return (Frag){s, s};
        }
        case AST_CLASS: {
            uint16_t cid = nfa_add_class(b, &n->cls);
            int s = nfa_emit(b, OP_CLASS, -1, -1);
            b->insts[s].slot_or_cls = cid;
            return (Frag){s, s};
        }
        case AST_ASSERT: {
            if (reverse) {
                int s = nfa_emit(b, OP_JMP, -1, -1);
                return (Frag){s, s};
            }
            int s = nfa_emit(b, OP_ASSERT, -1, -1);
            b->insts[s].byte_val = n->assert_kind;
            return (Frag){s, s};
        }
        case AST_GROUP: {
            Frag inner = compile_ast(p, b, n->child_start, reverse, with_saves);
            if (!with_saves || reverse || n->group_id >= RX_MAX_GROUPS) return inner;
            int s_open = nfa_emit(b, OP_SAVE, inner.start, -1);
            b->insts[s_open].slot_or_cls = (uint16_t)(2 * n->group_id);
            int s_close = nfa_emit(b, OP_SAVE, -1, -1);
            b->insts[s_close].slot_or_cls = (uint16_t)(2 * n->group_id + 1);
            b->insts[inner.end].out1 = s_close;
            return (Frag){s_open, s_close};
        }
        case AST_CONCAT: {
            int cnt = n->child_count;
            int first_idx = reverse ? (cnt - 1) : 0;
            Frag cur = compile_ast(p, b, p->children[n->child_start + first_idx], reverse, with_saves);
            for (int k = 1; k < cnt; k++) {
                int idx = reverse ? (cnt - 1 - k) : k;
                Frag nxt = compile_ast(p, b, p->children[n->child_start + idx], reverse, with_saves);
                b->insts[cur.end].out1 = nxt.start;
                cur.end = nxt.end;
            }
            return cur;
        }
        case AST_ALT: {
            int cnt = n->child_count;
            int end_jmp = nfa_emit(b, OP_JMP, -1, -1);
            Frag last = compile_ast(p, b, p->children[n->child_start + cnt - 1], reverse, with_saves);
            b->insts[last.end].out1 = end_jmp;
            int cur_start = last.start;
            for (int k = cnt - 2; k >= 0; k--) {
                Frag br = compile_ast(p, b, p->children[n->child_start + k], reverse, with_saves);
                b->insts[br.end].out1 = end_jmp;
                cur_start = nfa_emit(b, OP_SPLIT, br.start, cur_start);
            }
            return (Frag){cur_start, end_jmp};
        }
        case AST_REPEAT: {
            int rmin = n->rep_min;
            int rmax = n->rep_max;
            int greedy = reverse ? 1 : n->greedy;
            if (rmax == 0) {
                int s = nfa_emit(b, OP_JMP, -1, -1);
                return (Frag){s, s};
            }
            Frag acc = {-1, -1};
            for (int i = 0; i < rmin; i++) {
                Frag f = compile_ast(p, b, n->child_start, reverse, with_saves);
                if (acc.start < 0) acc = f;
                else { b->insts[acc.end].out1 = f.start; acc.end = f.end; }
            }
            if (rmax < 0) {
                if (rmin == 0) {
                    int end_jmp = nfa_emit(b, OP_JMP, -1, -1);
                    Frag body = compile_ast(p, b, n->child_start, reverse, with_saves);
                    int split = greedy
                        ? nfa_emit(b, OP_SPLIT, body.start, end_jmp)
                        : nfa_emit(b, OP_SPLIT, end_jmp, body.start);
                    b->insts[body.end].out1 = split;
                    return (Frag){split, end_jmp};
                } else {
                    // acc already matched rmin copies; loop 0 or more extra copies via a fresh body or tail split:
                    int end_jmp = nfa_emit(b, OP_JMP, -1, -1);
                    Frag body = compile_ast(p, b, n->child_start, reverse, with_saves);
                    int split = greedy
                        ? nfa_emit(b, OP_SPLIT, body.start, end_jmp)
                        : nfa_emit(b, OP_SPLIT, end_jmp, body.start);
                    b->insts[acc.end].out1 = split;
                    b->insts[body.end].out1 = split;
                    return (Frag){acc.start, end_jmp};
                }
            }
            for (int i = rmin; i < rmax; i++) {
                int end_jmp = nfa_emit(b, OP_JMP, -1, -1);
                Frag body = compile_ast(p, b, n->child_start, reverse, with_saves);
                int split = greedy
                    ? nfa_emit(b, OP_SPLIT, body.start, end_jmp)
                    : nfa_emit(b, OP_SPLIT, end_jmp, body.start);
                b->insts[body.end].out1 = end_jmp;
                if (acc.start < 0) acc = (Frag){split, end_jmp};
                else { b->insts[acc.end].out1 = split; acc.end = end_jmp; }
            }
            return acc;
        }
    }
    int s = nfa_emit(b, OP_JMP, -1, -1);
    return (Frag){s, s};
}

struct RxRegex {
    int num_groups;
    int has_assertions;
    int start_bol;
    // Forward NFA (with SAVE for PikeVM) & DFA-clean Forward/Reverse NFAs
    NfaInst *vm_insts;
    int vm_len;
    int vm_start;
    Bitmap256 *classes;
    int cls_len;

    NfaInst *fwd_insts;
    int fwd_len;
    int fwd_start;

    NfaInst *rev_insts;
    int rev_len;
    int rev_start;

    uint8_t byte_cls[256];
    int num_byte_cls;
    uint8_t cls_rep[256];

    // Prefilter metadata
    int pre_mode;
    int word_left;
    int word_right;
    int lit_count;
    uint8_t lits[RX_MAX_LITS][RX_MAX_LIT_LEN];
    uint8_t lit_lens[RX_MAX_LITS];
    int fixed_offset; // for PRE_FIXED_INNER
    // Teddy nibble masks (16 bytes each: bucket bit k set if nibble can appear at pos 0 / pos 1)
    uint8_t teddy_lo0[16];
    uint8_t teddy_hi0[16];
    uint8_t teddy_lo1[16];
    uint8_t teddy_hi1[16];
    int teddy_two_byte;
    uint8_t bucket_lits[8][RX_MAX_LITS];
    uint8_t bucket_cnt[8];

    // Start-state range skip (1..2 contiguous byte ranges)
    int start_ranges;
    uint8_t sr_lo0, sr_hi0, sr_lo1, sr_hi1;

    // One-Pass unambiguous capture DFA
    int onepass_ok;
    int onepass_states;
    uint64_t *onepass_table;
    uint8_t *onepass_has_match;
    uint8_t *onepass_match_wins;
    uint32_t *onepass_match_saves;
};

typedef struct {
    int32_t *nfa_off;
    int32_t *nfa_len;
    int32_t *nfa_pool;
    int pool_used;
    int pool_cap;
    uint8_t *is_match;
    uint8_t *spawn_mode;
    uint8_t *first_match;
    int state_count;
    int32_t trans[RX_DFA_TABLE_SIZE];
} LazyDfa;

struct RxScratch {
    LazyDfa fwd;
    LazyDfa rev;
    // Scratch arrays for NFA subset construction & PikeVM
    int32_t *curr_states;
    int32_t *next_states;
    uint32_t *visited;
    uint32_t visit_gen;
    ptrdiff_t *vm_curr_slots;
    ptrdiff_t *vm_next_slots;
};

static int ast_has_assertions(const Parser *p, int id) {
    const AstNode *n = &p->nodes[id];
    if (n->kind == AST_ASSERT) return 1;
    if (n->kind == AST_GROUP || n->kind == AST_REPEAT) return ast_has_assertions(p, n->child_start);
    if (n->kind == AST_CONCAT || n->kind == AST_ALT) {
        for (int i = 0; i < n->child_count; i++) {
            if (ast_has_assertions(p, p->children[n->child_start + i])) return 1;
        }
    }
    return 0;
}

// Computes exact (min_len, max_len) in bytes of an AST node (`max_len = -1` if unbounded).
static void ast_len_bounds(const Parser *p, int id, int *out_min, int *out_max) {
    const AstNode *n = &p->nodes[id];
    switch (n->kind) {
        case AST_EMPTY: case AST_ASSERT: *out_min = 0; *out_max = 0; return;
        case AST_BYTE: case AST_CLASS: *out_min = 1; *out_max = 1; return;
        case AST_GROUP: ast_len_bounds(p, n->child_start, out_min, out_max); return;
        case AST_REPEAT: {
            int cmin, cmax;
            ast_len_bounds(p, n->child_start, &cmin, &cmax);
            *out_min = cmin * n->rep_min;
            *out_max = (n->rep_max < 0 || cmax < 0) ? -1 : cmax * n->rep_max;
            return;
        }
        case AST_CONCAT: {
            int smin = 0, smax = 0;
            for (int i = 0; i < n->child_count; i++) {
                int cmin, cmax;
                ast_len_bounds(p, p->children[n->child_start + i], &cmin, &cmax);
                smin += cmin;
                smax = (smax < 0 || cmax < 0) ? -1 : (smax + cmax);
            }
            *out_min = smin; *out_max = smax;
            return;
        }
        case AST_ALT: {
            int bmin = 0x7fffffff, bmax = 0;
            for (int i = 0; i < n->child_count; i++) {
                int cmin, cmax;
                ast_len_bounds(p, p->children[n->child_start + i], &cmin, &cmax);
                if (cmin < bmin) bmin = cmin;
                if (bmax < 0 || cmax < 0) bmax = -1;
                else if (cmax > bmax) bmax = cmax;
            }
            *out_min = bmin; *out_max = bmax;
            return;
        }
    }
    *out_min = 0; *out_max = -1;
}

static int extract_exact_bytes(const Parser *p, int id, uint8_t *buf, int max_len) {
    const AstNode *n = &p->nodes[id];
    if (n->kind == AST_GROUP) return extract_exact_bytes(p, n->child_start, buf, max_len);
    if (n->kind == AST_BYTE) {
        if (max_len < 1) return -1;
        buf[0] = n->byte_val;
        return 1;
    }
    if (n->kind == AST_CONCAT) {
        int pos = 0;
        for (int i = 0; i < n->child_count; i++) {
            int got = extract_exact_bytes(p, p->children[n->child_start + i], buf + pos, max_len - pos);
            if (got < 0) return -1;
            pos += got;
        }
        return pos;
    }
    return -1;
}

static void init_teddy_masks(RxRegex *re) {
    memset(re->teddy_lo0, 0, 16);
    memset(re->teddy_hi0, 0, 16);
    memset(re->teddy_lo1, 0, 16);
    memset(re->teddy_hi1, 0, 16);
    memset(re->bucket_cnt, 0, sizeof(re->bucket_cnt));
    int min_len = 255;
    for (int i = 0; i < re->lit_count; i++) {
        if (re->lit_lens[i] < min_len) min_len = re->lit_lens[i];
    }
    re->teddy_two_byte = min_len >= 2 ? 1 : 0;
    for (int i = 0; i < re->lit_count; i++) {
        int bkt = i & 7;
        uint8_t bit = (uint8_t)(1u << bkt);
        re->bucket_lits[bkt][re->bucket_cnt[bkt]++] = (uint8_t)i;
        uint8_t b0 = re->lits[i][0];
        re->teddy_lo0[b0 & 0x0f] |= bit;
        re->teddy_hi0[b0 >> 4] |= bit;
        if (re->teddy_two_byte) {
            uint8_t b1 = re->lits[i][1];
            re->teddy_lo1[b1 & 0x0f] |= bit;
            re->teddy_hi1[b1 >> 4] |= bit;
        }
    }
}

static void analyze_prefilter(const Parser *p, int root, RxRegex *re) {
    re->pre_mode = PRE_NONE;
    int core = root;
    while (p->nodes[core].kind == AST_GROUP) core = p->nodes[core].child_start;

    // Unwrap optional outer \b ... \b around a core node
    if (p->nodes[core].kind == AST_CONCAT && p->nodes[core].child_count >= 2) {
        int cs = p->nodes[core].child_start;
        int cnt = p->nodes[core].child_count;
        int first = p->children[cs];
        int last = p->children[cs + cnt - 1];
        int wl = (p->nodes[first].kind == AST_ASSERT && p->nodes[first].assert_kind == ASSERT_WORD);
        int wr = (p->nodes[last].kind == AST_ASSERT && p->nodes[last].assert_kind == ASSERT_WORD);
        if ((wl || wr) && re->num_groups == 1) {
            int s_idx = wl ? 1 : 0;
            int e_idx = wr ? (cnt - 1) : cnt;
            if (e_idx - s_idx == 1) {
                int inner = p->children[cs + s_idx];
                while (p->nodes[inner].kind == AST_GROUP) inner = p->nodes[inner].child_start;
                uint8_t tmp[RX_MAX_LIT_LEN];
                int n = extract_exact_bytes(p, inner, tmp, RX_MAX_LIT_LEN);
                if (n >= 1) {
                    re->pre_mode = PRE_EXACT_LIT;
                    re->word_left = wl; re->word_right = wr;
                    re->lit_count = 1; re->lit_lens[0] = (uint8_t)n;
                    memcpy(re->lits[0], tmp, (size_t)n);
                    return;
                }
                if (p->nodes[inner].kind == AST_ALT && p->nodes[inner].child_count <= RX_MAX_LITS) {
                    int acnt = p->nodes[inner].child_count;
                    int acs = p->nodes[inner].child_start;
                    int ok = 1;
                    for (int i = 0; i < acnt; i++) {
                        int m = extract_exact_bytes(p, p->children[acs + i], re->lits[i], RX_MAX_LIT_LEN);
                        if (m < 1) { ok = 0; break; }
                        re->lit_lens[i] = (uint8_t)m;
                    }
                    if (ok) {
                        re->pre_mode = PRE_MULTI_LIT;
                        re->word_left = wl; re->word_right = wr;
                        re->lit_count = acnt;
                        init_teddy_masks(re);
                        return;
                    }
                }
            }
        }
    }

    if (re->num_groups == 1 && !re->has_assertions) {
        uint8_t tmp[RX_MAX_LIT_LEN];
        int n = extract_exact_bytes(p, core, tmp, RX_MAX_LIT_LEN);
        if (n >= 1) {
            re->pre_mode = PRE_EXACT_LIT;
            re->lit_count = 1; re->lit_lens[0] = (uint8_t)n;
            memcpy(re->lits[0], tmp, (size_t)n);
            return;
        }
        if (p->nodes[core].kind == AST_ALT && p->nodes[core].child_count <= RX_MAX_LITS) {
            int acnt = p->nodes[core].child_count;
            int acs = p->nodes[core].child_start;
            int ok = 1;
            for (int i = 0; i < acnt; i++) {
                int m = extract_exact_bytes(p, p->children[acs + i], re->lits[i], RX_MAX_LIT_LEN);
                if (m < 1) { ok = 0; break; }
                re->lit_lens[i] = (uint8_t)m;
            }
            if (ok) {
                re->pre_mode = PRE_MULTI_LIT;
                re->lit_count = acnt;
                init_teddy_masks(re);
                return;
            }
        }
    }

    // Check top-level CONCAT for BOL anchor or fixed-offset literal run (e.g. `[2026-...Z] `)
    if (p->nodes[core].kind == AST_CONCAT) {
        int cs = p->nodes[core].child_start;
        int cnt = p->nodes[core].child_count;
        if (cnt > 0 && p->nodes[p->children[cs]].kind == AST_ASSERT && p->nodes[p->children[cs]].assert_kind == ASSERT_BOL) {
            re->start_bol = 1;
        }
        int prefix_exact = 0;
        int best_len = 0, best_off = 0;
        uint8_t best_lit[RX_MAX_LIT_LEN];
        int cur_len = 0, cur_off = 0;
        uint8_t cur_lit[RX_MAX_LIT_LEN];

        for (int i = 0; i < cnt; i++) {
            int cid = p->children[cs + i];
            const AstNode *cn = &p->nodes[cid];
            if (cn->kind == AST_BYTE && prefix_exact >= 0 && cur_len < RX_MAX_LIT_LEN) {
                if (cur_len == 0) cur_off = prefix_exact;
                cur_lit[cur_len++] = cn->byte_val;
                if (cur_len > best_len) {
                    best_len = cur_len;
                    best_off = cur_off;
                    memcpy(best_lit, cur_lit, (size_t)cur_len);
                }
                prefix_exact += 1;
            } else {
                cur_len = 0;
                int cmin, cmax;
                ast_len_bounds(p, cid, &cmin, &cmax);
                if (prefix_exact >= 0 && cmin == cmax && cmax >= 0 && prefix_exact + cmax <= 256) {
                    prefix_exact += cmax;
                } else {
                    prefix_exact = -1;
                }
            }
        }
        if (best_len >= 2 || (best_len == 1 && best_off == 0)) {
            re->pre_mode = PRE_FIXED_INNER;
            re->lit_count = 1;
            re->lit_lens[0] = (uint8_t)best_len;
            memcpy(re->lits[0], best_lit, (size_t)best_len);
            re->fixed_offset = best_off;
        }
    }
}

static void build_byte_classes(RxRegex *re) {
    // Partition 0..255 by indistinguishable signatures across fwd_insts and classes
    uint64_t sig_lo[256] = {0}, sig_hi[256] = {0};
    int bit = 0;
    for (int i = 0; i < re->fwd_len && bit < 128; i++) {
        const NfaInst *in = &re->fwd_insts[i];
        if (in->op == OP_BYTE) {
            if (bit < 64) sig_lo[in->byte_val] |= 1ull << bit;
            else sig_hi[in->byte_val] |= 1ull << (bit - 64);
            bit++;
        } else if (in->op == OP_CLASS) {
            const Bitmap256 *bm = &re->classes[in->slot_or_cls];
            for (int c = 0; c < 256; c++) {
                if (bm_test(bm, (uint8_t)c)) {
                    if (bit < 64) sig_lo[c] |= 1ull << bit;
                    else sig_hi[c] |= 1ull << (bit - 64);
                }
            }
            bit++;
        }
    }
    if (bit >= 128) {
        re->num_byte_cls = 256;
        for (int c = 0; c < 256; c++) { re->byte_cls[c] = (uint8_t)c; re->cls_rep[c] = (uint8_t)c; }
        return;
    }
    int ncls = 0;
    uint64_t rep_lo[256], rep_hi[256];
    for (int c = 0; c < 256; c++) {
        int found = -1;
        for (int k = 0; k < ncls; k++) {
            if (rep_lo[k] == sig_lo[c] && rep_hi[k] == sig_hi[c]) { found = k; break; }
        }
        if (found < 0) {
            found = ncls++;
            rep_lo[found] = sig_lo[c];
            rep_hi[found] = sig_hi[c];
            re->cls_rep[found] = (uint8_t)c;
        }
        re->byte_cls[c] = (uint8_t)found;
    }
    re->num_byte_cls = ncls;
}

static int dfa_eps_closure(const NfaInst *insts, int pc, uint32_t gen, uint32_t *visited,
                           int32_t *out_list, int *out_cnt, int truncate_on_match);

static void build_start_ranges(RxRegex *re) {
    if (re->has_assertions || re->fwd_len > 512) return;
    uint32_t visited[512] = {0};
    int32_t list[512];
    int cnt = 0;
    dfa_eps_closure(re->fwd_insts, re->fwd_start, 1, visited, list, &cnt, 1);
    uint8_t active[256] = {0};
    for (int i = 0; i < cnt; i++) {
        const NfaInst *in = &re->fwd_insts[list[i]];
        if (in->op == OP_MATCH) return;
        if (in->op == OP_BYTE) active[in->byte_val] = 1;
        else if (in->op == OP_CLASS) {
            const Bitmap256 *bm = &re->classes[in->slot_or_cls];
            for (int c = 0; c < 256; c++) if (bm_test(bm, (uint8_t)c)) active[c] = 1;
        }
    }
    int rcnt = 0, c = 0;
    while (c < 256) {
        if (active[c]) {
            uint8_t s = (uint8_t)c;
            while (c + 1 < 256 && active[c + 1]) c++;
            uint8_t e = (uint8_t)c;
            if (rcnt == 0) { re->sr_lo0 = s; re->sr_hi0 = e; rcnt = 1; }
            else if (rcnt == 1) { re->sr_lo1 = s; re->sr_hi1 = e; rcnt = 2; }
            else return;
        }
        c++;
    }
    re->start_ranges = rcnt;
}

static void build_onepass(RxRegex *re) {
    if (re->has_assertions || re->vm_len <= 0 || re->vm_len > 256) return;
    int32_t entry_pcs[128];
    int32_t pc_to_sid[256];
    for (int i = 0; i < 256; i++) pc_to_sid[i] = -1;
    entry_pcs[0] = re->vm_start;
    pc_to_sid[re->vm_start] = 0;
    int num_states = 1;
    for (int i = 0; i < re->vm_len; i++) {
        uint8_t op = re->vm_insts[i].op;
        if (op == OP_BYTE || op == OP_CLASS) {
            int nxt = re->vm_insts[i].out1;
            if (nxt >= 0 && pc_to_sid[nxt] < 0) {
                if (num_states >= 128) return;
                pc_to_sid[nxt] = num_states;
                entry_pcs[num_states++] = nxt;
            }
        }
    }
    uint64_t *table = (uint64_t *)malloc((size_t)num_states * 256u * sizeof(uint64_t));
    for (int i = 0; i < num_states * 256; i++) table[i] = 0xffffull;
    uint8_t *has_m = (uint8_t *)calloc((size_t)num_states, 1);
    uint8_t *wins = (uint8_t *)calloc((size_t)num_states, 1);
    uint32_t *msaves = (uint32_t *)calloc((size_t)num_states, sizeof(uint32_t));

    int32_t stk_pc[256];
    int stk_cnt[256];
    uint32_t stk_sv[256];
    uint8_t visited[256];

    for (int sid = 0; sid < num_states; sid++) {
        memset(visited, 0, (size_t)re->vm_len);
        stk_pc[0] = entry_pcs[sid]; stk_cnt[0] = 0; stk_sv[0] = 0;
        int sp = 1, saw_cons = 0, base = sid * 256;
        while (sp > 0) {
            --sp;
            int pc = stk_pc[sp], scnt = stk_cnt[sp];
            uint32_t sbits = stk_sv[sp];
            if (visited[pc]) goto abort_op;
            visited[pc] = 1;
            const NfaInst *in = &re->vm_insts[pc];
            if (in->op == OP_JMP) {
                stk_pc[sp] = in->out1; stk_cnt[sp] = scnt; stk_sv[sp] = sbits; sp++;
            } else if (in->op == OP_SPLIT) {
                if (sp + 2 > 256) goto abort_op;
                stk_pc[sp] = in->out2; stk_cnt[sp] = scnt; stk_sv[sp] = sbits;
                stk_pc[sp + 1] = in->out1; stk_cnt[sp + 1] = scnt; stk_sv[sp + 1] = sbits;
                sp += 2;
            } else if (in->op == OP_SAVE) {
                if (scnt >= 4) goto abort_op;
                uint32_t nb = sbits | (((uint32_t)in->slot_or_cls + 1u) << (scnt * 8));
                stk_pc[sp] = in->out1; stk_cnt[sp] = scnt + 1; stk_sv[sp] = nb; sp++;
            } else if (in->op == OP_ASSERT) {
                goto abort_op;
            } else if (in->op == OP_MATCH) {
                has_m[sid] = 1; msaves[sid] = sbits;
                if (!saw_cons) wins[sid] = 1;
                sp = 0;
            } else if (in->op == OP_BYTE) {
                saw_cons = 1;
                int c = in->byte_val;
                if ((table[base + c] & 0xffffull) != 0xffffull) goto abort_op;
                table[base + c] = (uint64_t)pc_to_sid[in->out1] | ((uint64_t)sbits << 16);
            } else if (in->op == OP_CLASS) {
                saw_cons = 1;
                const Bitmap256 *bm = &re->classes[in->slot_or_cls];
                uint64_t entry = (uint64_t)pc_to_sid[in->out1] | ((uint64_t)sbits << 16);
                for (int c = 0; c < 256; c++) {
                    if (bm_test(bm, (uint8_t)c)) {
                        if ((table[base + c] & 0xffffull) != 0xffffull) goto abort_op;
                        table[base + c] = entry;
                    }
                }
            }
        }
    }
    re->onepass_ok = 1;
    re->onepass_states = num_states;
    re->onepass_table = table;
    re->onepass_has_match = has_m;
    re->onepass_match_wins = wins;
    re->onepass_match_saves = msaves;
    return;
abort_op:
    free(table); free(has_m); free(wins); free(msaves);
}

static inline void apply_saves_c(uint32_t packed, ptrdiff_t pos, ptrdiff_t *slots) {
    while (packed) {
        slots[(packed & 0xffu) - 1u] = pos;
        packed >>= 8;
    }
}

static int onepass_exec_anchored(const RxRegex *re, const uint8_t * restrict text,
                                 size_t start_pos, size_t limit_end, ptrdiff_t * restrict out_slots) {
    int nslots = re->num_groups * 2;
    ptrdiff_t work[RX_MAX_GROUPS * 2];
    for (int i = 0; i < nslots; i++) { work[i] = -1; out_slots[i] = -1; }
    work[0] = (ptrdiff_t)start_pos;
    int matched = 0, sid = 0;
    size_t pos = start_pos;
    const uint64_t * restrict tab = re->onepass_table;
    while (pos < limit_end) {
        if (re->onepass_has_match[sid]) {
            memcpy(out_slots, work, (size_t)nslots * sizeof(ptrdiff_t));
            apply_saves_c(re->onepass_match_saves[sid], (ptrdiff_t)pos, out_slots);
            matched = 1;
            if (re->onepass_match_wins[sid]) return 1;
        }
        uint64_t entry = tab[(sid << 8) | text[pos]];
        int next_sid = (int)(entry & 0xffffull);
        if (next_sid == 0xffff) return matched;
        uint32_t saves = (uint32_t)(entry >> 16);
        if (saves) apply_saves_c(saves, (ptrdiff_t)pos, work);
        sid = next_sid;
        pos++;
    }
    if (re->onepass_has_match[sid]) {
        memcpy(out_slots, work, (size_t)nslots * sizeof(ptrdiff_t));
        apply_saves_c(re->onepass_match_saves[sid], (ptrdiff_t)pos, out_slots);
        matched = 1;
    }
    return matched;
}

RxRegex *rx_compile(const uint8_t *pat, size_t pat_len) {
    Parser p;
    memset(&p, 0, sizeof(p));
    p.pat = pat;
    p.len = pat_len;
    if (pat_len >= 4 && memcmp(pat, "(?i)", 4) == 0) {
        p.case_insens = 1;
        p.pos = 4;
    }
    int root = parse_alt(&p);

    RxRegex *re = (RxRegex *)calloc(1, sizeof(RxRegex));
    re->num_groups = p.num_groups + 1;
    if (re->num_groups > RX_MAX_GROUPS) re->num_groups = RX_MAX_GROUPS;
    re->has_assertions = ast_has_assertions(&p, root);
    analyze_prefilter(&p, root, re);

    NfaBuilder b_vm = {0}, b_fwd = {0}, b_rev = {0};
    int s0 = nfa_emit(&b_vm, OP_SAVE, -1, -1);
    b_vm.insts[s0].slot_or_cls = 0;
    Frag f_vm = compile_ast(&p, &b_vm, root, 0, 1);
    b_vm.insts[s0].out1 = f_vm.start;
    int s1 = nfa_emit(&b_vm, OP_SAVE, -1, -1);
    b_vm.insts[s1].slot_or_cls = 1;
    b_vm.insts[f_vm.end].out1 = s1;
    int m_vm = nfa_emit(&b_vm, OP_MATCH, -1, -1);
    b_vm.insts[s1].out1 = m_vm;

    re->vm_insts = b_vm.insts;
    re->vm_len = b_vm.len;
    re->vm_start = s0;
    re->classes = b_vm.classes;
    re->cls_len = b_vm.cls_len;

    b_fwd.classes = re->classes; b_fwd.cls_len = re->cls_len; b_fwd.cls_cap = b_vm.cls_cap;
    Frag f_fwd = compile_ast(&p, &b_fwd, root, 0, 0);
    int m_fwd = nfa_emit(&b_fwd, OP_MATCH, -1, -1);
    b_fwd.insts[f_fwd.end].out1 = m_fwd;
    re->fwd_insts = b_fwd.insts;
    re->fwd_len = b_fwd.len;
    re->fwd_start = f_fwd.start;
    re->classes = b_fwd.classes;
    re->cls_len = b_fwd.cls_len;

    b_rev.classes = re->classes; b_rev.cls_len = re->cls_len; b_rev.cls_cap = b_fwd.cls_cap;
    Frag f_rev = compile_ast(&p, &b_rev, root, 1, 0);
    int m_rev = nfa_emit(&b_rev, OP_MATCH, -1, -1);
    b_rev.insts[f_rev.end].out1 = m_rev;
    re->rev_insts = b_rev.insts;
    re->rev_len = b_rev.len;
    re->rev_start = f_rev.start;
    re->classes = b_rev.classes;
    re->cls_len = b_rev.cls_len;

    build_byte_classes(re);
    build_start_ranges(re);
    build_onepass(re);
    free(p.nodes);
    free(p.children);
    return re;
}

void rx_free(RxRegex *re) {
    if (!re) return;
    free(re->vm_insts);
    free(re->fwd_insts);
    free(re->rev_insts);
    free(re->classes);
    free(re->onepass_table);
    free(re->onepass_has_match);
    free(re->onepass_match_wins);
    free(re->onepass_match_saves);
    free(re);
}

int rx_num_groups(const RxRegex *re) { return re->num_groups; }

static void dfa_init(LazyDfa *d) {
    d->nfa_off = (int32_t *)malloc(RX_DFA_CAP * sizeof(int32_t));
    d->nfa_len = (int32_t *)malloc(RX_DFA_CAP * sizeof(int32_t));
    d->pool_cap = 4096;
    d->nfa_pool = (int32_t *)malloc((size_t)d->pool_cap * sizeof(int32_t));
    d->is_match = (uint8_t *)malloc(RX_DFA_CAP);
    d->spawn_mode = (uint8_t *)malloc(RX_DFA_CAP);
    d->first_match = (uint8_t *)malloc(RX_DFA_CAP);
    d->state_count = 0;
    d->pool_used = 0;
}

static void dfa_reset(LazyDfa *d) {
    if (d->state_count > 0) {
        memset(d->trans, 0xff, (size_t)d->state_count * 256u * sizeof(int32_t));
    }
    d->state_count = 1; // 0 unused so (sid << 8) > 0
    memset(d->trans, 0xff, 256u * sizeof(int32_t));
    d->pool_used = 0;
}

RxScratch *rx_scratch_new(const RxRegex *re) {
    RxScratch *sc = (RxScratch *)calloc(1, sizeof(RxScratch));
    dfa_init(&sc->fwd);
    dfa_init(&sc->rev);
    int max_nfa = re->vm_len + re->fwd_len + re->rev_len + 16;
    sc->curr_states = (int32_t *)malloc((size_t)max_nfa * sizeof(int32_t));
    sc->next_states = (int32_t *)malloc((size_t)max_nfa * sizeof(int32_t));
    sc->visited = (uint32_t *)calloc((size_t)max_nfa, sizeof(uint32_t));
    sc->visit_gen = 1;
    int slots = re->num_groups * 2;
    sc->vm_curr_slots = (ptrdiff_t *)malloc((size_t)max_nfa * (size_t)slots * sizeof(ptrdiff_t));
    sc->vm_next_slots = (ptrdiff_t *)malloc((size_t)max_nfa * (size_t)slots * sizeof(ptrdiff_t));
    return sc;
}

void rx_scratch_free(RxScratch *sc) {
    if (!sc) return;
    free(sc->fwd.nfa_off); free(sc->fwd.nfa_len); free(sc->fwd.nfa_pool);
    free(sc->fwd.is_match); free(sc->fwd.spawn_mode); free(sc->fwd.first_match);
    free(sc->rev.nfa_off); free(sc->rev.nfa_len); free(sc->rev.nfa_pool);
    free(sc->rev.is_match); free(sc->rev.spawn_mode); free(sc->rev.first_match);
    free(sc->curr_states); free(sc->next_states); free(sc->visited);
    free(sc->vm_curr_slots); free(sc->vm_next_slots);
    free(sc);
}

static inline uint32_t next_gen(RxScratch *sc, int max_nfa) {
    uint32_t g = ++sc->visit_gen;
    if (RX_UNLIKELY(g == 0)) {
        memset(sc->visited, 0, (size_t)max_nfa * sizeof(uint32_t));
        g = sc->visit_gen = 1;
    }
    return g;
}

// Ordered epsilon closure for DFA subset construction (`truncate_on_match == 1` for forward leftmost-first, `0` for reverse longest).
static int dfa_eps_closure(const NfaInst *insts, int pc, uint32_t gen, uint32_t *visited,
                           int32_t *out_list, int *out_cnt, int truncate_on_match) {
    int stack[256];
    int sp = 0;
    stack[sp++] = pc;
    while (sp > 0) {
        int id = stack[--sp];
        if (visited[id] == gen) continue;
        visited[id] = gen;
        const NfaInst *in = &insts[id];
        if (in->op == OP_JMP) {
            stack[sp++] = in->out1;
        } else if (in->op == OP_SPLIT) {
            stack[sp++] = in->out2;
            stack[sp++] = in->out1;
        } else {
            out_list[(*out_cnt)++] = id;
            if (in->op == OP_MATCH && truncate_on_match) return 1;
        }
    }
    return 0;
}

static int dfa_intern_state(LazyDfa *d, const NfaInst *insts, const int32_t *list, int cnt, int parent_spawn) {
    int has_m = 0, first_m = (cnt > 0 && insts[list[0]].op == OP_MATCH) ? 1 : 0;
    // Strip OP_MATCH from stored continuation list (OP_MATCH consumes no future bytes)
    int32_t filtered[512];
    int fcnt = 0;
    for (int i = 0; i < cnt; i++) {
        if (insts[list[i]].op == OP_MATCH) has_m = 1;
        else if (fcnt < 512) filtered[fcnt++] = list[i];
    }
    if (first_m) return -1000; // immediate stop-match sentinel
    if (fcnt == 0) return has_m ? -1000 : -2000; // -1000 stop-match, -2000 dead
    uint8_t next_spawn = (parent_spawn && !has_m) ? 1 : 0;

    for (int sid = 1; sid < d->state_count; sid++) {
        if (d->nfa_len[sid] == fcnt && d->is_match[sid] == (uint8_t)has_m && d->spawn_mode[sid] == next_spawn &&
            memcmp(&d->nfa_pool[d->nfa_off[sid]], filtered, (size_t)fcnt * sizeof(int32_t)) == 0) {
            return sid;
        }
    }
    if (d->state_count >= RX_DFA_CAP) return -3000; // cache full -> fallback
    if (d->pool_used + fcnt > d->pool_cap) {
        while (d->pool_used + fcnt > d->pool_cap) d->pool_cap *= 2;
        d->nfa_pool = (int32_t *)realloc(d->nfa_pool, (size_t)d->pool_cap * sizeof(int32_t));
    }
    int sid = d->state_count++;
    d->nfa_off[sid] = d->pool_used;
    d->nfa_len[sid] = fcnt;
    memcpy(&d->nfa_pool[d->pool_used], filtered, (size_t)fcnt * sizeof(int32_t));
    d->pool_used += fcnt;
    d->is_match[sid] = (uint8_t)has_m;
    d->spawn_mode[sid] = next_spawn;
    d->first_match[sid] = 0;
    memset(&d->trans[sid * 256], 0xff, 256u * sizeof(int32_t));
    return sid;
}

static int32_t encode_dfa_target(const LazyDfa *d, int intern_res) {
    if (intern_res == -1000) return DFA_STOP_MATCH;
    if (intern_res == -2000) return DFA_DEAD;
    if (intern_res < 0) return -4; // cache overflow
    if (d->is_match[intern_res]) return -(DFA_MATCH_BASE | (intern_res << 8));
    return intern_res << 8;
}

// Builds transitions on cache miss (`spawn_start` comes from `d->spawn_mode[sid]`).
static int32_t dfa_compile_step(const RxRegex *re, RxScratch *sc, LazyDfa *d,
                                const NfaInst *insts, int nfa_len, int nfa_start,
                                int sid, uint8_t byte_val, int truncate_on_match) {
    int spawn_start = d->spawn_mode[sid];
    uint8_t cls_id = re->byte_cls[byte_val];
    uint8_t rep = re->cls_rep[cls_id];
    uint32_t gen = next_gen(sc, nfa_len);
    int out_cnt = 0;
    const int32_t *src = &d->nfa_pool[d->nfa_off[sid]];
    int src_len = d->nfa_len[sid];
    int hit_match = 0;

    for (int i = 0; i < src_len; i++) {
        const NfaInst *in = &insts[src[i]];
        int ok = (in->op == OP_BYTE && in->byte_val == rep) ||
                 (in->op == OP_CLASS && bm_test(&re->classes[in->slot_or_cls], rep));
        if (ok) {
            if (dfa_eps_closure(insts, in->out1, gen, sc->visited, sc->next_states, &out_cnt, truncate_on_match)) {
                hit_match = 1;
                break;
            }
        }
    }
    if (!hit_match && spawn_start) {
        for (int i = 0; i < out_cnt; i++) {
            if (insts[sc->next_states[i]].op == OP_MATCH) { hit_match = 1; break; }
        }
        if (!hit_match) {
            dfa_eps_closure(insts, nfa_start, gen, sc->visited, sc->next_states, &out_cnt, truncate_on_match);
        }
    }

    int target_sid = dfa_intern_state(d, insts, sc->next_states, out_cnt, spawn_start);
    int32_t encoded = encode_dfa_target(d, target_sid);
    if (encoded != -4) {
        int32_t *row = &d->trans[sid * 256];
        for (int c = 0; c < 256; c++) {
            if (re->byte_cls[c] == cls_id) row[c] = encoded;
        }
    }
    return encoded;
}

static inline int check_assert(uint8_t kind, const uint8_t *text, size_t len, size_t pos) {
    switch (kind) {
        case ASSERT_BOL: return pos == 0 || text[pos - 1] == '\n';
        case ASSERT_EOL: return pos == len || text[pos] == '\n';
        case ASSERT_BOS: return pos == 0;
        case ASSERT_EOS: return pos == len;
        case ASSERT_WORD: {
            int l = pos > 0 ? is_word_byte(text[pos - 1]) : 0;
            int r = pos < len ? is_word_byte(text[pos]) : 0;
            return l != r;
        }
        case ASSERT_NOT_WORD: {
            int l = pos > 0 ? is_word_byte(text[pos - 1]) : 0;
            int r = pos < len ? is_word_byte(text[pos]) : 0;
            return l == r;
        }
    }
    return 0;
}

// PikeVM epsilon closure with exact submatch slot propagation
static int vm_add_thread(const RxRegex *re, RxScratch *sc, int pc, const uint8_t *text, size_t len, size_t pos,
                         uint32_t gen, const ptrdiff_t *slots, int nslots, int *next_cnt) {
    const NfaInst *in = &re->vm_insts[pc];
    if (sc->visited[pc] == gen) return 0;
    sc->visited[pc] = gen;
    switch (in->op) {
        case OP_JMP:
            return vm_add_thread(re, sc, in->out1, text, len, pos, gen, slots, nslots, next_cnt);
        case OP_SPLIT:
            if (vm_add_thread(re, sc, in->out1, text, len, pos, gen, slots, nslots, next_cnt)) return 1;
            return vm_add_thread(re, sc, in->out2, text, len, pos, gen, slots, nslots, next_cnt);
        case OP_ASSERT:
            if (!check_assert(in->byte_val, text, len, pos)) return 0;
            return vm_add_thread(re, sc, in->out1, text, len, pos, gen, slots, nslots, next_cnt);
        case OP_SAVE: {
            ptrdiff_t tmp[RX_MAX_GROUPS * 2];
            memcpy(tmp, slots, (size_t)nslots * sizeof(ptrdiff_t));
            tmp[in->slot_or_cls] = (ptrdiff_t)pos;
            return vm_add_thread(re, sc, in->out1, text, len, pos, gen, tmp, nslots, next_cnt);
        }
        default: {
            int idx = (*next_cnt)++;
            sc->next_states[idx] = pc;
            memcpy(&sc->vm_next_slots[(size_t)idx * (size_t)nslots], slots, (size_t)nslots * sizeof(ptrdiff_t));
            return in->op == OP_MATCH ? 1 : 0;
        }
    }
}

static int pikevm_exec(const RxRegex *re, const uint8_t *text, size_t len,
                       size_t start_pos, size_t limit_end, int anchored,
                       RxScratch *sc, ptrdiff_t *out_slots) {
    int nslots = re->num_groups * 2;
    ptrdiff_t init_slots[RX_MAX_GROUPS * 2];
    for (int i = 0; i < nslots; i++) init_slots[i] = -1;

    int curr_cnt = 0;
    int matched = 0;
    for (int i = 0; i < nslots; i++) out_slots[i] = -1;

    for (size_t pos = start_pos; pos <= limit_end; pos++) {
        int next_cnt = 0;
        uint32_t gen = next_gen(sc, re->vm_len);

        if (!matched && (!anchored || pos == start_pos)) {
            // Wait: spawn start threads AFTER existing threads so earlier starts keep priority!
        }
        // Check existing threads first? No, curr_states already hold consuming states from pos - 1;
        // at pos == start_pos, curr_cnt == 0 so we seed start_pos first.
        if (pos == start_pos) {
            int seed_cnt = 0;
            vm_add_thread(re, sc, re->vm_start, text, len, pos, gen, init_slots, nslots, &seed_cnt);
            memcpy(sc->curr_states, sc->next_states, (size_t)seed_cnt * sizeof(int32_t));
            memcpy(sc->vm_curr_slots, sc->vm_next_slots, (size_t)seed_cnt * (size_t)nslots * sizeof(ptrdiff_t));
            curr_cnt = seed_cnt;
        }

        int hit_match_now = 0;
        for (int i = 0; i < curr_cnt; i++) {
            int pc = sc->curr_states[i];
            const ptrdiff_t *sl = &sc->vm_curr_slots[(size_t)i * (size_t)nslots];
            const NfaInst *in = &re->vm_insts[pc];
            if (in->op == OP_MATCH) {
                memcpy(out_slots, sl, (size_t)nslots * sizeof(ptrdiff_t));
                matched = 1;
                hit_match_now = 1;
                break; // truncate all lower-priority threads!
            }
        }
        if (curr_cnt == 0 && (matched || (anchored && pos > start_pos))) break;
        if (hit_match_now && curr_cnt > 0 && re->vm_insts[sc->curr_states[0]].op == OP_MATCH) break;
        if (pos == limit_end) break;

        uint8_t b = text[pos];
        gen = next_gen(sc, re->vm_len);
        next_cnt = 0;
        int stop_spawn = matched;
        for (int i = 0; i < curr_cnt; i++) {
            int pc = sc->curr_states[i];
            const ptrdiff_t *sl = &sc->vm_curr_slots[(size_t)i * (size_t)nslots];
            const NfaInst *in = &re->vm_insts[pc];
            if (in->op == OP_MATCH) break;
            int ok = (in->op == OP_BYTE && in->byte_val == b) ||
                     (in->op == OP_CLASS && bm_test(&re->classes[in->slot_or_cls], b));
            if (ok) {
                if (vm_add_thread(re, sc, in->out1, text, len, pos + 1, gen, sl, nslots, &next_cnt)) {
                    stop_spawn = 1;
                    break;
                }
            }
        }
        if (!anchored && !stop_spawn) {
            vm_add_thread(re, sc, re->vm_start, text, len, pos + 1, gen, init_slots, nslots, &next_cnt);
        }
        int32_t *ts = sc->curr_states; sc->curr_states = sc->next_states; sc->next_states = ts;
        ptrdiff_t *tl = sc->vm_curr_slots; sc->vm_curr_slots = sc->vm_next_slots; sc->vm_next_slots = tl;
        curr_cnt = next_cnt;
    }
    return matched;
}

static inline int check_word_bounds(const RxRegex *re, const uint8_t *text, size_t len, size_t s, size_t e) {
    if (re->word_left) {
        int l = s > 0 ? is_word_byte(text[s - 1]) : 0;
        int r = s < len ? is_word_byte(text[s]) : 0;
        if (l == r) return 0;
    }
    if (re->word_right) {
        int l = e > 0 ? is_word_byte(text[e - 1]) : 0;
        int r = e < len ? is_word_byte(text[e]) : 0;
        if (l == r) return 0;
    }
    return 1;
}

static const uint8_t *find_subslice(const uint8_t *hay, size_t hlen, const uint8_t *needle, size_t nlen) {
    if (nlen == 0) return hay;
    if (hlen < nlen) return NULL;
    uint8_t first = needle[0];
    if (nlen == 1) return (const uint8_t *)memchr(hay, first, hlen);
    uint8_t last = needle[nlen - 1];
    const uint8_t *cur = hay;
    const uint8_t *end = hay + hlen - nlen + 1;
    while (cur < end) {
        const uint8_t *hit = (const uint8_t *)memchr(cur, first, (size_t)(end - cur));
        if (!hit) return NULL;
        if (hit[nlen - 1] == last && memcmp(hit + 1, needle + 1, nlen - 2) == 0) return hit;
        cur = hit + 1;
    }
    return NULL;
}

static int verify_multi_lit_at(const RxRegex *re, const uint8_t *text, size_t len, size_t pos,
                               uint8_t bucket_mask, size_t *out_end) {
    // Check in strict pattern declaration order `0 .. lit_count - 1` for leftmost-first priority!
    for (int i = 0; i < re->lit_count; i++) {
        if ((bucket_mask & (uint8_t)(1u << (i & 7))) == 0) continue;
        size_t m = re->lit_lens[i];
        if (pos + m <= len && memcmp(text + pos, re->lits[i], m) == 0) {
            if (check_word_bounds(re, text, len, pos, pos + m)) {
                *out_end = pos + m;
                return 1;
            }
        }
    }
    return 0;
}

static int find_multi_lit(const RxRegex *re, const uint8_t *text, size_t len, size_t start_pos,
                          size_t *out_s, size_t *out_e) {
    size_t pos = start_pos;
    if (re->teddy_two_byte && len >= 17) {
#if defined(RX_HAVE_NEON)
        uint8x16_t vlo0 = vld1q_u8(re->teddy_lo0);
        uint8x16_t vhi0 = vld1q_u8(re->teddy_hi0);
        uint8x16_t vlo1 = vld1q_u8(re->teddy_lo1);
        uint8x16_t vhi1 = vld1q_u8(re->teddy_hi1);
        uint8x16_t mask0f = vdupq_n_u8(0x0f);
        uint8x16_t zero = vdupq_n_u8(0);
        while (pos + 17 <= len) {
            uint8x16_t c0 = vld1q_u8(text + pos);
            uint8x16_t c1 = vld1q_u8(text + pos + 1);
            uint8x16_t r0 = vandq_u8(vqtbl1q_u8(vlo0, vandq_u8(c0, mask0f)), vqtbl1q_u8(vhi0, vshrq_n_u8(c0, 4)));
            uint8x16_t r1 = vandq_u8(vqtbl1q_u8(vlo1, vandq_u8(c1, mask0f)), vqtbl1q_u8(vhi1, vshrq_n_u8(c1, 4)));
            uint8x16_t cand = vandq_u8(r0, r1);
            uint8x16_t nz = vcgtq_u8(cand, zero);
            uint64x2_t pairs = vreinterpretq_u64_u8(nz);
            if (RX_UNLIKELY((vgetq_lane_u64(pairs, 0) | vgetq_lane_u64(pairs, 1)) != 0)) {
                uint8_t lanes[16];
                vst1q_u8(lanes, cand);
                for (int k = 0; k < 16; k++) {
                    if (lanes[k] && verify_multi_lit_at(re, text, len, pos + (size_t)k, lanes[k], out_e)) {
                        *out_s = pos + (size_t)k;
                        return 1;
                    }
                }
            }
            pos += 16;
        }
#elif defined(RX_HAVE_SSSE3)
        __m128i vlo0 = _mm_loadu_si128((const __m128i *)re->teddy_lo0);
        __m128i vhi0 = _mm_loadu_si128((const __m128i *)re->teddy_hi0);
        __m128i vlo1 = _mm_loadu_si128((const __m128i *)re->teddy_lo1);
        __m128i vhi1 = _mm_loadu_si128((const __m128i *)re->teddy_hi1);
        __m128i mask0f = _mm_set1_epi8(0x0f);
        __m128i zero = _mm_setzero_si128();
        while (pos + 17 <= len) {
            __m128i c0 = _mm_loadu_si128((const __m128i *)(text + pos));
            __m128i c1 = _mm_loadu_si128((const __m128i *)(text + pos + 1));
            __m128i r0 = _mm_and_si128(_mm_shuffle_epi8(vlo0, _mm_and_si128(c0, mask0f)),
                                       _mm_shuffle_epi8(vhi0, _mm_and_si128(_mm_srli_epi16(c0, 4), mask0f)));
            __m128i r1 = _mm_and_si128(_mm_shuffle_epi8(vlo1, _mm_and_si128(c1, mask0f)),
                                       _mm_shuffle_epi8(vhi1, _mm_and_si128(_mm_srli_epi16(c1, 4), mask0f)));
            __m128i cand = _mm_and_si128(r0, r1);
            uint32_t bits = (uint32_t)_mm_movemask_epi8(_mm_cmpgt_epi8(cand, zero));
            if (RX_UNLIKELY(bits != 0)) {
                uint8_t lanes[16];
                _mm_storeu_si128((__m128i *)lanes, cand);
                while (bits) {
                    int k = rx_ctz32(bits);
                    if (verify_multi_lit_at(re, text, len, pos + (size_t)k, lanes[k], out_e)) {
                        *out_s = pos + (size_t)k;
                        return 1;
                    }
                    bits &= bits - 1u;
                }
            }
            pos += 16;
        }
#endif
    }
    while (pos < len) {
        uint8_t b0 = text[pos];
        uint8_t m = re->teddy_lo0[b0 & 0x0f] & re->teddy_hi0[b0 >> 4];
        if (m && re->teddy_two_byte) {
            if (pos + 1 >= len) break;
            uint8_t b1 = text[pos + 1];
            m &= re->teddy_lo1[b1 & 0x0f] & re->teddy_hi1[b1 >> 4];
        }
        if (m && verify_multi_lit_at(re, text, len, pos, m, out_e)) {
            *out_s = pos;
            return 1;
        }
        pos++;
    }
    return 0;
}

static int ensure_dfa_seeded(const RxRegex *re, RxScratch *sc) {
    if (sc->fwd.state_count > 1) return 1;
    // Seed state 1 = unanchored initial forward state (`spawn = 1`), state 2 = anchored initial forward state (`spawn = 0`)
    uint32_t gen = next_gen(sc, re->fwd_len);
    int cnt = 0;
    dfa_eps_closure(re->fwd_insts, re->fwd_start, gen, sc->visited, sc->next_states, &cnt, 1);
    int first_m = (cnt > 0 && re->fwd_insts[sc->next_states[0]].op == OP_MATCH);
    int has_m = 0, fcnt = 0;
    for (int i = 0; i < cnt; i++) {
        if (re->fwd_insts[sc->next_states[i]].op == OP_MATCH) has_m = 1;
        else sc->curr_states[fcnt++] = sc->next_states[i];
    }
    sc->fwd.state_count = 3; // sid 1 = unanchored, sid 2 = anchored
    sc->fwd.nfa_off[1] = 0;
    sc->fwd.nfa_len[1] = fcnt;
    memcpy(sc->fwd.nfa_pool, sc->curr_states, (size_t)fcnt * sizeof(int32_t));
    sc->fwd.is_match[1] = (uint8_t)has_m;
    sc->fwd.spawn_mode[1] = has_m ? 0 : 1;
    sc->fwd.first_match[1] = (uint8_t)first_m;

    sc->fwd.nfa_off[2] = fcnt;
    sc->fwd.nfa_len[2] = fcnt;
    memcpy(&sc->fwd.nfa_pool[fcnt], sc->curr_states, (size_t)fcnt * sizeof(int32_t));
    sc->fwd.pool_used = fcnt * 2;
    sc->fwd.is_match[2] = (uint8_t)has_m;
    sc->fwd.spawn_mode[2] = 0;
    sc->fwd.first_match[2] = (uint8_t)first_m;
    memset(&sc->fwd.trans[256], 0xff, 512u * sizeof(int32_t));

    // Seed reverse initial state (sid = 1)
    gen = next_gen(sc, re->rev_len);
    cnt = 0;
    dfa_eps_closure(re->rev_insts, re->rev_start, gen, sc->visited, sc->next_states, &cnt, 0);
    has_m = 0; fcnt = 0;
    for (int i = 0; i < cnt; i++) {
        if (re->rev_insts[sc->next_states[i]].op == OP_MATCH) has_m = 1;
        else sc->curr_states[fcnt++] = sc->next_states[i];
    }
    sc->rev.state_count = 2;
    sc->rev.nfa_off[1] = 0;
    sc->rev.nfa_len[1] = fcnt;
    memcpy(sc->rev.nfa_pool, sc->curr_states, (size_t)fcnt * sizeof(int32_t));
    sc->rev.pool_used = fcnt;
    sc->rev.is_match[1] = (uint8_t)has_m;
    sc->rev.spawn_mode[1] = 0;
    sc->rev.first_match[1] = 0;
    memset(&sc->rev.trans[256], 0xff, 256u * sizeof(int32_t));
    return 1;
}

static int dfa_find_anchored(const RxRegex *re, const uint8_t * restrict text, size_t len, size_t start_pos,
                             RxScratch *sc, size_t *out_end) {
    ensure_dfa_seeded(re, sc);
    LazyDfa *fwd = &sc->fwd;
    if (fwd->first_match[2]) { *out_end = start_pos; return 1; }
    ptrdiff_t last_end = fwd->is_match[2] ? (ptrdiff_t)start_pos : -1;
    if (fwd->nfa_len[2] == 0) {
        if (last_end >= 0) { *out_end = (size_t)last_end; return 1; }
        return 0;
    }
    int32_t state = 2 << 8;
    int32_t * restrict trans = fwd->trans;
    size_t p = start_pos;
    while (p < len) {
        int32_t next = trans[state | text[p]];
        if (RX_LIKELY(next >= 0)) { state = next; p++; continue; }
        if (next == DFA_UNCOMPILED) {
            next = dfa_compile_step(re, sc, fwd, re->fwd_insts, re->fwd_len, re->fwd_start, state >> 8, text[p], 1);
            if (next == -4) {
                ptrdiff_t slots[RX_MAX_GROUPS * 2];
                if (!pikevm_exec(re, text, len, start_pos, len, 1, sc, slots)) return 0;
                *out_end = (size_t)slots[1];
                return 1;
            }
            if (next >= 0) { state = next; p++; continue; }
        }
        if (next == DFA_STOP_MATCH) { last_end = (ptrdiff_t)(p + 1); break; }
        if (next == DFA_DEAD) break;
        last_end = (ptrdiff_t)(p + 1);
        state = (-next) & 0xff00;
        p++;
    }
    if (last_end < 0) return 0;
    *out_end = (size_t)last_end;
    return 1;
}

static int dfa_find_at(const RxRegex *re, const uint8_t * restrict text, size_t len, size_t start_pos,
                       RxScratch *sc, size_t *out_s, size_t *out_e) {
    ensure_dfa_seeded(re, sc);
    LazyDfa *fwd = &sc->fwd;
    if (fwd->first_match[1]) {
        *out_s = start_pos; *out_e = start_pos; return 1;
    }
    ptrdiff_t last_end = fwd->is_match[1] ? (ptrdiff_t)start_pos : -1;
    int32_t state = 1 << 8;

    int32_t * restrict trans = fwd->trans;
    size_t p = start_pos;
    int sr_cnt = re->start_ranges;
#if defined(RX_HAVE_NEON)
    uint8x16_t sr_vlo0 = vdupq_n_u8(re->sr_lo0), sr_vhi0 = vdupq_n_u8(re->sr_hi0);
    uint8x16_t sr_vlo1 = vdupq_n_u8(re->sr_lo1), sr_vhi1 = vdupq_n_u8(re->sr_hi1);
#endif
    while (p < len) {
#if defined(RX_HAVE_NEON)
        if (state == (1 << 8) && sr_cnt > 0 && last_end < 0) {
            while (p + 16 <= len) {
                uint8x16_t ch = vld1q_u8(text + p);
                uint8x16_t m = vandq_u8(vcgeq_u8(ch, sr_vlo0), vcleq_u8(ch, sr_vhi0));
                if (sr_cnt == 2) m = vorrq_u8(m, vandq_u8(vcgeq_u8(ch, sr_vlo1), vcleq_u8(ch, sr_vhi1)));
                uint64x2_t pairs = vreinterpretq_u64_u8(m);
                if ((vgetq_lane_u64(pairs, 0) | vgetq_lane_u64(pairs, 1)) != 0) break;
                p += 16;
            }
            if (p >= len) break;
        }
#endif
        int32_t next = trans[state | text[p]];
        if (RX_LIKELY(next >= 0)) {
            state = next;
            p++;
            continue;
        }
        if (next == DFA_UNCOMPILED) {
            int sid = state >> 8;
            next = dfa_compile_step(re, sc, fwd, re->fwd_insts, re->fwd_len, re->fwd_start, sid, text[p], 1);
            if (next == -4) {
                ptrdiff_t slots[RX_MAX_GROUPS * 2];
                if (!pikevm_exec(re, text, len, start_pos, len, 0, sc, slots)) return 0;
                *out_s = (size_t)slots[0]; *out_e = (size_t)slots[1];
                return 1;
            }
            if (next >= 0) { state = next; p++; continue; }
        }
        if (next == DFA_STOP_MATCH) {
            last_end = (ptrdiff_t)(p + 1);
            break;
        }
        if (next == DFA_DEAD) {
            break;
        }
        last_end = (ptrdiff_t)(p + 1);
        state = (-next) & 0xff00;
        p++;
    }

    if (last_end < 0) return 0;
    size_t match_end = (size_t)last_end;
    if (match_end == start_pos) {
        *out_s = start_pos; *out_e = start_pos; return 1;
    }

    // Reverse longest DFA from `match_end` down to `start_pos`
    LazyDfa *rev = &sc->rev;
    int32_t * restrict rtrans = rev->trans;
    size_t best_start = rev->is_match[1] ? match_end : start_pos;
    int32_t rstate = 1 << 8;
    size_t q = match_end;
    while (q > start_pos) {
        q--;
        int32_t rnext = rtrans[rstate | text[q]];
        if (RX_LIKELY(rnext >= 0)) {
            rstate = rnext;
            continue;
        }
        if (rnext == DFA_UNCOMPILED) {
            rnext = dfa_compile_step(re, sc, rev, re->rev_insts, re->rev_len, re->rev_start, rstate >> 8, text[q], 0);
            if (rnext == -4) {
                ptrdiff_t slots[RX_MAX_GROUPS * 2];
                pikevm_exec(re, text, len, start_pos, match_end, 0, sc, slots);
                *out_s = (size_t)slots[0]; *out_e = (size_t)slots[1];
                return 1;
            }
            if (rnext >= 0) { rstate = rnext; continue; }
        }
        if (rnext == DFA_DEAD) break;
        best_start = q;
        if (rnext == DFA_STOP_MATCH) break;
        rstate = (-rnext) & 0xff00;
    }
    *out_s = best_start;
    *out_e = match_end;
    return 1;
}

int rx_find_at(const RxRegex *re, const uint8_t *text, size_t len, size_t start_pos,
               RxScratch *sc, size_t *out_start, size_t *out_end) {
    if (start_pos > len) return 0;
    if (re->pre_mode == PRE_EXACT_LIT) {
        size_t m = re->lit_lens[0];
        size_t cur = start_pos;
        while (cur + m <= len) {
            const uint8_t *hit = find_subslice(text + cur, len - cur, re->lits[0], m);
            if (!hit) return 0;
            size_t s = (size_t)(hit - text);
            if (check_word_bounds(re, text, len, s, s + m)) {
                *out_start = s; *out_end = s + m;
                return 1;
            }
            cur = s + 1;
        }
        return 0;
    }
    if (re->pre_mode == PRE_MULTI_LIT) {
        return find_multi_lit(re, text, len, start_pos, out_start, out_end);
    }
    if (re->pre_mode == PRE_FIXED_INNER) {
        size_t k = (size_t)re->fixed_offset;
        size_t m = re->lit_lens[0];
        size_t search_from = start_pos + k;
        ptrdiff_t slots[RX_MAX_GROUPS * 2];
        while (search_from + m <= len) {
            const uint8_t *hit = find_subslice(text + search_from, len - search_from, re->lits[0], m);
            if (!hit) return 0;
            size_t cand = (size_t)(hit - text) - k;
            if (!re->has_assertions) {
                size_t end_pos = 0;
                if (dfa_find_anchored(re, text, len, cand, sc, &end_pos)) {
                    *out_start = cand;
                    *out_end = end_pos;
                    return 1;
                }
            } else if (pikevm_exec(re, text, len, cand, len, 1, sc, slots)) {
                *out_start = (size_t)slots[0];
                *out_end = (size_t)slots[1];
                return 1;
            }
            search_from = (size_t)(hit - text) + 1;
        }
        return 0;
    }
    if (re->start_bol) {
        size_t cur = start_pos;
        ptrdiff_t slots[RX_MAX_GROUPS * 2];
        if (cur > 0 && text[cur - 1] != '\n') {
            const uint8_t *nl = (const uint8_t *)memchr(text + cur, '\n', len - cur);
            if (!nl) return 0;
            cur = (size_t)(nl - text) + 1;
        }
        while (cur <= len) {
            if (pikevm_exec(re, text, len, cur, len, 1, sc, slots)) {
                *out_start = (size_t)slots[0]; *out_end = (size_t)slots[1];
                return 1;
            }
            if (cur >= len) break;
            const uint8_t *nl = (const uint8_t *)memchr(text + cur, '\n', len - cur);
            if (!nl) break;
            cur = (size_t)(nl - text) + 1;
        }
        return 0;
    }
    if (!re->has_assertions) {
        return dfa_find_at(re, text, len, start_pos, sc, out_start, out_end);
    }
    ptrdiff_t slots[RX_MAX_GROUPS * 2];
    if (!pikevm_exec(re, text, len, start_pos, len, 0, sc, slots)) return 0;
    *out_start = (size_t)slots[0]; *out_end = (size_t)slots[1];
    return 1;
}

int rx_captures_at(const RxRegex *re, const uint8_t *text, size_t len, size_t start_pos,
                   RxScratch *sc, ptrdiff_t *out_slots) {
    if (re->pre_mode == PRE_FIXED_INNER) {
        size_t k = (size_t)re->fixed_offset;
        size_t m = re->lit_lens[0];
        size_t search_from = start_pos + k;
        while (search_from + m <= len) {
            const uint8_t *hit = find_subslice(text + search_from, len - search_from, re->lits[0], m);
            if (!hit) return 0;
            size_t cand = (size_t)(hit - text) - k;
            if (re->onepass_ok) {
                if (onepass_exec_anchored(re, text, cand, len, out_slots)) return 1;
            } else if (!re->has_assertions) {
                size_t end_pos = 0;
                if (dfa_find_anchored(re, text, len, cand, sc, &end_pos)) {
                    return pikevm_exec(re, text, len, cand, end_pos, 1, sc, out_slots);
                }
            } else if (pikevm_exec(re, text, len, cand, len, 1, sc, out_slots)) {
                return 1;
            }
            search_from = (size_t)(hit - text) + 1;
        }
        return 0;
    }
    size_t s = 0, e = 0;
    if (!rx_find_at(re, text, len, start_pos, sc, &s, &e)) return 0;
    if (re->onepass_ok) return onepass_exec_anchored(re, text, s, e, out_slots);
    return pikevm_exec(re, text, len, s, e, 1, sc, out_slots);
}

size_t rx_scan_stats(const RxRegex *re, const uint8_t *text, size_t len,
                     RxScratch *sc, int with_captures, uint32_t *out_checksum) {
    dfa_reset(&sc->fwd);
    dfa_reset(&sc->rev);
    uint32_t h = 2166136261u;
    size_t count = 0;
    size_t pos = 0;
    if (!with_captures) {
        size_t s = 0, e = 0;
        while (pos <= len && rx_find_at(re, text, len, pos, sc, &s, &e)) {
            h = (h ^ (uint32_t)s) * 16777619u;
            h = (h ^ (uint32_t)e) * 16777619u;
            count++;
            pos = (e > s) ? e : s + 1;
        }
    } else {
        ptrdiff_t slots[RX_MAX_GROUPS * 2];
        int ng = re->num_groups;
        while (pos <= len && rx_captures_at(re, text, len, pos, sc, slots)) {
            for (int g = 0; g < ng; g++) {
                uint32_t gs = slots[2 * g] < 0 ? 0xffffffffu : (uint32_t)slots[2 * g];
                uint32_t ge = slots[2 * g + 1] < 0 ? 0xffffffffu : (uint32_t)slots[2 * g + 1];
                h = (h ^ gs) * 16777619u;
                h = (h ^ ge) * 16777619u;
            }
            count++;
            size_t s = (size_t)slots[0], e = (size_t)slots[1];
            pos = (e > s) ? e : s + 1;
        }
    }
    *out_checksum = h;
    return count;
}
