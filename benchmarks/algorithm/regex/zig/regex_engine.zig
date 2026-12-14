const std = @import("std");
const Allocator = std.mem.Allocator;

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

const WORD_TABLE: [256]bool = blk: {
    var t = [_]bool{false} ** 256;
    for ('0'..('9' + 1)) |c| t[c] = true;
    for ('A'..('Z' + 1)) |c| t[c] = true;
    for ('a'..('z' + 1)) |c| t[c] = true;
    t['_'] = true;
    break :blk t;
};

inline fn isWord(b: u8) bool {
    return WORD_TABLE[b];
}

const Bitmap = [4]u64;

inline fn bmSet(bm: *Bitmap, c: u8) void {
    bm[c >> 6] |= @as(u64, 1) << @intCast(c & 63);
}

inline fn bmTest(bm: *const Bitmap, c: u8) bool {
    return ((bm[c >> 6] >> @intCast(c & 63)) & 1) != 0;
}

fn bmInvert(bm: *Bitmap) void {
    for (bm) |*w| w.* = ~w.*;
}

fn addByteCi(bm: *Bitmap, c: u8, ci: bool) void {
    bmSet(bm, c);
    if (ci) {
        if (c >= 'a' and c <= 'z') bmSet(bm, c - 32)
        else if (c >= 'A' and c <= 'Z') bmSet(bm, c + 32);
    }
}

fn fillShorthand(bm: *Bitmap, esc: u8) void {
    var tmp = [_]u64{0} ** 4;
    switch (esc | 32) {
        'd' => for ('0'..('9' + 1)) |c| bmSet(&tmp, @intCast(c)),
        'w' => {
            for ('a'..('z' + 1)) |c| bmSet(&tmp, @intCast(c));
            for ('A'..('Z' + 1)) |c| bmSet(&tmp, @intCast(c));
            for ('0'..('9' + 1)) |c| bmSet(&tmp, @intCast(c));
            bmSet(&tmp, '_');
        },
        's' => for ([_]u8{ ' ', '\t', '\n', '\r', 0x0c, 0x0b }) |c| bmSet(&tmp, c),
        else => {},
    }
    if (esc >= 'A' and esc <= 'Z') bmInvert(&tmp);
    for (0..4) |i| bm[i] |= tmp[i];
}

fn hexVal(c: u8) ?u8 {
    return switch (c) {
        '0'...'9' => c - '0',
        'a'...'f' => c - 'a' + 10,
        'A'...'F' => c - 'A' + 10,
        else => null,
    };
}

const AstKind = enum(u8) { empty, byte, class, assertion, concat, alt, repeat, group };

const AstNode = struct {
    kind: AstKind = .empty,
    bval: u8 = 0,
    greedy: bool = true,
    gid: u32 = 0,
    rmin: i32 = 0,
    rmax: i32 = 0,
    cstart: u32 = 0,
    ccount: u32 = 0,
};

const Parser = struct {
    alloc: Allocator,
    pat: []const u8,
    pos: usize = 0,
    ci: bool = false,
    groups: usize = 0,
    nodes: std.ArrayListUnmanaged(AstNode) = .empty,
    children: std.ArrayListUnmanaged(u32) = .empty,
    classes: std.ArrayListUnmanaged(Bitmap) = .empty,

    fn deinit(self: *Parser) void {
        self.nodes.deinit(self.alloc);
        self.children.deinit(self.alloc);
        self.classes.deinit(self.alloc);
    }

    fn pushNode(self: *Parser, n: AstNode) !u32 {
        const id: u32 = @intCast(self.nodes.items.len);
        try self.nodes.append(self.alloc, n);
        return id;
    }

    fn pushClass(self: *Parser, bm: Bitmap) !u32 {
        const cid: u32 = @intCast(self.classes.items.len);
        try self.classes.append(self.alloc, bm);
        return self.pushNode(.{ .kind = .class, .gid = cid });
    }

    const Esc = struct { b: u8, sh: bool };

    fn parseEscape(self: *Parser) Esc {
        if (self.pos >= self.pat.len) return .{ .b = '\\', .sh = false };
        const c = self.pat[self.pos];
        self.pos += 1;
        return switch (c) {
            'n' => .{ .b = '\n', .sh = false },
            'r' => .{ .b = '\r', .sh = false },
            't' => .{ .b = '\t', .sh = false },
            'f' => .{ .b = 0x0c, .sh = false },
            'v' => .{ .b = 0x0b, .sh = false },
            'd', 'D', 'w', 'W', 's', 'S' => .{ .b = c, .sh = true },
            'x' => blk: {
                if (self.pos + 2 <= self.pat.len) {
                    if (hexVal(self.pat[self.pos])) |hi| {
                        if (hexVal(self.pat[self.pos + 1])) |lo| {
                            self.pos += 2;
                            break :blk .{ .b = (hi << 4) | lo, .sh = false };
                        }
                    }
                }
                break :blk .{ .b = 'x', .sh = false };
            },
            else => .{ .b = c, .sh = false },
        };
    }

    fn parseClass(self: *Parser) !u32 {
        var bm = [_]u64{0} ** 4;
        var neg = false;
        if (self.pos < self.pat.len and self.pat[self.pos] == '^') {
            neg = true;
            self.pos += 1;
        }
        var first = true;
        var prev: ?u8 = null;
        while (self.pos < self.pat.len) {
            const c = self.pat[self.pos];
            if (c == ']' and !first) {
                self.pos += 1;
                break;
            }
            first = false;
            if (c == '-' and prev != null and self.pos + 1 < self.pat.len and self.pat[self.pos + 1] != ']') {
                self.pos += 1;
                const esc = if (self.pat[self.pos] == '\\') blk: {
                    self.pos += 1;
                    break :blk self.parseEscape();
                } else blk: {
                    const b = self.pat[self.pos];
                    self.pos += 1;
                    break :blk Esc{ .b = b, .sh = false };
                };
                if (esc.sh) {
                    addByteCi(&bm, '-', self.ci);
                    fillShorthand(&bm, esc.b);
                } else if (prev.? <= esc.b) {
                    var b: usize = prev.?;
                    while (b <= esc.b) : (b += 1) addByteCi(&bm, @intCast(b), self.ci);
                }
                prev = null;
                continue;
            }
            self.pos += 1;
            if (c == '\\') {
                const esc = self.parseEscape();
                if (esc.sh) {
                    fillShorthand(&bm, esc.b);
                    prev = null;
                } else {
                    addByteCi(&bm, esc.b, self.ci);
                    prev = esc.b;
                }
            } else {
                addByteCi(&bm, c, self.ci);
                prev = c;
            }
        }
        if (neg) bmInvert(&bm);
        return self.pushClass(bm);
    }

    fn makeByte(self: *Parser, b: u8) !u32 {
        if (self.ci and ((b >= 'a' and b <= 'z') or (b >= 'A' and b <= 'Z'))) {
            var bm = [_]u64{0} ** 4;
            addByteCi(&bm, b, true);
            return self.pushClass(bm);
        }
        return self.pushNode(.{ .kind = .byte, .bval = b });
    }

    fn parseAtom(self: *Parser) anyerror!u32 {
        if (self.pos >= self.pat.len) return self.pushNode(.{ .kind = .empty });
        const c = self.pat[self.pos];
        self.pos += 1;
        return switch (c) {
            '.' => blk: {
                var bm = [_]u64{~@as(u64, 0)} ** 4;
                bm[0] &= ~(@as(u64, 1) << '\n');
                break :blk self.pushClass(bm);
            },
            '^' => self.pushNode(.{ .kind = .assertion, .bval = ASSERT_BOL }),
            '$' => self.pushNode(.{ .kind = .assertion, .bval = ASSERT_EOL }),
            '[' => self.parseClass(),
            '(' => blk: {
                const saved_ci = self.ci;
                var is_cap = true;
                var gid: u32 = 0;
                if (self.pos < self.pat.len and self.pat[self.pos] == '?') {
                    self.pos += 1;
                    is_cap = false;
                    while (self.pos < self.pat.len and self.pat[self.pos] != ':' and self.pat[self.pos] != ')') {
                        if (self.pat[self.pos] == 'i') self.ci = true;
                        self.pos += 1;
                    }
                    if (self.pos < self.pat.len and self.pat[self.pos] == ')') {
                        self.pos += 1;
                        self.ci = saved_ci;
                        break :blk self.pushNode(.{ .kind = .empty });
                    }
                    if (self.pos < self.pat.len and self.pat[self.pos] == ':') self.pos += 1;
                } else {
                    self.groups += 1;
                    gid = @intCast(self.groups);
                }
                const inner = try self.parseAlt();
                if (self.pos < self.pat.len and self.pat[self.pos] == ')') self.pos += 1;
                self.ci = saved_ci;
                if (!is_cap) break :blk inner;
                break :blk self.pushNode(.{ .kind = .group, .gid = gid, .cstart = inner });
            },
            '\\' => blk: {
                if (self.pos < self.pat.len) {
                    const pk = self.pat[self.pos];
                    if (pk == 'b' or pk == 'B' or pk == 'A' or pk == 'z') {
                        self.pos += 1;
                        const ak: u8 = if (pk == 'b') ASSERT_WORD else if (pk == 'B') ASSERT_NOT_WORD else if (pk == 'A') ASSERT_BOS else ASSERT_EOS;
                        break :blk self.pushNode(.{ .kind = .assertion, .bval = ak });
                    }
                }
                const esc = self.parseEscape();
                if (esc.sh) {
                    var bm = [_]u64{0} ** 4;
                    fillShorthand(&bm, esc.b);
                    break :blk self.pushClass(bm);
                }
                break :blk self.makeByte(esc.b);
            },
            else => self.makeByte(c),
        };
    }

    fn parseQuant(self: *Parser) !u32 {
        const atom = try self.parseAtom();
        if (self.pos >= self.pat.len) return atom;
        const q = self.pat[self.pos];
        var rmin: i32 = -1;
        var rmax: i32 = -2;
        if (q == '*') {
            rmin = 0; rmax = -1; self.pos += 1;
        } else if (q == '+') {
            rmin = 1; rmax = -1; self.pos += 1;
        } else if (q == '?') {
            rmin = 0; rmax = 1; self.pos += 1;
        } else if (q == '{') {
            var cur = self.pos + 1;
            var m: i32 = 0;
            var has_m = false;
            while (cur < self.pat.len and self.pat[cur] >= '0' and self.pat[cur] <= '9') : (cur += 1) {
                m = m * 10 + @as(i32, self.pat[cur] - '0');
                has_m = true;
            }
            if (has_m and cur < self.pat.len) {
                if (self.pat[cur] == '}') {
                    rmin = m; rmax = m; self.pos = cur + 1;
                } else if (self.pat[cur] == ',') {
                    cur += 1;
                    var n: i32 = 0;
                    var has_n = false;
                    while (cur < self.pat.len and self.pat[cur] >= '0' and self.pat[cur] <= '9') : (cur += 1) {
                        n = n * 10 + @as(i32, self.pat[cur] - '0');
                        has_n = true;
                    }
                    if (cur < self.pat.len and self.pat[cur] == '}') {
                        rmin = m;
                        rmax = if (has_n) n else -1;
                        self.pos = cur + 1;
                    }
                }
            }
        }
        if (rmin < 0) return atom;
        var greedy = true;
        if (self.pos < self.pat.len and self.pat[self.pos] == '?') {
            greedy = false;
            self.pos += 1;
        }
        return self.pushNode(.{ .kind = .repeat, .greedy = greedy, .rmin = rmin, .rmax = rmax, .cstart = atom });
    }

    fn parseConcat(self: *Parser) !u32 {
        var items: std.ArrayListUnmanaged(u32) = .empty;
        defer items.deinit(self.alloc);
        while (self.pos < self.pat.len and self.pat[self.pos] != '|' and self.pat[self.pos] != ')') {
            const sub = try self.parseQuant();
            if (self.nodes.items[sub].kind != .empty) try items.append(self.alloc, sub);
        }
        if (items.items.len == 0) return self.pushNode(.{ .kind = .empty });
        if (items.items.len == 1) return items.items[0];
        const cstart: u32 = @intCast(self.children.items.len);
        try self.children.appendSlice(self.alloc, items.items);
        return self.pushNode(.{ .kind = .concat, .cstart = cstart, .ccount = @intCast(items.items.len) });
    }

    fn parseAlt(self: *Parser) !u32 {
        var brs: std.ArrayListUnmanaged(u32) = .empty;
        defer brs.deinit(self.alloc);
        while (true) {
            try brs.append(self.alloc, try self.parseConcat());
            if (self.pos < self.pat.len and self.pat[self.pos] == '|') self.pos += 1 else break;
        }
        if (brs.items.len == 1) return brs.items[0];
        const cstart: u32 = @intCast(self.children.items.len);
        try self.children.appendSlice(self.alloc, brs.items);
        return self.pushNode(.{ .kind = .alt, .cstart = cstart, .ccount = @intCast(brs.items.len) });
    }
};

