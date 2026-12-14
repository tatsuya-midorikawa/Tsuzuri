pub const MAX_GROUPS: usize = 16;
const MAX_LITS: usize = 16;
const MAX_LIT_LEN: usize = 32;
const DFA_CAP: usize = 256;
const DFA_TABLE_SIZE: usize = DFA_CAP * 256;
const DFA_MASK: usize = DFA_TABLE_SIZE - 1;

const ASSERT_BOL: u8 = 1;
const ASSERT_EOL: u8 = 2;
const ASSERT_WORD: u8 = 4;
const ASSERT_NOT_WORD: u8 = 8;
const ASSERT_BOS: u8 = 16;
const ASSERT_EOS: u8 = 32;

const OP_MATCH: u8 = 0;
const OP_BYTE: u8 = 1;
const OP_CLASS: u8 = 2;
const OP_SPLIT: u8 = 3;
const OP_JMP: u8 = 4;
const OP_SAVE: u8 = 5;
const OP_ASSERT: u8 = 6;

const PRE_NONE: u8 = 0;
const PRE_EXACT_LIT: u8 = 1;
const PRE_MULTI_LIT: u8 = 2;
const PRE_FIXED_INNER: u8 = 3;

const DFA_UNCOMPILED: i32 = -1;
const DFA_DEAD: i32 = -2;
const DFA_STOP_MATCH: i32 = -3;
const DFA_OVERFLOW: i32 = -4;
const DFA_MATCH_BASE: i32 = 0x10000;

const WORD_TABLE: [bool; 256] = {
    let mut t = [false; 256];
    let mut c = b'0';
    while c <= b'9' { t[c as usize] = true; c += 1; }
    c = b'A';
    while c <= b'Z' { t[c as usize] = true; c += 1; }
    c = b'a';
    while c <= b'z' { t[c as usize] = true; c += 1; }
    t[b'_' as usize] = true;
    t
};

#[inline(always)]
fn is_word(b: u8) -> bool {
    WORD_TABLE[b as usize]
}

type Bitmap = [u64; 4];

#[inline(always)]
fn bm_set(bm: &mut Bitmap, c: u8) {
    bm[(c >> 6) as usize] |= 1u64 << (c & 63);
}

#[inline(always)]
fn bm_test(bm: &Bitmap, c: u8) -> bool {
    ((bm[(c >> 6) as usize] >> (c & 63)) & 1) != 0
}

fn bm_invert(bm: &mut Bitmap) {
    for w in bm.iter_mut() { *w = !*w; }
}

fn add_byte_ci(bm: &mut Bitmap, c: u8, ci: bool) {
    bm_set(bm, c);
    if ci {
        if c.is_ascii_lowercase() { bm_set(bm, c - 32); }
        else if c.is_ascii_uppercase() { bm_set(bm, c + 32); }
    }
}

fn fill_shorthand(bm: &mut Bitmap, esc: u8) {
    let mut tmp = [0u64; 4];
    match esc | 32 {
        b'd' => for c in b'0'..=b'9' { bm_set(&mut tmp, c); },
        b'w' => {
            for c in b'a'..=b'z' { bm_set(&mut tmp, c); }
            for c in b'A'..=b'Z' { bm_set(&mut tmp, c); }
            for c in b'0'..=b'9' { bm_set(&mut tmp, c); }
            bm_set(&mut tmp, b'_');
        }
        b's' => for c in [b' ', b'\t', b'\n', b'\r', 0x0c, 0x0b] { bm_set(&mut tmp, c); },
        _ => {}
    }
    if esc.is_ascii_uppercase() { bm_invert(&mut tmp); }
    for i in 0..4 { bm[i] |= tmp[i]; }
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

#[derive(Clone)]
enum Ast {
    Empty,
    Byte(u8),
    Class(Bitmap),
    Assert(u8),
    Group(usize, Box<Ast>),
    Concat(Vec<Ast>),
    Alt(Vec<Ast>),
    Repeat { sub: Box<Ast>, rmin: usize, rmax: Option<usize>, greedy: bool },
}

struct Parser<'a> {
    pat: &'a [u8],
    pos: usize,
    ci: bool,
    groups: usize,
}

impl<'a> Parser<'a> {
    fn parse_escape(&mut self) -> (u8, bool) {
        if self.pos >= self.pat.len() { return (b'\\', false); }
        let c = self.pat[self.pos];
        self.pos += 1;
        match c {
            b'n' => (b'\n', false),
            b'r' => (b'\r', false),
            b't' => (b'\t', false),
            b'f' => (0x0c, false),
            b'v' => (0x0b, false),
            b'd' | b'D' | b'w' | b'W' | b's' | b'S' => (c, true),
            b'x' => {
                if self.pos + 2 <= self.pat.len() {
                    if let (Some(hi), Some(lo)) = (hex_val(self.pat[self.pos]), hex_val(self.pat[self.pos + 1])) {
                        self.pos += 2;
                        return ((hi << 4) | lo, false);
                    }
                }
                (b'x', false)
            }
            _ => (c, false),
        }
    }

