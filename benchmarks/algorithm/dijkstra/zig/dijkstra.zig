const std = @import("std");

pub const DIST_INF: i32 = 0x7fff_ffff;
pub const SSSP_QUERIES: usize = 16;
pub const BIDIR_QUERIES: usize = 64;

pub const IdSlot = struct {
    key: i32 = 0,
    val: i32 = -1,
};

pub const Graph = struct {
    alloc: std.mem.Allocator,
    num_nodes: usize,
    num_edges: usize,
    idx2id: []i32,
    id_slots: []IdSlot,
    id_mask: usize,
    id_shift: u5,
    fwd_head: []u32,
    fwd_edges: []u64,
    rev_head: []u32,
    rev_edges: []u64,

    pub fn deinit(self: *Graph) void {
        self.alloc.free(self.idx2id);
        self.alloc.free(self.id_slots);
        self.alloc.free(self.fwd_head);
        self.alloc.free(self.fwd_edges);
        self.alloc.free(self.rev_head);
        self.alloc.free(self.rev_edges);
    }

    pub fn build(alloc: std.mem.Allocator, csv: []const u8) !Graph {
        const len = csv.len;
        const est_edges: usize = if (len > 64) (len - 46) / 32 + 32 else 32;
        var log2: u5 = 6;
        while ((@as(usize, 1) << log2) < est_edges * 2) : (log2 += 1) {}
        const init_cap: usize = @as(usize, 1) << log2;
        var id_slots = try alloc.alloc(IdSlot, init_cap);
        errdefer alloc.free(id_slots);
        @memset(id_slots, .{ .key = 0, .val = -1 });
        var id_mask: usize = init_cap - 1;
        var id_shift: u5 = @intCast(32 - @as(u32, log2));

        var idx2id: std.ArrayListUnmanaged(i32) = .empty;
        errdefer idx2id.deinit(alloc);
        try idx2id.ensureTotalCapacity(alloc, est_edges);

        var fwd_deg: std.ArrayListUnmanaged(u32) = .empty;
        defer fwd_deg.deinit(alloc);
        try fwd_deg.ensureTotalCapacity(alloc, est_edges);

        var rev_deg: std.ArrayListUnmanaged(u32) = .empty;
        defer rev_deg.deinit(alloc);
        try rev_deg.ensureTotalCapacity(alloc, est_edges);

        var raw_uv: std.ArrayListUnmanaged(u64) = .empty;
        defer raw_uv.deinit(alloc);
        try raw_uv.ensureTotalCapacity(alloc, est_edges);

        var raw_w: std.ArrayListUnmanaged(i32) = .empty;
        defer raw_w.deinit(alloc);
        try raw_w.ensureTotalCapacity(alloc, est_edges);

        var p: usize = if (std.mem.indexOfScalar(u8, csv, '\n')) |nl| nl + 1 else len;
        while (p < len) {
            while (p < len and csv[p] <= 32) : (p += 1) {}
            if (p >= len) break;
            while (csv[p] != ',') p += 1;
            p += 1;
            while (csv[p] != ',') p += 1;
            p += 1;
            var s_id: i32 = 0;
            while (csv[p] != ',') : (p += 1) s_id = s_id * 10 + @as(i32, csv[p] - '0');
            p += 1;
            var e_id: i32 = 0;
            while (csv[p] != ',') : (p += 1) e_id = e_id * 10 + @as(i32, csv[p] - '0');
            p += 1;
            while (csv[p] != ',') p += 1;
            p += 1;

            var w: i32 = 0;
            var place: i32 = 2;
            while (p < len) {
                const b = csv[p];
                if (b <= 32) break;
                p += 1;
                if (b == '.') {
                    while (p < len and csv[p] > 32) : (p += 1) {
                        if (place > 0) {
                            w = w * 10 + @as(i32, csv[p] - '0');
                            place -= 1;
                        }
                    }
                    break;
                }
                w = w * 10 + @as(i32, b - '0');
            }
            if (place == 2) w *= 100 else if (place == 1) w *= 10;

            if ((idx2id.items.len + 2) * 2 >= id_slots.len) {
                id_slots = try growIdTable(alloc, id_slots, &id_mask, &id_shift);
            }
            const r_u = internNode(id_slots, id_mask, id_shift, s_id, @intCast(idx2id.items.len));
            if (r_u.inserted) {
                try idx2id.append(alloc, s_id);
                try fwd_deg.append(alloc, 0);
                try rev_deg.append(alloc, 0);
            }
            const r_v = internNode(id_slots, id_mask, id_shift, e_id, @intCast(idx2id.items.len));
            if (r_v.inserted) {
                try idx2id.append(alloc, e_id);
                try fwd_deg.append(alloc, 0);
                try rev_deg.append(alloc, 0);
            }
            fwd_deg.items[r_u.idx] += 1;
            rev_deg.items[r_v.idx] += 1;
            try raw_uv.append(alloc, (@as(u64, @intCast(r_u.idx)) << 32) | @as(u64, @intCast(r_v.idx)));
            try raw_w.append(alloc, w);
        }

        const v_cnt = idx2id.items.len;
        const e_cnt = raw_uv.items.len;
        const ids_owned = try idx2id.toOwnedSlice(alloc);
        errdefer alloc.free(ids_owned);

        const fwd_head = try alloc.alloc(u32, v_cnt + 1);
        errdefer alloc.free(fwd_head);
        const rev_head = try alloc.alloc(u32, v_cnt + 1);
        errdefer alloc.free(rev_head);
        const f_cur = try alloc.alloc(u32, v_cnt + 1);
        defer alloc.free(f_cur);
        const r_cur = try alloc.alloc(u32, v_cnt + 1);
        defer alloc.free(r_cur);

        var f_off: u32 = 0;
        var r_off: u32 = 0;
        for (0..v_cnt) |i| {
            fwd_head[i] = f_off;
            f_cur[i] = f_off;
            f_off += fwd_deg.items[i];
            rev_head[i] = r_off;
            r_cur[i] = r_off;
            r_off += rev_deg.items[i];
        }
        fwd_head[v_cnt] = f_off;
        rev_head[v_cnt] = r_off;

        const fwd_edges = try alloc.alloc(u64, e_cnt);
        errdefer alloc.free(fwd_edges);
        const rev_edges = try alloc.alloc(u64, e_cnt);
        errdefer alloc.free(rev_edges);

        for (0..e_cnt) |i| {
            const uv = raw_uv.items[i];
            const wt = raw_w.items[i];
            const u: usize = @intCast(uv >> 32);
            const v: usize = @intCast(uv & 0xffff_ffff);
            const fp: usize = f_cur[u];
            f_cur[u] += 1;
            fwd_edges[fp] = packEdge(v, wt);
            const rp: usize = r_cur[v];
            r_cur[v] += 1;
            rev_edges[rp] = packEdge(u, wt);
        }

        return .{
            .alloc = alloc,
            .num_nodes = v_cnt,
            .num_edges = e_cnt,
            .idx2id = ids_owned,
            .id_slots = id_slots,
            .id_mask = id_mask,
            .id_shift = id_shift,
            .fwd_head = fwd_head,
            .fwd_edges = fwd_edges,
            .rev_head = rev_head,
            .rev_edges = rev_edges,
        };
    }

    pub inline fn findNode(self: *const Graph, key: i32) ?usize {
        if (self.num_nodes == 0) return null;
        const mask = self.id_mask;
        const k32: u32 = @bitCast(key);
        var pos: usize = @as(usize, (k32 *% 0x9E37_79B9) >> self.id_shift) & mask;
        while (true) {
            const s = self.id_slots[pos & mask];
            if (s.val < 0) return null;
            if (s.key == key) return @intCast(s.val);
            pos = (pos + 1) & mask;
        }
    }

    pub fn checksum(self: *const Graph) u32 {
        var h: u32 = 0x811c_9dc5;
        h = fnv1a(h, @intCast(self.num_nodes));
        h = fnv1a(h, @intCast(self.num_edges));
        for (0..self.num_nodes) |u| {
            const beg: usize = self.fwd_head[u];
            const fin: usize = self.fwd_head[u + 1];
            var w_sum: u32 = 0;
            for (self.fwd_edges[beg..fin]) |e| {
                w_sum +%= @intCast(e >> 32);
            }
            h = fnv1a(h, @bitCast(self.idx2id[u]));
            h = fnv1a(h, @intCast(fin - beg));
            h = fnv1a(h, w_sum);
        }
        return h;
    }
};

