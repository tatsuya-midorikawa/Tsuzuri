# Idiomatic pure Python 3 regular expression engine (zero external libraries / no `re` module).

from __future__ import annotations

MAX_GROUPS = 16
MAX_LITS = 16
MAX_LIT_LEN = 32
DFA_CAP = 256
DFA_TABLE_SIZE = DFA_CAP * 256
DFA_MASK = DFA_TABLE_SIZE - 1

ASSERT_BOL, ASSERT_EOL, ASSERT_WORD, ASSERT_NOT_WORD, ASSERT_BOS, ASSERT_EOS = 1, 2, 4, 8, 16, 32
OP_MATCH, OP_BYTE, OP_CLASS, OP_SPLIT, OP_JMP, OP_SAVE, OP_ASSERT = 0, 1, 2, 3, 4, 5, 6
PRE_NONE, PRE_EXACT_LIT, PRE_MULTI_LIT, PRE_FIXED_INNER = 0, 1, 2, 3
DFA_UNCOMPILED, DFA_DEAD, DFA_STOP_MATCH, DFA_OVERFLOW, DFA_MATCH_BASE = -1, -2, -3, -4, 0x10000

ALL_256_MASK = (1 << 256) - 1
WORD_TABLE = tuple(
    (48 <= c <= 57) or (65 <= c <= 90) or (97 <= c <= 122) or (c == 95)
    for c in range(256)
)


def _add_byte_ci(bm: int, c: int, ci: bool) -> int:
    bm |= 1 << c
    if ci:
        if 97 <= c <= 122:
            bm |= 1 << (c - 32)
        elif 65 <= c <= 90:
            bm |= 1 << (c + 32)
    return bm


def _shorthand_mask(esc: int) -> int:
    tmp = 0
    lo = esc | 32
    if lo == 100:
        for c in range(48, 58):
            tmp |= 1 << c
    elif lo == 119:
        for c in range(97, 123):
            tmp |= 1 << c
        for c in range(65, 91):
            tmp |= 1 << c
        for c in range(48, 58):
            tmp |= 1 << c
        tmp |= 1 << 95
    elif lo == 115:
        for c in (32, 9, 10, 13, 12, 11):
            tmp |= 1 << c
    if 65 <= esc <= 90:
        tmp ^= ALL_256_MASK
    return tmp


def _hex_val(c: int) -> int:
    if 48 <= c <= 57:
        return c - 48
    if 97 <= c <= 102:
        return c - 87
    if 65 <= c <= 70:
        return c - 55
    return -1


