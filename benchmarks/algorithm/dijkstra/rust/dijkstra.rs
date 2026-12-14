pub const DIST_INF: i32 = 0x7fff_ffff;
pub const SSSP_QUERIES: usize = 16;
pub const BIDIR_QUERIES: usize = 64;

#[derive(Clone, Copy)]
pub struct IdSlot {
    pub key: i32,
    pub val: i32,
}

pub struct Graph {
    pub num_nodes: usize,
    pub num_edges: usize,
    pub idx2id: Vec<i32>,
    id_slots: Vec<IdSlot>,
    id_mask: usize,
    id_shift: u32,
    pub fwd_head: Vec<u32>,
    pub fwd_edges: Vec<u64>,
    pub rev_head: Vec<u32>,
    pub rev_edges: Vec<u64>,
}

pub struct Scratch {
    pub dist: Vec<i32>,
    pub prev: Vec<i32>,
    pub state_f: Vec<u64>,
    pub state_b: Vec<u64>,
    pub prev_f: Vec<i32>,
    pub prev_b: Vec<i32>,
    pub epoch: u32,
    pub heap_a: Vec<u64>,
    pub heap_b: Vec<u64>,
    pub route: Vec<i32>,
}

#[inline(always)]
fn fnv1a(h: u32, val: u32) -> u32 {
    (h ^ val).wrapping_mul(16_777_619)
}

#[inline(always)]
fn pack_key(dist: i32, node: usize) -> u64 {
    ((dist as u32 as u64) << 32) | (node as u32 as u64)
}

#[inline(always)]
fn pack_edge(dst: usize, w: i32) -> u64 {
    ((w as u32 as u64) << 32) | (dst as u32 as u64)
}

#[cold]
fn grow_id_table(slots: &mut Vec<IdSlot>, mask: &mut usize, shift: &mut u32) {
    let next_log2 = (32 - *shift) + 1;
    let cap = 1usize << next_log2;
    let next_mask = cap - 1;
    let next_shift = 32 - next_log2;
    let mut next = vec![IdSlot { key: 0, val: -1 }; cap];
    for &s in slots.iter() {
        if s.val >= 0 {
            let mut pos = (((s.key as u32).wrapping_mul(0x9E37_79B9) >> next_shift) as usize) & next_mask;
            while next[pos & next_mask].val >= 0 {
                pos = (pos + 1) & next_mask;
            }
            next[pos & next_mask] = s;
        }
    }
    *slots = next;
    *mask = next_mask;
    *shift = next_shift;
}

#[inline(always)]
fn intern_node(slots: &mut [IdSlot], mask: usize, shift: u32, key: i32, next_id: i32) -> (usize, bool) {
    let mut pos = (((key as u32).wrapping_mul(0x9E37_79B9) >> shift) as usize) & mask;
    loop {
        let s = slots[pos & mask];
        if s.val < 0 {
            slots[pos & mask] = IdSlot { key, val: next_id };
            return (next_id as usize, true);
        }
        if s.key == key {
            return (s.val as usize, false);
        }
        pos = (pos + 1) & mask;
    }
}