pub const Scratch = struct {
    alloc: std.mem.Allocator,
    dist: []i32,
    prev: []i32,
    state_f: []u64,
    state_b: []u64,
    prev_f: []i32,
    prev_b: []i32,
    epoch: u32,
    heap_a: []u64,
    heap_b: []u64,
    route: []i32,

    pub fn init(alloc: std.mem.Allocator, g: *const Graph) !Scratch {
        const v = @max(g.num_nodes, 1);
        const hcap = @max(g.num_edges + 16, 64);
        const dist = try alloc.alloc(i32, v);
        errdefer alloc.free(dist);
        const prev = try alloc.alloc(i32, v);
        errdefer alloc.free(prev);
        const state_f = try alloc.alloc(u64, v);
        errdefer alloc.free(state_f);
        @memset(state_f, 0);
        const state_b = try alloc.alloc(u64, v);
        errdefer alloc.free(state_b);
        @memset(state_b, 0);
        const prev_f = try alloc.alloc(i32, v);
        errdefer alloc.free(prev_f);
        const prev_b = try alloc.alloc(i32, v);
        errdefer alloc.free(prev_b);
        const heap_a = try alloc.alloc(u64, hcap);
        errdefer alloc.free(heap_a);
        const heap_b = try alloc.alloc(u64, hcap);
        errdefer alloc.free(heap_b);
        const route = try alloc.alloc(i32, v);
        return .{
            .alloc = alloc,
            .dist = dist,
            .prev = prev,
            .state_f = state_f,
            .state_b = state_b,
            .prev_f = prev_f,
            .prev_b = prev_b,
            .epoch = 0,
            .heap_a = heap_a,
            .heap_b = heap_b,
            .route = route,
        };
    }

    pub fn deinit(self: *Scratch) void {
        self.alloc.free(self.dist);
        self.alloc.free(self.prev);
        self.alloc.free(self.state_f);
        self.alloc.free(self.state_b);
        self.alloc.free(self.prev_f);
        self.alloc.free(self.prev_b);
        self.alloc.free(self.heap_a);
        self.alloc.free(self.heap_b);
        self.alloc.free(self.route);
    }
};