    fn parse_class(&mut self) -> Ast {
        let mut bm = [0u64; 4];
        let mut neg = false;
        if self.pos < self.pat.len() && self.pat[self.pos] == b'^' {
            neg = true;
            self.pos += 1;
        }
        let mut first = true;
        let mut prev: Option<u8> = None;
        while self.pos < self.pat.len() {
            let c = self.pat[self.pos];
            if c == b']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            if c == b'-' && prev.is_some() && self.pos + 1 < self.pat.len() && self.pat[self.pos + 1] != b']' {
                self.pos += 1;
                let (end_b, is_sh) = if self.pat[self.pos] == b'\\' {
                    self.pos += 1;
                    self.parse_escape()
                } else {
                    let b = self.pat[self.pos];
                    self.pos += 1;
                    (b, false)
                };
                if is_sh {
                    add_byte_ci(&mut bm, b'-', self.ci);
                    fill_shorthand(&mut bm, end_b);
                } else if let Some(pb) = prev {
                    if pb <= end_b {
                        for b in pb..=end_b { add_byte_ci(&mut bm, b, self.ci); }
                    }
                }
                prev = None;
                continue;
            }
            self.pos += 1;
            if c == b'\\' {
                let (eb, is_sh) = self.parse_escape();
                if is_sh { fill_shorthand(&mut bm, eb); prev = None; }
                else { add_byte_ci(&mut bm, eb, self.ci); prev = Some(eb); }
            } else {
                add_byte_ci(&mut bm, c, self.ci);
                prev = Some(c);
            }
        }
        if neg { bm_invert(&mut bm); }
        Ast::Class(bm)
    }

    fn make_byte(&self, b: u8) -> Ast {
        if self.ci && b.is_ascii_alphabetic() {
            let mut bm = [0u64; 4];
            add_byte_ci(&mut bm, b, true);
            Ast::Class(bm)
        } else {
            Ast::Byte(b)
        }
    }

    fn parse_atom(&mut self) -> Ast {
        if self.pos >= self.pat.len() { return Ast::Empty; }
        let c = self.pat[self.pos];
        self.pos += 1;
        match c {
            b'.' => {
                let mut bm = [!0u64; 4];
                bm[0] &= !(1u64 << b'\n');
                Ast::Class(bm)
            }
            b'^' => Ast::Assert(ASSERT_BOL),
            b'$' => Ast::Assert(ASSERT_EOL),
            b'[' => self.parse_class(),
            b'(' => {
                let saved_ci = self.ci;
                let mut is_cap = true;
                let mut gid = 0;
                if self.pos < self.pat.len() && self.pat[self.pos] == b'?' {
                    self.pos += 1;
                    is_cap = false;
                    while self.pos < self.pat.len() && self.pat[self.pos] != b':' && self.pat[self.pos] != b')' {
                        if self.pat[self.pos] == b'i' { self.ci = true; }
                        self.pos += 1;
                    }
                    if self.pos < self.pat.len() && self.pat[self.pos] == b')' {
                        self.pos += 1;
                        self.ci = saved_ci;
                        return Ast::Empty;
                    }
                    if self.pos < self.pat.len() && self.pat[self.pos] == b':' { self.pos += 1; }
                } else {
                    self.groups += 1;
                    gid = self.groups;
                }
                let inner = self.parse_alt();
                if self.pos < self.pat.len() && self.pat[self.pos] == b')' { self.pos += 1; }
                self.ci = saved_ci;
                if is_cap { Ast::Group(gid, Box::new(inner)) } else { inner }
            }
            b'\\' => {
                if self.pos < self.pat.len() {
                    let pk = self.pat[self.pos];
                    if matches!(pk, b'b' | b'B' | b'A' | b'z') {
                        self.pos += 1;
                        let ak = match pk {
                            b'b' => ASSERT_WORD,
                            b'B' => ASSERT_NOT_WORD,
                            b'A' => ASSERT_BOS,
                            _ => ASSERT_EOS,
                        };
                        return Ast::Assert(ak);
                    }
                }
                let (eb, is_sh) = self.parse_escape();
                if is_sh {
                    let mut bm = [0u64; 4];
                    fill_shorthand(&mut bm, eb);
                    Ast::Class(bm)
                } else {
                    self.make_byte(eb)
                }
            }
            _ => self.make_byte(c),
        }
    }

    fn parse_quant(&mut self) -> Ast {
        let atom = self.parse_atom();
        if self.pos >= self.pat.len() { return atom; }
        let q = self.pat[self.pos];
        let mut parsed: Option<(usize, Option<usize>)> = None;
        if q == b'*' { parsed = Some((0, None)); self.pos += 1; }
        else if q == b'+' { parsed = Some((1, None)); self.pos += 1; }
        else if q == b'?' { parsed = Some((0, Some(1))); self.pos += 1; }
        else if q == b'{' {
            let mut cur = self.pos + 1;
            let mut m = 0usize;
            let mut has_m = false;
            while cur < self.pat.len() && self.pat[cur].is_ascii_digit() {
                m = m * 10 + usize::from(self.pat[cur] - b'0');
                cur += 1;
                has_m = true;
            }
            if has_m && cur < self.pat.len() {
                if self.pat[cur] == b'}' {
                    parsed = Some((m, Some(m)));
                    self.pos = cur + 1;
                } else if self.pat[cur] == b',' {
                    cur += 1;
                    let mut n = 0usize;
                    let mut has_n = false;
                    while cur < self.pat.len() && self.pat[cur].is_ascii_digit() {
                        n = n * 10 + usize::from(self.pat[cur] - b'0');
                        cur += 1;
                        has_n = true;
                    }
                    if cur < self.pat.len() && self.pat[cur] == b'}' {
                        parsed = Some((m, if has_n { Some(n) } else { None }));
                        self.pos = cur + 1;
                    }
                }
            }
        }
        let Some((rmin, rmax)) = parsed else { return atom; };
        let mut greedy = true;
        if self.pos < self.pat.len() && self.pat[self.pos] == b'?' {
            greedy = false;
            self.pos += 1;
        }
        Ast::Repeat { sub: Box::new(atom), rmin, rmax, greedy }
    }

    fn parse_concat(&mut self) -> Ast {
        let mut items = Vec::new();
        while self.pos < self.pat.len() && self.pat[self.pos] != b'|' && self.pat[self.pos] != b')' {
            let sub = self.parse_quant();
            if !matches!(sub, Ast::Empty) { items.push(sub); }
        }
        match items.len() {
            0 => Ast::Empty,
            1 => items.pop().unwrap(),
            _ => Ast::Concat(items),
        }
    }

    fn parse_alt(&mut self) -> Ast {
        let mut brs = Vec::new();
        loop {
            brs.push(self.parse_concat());
            if self.pos < self.pat.len() && self.pat[self.pos] == b'|' { self.pos += 1; }
            else { break; }
        }
        if brs.len() == 1 { brs.pop().unwrap() } else { Ast::Alt(brs) }
    }
}

#[derive(Clone, Copy)]
pub struct NfaInst {
    op: u8,
    byte_val: u8,
    slot_or_cls: u16,
    out1: i32,
    out2: i32,
}

struct NfaBuilder {
    insts: Vec<NfaInst>,
    classes: Vec<Bitmap>,
}

impl NfaBuilder {
    fn emit(&mut self, op: u8, out1: i32, out2: i32) -> i32 {
        let id = self.insts.len() as i32;
        self.insts.push(NfaInst { op, byte_val: 0, slot_or_cls: 0, out1, out2 });
        id
    }

    fn add_class(&mut self, bm: &Bitmap) -> u16 {
        if let Some(pos) = self.classes.iter().position(|c| c == bm) {
            return pos as u16;
        }
        let id = self.classes.len() as u16;
        self.classes.push(*bm);
        id
    }
}

fn compile_ast(node: &Ast, b: &mut NfaBuilder, rev: bool, saves: bool) -> (i32, i32) {
    match node {
        Ast::Empty => { let s = b.emit(OP_JMP, -1, -1); (s, s) }
        Ast::Byte(bv) => {
            let s = b.emit(OP_BYTE, -1, -1);
            b.insts[s as usize].byte_val = *bv;
            (s, s)
        }
        Ast::Class(bm) => {
            let cid = b.add_class(bm);
            let s = b.emit(OP_CLASS, -1, -1);
            b.insts[s as usize].slot_or_cls = cid;
            (s, s)
        }
        Ast::Assert(ak) => {
            if rev { let s = b.emit(OP_JMP, -1, -1); (s, s) }
            else {
                let s = b.emit(OP_ASSERT, -1, -1);
                b.insts[s as usize].byte_val = *ak;
                (s, s)
            }
        }
        Ast::Group(gid, inner) => {
            let (is, ie) = compile_ast(inner, b, rev, saves);
            if !saves || rev || *gid >= MAX_GROUPS { return (is, ie); }
            let so = b.emit(OP_SAVE, is, -1);
            b.insts[so as usize].slot_or_cls = (*gid * 2) as u16;
            let sc = b.emit(OP_SAVE, -1, -1);
            b.insts[sc as usize].slot_or_cls = (*gid * 2 + 1) as u16;
            b.insts[ie as usize].out1 = sc;
            (so, sc)
        }
        Ast::Concat(items) => {
            let cnt = items.len();
            let first = if rev { cnt - 1 } else { 0 };
            let (cs, mut ce) = compile_ast(&items[first], b, rev, saves);
            for k in 1..cnt {
                let idx = if rev { cnt - 1 - k } else { k };
                let (ns, ne) = compile_ast(&items[idx], b, rev, saves);
                b.insts[ce as usize].out1 = ns;
                ce = ne;
            }
            (cs, ce)
        }
        Ast::Alt(brs) => {
            let cnt = brs.len();
            let end_j = b.emit(OP_JMP, -1, -1);
            let (mut cur_s, le) = compile_ast(&brs[cnt - 1], b, rev, saves);
            b.insts[le as usize].out1 = end_j;
            for k in (0..cnt - 1).rev() {
                let (bs, be) = compile_ast(&brs[k], b, rev, saves);
                b.insts[be as usize].out1 = end_j;
                cur_s = b.emit(OP_SPLIT, bs, cur_s);
            }
            (cur_s, end_j)
        }
        Ast::Repeat { sub, rmin, rmax, greedy } => {
            let gr = if rev { true } else { *greedy };
            if *rmax == Some(0) { let s = b.emit(OP_JMP, -1, -1); return (s, s); }
            let mut acc: Option<(i32, i32)> = None;
            for _ in 0..*rmin {
                let f = compile_ast(sub, b, rev, saves);
                if let Some((s, e)) = acc { b.insts[e as usize].out1 = f.0; acc = Some((s, f.1)); }
                else { acc = Some(f); }
            }
            if let Some(max_v) = rmax {
                for _ in *rmin..*max_v {
                    let end_j = b.emit(OP_JMP, -1, -1);
                    let body = compile_ast(sub, b, rev, saves);
                    let sp = if gr { b.emit(OP_SPLIT, body.0, end_j) } else { b.emit(OP_SPLIT, end_j, body.0) };
                    b.insts[body.1 as usize].out1 = end_j;
                    if let Some((s, e)) = acc { b.insts[e as usize].out1 = sp; acc = Some((s, end_j)); }
                    else { acc = Some((sp, end_j)); }
                }
                acc.unwrap()
            } else {
                let end_j = b.emit(OP_JMP, -1, -1);
                let body = compile_ast(sub, b, rev, saves);
                let sp = if gr { b.emit(OP_SPLIT, body.0, end_j) } else { b.emit(OP_SPLIT, end_j, body.0) };
                b.insts[body.1 as usize].out1 = sp;
                if let Some((s, e)) = acc { b.insts[e as usize].out1 = sp; (s, end_j) }
                else { (sp, end_j) }
            }
        }
    }
}