pub const NfaInst = struct {
    op: u8 = 0,
    byte_val: u8 = 0,
    slot_or_cls: u16 = 0,
    out1: i32 = -1,
    out2: i32 = -1,
};

const NfaBuilder = struct {
    alloc: Allocator,
    insts: std.ArrayListUnmanaged(NfaInst) = .empty,
    classes: *std.ArrayListUnmanaged(Bitmap),

    fn emit(self: *NfaBuilder, op: u8, o1: i32, o2: i32) !i32 {
        const id: i32 = @intCast(self.insts.items.len);
        try self.insts.append(self.alloc, .{ .op = op, .out1 = o1, .out2 = o2 });
        return id;
    }

    fn addClass(self: *NfaBuilder, bm: Bitmap) !u16 {
        for (self.classes.items, 0..) |c, idx| {
            if (std.mem.eql(u64, &c, &bm)) return @intCast(idx);
        }
        const id: u16 = @intCast(self.classes.items.len);
        try self.classes.append(self.alloc, bm);
        return id;
    }
};

const Frag = struct { s: i32, e: i32 };

fn compileAst(p: *const Parser, b: *NfaBuilder, id: u32, rev: bool, saves: bool) !Frag {
    const n = p.nodes.items[id];
    switch (n.kind) {
        .empty => {
            const s = try b.emit(OP_JMP, -1, -1);
            return .{ .s = s, .e = s };
        },
        .byte => {
            const s = try b.emit(OP_BYTE, -1, -1);
            b.insts.items[@intCast(s)].byte_val = n.bval;
            return .{ .s = s, .e = s };
        },
        .class => {
            const cid = try b.addClass(p.classes.items[n.gid]);
            const s = try b.emit(OP_CLASS, -1, -1);
            b.insts.items[@intCast(s)].slot_or_cls = cid;
            return .{ .s = s, .e = s };
        },
        .assertion => {
            if (rev) {
                const s = try b.emit(OP_JMP, -1, -1);
                return .{ .s = s, .e = s };
            }
            const s = try b.emit(OP_ASSERT, -1, -1);
            b.insts.items[@intCast(s)].byte_val = n.bval;
            return .{ .s = s, .e = s };
        },
        .group => {
            const in_f = try compileAst(p, b, n.cstart, rev, saves);
            if (!saves or rev or n.gid >= MAX_GROUPS) return in_f;
            const so = try b.emit(OP_SAVE, in_f.s, -1);
            b.insts.items[@intCast(so)].slot_or_cls = @intCast(2 * n.gid);
            const sc = try b.emit(OP_SAVE, -1, -1);
            b.insts.items[@intCast(sc)].slot_or_cls = @intCast(2 * n.gid + 1);
            b.insts.items[@intCast(in_f.e)].out1 = sc;
            return .{ .s = so, .e = sc };
        },
        .concat => {
            const cnt = n.ccount;
            const first_i = if (rev) cnt - 1 else 0;
            var cur = try compileAst(p, b, p.children.items[n.cstart + first_i], rev, saves);
            var k: u32 = 1;
            while (k < cnt) : (k += 1) {
                const idx = if (rev) cnt - 1 - k else k;
                const nxt = try compileAst(p, b, p.children.items[n.cstart + idx], rev, saves);
                b.insts.items[@intCast(cur.e)].out1 = nxt.s;
                cur.e = nxt.e;
            }
            return cur;
        },
        .alt => {
            const cnt = n.ccount;
            const end_j = try b.emit(OP_JMP, -1, -1);
            const last = try compileAst(p, b, p.children.items[n.cstart + cnt - 1], rev, saves);
            b.insts.items[@intCast(last.e)].out1 = end_j;
            var cur_s = last.s;
            var k: usize = cnt - 1;
            while (k > 0) {
                k -= 1;
                const br = try compileAst(p, b, p.children.items[n.cstart + k], rev, saves);
                b.insts.items[@intCast(br.e)].out1 = end_j;
                cur_s = try b.emit(OP_SPLIT, br.s, cur_s);
            }
            return .{ .s = cur_s, .e = end_j };
        },
        .repeat => {
            const gr = if (rev) true else n.greedy;
            if (n.rmax == 0) {
                const s = try b.emit(OP_JMP, -1, -1);
                return .{ .s = s, .e = s };
            }
            var acc: ?Frag = null;
            var i: i32 = 0;
            while (i < n.rmin) : (i += 1) {
                const f = try compileAst(p, b, n.cstart, rev, saves);
                if (acc) |a| {
                    b.insts.items[@intCast(a.e)].out1 = f.s;
                    acc = .{ .s = a.s, .e = f.e };
                } else acc = f;
            }
            if (n.rmax < 0) {
                const end_j = try b.emit(OP_JMP, -1, -1);
                const body = try compileAst(p, b, n.cstart, rev, saves);
                const sp = if (gr) try b.emit(OP_SPLIT, body.s, end_j) else try b.emit(OP_SPLIT, end_j, body.s);
                b.insts.items[@intCast(body.e)].out1 = sp;
                if (acc) |a| {
                    b.insts.items[@intCast(a.e)].out1 = sp;
                    return .{ .s = a.s, .e = end_j };
                }
                return .{ .s = sp, .e = end_j };
            }
            i = n.rmin;
            while (i < n.rmax) : (i += 1) {
                const end_j = try b.emit(OP_JMP, -1, -1);
                const body = try compileAst(p, b, n.cstart, rev, saves);
                const sp = if (gr) try b.emit(OP_SPLIT, body.s, end_j) else try b.emit(OP_SPLIT, end_j, body.s);
                b.insts.items[@intCast(body.e)].out1 = end_j;
                if (acc) |a| {
                    b.insts.items[@intCast(a.e)].out1 = sp;
                    acc = .{ .s = a.s, .e = end_j };
                } else acc = .{ .s = sp, .e = end_j };
            }
            return acc.?;
        },
    }
}