pub const BatchResult = struct {
    primary: i64,
    checksum: u32,
    route_acc: usize,
};

inline fn fnv1a(h: u32, v: u32) u32 {
    return (h ^ v) *% 16_777_619;
}

inline fn packKey(dist: i32, node: usize) u64 {
    return (@as(u64, @as(u32, @bitCast(dist))) << 32) | @as(u64, @as(u32, @intCast(node)));
}

inline fn packEdge(dst: usize, w: i32) u64 {
    return (@as(u64, @as(u32, @bitCast(w))) << 32) | @as(u64, @as(u32, @intCast(dst)));
}

inline fn parseDist100(bytes: []const u8) i32 {
    var res: i32 = 0;
    var place: i32 = 2;
    var i: usize = 0;
    while (i < bytes.len) {
        const b = bytes[i];
        i += 1;
        if (b == '.') break;
        res = res * 10 + @as(i32, b - '0');
    }
    while (i < bytes.len and place > 0) : ({ i += 1; place -= 1; }) {
        res = res * 10 + @as(i32, bytes[i] - '0');
    }
    while (place > 0) : (place -= 1) res *= 10;
    return res;
}

fn growIdTable(alloc: std.mem.Allocator, old: []IdSlot, mask: *usize, shift: *u5) ![]IdSlot {
    const next_log2: u5 = @intCast((32 - @as(u32, shift.*)) + 1);
    const cap: usize = @as(usize, 1) << next_log2;
    const next_mask: usize = cap - 1;
    const next_shift: u5 = @intCast(32 - @as(u32, next_log2));
    const next = try alloc.alloc(IdSlot, cap);
    @memset(next, .{ .key = 0, .val = -1 });
    for (old) |s| {
        if (s.val >= 0) {
            const k32: u32 = @bitCast(s.key);
            var pos: usize = @as(usize, (k32 *% 0x9E37_79B9) >> next_shift) & next_mask;
            while (next[pos & next_mask].val >= 0) pos = (pos + 1) & next_mask;
            next[pos & next_mask] = s;
        }
    }
    alloc.free(old);
    mask.* = next_mask;
    shift.* = next_shift;
    return next;
}

inline fn internNode(slots: []IdSlot, mask: usize, shift: u5, key: i32, next_id: i32) struct { idx: usize, inserted: bool } {
    const k32: u32 = @bitCast(key);
    var pos: usize = @as(usize, (k32 *% 0x9E37_79B9) >> shift) & mask;
    while (true) {
        const s = slots[pos & mask];
        if (s.val < 0) {
            slots[pos & mask] = .{ .key = key, .val = next_id };
            return .{ .idx = @intCast(next_id), .inserted = true };
        }
        if (s.key == key) return .{ .idx = @intCast(s.val), .inserted = false };
        pos = (pos + 1) & mask;
    }
}