impl Graph {
    pub fn build(csv: &[u8]) -> Self {
        let len = csv.len();
        let est_edges = if len > 64 { (len - 46) / 32 + 32 } else { 32 };
        let mut log2 = 6u32;
        while (1usize << log2) < est_edges * 2 {
            log2 += 1;
        }
        let init_cap = 1usize << log2;
        let mut id_slots = vec![IdSlot { key: 0, val: -1 }; init_cap];
        let mut id_mask = init_cap - 1;
        let mut id_shift = 32 - log2;

        let mut idx2id = Vec::with_capacity(est_edges);
        let mut fwd_deg: Vec<u32> = Vec::with_capacity(est_edges);
        let mut rev_deg: Vec<u32> = Vec::with_capacity(est_edges);
        let mut raw_uv: Vec<u64> = Vec::with_capacity(est_edges);
        let mut raw_w: Vec<i32> = Vec::with_capacity(est_edges);

        let mut p = 0usize;
        while p < len && csv[p] != b'\n' {
            p += 1;
        }
        p += 1;

        while p < len {
            while p < len && csv[p] <= 32 {
                p += 1;
            }
            if p >= len {
                break;
            }
            while csv[p] != b',' { p += 1; }
            p += 1;
            while csv[p] != b',' { p += 1; }
            p += 1;
            let mut s_id: i32 = 0;
            while csv[p] != b',' {
                s_id = s_id * 10 + i32::from(csv[p] - b'0');
                p += 1;
            }
            p += 1;
            let mut e_id: i32 = 0;
            while csv[p] != b',' {
                e_id = e_id * 10 + i32::from(csv[p] - b'0');
                p += 1;
            }
            p += 1;
            while csv[p] != b',' { p += 1; }
            p += 1;

            let mut w: i32 = 0;
            let mut place: i32 = 2;
            while p < len {
                let b = csv[p];
                if b <= 32 {
                    break;
                }
                p += 1;
                if b == b'.' {
                    while p < len && csv[p] > 32 {
                        if place > 0 {
                            w = w * 10 + i32::from(csv[p] - b'0');
                            place -= 1;
                        }
                        p += 1;
                    }
                    break;
                }
                w = w * 10 + i32::from(b - b'0');
            }
            if place == 2 {
                w *= 100;
            } else if place == 1 {
                w *= 10;
            }

            if (idx2id.len() + 2) * 2 >= id_slots.len() {
                grow_id_table(&mut id_slots, &mut id_mask, &mut id_shift);
            }
            let (u, ins_u) = intern_node(&mut id_slots, id_mask, id_shift, s_id, idx2id.len() as i32);
            if ins_u {
                idx2id.push(s_id);
                fwd_deg.push(0);
                rev_deg.push(0);
            }
            let (v, ins_v) = intern_node(&mut id_slots, id_mask, id_shift, e_id, idx2id.len() as i32);
            if ins_v {
                idx2id.push(e_id);
                fwd_deg.push(0);
                rev_deg.push(0);
            }
            fwd_deg[u] += 1;
            rev_deg[v] += 1;
            raw_uv.push(((u as u64) << 32) | (v as u64));
            raw_w.push(w);
        }

        let v_cnt = idx2id.len();
        let e_cnt = raw_uv.len();
        let mut fwd_head = vec![0u32; v_cnt + 1];
        let mut rev_head = vec![0u32; v_cnt + 1];
        let mut f_off = 0u32;
        let mut r_off = 0u32;
        for i in 0..v_cnt {
            fwd_head[i] = f_off;
            f_off += fwd_deg[i];
            rev_head[i] = r_off;
            r_off += rev_deg[i];
        }
        fwd_head[v_cnt] = f_off;
        rev_head[v_cnt] = r_off;

        let mut f_cur = fwd_head.clone();
        let mut r_cur = rev_head.clone();
        let mut fwd_edges = vec![0u64; e_cnt];
        let mut rev_edges = vec![0u64; e_cnt];

        for i in 0..e_cnt {
            let uv = raw_uv[i];
            let wt = raw_w[i];
            let u = (uv >> 32) as usize;
            let v = (uv & 0xffff_ffff) as usize;
            let fp = f_cur[u] as usize;
            f_cur[u] += 1;
            fwd_edges[fp] = pack_edge(v, wt);
            let rp = r_cur[v] as usize;
            r_cur[v] += 1;
            rev_edges[rp] = pack_edge(u, wt);
        }

        Self {
            num_nodes: v_cnt,
            num_edges: e_cnt,
            idx2id,
            id_slots,
            id_mask,
            id_shift,
            fwd_head,
            fwd_edges,
            rev_head,
            rev_edges,
        }
    }

    #[inline(always)]
    pub fn find_node(&self, key: i32) -> Option<usize> {
        if self.num_nodes == 0 {
            return None;
        }
        let slots = self.id_slots.as_slice();
        let mask = self.id_mask;
        let mut pos = (((key as u32).wrapping_mul(0x9E37_79B9) >> self.id_shift) as usize) & mask;
        loop {
            let s = slots[pos & mask];
            if s.val < 0 {
                return None;
            }
            if s.key == key {
                return Some(s.val as usize);
            }
            pos = (pos + 1) & mask;
        }
    }

    pub fn checksum(&self) -> u32 {
        let mut h = 0x811c_9dc5u32;
        h = fnv1a(h, self.num_nodes as u32);
        h = fnv1a(h, self.num_edges as u32);
        for u in 0..self.num_nodes {
            let beg = self.fwd_head[u] as usize;
            let fin = self.fwd_head[u + 1] as usize;
            let mut w_sum = 0u32;
            for &e in &self.fwd_edges[beg..fin] {
                w_sum = w_sum.wrapping_add((e >> 32) as u32);
            }
            h = fnv1a(h, self.idx2id[u] as u32);
            h = fnv1a(h, (fin - beg) as u32);
            h = fnv1a(h, w_sum);
        }
        h
    }
}