def _parse_pattern(pat: bytes):
    pos = 0
    ci = False
    groups = 0
    n = len(pat)
    if pat.startswith(b"(?i)"):
        ci = True
        pos = 4

    def parse_escape():
        nonlocal pos
        if pos >= n:
            return 92, False
        c = pat[pos]
        pos += 1
        if c == 110:
            return 10, False
        if c == 114:
            return 13, False
        if c == 116:
            return 9, False
        if c == 102:
            return 12, False
        if c == 118:
            return 11, False
        if c in (100, 68, 119, 87, 115, 83):
            return c, True
        if c == 120 and pos + 2 <= n:
            hi, lo = _hex_val(pat[pos]), _hex_val(pat[pos + 1])
            if hi >= 0 and lo >= 0:
                pos += 2
                return (hi << 4) | lo, False
        return c, False

    def parse_class():
        nonlocal pos
        bm = 0
        neg = False
        if pos < n and pat[pos] == 94:
            neg = True
            pos += 1
        first = True
        prev_b = -1
        while pos < n:
            c = pat[pos]
            if c == 93 and not first:
                pos += 1
                break
            first = False
            if c == 45 and prev_b >= 0 and pos + 1 < n and pat[pos + 1] != 93:
                pos += 1
                if pat[pos] == 92:
                    pos += 1
                    end_b, is_sh = parse_escape()
                else:
                    end_b, is_sh = pat[pos], False
                    pos += 1
                if is_sh:
                    bm = _add_byte_ci(bm, 45, ci) | _shorthand_mask(end_b)
                elif prev_b <= end_b:
                    for b in range(prev_b, end_b + 1):
                        bm = _add_byte_ci(bm, b, ci)
                prev_b = -1
                continue
            pos += 1
            if c == 92:
                eb, is_sh = parse_escape()
                if is_sh:
                    bm |= _shorthand_mask(eb)
                    prev_b = -1
                else:
                    bm = _add_byte_ci(bm, eb, ci)
                    prev_b = eb
            else:
                bm = _add_byte_ci(bm, c, ci)
                prev_b = c
        if neg:
            bm ^= ALL_256_MASK
        return ("class", bm)

    def make_byte(b: int):
        if ci and ((97 <= b <= 122) or (65 <= b <= 90)):
            return ("class", _add_byte_ci(0, b, True))
        return ("byte", b)

    def parse_atom():
        nonlocal pos, ci, groups
        if pos >= n:
            return ("empty",)
        c = pat[pos]
        pos += 1
        if c == 46:
            return ("class", ALL_256_MASK ^ (1 << 10))
        if c == 94:
            return ("assert", ASSERT_BOL)
        if c == 36:
            return ("assert", ASSERT_EOL)
        if c == 91:
            return parse_class()
        if c == 40:
            saved_ci = ci
            is_cap = True
            gid = 0
            if pos < n and pat[pos] == 63:
                pos += 1
                is_cap = False
                while pos < n and pat[pos] not in (58, 41):
                    if pat[pos] == 105:
                        ci = True
                    pos += 1
                if pos < n and pat[pos] == 41:
                    pos += 1
                    ci = saved_ci
                    return ("empty",)
                if pos < n and pat[pos] == 58:
                    pos += 1
            else:
                groups += 1
                gid = groups
            inner = parse_alt()
            if pos < n and pat[pos] == 41:
                pos += 1
            ci = saved_ci
            return ("group", gid, inner) if is_cap else inner
        if c == 92:
            if pos < n and pat[pos] in (98, 66, 65, 122):
                pk = pat[pos]
                pos += 1
                ak = ASSERT_WORD if pk == 98 else ASSERT_NOT_WORD if pk == 66 else ASSERT_BOS if pk == 65 else ASSERT_EOS
                return ("assert", ak)
            eb, is_sh = parse_escape()
            return ("class", _shorthand_mask(eb)) if is_sh else make_byte(eb)
        return make_byte(c)

    def parse_quant():
        nonlocal pos
        atom = parse_atom()
        if pos >= n:
            return atom
        q = pat[pos]
        rmin, rmax = -1, -2
        if q == 42:
            rmin, rmax, pos = 0, -1, pos + 1
        elif q == 43:
            rmin, rmax, pos = 1, -1, pos + 1
        elif q == 63:
            rmin, rmax, pos = 0, 1, pos + 1
        elif q == 123:
            cur = pos + 1
            m, has_m = 0, False
            while cur < n and 48 <= pat[cur] <= 57:
                m = m * 10 + (pat[cur] - 48)
                cur += 1
                has_m = True
            if has_m and cur < n:
                if pat[cur] == 125:
                    rmin, rmax, pos = m, m, cur + 1
                elif pat[cur] == 44:
                    cur += 1
                    nv, has_n = 0, False
                    while cur < n and 48 <= pat[cur] <= 57:
                        nv = nv * 10 + (pat[cur] - 48)
                        cur += 1
                        has_n = True
                    if cur < n and pat[cur] == 125:
                        rmin, rmax, pos = m, (nv if has_n else -1), cur + 1
        if rmin < 0:
            return atom
        greedy = True
        if pos < n and pat[pos] == 63:
            greedy = False
            pos += 1
        return ("repeat", atom, rmin, rmax, greedy)

    def parse_concat():
        items = []
        while pos < n and pat[pos] not in (124, 41):
            sub = parse_quant()
            if sub[0] != "empty":
                items.append(sub)
        if not items:
            return ("empty",)
        return items[0] if len(items) == 1 else ("concat", items)

    def parse_alt():
        nonlocal pos
        brs = []
        while True:
            brs.append(parse_concat())
            if pos < n and pat[pos] == 124:
                pos += 1
            else:
                break
        return brs[0] if len(brs) == 1 else ("alt", brs)

    return parse_alt(), groups


def _ast_has_assertions(node) -> bool:
    k = node[0]
    if k == "assert":
        return True
    if k == "group":
        return _ast_has_assertions(node[2])
    if k == "repeat":
        return _ast_has_assertions(node[1])
    if k in ("concat", "alt"):
        return any(_ast_has_assertions(x) for x in node[1])
    return False


def _ast_len_bounds(node) -> tuple[int, int]:
    k = node[0]
    if k in ("empty", "assert"):
        return 0, 0
    if k in ("byte", "class"):
        return 1, 1
    if k == "group":
        return _ast_len_bounds(node[2])
    if k == "repeat":
        cmin, cmax = _ast_len_bounds(node[1])
        return cmin * node[2], (-1 if node[3] < 0 or cmax < 0 else cmax * node[3])
    if k == "concat":
        smin, smax = 0, 0
        for x in node[1]:
            cmin, cmax = _ast_len_bounds(x)
            smin += cmin
            smax = -1 if (smax < 0 or cmax < 0) else smax + cmax
        return smin, smax
    bmin, bmax = 0x7FFFFFFF, 0
    for x in node[1]:
        cmin, cmax = _ast_len_bounds(x)
        if cmin < bmin:
            bmin = cmin
        bmax = -1 if (bmax < 0 or cmax < 0) else max(bmax, cmax)
    return bmin, bmax


def _extract_exact(node, out: bytearray) -> bool:
    k = node[0]
    if k == "group":
        return _extract_exact(node[2], out)
    if k == "byte":
        if len(out) >= MAX_LIT_LEN:
            return False
        out.append(node[1])
        return True
    if k == "concat":
        return all(_extract_exact(x, out) for x in node[1])
    return False


class _NfaBuilder:
    def __init__(self, classes: list[int]):
        self.insts: list[list[int]] = []
        self.classes = classes

    def emit(self, op: int, o1: int = -1, o2: int = -1, bv: int = 0, sc: int = 0) -> int:
        idx = len(self.insts)
        self.insts.append([op, bv, sc, o1, o2])
        return idx

    def add_class(self, bm: int) -> int:
        for i, c in enumerate(self.classes):
            if c == bm:
                return i
        self.classes.append(bm)
        return len(self.classes) - 1