inline fn siftUp(data: []u64, start_i: usize, key: u64) void {
    var i = start_i;
    while (i > 0) {
        const p = (i - 1) >> 2;
        const pv = data[p];
        if (key >= pv) break;
        data[i] = pv;
        i = p;
    }
    data[i] = key;
}

inline fn siftDown(data: []u64, new_len: usize) u64 {
    const top = data[0];
    if (new_len > 0) {
        const moved = data[new_len];
        var i: usize = 0;
        while ((i << 2) + 4 <= new_len) {
            const c0 = (i << 2) + 1;
            const ch = data[c0..][0..4];
            const m01_v = if (ch[1] < ch[0]) ch[1] else ch[0];
            const m01_i = if (ch[1] < ch[0]) c0 + 1 else c0;
            const m23_v = if (ch[3] < ch[2]) ch[3] else ch[2];
            const m23_i = if (ch[3] < ch[2]) c0 + 3 else c0 + 2;
            const best_v = if (m23_v < m01_v) m23_v else m01_v;
            const best_i = if (m23_v < m01_v) m23_i else m01_i;
            if (moved <= best_v) {
                data[i] = moved;
                return top;
            }
            data[i] = best_v;
            i = best_i;
        }
        const c0 = (i << 2) + 1;
        if (c0 < new_len) {
            var best_i = c0;
            var best_v = data[c0];
            var c = c0 + 1;
            while (c < new_len) : (c += 1) {
                if (data[c] < best_v) {
                    best_v = data[c];
                    best_i = c;
                }
            }
            if (moved > best_v) {
                data[i] = best_v;
                i = best_i;
            }
        }
        data[i] = moved;
    }
    return top;
}

fn ssspCore(head: []const u32, edges: []const u64, dist: []i32, prev: []i32, heap: []u64, src: usize) i32 {
    @memset(dist, DIST_INF);
    dist[src] = 0;
    prev[src] = -1;
    heap[0] = packKey(0, src);
    var hlen: usize = 1;
    var visited: i32 = 0;

    while (hlen > 0) {
        hlen -= 1;
        const top = siftDown(heap, hlen);
        const d: i32 = @bitCast(@as(u32, @intCast(top >> 32)));
        const u: usize = @intCast(top & 0xffff_ffff);
        if (d > dist[u]) continue;
        visited += 1;
        const beg: usize = head[u];
        const fin: usize = head[u + 1];
        for (edges[beg..fin]) |e| {
            const to: usize = @intCast(e & 0xffff_ffff);
            const nd: i32 = d + @as(i32, @bitCast(@as(u32, @intCast(e >> 32))));
            if (nd < dist[to]) {
                dist[to] = nd;
                prev[to] = @intCast(u);
                siftUp(heap, hlen, packKey(nd, to));
                hlen += 1;
            }
        }
    }
    return visited;
}

fn extractSsspRoute(ids: []const i32, prev: []const i32, src: usize, dst: usize, out_route: []i32) usize {
    var len: usize = 0;
    var cur: i32 = @intCast(dst);
    while (cur >= 0) {
        const cu: usize = @intCast(cur);
        out_route[len] = ids[cu];
        len += 1;
        if (cu == src) break;
        cur = prev[cu];
    }
    std.mem.reverse(i32, out_route[0..len]);
    return len;
}

pub fn querySssp(g: *const Graph, sc: *Scratch, src_id: i32, dst_id: i32) struct { dist: i32, visited: i32, route_len: usize } {
    const s = g.findNode(src_id) orelse return .{ .dist = -1, .visited = 0, .route_len = 0 };
    const t = g.findNode(dst_id) orelse return .{ .dist = -1, .visited = 0, .route_len = 0 };
    const vis = ssspCore(g.fwd_head, g.fwd_edges, sc.dist[0..g.num_nodes], sc.prev[0..g.num_nodes], sc.heap_a, s);
    const ans = sc.dist[t];
    if (ans == DIST_INF) return .{ .dist = -1, .visited = vis, .route_len = 0 };
    return .{ .dist = ans, .visited = vis, .route_len = extractSsspRoute(g.idx2id, sc.prev, s, t, sc.route) };
}