fn astHasAssertions(p: *const Parser, id: u32) bool {
    const n = p.nodes.items[id];
    return switch (n.kind) {
        .assertion => true,
        .group, .repeat => astHasAssertions(p, n.cstart),
        .concat, .alt => blk: {
            for (p.children.items[n.cstart .. n.cstart + n.ccount]) |cid| {
                if (astHasAssertions(p, cid)) break :blk true;
            }
            break :blk false;
        },
        else => false,
    };
}

fn astLenBounds(p: *const Parser, id: u32) struct { min: i32, max: i32 } {
    const n = p.nodes.items[id];
    return switch (n.kind) {
        .empty, .assertion => .{ .min = 0, .max = 0 },
        .byte, .class => .{ .min = 1, .max = 1 },
        .group => astLenBounds(p, n.cstart),
        .repeat => blk: {
            const c = astLenBounds(p, n.cstart);
            break :blk .{ .min = c.min * n.rmin, .max = if (n.rmax < 0 or c.max < 0) -1 else c.max * n.rmax };
        },
        .concat => blk: {
            var smin: i32 = 0;
            var smax: i32 = 0;
            for (p.children.items[n.cstart .. n.cstart + n.ccount]) |cid| {
                const c = astLenBounds(p, cid);
                smin += c.min;
                smax = if (smax < 0 or c.max < 0) -1 else smax + c.max;
            }
            break :blk .{ .min = smin, .max = smax };
        },
        .alt => blk: {
            var bmin: i32 = 0x7fffffff;
            var bmax: i32 = 0;
            for (p.children.items[n.cstart .. n.cstart + n.ccount]) |cid| {
                const c = astLenBounds(p, cid);
                if (c.min < bmin) bmin = c.min;
                bmax = if (bmax < 0 or c.max < 0) -1 else @max(bmax, c.max);
            }
            break :blk .{ .min = bmin, .max = bmax };
        },
    };
}

fn extractExact(p: *const Parser, id: u32, buf: []u8) ?usize {
    const n = p.nodes.items[id];
    return switch (n.kind) {
        .group => extractExact(p, n.cstart, buf),
        .byte => if (buf.len < 1) null else blk: {
            buf[0] = n.bval;
            break :blk 1;
        },
        .concat => blk: {
            var pos: usize = 0;
            for (p.children.items[n.cstart .. n.cstart + n.ccount]) |cid| {
                const got = extractExact(p, cid, buf[pos..]) orelse break :blk null;
                pos += got;
            }
            break :blk pos;
        },
        else => null,
    };
}

fn dfaEpsClosure(insts: []const NfaInst, pc: i32, gen: u32, visited: []u32, out_list: []i32, out_cnt: *usize, trunc: bool) bool {
    var stk: [256]i32 = undefined;
    var sp: usize = 1;
    stk[0] = pc;
    while (sp > 0) {
        sp -= 1;
        const id: usize = @intCast(stk[sp]);
        if (visited[id] == gen) continue;
        visited[id] = gen;
        const in_i = insts[id];
        if (in_i.op == OP_JMP) {
            stk[sp] = in_i.out1;
            sp += 1;
        } else if (in_i.op == OP_SPLIT) {
            stk[sp] = in_i.out2;
            stk[sp + 1] = in_i.out1;
            sp += 2;
        } else {
            out_list[out_cnt.*] = @intCast(id);
            out_cnt.* += 1;
            if (in_i.op == OP_MATCH and trunc) return true;
        }
    }
    return false;
}

inline fn applySaves(packed_saves: u32, pos: isize, slots: []isize) void {
    var p = packed_saves;
    while (p != 0) : (p >>= 8) {
        slots[@intCast((p & 0xff) - 1)] = pos;
    }
}

