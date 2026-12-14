using System.Runtime.CompilerServices;

namespace DijkstraBench;

public struct IdSlot
{
    public int Key;
    public int Val;
}

public sealed class Graph
{
    public const int DistInf = 0x7fffffff;
    public const int SsspQueries = 16;
    public const int BidirQueries = 64;

    public int NumNodes;
    public int NumEdges;
    public int[] Idx2Id = [];
    public IdSlot[] IdSlots = [];
    public int IdMask;
    public int IdShift;
    public int[] FwdHead = [];
    public ulong[] FwdEdges = [];
    public int[] RevHead = [];
    public ulong[] RevEdges = [];

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static uint Fnv1a(uint h, uint v) => (h ^ v) * 16777619u;

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static ulong PackKey(int dist, int node) => ((ulong)(uint)dist << 32) | (uint)node;

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static ulong PackEdge(int dst, int w) => ((ulong)(uint)w << 32) | (uint)dst;

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static int ParseDist100(ReadOnlySpan<byte> b)
    {
        int res = 0, place = 2, i = 0, n = b.Length;
        while (i < n)
        {
            byte c = b[i++];
            if (c == (byte)'.') break;
            res = res * 10 + (c - '0');
        }
        while (i < n && place > 0)
        {
            res = res * 10 + (b[i++] - '0');
            place--;
        }
        while (place-- > 0) res *= 10;
        return res;
    }