def _compile_ast(node, b: _NfaBuilder, rev: bool, saves: bool) -> tuple[int, int]:
    k = node[0]
    if k == "empty":
        s = b.emit(OP_JMP)
        return s, s
    if k == "byte":
        s = b.emit(OP_BYTE, -1, -1, node[1])
        return s, s
    if k == "class":
        cid = b.add_class(node[1])
        s = b.emit(OP_CLASS, -1, -1, 0, cid)
        return s, s
    if k == "assert":
        s = b.emit(OP_JMP) if rev else b.emit(OP_ASSERT, -1, -1, node[1])
        return s, s
    if k == "group":
        gid = node[1]
        is_, ie = _compile_ast(node[2], b, rev, saves)
        if not saves or rev or gid >= MAX_GROUPS:
            return is_, ie
        so = b.emit(OP_SAVE, is_, -1, 0, 2 * gid)
        sc = b.emit(OP_SAVE, -1, -1, 0, 2 * gid + 1)
        b.insts[ie][3] = sc
        return so, sc
    if k == "concat":
        items = node[1]
        seq = reversed(items) if rev else items
        it = iter(seq)
        cs, ce = _compile_ast(next(it), b, rev, saves)
        for sub in it:
            ns, ne = _compile_ast(sub, b, rev, saves)
            b.insts[ce][3] = ns
            ce = ne
        return cs, ce
    if k == "alt":
        items = node[1]
        end_j = b.emit(OP_JMP)
        cur_s, le = _compile_ast(items[-1], b, rev, saves)
        b.insts[le][3] = end_j
        for sub in reversed(items[:-1]):
            bs, be = _compile_ast(sub, b, rev, saves)
            b.insts[be][3] = end_j
            cur_s = b.emit(OP_SPLIT, bs, cur_s)
        return cur_s, end_j

    _, sub, rmin, rmax, greedy_flag = node
    gr = True if rev else greedy_flag
    if rmax == 0:
        s = b.emit(OP_JMP)
        return s, s
    acc_s, acc_e = -1, -1
    for _ in range(rmin):
        fs, fe = _compile_ast(sub, b, rev, saves)
        if acc_s < 0:
            acc_s, acc_e = fs, fe
        else:
            b.insts[acc_e][3] = fs
            acc_e = fe
    if rmax < 0:
        end_j = b.emit(OP_JMP)
        bs, be = _compile_ast(sub, b, rev, saves)
        sp = b.emit(OP_SPLIT, bs, end_j) if gr else b.emit(OP_SPLIT, end_j, bs)
        b.insts[be][3] = sp
        if acc_s < 0:
            return sp, end_j
        b.insts[acc_e][3] = sp
        return acc_s, end_j
    for _ in range(rmin, rmax):
        end_j = b.emit(OP_JMP)
        bs, be = _compile_ast(sub, b, rev, saves)
        sp = b.emit(OP_SPLIT, bs, end_j) if gr else b.emit(OP_SPLIT, end_j, bs)
        b.insts[be][3] = end_j
        if acc_s < 0:
            acc_s, acc_e = sp, end_j
        else:
            b.insts[acc_e][3] = sp
            acc_e = end_j
    return acc_s, acc_e


def _dfa_eps_closure(insts, pc: int, gen: int, visited: list[int], out_list: list[int], trunc: bool) -> bool:
    stk = [pc]
    while stk:
        idx = stk.pop()
        if visited[idx] == gen:
            continue
        visited[idx] = gen
        ins = insts[idx]
        op = ins[0]
        if op == OP_JMP:
            stk.append(ins[3])
        elif op == OP_SPLIT:
            stk.append(ins[4])
            stk.append(ins[3])
        else:
            out_list.append(idx)
            if op == OP_MATCH and trunc:
                return True
    return False


class _LazyDfa:
    def __init__(self):
        self.states: list[tuple[int, ...]] = [()]
        self.is_match = [0] * DFA_CAP
        self.spawn_mode = [0] * DFA_CAP
        self.first_match = [0] * DFA_CAP
        self.state_map: dict[tuple[tuple[int, ...], int, int], int] = {}
        self.state_count = 0
        self.trans = [DFA_UNCOMPILED] * DFA_TABLE_SIZE

    def reset(self):
        lim = max(256, self.state_count * 256)
        self.trans[:lim] = [DFA_UNCOMPILED] * lim
        self.states = [()]
        self.state_map.clear()
        self.state_count = 1


class Scratch:
    def __init__(self, re: CompiledRegex):
        self.fwd = _LazyDfa()
        self.rev = _LazyDfa()
        max_nfa = len(re.vm_insts) + len(re.fwd_insts) + len(re.rev_insts) + 16
        self.visited = [0] * max_nfa
        self.visit_gen = 1

    def reset(self):
        self.fwd.reset()
        self.rev.reset()

    def bump_gen(self) -> int:
        self.visit_gen += 1
        return self.visit_gen