pub const Regex = struct {
    alloc: Allocator,
    num_groups: usize,
    has_assertions: bool,
    start_bol: bool,
    vm_insts: []NfaInst,
    vm_start: i32,
    fwd_insts: []NfaInst,
    fwd_start: i32,
    rev_insts: []NfaInst,
    rev_start: i32,
    classes: []Bitmap,
    byte_cls: [256]u8,
    cls_rep: [256]u8,
    pre_mode: u8 = PRE_NONE,
    word_left: bool = false,
    word_right: bool = false,
    lit_count: usize = 0,
    lits: [MAX_LITS][MAX_LIT_LEN]u8 = undefined,
    lit_lens: [MAX_LITS]u8 = [_]u8{0} ** MAX_LITS,
    fixed_offset: usize = 0,
    teddy_m0: [256]u8 = [_]u8{0} ** 256,
    teddy_m1: [256]u8 = [_]u8{0} ** 256,
    teddy_two_byte: bool = false,
    start_ranges: usize = 0,
    sr_lo0: u8 = 0,
    sr_hi0: u8 = 0,
    sr_lo1: u8 = 0,
    sr_hi1: u8 = 0,
    onepass_ok: bool = false,
    onepass_table: []u64 = &.{},
    onepass_has_match: []u8 = &.{},
    onepass_match_wins: []u8 = &.{},
    onepass_match_saves: []u32 = &.{},

    pub fn deinit(self: *Regex) void {
        self.alloc.free(self.vm_insts);
        self.alloc.free(self.fwd_insts);
        self.alloc.free(self.rev_insts);
        self.alloc.free(self.classes);
        if (self.onepass_ok) {
            self.alloc.free(self.onepass_table);
            self.alloc.free(self.onepass_has_match);
            self.alloc.free(self.onepass_match_wins);
            self.alloc.free(self.onepass_match_saves);
        }
    }

    pub fn compile(alloc: Allocator, pat: []const u8) !Regex {
        var p = Parser{ .alloc = alloc, .pat = pat };
        defer p.deinit();
        if (std.mem.startsWith(u8, pat, "(?i)")) {
            p.ci = true;
            p.pos = 4;
        }
        const root = try p.parseAlt();

        var re = Regex{
            .alloc = alloc,
            .num_groups = @min(MAX_GROUPS, p.groups + 1),
            .has_assertions = astHasAssertions(&p, root),
            .start_bol = false,
            .vm_insts = &.{},
            .vm_start = 0,
            .fwd_insts = &.{},
            .fwd_start = 0,
            .rev_insts = &.{},
            .rev_start = 0,
            .classes = &.{},
            .byte_cls = undefined,
            .cls_rep = undefined,
        };

        var core = root;
        while (p.nodes.items[core].kind == .group) core = p.nodes.items[core].cstart;
        const cn = p.nodes.items[core];

        if (cn.kind == .concat and cn.ccount >= 2 and re.num_groups == 1) {
            const f = p.nodes.items[p.children.items[cn.cstart]];
            const l = p.nodes.items[p.children.items[cn.cstart + cn.ccount - 1]];
            const wl = f.kind == .assertion and f.bval == ASSERT_WORD;
            const wr = l.kind == .assertion and l.bval == ASSERT_WORD;
            if (wl or wr) {
                const si: u32 = if (wl) 1 else 0;
                const ei: u32 = if (wr) cn.ccount - 1 else cn.ccount;
                if (ei - si == 1) {
                    var inner = p.children.items[cn.cstart + si];
                    while (p.nodes.items[inner].kind == .group) inner = p.nodes.items[inner].cstart;
                    if (extractExact(&p, inner, &re.lits[0])) |n| {
                        if (n >= 1) {
                            re.pre_mode = PRE_EXACT_LIT;
                            re.word_left = wl; re.word_right = wr;
                            re.lit_count = 1; re.lit_lens[0] = @intCast(n);
                        }
                    } else if (p.nodes.items[inner].kind == .alt and p.nodes.items[inner].ccount <= MAX_LITS) {
                        const in_n = p.nodes.items[inner];
                        var ok = true;
                        for (0..in_n.ccount) |i| {
                            if (extractExact(&p, p.children.items[in_n.cstart + i], &re.lits[i])) |m| {
                                if (m < 1) { ok = false; break; }
                                re.lit_lens[i] = @intCast(m);
                            } else { ok = false; break; }
                        }
                        if (ok) {
                            re.pre_mode = PRE_MULTI_LIT;
                            re.word_left = wl; re.word_right = wr;
                            re.lit_count = in_n.ccount;
                        }
                    }
                }
            }
        }
        if (re.pre_mode == PRE_NONE and re.num_groups == 1 and !re.has_assertions) {
            if (extractExact(&p, core, &re.lits[0])) |n| {
                if (n >= 1) {
                    re.pre_mode = PRE_EXACT_LIT;
                    re.lit_count = 1; re.lit_lens[0] = @intCast(n);
                }
            } else if (cn.kind == .alt and cn.ccount <= MAX_LITS) {
                var ok = true;
                for (0..cn.ccount) |i| {
                    if (extractExact(&p, p.children.items[cn.cstart + i], &re.lits[i])) |m| {
                        if (m < 1) { ok = false; break; }
                        re.lit_lens[i] = @intCast(m);
                    } else { ok = false; break; }
                }
                if (ok) {
                    re.pre_mode = PRE_MULTI_LIT;
                    re.lit_count = cn.ccount;
                }
            }
        }
        if (re.pre_mode == PRE_MULTI_LIT) {
            var min_l: usize = 255;
            for (0..re.lit_count) |i| min_l = @min(min_l, re.lit_lens[i]);
            re.teddy_two_byte = min_l >= 2;
            for (0..re.lit_count) |i| {
                const bit = @as(u8, 1) << @intCast(i & 7);
                re.teddy_m0[re.lits[i][0]] |= bit;
                if (re.teddy_two_byte) re.teddy_m1[re.lits[i][1]] |= bit;
            }
        }
        if (re.pre_mode == PRE_NONE and cn.kind == .concat) {
            if (cn.ccount > 0) {
                const first = p.nodes.items[p.children.items[cn.cstart]];
                if (first.kind == .assertion and first.bval == ASSERT_BOL) re.start_bol = true;
            }
            var prefix_exact: i32 = 0;
            var best_len: usize = 0;
            var best_off: usize = 0;
            var cur_len: usize = 0;
            var cur_off: usize = 0;
            var best_lit: [MAX_LIT_LEN]u8 = undefined;
            var cur_lit: [MAX_LIT_LEN]u8 = undefined;
            for (p.children.items[cn.cstart .. cn.cstart + cn.ccount]) |cid| {
                const sn = p.nodes.items[cid];
                if (sn.kind == .byte and prefix_exact >= 0 and cur_len < MAX_LIT_LEN) {
                    if (cur_len == 0) cur_off = @intCast(prefix_exact);
                    cur_lit[cur_len] = sn.bval;
                    cur_len += 1;
                    if (cur_len > best_len) {
                        best_len = cur_len; best_off = cur_off;
                        @memcpy(best_lit[0..cur_len], cur_lit[0..cur_len]);
                    }
                    prefix_exact += 1;
                } else {
                    cur_len = 0;
                    const bnd = astLenBounds(&p, cid);
                    if (prefix_exact >= 0 and bnd.min == bnd.max and bnd.max >= 0 and prefix_exact + bnd.max <= 256) {
                        prefix_exact += bnd.max;
                    } else prefix_exact = -1;
                }
            }
            if (best_len >= 2 or (best_len == 1 and best_off == 0)) {
                re.pre_mode = PRE_FIXED_INNER;
                re.lit_count = 1; re.lit_lens[0] = @intCast(best_len);
                @memcpy(re.lits[0][0..best_len], best_lit[0..best_len]);
                re.fixed_offset = best_off;
            }
        }

        var shared_classes: std.ArrayListUnmanaged(Bitmap) = .empty;
        errdefer shared_classes.deinit(alloc);

        var b_vm = NfaBuilder{ .alloc = alloc, .classes = &shared_classes };
        const s0 = try b_vm.emit(OP_SAVE, -1, -1);
        b_vm.insts.items[@intCast(s0)].slot_or_cls = 0;
        const fv = try compileAst(&p, &b_vm, root, false, true);
        b_vm.insts.items[@intCast(s0)].out1 = fv.s;
        const s1 = try b_vm.emit(OP_SAVE, -1, -1);
        b_vm.insts.items[@intCast(s1)].slot_or_cls = 1;
        b_vm.insts.items[@intCast(fv.e)].out1 = s1;
        const mv = try b_vm.emit(OP_MATCH, -1, -1);
        b_vm.insts.items[@intCast(s1)].out1 = mv;

        var b_fwd = NfaBuilder{ .alloc = alloc, .classes = &shared_classes };
        const ff = try compileAst(&p, &b_fwd, root, false, false);
        const mf = try b_fwd.emit(OP_MATCH, -1, -1);
        b_fwd.insts.items[@intCast(ff.e)].out1 = mf;

        var b_rev = NfaBuilder{ .alloc = alloc, .classes = &shared_classes };
        const fr = try compileAst(&p, &b_rev, root, true, false);
        const mr = try b_rev.emit(OP_MATCH, -1, -1);
        b_rev.insts.items[@intCast(fr.e)].out1 = mr;

        re.vm_insts = try b_vm.insts.toOwnedSlice(alloc);
        re.vm_start = s0;
        re.fwd_insts = try b_fwd.insts.toOwnedSlice(alloc);
        re.fwd_start = ff.s;
        re.rev_insts = try b_rev.insts.toOwnedSlice(alloc);
        re.rev_start = fr.s;
        re.classes = try shared_classes.toOwnedSlice(alloc);

        var sig_lo = [_]u64{0} ** 256;
        var sig_hi = [_]u64{0} ** 256;
        var bit: usize = 0;
        for (re.fwd_insts) |in_i| {
            if (bit >= 128) break;
            if (in_i.op == OP_BYTE) {
                if (bit < 64) sig_lo[in_i.byte_val] |= @as(u64, 1) << @intCast(bit)
                else sig_hi[in_i.byte_val] |= @as(u64, 1) << @intCast(bit - 64);
                bit += 1;
            } else if (in_i.op == OP_CLASS) {
                const bm = &re.classes[in_i.slot_or_cls];
                for (0..256) |c| {
                    if (bmTest(bm, @intCast(c))) {
                        if (bit < 64) sig_lo[c] |= @as(u64, 1) << @intCast(bit)
                        else sig_hi[c] |= @as(u64, 1) << @intCast(bit - 64);
                    }
                }
                bit += 1;
            }
        }
        if (bit >= 128) {
            for (0..256) |c| {
                re.byte_cls[c] = @intCast(c);
                re.cls_rep[c] = @intCast(c);
            }
        } else {
            var rlo = [_]u64{0} ** 256;
            var rhi = [_]u64{0} ** 256;
            var ncls: usize = 0;
            for (0..256) |c| {
                var found: ?usize = null;
                for (0..ncls) |k| {
                    if (rlo[k] == sig_lo[c] and rhi[k] == sig_hi[c]) { found = k; break; }
                }
                const idx = found orelse blk: {
                    const k = ncls;
                    ncls += 1;
                    rlo[k] = sig_lo[c]; rhi[k] = sig_hi[c];
                    re.cls_rep[k] = @intCast(c);
                    break :blk k;
                };
                re.byte_cls[c] = @intCast(idx);
            }
        }

        if (!re.has_assertions and re.fwd_insts.len <= 512) {
            var vis = [_]u32{0} ** 512;
            var list: [512]i32 = undefined;
            var cnt: usize = 0;
            _ = dfaEpsClosure(re.fwd_insts, re.fwd_start, 1, &vis, &list, &cnt, true);
            var active = [_]bool{false} ** 256;
            var nullable = false;
            for (list[0..cnt]) |st| {
                const in_i = re.fwd_insts[@intCast(st)];
                if (in_i.op == OP_MATCH) { nullable = true; break; }
                if (in_i.op == OP_BYTE) active[in_i.byte_val] = true
                else if (in_i.op == OP_CLASS) {
                    const bm = &re.classes[in_i.slot_or_cls];
                    for (0..256) |c| if (bmTest(bm, @intCast(c))) { active[c] = true; };
                }
            }
            if (!nullable) {
                var rcnt: usize = 0;
                var c: usize = 0;
                while (c < 256) : (c += 1) {
                    if (active[c]) {
                        const s: u8 = @intCast(c);
                        while (c + 1 < 256 and active[c + 1]) c += 1;
                        const e: u8 = @intCast(c);
                        if (rcnt == 0) { re.sr_lo0 = s; re.sr_hi0 = e; rcnt = 1; }
                        else if (rcnt == 1) { re.sr_lo1 = s; re.sr_hi1 = e; rcnt = 2; }
                        else { rcnt = 0; break; }
                    }
                }
                re.start_ranges = rcnt;
            }
        }

        if (!re.has_assertions and re.vm_insts.len > 0 and re.vm_insts.len <= 256) {
            var entry_pcs = [_]i32{-1} ** 128;
            var pc_to_sid = [_]i32{-1} ** 256;
            entry_pcs[0] = s0;
            pc_to_sid[@intCast(s0)] = 0;
            var nst: usize = 1;
            var ok = true;
            for (re.vm_insts) |in_i| {
                if (in_i.op == OP_BYTE or in_i.op == OP_CLASS) {
                    if (in_i.out1 >= 0 and pc_to_sid[@intCast(in_i.out1)] < 0) {
                        if (nst >= 128) { ok = false; break; }
                        pc_to_sid[@intCast(in_i.out1)] = @intCast(nst);
                        entry_pcs[nst] = in_i.out1;
                        nst += 1;
                    }
                }
            }
            if (ok) {
                const tab = try alloc.alloc(u64, nst * 256);
                @memset(tab, 0xffff);
                const hm = try alloc.alloc(u8, nst);
                @memset(hm, 0);
                const mw = try alloc.alloc(u8, nst);
                @memset(mw, 0);
                const ms = try alloc.alloc(u32, nst);
                @memset(ms, 0);

                var stk_pc: [256]i32 = undefined;
                var stk_cnt: [256]u8 = undefined;
                var stk_sv: [256]u32 = undefined;
                var vis = [_]bool{false} ** 256;

                for (0..nst) |sid| {
                    if (!ok) break;
                    @memset(vis[0..re.vm_insts.len], false);
                    stk_pc[0] = entry_pcs[sid]; stk_cnt[0] = 0; stk_sv[0] = 0;
                    var sp: usize = 1;
                    var saw_cons = false;
                    const base = sid * 256;
                    while (sp > 0) {
                        sp -= 1;
                        const pc: usize = @intCast(stk_pc[sp]);
                        const scnt = stk_cnt[sp];
                        const sbits = stk_sv[sp];
                        if (vis[pc]) { ok = false; break; }
                        vis[pc] = true;
                        const in_i = re.vm_insts[pc];
                        switch (in_i.op) {
                            OP_JMP => { stk_pc[sp] = in_i.out1; stk_cnt[sp] = scnt; stk_sv[sp] = sbits; sp += 1; },
                            OP_SPLIT => {
                                if (sp + 2 > 256) { ok = false; break; }
                                stk_pc[sp] = in_i.out2; stk_cnt[sp] = scnt; stk_sv[sp] = sbits;
                                stk_pc[sp + 1] = in_i.out1; stk_cnt[sp + 1] = scnt; stk_sv[sp + 1] = sbits;
                                sp += 2;
                            },
                            OP_SAVE => {
                                if (scnt >= 4) { ok = false; break; }
                                const nb = sbits | ((@as(u32, in_i.slot_or_cls) + 1) << @intCast(@as(u5, @intCast(scnt)) * 8));
                                stk_pc[sp] = in_i.out1; stk_cnt[sp] = scnt + 1; stk_sv[sp] = nb; sp += 1;
                            },
                            OP_ASSERT => { ok = false; break; },
                            OP_MATCH => {
                                hm[sid] = 1; ms[sid] = sbits;
                                if (!saw_cons) mw[sid] = 1;
                                sp = 0;
                            },
                            OP_BYTE => {
                                saw_cons = true;
                                if ((tab[base + in_i.byte_val] & 0xffff) != 0xffff) { ok = false; break; }
                                tab[base + in_i.byte_val] = @as(u64, @intCast(pc_to_sid[@intCast(in_i.out1)])) | (@as(u64, sbits) << 16);
                            },
                            OP_CLASS => {
                                saw_cons = true;
                                const bm = &re.classes[in_i.slot_or_cls];
                                const ent = @as(u64, @intCast(pc_to_sid[@intCast(in_i.out1)])) | (@as(u64, sbits) << 16);
                                for (0..256) |c| {
                                    if (bmTest(bm, @intCast(c))) {
                                        if ((tab[base + c] & 0xffff) != 0xffff) { ok = false; break; }
                                        tab[base + c] = ent;
                                    }
                                }
                            },
                            else => {},
                        }
                    }
                }
                if (ok) {
                    re.onepass_ok = true;
                    re.onepass_table = tab;
                    re.onepass_has_match = hm;
                    re.onepass_match_wins = mw;
                    re.onepass_match_saves = ms;
                } else {
                    alloc.free(tab); alloc.free(hm); alloc.free(mw); alloc.free(ms);
                }
            }
        }
        return re;
    }
};