impl Scratch {
    pub fn new(g: &Graph) -> Self {
        let v = g.num_nodes.max(1);
        let hcap = (g.num_edges + 16).max(64);
        Self {
            dist: vec![0; v],
            prev: vec![0; v],
            state_f: vec![0; v],
            state_b: vec![0; v],
            prev_f: vec![0; v],
            prev_b: vec![0; v],
            epoch: 0,
            heap_a: vec![0; hcap],
            heap_b: vec![0; hcap],
            route: vec![0; v],
        }
    }
}

#[inline(always)]
fn sift_up(data: &mut [u64], mut i: usize, key: u64) {
    while i > 0 {
        let p = (i - 1) >> 2;
        let pv = data[p];
        if key >= pv {
            break;
        }
        data[i] = pv;
        i = p;
    }
    data[i] = key;
}

#[inline(always)]
fn sift_down(data: &mut [u64], new_len: usize) -> u64 {
    let top = data[0];
    if new_len > 0 {
        let moved = data[new_len];
        let mut i = 0usize;
        while (i << 2) + 4 <= new_len {
            let c0 = (i << 2) + 1;
            let ch = &data[c0..c0 + 4];
            let (m01_v, m01_i) = if ch[1] < ch[0] { (ch[1], c0 + 1) } else { (ch[0], c0) };
            let (m23_v, m23_i) = if ch[3] < ch[2] { (ch[3], c0 + 3) } else { (ch[2], c0 + 2) };
            let (best_v, best_i) = if m23_v < m01_v { (m23_v, m23_i) } else { (m01_v, m01_i) };
            if moved <= best_v {
                data[i] = moved;
                return top;
            }
            data[i] = best_v;
            i = best_i;
        }
        let c0 = (i << 2) + 1;
        if c0 < new_len {
            let mut best_i = c0;
            let mut best_v = data[c0];
            for (off, &cv) in data[c0 + 1..new_len].iter().enumerate() {
                if cv < best_v {
                    best_v = cv;
                    best_i = c0 + 1 + off;
                }
            }
            if moved > best_v {
                data[i] = best_v;
                i = best_i;
            }
        }
        data[i] = moved;
    }
    top
}

fn sssp_core(head: &[u32], edges: &[u64], dist: &mut [i32], prev: &mut [i32], heap: &mut [u64], src: usize) -> i32 {
    dist.fill(DIST_INF);
    dist[src] = 0;
    prev[src] = -1;
    heap[0] = pack_key(0, src);
    let mut hlen = 1usize;
    let mut visited = 0i32;

    while hlen > 0 {
        hlen -= 1;
        let top = sift_down(heap, hlen);
        let d = (top >> 32) as i32;
        let u = (top & 0xffff_ffff) as usize;
        if d > dist[u] {
            continue;
        }
        visited += 1;
        let beg = head[u] as usize;
        let fin = head[u + 1] as usize;
        for &e in &edges[beg..fin] {
            let to = (e & 0xffff_ffff) as usize;
            let nd = d + (e >> 32) as i32;
            if nd < dist[to] {
                dist[to] = nd;
                prev[to] = u as i32;
                sift_up(heap, hlen, pack_key(nd, to));
                hlen += 1;
            }
        }
    }
    visited
}

fn extract_sssp_route(ids: &[i32], prev: &[i32], src: usize, dst: usize, out_route: &mut [i32]) -> usize {
    let mut len = 0usize;
    let mut cur = dst as i32;
    while cur >= 0 {
        let cu = cur as usize;
        out_route[len] = ids[cu];
        len += 1;
        if cu == src {
            break;
        }
        cur = prev[cu];
    }
    out_route[..len].reverse();
    len
}

pub fn query_sssp(g: &Graph, sc: &mut Scratch, src_id: i32, dst_id: i32) -> (i32, i32, usize) {
    let (Some(s), Some(t)) = (g.find_node(src_id), g.find_node(dst_id)) else {
        return (-1, 0, 0);
    };
    let vis = sssp_core(&g.fwd_head, &g.fwd_edges, &mut sc.dist[..g.num_nodes], &mut sc.prev[..g.num_nodes], &mut sc.heap_a, s);
    let ans = sc.dist[t];
    if ans == DIST_INF {
        return (-1, vis, 0);
    }
    let rlen = extract_sssp_route(&g.idx2id, &sc.prev, s, t, &mut sc.route);
    (ans, vis, rlen)
}

