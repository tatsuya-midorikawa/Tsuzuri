#include "regex_engine.hpp"
#include <algorithm>
#include <array>
#include <bit>
#include <cstring>

#if defined(__ARM_NEON) || defined(__ARM_NEON__)
#include <arm_neon.h>
#define RX_CPP_NEON 1
#elif defined(__SSSE3__)
#include <immintrin.h>
#include <tmmintrin.h>
#define RX_CPP_SSSE3 1
#endif

namespace tzbench::regex_engine {
namespace {

enum : uint8_t {
    AST_EMPTY = 0, AST_BYTE = 1, AST_CLASS = 2, AST_ASSERT = 3,
    AST_CONCAT = 4, AST_ALT = 5, AST_REPEAT = 6, AST_GROUP = 7
};

enum : uint8_t {
    ASSERT_BOL = 1, ASSERT_EOL = 2, ASSERT_WORD = 4,
    ASSERT_NOT_WORD = 8, ASSERT_BOS = 16, ASSERT_EOS = 32
};

enum : uint8_t {
    OP_MATCH = 0, OP_BYTE = 1, OP_CLASS = 2,
    OP_SPLIT = 3, OP_JMP = 4, OP_SAVE = 5, OP_ASSERT = 6
};

enum : int { PRE_NONE = 0, PRE_EXACT_LIT = 1, PRE_MULTI_LIT = 2, PRE_FIXED_INNER = 3 };

constexpr int32_t DFA_UNCOMPILED = -1;
constexpr int32_t DFA_DEAD       = -2;
constexpr int32_t DFA_STOP_MATCH = -3;
constexpr int32_t DFA_OVERFLOW   = -4;
constexpr int32_t DFA_MATCH_BASE = 0x10000;

consteval std::array<uint8_t, 256> make_word_table() {
    std::array<uint8_t, 256> t{};
    for (int c = '0'; c <= '9'; c++) t[c] = 1;
    for (int c = 'A'; c <= 'Z'; c++) t[c] = 1;
    for (int c = 'a'; c <= 'z'; c++) t[c] = 1;
    t['_'] = 1;
    return t;
}

inline constexpr auto kWordTable = make_word_table();

inline bool is_word(uint8_t c) noexcept { return kWordTable[c] != 0; }

inline void bm_set(Regex::Bitmap256 &b, uint8_t c) noexcept { b.w[c >> 6] |= 1ull << (c & 63); }
inline bool bm_test(const Regex::Bitmap256 &b, uint8_t c) noexcept { return ((b.w[c >> 6] >> (c & 63)) & 1ull) != 0; }
inline void bm_invert(Regex::Bitmap256 &b) noexcept { for (auto &w : b.w) w = ~w; }

void add_byte_ci(Regex::Bitmap256 &bm, uint8_t c, bool ci) noexcept {
    bm_set(bm, c);
    if (ci) {
        if (c >= 'a' && c <= 'z') bm_set(bm, uint8_t(c - 32));
        else if (c >= 'A' && c <= 'Z') bm_set(bm, uint8_t(c + 32));
    }
}

void fill_shorthand(Regex::Bitmap256 &bm, uint8_t esc) noexcept {
    Regex::Bitmap256 tmp{};
    uint8_t lo = esc | 32u;
    if (lo == 'd') {
        for (int c = '0'; c <= '9'; c++) bm_set(tmp, uint8_t(c));
    } else if (lo == 'w') {
        for (int c = 'a'; c <= 'z'; c++) bm_set(tmp, uint8_t(c));
        for (int c = 'A'; c <= 'Z'; c++) bm_set(tmp, uint8_t(c));
        for (int c = '0'; c <= '9'; c++) bm_set(tmp, uint8_t(c));
        bm_set(tmp, '_');
    } else if (lo == 's') {
        for (uint8_t c : {' ', '\t', '\n', '\r', '\f', '\v'}) bm_set(tmp, c);
    }
    if (esc >= 'A' && esc <= 'Z') bm_invert(tmp);
    for (int i = 0; i < 4; i++) bm.w[i] |= tmp.w[i];
}

int hex_val(uint8_t c) noexcept {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

struct AstNode {
    uint8_t kind = AST_EMPTY;
    uint8_t byte_val = 0;
    uint8_t greedy = 1;
    uint8_t group_id = 0;
    int rep_min = 0;
    int rep_max = 0;
    int cls_idx = -1;
    int child_start = 0;
    int child_count = 0;
};

struct Parser {
    std::span<const uint8_t> pat;
    size_t pos = 0;
    bool ci = false;
    int num_groups = 0;
    std::vector<AstNode> nodes;
    std::vector<int> children;
    std::vector<Regex::Bitmap256> classes;

    int alloc(uint8_t kind) {
        int id = int(nodes.size());
        AstNode n{};
        n.kind = kind;
        nodes.push_back(n);
        return id;
    }

    int push_list(std::span<const int> list) {
        int s = int(children.size());
        children.insert(children.end(), list.begin(), list.end());
        return s;
    }

    uint8_t parse_escape(bool &is_sh) {
        is_sh = false;
        if (pos >= pat.size()) return '\\';
        uint8_t c = pat[pos++];
        switch (c) {
            case 'n': return '\n';
            case 'r': return '\r';
            case 't': return '\t';
            case 'f': return '\f';
            case 'v': return '\v';
            case 'd': case 'D': case 'w': case 'W': case 's': case 'S':
                is_sh = true; return c;
            case 'x':
                if (pos + 2 <= pat.size()) {
                    int hi = hex_val(pat[pos]), lo = hex_val(pat[pos + 1]);
                    if (hi >= 0 && lo >= 0) { pos += 2; return uint8_t((hi << 4) | lo); }
                }
                return 'x';
            default: return c;
        }
    }

    int parse_class() {
        Regex::Bitmap256 bm{};
        bool neg = false;
        if (pos < pat.size() && pat[pos] == '^') { neg = true; pos++; }
        bool first = true, have_prev = false;
        uint8_t prev_b = 0;
        while (pos < pat.size()) {
            uint8_t c = pat[pos];
            if (c == ']' && !first) { pos++; break; }
            first = false;
            if (c == '-' && have_prev && pos + 1 < pat.size() && pat[pos + 1] != ']') {
                pos++;
                bool is_sh = false;
                uint8_t end_b = pat[pos] == '\\' ? (pos++, parse_escape(is_sh)) : pat[pos++];
                if (is_sh) {
                    add_byte_ci(bm, '-', ci);
                    fill_shorthand(bm, end_b);
                } else if (prev_b <= end_b) {
                    for (int b = prev_b; b <= end_b; b++) add_byte_ci(bm, uint8_t(b), ci);
                }
                have_prev = false;
                continue;
            }
            pos++;
            if (c == '\\') {
                bool is_sh = false;
                uint8_t eb = parse_escape(is_sh);
                if (is_sh) { fill_shorthand(bm, eb); have_prev = false; }
                else { add_byte_ci(bm, eb, ci); prev_b = eb; have_prev = true; }
            } else {
                add_byte_ci(bm, c, ci); prev_b = c; have_prev = true;
            }
        }
        if (neg) bm_invert(bm);
        int cid = int(classes.size());
        classes.push_back(bm);
        int id = alloc(AST_CLASS);
        nodes[id].cls_idx = cid;
        return id;
    }

    int make_byte(uint8_t b) {
        if (ci && ((b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z'))) {
            Regex::Bitmap256 bm{};
            add_byte_ci(bm, b, true);
            int cid = int(classes.size());
            classes.push_back(bm);
            int id = alloc(AST_CLASS);
            nodes[id].cls_idx = cid;
            return id;
        }
        int id = alloc(AST_BYTE);
        nodes[id].byte_val = b;
        return id;
    }

    int parse_atom() {
        if (pos >= pat.size()) return alloc(AST_EMPTY);
        uint8_t c = pat[pos++];
        if (c == '.') {
            Regex::Bitmap256 bm{};
            bm_invert(bm);
            bm.w[0] &= ~(1ull << '\n');
            int cid = int(classes.size());
            classes.push_back(bm);
            int id = alloc(AST_CLASS);
            nodes[id].cls_idx = cid;
            return id;
        }
        if (c == '^') { int id = alloc(AST_ASSERT); nodes[id].byte_val = ASSERT_BOL; return id; }
        if (c == '$') { int id = alloc(AST_ASSERT); nodes[id].byte_val = ASSERT_EOL; return id; }
        if (c == '[') return parse_class();
        if (c == '(') {
            bool saved_ci = ci, is_cap = true;
            int gid = 0;
            if (pos < pat.size() && pat[pos] == '?') {
                pos++; is_cap = false;
                while (pos < pat.size() && pat[pos] != ':' && pat[pos] != ')') {
                    if (pat[pos] == 'i') ci = true;
                    pos++;
                }
                if (pos < pat.size() && pat[pos] == ')') { pos++; ci = saved_ci; return alloc(AST_EMPTY); }
                if (pos < pat.size() && pat[pos] == ':') pos++;
            } else {
                gid = ++num_groups;
            }
            int inner = parse_alt();
            if (pos < pat.size() && pat[pos] == ')') pos++;
            ci = saved_ci;
            if (!is_cap) return inner;
            int id = alloc(AST_GROUP);
            nodes[id].group_id = uint8_t(gid);
            nodes[id].child_start = inner;
            return id;
        }
        if (c == '\\') {
            if (pos < pat.size()) {
                uint8_t pk = pat[pos];
                if (pk == 'b' || pk == 'B' || pk == 'A' || pk == 'z') {
                    pos++;
                    int id = alloc(AST_ASSERT);
                    nodes[id].byte_val = pk == 'b' ? ASSERT_WORD : pk == 'B' ? ASSERT_NOT_WORD : pk == 'A' ? ASSERT_BOS : ASSERT_EOS;
                    return id;
                }
            }
            bool is_sh = false;
            uint8_t eb = parse_escape(is_sh);
            if (is_sh) {
                Regex::Bitmap256 bm{};
                fill_shorthand(bm, eb);
                int cid = int(classes.size());
                classes.push_back(bm);
                int id = alloc(AST_CLASS);
                nodes[id].cls_idx = cid;
                return id;
            }
            return make_byte(eb);
        }
        return make_byte(c);
    }

    int parse_quant() {
        int atom = parse_atom();
        if (pos >= pat.size()) return atom;
        uint8_t q = pat[pos];
        int rmin = -1, rmax = -2;
        if (q == '*') { rmin = 0; rmax = -1; pos++; }
        else if (q == '+') { rmin = 1; rmax = -1; pos++; }
        else if (q == '?') { rmin = 0; rmax = 1; pos++; }
        else if (q == '{') {
            size_t cur = pos + 1;
            int m = 0; bool has_m = false;
            while (cur < pat.size() && pat[cur] >= '0' && pat[cur] <= '9') {
                m = m * 10 + (pat[cur++] - '0'); has_m = true;
            }
            if (has_m && cur < pat.size()) {
                if (pat[cur] == '}') { rmin = m; rmax = m; pos = cur + 1; }
                else if (pat[cur] == ',') {
                    cur++;
                    int n = 0; bool has_n = false;
                    while (cur < pat.size() && pat[cur] >= '0' && pat[cur] <= '9') {
                        n = n * 10 + (pat[cur++] - '0'); has_n = true;
                    }
                    if (cur < pat.size() && pat[cur] == '}') {
                        rmin = m; rmax = has_n ? n : -1; pos = cur + 1;
                    }
                }
            }
        }
        if (rmin < 0) return atom;
        uint8_t greedy = 1;
        if (pos < pat.size() && pat[pos] == '?') { greedy = 0; pos++; }
        int id = alloc(AST_REPEAT);
        nodes[id].child_start = atom;
        nodes[id].rep_min = rmin;
        nodes[id].rep_max = rmax;
        nodes[id].greedy = greedy;
        return id;
    }

    int parse_concat() {
        std::vector<int> items;
        while (pos < pat.size() && pat[pos] != '|' && pat[pos] != ')') {
            int sub = parse_quant();
            if (nodes[sub].kind != AST_EMPTY) items.push_back(sub);
        }
        if (items.empty()) return alloc(AST_EMPTY);
        if (items.size() == 1) return items[0];
        int cs = push_list(items);
        int id = alloc(AST_CONCAT);
        nodes[id].child_start = cs;
        nodes[id].child_count = int(items.size());
        return id;
    }

    int parse_alt() {
        std::vector<int> brs;
        for (;;) {
            brs.push_back(parse_concat());
            if (pos < pat.size() && pat[pos] == '|') pos++;
            else break;
        }
        if (brs.size() == 1) return brs[0];
        int cs = push_list(brs);
        int id = alloc(AST_ALT);
        nodes[id].child_start = cs;
        nodes[id].child_count = int(brs.size());
        return id;
    }
};

struct NfaBuilder {
    std::vector<Regex::NfaInst> insts;
    std::vector<Regex::Bitmap256> &classes;

    int emit(uint8_t op, int32_t o1 = -1, int32_t o2 = -1) {
        int id = int(insts.size());
        insts.push_back(Regex::NfaInst{op, 0, 0, o1, o2});
        return id;
    }

    uint16_t add_class(const Regex::Bitmap256 &bm) {
        for (size_t i = 0; i < classes.size(); i++) {
            if (std::memcmp(&classes[i], &bm, sizeof(bm)) == 0) return uint16_t(i);
        }
        uint16_t id = uint16_t(classes.size());
        classes.push_back(bm);
        return id;
    }
};

struct Frag { int s; int e; };

Frag compile_ast(const Parser &p, NfaBuilder &b, int id, bool rev, bool saves) {
    const AstNode &n = p.nodes[id];
    switch (n.kind) {
        case AST_EMPTY: { int s = b.emit(OP_JMP); return {s, s}; }
        case AST_BYTE:  { int s = b.emit(OP_BYTE); b.insts[s].byte_val = n.byte_val; return {s, s}; }
        case AST_CLASS: {
            uint16_t cid = b.add_class(p.classes[n.cls_idx]);
            int s = b.emit(OP_CLASS); b.insts[s].slot_or_cls = cid;
            return {s, s};
        }
        case AST_ASSERT: {
            if (rev) { int s = b.emit(OP_JMP); return {s, s}; }
            int s = b.emit(OP_ASSERT); b.insts[s].byte_val = n.byte_val;
            return {s, s};
        }
        case AST_GROUP: {
            Frag in = compile_ast(p, b, n.child_start, rev, saves);
            if (!saves || rev || n.group_id >= kMaxGroups) return in;
            int so = b.emit(OP_SAVE, in.s); b.insts[so].slot_or_cls = uint16_t(2 * n.group_id);
            int sc = b.emit(OP_SAVE); b.insts[sc].slot_or_cls = uint16_t(2 * n.group_id + 1);
            b.insts[in.e].out1 = sc;
            return {so, sc};
        }
        case AST_CONCAT: {
            int cnt = n.child_count;
            Frag cur = compile_ast(p, b, p.children[n.child_start + (rev ? cnt - 1 : 0)], rev, saves);
            for (int k = 1; k < cnt; k++) {
                int idx = rev ? (cnt - 1 - k) : k;
                Frag nxt = compile_ast(p, b, p.children[n.child_start + idx], rev, saves);
                b.insts[cur.e].out1 = nxt.s;
                cur.e = nxt.e;
            }
            return cur;
        }
        case AST_ALT: {
            int cnt = n.child_count;
            int end_j = b.emit(OP_JMP);
            Frag last = compile_ast(p, b, p.children[n.child_start + cnt - 1], rev, saves);
            b.insts[last.e].out1 = end_j;
            int cur_s = last.s;
            for (int k = cnt - 2; k >= 0; k--) {
                Frag br = compile_ast(p, b, p.children[n.child_start + k], rev, saves);
                b.insts[br.e].out1 = end_j;
                cur_s = b.emit(OP_SPLIT, br.s, cur_s);
            }
            return {cur_s, end_j};
        }
        case AST_REPEAT: {
            bool greedy = rev ? true : (n.greedy != 0);
            if (n.rep_max == 0) { int s = b.emit(OP_JMP); return {s, s}; }
            Frag acc{-1, -1};
            for (int i = 0; i < n.rep_min; i++) {
                Frag f = compile_ast(p, b, n.child_start, rev, saves);
                if (acc.s < 0) acc = f;
                else { b.insts[acc.e].out1 = f.s; acc.e = f.e; }
            }
            if (n.rep_max < 0) {
                int end_j = b.emit(OP_JMP);
                Frag body = compile_ast(p, b, n.child_start, rev, saves);
                int sp = greedy ? b.emit(OP_SPLIT, body.s, end_j) : b.emit(OP_SPLIT, end_j, body.s);
                b.insts[body.e].out1 = sp;
                if (n.rep_min == 0) return {sp, end_j};
                b.insts[acc.e].out1 = sp;
                return {acc.s, end_j};
            }
            for (int i = n.rep_min; i < n.rep_max; i++) {
                int end_j = b.emit(OP_JMP);
                Frag body = compile_ast(p, b, n.child_start, rev, saves);
                int sp = greedy ? b.emit(OP_SPLIT, body.s, end_j) : b.emit(OP_SPLIT, end_j, body.s);
                b.insts[body.e].out1 = end_j;
                if (acc.s < 0) acc = {sp, end_j};
                else { b.insts[acc.e].out1 = sp; acc.e = end_j; }
            }
            return acc;
        }
    }
    int s = b.emit(OP_JMP);
    return {s, s};
}

bool ast_has_assertions(const Parser &p, int id) {
    const AstNode &n = p.nodes[id];
    if (n.kind == AST_ASSERT) return true;
    if (n.kind == AST_GROUP || n.kind == AST_REPEAT) return ast_has_assertions(p, n.child_start);
    if (n.kind == AST_CONCAT || n.kind == AST_ALT) {
        for (int i = 0; i < n.child_count; i++) {
            if (ast_has_assertions(p, p.children[n.child_start + i])) return true;
        }
    }
    return false;
}

std::pair<int, int> ast_len_bounds(const Parser &p, int id) {
    const AstNode &n = p.nodes[id];
    switch (n.kind) {
        case AST_EMPTY: case AST_ASSERT: return {0, 0};
        case AST_BYTE: case AST_CLASS: return {1, 1};
        case AST_GROUP: return ast_len_bounds(p, n.child_start);
        case AST_REPEAT: {
            auto [cmin, cmax] = ast_len_bounds(p, n.child_start);
            return {cmin * n.rep_min, (n.rep_max < 0 || cmax < 0) ? -1 : cmax * n.rep_max};
        }
        case AST_CONCAT: {
            int smin = 0, smax = 0;
            for (int i = 0; i < n.child_count; i++) {
                auto [cmin, cmax] = ast_len_bounds(p, p.children[n.child_start + i]);
                smin += cmin;
                smax = (smax < 0 || cmax < 0) ? -1 : (smax + cmax);
            }
            return {smin, smax};
        }
        case AST_ALT: {
            int bmin = 0x7fffffff, bmax = 0;
            for (int i = 0; i < n.child_count; i++) {
                auto [cmin, cmax] = ast_len_bounds(p, p.children[n.child_start + i]);
                bmin = std::min(bmin, cmin);
                bmax = (bmax < 0 || cmax < 0) ? -1 : std::max(bmax, cmax);
            }
            return {bmin, bmax};
        }
    }
    return {0, -1};
}

int extract_exact(const Parser &p, int id, uint8_t *buf, int max_len) {
    const AstNode &n = p.nodes[id];
    if (n.kind == AST_GROUP) return extract_exact(p, n.child_start, buf, max_len);
    if (n.kind == AST_BYTE) {
        if (max_len < 1) return -1;
        buf[0] = n.byte_val;
        return 1;
    }
    if (n.kind == AST_CONCAT) {
        int pos = 0;
        for (int i = 0; i < n.child_count; i++) {
            int got = extract_exact(p, p.children[n.child_start + i], buf + pos, max_len - pos);
            if (got < 0) return -1;
            pos += got;
        }
        return pos;
    }
    return -1;
}

bool dfa_eps_closure(std::span<const Regex::NfaInst> insts, int pc, uint32_t gen,
                     uint32_t *visited, int32_t *out_list, int &out_cnt, bool trunc) noexcept {
    int stack[256];
    int sp = 0;
    stack[sp++] = pc;
    while (sp > 0) {
        int id = stack[--sp];
        if (visited[id] == gen) continue;
        visited[id] = gen;
        const auto &in = insts[id];
        if (in.op == OP_JMP) stack[sp++] = in.out1;
        else if (in.op == OP_SPLIT) { stack[sp++] = in.out2; stack[sp++] = in.out1; }
        else {
            out_list[out_cnt++] = id;
            if (in.op == OP_MATCH && trunc) return true;
        }
    }
    return false;
}

const uint8_t *find_subslice(const uint8_t *hay, size_t hlen, const uint8_t *needle, size_t nlen) noexcept {
    if (nlen == 0) return hay;
    if (hlen < nlen) return nullptr;
    uint8_t first = needle[0];
    if (nlen == 1) return static_cast<const uint8_t *>(std::memchr(hay, first, hlen));
    uint8_t last = needle[nlen - 1];
    const uint8_t *cur = hay;
    const uint8_t *end = hay + hlen - nlen + 1;
    while (cur < end) {
        const auto *hit = static_cast<const uint8_t *>(std::memchr(cur, first, size_t(end - cur)));
        if (!hit) return nullptr;
        if (hit[nlen - 1] == last && std::memcmp(hit + 1, needle + 1, nlen - 2) == 0) return hit;
        cur = hit + 1;
    }
    return nullptr;
}

inline void apply_saves(uint32_t packed, ptrdiff_t pos, ptrdiff_t *slots) noexcept {
    while (packed) {
        slots[(packed & 0xffu) - 1u] = pos;
        packed >>= 8;
    }
}

} // namespace

Scratch::Scratch(const Regex &re) {
    auto init_dfa = [](LazyDfa &d) {
        d.nfa_off.resize(kDfaCap);
        d.nfa_len.resize(kDfaCap);
        d.nfa_pool.reserve(4096);
        d.is_match.resize(kDfaCap);
        d.spawn_mode.resize(kDfaCap);
        d.first_match.resize(kDfaCap);
        d.trans.assign(kDfaTableSize, DFA_UNCOMPILED);
        d.state_count = 0;
    };
    init_dfa(fwd);
    init_dfa(rev);
    size_t max_nfa = re.vm_insts_.size() + re.fwd_insts_.size() + re.rev_insts_.size() + 16;
    curr_states.resize(max_nfa);
    next_states.resize(max_nfa);
    visited.assign(max_nfa, 0);
    size_t slots = size_t(re.num_groups_ * 2);
    vm_curr_slots.resize(max_nfa * slots);
    vm_next_slots.resize(max_nfa * slots);
}

void Scratch::reset() noexcept {
    auto rst = [](LazyDfa &d) {
        if (d.state_count > 0) {
            std::fill_n(d.trans.data(), size_t(d.state_count) * 256u, DFA_UNCOMPILED);
        }
        d.state_count = 1;
        std::fill_n(d.trans.data(), 256u, DFA_UNCOMPILED);
        d.nfa_pool.clear();
    };
    rst(fwd);
    rst(rev);
}

Regex Regex::compile(std::span<const uint8_t> pat) {
    Parser p{};
    p.pat = pat;
    if (pat.size() >= 4 && std::memcmp(pat.data(), "(?i)", 4) == 0) {
        p.ci = true; p.pos = 4;
    }
    int root = p.parse_alt();

    Regex re;
    re.num_groups_ = std::min(kMaxGroups, p.num_groups + 1);
    re.has_assertions_ = ast_has_assertions(p, root);

    // Prefilter analysis
    int core = root;
    while (p.nodes[core].kind == AST_GROUP) core = p.nodes[core].child_start;
    const AstNode &cn = p.nodes[core];

    auto init_teddy = [&]() {
        int min_l = 255;
        for (int i = 0; i < re.lit_count_; i++) min_l = std::min<int>(min_l, re.lit_lens_[i]);
        re.teddy_two_byte_ = min_l >= 2;
        for (int i = 0; i < re.lit_count_; i++) {
            uint8_t bit = uint8_t(1u << (i & 7));
            uint8_t b0 = re.lits_[i][0];
            re.teddy_lo0_[b0 & 0x0f] |= bit;
            re.teddy_hi0_[b0 >> 4] |= bit;
            if (re.teddy_two_byte_) {
                uint8_t b1 = re.lits_[i][1];
                re.teddy_lo1_[b1 & 0x0f] |= bit;
                re.teddy_hi1_[b1 >> 4] |= bit;
            }
        }
    };

    if (cn.kind == AST_CONCAT && cn.child_count >= 2 && re.num_groups_ == 1) {
        int f = p.children[cn.child_start], l = p.children[cn.child_start + cn.child_count - 1];
        bool wl = p.nodes[f].kind == AST_ASSERT && p.nodes[f].byte_val == ASSERT_WORD;
        bool wr = p.nodes[l].kind == AST_ASSERT && p.nodes[l].byte_val == ASSERT_WORD;
        if (wl || wr) {
            int si = wl ? 1 : 0, ei = wr ? (cn.child_count - 1) : cn.child_count;
            if (ei - si == 1) {
                int inner = p.children[cn.child_start + si];
                while (p.nodes[inner].kind == AST_GROUP) inner = p.nodes[inner].child_start;
                int n = extract_exact(p, inner, re.lits_[0], kMaxLitLen);
                if (n >= 1) {
                    re.pre_mode_ = PRE_EXACT_LIT; re.word_left_ = wl; re.word_right_ = wr;
                    re.lit_count_ = 1; re.lit_lens_[0] = uint8_t(n);
                } else if (p.nodes[inner].kind == AST_ALT && p.nodes[inner].child_count <= kMaxLits) {
                    int ac = p.nodes[inner].child_count, as = p.nodes[inner].child_start;
                    bool ok = true;
                    for (int i = 0; i < ac; i++) {
                        int m = extract_exact(p, p.children[as + i], re.lits_[i], kMaxLitLen);
                        if (m < 1) { ok = false; break; }
                        re.lit_lens_[i] = uint8_t(m);
                    }
                    if (ok) {
                        re.pre_mode_ = PRE_MULTI_LIT; re.word_left_ = wl; re.word_right_ = wr;
                        re.lit_count_ = ac; init_teddy();
                    }
                }
            }
        }
    }

    if (re.pre_mode_ == PRE_NONE && re.num_groups_ == 1 && !re.has_assertions_) {
        int n = extract_exact(p, core, re.lits_[0], kMaxLitLen);
        if (n >= 1) {
            re.pre_mode_ = PRE_EXACT_LIT; re.lit_count_ = 1; re.lit_lens_[0] = uint8_t(n);
        } else if (cn.kind == AST_ALT && cn.child_count <= kMaxLits) {
            bool ok = true;
            for (int i = 0; i < cn.child_count; i++) {
                int m = extract_exact(p, p.children[cn.child_start + i], re.lits_[i], kMaxLitLen);
                if (m < 1) { ok = false; break; }
                re.lit_lens_[i] = uint8_t(m);
            }
            if (ok) { re.pre_mode_ = PRE_MULTI_LIT; re.lit_count_ = cn.child_count; init_teddy(); }
        }
    }

    if (re.pre_mode_ == PRE_NONE && cn.kind == AST_CONCAT) {
        if (cn.child_count > 0 && p.nodes[p.children[cn.child_start]].kind == AST_ASSERT &&
            p.nodes[p.children[cn.child_start]].byte_val == ASSERT_BOL) {
            re.start_bol_ = true;
        }
        int prefix_exact = 0, best_len = 0, best_off = 0, cur_len = 0, cur_off = 0;
        uint8_t best_lit[kMaxLitLen]{}, cur_lit[kMaxLitLen]{};
        for (int i = 0; i < cn.child_count; i++) {
            int cid = p.children[cn.child_start + i];
            const AstNode &sn = p.nodes[cid];
            if (sn.kind == AST_BYTE && prefix_exact >= 0 && cur_len < kMaxLitLen) {
                if (cur_len == 0) cur_off = prefix_exact;
                cur_lit[cur_len++] = sn.byte_val;
                if (cur_len > best_len) {
                    best_len = cur_len; best_off = cur_off;
                    std::memcpy(best_lit, cur_lit, size_t(cur_len));
                }
                prefix_exact += 1;
            } else {
                cur_len = 0;
                auto [cmin, cmax] = ast_len_bounds(p, cid);
                if (prefix_exact >= 0 && cmin == cmax && cmax >= 0 && prefix_exact + cmax <= 256) prefix_exact += cmax;
                else prefix_exact = -1;
            }
        }
        if (best_len >= 2 || (best_len == 1 && best_off == 0)) {
            re.pre_mode_ = PRE_FIXED_INNER; re.lit_count_ = 1;
            re.lit_lens_[0] = uint8_t(best_len);
            std::memcpy(re.lits_[0], best_lit, size_t(best_len));
            re.fixed_offset_ = best_off;
        }
    }

    NfaBuilder b_vm{{}, re.classes_}, b_fwd{{}, re.classes_}, b_rev{{}, re.classes_};
    int s0 = b_vm.emit(OP_SAVE); b_vm.insts[s0].slot_or_cls = 0;
    Frag fv = compile_ast(p, b_vm, root, false, true);
    b_vm.insts[s0].out1 = fv.s;
    int s1 = b_vm.emit(OP_SAVE); b_vm.insts[s1].slot_or_cls = 1;
    b_vm.insts[fv.e].out1 = s1;
    b_vm.insts[s1].out1 = b_vm.emit(OP_MATCH);
    re.vm_insts_ = std::move(b_vm.insts);
    re.vm_start_ = s0;

    Frag ff = compile_ast(p, b_fwd, root, false, false);
    b_fwd.insts[ff.e].out1 = b_fwd.emit(OP_MATCH);
    re.fwd_insts_ = std::move(b_fwd.insts);
    re.fwd_start_ = ff.s;

    Frag fr = compile_ast(p, b_rev, root, true, false);
    b_rev.insts[fr.e].out1 = b_rev.emit(OP_MATCH);
    re.rev_insts_ = std::move(b_rev.insts);
    re.rev_start_ = fr.s;

    // Byte equivalence classes
    uint64_t sig_lo[256]{}, sig_hi[256]{};
    int bit = 0;
    for (const auto &in : re.fwd_insts_) {
        if (bit >= 128) break;
        if (in.op == OP_BYTE) {
            if (bit < 64) sig_lo[in.byte_val] |= 1ull << bit;
            else sig_hi[in.byte_val] |= 1ull << (bit - 64);
            bit++;
        } else if (in.op == OP_CLASS) {
            const auto &bm = re.classes_[in.slot_or_cls];
            for (int c = 0; c < 256; c++) {
                if (bm_test(bm, uint8_t(c))) {
                    if (bit < 64) sig_lo[c] |= 1ull << bit;
                    else sig_hi[c] |= 1ull << (bit - 64);
                }
            }
            bit++;
        }
    }
    if (bit >= 128) {
        for (int c = 0; c < 256; c++) { re.byte_cls_[c] = uint8_t(c); re.cls_rep_[c] = uint8_t(c); }
    } else {
        uint64_t rlo[256]{}, rhi[256]{};
        int ncls = 0;
        for (int c = 0; c < 256; c++) {
            int found = -1;
            for (int k = 0; k < ncls; k++) if (rlo[k] == sig_lo[c] && rhi[k] == sig_hi[c]) { found = k; break; }
            if (found < 0) {
                found = ncls++; rlo[found] = sig_lo[c]; rhi[found] = sig_hi[c];
                re.cls_rep_[found] = uint8_t(c);
            }
            re.byte_cls_[c] = uint8_t(found);
        }
    }

    // Start-state contiguous byte ranges
    if (!re.has_assertions_ && re.fwd_insts_.size() <= 512) {
        uint32_t vis[512]{};
        int32_t list[512];
        int cnt = 0;
        dfa_eps_closure(re.fwd_insts_, re.fwd_start_, 1, vis, list, cnt, true);
        uint8_t active[256]{};
        bool nullable = false;
        for (int i = 0; i < cnt; i++) {
            const auto &in = re.fwd_insts_[list[i]];
            if (in.op == OP_MATCH) { nullable = true; break; }
            if (in.op == OP_BYTE) active[in.byte_val] = 1;
            else if (in.op == OP_CLASS) {
                for (int c = 0; c < 256; c++) if (bm_test(re.classes_[in.slot_or_cls], uint8_t(c))) active[c] = 1;
            }
        }
        if (!nullable) {
            int rcnt = 0, c = 0;
            while (c < 256) {
                if (active[c]) {
                    uint8_t s = uint8_t(c);
                    while (c + 1 < 256 && active[c + 1]) c++;
                    uint8_t e = uint8_t(c);
                    if (rcnt == 0) { re.sr_lo0_ = s; re.sr_hi0_ = e; rcnt = 1; }
                    else if (rcnt == 1) { re.sr_lo1_ = s; re.sr_hi1_ = e; rcnt = 2; }
                    else { rcnt = 0; break; }
                }
                c++;
            }
            re.start_ranges_ = rcnt;
        }
    }

    // One-Pass unambiguous capture DFA
    if (!re.has_assertions_ && !re.vm_insts_.empty() && re.vm_insts_.size() <= 256) {
        int32_t entry_pcs[128]{};
        std::array<int32_t, 256> pc_to_sid;
        pc_to_sid.fill(-1);
        entry_pcs[0] = re.vm_start_;
        pc_to_sid[re.vm_start_] = 0;
        int nst = 1;
        bool ok = true;
        for (const auto &in : re.vm_insts_) {
            if (in.op == OP_BYTE || in.op == OP_CLASS) {
                if (in.out1 >= 0 && pc_to_sid[in.out1] < 0) {
                    if (nst >= 128) { ok = false; break; }
                    pc_to_sid[in.out1] = nst;
                    entry_pcs[nst++] = in.out1;
                }
            }
        }
        if (ok) {
            std::vector<uint64_t> tab(size_t(nst) * 256u, 0xffffull);
            std::vector<uint8_t> hm(nst, 0), mw(nst, 0);
            std::vector<uint32_t> ms(nst, 0);
            int32_t stk_pc[256]; int stk_cnt[256]; uint32_t stk_sv[256]; uint8_t vis[256];
            for (int sid = 0; sid < nst && ok; sid++) {
                std::memset(vis, 0, re.vm_insts_.size());
                stk_pc[0] = entry_pcs[sid]; stk_cnt[0] = 0; stk_sv[0] = 0;
                int sp = 1, base = sid * 256;
                bool saw_cons = false;
                while (sp > 0) {
                    --sp;
                    int pc = stk_pc[sp], scnt = stk_cnt[sp]; uint32_t sbits = stk_sv[sp];
                    if (vis[pc]) { ok = false; break; }
                    vis[pc] = 1;
                    const auto &in = re.vm_insts_[pc];
                    if (in.op == OP_JMP) { stk_pc[sp] = in.out1; stk_cnt[sp] = scnt; stk_sv[sp] = sbits; sp++; }
                    else if (in.op == OP_SPLIT) {
                        if (sp + 2 > 256) { ok = false; break; }
                        stk_pc[sp] = in.out2; stk_cnt[sp] = scnt; stk_sv[sp] = sbits;
                        stk_pc[sp + 1] = in.out1; stk_cnt[sp + 1] = scnt; stk_sv[sp + 1] = sbits;
                        sp += 2;
                    } else if (in.op == OP_SAVE) {
                        if (scnt >= 4) { ok = false; break; }
                        uint32_t nb = sbits | ((uint32_t(in.slot_or_cls) + 1u) << (scnt * 8));
                        stk_pc[sp] = in.out1; stk_cnt[sp] = scnt + 1; stk_sv[sp] = nb; sp++;
                    } else if (in.op == OP_ASSERT) { ok = false; break; }
                    else if (in.op == OP_MATCH) {
                        hm[sid] = 1; ms[sid] = sbits;
                        if (!saw_cons) mw[sid] = 1;
                        sp = 0;
                    } else if (in.op == OP_BYTE) {
                        saw_cons = true;
                        if ((tab[base + in.byte_val] & 0xffffull) != 0xffffull) { ok = false; break; }
                        tab[base + in.byte_val] = uint64_t(pc_to_sid[in.out1]) | (uint64_t(sbits) << 16);
                    } else if (in.op == OP_CLASS) {
                        saw_cons = true;
                        uint64_t ent = uint64_t(pc_to_sid[in.out1]) | (uint64_t(sbits) << 16);
                        for (int c = 0; c < 256; c++) {
                            if (bm_test(re.classes_[in.slot_or_cls], uint8_t(c))) {
                                if ((tab[base + c] & 0xffffull) != 0xffffull) { ok = false; break; }
                                tab[base + c] = ent;
                            }
                        }
                    }
                }
            }
            if (ok) {
                re.onepass_ok_ = true;
                re.onepass_table_ = std::move(tab);
                re.onepass_has_match_ = std::move(hm);
                re.onepass_match_wins_ = std::move(mw);
                re.onepass_match_saves_ = std::move(ms);
            }
        }
    }
    return re;
}

namespace {

uint32_t next_gen(Scratch &sc, size_t max_nfa) noexcept {
    uint32_t g = ++sc.visit_gen;
    if (g == 0) [[unlikely]] {
        std::fill_n(sc.visited.data(), max_nfa, 0u);
        g = sc.visit_gen = 1;
    }
    return g;
}

int dfa_intern(Scratch::LazyDfa &d, std::span<const Regex::NfaInst> insts,
               const int32_t *list, int cnt, uint8_t parent_spawn) {
    bool first_m = cnt > 0 && insts[list[0]].op == OP_MATCH;
    int32_t filt[512];
    int fcnt = 0;
    uint8_t has_m = 0;
    for (int i = 0; i < cnt; i++) {
        if (insts[list[i]].op == OP_MATCH) has_m = 1;
        else if (fcnt < 512) filt[fcnt++] = list[i];
    }
    if (first_m) return -1000;
    if (fcnt == 0) return has_m ? -1000 : -2000;
    uint8_t nspawn = (parent_spawn && !has_m) ? 1 : 0;

    for (int sid = 1; sid < d.state_count; sid++) {
        if (d.nfa_len[sid] == fcnt && d.is_match[sid] == has_m && d.spawn_mode[sid] == nspawn &&
            std::memcmp(&d.nfa_pool[d.nfa_off[sid]], filt, size_t(fcnt) * sizeof(int32_t)) == 0) {
            return sid;
        }
    }
    if (d.state_count >= kDfaCap) return -3000;
    int sid = d.state_count++;
    d.nfa_off[sid] = int32_t(d.nfa_pool.size());
    d.nfa_len[sid] = fcnt;
    d.nfa_pool.insert(d.nfa_pool.end(), filt, filt + fcnt);
    d.is_match[sid] = has_m;
    d.spawn_mode[sid] = nspawn;
    d.first_match[sid] = 0;
    std::fill_n(&d.trans[size_t(sid) * 256u], 256u, DFA_UNCOMPILED);
    return sid;
}

int32_t dfa_compile_step(const Regex &re, Scratch &sc, Scratch::LazyDfa &d,
                         std::span<const Regex::NfaInst> insts, int nfa_start,
                         int sid, uint8_t byte_val, bool trunc) {
    uint8_t spawn_start = d.spawn_mode[sid];
    uint8_t cls_id = re.byte_cls_[byte_val];
    uint8_t rep = re.cls_rep_[cls_id];
    uint32_t gen = next_gen(sc, insts.size());
    int out_cnt = 0;
    const int32_t *src = &d.nfa_pool[d.nfa_off[sid]];
    int src_len = d.nfa_len[sid];
    bool hit_m = false;

    for (int i = 0; i < src_len; i++) {
        const auto &in = insts[src[i]];
        bool ok = (in.op == OP_BYTE && in.byte_val == rep) ||
                  (in.op == OP_CLASS && bm_test(re.classes_[in.slot_or_cls], rep));
        if (ok && dfa_eps_closure(insts, in.out1, gen, sc.visited.data(), sc.next_states.data(), out_cnt, trunc)) {
            hit_m = true;
            break;
        }
    }
    if (!hit_m && spawn_start) {
        for (int i = 0; i < out_cnt; i++) if (insts[sc.next_states[i]].op == OP_MATCH) { hit_m = true; break; }
        if (!hit_m) dfa_eps_closure(insts, nfa_start, gen, sc.visited.data(), sc.next_states.data(), out_cnt, trunc);
    }

    int target = dfa_intern(d, insts, sc.next_states.data(), out_cnt, spawn_start);
    int32_t enc = target == -1000 ? DFA_STOP_MATCH
        : target == -2000 ? DFA_DEAD
        : target < 0 ? DFA_OVERFLOW
        : d.is_match[target] ? -(DFA_MATCH_BASE | (target << 8)) : (target << 8);
    if (enc != DFA_OVERFLOW) {
        int32_t *row = &d.trans[size_t(sid) * 256u];
        for (int c = 0; c < 256; c++) if (re.byte_cls_[c] == cls_id) row[c] = enc;
    }
    return enc;
}

void ensure_seeded(const Regex &re, Scratch &sc) {
    if (sc.fwd.state_count > 1) return;
    uint32_t gen = next_gen(sc, re.fwd_insts_.size());
    int cnt = 0;
    dfa_eps_closure(re.fwd_insts_, re.fwd_start_, gen, sc.visited.data(), sc.next_states.data(), cnt, true);
    uint8_t fm = (cnt > 0 && re.fwd_insts_[sc.next_states[0]].op == OP_MATCH) ? 1 : 0;
    uint8_t hm = 0; int fcnt = 0;
    for (int i = 0; i < cnt; i++) {
        if (re.fwd_insts_[sc.next_states[i]].op == OP_MATCH) hm = 1;
        else sc.curr_states[fcnt++] = sc.next_states[i];
    }
    sc.fwd.state_count = 3;
    sc.fwd.nfa_off[1] = 0; sc.fwd.nfa_len[1] = fcnt;
    sc.fwd.nfa_pool.assign(sc.curr_states.data(), sc.curr_states.data() + fcnt);
    sc.fwd.is_match[1] = hm; sc.fwd.spawn_mode[1] = hm ? 0 : 1; sc.fwd.first_match[1] = fm;

    sc.fwd.nfa_off[2] = fcnt; sc.fwd.nfa_len[2] = fcnt;
    sc.fwd.nfa_pool.insert(sc.fwd.nfa_pool.end(), sc.curr_states.data(), sc.curr_states.data() + fcnt);
    sc.fwd.is_match[2] = hm; sc.fwd.spawn_mode[2] = 0; sc.fwd.first_match[2] = fm;
    std::fill_n(&sc.fwd.trans[256], 512u, DFA_UNCOMPILED);

    gen = next_gen(sc, re.rev_insts_.size());
    cnt = 0;
    dfa_eps_closure(re.rev_insts_, re.rev_start_, gen, sc.visited.data(), sc.next_states.data(), cnt, false);
    hm = 0; fcnt = 0;
    for (int i = 0; i < cnt; i++) {
        if (re.rev_insts_[sc.next_states[i]].op == OP_MATCH) hm = 1;
        else sc.curr_states[fcnt++] = sc.next_states[i];
    }
    sc.rev.state_count = 2;
    sc.rev.nfa_off[1] = 0; sc.rev.nfa_len[1] = fcnt;
    sc.rev.nfa_pool.assign(sc.curr_states.data(), sc.curr_states.data() + fcnt);
    sc.rev.is_match[1] = hm; sc.rev.spawn_mode[1] = 0; sc.rev.first_match[1] = 0;
    std::fill_n(&sc.rev.trans[256], 256u, DFA_UNCOMPILED);
}

bool check_assert(uint8_t kind, std::span<const uint8_t> text, size_t pos) noexcept {
    size_t len = text.size();
    switch (kind) {
        case ASSERT_BOL: return pos == 0 || text[pos - 1] == '\n';
        case ASSERT_EOL: return pos == len || text[pos] == '\n';
        case ASSERT_BOS: return pos == 0;
        case ASSERT_EOS: return pos == len;
        case ASSERT_WORD: return (pos > 0 && is_word(text[pos - 1])) != (pos < len && is_word(text[pos]));
        default:          return (pos > 0 && is_word(text[pos - 1])) == (pos < len && is_word(text[pos]));
    }
}

bool vm_add_thread(const Regex &re, Scratch &sc, int pc, std::span<const uint8_t> text, size_t pos,
                   uint32_t gen, const ptrdiff_t *slots, int nslots, int &next_cnt) {
    if (sc.visited[pc] == gen) return false;
    sc.visited[pc] = gen;
    const auto &in = re.vm_insts_[pc];
    switch (in.op) {
        case OP_JMP: return vm_add_thread(re, sc, in.out1, text, pos, gen, slots, nslots, next_cnt);
        case OP_SPLIT:
            if (vm_add_thread(re, sc, in.out1, text, pos, gen, slots, nslots, next_cnt)) return true;
            return vm_add_thread(re, sc, in.out2, text, pos, gen, slots, nslots, next_cnt);
        case OP_ASSERT:
            if (!check_assert(in.byte_val, text, pos)) return false;
            return vm_add_thread(re, sc, in.out1, text, pos, gen, slots, nslots, next_cnt);
        case OP_SAVE: {
            ptrdiff_t tmp[kMaxGroups * 2];
            std::memcpy(tmp, slots, size_t(nslots) * sizeof(ptrdiff_t));
            tmp[in.slot_or_cls] = ptrdiff_t(pos);
            return vm_add_thread(re, sc, in.out1, text, pos, gen, tmp, nslots, next_cnt);
        }
        default: {
            int idx = next_cnt++;
            sc.next_states[idx] = pc;
            std::memcpy(&sc.vm_next_slots[size_t(idx) * size_t(nslots)], slots, size_t(nslots) * sizeof(ptrdiff_t));
            return in.op == OP_MATCH;
        }
    }
}

bool pikevm_exec(const Regex &re, std::span<const uint8_t> text, size_t start_pos, size_t limit_end,
                 bool anchored, Scratch &sc, ptrdiff_t *out_slots) {
    int nslots = re.num_groups_ * 2;
    ptrdiff_t init_sl[kMaxGroups * 2];
    std::fill_n(init_sl, nslots, ptrdiff_t(-1));
    std::fill_n(out_slots, nslots, ptrdiff_t(-1));
    int curr_cnt = 0;
    bool matched = false;

    for (size_t pos = start_pos; pos <= limit_end; pos++) {
        if (pos == start_pos) {
            uint32_t g0 = next_gen(sc, re.vm_insts_.size());
            int scnt = 0;
            vm_add_thread(re, sc, re.vm_start_, text, pos, g0, init_sl, nslots, scnt);
            std::copy_n(sc.next_states.data(), scnt, sc.curr_states.data());
            std::copy_n(sc.vm_next_slots.data(), size_t(scnt) * size_t(nslots), sc.vm_curr_slots.data());
            curr_cnt = scnt;
        }
        bool hit_now = false;
        for (int i = 0; i < curr_cnt; i++) {
            if (re.vm_insts_[sc.curr_states[i]].op == OP_MATCH) {
                std::copy_n(&sc.vm_curr_slots[size_t(i) * size_t(nslots)], nslots, out_slots);
                matched = true; hit_now = true; break;
            }
        }
        if (curr_cnt == 0 && (matched || (anchored && pos > start_pos))) break;
        if (hit_now && curr_cnt > 0 && re.vm_insts_[sc.curr_states[0]].op == OP_MATCH) break;
        if (pos == limit_end) break;

        uint8_t b = text[pos];
        uint32_t gen = next_gen(sc, re.vm_insts_.size());
        int next_cnt = 0;
        bool stop_spawn = matched;
        for (int i = 0; i < curr_cnt; i++) {
            int pc = sc.curr_states[i];
            const auto &in = re.vm_insts_[pc];
            if (in.op == OP_MATCH) break;
            bool ok = (in.op == OP_BYTE && in.byte_val == b) ||
                      (in.op == OP_CLASS && bm_test(re.classes_[in.slot_or_cls], b));
            if (ok && vm_add_thread(re, sc, in.out1, text, pos + 1, gen,
                                    &sc.vm_curr_slots[size_t(i) * size_t(nslots)], nslots, next_cnt)) {
                stop_spawn = true; break;
            }
        }
        if (!anchored && !stop_spawn) vm_add_thread(re, sc, re.vm_start_, text, pos + 1, gen, init_sl, nslots, next_cnt);
        std::swap(sc.curr_states, sc.next_states);
        std::swap(sc.vm_curr_slots, sc.vm_next_slots);
        curr_cnt = next_cnt;
    }
    return matched;
}

bool onepass_anchored(const Regex &re, std::span<const uint8_t> text, size_t start_pos, size_t limit_end,
                      ptrdiff_t *out_slots) noexcept {
    int nslots = re.num_groups_ * 2;
    ptrdiff_t work[kMaxGroups * 2];
    std::fill_n(work, nslots, ptrdiff_t(-1));
    std::fill_n(out_slots, nslots, ptrdiff_t(-1));
    work[0] = ptrdiff_t(start_pos);
    bool matched = false;
    int sid = 0;
    size_t pos = start_pos;
    const uint64_t *tab = re.onepass_table_.data();
    while (pos < limit_end) {
        if (re.onepass_has_match_[sid]) {
            std::copy_n(work, nslots, out_slots);
            apply_saves(re.onepass_match_saves_[sid], ptrdiff_t(pos), out_slots);
            matched = true;
            if (re.onepass_match_wins_[sid]) return true;
        }
        uint64_t entry = tab[(sid << 8) | text[pos]];
        int next_sid = int(entry & 0xffffull);
        if (next_sid == 0xffff) return matched;
        uint32_t saves = uint32_t(entry >> 16);
        if (saves) apply_saves(saves, ptrdiff_t(pos), work);
        sid = next_sid;
        pos++;
    }
    if (re.onepass_has_match_[sid]) {
        std::copy_n(work, nslots, out_slots);
        apply_saves(re.onepass_match_saves_[sid], ptrdiff_t(pos), out_slots);
        matched = true;
    }
    return matched;
}

inline bool check_word_bounds(const Regex &re, std::span<const uint8_t> text, size_t s, size_t e) noexcept {
    size_t len = text.size();
    if (re.word_left_ && ((s > 0 && is_word(text[s - 1])) == (s < len && is_word(text[s])))) return false;
    if (re.word_right_ && ((e > 0 && is_word(text[e - 1])) == (e < len && is_word(text[e])))) return false;
    return true;
}

bool verify_multi_lit(const Regex &re, std::span<const uint8_t> text, size_t pos, uint8_t bmask, size_t &out_e) noexcept {
    for (int i = 0; i < re.lit_count_; i++) {
        if ((bmask & uint8_t(1u << (i & 7))) == 0) continue;
        size_t m = re.lit_lens_[i];
        if (pos + m <= text.size() && std::memcmp(text.data() + pos, re.lits_[i], m) == 0 &&
            check_word_bounds(re, text, pos, pos + m)) {
            out_e = pos + m;
            return true;
        }
    }
    return false;
}

bool dfa_find_anchored(const Regex &re, std::span<const uint8_t> text, size_t start_pos, Scratch &sc, size_t &out_end) {
    ensure_seeded(re, sc);
    auto &fwd = sc.fwd;
    if (fwd.first_match[2]) { out_end = start_pos; return true; }
    ptrdiff_t last_end = fwd.is_match[2] ? ptrdiff_t(start_pos) : -1;
    if (fwd.nfa_len[2] == 0) {
        if (last_end >= 0) { out_end = size_t(last_end); return true; }
        return false;
    }
    int32_t state = 2 << 8;
    int32_t *trans = fwd.trans.data();
    size_t len = text.size(), p = start_pos;
    while (p < len) {
        int32_t next = trans[state | text[p]];
        if (next >= 0) [[likely]] { state = next; p++; continue; }
        if (next == DFA_UNCOMPILED) {
            next = dfa_compile_step(re, sc, fwd, re.fwd_insts_, re.fwd_start_, state >> 8, text[p], true);
            if (next == DFA_OVERFLOW) {
                ptrdiff_t sl[kMaxGroups * 2];
                if (!pikevm_exec(re, text, start_pos, len, true, sc, sl)) return false;
                out_end = size_t(sl[1]); return true;
            }
            if (next >= 0) { state = next; p++; continue; }
        }
        if (next == DFA_STOP_MATCH) { last_end = ptrdiff_t(p + 1); break; }
        if (next == DFA_DEAD) break;
        last_end = ptrdiff_t(p + 1);
        state = (-next) & 0xff00;
        p++;
    }
    if (last_end < 0) return false;
    out_end = size_t(last_end);
    return true;
}

} // namespace

bool Regex::find_at(std::span<const uint8_t> text, size_t start_pos,
                    Scratch &sc, size_t &out_start, size_t &out_end) const {
    size_t len = text.size();
    const uint8_t *ptr = text.data();
    if (start_pos > len) return false;

    if (pre_mode_ == PRE_EXACT_LIT) {
        size_t m = lit_lens_[0], cur = start_pos;
        while (cur + m <= len) {
            const uint8_t *hit = find_subslice(ptr + cur, len - cur, lits_[0], m);
            if (!hit) return false;
            size_t s = size_t(hit - ptr);
            if (check_word_bounds(*this, text, s, s + m)) { out_start = s; out_end = s + m; return true; }
            cur = s + 1;
        }
        return false;
    }

    if (pre_mode_ == PRE_MULTI_LIT) {
        size_t pos = start_pos;
        if (teddy_two_byte_ && len >= 17) {
#if defined(RX_CPP_NEON)
            uint8x16_t vlo0 = vld1q_u8(teddy_lo0_), vhi0 = vld1q_u8(teddy_hi0_);
            uint8x16_t vlo1 = vld1q_u8(teddy_lo1_), vhi1 = vld1q_u8(teddy_hi1_);
            uint8x16_t m0f = vdupq_n_u8(0x0f), zero = vdupq_n_u8(0);
            while (pos + 17 <= len) {
                uint8x16_t c0 = vld1q_u8(ptr + pos), c1 = vld1q_u8(ptr + pos + 1);
                uint8x16_t r0 = vandq_u8(vqtbl1q_u8(vlo0, vandq_u8(c0, m0f)), vqtbl1q_u8(vhi0, vshrq_n_u8(c0, 4)));
                uint8x16_t r1 = vandq_u8(vqtbl1q_u8(vlo1, vandq_u8(c1, m0f)), vqtbl1q_u8(vhi1, vshrq_n_u8(c1, 4)));
                uint8x16_t cand = vandq_u8(r0, r1);
                uint64x2_t pairs = vreinterpretq_u64_u8(vcgtq_u8(cand, zero));
                if ((vgetq_lane_u64(pairs, 0) | vgetq_lane_u64(pairs, 1)) != 0) [[unlikely]] {
                    uint8_t lanes[16];
                    vst1q_u8(lanes, cand);
                    for (int k = 0; k < 16; k++) {
                        if (lanes[k] && verify_multi_lit(*this, text, pos + size_t(k), lanes[k], out_end)) {
                            out_start = pos + size_t(k); return true;
                        }
                    }
                }
                pos += 16;
            }
#elif defined(RX_CPP_SSSE3)
            __m128i vlo0 = _mm_loadu_si128(reinterpret_cast<const __m128i *>(teddy_lo0_));
            __m128i vhi0 = _mm_loadu_si128(reinterpret_cast<const __m128i *>(teddy_hi0_));
            __m128i vlo1 = _mm_loadu_si128(reinterpret_cast<const __m128i *>(teddy_lo1_));
            __m128i vhi1 = _mm_loadu_si128(reinterpret_cast<const __m128i *>(teddy_hi1_));
            __m128i m0f = _mm_set1_epi8(0x0f), zero = _mm_setzero_si128();
            while (pos + 17 <= len) {
                __m128i c0 = _mm_loadu_si128(reinterpret_cast<const __m128i *>(ptr + pos));
                __m128i c1 = _mm_loadu_si128(reinterpret_cast<const __m128i *>(ptr + pos + 1));
                __m128i r0 = _mm_and_si128(_mm_shuffle_epi8(vlo0, _mm_and_si128(c0, m0f)),
                                           _mm_shuffle_epi8(vhi0, _mm_and_si128(_mm_srli_epi16(c0, 4), m0f)));
                __m128i r1 = _mm_and_si128(_mm_shuffle_epi8(vlo1, _mm_and_si128(c1, m0f)),
                                           _mm_shuffle_epi8(vhi1, _mm_and_si128(_mm_srli_epi16(c1, 4), m0f)));
                __m128i cand = _mm_and_si128(r0, r1);
                uint32_t bits = uint32_t(_mm_movemask_epi8(_mm_cmpgt_epi8(cand, zero)));
                if (bits != 0) [[unlikely]] {
                    uint8_t lanes[16];
                    _mm_storeu_si128(reinterpret_cast<__m128i *>(lanes), cand);
                    while (bits) {
                        int k = std::countr_zero(bits);
                        if (verify_multi_lit(*this, text, pos + size_t(k), lanes[k], out_end)) {
                            out_start = pos + size_t(k); return true;
                        }
                        bits &= bits - 1u;
                    }
                }
                pos += 16;
            }
#endif
        }
        while (pos < len) {
            uint8_t b0 = ptr[pos];
            uint8_t m = teddy_lo0_[b0 & 0x0f] & teddy_hi0_[b0 >> 4];
            if (m && teddy_two_byte_) {
                if (pos + 1 >= len) break;
                uint8_t b1 = ptr[pos + 1];
                m &= teddy_lo1_[b1 & 0x0f] & teddy_hi1_[b1 >> 4];
            }
            if (m && verify_multi_lit(*this, text, pos, m, out_end)) { out_start = pos; return true; }
            pos++;
        }
        return false;
    }

    if (pre_mode_ == PRE_FIXED_INNER) {
        size_t k = size_t(fixed_offset_), m = lit_lens_[0], sf = start_pos + k;
        ptrdiff_t sl[kMaxGroups * 2];
        while (sf + m <= len) {
            const uint8_t *hit = find_subslice(ptr + sf, len - sf, lits_[0], m);
            if (!hit) return false;
            size_t cand = size_t(hit - ptr) - k;
            if (!has_assertions_) {
                size_t ep = 0;
                if (dfa_find_anchored(*this, text, cand, sc, ep)) { out_start = cand; out_end = ep; return true; }
            } else if (pikevm_exec(*this, text, cand, len, true, sc, sl)) {
                out_start = size_t(sl[0]); out_end = size_t(sl[1]); return true;
            }
            sf = size_t(hit - ptr) + 1;
        }
        return false;
    }

    if (start_bol_) {
        size_t cur = start_pos;
        ptrdiff_t sl[kMaxGroups * 2];
        if (cur > 0 && ptr[cur - 1] != '\n') {
            const auto *nl = static_cast<const uint8_t *>(std::memchr(ptr + cur, '\n', len - cur));
            if (!nl) return false;
            cur = size_t(nl - ptr) + 1;
        }
        while (cur <= len) {
            if (pikevm_exec(*this, text, cur, len, true, sc, sl)) {
                out_start = size_t(sl[0]); out_end = size_t(sl[1]); return true;
            }
            if (cur >= len) break;
            const auto *nl = static_cast<const uint8_t *>(std::memchr(ptr + cur, '\n', len - cur));
            if (!nl) break;
            cur = size_t(nl - ptr) + 1;
        }
        return false;
    }

    if (!has_assertions_) {
        ensure_seeded(*this, sc);
        auto &fwd = sc.fwd;
        if (fwd.first_match[1]) { out_start = start_pos; out_end = start_pos; return true; }
        ptrdiff_t last_end = fwd.is_match[1] ? ptrdiff_t(start_pos) : -1;
        int32_t state = 1 << 8;
        int32_t *trans = fwd.trans.data();
        size_t p = start_pos;
#if defined(RX_CPP_NEON)
        uint8x16_t vlo0 = vdupq_n_u8(sr_lo0_), vhi0 = vdupq_n_u8(sr_hi0_);
        uint8x16_t vlo1 = vdupq_n_u8(sr_lo1_), vhi1 = vdupq_n_u8(sr_hi1_);
#endif
        while (p < len) {
#if defined(RX_CPP_NEON)
            if (state == (1 << 8) && start_ranges_ > 0 && last_end < 0) {
                while (p + 16 <= len) {
                    uint8x16_t ch = vld1q_u8(ptr + p);
                    uint8x16_t m = vandq_u8(vcgeq_u8(ch, vlo0), vcleq_u8(ch, vhi0));
                    if (start_ranges_ == 2) m = vorrq_u8(m, vandq_u8(vcgeq_u8(ch, vlo1), vcleq_u8(ch, vhi1)));
                    uint64x2_t pairs = vreinterpretq_u64_u8(m);
                    if ((vgetq_lane_u64(pairs, 0) | vgetq_lane_u64(pairs, 1)) != 0) break;
                    p += 16;
                }
                if (p >= len) break;
            }
#endif
            int32_t next = trans[state | ptr[p]];
            if (next >= 0) [[likely]] { state = next; p++; continue; }
            if (next == DFA_UNCOMPILED) {
                next = dfa_compile_step(*this, sc, fwd, fwd_insts_, fwd_start_, state >> 8, ptr[p], true);
                if (next == DFA_OVERFLOW) {
                    ptrdiff_t sl[kMaxGroups * 2];
                    if (!pikevm_exec(*this, text, start_pos, len, false, sc, sl)) return false;
                    out_start = size_t(sl[0]); out_end = size_t(sl[1]); return true;
                }
                if (next >= 0) { state = next; p++; continue; }
            }
            if (next == DFA_STOP_MATCH) { last_end = ptrdiff_t(p + 1); break; }
            if (next == DFA_DEAD) break;
            last_end = ptrdiff_t(p + 1);
            state = (-next) & 0xff00;
            p++;
        }
        if (last_end < 0) return false;
        size_t mend = size_t(last_end);
        if (mend == start_pos) { out_start = start_pos; out_end = start_pos; return true; }

        auto &rev = sc.rev;
        int32_t *rtrans = rev.trans.data();
        size_t best_s = rev.is_match[1] ? mend : start_pos;
        int32_t rstate = 1 << 8;
        size_t q = mend;
        while (q > start_pos) {
            --q;
            int32_t rnext = rtrans[rstate | ptr[q]];
            if (rnext >= 0) [[likely]] { rstate = rnext; continue; }
            if (rnext == DFA_UNCOMPILED) {
                rnext = dfa_compile_step(*this, sc, rev, rev_insts_, rev_start_, rstate >> 8, ptr[q], false);
                if (rnext == DFA_OVERFLOW) {
                    ptrdiff_t sl[kMaxGroups * 2];
                    pikevm_exec(*this, text, start_pos, mend, false, sc, sl);
                    out_start = size_t(sl[0]); out_end = size_t(sl[1]); return true;
                }
                if (rnext >= 0) { rstate = rnext; continue; }
            }
            if (rnext == DFA_DEAD) break;
            best_s = q;
            if (rnext == DFA_STOP_MATCH) break;
            rstate = (-rnext) & 0xff00;
        }
        out_start = best_s; out_end = mend;
        return true;
    }

    ptrdiff_t sl[kMaxGroups * 2];
    if (!pikevm_exec(*this, text, start_pos, len, false, sc, sl)) return false;
    out_start = size_t(sl[0]); out_end = size_t(sl[1]);
    return true;
}

bool Regex::captures_at(std::span<const uint8_t> text, size_t start_pos,
                        Scratch &sc, std::span<ptrdiff_t> out_slots) const {
    size_t len = text.size();
    const uint8_t *ptr = text.data();
    if (pre_mode_ == PRE_FIXED_INNER) {
        size_t k = size_t(fixed_offset_), m = lit_lens_[0], sf = start_pos + k;
        while (sf + m <= len) {
            const uint8_t *hit = find_subslice(ptr + sf, len - sf, lits_[0], m);
            if (!hit) return false;
            size_t cand = size_t(hit - ptr) - k;
            if (onepass_ok_) {
                if (onepass_anchored(*this, text, cand, len, out_slots.data())) return true;
            } else if (!has_assertions_) {
                size_t ep = 0;
                if (dfa_find_anchored(*this, text, cand, sc, ep)) {
                    return pikevm_exec(*this, text, cand, ep, true, sc, out_slots.data());
                }
            } else if (pikevm_exec(*this, text, cand, len, true, sc, out_slots.data())) {
                return true;
            }
            sf = size_t(hit - ptr) + 1;
        }
        return false;
    }
    size_t s = 0, e = 0;
    if (!find_at(text, start_pos, sc, s, e)) return false;
    if (onepass_ok_) return onepass_anchored(*this, text, s, e, out_slots.data());
    return pikevm_exec(*this, text, s, e, true, sc, out_slots.data());
}

size_t Regex::scan_stats(std::span<const uint8_t> text, Scratch &sc,
                         bool with_captures, uint32_t &out_checksum) const {
    sc.reset();
    uint32_t h = 2166136261u;
    size_t count = 0, pos = 0, len = text.size();
    if (!with_captures) {
        size_t s = 0, e = 0;
        while (pos <= len && find_at(text, pos, sc, s, e)) {
            h = (h ^ uint32_t(s)) * 16777619u;
            h = (h ^ uint32_t(e)) * 16777619u;
            count++;
            pos = (e > s) ? e : s + 1;
        }
    } else {
        ptrdiff_t slots[kMaxGroups * 2];
        std::span<ptrdiff_t> sp(slots, size_t(num_groups_ * 2));
        while (pos <= len && captures_at(text, pos, sc, sp)) {
            for (int g = 0; g < num_groups_; g++) {
                uint32_t gs = slots[2 * g] < 0 ? 0xffffffffu : uint32_t(slots[2 * g]);
                uint32_t ge = slots[2 * g + 1] < 0 ? 0xffffffffu : uint32_t(slots[2 * g + 1]);
                h = (h ^ gs) * 16777619u;
                h = (h ^ ge) * 16777619u;
            }
            count++;
            size_t s = size_t(slots[0]), e = size_t(slots[1]);
            pos = (e > s) ? e : s + 1;
        }
    }
    out_checksum = h;
    return count;
}

} // namespace tzbench::regex_engine