const LazyDfa = struct {
    nfa_off: [DFA_CAP]usize = [_]usize{0} ** DFA_CAP,
    nfa_len: [DFA_CAP]usize = [_]usize{0} ** DFA_CAP,
    nfa_pool: std.ArrayListUnmanaged(i32) = .empty,
    is_match: [DFA_CAP]u8 = [_]u8{0} ** DFA_CAP,
    spawn_mode: [DFA_CAP]u8 = [_]u8{0} ** DFA_CAP,
    first_match: [DFA_CAP]u8 = [_]u8{0} ** DFA_CAP,
    state_count: usize = 0,
    trans: [DFA_TABLE_SIZE]i32 = [_]i32{DFA_UNCOMPILED} ** DFA_TABLE_SIZE,

    fn reset(self: *LazyDfa) void {
        if (self.state_count > 0) @memset(self.trans[0 .. self.state_count * 256], DFA_UNCOMPILED);
        self.state_count = 1;
        @memset(self.trans[0..256], DFA_UNCOMPILED);
        self.nfa_pool.clearRetainingCapacity();
    }
};

pub const Scratch = struct {
    alloc: Allocator,
    fwd: LazyDfa = .{},
    rev: LazyDfa = .{},
    curr_states: []i32,
    next_states: []i32,
    visited: []u32,
    visit_gen: u32 = 1,
    vm_curr_slots: []isize,
    vm_next_slots: []isize,

    pub fn init(alloc: Allocator, re: *const Regex) !*Scratch {
        const sc = try alloc.create(Scratch);
        const max_nfa = re.vm_insts.len + re.fwd_insts.len + re.rev_insts.len + 16;
        const slots = re.num_groups * 2;
        sc.* = .{
            .alloc = alloc,
            .curr_states = try alloc.alloc(i32, max_nfa),
            .next_states = try alloc.alloc(i32, max_nfa),
            .visited = try alloc.alloc(u32, max_nfa),
            .vm_curr_slots = try alloc.alloc(isize, max_nfa * slots),
            .vm_next_slots = try alloc.alloc(isize, max_nfa * slots),
        };
        @memset(sc.visited, 0);
        try sc.fwd.nfa_pool.ensureTotalCapacity(alloc, 4096);
        try sc.rev.nfa_pool.ensureTotalCapacity(alloc, 4096);
        return sc;
    }

    pub fn deinit(self: *Scratch) void {
        const a = self.alloc;
        self.fwd.nfa_pool.deinit(a);
        self.rev.nfa_pool.deinit(a);
        a.free(self.curr_states);
        a.free(self.next_states);
        a.free(self.visited);
        a.free(self.vm_curr_slots);
        a.free(self.vm_next_slots);
        a.destroy(self);
    }

    inline fn bumpGen(self: *Scratch) u32 {
        self.visit_gen +%= 1;
        if (self.visit_gen == 0) {
            @memset(self.visited, 0);
            self.visit_gen = 1;
        }
        return self.visit_gen;
    }
};