    private static void GrowIdTable(ref IdSlot[] slots, ref int mask, ref int shift)
    {
        int nextLog2 = (32 - shift) + 1;
        int cap = 1 << nextLog2;
        int nextMask = cap - 1;
        int nextShift = 32 - nextLog2;
        var next = new IdSlot[cap];
        for (int i = 0; i < cap; i++) next[i].Val = -1;
        foreach (var s in slots)
        {
            if (s.Val >= 0)
            {
                int pos = (int)(((uint)s.Key * 0x9E3779B9u) >> nextShift) & nextMask;
                while (next[pos].Val >= 0) pos = (pos + 1) & nextMask;
                next[pos] = s;
            }
        }
        slots = next;
        mask = nextMask;
        shift = nextShift;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static int InternNode(IdSlot[] slots, int mask, int shift, int key, int nextId, out bool inserted)
    {
        int pos = (int)(((uint)key * 0x9E3779B9u) >> shift) & mask;
        while (true)
        {
            ref IdSlot s = ref slots[pos & mask];
            if (s.Val < 0)
            {
                s.Key = key;
                s.Val = nextId;
                inserted = true;
                return nextId;
            }
            if (s.Key == key)
            {
                inserted = false;
                return s.Val;
            }
            pos = (pos + 1) & mask;
        }
    }

    [MethodImpl(MethodImplOptions.AggressiveOptimization)]
    public static Graph Build(ReadOnlySpan<byte> csv)
    {
        int len = csv.Length;
        int estEdges = len > 64 ? (len - 46) / 32 + 32 : 32;
        int log2 = 6;
        while ((1 << log2) < estEdges * 2) log2++;
        int initCap = 1 << log2;
        var idSlots = new IdSlot[initCap];
        for (int i = 0; i < initCap; i++) idSlots[i].Val = -1;
        int idMask = initCap - 1;
        int idShift = 32 - log2;

        var idx2id = new int[estEdges];
        var fwdDeg = new int[estEdges];
        var revDeg = new int[estEdges];
        var rawUv = new ulong[estEdges];
        var rawW = new int[estEdges];
        int numNodes = 0, numEdges = 0;

        int nl0 = csv.IndexOf((byte)'\n');
        int p = nl0 >= 0 ? nl0 + 1 : len;

        while (p < len)
        {
            var rem = csv.Slice(p);
            int nl = rem.IndexOf((byte)'\n');
            ReadOnlySpan<byte> line;
            if (nl >= 0)
            {
                line = rem.Slice(0, nl);
                p += nl + 1;
            }
            else
            {
                line = rem;
                p = len;
            }
            while (line.Length > 0 && line[line.Length - 1] <= 32)
                line = line.Slice(0, line.Length - 1);
            if (line.Length == 0) continue;

            int c = 0;
            while (line[c] != (byte)',') c++;
            c++;
            while (line[c] != (byte)',') c++;
            c++;
            int sId = 0;
            while (line[c] != (byte)',') sId = sId * 10 + (line[c++] - '0');
            c++;
            int eId = 0;
            while (line[c] != (byte)',') eId = eId * 10 + (line[c++] - '0');
            c++;
            while (line[c] != (byte)',') c++;
            c++;
            int w = ParseDist100(line.Slice(c));

            if ((numNodes + 2) * 2 >= idSlots.Length)
                GrowIdTable(ref idSlots, ref idMask, ref idShift);
            if (numNodes + 2 >= idx2id.Length)
            {
                int nc = idx2id.Length * 2;
                Array.Resize(ref idx2id, nc);
                Array.Resize(ref fwdDeg, nc);
                Array.Resize(ref revDeg, nc);
            }
            int u = InternNode(idSlots, idMask, idShift, sId, numNodes, out bool insU);
            if (insU) idx2id[numNodes++] = sId;
            int v = InternNode(idSlots, idMask, idShift, eId, numNodes, out bool insV);
            if (insV) idx2id[numNodes++] = eId;

            fwdDeg[u]++;
            revDeg[v]++;
            if (numEdges >= rawUv.Length)
            {
                int ec = rawUv.Length * 2;
                Array.Resize(ref rawUv, ec);
                Array.Resize(ref rawW, ec);
            }
            rawUv[numEdges] = ((ulong)(uint)u << 32) | (uint)v;
            rawW[numEdges] = w;
            numEdges++;
        }

        var fwdHead = new int[numNodes + 1];
        var revHead = new int[numNodes + 1];
        var fCur = new int[numNodes + 1];
        var rCur = new int[numNodes + 1];
        int fOff = 0, rOff = 0;
        for (int i = 0; i < numNodes; i++)
        {
            fwdHead[i] = fCur[i] = fOff;
            fOff += fwdDeg[i];
            revHead[i] = rCur[i] = rOff;
            rOff += revDeg[i];
        }
        fwdHead[numNodes] = fOff;
        revHead[numNodes] = rOff;

        var fwdEdges = new ulong[numEdges];
        var revEdges = new ulong[numEdges];
        for (int i = 0; i < numEdges; i++)
        {
            ulong uv = rawUv[i];
            int wt = rawW[i];
            int u = (int)(uv >> 32);
            int v = (int)(uint)uv;
            fwdEdges[fCur[u]++] = PackEdge(v, wt);
            revEdges[rCur[v]++] = PackEdge(u, wt);
        }

        if (idx2id.Length != numNodes) Array.Resize(ref idx2id, numNodes);
        return new Graph
        {
            NumNodes = numNodes,
            NumEdges = numEdges,
            Idx2Id = idx2id,
            IdSlots = idSlots,
            IdMask = idMask,
            IdShift = idShift,
            FwdHead = fwdHead,
            FwdEdges = fwdEdges,
            RevHead = revHead,
            RevEdges = revEdges
        };
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    public int FindNode(int key)
    {
        if (NumNodes == 0) return -1;
        var slots = IdSlots;
        int mask = IdMask;
        int pos = (int)(((uint)key * 0x9E3779B9u) >> IdShift) & mask;
        while (true)
        {
            IdSlot s = slots[pos & mask];
            if (s.Val < 0) return -1;
            if (s.Key == key) return s.Val;
            pos = (pos + 1) & mask;
        }
    }

    public uint Checksum()
    {
        uint h = 0x811c9dc5u;
        h = Fnv1a(h, (uint)NumNodes);
        h = Fnv1a(h, (uint)NumEdges);
        for (int u = 0; u < NumNodes; u++)
        {
            int beg = FwdHead[u], fin = FwdHead[u + 1];
            uint wSum = 0;
            for (int e = beg; e < fin; e++) wSum += (uint)(FwdEdges[e] >> 32);
            h = Fnv1a(h, (uint)Idx2Id[u]);
            h = Fnv1a(h, (uint)(fin - beg));
            h = Fnv1a(h, wSum);
        }
        return h;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static void SiftUp(ulong[] data, int i, ulong key)
    {
        while (i > 0)
        {
            int p = (i - 1) >> 2;
            ulong pv = data[p];
            if (key >= pv) break;
            data[i] = pv;
            i = p;
        }
        data[i] = key;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static ulong SiftDown(ulong[] data, int newLen)
    {
        ulong top = data[0];
        if (newLen > 0)
        {
            ulong moved = data[newLen];
            int i = 0;
            while ((i << 2) + 4 <= newLen)
            {
                int c0 = (i << 2) + 1;
                ReadOnlySpan<ulong> ch = data.AsSpan(c0, 4);
                ulong v0 = ch[0], v1 = ch[1], v2 = ch[2], v3 = ch[3];
                ulong m01V = v1 < v0 ? v1 : v0;
                int m01I = v1 < v0 ? c0 + 1 : c0;
                ulong m23V = v3 < v2 ? v3 : v2;
                int m23I = v3 < v2 ? c0 + 3 : c0 + 2;
                ulong bestV = m23V < m01V ? m23V : m01V;
                int bestI = m23V < m01V ? m23I : m01I;
                if (moved <= bestV)
                {
                    data[i] = moved;
                    return top;
                }
                data[i] = bestV;
                i = bestI;
            }
            int rem0 = (i << 2) + 1;
            if (rem0 < newLen)
            {
                int bestI = rem0;
                ulong bestV = data[rem0];
                for (int c = rem0 + 1; c < newLen; c++)
                {
                    if (data[c] < bestV)
                    {
                        bestV = data[c];
                        bestI = c;
                    }
                }
                if (moved > bestV)
                {
                    data[i] = bestV;
                    i = bestI;
                }
            }
            data[i] = moved;
        }
        return top;
    }

    [MethodImpl(MethodImplOptions.AggressiveOptimization)]
    private static int SsspCore(int[] head, ulong[] edges, int[] dist, int[] prev, ulong[] heap, int numNodes, int src)
    {
        dist.AsSpan(0, numNodes).Fill(DistInf);
        dist[src] = 0;
        prev[src] = -1;
        heap[0] = PackKey(0, src);
        int hlen = 1, visited = 0;

        while (hlen > 0)
        {
            ulong top = SiftDown(heap, --hlen);
            int d = (int)(top >> 32);
            int u = (int)(uint)top;
            if (d > dist[u]) continue;
            visited++;
            int beg = head[u], fin = head[u + 1];
            for (int idx = beg; idx < fin; idx++)
            {
                ulong e = edges[idx];
                int to = (int)(uint)e;
                int nd = d + (int)(e >> 32);
                if (nd < dist[to])
                {
                    dist[to] = nd;
                    prev[to] = u;
                    SiftUp(heap, hlen++, PackKey(nd, to));
                }
            }
        }
        return visited;
    }

    private static int ExtractSsspRoute(int[] ids, int[] prev, int src, int dst, int[] outRoute)
    {
        int n = 0;
        for (int cur = dst; cur >= 0; cur = prev[cur])
        {
            outRoute[n++] = ids[cur];
            if (cur == src) break;
        }
        outRoute.AsSpan(0, n).Reverse();
        return n;
    }

    public static (int Dist, int Visited, int RouteLen) QuerySssp(Graph g, Scratch sc, int srcId, int dstId)
    {
        int s = g.FindNode(srcId);
        int t = g.FindNode(dstId);
        if (s < 0 || t < 0) return (-1, 0, 0);
        int vis = SsspCore(g.FwdHead, g.FwdEdges, sc.Dist, sc.Prev, sc.HeapA, g.NumNodes, s);
        int ans = sc.Dist[t];
        if (ans == DistInf) return (-1, vis, 0);
        return (ans, vis, ExtractSsspRoute(g.Idx2Id, sc.Prev, s, t, sc.Route));
    }

    public static (long Primary, uint Checksum, int RouteAcc) RunSsspBatch(Graph g, Scratch sc)
    {
        int vCnt = g.NumNodes;
        if (vCnt == 0) return (0, 0x811c9dc5u, 0);
        uint h = 0x811c9dc5u;
        long totalVis = 0;
        int routeAcc = 0;

        for (int q = 0; q < SsspQueries; q++)
        {
            int s = (q * 997 + 17) % vCnt;
            int t = (q * 2027 + 521) % vCnt;
            int vis = SsspCore(g.FwdHead, g.FwdEdges, sc.Dist, sc.Prev, sc.HeapA, vCnt, s);
            int d = sc.Dist[t];
            totalVis += vis;
            h = Fnv1a(h, (uint)vis);
            if (d < DistInf)
            {
                h = Fnv1a(h, (uint)d);
                routeAcc += ExtractSsspRoute(g.Idx2Id, sc.Prev, s, t, sc.Route);
            }
            else
            {
                h = Fnv1a(h, 0xffffffffu);
            }
        }
        return (totalVis, h, routeAcc);
    }

    [MethodImpl(MethodImplOptions.AggressiveOptimization)]
    private static (int Dist, int Meet) BidirCore(Graph g, ulong[] stF, ulong[] stB, int[] pf, int[] pb, ulong[] hf, ulong[] hb, uint ep, int s, int t)
    {
        ulong ep64 = (ulong)ep << 32;
        stF[s] = ep64;
        pf[s] = -1;
        stB[t] = ep64;
        pb[t] = -1;

        hf[0] = PackKey(0, s);
        hb[0] = PackKey(0, t);
        int lenF = 1, lenB = 1;

        var fHead = g.FwdHead;
        var fEdges = g.FwdEdges;
        var rHead = g.RevHead;
        var rEdges = g.RevEdges;

        long mu = DistInf;
        int meet = -1;

        while (lenF > 0 && lenB > 0)
        {
            while (lenF > 0)
            {
                ulong top = hf[0];
                if ((uint)(top >> 32) <= (uint)stF[(int)(uint)top]) break;
                SiftDown(hf, --lenF);
            }
            if (lenF == 0) break;

            while (lenB > 0)
            {
                ulong top = hb[0];
                if ((uint)(top >> 32) <= (uint)stB[(int)(uint)top]) break;
                SiftDown(hb, --lenB);
            }
            if (lenB == 0) break;

            long topF = (long)(hf[0] >> 32);
            long topB = (long)(hb[0] >> 32);
            if (topF + topB >= mu) break;

            if (topF <= topB)
            {
                ulong top = SiftDown(hf, --lenF);
                int d = (int)(top >> 32);
                int u = (int)(uint)top;
                int beg = fHead[u], fin = fHead[u + 1];
                for (int idx = beg; idx < fin; idx++)
                {
                    ulong e = fEdges[idx];
                    int to = (int)(uint)e;
                    int nd = d + (int)(e >> 32);
                    ulong rawF = stF[to];
                    int curF = (rawF & 0xffffffff00000000UL) == ep64 ? (int)(uint)rawF : DistInf;
                    if (nd < curF)
                    {
                        stF[to] = ep64 | (uint)nd;
                        pf[to] = u;
                        SiftUp(hf, lenF++, PackKey(nd, to));
                        ulong rawB = stB[to];
                        if ((rawB & 0xffffffff00000000UL) == ep64)
                        {
                            long cand = (long)nd + (uint)rawB;
                            if (cand < mu) { mu = cand; meet = to; }
                        }
                    }
                }
            }
            else
            {
                ulong top = SiftDown(hb, --lenB);
                int d = (int)(top >> 32);
                int u = (int)(uint)top;
                int beg = rHead[u], fin = rHead[u + 1];
                for (int idx = beg; idx < fin; idx++)
                {
                    ulong e = rEdges[idx];
                    int frm = (int)(uint)e;
                    int nd = d + (int)(e >> 32);
                    ulong rawB = stB[frm];
                    int curB = (rawB & 0xffffffff00000000UL) == ep64 ? (int)(uint)rawB : DistInf;
                    if (nd < curB)
                    {
                        stB[frm] = ep64 | (uint)nd;
                        pb[frm] = u;
                        SiftUp(hb, lenB++, PackKey(nd, frm));
                        ulong rawF = stF[frm];
                        if ((rawF & 0xffffffff00000000UL) == ep64)
                        {
                            long cand = (long)(uint)rawF + nd;
                            if (cand < mu) { mu = cand; meet = frm; }
                        }
                    }
                }
            }
        }
        return meet < 0 ? (-1, -1) : ((int)mu, meet);
    }

    private static int StitchBidirRoute(int[] ids, int[] pf, int[] pb, int meet, int[] outRoute)
    {
        int n = 0;
        for (int cur = meet; cur >= 0; cur = pf[cur]) outRoute[n++] = ids[cur];
        outRoute.AsSpan(0, n).Reverse();
        for (int cur = pb[meet]; cur >= 0; cur = pb[cur]) outRoute[n++] = ids[cur];
        return n;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static uint BumpEpoch(Scratch sc)
    {
        uint ep = ++sc.Epoch;
        if (ep == 0)
        {
            Array.Clear(sc.StateF);
            Array.Clear(sc.StateB);
            sc.Epoch = 1;
            ep = 1;
        }
        return ep;
    }

    public static (int Dist, int RouteLen) QueryBidir(Graph g, Scratch sc, int srcId, int dstId)
    {
        int s = g.FindNode(srcId);
        int t = g.FindNode(dstId);
        if (s < 0 || t < 0) return (-1, 0);
        if (s == t)
        {
            sc.Route[0] = srcId;
            return (0, 1);
        }
        uint ep = BumpEpoch(sc);
        var (ans, meet) = BidirCore(g, sc.StateF, sc.StateB, sc.PrevF, sc.PrevB, sc.HeapA, sc.HeapB, ep, s, t);
        return ans >= 0 ? (ans, StitchBidirRoute(g.Idx2Id, sc.PrevF, sc.PrevB, meet, sc.Route)) : (-1, 0);
    }

    public static (long Primary, uint Checksum, int RouteAcc) RunBidirBatch(Graph g, Scratch sc)
    {
        int vCnt = g.NumNodes;
        if (vCnt == 0) return (0, 0x811c9dc5u, 0);
        uint h = 0x811c9dc5u;
        long reachable = 0;
        int routeAcc = 0;

        for (int q = 0; q < BidirQueries; q++)
        {
            int s = (q * 613 + 7) % vCnt;
            int t = (q * 1493 + 311) % vCnt;
            if (s == t)
            {
                sc.Route[0] = g.Idx2Id[s];
                reachable++;
                routeAcc++;
                h = Fnv1a(h, 0u);
            }
            else
            {
                uint ep = BumpEpoch(sc);
                var (ans, meet) = BidirCore(g, sc.StateF, sc.StateB, sc.PrevF, sc.PrevB, sc.HeapA, sc.HeapB, ep, s, t);
                if (ans >= 0)
                {
                    reachable++;
                    h = Fnv1a(h, (uint)ans);
                    routeAcc += StitchBidirRoute(g.Idx2Id, sc.PrevF, sc.PrevB, meet, sc.Route);
                }
                else
                {
                    h = Fnv1a(h, 0xffffffffu);
                }
            }
        }
        return (reachable, h, routeAcc);
    }
}

public sealed class Scratch
{
    public readonly int[] Dist;
    public readonly int[] Prev;
    public readonly ulong[] StateF;
    public readonly ulong[] StateB;
    public readonly int[] PrevF;
    public readonly int[] PrevB;
    public uint Epoch;
    public readonly ulong[] HeapA;
    public readonly ulong[] HeapB;
    public readonly int[] Route;

    public Scratch(Graph g)
    {
        int v = Math.Max(g.NumNodes, 1);
        int hcap = Math.Max(g.NumEdges + 16, 64);
        Dist = new int[v];
        Prev = new int[v];
        StateF = new ulong[v];
        StateB = new ulong[v];
        PrevF = new int[v];
        PrevB = new int[v];
        HeapA = new ulong[hcap];
        HeapB = new ulong[hcap];
        Route = new int[v];
    }
}
