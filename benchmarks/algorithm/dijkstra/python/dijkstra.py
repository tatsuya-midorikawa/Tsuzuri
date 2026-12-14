from __future__ import annotations

import heapq

DIST_INF = 0x7FFFFFFF
SSSP_QUERIES = 16
BIDIR_QUERIES = 64


def fnv1a(h: int, v: int) -> int:
    return ((h ^ (v & 0xFFFFFFFF)) * 16777619) & 0xFFFFFFFF


def _parse_dist100(raw: bytes) -> int:
    dot = raw.find(46)
    if dot < 0:
        return int(raw) * 100
    whole = int(raw[:dot]) * 100 if dot > 0 else 0
    frac = raw[dot + 1 : dot + 3]
    flen = len(frac)
    if flen == 2:
        return whole + int(frac)
    if flen == 1:
        return whole + int(frac) * 10
    return whole


class Graph:
    __slots__ = ("num_nodes", "num_edges", "idx2id", "id2idx", "shift", "mask", "fwd_adj", "rev_adj")

    def __init__(self, csv_bytes: bytes) -> None:
        lines = csv_bytes.splitlines()
        id2idx: dict[int, int] = {}
        idx2id: list[int] = []
        raw_edges: list[tuple[int, int, int]] = []
        add_id = idx2id.append
        add_edge = raw_edges.append
        get_id = id2idx.get

        for line in lines[1:]:
            stripped = line.rstrip(b" \t\r")
            if not stripped:
                continue
            cols = stripped.split(b",")
            s_id = int(cols[2])
            e_id = int(cols[3])
            w = _parse_dist100(cols[5])

            u = get_id(s_id)
            if u is None:
                u = len(idx2id)
                id2idx[s_id] = u
                add_id(s_id)
            v = get_id(e_id)
            if v is None:
                v = len(idx2id)
                id2idx[e_id] = v
                add_id(e_id)
            add_edge((u, v, w))

        v_cnt = len(idx2id)
        shift = max(20, v_cnt.bit_length())
        mask = (1 << shift) - 1
        fwd_adj: list[list[int]] = [[] for _ in range(v_cnt)]
        rev_adj: list[list[int]] = [[] for _ in range(v_cnt)]

        for u, v, w in raw_edges:
            w_shift = w << shift
            fwd_adj[u].append(w_shift | v)
            rev_adj[v].append(w_shift | u)

        self.num_nodes = v_cnt
        self.num_edges = len(raw_edges)
        self.idx2id = idx2id
        self.id2idx = id2idx
        self.shift = shift
        self.mask = mask
        self.fwd_adj = fwd_adj
        self.rev_adj = rev_adj

    def checksum(self) -> int:
        h = 0x811C9DC5
        h = fnv1a(h, self.num_nodes)
        h = fnv1a(h, self.num_edges)
        shift = self.shift
        idx2id = self.idx2id
        fwd_adj = self.fwd_adj
        for u in range(self.num_nodes):
            adj = fwd_adj[u]
            w_sum = 0
            for ew in adj:
                w_sum = (w_sum + (ew >> shift)) & 0xFFFFFFFF
            h = fnv1a(h, idx2id[u])
            h = fnv1a(h, len(adj))
            h = fnv1a(h, w_sum)
        return h


class Scratch:
    __slots__ = ("prev", "stamp_f", "stamp_b", "dist_f", "dist_b", "prev_f", "prev_b", "epoch", "route")

    def __init__(self, g: Graph) -> None:
        v = max(g.num_nodes, 1)
        self.prev = [-1] * v
        self.stamp_f = [0] * v
        self.stamp_b = [0] * v
        self.dist_f = [0] * v
        self.dist_b = [0] * v
        self.prev_f = [-1] * v
        self.prev_b = [-1] * v
        self.epoch = 0
        self.route: list[int] = []


def _sssp_core(g: Graph, prev: list[int], src: int) -> tuple[list[int], int]:
    inf = DIST_INF
    dist = [inf] * g.num_nodes
    dist[src] = 0
    prev[src] = -1

    shift = g.shift
    mask = g.mask
    fwd_adj = g.fwd_adj
    hpush = heapq.heappush
    hpop = heapq.heappop
    heap = [src]
    visited = 0

    while heap:
        top = hpop(heap)
        d = top >> shift
        u = top & mask
        if d > dist[u]:
            continue
        visited += 1
        for ew in fwd_adj[u]:
            to = ew & mask
            nd = d + (ew >> shift)
            if nd < dist[to]:
                dist[to] = nd
                prev[to] = u
                hpush(heap, (nd << shift) | to)
    return dist, visited


def _extract_sssp_route(ids: list[int], prev: list[int], src: int, dst: int) -> list[int]:
    out: list[int] = []
    append = out.append
    cur = dst
    while cur >= 0:
        append(ids[cur])
        if cur == src:
            break
        cur = prev[cur]
    out.reverse()
    return out


def query_sssp(g: Graph, sc: Scratch, src_id: int, dst_id: int) -> tuple[int, int, list[int]]:
    s = g.id2idx.get(src_id)
    t = g.id2idx.get(dst_id)
    if s is None or t is None:
        sc.route = []
        return -1, 0, sc.route
    dist, vis = _sssp_core(g, sc.prev, s)
    ans = dist[t]
    if ans == DIST_INF:
        sc.route = []
        return -1, vis, sc.route
    sc.route = _extract_sssp_route(g.idx2id, sc.prev, s, t)
    return ans, vis, sc.route