fn dfaCompileStep(re: *const Regex, sc: *Scratch, is_fwd: bool, sid: usize, byte_val: u8, trunc: bool) i32 {
    const gen = sc.bumpGen();
    const cls_id = re.byte_cls[byte_val];
    const rep = re.cls_rep[cls_id];
    const insts = if (is_fwd) re.fwd_insts else re.rev_insts;
    const nfa_start = if (is_fwd) re.fwd_start else re.rev_start;
    const d = if (is_fwd) &sc.fwd else &sc.rev;

    const spawn_start = d.spawn_mode[sid];
    const off = d.nfa_off[sid];
    const src_len = d.nfa_len[sid];
    var out_cnt: usize = 0;
    var hit_m = false;

    for (0..src_len) |i| {
        const pc: usize = @intCast(d.nfa_pool.items[off + i]);
        const in_i = insts[pc];
        const ok = (in_i.op == OP_BYTE and in_i.byte_val == rep) or
            (in_i.op == OP_CLASS and bmTest(&re.classes[in_i.slot_or_cls], rep));
        if (ok and dfaEpsClosure(insts, in_i.out1, gen, sc.visited, sc.next_states, &out_cnt, trunc)) {
            hit_m = true;
            break;
        }
    }
    if (!hit_m and spawn_start != 0) {
        for (sc.next_states[0..out_cnt]) |st| {
            if (insts[@intCast(st)].op == OP_MATCH) { hit_m = true; break; }
        }
        if (!hit_m) _ = dfaEpsClosure(insts, nfa_start, gen, sc.visited, sc.next_states, &out_cnt, trunc);
    }

    const first_m = out_cnt > 0 and insts[@intCast(sc.next_states[0])].op == OP_MATCH;
    var filt: [512]i32 = undefined;
    var fcnt: usize = 0;
    var has_m: u8 = 0;
    for (sc.next_states[0..out_cnt]) |st| {
        if (insts[@intCast(st)].op == OP_MATCH) has_m = 1
        else if (fcnt < 512) { filt[fcnt] = st; fcnt += 1; }
    }
    const target: isize = if (first_m) -1000
        else if (fcnt == 0) (if (has_m != 0) -1000 else -2000)
        else blk: {
            const nspawn: u8 = if (spawn_start != 0 and has_m == 0) 1 else 0;
            for (1..d.state_count) |s| {
                if (d.nfa_len[s] == fcnt and d.is_match[s] == has_m and d.spawn_mode[s] == nspawn and
                    std.mem.eql(i32, d.nfa_pool.items[d.nfa_off[s] .. d.nfa_off[s] + fcnt], filt[0..fcnt]))
                {
                    break :blk @intCast(s);
                }
            }
            if (d.state_count >= DFA_CAP) break :blk -3000;
            const s = d.state_count;
            d.nfa_off[s] = d.nfa_pool.items.len;
            d.nfa_len[s] = fcnt;
            d.nfa_pool.appendSlice(sc.alloc, filt[0..fcnt]) catch break :blk -3000;
            d.state_count += 1;
            d.is_match[s] = has_m;
            d.spawn_mode[s] = nspawn;
            d.first_match[s] = 0;
            @memset(d.trans[s * 256 .. (s + 1) * 256], DFA_UNCOMPILED);
            break :blk @intCast(s);
        };

    const enc: i32 = if (target == -1000) DFA_STOP_MATCH
        else if (target == -2000) DFA_DEAD
        else if (target < 0) DFA_OVERFLOW
        else if (d.is_match[@intCast(target)] != 0) -(DFA_MATCH_BASE | (@as(i32, @intCast(target)) << 8))
        else (@as(i32, @intCast(target)) << 8);

    if (enc != DFA_OVERFLOW) {
        for (0..256) |c| {
            if (re.byte_cls[c] == cls_id) d.trans[sid * 256 + c] = enc;
        }
    }
    return enc;
}

fn ensureSeeded(re: *const Regex, sc: *Scratch) void {
    if (sc.fwd.state_count > 1) return;
    const g1 = sc.bumpGen();
    var cnt: usize = 0;
    _ = dfaEpsClosure(re.fwd_insts, re.fwd_start, g1, sc.visited, sc.next_states, &cnt, true);
    const fm: u8 = if (cnt > 0 and re.fwd_insts[@intCast(sc.next_states[0])].op == OP_MATCH) 1 else 0;
    var hm: u8 = 0;
    var fcnt: usize = 0;
    for (sc.next_states[0..cnt]) |st| {
        if (re.fwd_insts[@intCast(st)].op == OP_MATCH) hm = 1
        else { sc.curr_states[fcnt] = st; fcnt += 1; }
    }
    sc.fwd.state_count = 3;
    sc.fwd.nfa_off[1] = 0; sc.fwd.nfa_len[1] = fcnt;
    sc.fwd.nfa_pool.clearRetainingCapacity();
    sc.fwd.nfa_pool.appendSlice(sc.alloc, sc.curr_states[0..fcnt]) catch unreachable;
    sc.fwd.is_match[1] = hm; sc.fwd.spawn_mode[1] = if (hm == 0) 1 else 0; sc.fwd.first_match[1] = fm;

    sc.fwd.nfa_off[2] = fcnt; sc.fwd.nfa_len[2] = fcnt;
    sc.fwd.nfa_pool.appendSlice(sc.alloc, sc.curr_states[0..fcnt]) catch unreachable;
    sc.fwd.is_match[2] = hm; sc.fwd.spawn_mode[2] = 0; sc.fwd.first_match[2] = fm;
    @memset(sc.fwd.trans[256..768], DFA_UNCOMPILED);

    const g2 = sc.bumpGen();
    cnt = 0;
    _ = dfaEpsClosure(re.rev_insts, re.rev_start, g2, sc.visited, sc.next_states, &cnt, false);
    hm = 0; fcnt = 0;
    for (sc.next_states[0..cnt]) |st| {
        if (re.rev_insts[@intCast(st)].op == OP_MATCH) hm = 1
        else { sc.curr_states[fcnt] = st; fcnt += 1; }
    }
    sc.rev.state_count = 2;
    sc.rev.nfa_off[1] = 0; sc.rev.nfa_len[1] = fcnt;
    sc.rev.nfa_pool.clearRetainingCapacity();
    sc.rev.nfa_pool.appendSlice(sc.alloc, sc.curr_states[0..fcnt]) catch unreachable;
    sc.rev.is_match[1] = hm; sc.rev.spawn_mode[1] = 0; sc.rev.first_match[1] = 0;
    @memset(sc.rev.trans[256..512], DFA_UNCOMPILED);
}

fn vmAddThread(re: *const Regex, sc: *Scratch, pc: i32, text: []const u8, pos: usize, gen: u32, slots: []const isize, nslots: usize, next_cnt: *usize) bool {
    const id: usize = @intCast(pc);
    if (sc.visited[id] == gen) return false;
    sc.visited[id] = gen;
    const in_i = re.vm_insts[id];
    switch (in_i.op) {
        OP_JMP => return vmAddThread(re, sc, in_i.out1, text, pos, gen, slots, nslots, next_cnt),
        OP_SPLIT => {
            if (vmAddThread(re, sc, in_i.out1, text, pos, gen, slots, nslots, next_cnt)) return true;
            return vmAddThread(re, sc, in_i.out2, text, pos, gen, slots, nslots, next_cnt);
        },
        OP_ASSERT => {
            const len = text.len;
            const ok = switch (in_i.byte_val) {
                ASSERT_BOL => pos == 0 or text[pos - 1] == '\n',
                ASSERT_EOL => pos == len or text[pos] == '\n',
                ASSERT_BOS => pos == 0,
                ASSERT_EOS => pos == len,
                ASSERT_WORD => (pos > 0 and isWord(text[pos - 1])) != (pos < len and isWord(text[pos])),
                else => (pos > 0 and isWord(text[pos - 1])) == (pos < len and isWord(text[pos])),
            };
            if (!ok) return false;
            return vmAddThread(re, sc, in_i.out1, text, pos, gen, slots, nslots, next_cnt);
        },
        OP_SAVE => {
            var tmp: [MAX_GROUPS * 2]isize = undefined;
            @memcpy(tmp[0..nslots], slots[0..nslots]);
            tmp[in_i.slot_or_cls] = @intCast(pos);
            return vmAddThread(re, sc, in_i.out1, text, pos, gen, tmp[0..nslots], nslots, next_cnt);
        },
        else => {
            const idx = next_cnt.*;
            next_cnt.* += 1;
            sc.next_states[idx] = pc;
            @memcpy(sc.vm_next_slots[idx * nslots .. (idx + 1) * nslots], slots[0..nslots]);
            return in_i.op == OP_MATCH;
        },
    }
}