fn ast_has_assertions(node: &Ast) -> bool {
    match node {
        Ast::Assert(_) => true,
        Ast::Group(_, inner) | Ast::Repeat { sub: inner, .. } => ast_has_assertions(inner),
        Ast::Concat(xs) | Ast::Alt(xs) => xs.iter().any(ast_has_assertions),
        _ => false,
    }
}

fn ast_len_bounds(node: &Ast) -> (usize, Option<usize>) {
    match node {
        Ast::Empty | Ast::Assert(_) => (0, Some(0)),
        Ast::Byte(_) | Ast::Class(_) => (1, Some(1)),
        Ast::Group(_, inner) => ast_len_bounds(inner),
        Ast::Repeat { sub, rmin, rmax, .. } => {
            let (cmin, cmax) = ast_len_bounds(sub);
            let omin = cmin.saturating_mul(*rmin);
            let omax = match (cmax, rmax) {
                (Some(cm), Some(rm)) => cm.checked_mul(*rm),
                _ => None,
            };
            (omin, omax)
        }
        Ast::Concat(xs) => {
            let mut smin = 0usize;
            let mut smax: Option<usize> = Some(0);
            for x in xs {
                let (cmin, cmax) = ast_len_bounds(x);
                smin = smin.saturating_add(cmin);
                smax = match (smax, cmax) {
                    (Some(a), Some(b)) => a.checked_add(b),
                    _ => None,
                };
            }
            (smin, smax)
        }
        Ast::Alt(xs) => {
            let mut bmin = usize::MAX;
            let mut bmax: Option<usize> = Some(0);
            for x in xs {
                let (cmin, cmax) = ast_len_bounds(x);
                bmin = bmin.min(cmin);
                bmax = match (bmax, cmax) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    _ => None,
                };
            }
            (bmin, bmax)
        }
    }
}

fn extract_exact(node: &Ast, out: &mut Vec<u8>) -> bool {
    match node {
        Ast::Group(_, inner) => extract_exact(inner, out),
        Ast::Byte(b) => {
            if out.len() >= MAX_LIT_LEN { return false; }
            out.push(*b);
            true
        }
        Ast::Concat(xs) => xs.iter().all(|x| extract_exact(x, out)),
        _ => false,
    }
}

fn unwrap_groups(mut node: &Ast) -> &Ast {
    while let Ast::Group(_, inner) = node { node = inner; }
    node
}

pub struct Regex {
    num_groups: usize,
    has_assertions: bool,
    start_bol: bool,
    vm_insts: Vec<NfaInst>,
    vm_start: i32,
    fwd_insts: Vec<NfaInst>,
    fwd_start: i32,
    rev_insts: Vec<NfaInst>,
    rev_start: i32,
    classes: Vec<Bitmap>,
    byte_cls: [u8; 256],
    cls_rep: [u8; 256],
    pre_mode: u8,
    word_left: bool,
    word_right: bool,
    lits: Vec<Vec<u8>>,
    fixed_offset: usize,
    teddy_m0: [u8; 256],
    teddy_m1: [u8; 256],
    teddy_two_byte: bool,
    start_ranges: usize,
    sr_lo0: u8,
    sr_span0: u8,
    sr_lo1: u8,
    sr_span1: u8,
    onepass_ok: bool,
    onepass_table: Vec<u64>,
    onepass_has_match: Vec<u8>,
    onepass_match_wins: Vec<u8>,
    onepass_match_saves: Vec<u32>,
}

pub struct LazyDfa {
    nfa_off: Vec<usize>,
    nfa_len: Vec<usize>,
    nfa_pool: Vec<i32>,
    is_match: Vec<u8>,
    spawn_mode: Vec<u8>,
    first_match: Vec<u8>,
    state_count: usize,
    trans: Vec<i32>,
}

impl LazyDfa {
    fn new() -> Self {
        Self {
            nfa_off: vec![0; DFA_CAP],
            nfa_len: vec![0; DFA_CAP],
            nfa_pool: Vec::with_capacity(4096),
            is_match: vec![0; DFA_CAP],
            spawn_mode: vec![0; DFA_CAP],
            first_match: vec![0; DFA_CAP],
            state_count: 0,
            trans: vec![DFA_UNCOMPILED; DFA_TABLE_SIZE],
        }
    }

    fn reset(&mut self) {
        if self.state_count > 0 {
            self.trans[..self.state_count * 256].fill(DFA_UNCOMPILED);
        }
        self.state_count = 1;
        self.trans[..256].fill(DFA_UNCOMPILED);
        self.nfa_pool.clear();
    }
}

pub struct Scratch {
    fwd: LazyDfa,
    rev: LazyDfa,
    curr_states: Vec<i32>,
    next_states: Vec<i32>,
    visited: Vec<u32>,
    visit_gen: u32,
    vm_curr_slots: Vec<isize>,
    vm_next_slots: Vec<isize>,
}

impl Scratch {
    pub fn new(re: &Regex) -> Self {
        let max_nfa = re.vm_insts.len() + re.fwd_insts.len() + re.rev_insts.len() + 16;
        let slots = re.num_groups * 2;
        Self {
            fwd: LazyDfa::new(),
            rev: LazyDfa::new(),
            curr_states: vec![0; max_nfa],
            next_states: vec![0; max_nfa],
            visited: vec![0; max_nfa],
            visit_gen: 1,
            vm_curr_slots: vec![-1; max_nfa * slots],
            vm_next_slots: vec![-1; max_nfa * slots],
        }
    }

    #[inline(always)]
    fn bump_gen(&mut self) -> u32 {
        self.visit_gen = self.visit_gen.wrapping_add(1);
        if self.visit_gen == 0 {
            self.visited.fill(0);
            self.visit_gen = 1;
        }
        self.visit_gen
    }
}

fn dfa_eps_closure(
    insts: &[NfaInst],
    pc: i32,
    gen: u32,
    visited: &mut [u32],
    out_list: &mut [i32],
    out_cnt: &mut usize,
    trunc: bool,
) -> bool {
    let mut stack = [0i32; 256];
    let mut sp = 1usize;
    stack[0] = pc;
    while sp > 0 {
        sp -= 1;
        let id = stack[sp] as usize;
        if visited[id] == gen { continue; }
        visited[id] = gen;
        let ins = insts[id];
        if ins.op == OP_JMP {
            stack[sp] = ins.out1;
            sp += 1;
        } else if ins.op == OP_SPLIT {
            stack[sp] = ins.out2;
            stack[sp + 1] = ins.out1;
            sp += 2;
        } else {
            out_list[*out_cnt] = id as i32;
            *out_cnt += 1;
            if ins.op == OP_MATCH && trunc { return true; }
        }
    }
    false
}

#[inline(always)]
fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let nlen = needle.len();
    if nlen == 0 { return Some(0); }
    if hay.len() < nlen { return None; }
    let first = needle[0];
    if nlen == 1 {
        return hay.iter().position(|&b| b == first);
    }
    let last = needle[nlen - 1];
    let end = hay.len() - nlen + 1;
    let mut cur = 0usize;
    while cur < end {
        let rel = hay[cur..end].iter().position(|&b| b == first)?;
        let s = cur + rel;
        if hay[s + nlen - 1] == last && hay[s + 1..s + nlen - 1] == needle[1..nlen - 1] {
            return Some(s);
        }
        cur = s + 1;
    }
    None
}