pub fn run_sssp_batch(g: &Graph, sc: &mut Scratch) -> (i64, u32, usize) {
    let v_cnt = g.num_nodes;
    if v_cnt == 0 {
        return (0, 0x811c_9dc5, 0);
    }
    let mut h = 0x811c_9dc5u32;
    let mut total_vis = 0i64;
    let mut route_acc = 0usize;

    for q in 0..SSSP_QUERIES {
        let s = (q * 997 + 17) % v_cnt;
        let t = (q * 2027 + 521) % v_cnt;
        let vis = sssp_core(&g.fwd_head, &g.fwd_edges, &mut sc.dist[..v_cnt], &mut sc.prev[..v_cnt], &mut sc.heap_a, s);
        let d = sc.dist[t];
        total_vis += i64::from(vis);
        h = fnv1a(h, vis as u32);
        if d < DIST_INF {
            h = fnv1a(h, d as u32);
            route_acc += extract_sssp_route(&g.idx2id, &sc.prev, s, t, &mut sc.route);
        } else {
            h = fnv1a(h, 0xffff_ffff);
        }
    }
    (total_vis, h, route_acc)
}

fn bidir_core(
    g: &Graph,
    st_f: &mut [u64],
    st_b: &mut [u64],
    pf: &mut [i32],
    pb: &mut [i32],
    hf: &mut [u64],
    hb: &mut [u64],
    ep: u32,
    s: usize,
    t: usize,
) -> (i32, i32) {
    let ep64 = (ep as u64) << 32;
    st_f[s] = ep64;
    pf[s] = -1;
    st_b[t] = ep64;
    pb[t] = -1;

    hf[0] = pack_key(0, s);
    hb[0] = pack_key(0, t);
    let mut len_f = 1usize;
    let mut len_b = 1usize;

    let f_head = g.fwd_head.as_slice();
    let f_edges = g.fwd_edges.as_slice();
    let r_head = g.rev_head.as_slice();
    let r_edges = g.rev_edges.as_slice();

    let mut mu = i64::from(DIST_INF);
    let mut meet = -1i32;

    while len_f > 0 && len_b > 0 {
        while len_f > 0 {
            let top = hf[0];
            if (top >> 32) as i32 <= (st_f[(top & 0xffff_ffff) as usize] & 0xffff_ffff) as i32 {
                break;
            }
            len_f -= 1;
            let _ = sift_down(hf, len_f);
        }
        if len_f == 0 {
            break;
        }
        while len_b > 0 {
            let top = hb[0];
            if (top >> 32) as i32 <= (st_b[(top & 0xffff_ffff) as usize] & 0xffff_ffff) as i32 {
                break;
            }
            len_b -= 1;
            let _ = sift_down(hb, len_b);
        }
        if len_b == 0 {
            break;
        }

        let top_f = (hf[0] >> 32) as i64;
        let top_b = (hb[0] >> 32) as i64;
        if top_f + top_b >= mu {
            break;
        }

        if top_f <= top_b {
            len_f -= 1;
            let top = sift_down(hf, len_f);
            let d = (top >> 32) as i32;
            let u = (top & 0xffff_ffff) as usize;
            let beg = f_head[u] as usize;
            let fin = f_head[u + 1] as usize;
            for &e in &f_edges[beg..fin] {
                let to = (e & 0xffff_ffff) as usize;
                let nd = d + (e >> 32) as i32;
                let raw_f = st_f[to];
                let cur_f = if (raw_f & 0xffff_ffff_0000_0000) == ep64 { (raw_f & 0xffff_ffff) as i32 } else { DIST_INF };
                if nd < cur_f {
                    st_f[to] = ep64 | (nd as u32 as u64);
                    pf[to] = u as i32;
                    sift_up(hf, len_f, pack_key(nd, to));
                    len_f += 1;
                    let raw_b = st_b[to];
                    if (raw_b & 0xffff_ffff_0000_0000) == ep64 {
                        let cand = i64::from(nd) + (raw_b & 0xffff_ffff) as i64;
                        if cand < mu {
                            mu = cand;
                            meet = to as i32;
                        }
                    }
                }
            }
        } else {
            len_b -= 1;
            let top = sift_down(hb, len_b);
            let d = (top >> 32) as i32;
            let u = (top & 0xffff_ffff) as usize;
            let beg = r_head[u] as usize;
            let fin = r_head[u + 1] as usize;
            for &e in &r_edges[beg..fin] {
                let frm = (e & 0xffff_ffff) as usize;
                let nd = d + (e >> 32) as i32;
                let raw_b = st_b[frm];
                let cur_b = if (raw_b & 0xffff_ffff_0000_0000) == ep64 { (raw_b & 0xffff_ffff) as i32 } else { DIST_INF };
                if nd < cur_b {
                    st_b[frm] = ep64 | (nd as u32 as u64);
                    pb[frm] = u as i32;
                    sift_up(hb, len_b, pack_key(nd, frm));
                    len_b += 1;
                    let raw_f = st_f[frm];
                    if (raw_f & 0xffff_ffff_0000_0000) == ep64 {
                        let cand = (raw_f & 0xffff_ffff) as i64 + i64::from(nd);
                        if cand < mu {
                            mu = cand;
                            meet = frm as i32;
                        }
                    }
                }
            }
        }
    }

    if meet < 0 { (-1, -1) } else { (mu as i32, meet) }
}