fn pikevmExec(re: *const Regex, text: []const u8, start_pos: usize, limit_end: usize, anchored: bool, sc: *Scratch, out_slots: []isize) bool {
    const nslots = re.num_groups * 2;
    const init_sl = [_]isize{-1} ** (MAX_GROUPS * 2);
    @memset(out_slots[0..nslots], -1);
    var curr_cnt: usize = 0;
    var matched = false;

    var pos = start_pos;
    while (pos <= limit_end) : (pos += 1) {
        if (pos == start_pos) {
            const g0 = sc.bumpGen();
            var scnt: usize = 0;
            _ = vmAddThread(re, sc, re.vm_start, text, pos, g0, init_sl[0..nslots], nslots, &scnt);
            @memcpy(sc.curr_states[0..scnt], sc.next_states[0..scnt]);
            @memcpy(sc.vm_curr_slots[0 .. scnt * nslots], sc.vm_next_slots[0 .. scnt * nslots]);
            curr_cnt = scnt;
        }
        var hit_now = false;
        for (0..curr_cnt) |i| {
            if (re.vm_insts[@intCast(sc.curr_states[i])].op == OP_MATCH) {
                @memcpy(out_slots[0..nslots], sc.vm_curr_slots[i * nslots .. (i + 1) * nslots]);
                matched = true; hit_now = true; break;
            }
        }
        if (curr_cnt == 0 and (matched or (anchored and pos > start_pos))) break;
        if (hit_now and curr_cnt > 0 and re.vm_insts[@intCast(sc.curr_states[0])].op == OP_MATCH) break;
        if (pos == limit_end) break;

        const b = text[pos];
        const gen = sc.bumpGen();
        var next_cnt: usize = 0;
        var stop_spawn = matched;
        for (0..curr_cnt) |i| {
            const pc: usize = @intCast(sc.curr_states[i]);
            const in_i = re.vm_insts[pc];
            if (in_i.op == OP_MATCH) break;
            const ok = (in_i.op == OP_BYTE and in_i.byte_val == b) or
                (in_i.op == OP_CLASS and bmTest(&re.classes[in_i.slot_or_cls], b));
            if (ok) {
                var cur_sl: [MAX_GROUPS * 2]isize = undefined;
                @memcpy(cur_sl[0..nslots], sc.vm_curr_slots[i * nslots .. (i + 1) * nslots]);
                if (vmAddThread(re, sc, in_i.out1, text, pos + 1, gen, cur_sl[0..nslots], nslots, &next_cnt)) {
                    stop_spawn = true;
                    break;
                }
            }
        }
        if (!anchored and !stop_spawn) _ = vmAddThread(re, sc, re.vm_start, text, pos + 1, gen, init_sl[0..nslots], nslots, &next_cnt);
        std.mem.swap([]i32, &sc.curr_states, &sc.next_states);
        std.mem.swap([]isize, &sc.vm_curr_slots, &sc.vm_next_slots);
        curr_cnt = next_cnt;
    }
    return matched;
}

fn onepassAnchored(re: *const Regex, text: []const u8, start_pos: usize, limit_end: usize, out_slots: []isize) bool {
    const nslots = re.num_groups * 2;
    var work = [_]isize{-1} ** (MAX_GROUPS * 2);
    @memset(out_slots[0..nslots], -1);
    work[0] = @intCast(start_pos);
    var matched = false;
    var sid: usize = 0;
    var pos = start_pos;
    while (pos < limit_end) : (pos += 1) {
        if (re.onepass_has_match[sid] != 0) {
            @memcpy(out_slots[0..nslots], work[0..nslots]);
            applySaves(re.onepass_match_saves[sid], @intCast(pos), out_slots);
            matched = true;
            if (re.onepass_match_wins[sid] != 0) return true;
        }
        const entry = re.onepass_table[(sid << 8) | text[pos]];
        const next_sid: usize = @intCast(entry & 0xffff);
        if (next_sid == 0xffff) return matched;
        const saves: u32 = @truncate(entry >> 16);
        if (saves != 0) applySaves(saves, @intCast(pos), work[0..nslots]);
        sid = next_sid;
    }
    if (re.onepass_has_match[sid] != 0) {
        @memcpy(out_slots[0..nslots], work[0..nslots]);
        applySaves(re.onepass_match_saves[sid], @intCast(pos), out_slots);
        matched = true;
    }
    return matched;
}

inline fn findSubslice(hay: []const u8, start: usize, needle: []const u8) ?usize {
    const nlen = needle.len;
    if (nlen == 0) return start;
    if (start + nlen > hay.len) return null;
    const first = needle[0];
    if (nlen == 1) return std.mem.indexOfScalarPos(u8, hay, start, first);
    const last = needle[nlen - 1];
    const limit = hay.len - nlen + 1;
    var cur = start;
    while (cur < limit) {
        const hit = std.mem.indexOfScalarPos(u8, hay[0..limit], cur, first) orelse return null;
        if (hay[hit + nlen - 1] == last and std.mem.eql(u8, hay[hit + 1 .. hit + nlen - 1], needle[1 .. nlen - 1])) {
            return hit;
        }
        cur = hit + 1;
    }
    return null;
}

inline fn checkWordBounds(re: *const Regex, text: []const u8, s: usize, e: usize) bool {
    const len = text.len;
    if (re.word_left and ((s > 0 and isWord(text[s - 1])) == (s < len and isWord(text[s])))) return false;
    if (re.word_right and ((e > 0 and isWord(text[e - 1])) == (e < len and isWord(text[e])))) return false;
    return true;
}

fn verifyMultiLit(re: *const Regex, text: []const u8, pos: usize, bmask: u8) ?usize {
    for (0..re.lit_count) |i| {
        if ((bmask & (@as(u8, 1) << @intCast(i & 7))) == 0) continue;
        const m = re.lit_lens[i];
        if (pos + m <= text.len and std.mem.eql(u8, text[pos .. pos + m], re.lits[i][0..m]) and checkWordBounds(re, text, pos, pos + m)) {
            return pos + m;
        }
    }
    return null;
}

fn dfaFindAnchored(re: *const Regex, text: []const u8, start_pos: usize, sc: *Scratch) ?usize {
    ensureSeeded(re, sc);
    if (sc.fwd.first_match[2] != 0) return start_pos;
    var last_end: ?usize = if (sc.fwd.is_match[2] != 0) start_pos else null;
    if (sc.fwd.nfa_len[2] == 0) return last_end;
    var state: usize = 2 << 8;
    var p = start_pos;
    const len = text.len;
    while (p < len) {
        var next = sc.fwd.trans[(state | text[p]) & DFA_MASK];
        if (next >= 0) {
            state = @intCast(next);
            p += 1;
            continue;
        }
        if (next == DFA_UNCOMPILED) {
            next = dfaCompileStep(re, sc, true, state >> 8, text[p], true);
            if (next == DFA_OVERFLOW) {
                var sl: [MAX_GROUPS * 2]isize = undefined;
                return if (pikevmExec(re, text, start_pos, len, true, sc, &sl)) @intCast(sl[1]) else null;
            }
            if (next >= 0) { state = @intCast(next); p += 1; continue; }
        }
        if (next == DFA_STOP_MATCH) { last_end = p + 1; break; }
        if (next == DFA_DEAD) break;
        last_end = p + 1;
        state = @as(usize, @intCast(-next)) & 0xff00;
        p += 1;
    }
    return last_end;
}