pub fn runSsspBatch(g: *const Graph, sc: *Scratch) BatchResult {
    const v_cnt = g.num_nodes;
    if (v_cnt == 0) return .{ .primary = 0, .checksum = 0x811c_9dc5, .route_acc = 0 };
    var h: u32 = 0x811c_9dc5;
    var total_vis: i64 = 0;
    var route_acc: usize = 0;

    for (0..SSSP_QUERIES) |q| {
        const s = (q * 997 + 17) % v_cnt;
        const t = (q * 2027 + 521) % v_cnt;
        const vis = ssspCore(g.fwd_head, g.fwd_edges, sc.dist[0..v_cnt], sc.prev[0..v_cnt], sc.heap_a, s);
        const d = sc.dist[t];
        total_vis += vis;
        h = fnv1a(h, @bitCast(vis));
        if (d < DIST_INF) {
            h = fnv1a(h, @bitCast(d));
            route_acc += extractSsspRoute(g.idx2id, sc.prev, s, t, sc.route);
        } else {
            h = fnv1a(h, 0xffff_ffff);
        }
    }
    return .{ .primary = total_vis, .checksum = h, .route_acc = route_acc };
}

fn bidirCore(
    g: *const Graph,
    st_f: []u64,
    st_b: []u64,
    pf: []i32,
    pb: []i32,
    hf: []u64,
    hb: []u64,
    ep: u32,
    s: usize,
    t: usize,
) struct { dist: i32, meet: i32 } {
    const ep64: u64 = @as(u64, ep) << 32;
    st_f[s] = ep64;
    pf[s] = -1;
    st_b[t] = ep64;
    pb[t] = -1;

    hf[0] = packKey(0, s);
    hb[0] = packKey(0, t);
    var len_f: usize = 1;
    var len_b: usize = 1;

    const f_head = g.fwd_head;
    const f_edges = g.fwd_edges;
    const r_head = g.rev_head;
    const r_edges = g.rev_edges;

    var mu: i64 = DIST_INF;
    var meet: i32 = -1;

    while (len_f > 0 and len_b > 0) {
        while (len_f > 0) {
            const top = hf[0];
            const td: u32 = @intCast(top >> 32);
            const cur: u32 = @intCast(st_f[@intCast(top & 0xffff_ffff)] & 0xffff_ffff);
            if (td <= cur) break;
            len_f -= 1;
            _ = siftDown(hf, len_f);
        }
        if (len_f == 0) break;

        while (len_b > 0) {
            const top = hb[0];
            const td: u32 = @intCast(top >> 32);
            const cur: u32 = @intCast(st_b[@intCast(top & 0xffff_ffff)] & 0xffff_ffff);
            if (td <= cur) break;
            len_b -= 1;
            _ = siftDown(hb, len_b);
        }
        if (len_b == 0) break;

        const top_f: i64 = @intCast(hf[0] >> 32);
        const top_b: i64 = @intCast(hb[0] >> 32);
        if (top_f + top_b >= mu) break;

        if (top_f <= top_b) {
            len_f -= 1;
            const top = siftDown(hf, len_f);
            const d: i32 = @bitCast(@as(u32, @intCast(top >> 32)));
            const u: usize = @intCast(top & 0xffff_ffff);
            for (f_edges[f_head[u]..f_head[u + 1]]) |e| {
                const to: usize = @intCast(e & 0xffff_ffff);
                const nd: i32 = d + @as(i32, @bitCast(@as(u32, @intCast(e >> 32))));
                const raw_f = st_f[to];
                const cur_f: i32 = if ((raw_f & 0xffff_ffff_0000_0000) == ep64) @bitCast(@as(u32, @intCast(raw_f & 0xffff_ffff))) else DIST_INF;
                if (nd < cur_f) {
                    st_f[to] = ep64 | @as(u64, @as(u32, @bitCast(nd)));
                    pf[to] = @intCast(u);
                    siftUp(hf, len_f, packKey(nd, to));
                    len_f += 1;
                    const raw_b = st_b[to];
                    if ((raw_b & 0xffff_ffff_0000_0000) == ep64) {
                        const cand: i64 = @as(i64, nd) + @as(i64, @intCast(raw_b & 0xffff_ffff));
                        if (cand < mu) {
                            mu = cand;
                            meet = @intCast(to);
                        }
                    }
                }
            }
        } else {
            len_b -= 1;
            const top = siftDown(hb, len_b);
            const d: i32 = @bitCast(@as(u32, @intCast(top >> 32)));
            const u: usize = @intCast(top & 0xffff_ffff);
            for (r_edges[r_head[u]..r_head[u + 1]]) |e| {
                const frm: usize = @intCast(e & 0xffff_ffff);
                const nd: i32 = d + @as(i32, @bitCast(@as(u32, @intCast(e >> 32))));
                const raw_b = st_b[frm];
                const cur_b: i32 = if ((raw_b & 0xffff_ffff_0000_0000) == ep64) @bitCast(@as(u32, @intCast(raw_b & 0xffff_ffff))) else DIST_INF;
                if (nd < cur_b) {
                    st_b[frm] = ep64 | @as(u64, @as(u32, @bitCast(nd)));
                    pb[frm] = @intCast(u);
                    siftUp(hb, len_b, packKey(nd, frm));
                    len_b += 1;
                    const raw_f = st_f[frm];
                    if ((raw_f & 0xffff_ffff_0000_0000) == ep64) {
                        const cand: i64 = @as(i64, @intCast(raw_f & 0xffff_ffff)) + @as(i64, nd);
                        if (cand < mu) {
                            mu = cand;
                            meet = @intCast(frm);
                        }
                    }
                }
            }
        }
    }
    return if (meet < 0) .{ .dist = -1, .meet = -1 } else .{ .dist = @intCast(mu), .meet = meet };
}