class CompiledRegex:
    def __init__(self, pat: bytes):
        root, groups = _parse_pattern(pat)
        self.num_groups = min(MAX_GROUPS, groups + 1)
        self.has_assertions = _ast_has_assertions(root)
        self.start_bol = False
        self.pre_mode = PRE_NONE
        self.word_left = False
        self.word_right = False
        self.lits: list[bytes] = []
        self.fixed_offset = 0

        core = root
        while core[0] == "group":
            core = core[2]

        if core[0] == "concat" and len(core[1]) >= 2 and self.num_groups == 1:
            items = core[1]
            wl = items[0][0] == "assert" and items[0][1] == ASSERT_WORD
            wr = items[-1][0] == "assert" and items[-1][1] == ASSERT_WORD
            if wl or wr:
                si = 1 if wl else 0
                ei = len(items) - 1 if wr else len(items)
                if ei - si == 1:
                    inner = items[si]
                    while inner[0] == "group":
                        inner = inner[2]
                    b0 = bytearray()
                    if _extract_exact(inner, b0) and b0:
                        self.pre_mode = PRE_EXACT_LIT
                        self.word_left, self.word_right = wl, wr
                        self.lits = [bytes(b0)]
                    elif inner[0] == "alt" and len(inner[1]) <= MAX_LITS:
                        all_lits = []
                        ok = True
                        for br in inner[1]:
                            bi = bytearray()
                            if not _extract_exact(br, bi) or not bi:
                                ok = False
                                break
                            all_lits.append(bytes(bi))
                        if ok:
                            self.pre_mode = PRE_MULTI_LIT
                            self.word_left, self.word_right = wl, wr
                            self.lits = all_lits

        if self.pre_mode == PRE_NONE and self.num_groups == 1 and not self.has_assertions:
            b0 = bytearray()
            if _extract_exact(core, b0) and b0:
                self.pre_mode = PRE_EXACT_LIT
                self.lits = [bytes(b0)]
            elif core[0] == "alt" and len(core[1]) <= MAX_LITS:
                all_lits = []
                ok = True
                for br in core[1]:
                    bi = bytearray()
                    if not _extract_exact(br, bi) or not bi:
                        ok = False
                        break
                    all_lits.append(bytes(bi))
                if ok:
                    self.pre_mode = PRE_MULTI_LIT
                    self.lits = all_lits

        self.max_lit_len = max((len(x) for x in self.lits), default=0)

        if self.pre_mode == PRE_NONE and core[0] == "concat":
            items = core[1]
            if items and items[0][0] == "assert" and items[0][1] == ASSERT_BOL:
                self.start_bol = True
            prefix_exact = 0
            best_lit = b""
            best_off = 0
            cur_lit = bytearray()
            cur_off = 0
            for sn in items:
                if sn[0] == "byte" and prefix_exact >= 0 and len(cur_lit) < MAX_LIT_LEN:
                    if not cur_lit:
                        cur_off = prefix_exact
                    cur_lit.append(sn[1])
                    if len(cur_lit) > len(best_lit):
                        best_lit = bytes(cur_lit)
                        best_off = cur_off
                    prefix_exact += 1
                else:
                    cur_lit.clear()
                    cmin, cmax = _ast_len_bounds(sn)
                    if prefix_exact >= 0 and cmin == cmax and cmax >= 0 and prefix_exact + cmax <= 256:
                        prefix_exact += cmax
                    else:
                        prefix_exact = -1
            if len(best_lit) >= 2 or (len(best_lit) == 1 and best_off == 0):
                self.pre_mode = PRE_FIXED_INNER
                self.lits = [best_lit]
                self.fixed_offset = best_off

        classes: list[int] = []
        b_vm = _NfaBuilder(classes)
        s0 = b_vm.emit(OP_SAVE, -1, -1, 0, 0)
        vms, vme = _compile_ast(root, b_vm, False, True)
        b_vm.insts[s0][3] = vms
        s1 = b_vm.emit(OP_SAVE, -1, -1, 0, 1)
        b_vm.insts[vme][3] = s1
        b_vm.insts[s1][3] = b_vm.emit(OP_MATCH)

        b_fwd = _NfaBuilder(classes)
        fws, fwe = _compile_ast(root, b_fwd, False, False)
        b_fwd.insts[fwe][3] = b_fwd.emit(OP_MATCH)

        b_rev = _NfaBuilder(classes)
        rvs, rve = _compile_ast(root, b_rev, True, False)
        b_rev.insts[rve][3] = b_rev.emit(OP_MATCH)

        self.vm_insts = [tuple(x) for x in b_vm.insts]
        self.vm_start = s0
        self.fwd_insts = [tuple(x) for x in b_fwd.insts]
        self.fwd_start = fws
        self.rev_insts = [tuple(x) for x in b_rev.insts]
        self.rev_start = rvs
        self.classes = classes

        sig = [0] * 256
        bit = 0
        for ins in self.fwd_insts:
            if bit >= 128:
                break
            if ins[0] == OP_BYTE:
                sig[ins[1]] |= 1 << bit
                bit += 1
            elif ins[0] == OP_CLASS:
                bm = classes[ins[2]]
                for c in range(256):
                    if (bm >> c) & 1:
                        sig[c] |= 1 << bit
                bit += 1
        byte_cls = [0] * 256
        cls_rep = [0] * 256
        sig_map: dict[int, int] = {}
        for c in range(256):
            sv = sig[c]
            k = sig_map.get(sv)
            if k is None:
                k = len(sig_map)
                sig_map[sv] = k
                cls_rep[k] = c
            byte_cls[c] = k
        self.byte_cls = tuple(byte_cls)
        self.cls_rep = tuple(cls_rep[: len(sig_map)])
        self.cls_members = tuple(
            tuple(c for c in range(256) if byte_cls[c] == k)
            for k in range(len(sig_map))
        )

        # One-Pass unambiguous capture DFA
        self.onepass_ok = False
        if not self.has_assertions and 0 < len(self.vm_insts) <= 256:
            entry_pcs = [s0]
            pc_to_sid = {s0: 0}
            ok = True
            for ins in self.vm_insts:
                if ins[0] in (OP_BYTE, OP_CLASS) and ins[3] >= 0 and ins[3] not in pc_to_sid:
                    if len(entry_pcs) >= 128:
                        ok = False
                        break
                    pc_to_sid[ins[3]] = len(entry_pcs)
                    entry_pcs.append(ins[3])
            if ok:
                nst = len(entry_pcs)
                op_next = [-1] * (nst * 256)
                op_saves: list[tuple[int, ...]] = [()] * (nst * 256)
                hm = [0] * nst
                mw = [0] * nst
                ms: list[tuple[int, ...]] = [()] * nst
                for sid in range(nst):
                    if not ok:
                        break
                    vis = set()
                    stk = [(entry_pcs[sid], ())]
                    saw_cons = False
                    base = sid * 256
                    while stk:
                        pc, sv = stk.pop()
                        if pc in vis:
                            ok = False
                            break
                        vis.add(pc)
                        ins = self.vm_insts[pc]
                        op = ins[0]
                        if op == OP_JMP:
                            stk.append((ins[3], sv))
                        elif op == OP_SPLIT:
                            stk.append((ins[4], sv))
                            stk.append((ins[3], sv))
                        elif op == OP_SAVE:
                            if len(sv) >= 4:
                                ok = False
                                break
                            stk.append((ins[3], sv + (ins[2],)))
                        elif op == OP_ASSERT:
                            ok = False
                            break
                        elif op == OP_MATCH:
                            hm[sid] = 1
                            ms[sid] = sv
                            if not saw_cons:
                                mw[sid] = 1
                            stk.clear()
                        elif op == OP_BYTE:
                            saw_cons = True
                            c = ins[1]
                            if op_next[base + c] >= 0:
                                ok = False
                                break
                            op_next[base + c] = pc_to_sid[ins[3]]
                            op_saves[base + c] = sv
                        elif op == OP_CLASS:
                            saw_cons = True
                            bm = classes[ins[2]]
                            tsid = pc_to_sid[ins[3]]
                            for c in range(256):
                                if (bm >> c) & 1:
                                    if op_next[base + c] >= 0:
                                        ok = False
                                        break
                                    op_next[base + c] = tsid
                                    op_saves[base + c] = sv
                            if not ok:
                                break
                if ok:
                    self.onepass_ok = True
                    self.op_next = op_next
                    self.op_saves = op_saves
                    self.op_hm = hm
                    self.op_mw = mw
                    self.op_ms = ms

    def _check_word_bounds(self, text: bytes, s: int, e: int) -> bool:
        n = len(text)
        wt = WORD_TABLE
        if self.word_left and ((s > 0 and wt[text[s - 1]]) == (s < n and wt[text[s]])):
            return False
        if self.word_right and ((e > 0 and wt[text[e - 1]]) == (e < n and wt[text[e]])):
            return False
        return True

    def _dfa_compile_step(self, sc: Scratch, is_fwd: bool, sid: int, byte_val: int, trunc: bool) -> int:
        gen = sc.bump_gen()
        cls_id = self.byte_cls[byte_val]
        rep = self.cls_rep[cls_id]
        insts = self.fwd_insts if is_fwd else self.rev_insts
        nfa_start = self.fwd_start if is_fwd else self.rev_start
        d = sc.fwd if is_fwd else sc.rev

        spawn_start = d.spawn_mode[sid]
        out_list: list[int] = []
        hit_m = False
        classes = self.classes

        for pc in d.states[sid]:
            ins = insts[pc]
            op = ins[0]
            ok = (op == OP_BYTE and ins[1] == rep) or (op == OP_CLASS and ((classes[ins[2]] >> rep) & 1) != 0)
            if ok and _dfa_eps_closure(insts, ins[3], gen, sc.visited, out_list, trunc):
                hit_m = True
                break
        if not hit_m and spawn_start:
            if any(insts[st][0] == OP_MATCH for st in out_list):
                hit_m = True
            if not hit_m:
                _dfa_eps_closure(insts, nfa_start, gen, sc.visited, out_list, trunc)

        first_m = bool(out_list) and insts[out_list[0]][0] == OP_MATCH
        has_m = 0
        filt_list = []
        for st in out_list:
            if insts[st][0] == OP_MATCH:
                has_m = 1
            else:
                filt_list.append(st)
        filt = tuple(filt_list)

        if first_m:
            target = -1000
        elif not filt:
            target = -1000 if has_m else -2000
        else:
            nspawn = 1 if (spawn_start and not has_m) else 0
            key = (filt, has_m, nspawn)
            found = d.state_map.get(key)
            if found is not None:
                target = found
            elif d.state_count >= DFA_CAP:
                target = -3000
            else:
                s = d.state_count
                d.state_count += 1
                d.states.append(filt)
                d.is_match[s] = has_m
                d.spawn_mode[s] = nspawn
                d.first_match[s] = 0
                d.state_map[key] = s
                d.trans[s * 256 : (s + 1) * 256] = [DFA_UNCOMPILED] * 256
                target = s

        enc = (
            DFA_STOP_MATCH if target == -1000
            else DFA_DEAD if target == -2000
            else DFA_OVERFLOW if target < 0
            else -(DFA_MATCH_BASE | (target << 8)) if d.is_match[target]
            else (target << 8)
        )
        if enc != DFA_OVERFLOW:
            base = sid * 256
            trans = d.trans
            for c in self.cls_members[cls_id]:
                trans[base + c] = enc
        return enc

    def _ensure_seeded(self, sc: Scratch):
        if sc.fwd.state_count > 1:
            return
        g1 = sc.bump_gen()
        out1: list[int] = []
        _dfa_eps_closure(self.fwd_insts, self.fwd_start, g1, sc.visited, out1, True)
        fm = 1 if (out1 and self.fwd_insts[out1[0]][0] == OP_MATCH) else 0
        hm = 1 if any(self.fwd_insts[st][0] == OP_MATCH for st in out1) else 0
        filt1 = tuple(st for st in out1 if self.fwd_insts[st][0] != OP_MATCH)

        sc.fwd.state_count = 3
        sc.fwd.states = [(), filt1, filt1]
        sp1 = 0 if hm else 1
        sc.fwd.is_match[1] = hm
        sc.fwd.spawn_mode[1] = sp1
        sc.fwd.first_match[1] = fm
        sc.fwd.state_map[(filt1, hm, sp1)] = 1

        sc.fwd.is_match[2] = hm
        sc.fwd.spawn_mode[2] = 0
        sc.fwd.first_match[2] = fm
        sc.fwd.state_map.setdefault((filt1, hm, 0), 2)
        sc.fwd.trans[256:768] = [DFA_UNCOMPILED] * 512

        g2 = sc.bump_gen()
        out2: list[int] = []
        _dfa_eps_closure(self.rev_insts, self.rev_start, g2, sc.visited, out2, False)
        rhm = 1 if any(self.rev_insts[st][0] == OP_MATCH for st in out2) else 0
        filt2 = tuple(st for st in out2 if self.rev_insts[st][0] != OP_MATCH)
        sc.rev.state_count = 2
        sc.rev.states = [(), filt2]
        sc.rev.is_match[1] = rhm
        sc.rev.spawn_mode[1] = 0
        sc.rev.first_match[1] = 0
        sc.rev.state_map[(filt2, rhm, 0)] = 1
        sc.rev.trans[256:512] = [DFA_UNCOMPILED] * 256

    def _vm_add_thread(self, sc: Scratch, pc: int, text: bytes, pos: int, gen: int, slots: list[int], next_threads: list[tuple[int, list[int]]]) -> bool:
        if sc.visited[pc] == gen:
            return False
        sc.visited[pc] = gen
        ins = self.vm_insts[pc]
        op = ins[0]
        if op == OP_JMP:
            return self._vm_add_thread(sc, ins[3], text, pos, gen, slots, next_threads)
        if op == OP_SPLIT:
            if self._vm_add_thread(sc, ins[3], text, pos, gen, slots, next_threads):
                return True
            return self._vm_add_thread(sc, ins[4], text, pos, gen, slots, next_threads)
        if op == OP_ASSERT:
            n = len(text)
            ak = ins[1]
            if ak == ASSERT_BOL:
                ok = pos == 0 or text[pos - 1] == 10
            elif ak == ASSERT_EOL:
                ok = pos == n or text[pos] == 10
            elif ak == ASSERT_BOS:
                ok = pos == 0
            elif ak == ASSERT_EOS:
                ok = pos == n
            elif ak == ASSERT_WORD:
                ok = (pos > 0 and WORD_TABLE[text[pos - 1]]) != (pos < n and WORD_TABLE[text[pos]])
            else:
                ok = (pos > 0 and WORD_TABLE[text[pos - 1]]) == (pos < n and WORD_TABLE[text[pos]])
            return ok and self._vm_add_thread(sc, ins[3], text, pos, gen, slots, next_threads)
        if op == OP_SAVE:
            ns = slots.copy()
            ns[ins[2]] = pos
            return self._vm_add_thread(sc, ins[3], text, pos, gen, ns, next_threads)
        next_threads.append((pc, slots))
        return op == OP_MATCH

    def _pikevm_exec(self, text: bytes, start_pos: int, limit_end: int, anchored: bool, sc: Scratch) -> list[int] | None:
        nslots = self.num_groups * 2
        init_sl = [-1] * nslots
        curr: list[tuple[int, list[int]]] = []
        best: list[int] | None = None
        insts = self.vm_insts
        classes = self.classes

        for pos in range(start_pos, limit_end + 1):
            if pos == start_pos:
                g0 = sc.bump_gen()
                self._vm_add_thread(sc, self.vm_start, text, pos, g0, init_sl, curr)
            hit_now = False
            for pc, sl in curr:
                if insts[pc][0] == OP_MATCH:
                    best = sl
                    hit_now = True
                    break
            if not curr and (best is not None or (anchored and pos > start_pos)):
                break
            if hit_now and curr and insts[curr[0][0]][0] == OP_MATCH:
                break
            if pos == limit_end:
                break
            b = text[pos]
            gen = sc.bump_gen()
            nxt: list[tuple[int, list[int]]] = []
            stop_spawn = best is not None
            for pc, sl in curr:
                ins = insts[pc]
                op = ins[0]
                if op == OP_MATCH:
                    break
                if (op == OP_BYTE and ins[1] == b) or (op == OP_CLASS and ((classes[ins[2]] >> b) & 1) != 0):
                    if self._vm_add_thread(sc, ins[3], text, pos + 1, gen, sl, nxt):
                        stop_spawn = True
                        break
            if not anchored and not stop_spawn:
                self._vm_add_thread(sc, self.vm_start, text, pos + 1, gen, init_sl, nxt)
            curr = nxt
        return best

    def _onepass_anchored(self, text: bytes, start_pos: int, limit_end: int) -> list[int] | None:
        nslots = self.num_groups * 2
        work = [-1] * nslots
        work[0] = start_pos
        best: list[int] | None = None
        sid = 0
        pos = start_pos
        op_next = self.op_next
        op_saves = self.op_saves
        op_hm = self.op_hm
        op_mw = self.op_mw
        op_ms = self.op_ms

        while pos < limit_end:
            if op_hm[sid]:
                snap = work.copy()
                for s in op_ms[sid]:
                    snap[s] = pos
                best = snap
                if op_mw[sid]:
                    return best
            idx = (sid << 8) | text[pos]
            nsid = op_next[idx]
            if nsid < 0:
                return best
            sv = op_saves[idx]
            if sv:
                for s in sv:
                    work[s] = pos
            sid = nsid
            pos += 1
        if op_hm[sid]:
            snap = work.copy()
            for s in op_ms[sid]:
                snap[s] = pos
            best = snap
        return best

    def _dfa_find_anchored(self, text: bytes, start_pos: int, sc: Scratch) -> int:
        self._ensure_seeded(sc)
        if sc.fwd.first_match[2]:
            return start_pos
        last_end = start_pos if sc.fwd.is_match[2] else -1
        if not sc.fwd.states[2]:
            return last_end
        state = 2 << 8
        p, n = start_pos, len(text)
        trans = sc.fwd.trans
        while p < n:
            nxt = trans[(state | text[p]) & DFA_MASK]
            if nxt >= 0:
                state = nxt
                p += 1
                continue
            if nxt == DFA_UNCOMPILED:
                nxt = self._dfa_compile_step(sc, True, state >> 8, text[p], True)
                if nxt == DFA_OVERFLOW:
                    sl = self._pikevm_exec(text, start_pos, n, True, sc)
                    return sl[1] if sl is not None else -1
                if nxt >= 0:
                    state = nxt
                    p += 1
                    continue
            if nxt == DFA_STOP_MATCH:
                return p + 1
            if nxt == DFA_DEAD:
                break
            last_end = p + 1
            state = (-nxt) & 0xFF00
            p += 1
        return last_end

    def find_at(self, text: bytes, start_pos: int, sc: Scratch) -> tuple[int, int] | None:
        n = len(text)
        if start_pos > n:
            return None

        if self.pre_mode == PRE_EXACT_LIT:
            lit = self.lits[0]
            m = len(lit)
            cur = start_pos
            find = text.find
            while cur + m <= n:
                s = find(lit, cur)
                if s < 0:
                    return None
                if self._check_word_bounds(text, s, s + m):
                    return s, s + m
                cur = s + 1
            return None

        if self.pre_mode == PRE_MULTI_LIT:
            lits = self.lits
            find = text.find
            max_m = self.max_lit_len
            cur = start_pos
            while cur < n:
                best_s = -1
                best_e = -1
                for lit in lits:
                    s = find(lit, cur) if best_s < 0 else find(lit, cur, min(n, best_s + max_m))
                    if s >= 0 and (best_s < 0 or s < best_s):
                        best_s = s
                        best_e = s + len(lit)
                if best_s < 0:
                    return None
                if self._check_word_bounds(text, best_s, best_e):
                    return best_s, best_e
                # Check if another literal in declaration order also matches at best_s with valid word bounds
                for lit in lits:
                    m = len(lit)
                    if best_s + m <= n and text[best_s : best_s + m] == lit and self._check_word_bounds(text, best_s, best_s + m):
                        return best_s, best_s + m
                cur = best_s + 1
            return None

        if self.pre_mode == PRE_FIXED_INNER:
            k = self.fixed_offset
            lit = self.lits[0]
            m = len(lit)
            sf = start_pos + k
            find = text.find
            while sf + m <= n:
                hit = find(lit, sf)
                if hit < 0:
                    return None
                cand = hit - k
                if not self.has_assertions:
                    ep = self._dfa_find_anchored(text, cand, sc)
                    if ep >= 0:
                        return cand, ep
                else:
                    sl = self._pikevm_exec(text, cand, n, True, sc)
                    if sl is not None:
                        return sl[0], sl[1]
                sf = hit + 1
            return None

        if self.start_bol:
            cur = start_pos
            if cur > 0 and text[cur - 1] != 10:
                nl = text.find(b"\n", cur)
                if nl < 0:
                    return None
                cur = nl + 1
            while cur <= n:
                sl = self._pikevm_exec(text, cur, n, True, sc)
                if sl is not None:
                    return sl[0], sl[1]
                if cur >= n:
                    break
                nl = text.find(b"\n", cur)
                if nl < 0:
                    break
                cur = nl + 1
            return None

        if not self.has_assertions:
            self._ensure_seeded(sc)
            if sc.fwd.first_match[1]:
                return start_pos, start_pos
            last_end = start_pos if sc.fwd.is_match[1] else -1
            state = 1 << 8
            p = start_pos
            ftrans = sc.fwd.trans
            while p < n:
                nxt = ftrans[state | text[p]]
                if nxt >= 0:
                    state = nxt
                    p += 1
                    continue
                if nxt == DFA_UNCOMPILED:
                    nxt = self._dfa_compile_step(sc, True, state >> 8, text[p], True)
                    if nxt == DFA_OVERFLOW:
                        sl = self._pikevm_exec(text, start_pos, n, False, sc)
                        return (sl[0], sl[1]) if sl is not None else None
                    if nxt >= 0:
                        state = nxt
                        p += 1
                        continue
                if nxt == DFA_STOP_MATCH:
                    last_end = p + 1
                    break
                if nxt == DFA_DEAD:
                    break
                last_end = p + 1
                state = (-nxt) & 0xFF00
                p += 1

            if last_end < 0:
                return None
            if last_end == start_pos:
                return start_pos, start_pos

            best_s = last_end if sc.rev.is_match[1] else start_pos
            rstate = 1 << 8
            q = last_end
            rtrans = sc.rev.trans
            while q > start_pos:
                q -= 1
                rnxt = rtrans[rstate | text[q]]
                if rnxt >= 0:
                    rstate = rnxt
                    continue
                if rnxt == DFA_UNCOMPILED:
                    rnxt = self._dfa_compile_step(sc, False, rstate >> 8, text[q], False)
                    if rnxt == DFA_OVERFLOW:
                        sl = self._pikevm_exec(text, start_pos, last_end, False, sc)
                        return (sl[0], sl[1]) if sl is not None else None
                    if rnxt >= 0:
                        rstate = rnxt
                        continue
                if rnxt == DFA_DEAD:
                    break
                best_s = q
                if rnxt == DFA_STOP_MATCH:
                    break
                rstate = (-rnxt) & 0xFF00
            return best_s, last_end

        sl = self._pikevm_exec(text, start_pos, n, False, sc)
        return (sl[0], sl[1]) if sl is not None else None

    def captures_at(self, text: bytes, start_pos: int, sc: Scratch) -> list[int] | None:
        n = len(text)
        if self.pre_mode == PRE_FIXED_INNER:
            k = self.fixed_offset
            lit = self.lits[0]
            m = len(lit)
            sf = start_pos + k
            find = text.find
            while sf + m <= n:
                hit = find(lit, sf)
                if hit < 0:
                    return None
                cand = hit - k
                if self.onepass_ok:
                    sl = self._onepass_anchored(text, cand, n)
                    if sl is not None:
                        return sl
                elif not self.has_assertions:
                    ep = self._dfa_find_anchored(text, cand, sc)
                    if ep >= 0:
                        return self._pikevm_exec(text, cand, ep, True, sc)
                else:
                    sl = self._pikevm_exec(text, cand, n, True, sc)
                    if sl is not None:
                        return sl
                sf = hit + 1
            return None

        sp = self.find_at(text, start_pos, sc)
        if sp is None:
            return None
        s, e = sp
        if self.onepass_ok:
            return self._onepass_anchored(text, s, e)
        return self._pikevm_exec(text, s, e, True, sc)

    def scan_stats(self, text: bytes, sc: Scratch, with_captures: bool) -> tuple[int, int]:
        sc.reset()
        h = 0x811C9DC5
        count = 0
        pos = 0
        n = len(text)
        if not with_captures:
            find_at = self.find_at
            while pos <= n:
                sp = find_at(text, pos, sc)
                if sp is None:
                    break
                s, e = sp
                h = ((h ^ s) * 16777619) & 0xFFFFFFFF
                h = ((h ^ e) * 16777619) & 0xFFFFFFFF
                count += 1
                pos = e if e > s else s + 1
        else:
            ng = self.num_groups
            captures_at = self.captures_at
            while pos <= n:
                slots = captures_at(text, pos, sc)
                if slots is None:
                    break
                for g in range(ng):
                    rs, re_ = slots[2 * g], slots[2 * g + 1]
                    gs = 0xFFFFFFFF if rs < 0 else rs
                    ge = 0xFFFFFFFF if re_ < 0 else re_
                    h = ((h ^ gs) * 16777619) & 0xFFFFFFFF
                    h = ((h ^ ge) * 16777619) & 0xFFFFFFFF
                count += 1
                s, e = slots[0], slots[1]
                pos = e if e > s else s + 1
        return count, h