fn stitch_bidir_route(ids: &[i32], pf: &[i32], pb: &[i32], meet: usize, out_route: &mut [i32]) -> usize {
    let mut len = 0usize;
    let mut cur = meet as i32;
    while cur >= 0 {
        out_route[len] = ids[cur as usize];
        len += 1;
        cur = pf[cur as usize];
    }
    out_route[..len].reverse();
    cur = pb[meet];
    while cur >= 0 {
        out_route[len] = ids[cur as usize];
        len += 1;
        cur = pb[cur as usize];
    }
    len
}

#[inline(always)]
fn bump_epoch(sc: &mut Scratch) -> u32 {
    sc.epoch = sc.epoch.wrapping_add(1);
    if sc.epoch == 0 {
        sc.state_f.fill(0);
        sc.state_b.fill(0);
        sc.epoch = 1;
    }
    sc.epoch
}

pub fn query_bidir(g: &Graph, sc: &mut Scratch, src_id: i32, dst_id: i32) -> (i32, usize) {
    let (Some(s), Some(t)) = (g.find_node(src_id), g.find_node(dst_id)) else {
        return (-1, 0);
    };
    if s == t {
        sc.route[0] = src_id;
        return (0, 1);
    }
    let ep = bump_epoch(sc);
    let (ans, meet) = bidir_core(g, &mut sc.state_f, &mut sc.state_b, &mut sc.prev_f, &mut sc.prev_b, &mut sc.heap_a, &mut sc.heap_b, ep, s, t);
    let rlen = if ans >= 0 { stitch_bidir_route(&g.idx2id, &sc.prev_f, &sc.prev_b, meet as usize, &mut sc.route) } else { 0 };
    (ans, rlen)
}

pub fn run_bidir_batch(g: &Graph, sc: &mut Scratch) -> (i64, u32, usize) {
    let v_cnt = g.num_nodes;
    if v_cnt == 0 {
        return (0, 0x811c_9dc5, 0);
    }
    let mut h = 0x811c_9dc5u32;
    let mut reachable = 0i64;
    let mut route_acc = 0usize;

    for q in 0..BIDIR_QUERIES {
        let s = (q * 613 + 7) % v_cnt;
        let t = (q * 1493 + 311) % v_cnt;
        if s == t {
            sc.route[0] = g.idx2id[s];
            reachable += 1;
            route_acc += 1;
            h = fnv1a(h, 0);
        } else {
            let ep = bump_epoch(sc);
            let (ans, meet) = bidir_core(g, &mut sc.state_f, &mut sc.state_b, &mut sc.prev_f, &mut sc.prev_b, &mut sc.heap_a, &mut sc.heap_b, ep, s, t);
            if ans >= 0 {
                reachable += 1;
                h = fnv1a(h, ans as u32);
                route_acc += stitch_bidir_route(&g.idx2id, &sc.prev_f, &sc.prev_b, meet as usize, &mut sc.route);
            } else {
                h = fnv1a(h, 0xffff_ffff);
            }
        }
    }
    (reachable, h, route_acc)
}