fn stitchBidirRoute(ids: []const i32, pf: []const i32, pb: []const i32, meet: usize, out_route: []i32) usize {
    var len: usize = 0;
    var cur: i32 = @intCast(meet);
    while (cur >= 0) {
        const cu: usize = @intCast(cur);
        out_route[len] = ids[cu];
        len += 1;
        cur = pf[cu];
    }
    std.mem.reverse(i32, out_route[0..len]);
    cur = pb[meet];
    while (cur >= 0) {
        const cu: usize = @intCast(cur);
        out_route[len] = ids[cu];
        len += 1;
        cur = pb[cu];
    }
    return len;
}

inline fn bumpEpoch(sc: *Scratch) u32 {
    sc.epoch +%= 1;
    if (sc.epoch == 0) {
        @memset(sc.state_f, 0);
        @memset(sc.state_b, 0);
        sc.epoch = 1;
    }
    return sc.epoch;
}

pub fn queryBidir(g: *const Graph, sc: *Scratch, src_id: i32, dst_id: i32) struct { dist: i32, route_len: usize } {
    const s = g.findNode(src_id) orelse return .{ .dist = -1, .route_len = 0 };
    const t = g.findNode(dst_id) orelse return .{ .dist = -1, .route_len = 0 };
    if (s == t) {
        sc.route[0] = src_id;
        return .{ .dist = 0, .route_len = 1 };
    }
    const ep = bumpEpoch(sc);
    const res = bidirCore(g, sc.state_f, sc.state_b, sc.prev_f, sc.prev_b, sc.heap_a, sc.heap_b, ep, s, t);
    const rlen = if (res.dist >= 0) stitchBidirRoute(g.idx2id, sc.prev_f, sc.prev_b, @intCast(res.meet), sc.route) else 0;
    return .{ .dist = res.dist, .route_len = rlen };
}

pub fn runBidirBatch(g: *const Graph, sc: *Scratch) BatchResult {
    const v_cnt = g.num_nodes;
    if (v_cnt == 0) return .{ .primary = 0, .checksum = 0x811c_9dc5, .route_acc = 0 };
    var h: u32 = 0x811c_9dc5;
    var reachable: i64 = 0;
    var route_acc: usize = 0;

    for (0..BIDIR_QUERIES) |q| {
        const s = (q * 613 + 7) % v_cnt;
        const t = (q * 1493 + 311) % v_cnt;
        if (s == t) {
            sc.route[0] = g.idx2id[s];
            reachable += 1;
            route_acc += 1;
            h = fnv1a(h, 0);
        } else {
            const ep = bumpEpoch(sc);
            const res = bidirCore(g, sc.state_f, sc.state_b, sc.prev_f, sc.prev_b, sc.heap_a, sc.heap_b, ep, s, t);
            if (res.dist >= 0) {
                reachable += 1;
                h = fnv1a(h, @bitCast(res.dist));
                route_acc += stitchBidirRoute(g.idx2id, sc.prev_f, sc.prev_b, @intCast(res.meet), sc.route);
            } else {
                h = fnv1a(h, 0xffff_ffff);
            }
        }
    }
    return .{ .primary = reachable, .checksum = h, .route_acc = route_acc };
}