pub fn findAt(re: *const Regex, text: []const u8, start_pos: usize, sc: *Scratch) ?struct { s: usize, e: usize } {
    const len = text.len;
    if (start_pos > len) return null;

    if (re.pre_mode == PRE_EXACT_LIT) {
        const m = re.lit_lens[0];
        const needle = re.lits[0][0..m];
        var cur = start_pos;
        while (cur + m <= len) {
            const s = findSubslice(text, cur, needle) orelse return null;
            if (checkWordBounds(re, text, s, s + m)) return .{ .s = s, .e = s + m };
            cur = s + 1;
        }
        return null;
    }

    if (re.pre_mode == PRE_MULTI_LIT) {
        var pos = start_pos;
        if (re.teddy_two_byte and len >= 9) {
            while (pos + 9 <= len) : (pos += 8) {
                const m0 = re.teddy_m0[text[pos]] & re.teddy_m1[text[pos + 1]];
                const m1 = re.teddy_m0[text[pos + 1]] & re.teddy_m1[text[pos + 2]];
                const m2 = re.teddy_m0[text[pos + 2]] & re.teddy_m1[text[pos + 3]];
                const m3 = re.teddy_m0[text[pos + 3]] & re.teddy_m1[text[pos + 4]];
                const m4 = re.teddy_m0[text[pos + 4]] & re.teddy_m1[text[pos + 5]];
                const m5 = re.teddy_m0[text[pos + 5]] & re.teddy_m1[text[pos + 6]];
                const m6 = re.teddy_m0[text[pos + 6]] & re.teddy_m1[text[pos + 7]];
                const m7 = re.teddy_m0[text[pos + 7]] & re.teddy_m1[text[pos + 8]];
                if ((m0 | m1 | m2 | m3 | m4 | m5 | m6 | m7) != 0) {
                    const ms = [8]u8{ m0, m1, m2, m3, m4, m5, m6, m7 };
                    for (ms, 0..) |mk, k| {
                        if (mk != 0) {
                            if (verifyMultiLit(re, text, pos + k, mk)) |end_p| return .{ .s = pos + k, .e = end_p };
                        }
                    }
                }
            }
        }
        while (pos < len) : (pos += 1) {
            var m = re.teddy_m0[text[pos]];
            if (m != 0 and re.teddy_two_byte) {
                if (pos + 1 >= len) break;
                m &= re.teddy_m1[text[pos + 1]];
            }
            if (m != 0) {
                if (verifyMultiLit(re, text, pos, m)) |end_p| return .{ .s = pos, .e = end_p };
            }
        }
        return null;
    }

    if (re.pre_mode == PRE_FIXED_INNER) {
        const k = re.fixed_offset;
        const m = re.lit_lens[0];
        const needle = re.lits[0][0..m];
        var sf = start_pos + k;
        var sl: [MAX_GROUPS * 2]isize = undefined;
        while (sf + m <= len) {
            const hit = findSubslice(text, sf, needle) orelse return null;
            const cand = hit - k;
            if (!re.has_assertions) {
                if (dfaFindAnchored(re, text, cand, sc)) |ep| return .{ .s = cand, .e = ep };
            } else if (pikevmExec(re, text, cand, len, true, sc, &sl)) {
                return .{ .s = @intCast(sl[0]), .e = @intCast(sl[1]) };
            }
            sf = hit + 1;
        }
        return null;
    }

    if (re.start_bol) {
        var cur = start_pos;
        var sl: [MAX_GROUPS * 2]isize = undefined;
        if (cur > 0 and text[cur - 1] != '\n') {
            cur = (std.mem.indexOfScalarPos(u8, text, cur, '\n') orelse return null) + 1;
        }
        while (cur <= len) {
            if (pikevmExec(re, text, cur, len, true, sc, &sl)) {
                return .{ .s = @intCast(sl[0]), .e = @intCast(sl[1]) };
            }
            if (cur >= len) break;
            cur = (std.mem.indexOfScalarPos(u8, text, cur, '\n') orelse break) + 1;
        }
        return null;
    }

    if (!re.has_assertions) {
        ensureSeeded(re, sc);
        if (sc.fwd.first_match[1] != 0) return .{ .s = start_pos, .e = start_pos };
        var last_end: ?usize = if (sc.fwd.is_match[1] != 0) start_pos else null;
        var state: usize = 1 << 8;
        var p = start_pos;
        const Vec16 = @Vector(16, u8);
        const vlo0: Vec16 = @splat(re.sr_lo0);
        const vhi0: Vec16 = @splat(re.sr_hi0);
        const vlo1: Vec16 = @splat(re.sr_lo1);
        const vhi1: Vec16 = @splat(re.sr_hi1);

        while (p < len) {
            if (state == 256 and re.start_ranges > 0 and last_end == null) {
                while (p + 16 <= len) {
                    const chunk: Vec16 = text[p..][0..16].*;
                    var mask = (chunk >= vlo0) & (chunk <= vhi0);
                    if (re.start_ranges == 2) mask = mask | ((chunk >= vlo1) & (chunk <= vhi1));
                    const bits: u16 = @bitCast(mask);
                    if (bits != 0) {
                        p += @ctz(bits);
                        break;
                    }
                    p += 16;
                }
                if (p >= len) break;
            }
            var next = sc.fwd.trans[(state | text[p]) & DFA_MASK];
            if (next >= 0) { state = @intCast(next); p += 1; continue; }
            if (next == DFA_UNCOMPILED) {
                next = dfaCompileStep(re, sc, true, state >> 8, text[p], true);
                if (next == DFA_OVERFLOW) {
                    var sl: [MAX_GROUPS * 2]isize = undefined;
                    return if (pikevmExec(re, text, start_pos, len, false, sc, &sl))
                        .{ .s = @intCast(sl[0]), .e = @intCast(sl[1]) } else null;
                }
                if (next >= 0) { state = @intCast(next); p += 1; continue; }
            }
            if (next == DFA_STOP_MATCH) { last_end = p + 1; break; }
            if (next == DFA_DEAD) break;
            last_end = p + 1;
            state = @as(usize, @intCast(-next)) & 0xff00;
            p += 1;
        }
        const mend = last_end orelse return null;
        if (mend == start_pos) return .{ .s = start_pos, .e = start_pos };

        var best_s = if (sc.rev.is_match[1] != 0) mend else start_pos;
        var rstate: usize = 1 << 8;
        var q = mend;
        while (q > start_pos) {
            q -= 1;
            var rnext = sc.rev.trans[(rstate | text[q]) & DFA_MASK];
            if (rnext >= 0) { rstate = @intCast(rnext); continue; }
            if (rnext == DFA_UNCOMPILED) {
                rnext = dfaCompileStep(re, sc, false, rstate >> 8, text[q], false);
                if (rnext == DFA_OVERFLOW) {
                    var sl: [MAX_GROUPS * 2]isize = undefined;
                    _ = pikevmExec(re, text, start_pos, mend, false, sc, &sl);
                    return .{ .s = @intCast(sl[0]), .e = @intCast(sl[1]) };
                }
                if (rnext >= 0) { rstate = @intCast(rnext); continue; }
            }
            if (rnext == DFA_DEAD) break;
            best_s = q;
            if (rnext == DFA_STOP_MATCH) break;
            rstate = @as(usize, @intCast(-rnext)) & 0xff00;
        }
        return .{ .s = best_s, .e = mend };
    }

    var sl: [MAX_GROUPS * 2]isize = undefined;
    if (pikevmExec(re, text, start_pos, len, false, sc, &sl)) {
        return .{ .s = @intCast(sl[0]), .e = @intCast(sl[1]) };
    }
    return null;
}

pub fn capturesAt(re: *const Regex, text: []const u8, start_pos: usize, sc: *Scratch, out_slots: []isize) bool {
    const len = text.len;
    if (re.pre_mode == PRE_FIXED_INNER) {
        const k = re.fixed_offset;
        const m = re.lit_lens[0];
        const needle = re.lits[0][0..m];
        var sf = start_pos + k;
        while (sf + m <= len) {
            const hit = findSubslice(text, sf, needle) orelse return false;
            const cand = hit - k;
            if (re.onepass_ok) {
                if (onepassAnchored(re, text, cand, len, out_slots)) return true;
            } else if (!re.has_assertions) {
                if (dfaFindAnchored(re, text, cand, sc)) |ep| {
                    return pikevmExec(re, text, cand, ep, true, sc, out_slots);
                }
            } else if (pikevmExec(re, text, cand, len, true, sc, out_slots)) {
                return true;
            }
            sf = hit + 1;
        }
        return false;
    }
    const span = findAt(re, text, start_pos, sc) orelse return false;
    if (re.onepass_ok) return onepassAnchored(re, text, span.s, span.e, out_slots);
    return pikevmExec(re, text, span.s, span.e, true, sc, out_slots);
}

pub const ScanResult = struct { count: usize, checksum: u32 };

pub fn scanStats(re: *const Regex, text: []const u8, sc: *Scratch, with_captures: bool) ScanResult {
    sc.fwd.reset();
    sc.rev.reset();
    var h: u32 = 2166136261;
    var count: usize = 0;
    var pos: usize = 0;
    const len = text.len;
    if (!with_captures) {
        while (pos <= len) {
            const sp = findAt(re, text, pos, sc) orelse break;
            h = (h ^ @as(u32, @truncate(sp.s))) *% 16777619;
            h = (h ^ @as(u32, @truncate(sp.e))) *% 16777619;
            count += 1;
            pos = if (sp.e > sp.s) sp.e else sp.s + 1;
        }
    } else {
        var slots: [MAX_GROUPS * 2]isize = undefined;
        const ng = re.num_groups;
        while (pos <= len and capturesAt(re, text, pos, sc, &slots)) {
            for (0..ng) |g| {
                const gs: u32 = if (slots[2 * g] < 0) 0xffffffff else @truncate(@as(usize, @intCast(slots[2 * g])));
                const ge: u32 = if (slots[2 * g + 1] < 0) 0xffffffff else @truncate(@as(usize, @intCast(slots[2 * g + 1])));
                h = (h ^ gs) *% 16777619;
                h = (h ^ ge) *% 16777619;
            }
            count += 1;
            const s: usize = @intCast(slots[0]);
            const e: usize = @intCast(slots[1]);
            pos = if (e > s) e else s + 1;
        }
    }
    return .{ .count = count, .checksum = h };
}