def run_sssp_batch(g: Graph, sc: Scratch) -> tuple[int, int, int]:
    v_cnt = g.num_nodes
    if v_cnt == 0:
        return 0, 0x811C9DC5, 0
    h = 0x811C9DC5
    total_vis = 0
    route_acc = 0
    prev = sc.prev
    ids = g.idx2id

    for q in range(SSSP_QUERIES):
        s = (q * 997 + 17) % v_cnt
        t = (q * 2027 + 521) % v_cnt
        dist, vis = _sssp_core(g, prev, s)
        d = dist[t]
        total_vis += vis
        h = fnv1a(h, vis)
        if d < DIST_INF:
            h = fnv1a(h, d)
            sc.route = _extract_sssp_route(ids, prev, s, t)
            route_acc += len(sc.route)
        else:
            h = fnv1a(h, 0xFFFFFFFF)
    return total_vis, h, route_acc


def _bidir_core(g: Graph, sc: Scratch, ep: int, s: int, t: int) -> tuple[int, int]:
    inf = DIST_INF
    shift = g.shift
    mask = g.mask
    fwd_adj = g.fwd_adj
    rev_adj = g.rev_adj
    stamp_f = sc.stamp_f
    stamp_b = sc.stamp_b
    dist_f = sc.dist_f
    dist_b = sc.dist_b
    prev_f = sc.prev_f
    prev_b = sc.prev_b

    stamp_f[s] = ep
    dist_f[s] = 0
    prev_f[s] = -1
    stamp_b[t] = ep
    dist_b[t] = 0
    prev_b[t] = -1

    hf = [s]
    hb = [t]
    hpush = heapq.heappush
    hpop = heapq.heappop

    mu = inf
    meet = -1

    while hf and hb:
        while hf and (hf[0] >> shift) > dist_f[hf[0] & mask]:
            hpop(hf)
        if not hf:
            break
        while hb and (hb[0] >> shift) > dist_b[hb[0] & mask]:
            hpop(hb)
        if not hb:
            break

        top_f = hf[0] >> shift
        top_b = hb[0] >> shift
        if top_f + top_b >= mu:
            break

        if top_f <= top_b:
            top = hpop(hf)
            d = top >> shift
            u = top & mask
            for ew in fwd_adj[u]:
                to = ew & mask
                nd = d + (ew >> shift)
                cur_f = dist_f[to] if stamp_f[to] == ep else inf
                if nd < cur_f:
                    stamp_f[to] = ep
                    dist_f[to] = nd
                    prev_f[to] = u
                    hpush(hf, (nd << shift) | to)
                    if stamp_b[to] == ep:
                        cand = nd + dist_b[to]
                        if cand < mu:
                            mu = cand
                            meet = to
        else:
            top = hpop(hb)
            d = top >> shift
            u = top & mask
            for ew in rev_adj[u]:
                frm = ew & mask
                nd = d + (ew >> shift)
                cur_b = dist_b[frm] if stamp_b[frm] == ep else inf
                if nd < cur_b:
                    stamp_b[frm] = ep
                    dist_b[frm] = nd
                    prev_b[frm] = u
                    hpush(hb, (nd << shift) | frm)
                    if stamp_f[frm] == ep:
                        cand = dist_f[frm] + nd
                        if cand < mu:
                            mu = cand
                            meet = frm

    return (-1, -1) if meet < 0 else (mu, meet)


def _stitch_bidir_route(ids: list[int], pf: list[int], pb: list[int], meet: int) -> list[int]:
    out: list[int] = []
    append = out.append
    cur = meet
    while cur >= 0:
        append(ids[cur])
        cur = pf[cur]
    out.reverse()
    cur = pb[meet]
    while cur >= 0:
        append(ids[cur])
        cur = pb[cur]
    return out


def query_bidir(g: Graph, sc: Scratch, src_id: int, dst_id: int) -> tuple[int, list[int]]:
    s = g.id2idx.get(src_id)
    t = g.id2idx.get(dst_id)
    if s is None or t is None:
        sc.route = []
        return -1, sc.route
    if s == t:
        sc.route = [src_id]
        return 0, sc.route
    sc.epoch += 1
    ans, meet = _bidir_core(g, sc, sc.epoch, s, t)
    if ans < 0:
        sc.route = []
        return -1, sc.route
    sc.route = _stitch_bidir_route(g.idx2id, sc.prev_f, sc.prev_b, meet)
    return ans, sc.route


def run_bidir_batch(g: Graph, sc: Scratch) -> tuple[int, int, int]:
    v_cnt = g.num_nodes
    if v_cnt == 0:
        return 0, 0x811C9DC5, 0
    h = 0x811C9DC5
    reachable = 0
    route_acc = 0
    ids = g.idx2id
    pf = sc.prev_f
    pb = sc.prev_b

    for q in range(BIDIR_QUERIES):
        s = (q * 613 + 7) % v_cnt
        t = (q * 1493 + 311) % v_cnt
        if s == t:
            sc.route = [ids[s]]
            reachable += 1
            route_acc += 1
            h = fnv1a(h, 0)
        else:
            sc.epoch += 1
            ans, meet = _bidir_core(g, sc, sc.epoch, s, t)
            if ans >= 0:
                reachable += 1
                h = fnv1a(h, ans)
                sc.route = _stitch_bidir_route(ids, pf, pb, meet)
                route_acc += len(sc.route)
            else:
                h = fnv1a(h, 0xFFFFFFFF)
    return reachable, h, route_acc