#[inline(always)]
fn apply_saves(mut packed: u32, pos: isize, slots: &mut [isize]) {
    while packed != 0 {
        let idx = ((packed & 0xff) - 1) as usize;
        slots[idx] = pos;
        packed >>= 8;
    }
}

impl Regex {
    pub fn num_groups(&self) -> usize {
        self.num_groups
    }

    pub fn compile(pat: &[u8]) -> Self {
        let mut parser = Parser { pat, pos: 0, ci: false, groups: 0 };
        if pat.starts_with(b"(?i)") {
            parser.ci = true;
            parser.pos = 4;
        }
        let root = parser.parse_alt();
        let num_groups = MAX_GROUPS.min(parser.groups + 1);
        let has_assertions = ast_has_assertions(&root);

        let mut pre_mode = PRE_NONE;
        let mut word_left = false;
        let mut word_right = false;
        let mut start_bol = false;
        let mut lits: Vec<Vec<u8>> = Vec::new();
        let mut fixed_offset = 0usize;

        let core = unwrap_groups(&root);
        if let Ast::Concat(items) = core {
            if items.len() >= 2 && num_groups == 1 {
                let wl = matches!(items.first(), Some(Ast::Assert(ASSERT_WORD)));
                let wr = matches!(items.last(), Some(Ast::Assert(ASSERT_WORD)));
                if wl || wr {
                    let si = usize::from(wl);
                    let ei = if wr { items.len() - 1 } else { items.len() };
                    if ei - si == 1 {
                        let inner = unwrap_groups(&items[si]);
                        let mut buf = Vec::new();
                        if extract_exact(inner, &mut buf) && !buf.is_empty() {
                            pre_mode = PRE_EXACT_LIT;
                            word_left = wl; word_right = wr;
                            lits = vec![buf];
                        } else if let Ast::Alt(brs) = inner {
                            if brs.len() <= MAX_LITS {
                                let mut all = Vec::with_capacity(brs.len());
                                let mut ok = true;
                                for br in brs {
                                    let mut b = Vec::new();
                                    if !extract_exact(br, &mut b) || b.is_empty() { ok = false; break; }
                                    all.push(b);
                                }
                                if ok {
                                    pre_mode = PRE_MULTI_LIT;
                                    word_left = wl; word_right = wr;
                                    lits = all;
                                }
                            }
                        }
                    }
                }
            }
            if pre_mode == PRE_NONE {
                if matches!(items.first(), Some(Ast::Assert(ASSERT_BOL))) {
                    start_bol = true;
                }
                let mut prefix_exact: Option<usize> = Some(0);
                let mut best_lit: Vec<u8> = Vec::new();
                let mut best_off = 0usize;
                let mut cur_lit: Vec<u8> = Vec::new();
                let mut cur_off = 0usize;
                for item in items {
                    if let (Ast::Byte(bv), Some(pe)) = (item, prefix_exact) {
                        if cur_lit.len() < MAX_LIT_LEN {
                            if cur_lit.is_empty() { cur_off = pe; }
                            cur_lit.push(*bv);
                            if cur_lit.len() > best_lit.len() {
                                best_lit.clone_from(&cur_lit);
                                best_off = cur_off;
                            }
                            prefix_exact = Some(pe + 1);
                            continue;
                        }
                    }
                    cur_lit.clear();
                    let (cmin, cmax) = ast_len_bounds(item);
                    prefix_exact = match (prefix_exact, cmax) {
                        (Some(pe), Some(cm)) if cmin == cm && pe + cm <= 256 => Some(pe + cm),
                        _ => None,
                    };
                }
                if best_lit.len() >= 2 || (best_lit.len() == 1 && best_off == 0) {
                    pre_mode = PRE_FIXED_INNER;
                    lits = vec![best_lit];
                    fixed_offset = best_off;
                }
            }
        } else if let Ast::Alt(brs) = core {
            if num_groups == 1 && !has_assertions && brs.len() <= MAX_LITS {
                let mut all = Vec::with_capacity(brs.len());
                let mut ok = true;
                for br in brs {
                    let mut b = Vec::new();
                    if !extract_exact(br, &mut b) || b.is_empty() { ok = false; break; }
                    all.push(b);
                }
                if ok { pre_mode = PRE_MULTI_LIT; lits = all; }
            }
        }
        if pre_mode == PRE_NONE && num_groups == 1 && !has_assertions {
            let mut b = Vec::new();
            if extract_exact(core, &mut b) && !b.is_empty() {
                pre_mode = PRE_EXACT_LIT;
                lits = vec![b];
            }
        }

        let mut teddy_m0 = [0u8; 256];
        let mut teddy_m1 = [0u8; 256];
        let mut teddy_two_byte = false;
        if pre_mode == PRE_MULTI_LIT {
            teddy_two_byte = lits.iter().map(Vec::len).min().unwrap_or(0) >= 2;
            for (i, lit) in lits.iter().enumerate() {
                let bit = 1u8 << (i & 7);
                teddy_m0[lit[0] as usize] |= bit;
                if teddy_two_byte {
                    teddy_m1[lit[1] as usize] |= bit;
                }
            }
        }

        let mut b_vm = NfaBuilder { insts: Vec::new(), classes: Vec::new() };
        let s0 = b_vm.emit(OP_SAVE, -1, -1);
        b_vm.insts[s0 as usize].slot_or_cls = 0;
        let (vms, vme) = compile_ast(&root, &mut b_vm, false, true);
        b_vm.insts[s0 as usize].out1 = vms;
        let s1 = b_vm.emit(OP_SAVE, -1, -1);
        b_vm.insts[s1 as usize].slot_or_cls = 1;
        b_vm.insts[vme as usize].out1 = s1;
        let m_vm = b_vm.emit(OP_MATCH, -1, -1);
        b_vm.insts[s1 as usize].out1 = m_vm;

        let mut b_fwd = NfaBuilder { insts: Vec::new(), classes: b_vm.classes };
        let (fws, fwe) = compile_ast(&root, &mut b_fwd, false, false);
        let m_fwd = b_fwd.emit(OP_MATCH, -1, -1);
        b_fwd.insts[fwe as usize].out1 = m_fwd;

        let mut b_rev = NfaBuilder { insts: Vec::new(), classes: b_fwd.classes };
        let (rvs, rve) = compile_ast(&root, &mut b_rev, true, false);
        let m_rev = b_rev.emit(OP_MATCH, -1, -1);
        b_rev.insts[rve as usize].out1 = m_rev;

        let vm_insts = b_vm.insts;
        let fwd_insts = b_fwd.insts;
        let rev_insts = b_rev.insts;
        let classes = b_rev.classes;

        let mut sig_lo = [0u64; 256];
        let mut sig_hi = [0u64; 256];
        let mut bit = 0usize;
        for ins in &fwd_insts {
            if bit >= 128 { break; }
            if ins.op == OP_BYTE {
                let c = ins.byte_val as usize;
                if bit < 64 { sig_lo[c] |= 1u64 << bit; } else { sig_hi[c] |= 1u64 << (bit - 64); }
                bit += 1;
            } else if ins.op == OP_CLASS {
                let bm = &classes[ins.slot_or_cls as usize];
                for c in 0..256 {
                    if bm_test(bm, c as u8) {
                        if bit < 64 { sig_lo[c] |= 1u64 << bit; } else { sig_hi[c] |= 1u64 << (bit - 64); }
                    }
                }
                bit += 1;
            }
        }
        let mut byte_cls = [0u8; 256];
        let mut cls_rep = [0u8; 256];
        if bit >= 128 {
            for c in 0..256 { byte_cls[c] = c as u8; cls_rep[c] = c as u8; }
        } else {
            let mut rlo = [0u64; 256];
            let mut rhi = [0u64; 256];
            let mut ncls = 0usize;
            for c in 0..256 {
                let found = (0..ncls).find(|&k| rlo[k] == sig_lo[c] && rhi[k] == sig_hi[c]);
                let idx = if let Some(k) = found { k } else {
                    let k = ncls;
                    ncls += 1;
                    rlo[k] = sig_lo[c]; rhi[k] = sig_hi[c];
                    cls_rep[k] = c as u8;
                    k
                };
                byte_cls[c] = idx as u8;
            }
        }

        let mut start_ranges = 0usize;
        let mut sr_lo0 = 0u8; let mut sr_span0 = 0u8;
        let mut sr_lo1 = 0u8; let mut sr_span1 = 0u8;
        if !has_assertions && fwd_insts.len() <= 512 {
            let mut vis = [0u32; 512];
            let mut list = [0i32; 512];
            let mut cnt = 0usize;
            dfa_eps_closure(&fwd_insts, fws, 1, &mut vis, &mut list, &mut cnt, true);
            let mut active = [false; 256];
            let mut nullable = false;
            for &st_id in &list[..cnt] {
                let ins = fwd_insts[st_id as usize];
                if ins.op == OP_MATCH { nullable = true; break; }
                if ins.op == OP_BYTE { active[ins.byte_val as usize] = true; }
                else if ins.op == OP_CLASS {
                    let bm = &classes[ins.slot_or_cls as usize];
                    for c in 0..256 { if bm_test(bm, c as u8) { active[c] = true; } }
                }
            }
            if !nullable {
                let mut rcnt = 0usize;
                let mut c = 0usize;
                while c < 256 {
                    if active[c] {
                        let s = c as u8;
                        while c + 1 < 256 && active[c + 1] { c += 1; }
                        let span = (c as u8).wrapping_sub(s);
                        if rcnt == 0 { sr_lo0 = s; sr_span0 = span; rcnt = 1; }
                        else if rcnt == 1 { sr_lo1 = s; sr_span1 = span; rcnt = 2; }
                        else { rcnt = 0; break; }
                    }
                    c += 1;
                }
                start_ranges = rcnt;
            }
        }

        let mut onepass_ok = false;
        let mut onepass_table = Vec::new();
        let mut onepass_has_match = Vec::new();
        let mut onepass_match_wins = Vec::new();
        let mut onepass_match_saves = Vec::new();
        if !has_assertions && !vm_insts.is_empty() && vm_insts.len() <= 256 {
            let mut entry_pcs = [-1i32; 128];
            let mut pc_to_sid = [-1i32; 256];
            entry_pcs[0] = s0;
            pc_to_sid[s0 as usize] = 0;
            let mut nst = 1usize;
            let mut ok = true;
            for ins in &vm_insts {
                if ins.op == OP_BYTE || ins.op == OP_CLASS {
                    if ins.out1 >= 0 && pc_to_sid[ins.out1 as usize] < 0 {
                        if nst >= 128 { ok = false; break; }
                        pc_to_sid[ins.out1 as usize] = nst as i32;
                        entry_pcs[nst] = ins.out1;
                        nst += 1;
                    }
                }
            }
            if ok {
                let mut tab = vec![0xffffu64; nst * 256];
                let mut hm = vec![0u8; nst];
                let mut mw = vec![0u8; nst];
                let mut ms = vec![0u32; nst];
                let mut stk = [(0i32, 0usize, 0u32); 256];
                let mut vis = [false; 256];
                for sid in 0..nst {
                    if !ok { break; }
                    vis[..vm_insts.len()].fill(false);
                    stk[0] = (entry_pcs[sid], 0, 0);
                    let mut sp = 1usize;
                    let mut saw_cons = false;
                    let base = sid * 256;
                    while sp > 0 {
                        sp -= 1;
                        let (pc, scnt, sbits) = stk[sp];
                        let pcu = pc as usize;
                        if vis[pcu] { ok = false; break; }
                        vis[pcu] = true;
                        let ins = vm_insts[pcu];
                        match ins.op {
                            OP_JMP => { stk[sp] = (ins.out1, scnt, sbits); sp += 1; }
                            OP_SPLIT => {
                                if sp + 2 > 256 { ok = false; break; }
                                stk[sp] = (ins.out2, scnt, sbits);
                                stk[sp + 1] = (ins.out1, scnt, sbits);
                                sp += 2;
                            }
                            OP_SAVE => {
                                if scnt >= 4 { ok = false; break; }
                                let nb = sbits | ((u32::from(ins.slot_or_cls) + 1) << (scnt * 8));
                                stk[sp] = (ins.out1, scnt + 1, nb);
                                sp += 1;
                            }
                            OP_ASSERT => { ok = false; break; }
                            OP_MATCH => {
                                hm[sid] = 1; ms[sid] = sbits;
                                if !saw_cons { mw[sid] = 1; }
                                sp = 0;
                            }
                            OP_BYTE => {
                                saw_cons = true;
                                let c = ins.byte_val as usize;
                                if (tab[base + c] & 0xffff) != 0xffff { ok = false; break; }
                                tab[base + c] = (pc_to_sid[ins.out1 as usize] as u64) | (u64::from(sbits) << 16);
                            }
                            OP_CLASS => {
                                saw_cons = true;
                                let bm = &classes[ins.slot_or_cls as usize];
                                let ent = (pc_to_sid[ins.out1 as usize] as u64) | (u64::from(sbits) << 16);
                                for c in 0..256 {
                                    if bm_test(bm, c as u8) {
                                        if (tab[base + c] & 0xffff) != 0xffff { ok = false; break; }
                                        tab[base + c] = ent;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if ok {
                    onepass_ok = true;
                    onepass_table = tab;
                    onepass_has_match = hm;
                    onepass_match_wins = mw;
                    onepass_match_saves = ms;
                }
            }
        }

        Self {
            num_groups, has_assertions, start_bol,
            vm_insts, vm_start: s0,
            fwd_insts, fwd_start: fws,
            rev_insts, rev_start: rvs,
            classes, byte_cls, cls_rep,
            pre_mode, word_left, word_right, lits, fixed_offset,
            teddy_m0, teddy_m1, teddy_two_byte,
            start_ranges, sr_lo0, sr_span0, sr_lo1, sr_span1,
            onepass_ok, onepass_table, onepass_has_match, onepass_match_wins, onepass_match_saves,
        }
    }

    #[inline(always)]
    fn check_word_bounds(&self, text: &[u8], s: usize, e: usize) -> bool {
        let len = text.len();
        if self.word_left && ((s > 0 && is_word(text[s - 1])) == (s < len && is_word(text[s]))) {
            return false;
        }
        if self.word_right && ((e > 0 && is_word(text[e - 1])) == (e < len && is_word(text[e]))) {
            return false;
        }
        true
    }

    fn verify_multi_lit(&self, text: &[u8], pos: usize, bmask: u8) -> Option<usize> {
        for (i, lit) in self.lits.iter().enumerate() {
            if (bmask & (1u8 << (i & 7))) == 0 { continue; }
            let m = lit.len();
            if pos + m <= text.len() && &text[pos..pos + m] == lit.as_slice() && self.check_word_bounds(text, pos, pos + m) {
                return Some(pos + m);
            }
        }
        None
    }

    fn find_multi_lit(&self, text: &[u8], mut pos: usize) -> Option<(usize, usize)> {
        let len = text.len();
        if self.teddy_two_byte && len >= 9 {
            while pos + 9 <= len {
                let w = &text[pos..pos + 9];
                let m0 = self.teddy_m0[w[0] as usize] & self.teddy_m1[w[1] as usize];
                let m1 = self.teddy_m0[w[1] as usize] & self.teddy_m1[w[2] as usize];
                let m2 = self.teddy_m0[w[2] as usize] & self.teddy_m1[w[3] as usize];
                let m3 = self.teddy_m0[w[3] as usize] & self.teddy_m1[w[4] as usize];
                let m4 = self.teddy_m0[w[4] as usize] & self.teddy_m1[w[5] as usize];
                let m5 = self.teddy_m0[w[5] as usize] & self.teddy_m1[w[6] as usize];
                let m6 = self.teddy_m0[w[6] as usize] & self.teddy_m1[w[7] as usize];
                let m7 = self.teddy_m0[w[7] as usize] & self.teddy_m1[w[8] as usize];
                if (m0 | m1 | m2 | m3 | m4 | m5 | m6 | m7) != 0 {
                    let masks = [m0, m1, m2, m3, m4, m5, m6, m7];
                    for (k, &mk) in masks.iter().enumerate() {
                        if mk != 0 {
                            if let Some(end) = self.verify_multi_lit(text, pos + k, mk) {
                                return Some((pos + k, end));
                            }
                        }
                    }
                }
                pos += 8;
            }
        }
        while pos < len {
            let mut m = self.teddy_m0[text[pos] as usize];
            if m != 0 && self.teddy_two_byte {
                if pos + 1 >= len { break; }
                m &= self.teddy_m1[text[pos + 1] as usize];
            }
            if m != 0 {
                if let Some(end) = self.verify_multi_lit(text, pos, m) {
                    return Some((pos, end));
                }
            }
            pos += 1;
        }
        None
    }

    fn dfa_compile_step(&self, sc: &mut Scratch, is_fwd: bool, sid: usize, byte_val: u8, trunc: bool) -> i32 {
        let gen = sc.bump_gen();
        let cls_id = self.byte_cls[byte_val as usize];
        let rep = self.cls_rep[cls_id as usize];
        let insts = if is_fwd { &self.fwd_insts } else { &self.rev_insts };
        let nfa_start = if is_fwd { self.fwd_start } else { self.rev_start };
        let d = if is_fwd { &mut sc.fwd } else { &mut sc.rev };

        let spawn_start = d.spawn_mode[sid];
        let off = d.nfa_off[sid];
        let src_len = d.nfa_len[sid];
        let mut out_cnt = 0usize;
        let mut hit_m = false;

        for i in 0..src_len {
            let pc = d.nfa_pool[off + i] as usize;
            let ins = insts[pc];
            let ok = (ins.op == OP_BYTE && ins.byte_val == rep)
                || (ins.op == OP_CLASS && bm_test(&self.classes[ins.slot_or_cls as usize], rep));
            if ok && dfa_eps_closure(insts, ins.out1, gen, &mut sc.visited, &mut sc.next_states, &mut out_cnt, trunc) {
                hit_m = true;
                break;
            }
        }
        if !hit_m && spawn_start != 0 {
            if sc.next_states[..out_cnt].iter().any(|&st| insts[st as usize].op == OP_MATCH) {
                hit_m = true;
            }
            if !hit_m {
                dfa_eps_closure(insts, nfa_start, gen, &mut sc.visited, &mut sc.next_states, &mut out_cnt, trunc);
            }
        }

        let first_m = out_cnt > 0 && insts[sc.next_states[0] as usize].op == OP_MATCH;
        let mut filt = [0i32; 512];
        let mut fcnt = 0usize;
        let mut has_m = 0u8;
        for &st in &sc.next_states[..out_cnt] {
            if insts[st as usize].op == OP_MATCH { has_m = 1; }
            else if fcnt < 512 { filt[fcnt] = st; fcnt += 1; }
        }
        let target: isize = if first_m { -1000 }
            else if fcnt == 0 { if has_m != 0 { -1000 } else { -2000 } }
            else {
                let nspawn = u8::from(spawn_start != 0 && has_m == 0);
                let existing = (1..d.state_count).find(|&s| {
                    d.nfa_len[s] == fcnt && d.is_match[s] == has_m && d.spawn_mode[s] == nspawn
                        && d.nfa_pool[d.nfa_off[s]..d.nfa_off[s] + fcnt] == filt[..fcnt]
                });
                if let Some(s) = existing { s as isize }
                else if d.state_count >= DFA_CAP { -3000 }
                else {
                    let s = d.state_count;
                    d.state_count += 1;
                    d.nfa_off[s] = d.nfa_pool.len();
                    d.nfa_len[s] = fcnt;
                    d.nfa_pool.extend_from_slice(&filt[..fcnt]);
                    d.is_match[s] = has_m;
                    d.spawn_mode[s] = nspawn;
                    d.first_match[s] = 0;
                    d.trans[s * 256..(s + 1) * 256].fill(DFA_UNCOMPILED);
                    s as isize
                }
            };

        let enc = if target == -1000 { DFA_STOP_MATCH }
            else if target == -2000 { DFA_DEAD }
            else if target < 0 { DFA_OVERFLOW }
            else if d.is_match[target as usize] != 0 { -(DFA_MATCH_BASE | ((target as i32) << 8)) }
            else { (target as i32) << 8 };

        if enc != DFA_OVERFLOW {
            let row = &mut d.trans[sid * 256..(sid + 1) * 256];
            for c in 0..256 {
                if self.byte_cls[c] == cls_id { row[c] = enc; }
            }
        }
        enc
    }

    fn ensure_seeded(&self, sc: &mut Scratch) {
        if sc.fwd.state_count > 1 { return; }
        let g1 = sc.bump_gen();
        let mut cnt = 0usize;
        dfa_eps_closure(&self.fwd_insts, self.fwd_start, g1, &mut sc.visited, &mut sc.next_states, &mut cnt, true);
        let fm = u8::from(cnt > 0 && self.fwd_insts[sc.next_states[0] as usize].op == OP_MATCH);
        let mut hm = 0u8;
        let mut fcnt = 0usize;
        for i in 0..cnt {
            let st = sc.next_states[i];
            if self.fwd_insts[st as usize].op == OP_MATCH { hm = 1; }
            else { sc.curr_states[fcnt] = st; fcnt += 1; }
        }
        sc.fwd.state_count = 3;
        sc.fwd.nfa_off[1] = 0; sc.fwd.nfa_len[1] = fcnt;
        sc.fwd.nfa_pool.clear();
        sc.fwd.nfa_pool.extend_from_slice(&sc.curr_states[..fcnt]);
        sc.fwd.is_match[1] = hm; sc.fwd.spawn_mode[1] = u8::from(hm == 0); sc.fwd.first_match[1] = fm;

        sc.fwd.nfa_off[2] = fcnt; sc.fwd.nfa_len[2] = fcnt;
        sc.fwd.nfa_pool.extend_from_slice(&sc.curr_states[..fcnt]);
        sc.fwd.is_match[2] = hm; sc.fwd.spawn_mode[2] = 0; sc.fwd.first_match[2] = fm;
        sc.fwd.trans[256..768].fill(DFA_UNCOMPILED);

        let g2 = sc.bump_gen();
        cnt = 0;
        dfa_eps_closure(&self.rev_insts, self.rev_start, g2, &mut sc.visited, &mut sc.next_states, &mut cnt, false);
        hm = 0; fcnt = 0;
        for i in 0..cnt {
            let st = sc.next_states[i];
            if self.rev_insts[st as usize].op == OP_MATCH { hm = 1; }
            else { sc.curr_states[fcnt] = st; fcnt += 1; }
        }
        sc.rev.state_count = 2;
        sc.rev.nfa_off[1] = 0; sc.rev.nfa_len[1] = fcnt;
        sc.rev.nfa_pool.clear();
        sc.rev.nfa_pool.extend_from_slice(&sc.curr_states[..fcnt]);
        sc.rev.is_match[1] = hm; sc.rev.spawn_mode[1] = 0; sc.rev.first_match[1] = 0;
        sc.rev.trans[256..512].fill(DFA_UNCOMPILED);
    }

    fn vm_add_thread(
        &self,
        sc: &mut Scratch,
        pc: i32,
        text: &[u8],
        pos: usize,
        gen: u32,
        slots: &[isize],
        nslots: usize,
        next_cnt: &mut usize,
    ) -> bool {
        let id = pc as usize;
        if sc.visited[id] == gen { return false; }
        sc.visited[id] = gen;
        let ins = self.vm_insts[id];
        match ins.op {
            OP_JMP => self.vm_add_thread(sc, ins.out1, text, pos, gen, slots, nslots, next_cnt),
            OP_SPLIT => {
                if self.vm_add_thread(sc, ins.out1, text, pos, gen, slots, nslots, next_cnt) { return true; }
                self.vm_add_thread(sc, ins.out2, text, pos, gen, slots, nslots, next_cnt)
            }
            OP_ASSERT => {
                let len = text.len();
                let ok = match ins.byte_val {
                    ASSERT_BOL => pos == 0 || text[pos - 1] == b'\n',
                    ASSERT_EOL => pos == len || text[pos] == b'\n',
                    ASSERT_BOS => pos == 0,
                    ASSERT_EOS => pos == len,
                    ASSERT_WORD => (pos > 0 && is_word(text[pos - 1])) != (pos < len && is_word(text[pos])),
                    _ => (pos > 0 && is_word(text[pos - 1])) == (pos < len && is_word(text[pos])),
                };
                if !ok { return false; }
                self.vm_add_thread(sc, ins.out1, text, pos, gen, slots, nslots, next_cnt)
            }
            OP_SAVE => {
                let mut tmp = [-1isize; MAX_GROUPS * 2];
                tmp[..nslots].copy_from_slice(&slots[..nslots]);
                tmp[ins.slot_or_cls as usize] = pos as isize;
                self.vm_add_thread(sc, ins.out1, text, pos, gen, &tmp[..nslots], nslots, next_cnt)
            }
            _ => {
                let idx = *next_cnt;
                *next_cnt += 1;
                sc.next_states[idx] = pc;
                sc.vm_next_slots[idx * nslots..(idx + 1) * nslots].copy_from_slice(&slots[..nslots]);
                ins.op == OP_MATCH
            }
        }
    }

    fn pikevm_exec(
        &self,
        text: &[u8],
        start_pos: usize,
        limit_end: usize,
        anchored: bool,
        sc: &mut Scratch,
        out_slots: &mut [isize],
    ) -> bool {
        let nslots = self.num_groups * 2;
        let init_sl = [-1isize; MAX_GROUPS * 2];
        out_slots[..nslots].fill(-1);
        let mut curr_cnt = 0usize;
        let mut matched = false;

        for pos in start_pos..=limit_end {
            if pos == start_pos {
                let g0 = sc.bump_gen();
                let mut scnt = 0usize;
                self.vm_add_thread(sc, self.vm_start, text, pos, g0, &init_sl[..nslots], nslots, &mut scnt);
                sc.curr_states[..scnt].copy_from_slice(&sc.next_states[..scnt]);
                sc.vm_curr_slots[..scnt * nslots].copy_from_slice(&sc.vm_next_slots[..scnt * nslots]);
                curr_cnt = scnt;
            }
            let mut hit_now = false;
            for i in 0..curr_cnt {
                if self.vm_insts[sc.curr_states[i] as usize].op == OP_MATCH {
                    out_slots[..nslots].copy_from_slice(&sc.vm_curr_slots[i * nslots..(i + 1) * nslots]);
                    matched = true; hit_now = true; break;
                }
            }
            if curr_cnt == 0 && (matched || (anchored && pos > start_pos)) { break; }
            if hit_now && curr_cnt > 0 && self.vm_insts[sc.curr_states[0] as usize].op == OP_MATCH { break; }
            if pos == limit_end { break; }

            let b = text[pos];
            let gen = sc.bump_gen();
            let mut next_cnt = 0usize;
            let mut stop_spawn = matched;
            for i in 0..curr_cnt {
                let pc = sc.curr_states[i] as usize;
                let ins = self.vm_insts[pc];
                if ins.op == OP_MATCH { break; }
                let ok = (ins.op == OP_BYTE && ins.byte_val == b)
                    || (ins.op == OP_CLASS && bm_test(&self.classes[ins.slot_or_cls as usize], b));
                if ok {
                    let mut cur_sl = [-1isize; MAX_GROUPS * 2];
                    cur_sl[..nslots].copy_from_slice(&sc.vm_curr_slots[i * nslots..(i + 1) * nslots]);
                    if self.vm_add_thread(sc, ins.out1, text, pos + 1, gen, &cur_sl[..nslots], nslots, &mut next_cnt) {
                        stop_spawn = true;
                        break;
                    }
                }
            }
            if !anchored && !stop_spawn {
                self.vm_add_thread(sc, self.vm_start, text, pos + 1, gen, &init_sl[..nslots], nslots, &mut next_cnt);
            }
            std::mem::swap(&mut sc.curr_states, &mut sc.next_states);
            std::mem::swap(&mut sc.vm_curr_slots, &mut sc.vm_next_slots);
            curr_cnt = next_cnt;
        }
        matched
    }

    fn onepass_anchored(&self, text: &[u8], start_pos: usize, limit_end: usize, out_slots: &mut [isize]) -> bool {
        let nslots = self.num_groups * 2;
        let mut work = [-1isize; MAX_GROUPS * 2];
        out_slots[..nslots].fill(-1);
        work[0] = start_pos as isize;
        let mut matched = false;
        let mut sid = 0usize;
        let mut pos = start_pos;
        while pos < limit_end {
            if self.onepass_has_match[sid] != 0 {
                out_slots[..nslots].copy_from_slice(&work[..nslots]);
                apply_saves(self.onepass_match_saves[sid], pos as isize, out_slots);
                matched = true;
                if self.onepass_match_wins[sid] != 0 { return true; }
            }
            let entry = self.onepass_table[(sid << 8) | usize::from(text[pos])];
            let next_sid = (entry & 0xffff) as usize;
            if next_sid == 0xffff { return matched; }
            let saves = (entry >> 16) as u32;
            if saves != 0 { apply_saves(saves, pos as isize, &mut work[..nslots]); }
            sid = next_sid;
            pos += 1;
        }
        if self.onepass_has_match[sid] != 0 {
            out_slots[..nslots].copy_from_slice(&work[..nslots]);
            apply_saves(self.onepass_match_saves[sid], pos as isize, out_slots);
            matched = true;
        }
        matched
    }

    fn dfa_find_anchored(&self, text: &[u8], start_pos: usize, sc: &mut Scratch) -> Option<usize> {
        self.ensure_seeded(sc);
        if sc.fwd.first_match[2] != 0 { return Some(start_pos); }
        let mut last_end: Option<usize> = if sc.fwd.is_match[2] != 0 { Some(start_pos) } else { None };
        if sc.fwd.nfa_len[2] == 0 { return last_end; }
        let mut state = 2usize << 8;
        let len = text.len();
        let mut p = start_pos;
        while p < len {
            let ftrans = &sc.fwd.trans[..DFA_TABLE_SIZE];
            while p < len {
                let next = ftrans[(state | usize::from(text[p])) & DFA_MASK];
                if next < 0 { break; }
                state = next as usize;
                p += 1;
            }
            if p >= len { break; }
            let b = text[p];
            let mut next = sc.fwd.trans[(state | usize::from(b)) & DFA_MASK];
            if next == DFA_UNCOMPILED {
                next = self.dfa_compile_step(sc, true, state >> 8, b, true);
                if next == DFA_OVERFLOW {
                    let mut sl = [-1isize; MAX_GROUPS * 2];
                    return if self.pikevm_exec(text, start_pos, len, true, sc, &mut sl) {
                        Some(sl[1] as usize)
                    } else { None };
                }
            }
            if next >= 0 { state = next as usize; p += 1; }
            else if next == DFA_STOP_MATCH { last_end = Some(p + 1); break; }
            else if next == DFA_DEAD { break; }
            else { last_end = Some(p + 1); state = ((-next) as usize) & 0xff00; p += 1; }
        }
        last_end
    }

    pub fn find_at(&self, text: &[u8], start_pos: usize, sc: &mut Scratch) -> Option<(usize, usize)> {
        let len = text.len();
        if start_pos > len { return None; }
        if self.pre_mode == PRE_EXACT_LIT {
            let lit = &self.lits[0];
            let m = lit.len();
            let mut cur = start_pos;
            while cur + m <= len {
                let rel = find_subslice(&text[cur..], lit)?;
                let s = cur + rel;
                if self.check_word_bounds(text, s, s + m) { return Some((s, s + m)); }
                cur = s + 1;
            }
            return None;
        }
        if self.pre_mode == PRE_MULTI_LIT {
            return self.find_multi_lit(text, start_pos);
        }
        if self.pre_mode == PRE_FIXED_INNER {
            let k = self.fixed_offset;
            let lit = &self.lits[0];
            let m = lit.len();
            let mut sf = start_pos + k;
            let mut sl = [-1isize; MAX_GROUPS * 2];
            while sf + m <= len {
                let rel = find_subslice(&text[sf..], lit)?;
                let hit = sf + rel;
                let cand = hit - k;
                if !self.has_assertions {
                    if let Some(ep) = self.dfa_find_anchored(text, cand, sc) {
                        return Some((cand, ep));
                    }
                } else if self.pikevm_exec(text, cand, len, true, sc, &mut sl) {
                    return Some((sl[0] as usize, sl[1] as usize));
                }
                sf = hit + 1;
            }
            return None;
        }
        if self.start_bol {
            let mut cur = start_pos;
            let mut sl = [-1isize; MAX_GROUPS * 2];
            if cur > 0 && text[cur - 1] != b'\n' {
                cur += text[cur..].iter().position(|&b| b == b'\n')? + 1;
            }
            while cur <= len {
                if self.pikevm_exec(text, cur, len, true, sc, &mut sl) {
                    return Some((sl[0] as usize, sl[1] as usize));
                }
                if cur >= len { break; }
                let Some(nl) = text[cur..].iter().position(|&b| b == b'\n') else { break; };
                cur += nl + 1;
            }
            return None;
        }
        if !self.has_assertions {
            self.ensure_seeded(sc);
            if sc.fwd.first_match[1] != 0 { return Some((start_pos, start_pos)); }
            let mut last_end: Option<usize> = if sc.fwd.is_match[1] != 0 { Some(start_pos) } else { None };
            let mut state = 1usize << 8;
            let mut p = start_pos;
            let sr = self.start_ranges;
            let (lo0, sp0, lo1, sp1) = (self.sr_lo0, self.sr_span0, self.sr_lo1, self.sr_span1);

            while p < len {
                if state == 256 && sr > 0 && last_end.is_none() {
                    if sr == 1 {
                        while p + 16 <= len {
                            let w = &text[p..p + 16];
                            let mut hit = false;
                            for k in 0..16 { if w[k].wrapping_sub(lo0) <= sp0 { hit = true; break; } }
                            if hit { break; }
                            p += 16;
                        }
                    } else {
                        while p + 16 <= len {
                            let w = &text[p..p + 16];
                            let mut hit = false;
                            for k in 0..16 {
                                if w[k].wrapping_sub(lo0) <= sp0 || w[k].wrapping_sub(lo1) <= sp1 { hit = true; break; }
                            }
                            if hit { break; }
                            p += 16;
                        }
                    }
                }
                let ftrans = &sc.fwd.trans[..DFA_TABLE_SIZE];
                while p < len {
                    let next = ftrans[(state | usize::from(text[p])) & DFA_MASK];
                    if next < 0 { break; }
                    state = next as usize;
                    p += 1;
                }
                if p >= len { break; }
                let b = text[p];
                let mut next = sc.fwd.trans[(state | usize::from(b)) & DFA_MASK];
                if next == DFA_UNCOMPILED {
                    next = self.dfa_compile_step(sc, true, state >> 8, b, true);
                    if next == DFA_OVERFLOW {
                        let mut sl = [-1isize; MAX_GROUPS * 2];
                        return if self.pikevm_exec(text, start_pos, len, false, sc, &mut sl) {
                            Some((sl[0] as usize, sl[1] as usize))
                        } else { None };
                    }
                }
                if next >= 0 { state = next as usize; p += 1; }
                else if next == DFA_STOP_MATCH { last_end = Some(p + 1); break; }
                else if next == DFA_DEAD { break; }
                else { last_end = Some(p + 1); state = ((-next) as usize) & 0xff00; p += 1; }
            }
            let mend = last_end?;
            if mend == start_pos { return Some((start_pos, start_pos)); }

            let mut best_s = if sc.rev.is_match[1] != 0 { mend } else { start_pos };
            let mut rstate = 1usize << 8;
            let mut q = mend;
            while q > start_pos {
                let rtrans = &sc.rev.trans[..DFA_TABLE_SIZE];
                while q > start_pos {
                    let rnext = rtrans[(rstate | usize::from(text[q - 1])) & DFA_MASK];
                    if rnext < 0 { break; }
                    rstate = rnext as usize;
                    q -= 1;
                }
                if q <= start_pos { break; }
                q -= 1;
                let rb = text[q];
                let mut rnext = sc.rev.trans[(rstate | usize::from(rb)) & DFA_MASK];
                if rnext == DFA_UNCOMPILED {
                    rnext = self.dfa_compile_step(sc, false, rstate >> 8, rb, false);
                    if rnext == DFA_OVERFLOW {
                        let mut sl = [-1isize; MAX_GROUPS * 2];
                        self.pikevm_exec(text, start_pos, mend, false, sc, &mut sl);
                        return Some((sl[0] as usize, sl[1] as usize));
                    }
                }
                if rnext >= 0 { rstate = rnext as usize; }
                else if rnext == DFA_DEAD { break; }
                else if rnext == DFA_STOP_MATCH { best_s = q; break; }
                else { best_s = q; rstate = ((-rnext) as usize) & 0xff00; }
            }
            return Some((best_s, mend));
        }

        let mut sl = [-1isize; MAX_GROUPS * 2];
        if self.pikevm_exec(text, start_pos, len, false, sc, &mut sl) {
            Some((sl[0] as usize, sl[1] as usize))
        } else {
            None
        }
    }

    pub fn captures_at(&self, text: &[u8], start_pos: usize, sc: &mut Scratch, out_slots: &mut [isize]) -> bool {
        let len = text.len();
        if self.pre_mode == PRE_FIXED_INNER {
            let k = self.fixed_offset;
            let lit = &self.lits[0];
            let m = lit.len();
            let mut sf = start_pos + k;
            while sf + m <= len {
                let Some(rel) = find_subslice(&text[sf..], lit) else { return false; };
                let hit = sf + rel;
                let cand = hit - k;
                if self.onepass_ok {
                    if self.onepass_anchored(text, cand, len, out_slots) { return true; }
                } else if !self.has_assertions {
                    if let Some(ep) = self.dfa_find_anchored(text, cand, sc) {
                        return self.pikevm_exec(text, cand, ep, true, sc, out_slots);
                    }
                } else if self.pikevm_exec(text, cand, len, true, sc, out_slots) {
                    return true;
                }
                sf = hit + 1;
            }
            return false;
        }
        let Some((s, e)) = self.find_at(text, start_pos, sc) else { return false; };
        if self.onepass_ok { self.onepass_anchored(text, s, e, out_slots) }
        else { self.pikevm_exec(text, s, e, true, sc, out_slots) }
    }

    pub fn scan_stats(&self, text: &[u8], sc: &mut Scratch, with_captures: bool) -> (usize, u32) {
        sc.fwd.reset();
        sc.rev.reset();
        let mut h = 2166136261u32;
        let mut count = 0usize;
        let mut pos = 0usize;
        let len = text.len();
        if !with_captures {
            while pos <= len {
                let Some((s, e)) = self.find_at(text, pos, sc) else { break; };
                h = (h ^ (s as u32)).wrapping_mul(16777619);
                h = (h ^ (e as u32)).wrapping_mul(16777619);
                count += 1;
                pos = if e > s { e } else { s + 1 };
            }
        } else {
            let mut slots = [-1isize; MAX_GROUPS * 2];
            let ng = self.num_groups;
            while pos <= len && self.captures_at(text, pos, sc, &mut slots) {
                for g in 0..ng {
                    let gs = if slots[2 * g] < 0 { 0xffff_ffff } else { slots[2 * g] as u32 };
                    let ge = if slots[2 * g + 1] < 0 { 0xffff_ffff } else { slots[2 * g + 1] as u32 };
                    h = (h ^ gs).wrapping_mul(16777619);
                    h = (h ^ ge).wrapping_mul(16777619);
                }
                count += 1;
                let (s, e) = (slots[0] as usize, slots[1] as usize);
                pos = if e > s { e } else { s + 1 };
            }
        }
        (count, h)
    }
}
