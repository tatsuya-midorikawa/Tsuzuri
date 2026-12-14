using System.Buffers;
using System.Runtime.CompilerServices;

namespace RegexBench;

public sealed class Scratch
{
    public sealed class LazyDfa
    {
        public readonly int[] NfaOff = new int[CompiledRegex.DfaCap];
        public readonly int[] NfaLen = new int[CompiledRegex.DfaCap];
        public int[] NfaPool = new int[4096];
        public int PoolUsed;
        public readonly byte[] IsMatch = new byte[CompiledRegex.DfaCap];
        public readonly byte[] SpawnMode = new byte[CompiledRegex.DfaCap];
        public readonly byte[] FirstMatch = new byte[CompiledRegex.DfaCap];
        public int StateCount;
        public readonly int[] Trans = new int[CompiledRegex.DfaTableSize];

        public LazyDfa() => Array.Fill(Trans, CompiledRegex.DfaUncompiled);

        public void Reset()
        {
            int limit = Math.Max(256, StateCount * 256);
            Trans.AsSpan(0, limit).Fill(CompiledRegex.DfaUncompiled);
            StateCount = 1;
            PoolUsed = 0;
        }
    }

    public readonly LazyDfa Fwd = new();
    public readonly LazyDfa Rev = new();
    public int[] CurrStates;
    public int[] NextStates;
    public readonly uint[] Visited;
    public uint VisitGen = 1;
    public int[] VmCurrSlots;
    public int[] VmNextSlots;

    public Scratch(CompiledRegex re)
    {
        int maxNfa = re.VmInsts.Length + re.FwdInsts.Length + re.RevInsts.Length + 16;
        int slots = re.NumGroups * 2;
        CurrStates = new int[maxNfa];
        NextStates = new int[maxNfa];
        Visited = new uint[maxNfa];
        VmCurrSlots = new int[maxNfa * slots];
        VmNextSlots = new int[maxNfa * slots];
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    public uint BumpGen()
    {
        uint g = ++VisitGen;
        if (g == 0)
        {
            Array.Clear(Visited);
            VisitGen = g = 1;
        }
        return g;
    }
}

public sealed class CompiledRegex
{
    public const int MaxGroups = 16;
    private const int MaxLits = 16;
    private const int MaxLitLen = 32;
    public const int DfaCap = 256;
    public const int DfaTableSize = DfaCap * 256;
    private const int DfaMask = DfaTableSize - 1;

    private const byte AssertBol = 1, AssertEol = 2, AssertWord = 4, AssertNotWord = 8, AssertBos = 16, AssertEos = 32;
    private const byte OpMatch = 0, OpByte = 1, OpClass = 2, OpSplit = 3, OpJmp = 4, OpSave = 5, OpAssert = 6;
    private const byte PreNone = 0, PreExactLit = 1, PreMultiLit = 2, PreFixedInner = 3;

    public const int DfaUncompiled = -1, DfaDead = -2, DfaStopMatch = -3, DfaOverflow = -4, DfaMatchBase = 0x10000;

    private static readonly bool[] WordTable = InitWordTable();

    private static bool[] InitWordTable()
    {
        var t = new bool[256];
        for (int c = '0'; c <= '9'; c++) t[c] = true;
        for (int c = 'A'; c <= 'Z'; c++) t[c] = true;
        for (int c = 'a'; c <= 'z'; c++) t[c] = true;
        t['_'] = true;
        return t;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static bool IsWord(byte b) => WordTable[b];

    public struct Bitmap256
    {
        public ulong W0, W1, W2, W3;

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public void Set(byte c)
        {
            ulong bit = 1UL << (c & 63);
            switch (c >> 6)
            {
                case 0: W0 |= bit; break;
                case 1: W1 |= bit; break;
                case 2: W2 |= bit; break;
                default: W3 |= bit; break;
            }
        }

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public readonly bool Test(byte c)
        {
            ulong w = (c >> 6) switch { 0 => W0, 1 => W1, 2 => W2, _ => W3 };
            return ((w >> (c & 63)) & 1UL) != 0;
        }

        public void Invert() { W0 = ~W0; W1 = ~W1; W2 = ~W2; W3 = ~W3; }
        public void OrWith(in Bitmap256 o) { W0 |= o.W0; W1 |= o.W1; W2 |= o.W2; W3 |= o.W3; }
        public readonly bool Equals(in Bitmap256 o) => W0 == o.W0 && W1 == o.W1 && W2 == o.W2 && W3 == o.W3;
    }

    public struct NfaInst
    {
        public byte Op;
        public byte ByteVal;
        public ushort SlotOrCls;
        public int Out1;
        public int Out2;
    }

    public int NumGroups { get; private init; }
    private bool _hasAssertions;
    private bool _startBol;
    internal NfaInst[] VmInsts = [];
    private int _vmStart;
    internal NfaInst[] FwdInsts = [];
    private int _fwdStart;
    internal NfaInst[] RevInsts = [];
    private int _revStart;
    private Bitmap256[] _classes = [];
    private readonly byte[] _byteCls = new byte[256];
    private readonly byte[] _clsRep = new byte[256];

    private byte _preMode;
    private bool _wordLeft, _wordRight;
    private byte[][] _lits = [];
    private int _fixedOffset;
    private readonly byte[] _teddyM0 = new byte[256];
    private readonly byte[] _teddyM1 = new byte[256];
    private bool _teddyTwoByte;
    private SearchValues<byte>? _multiFirstValues;
    private SearchValues<byte>? _startValues;

    private bool _onepassOk;
    private ulong[] _onepassTable = [];
    private byte[] _onepassHasM = [];
    private byte[] _onepassWins = [];
    private uint[] _onepassSaves = [];

    private enum AstKind : byte { Empty, Byte, Class, Assert, Concat, Alt, Repeat, Group }

    private struct AstNode
    {
        public AstKind Kind;
        public byte Bval;
        public bool Greedy;
        public int Gid, Rmin, Rmax, Cstart, Ccount;
    }

    private static void AddByteCi(ref Bitmap256 bm, byte c, bool ci)
    {
        bm.Set(c);
        if (ci)
        {
            if (c is >= (byte)'a' and <= (byte)'z') bm.Set((byte)(c - 32));
            else if (c is >= (byte)'A' and <= (byte)'Z') bm.Set((byte)(c + 32));
        }
    }

    private static void FillShorthand(ref Bitmap256 bm, byte esc)
    {
        Bitmap256 tmp = default;
        switch ((byte)(esc | 32))
        {
            case (byte)'d':
                for (int c = '0'; c <= '9'; c++) tmp.Set((byte)c);
                break;
            case (byte)'w':
                for (int c = 'a'; c <= 'z'; c++) tmp.Set((byte)c);
                for (int c = 'A'; c <= 'Z'; c++) tmp.Set((byte)c);
                for (int c = '0'; c <= '9'; c++) tmp.Set((byte)c);
                tmp.Set((byte)'_');
                break;
            case (byte)'s':
                ReadOnlySpan<byte> ws = [(byte)' ', (byte)'\t', (byte)'\n', (byte)'\r', 0x0c, 0x0b];
                foreach (byte c in ws) tmp.Set(c);
                break;
        }
        if (esc is >= (byte)'A' and <= (byte)'Z') tmp.Invert();
        bm.OrWith(in tmp);
    }

    private static int HexVal(byte c) => c switch
    {
        >= (byte)'0' and <= (byte)'9' => c - '0',
        >= (byte)'a' and <= (byte)'f' => c - 'a' + 10,
        >= (byte)'A' and <= (byte)'F' => c - 'A' + 10,
        _ => -1,
    };

    private sealed class Parser(byte[] pat)
    {
        public int Pos;
        public bool Ci;
        public int Groups;
        public readonly List<AstNode> Nodes = [];
        public readonly List<int> Children = [];
        public readonly List<Bitmap256> Classes = [];

        public int Push(AstNode n) { int id = Nodes.Count; Nodes.Add(n); return id; }
        public int PushClass(Bitmap256 bm) { int cid = Classes.Count; Classes.Add(bm); return Push(new AstNode { Kind = AstKind.Class, Gid = cid }); }

        private (byte b, bool sh) ParseEscape()
        {
            if (Pos >= pat.Length) return ((byte)'\\', false);
            byte c = pat[Pos++];
            switch (c)
            {
                case (byte)'n': return ((byte)'\n', false);
                case (byte)'r': return ((byte)'\r', false);
                case (byte)'t': return ((byte)'\t', false);
                case (byte)'f': return (0x0c, false);
                case (byte)'v': return (0x0b, false);
                case (byte)'d' or (byte)'D' or (byte)'w' or (byte)'W' or (byte)'s' or (byte)'S':
                    return (c, true);
                case (byte)'x':
                    if (Pos + 2 <= pat.Length)
                    {
                        int hi = HexVal(pat[Pos]), lo = HexVal(pat[Pos + 1]);
                        if (hi >= 0 && lo >= 0) { Pos += 2; return ((byte)((hi << 4) | lo), false); }
                    }
                    return ((byte)'x', false);
                default: return (c, false);
            }
        }

        private int ParseClass()
        {
            Bitmap256 bm = default;
            bool neg = false;
            if (Pos < pat.Length && pat[Pos] == '^') { neg = true; Pos++; }
            bool first = true, havePrev = false;
            byte prevB = 0;
            while (Pos < pat.Length)
            {
                byte c = pat[Pos];
                if (c == ']' && !first) { Pos++; break; }
                first = false;
                if (c == '-' && havePrev && Pos + 1 < pat.Length && pat[Pos + 1] != ']')
                {
                    Pos++;
                    var (endB, isSh) = pat[Pos] == '\\' ? (++Pos, ParseEscape()).Item2 : (pat[Pos++], false);
                    if (isSh) { AddByteCi(ref bm, (byte)'-', Ci); FillShorthand(ref bm, endB); }
                    else if (prevB <= endB) { for (int b = prevB; b <= endB; b++) AddByteCi(ref bm, (byte)b, Ci); }
                    havePrev = false;
                    continue;
                }
                Pos++;
                if (c == '\\')
                {
                    var (eb, isSh) = ParseEscape();
                    if (isSh) { FillShorthand(ref bm, eb); havePrev = false; }
                    else { AddByteCi(ref bm, eb, Ci); prevB = eb; havePrev = true; }
                }
                else { AddByteCi(ref bm, c, Ci); prevB = c; havePrev = true; }
            }
            if (neg) bm.Invert();
            return PushClass(bm);
        }

        private int MakeByte(byte b)
        {
            if (Ci && (b is (>= (byte)'a' and <= (byte)'z') or (>= (byte)'A' and <= (byte)'Z')))
            {
                Bitmap256 bm = default;
                AddByteCi(ref bm, b, true);
                return PushClass(bm);
            }
            return Push(new AstNode { Kind = AstKind.Byte, Bval = b });
        }

        private int ParseAtom()
        {
            if (Pos >= pat.Length) return Push(new AstNode { Kind = AstKind.Empty });
            byte c = pat[Pos++];
            switch (c)
            {
                case (byte)'.':
                {
                    Bitmap256 bm = new() { W0 = ~(1UL << '\n'), W1 = ~0UL, W2 = ~0UL, W3 = ~0UL };
                    return PushClass(bm);
                }
                case (byte)'^': return Push(new AstNode { Kind = AstKind.Assert, Bval = AssertBol });
                case (byte)'$': return Push(new AstNode { Kind = AstKind.Assert, Bval = AssertEol });
                case (byte)'[': return ParseClass();
                case (byte)'(':
                {
                    bool savedCi = Ci, isCap = true;
                    int gid = 0;
                    if (Pos < pat.Length && pat[Pos] == '?')
                    {
                        Pos++; isCap = false;
                        while (Pos < pat.Length && pat[Pos] != ':' && pat[Pos] != ')')
                        {
                            if (pat[Pos] == 'i') Ci = true;
                            Pos++;
                        }
                        if (Pos < pat.Length && pat[Pos] == ')') { Pos++; Ci = savedCi; return Push(new AstNode { Kind = AstKind.Empty }); }
                        if (Pos < pat.Length && pat[Pos] == ':') Pos++;
                    }
                    else gid = ++Groups;
                    int inner = ParseAlt();
                    if (Pos < pat.Length && pat[Pos] == ')') Pos++;
                    Ci = savedCi;
                    return isCap ? Push(new AstNode { Kind = AstKind.Group, Gid = gid, Cstart = inner }) : inner;
                }
                case (byte)'\\':
                {
                    if (Pos < pat.Length && pat[Pos] is (byte)'b' or (byte)'B' or (byte)'A' or (byte)'z')
                    {
                        byte pk = pat[Pos++];
                        byte ak = pk switch { (byte)'b' => AssertWord, (byte)'B' => AssertNotWord, (byte)'A' => AssertBos, _ => AssertEos };
                        return Push(new AstNode { Kind = AstKind.Assert, Bval = ak });
                    }
                    var (eb, isSh) = ParseEscape();
                    if (isSh)
                    {
                        Bitmap256 bm = default;
                        FillShorthand(ref bm, eb);
                        return PushClass(bm);
                    }
                    return MakeByte(eb);
                }
                default: return MakeByte(c);
            }
        }

        private int ParseQuant()
        {
            int atom = ParseAtom();
            if (Pos >= pat.Length) return atom;
            byte q = pat[Pos];
            int rmin = -1, rmax = -2;
            if (q == '*') { rmin = 0; rmax = -1; Pos++; }
            else if (q == '+') { rmin = 1; rmax = -1; Pos++; }
            else if (q == '?') { rmin = 0; rmax = 1; Pos++; }
            else if (q == '{')
            {
                int cur = Pos + 1, m = 0;
                bool hasM = false;
                while (cur < pat.Length && pat[cur] is >= (byte)'0' and <= (byte)'9') { m = m * 10 + (pat[cur++] - '0'); hasM = true; }
                if (hasM && cur < pat.Length)
                {
                    if (pat[cur] == '}') { rmin = rmax = m; Pos = cur + 1; }
                    else if (pat[cur] == ',')
                    {
                        cur++;
                        int n = 0; bool hasN = false;
                        while (cur < pat.Length && pat[cur] is >= (byte)'0' and <= (byte)'9') { n = n * 10 + (pat[cur++] - '0'); hasN = true; }
                        if (cur < pat.Length && pat[cur] == '}') { rmin = m; rmax = hasN ? n : -1; Pos = cur + 1; }
                    }
                }
            }
            if (rmin < 0) return atom;
            bool greedy = true;
            if (Pos < pat.Length && pat[Pos] == '?') { greedy = false; Pos++; }
            return Push(new AstNode { Kind = AstKind.Repeat, Greedy = greedy, Rmin = rmin, Rmax = rmax, Cstart = atom });
        }

        private int ParseConcat()
        {
            List<int> items = [];
            while (Pos < pat.Length && pat[Pos] != '|' && pat[Pos] != ')')
            {
                int sub = ParseQuant();
                if (Nodes[sub].Kind != AstKind.Empty) items.Add(sub);
            }
            if (items.Count == 0) return Push(new AstNode { Kind = AstKind.Empty });
            if (items.Count == 1) return items[0];
            int cs = Children.Count;
            Children.AddRange(items);
            return Push(new AstNode { Kind = AstKind.Concat, Cstart = cs, Ccount = items.Count });
        }

        public int ParseAlt()
        {
            List<int> brs = [];
            while (true)
            {
                brs.Add(ParseConcat());
                if (Pos < pat.Length && pat[Pos] == '|') Pos++;
                else break;
            }
            if (brs.Count == 1) return brs[0];
            int cs = Children.Count;
            Children.AddRange(brs);
            return Push(new AstNode { Kind = AstKind.Alt, Cstart = cs, Ccount = brs.Count });
        }
    }

    private sealed class NfaBuilder(List<Bitmap256> classes)
    {
        public readonly List<NfaInst> Insts = [];

        public int Emit(byte op, int o1 = -1, int o2 = -1)
        {
            int id = Insts.Count;
            Insts.Add(new NfaInst { Op = op, Out1 = o1, Out2 = o2 });
            return id;
        }

        public ushort AddClass(in Bitmap256 bm)
        {
            for (int i = 0; i < classes.Count; i++)
                if (classes[i].Equals(bm)) return (ushort)i;
            ushort id = (ushort)classes.Count;
            classes.Add(bm);
            return id;
        }
    }

    private static (int s, int e) CompileAst(Parser p, NfaBuilder b, int id, bool rev, bool saves)
    {
        AstNode n = p.Nodes[id];
        switch (n.Kind)
        {
            case AstKind.Empty: { int s = b.Emit(OpJmp); return (s, s); }
            case AstKind.Byte:
            {
                int s = b.Emit(OpByte);
                var ins = b.Insts[s]; ins.ByteVal = n.Bval; b.Insts[s] = ins;
                return (s, s);
            }
            case AstKind.Class:
            {
                ushort cid = b.AddClass(p.Classes[n.Gid]);
                int s = b.Emit(OpClass);
                var ins = b.Insts[s]; ins.SlotOrCls = cid; b.Insts[s] = ins;
                return (s, s);
            }
            case AstKind.Assert:
            {
                if (rev) { int sj = b.Emit(OpJmp); return (sj, sj); }
                int s = b.Emit(OpAssert);
                var ins = b.Insts[s]; ins.ByteVal = n.Bval; b.Insts[s] = ins;
                return (s, s);
            }
            case AstKind.Group:
            {
                var (insS, insE) = CompileAst(p, b, n.Cstart, rev, saves);
                if (!saves || rev || n.Gid >= MaxGroups) return (insS, insE);
                int so = b.Emit(OpSave, insS);
                var io = b.Insts[so]; io.SlotOrCls = (ushort)(2 * n.Gid); b.Insts[so] = io;
                int sc = b.Emit(OpSave);
                var ic = b.Insts[sc]; ic.SlotOrCls = (ushort)(2 * n.Gid + 1); b.Insts[sc] = ic;
                var ie = b.Insts[insE]; ie.Out1 = sc; b.Insts[insE] = ie;
                return (so, sc);
            }
            case AstKind.Concat:
            {
                int cnt = n.Ccount;
                var (cs, ce) = CompileAst(p, b, p.Children[n.Cstart + (rev ? cnt - 1 : 0)], rev, saves);
                for (int k = 1; k < cnt; k++)
                {
                    int idx = rev ? cnt - 1 - k : k;
                    var (ns, ne) = CompileAst(p, b, p.Children[n.Cstart + idx], rev, saves);
                    var ie = b.Insts[ce]; ie.Out1 = ns; b.Insts[ce] = ie;
                    ce = ne;
                }
                return (cs, ce);
            }
            case AstKind.Alt:
            {
                int cnt = n.Ccount;
                int endJ = b.Emit(OpJmp);
                var (curS, le) = CompileAst(p, b, p.Children[n.Cstart + cnt - 1], rev, saves);
                var il = b.Insts[le]; il.Out1 = endJ; b.Insts[le] = il;
                for (int k = cnt - 2; k >= 0; k--)
                {
                    var (bs, be) = CompileAst(p, b, p.Children[n.Cstart + k], rev, saves);
                    var ib = b.Insts[be]; ib.Out1 = endJ; b.Insts[be] = ib;
                    curS = b.Emit(OpSplit, bs, curS);
                }
                return (curS, endJ);
            }
            default:
            {
                bool gr = rev || n.Greedy;
                if (n.Rmax == 0) { int s = b.Emit(OpJmp); return (s, s); }
                int accS = -1, accE = -1;
                for (int i = 0; i < n.Rmin; i++)
                {
                    var (fs, fe) = CompileAst(p, b, n.Cstart, rev, saves);
                    if (accS < 0) { accS = fs; accE = fe; }
                    else { var ia = b.Insts[accE]; ia.Out1 = fs; b.Insts[accE] = ia; accE = fe; }
                }
                if (n.Rmax < 0)
                {
                    int endJ = b.Emit(OpJmp);
                    var (bs, be) = CompileAst(p, b, n.Cstart, rev, saves);
                    int sp = gr ? b.Emit(OpSplit, bs, endJ) : b.Emit(OpSplit, endJ, bs);
                    var ib = b.Insts[be]; ib.Out1 = sp; b.Insts[be] = ib;
                    if (accS < 0) return (sp, endJ);
                    var ia = b.Insts[accE]; ia.Out1 = sp; b.Insts[accE] = ia;
                    return (accS, endJ);
                }
                for (int i = n.Rmin; i < n.Rmax; i++)
                {
                    int endJ = b.Emit(OpJmp);
                    var (bs, be) = CompileAst(p, b, n.Cstart, rev, saves);
                    int sp = gr ? b.Emit(OpSplit, bs, endJ) : b.Emit(OpSplit, endJ, bs);
                    var ib = b.Insts[be]; ib.Out1 = endJ; b.Insts[be] = ib;
                    if (accS < 0) { accS = sp; accE = endJ; }
                    else { var ia = b.Insts[accE]; ia.Out1 = sp; b.Insts[accE] = ia; accE = endJ; }
                }
                return (accS, accE);
            }
        }
    }

    private static bool AstHasAssertions(Parser p, int id)
    {
        AstNode n = p.Nodes[id];
        if (n.Kind == AstKind.Assert) return true;
        if (n.Kind is AstKind.Group or AstKind.Repeat) return AstHasAssertions(p, n.Cstart);
        if (n.Kind is AstKind.Concat or AstKind.Alt)
            for (int i = 0; i < n.Ccount; i++)
                if (AstHasAssertions(p, p.Children[n.Cstart + i])) return true;
        return false;
    }

    private static (int min, int max) AstLenBounds(Parser p, int id)
    {
        AstNode n = p.Nodes[id];
        switch (n.Kind)
        {
            case AstKind.Empty or AstKind.Assert: return (0, 0);
            case AstKind.Byte or AstKind.Class: return (1, 1);
            case AstKind.Group: return AstLenBounds(p, n.Cstart);
            case AstKind.Repeat:
            {
                var (cmin, cmax) = AstLenBounds(p, n.Cstart);
                return (cmin * n.Rmin, (n.Rmax < 0 || cmax < 0) ? -1 : cmax * n.Rmax);
            }
            case AstKind.Concat:
            {
                int smin = 0, smax = 0;
                for (int i = 0; i < n.Ccount; i++)
                {
                    var (cmin, cmax) = AstLenBounds(p, p.Children[n.Cstart + i]);
                    smin += cmin;
                    smax = (smax < 0 || cmax < 0) ? -1 : smax + cmax;
                }
                return (smin, smax);
            }
            default:
            {
                int bmin = int.MaxValue, bmax = 0;
                for (int i = 0; i < n.Ccount; i++)
                {
                    var (cmin, cmax) = AstLenBounds(p, p.Children[n.Cstart + i]);
                    if (cmin < bmin) bmin = cmin;
                    bmax = (bmax < 0 || cmax < 0) ? -1 : Math.Max(bmax, cmax);
                }
                return (bmin, bmax);
            }
        }
    }

    private static bool ExtractExact(Parser p, int id, List<byte> buf)
    {
        AstNode n = p.Nodes[id];
        if (n.Kind == AstKind.Group) return ExtractExact(p, n.Cstart, buf);
        if (n.Kind == AstKind.Byte)
        {
            if (buf.Count >= MaxLitLen) return false;
            buf.Add(n.Bval);
            return true;
        }
        if (n.Kind == AstKind.Concat)
        {
            for (int i = 0; i < n.Ccount; i++)
                if (!ExtractExact(p, p.Children[n.Cstart + i], buf)) return false;
            return true;
        }
        return false;
    }

    private static bool DfaEpsClosure(NfaInst[] insts, int pc, uint gen, uint[] visited, int[] outList, ref int outCnt, bool trunc)
    {
        Span<int> stk = stackalloc int[256];
        int sp = 1;
        stk[0] = pc;
        while (sp > 0)
        {
            int id = stk[--sp];
            if (visited[id] == gen) continue;
            visited[id] = gen;
            ref readonly NfaInst ins = ref insts[id];
            if (ins.Op == OpJmp) stk[sp++] = ins.Out1;
            else if (ins.Op == OpSplit) { stk[sp++] = ins.Out2; stk[sp++] = ins.Out1; }
            else
            {
                outList[outCnt++] = id;
                if (ins.Op == OpMatch && trunc) return true;
            }
        }
        return false;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static void ApplySaves(uint packed, int pos, Span<int> slots)
    {
        while (packed != 0)
        {
            slots[(int)((packed & 0xffu) - 1u)] = pos;
            packed >>= 8;
        }
    }

    public static CompiledRegex Compile(ReadOnlySpan<byte> patSpan)
    {
        byte[] pat = patSpan.ToArray();
        var p = new Parser(pat);
        if (pat.Length >= 4 && pat[0] == '(' && pat[1] == '?' && pat[2] == 'i' && pat[3] == ')')
        {
            p.Ci = true; p.Pos = 4;
        }
        int root = p.ParseAlt();
        var re = new CompiledRegex
        {
            NumGroups = Math.Min(MaxGroups, p.Groups + 1),
            _hasAssertions = AstHasAssertions(p, root),
        };

        int core = root;
        while (p.Nodes[core].Kind == AstKind.Group) core = p.Nodes[core].Cstart;
        AstNode cn = p.Nodes[core];

        if (cn.Kind == AstKind.Concat && cn.Ccount >= 2 && re.NumGroups == 1)
        {
            AstNode f = p.Nodes[p.Children[cn.Cstart]], l = p.Nodes[p.Children[cn.Cstart + cn.Ccount - 1]];
            bool wl = f.Kind == AstKind.Assert && f.Bval == AssertWord;
            bool wr = l.Kind == AstKind.Assert && l.Bval == AssertWord;
            if (wl || wr)
            {
                int si = wl ? 1 : 0, ei = wr ? cn.Ccount - 1 : cn.Ccount;
                if (ei - si == 1)
                {
                    int inner = p.Children[cn.Cstart + si];
                    while (p.Nodes[inner].Kind == AstKind.Group) inner = p.Nodes[inner].Cstart;
                    List<byte> b0 = [];
                    if (ExtractExact(p, inner, b0) && b0.Count >= 1)
                    {
                        re._preMode = PreExactLit; re._wordLeft = wl; re._wordRight = wr;
                        re._lits = [b0.ToArray()];
                    }
                    else if (p.Nodes[inner].Kind == AstKind.Alt && p.Nodes[inner].Ccount <= MaxLits)
                    {
                        AstNode inN = p.Nodes[inner];
                        List<byte[]> all = [];
                        bool ok = true;
                        for (int i = 0; i < inN.Ccount; i++)
                        {
                            List<byte> bi = [];
                            if (!ExtractExact(p, p.Children[inN.Cstart + i], bi) || bi.Count == 0) { ok = false; break; }
                            all.Add(bi.ToArray());
                        }
                        if (ok) { re._preMode = PreMultiLit; re._wordLeft = wl; re._wordRight = wr; re._lits = [.. all]; }
                    }
                }
            }
        }
        if (re._preMode == PreNone && re.NumGroups == 1 && !re._hasAssertions)
        {
            List<byte> b0 = [];
            if (ExtractExact(p, core, b0) && b0.Count >= 1) { re._preMode = PreExactLit; re._lits = [b0.ToArray()]; }
            else if (cn.Kind == AstKind.Alt && cn.Ccount <= MaxLits)
            {
                List<byte[]> all = [];
                bool ok = true;
                for (int i = 0; i < cn.Ccount; i++)
                {
                    List<byte> bi = [];
                    if (!ExtractExact(p, p.Children[cn.Cstart + i], bi) || bi.Count == 0) { ok = false; break; }
                    all.Add(bi.ToArray());
                }
                if (ok) { re._preMode = PreMultiLit; re._lits = [.. all]; }
            }
        }
        if (re._preMode == PreMultiLit)
        {
            re._teddyTwoByte = re._lits.Min(x => x.Length) >= 2;
            HashSet<byte> firstSet = [];
            for (int i = 0; i < re._lits.Length; i++)
            {
                byte bit = (byte)(1 << (i & 7));
                re._teddyM0[re._lits[i][0]] |= bit;
                firstSet.Add(re._lits[i][0]);
                if (re._teddyTwoByte) re._teddyM1[re._lits[i][1]] |= bit;
            }
            re._multiFirstValues = SearchValues.Create([.. firstSet]);
        }
        if (re._preMode == PreNone && cn.Kind == AstKind.Concat)
        {
            if (cn.Ccount > 0 && p.Nodes[p.Children[cn.Cstart]].Kind == AstKind.Assert && p.Nodes[p.Children[cn.Cstart]].Bval == AssertBol)
                re._startBol = true;
            int prefixExact = 0, bestOff = 0, curOff = 0;
            List<byte> bestLit = [], curLit = [];
            for (int i = 0; i < cn.Ccount; i++)
            {
                int cid = p.Children[cn.Cstart + i];
                AstNode sn = p.Nodes[cid];
                if (sn.Kind == AstKind.Byte && prefixExact >= 0 && curLit.Count < MaxLitLen)
                {
                    if (curLit.Count == 0) curOff = prefixExact;
                    curLit.Add(sn.Bval);
                    if (curLit.Count > bestLit.Count) { bestLit = [.. curLit]; bestOff = curOff; }
                    prefixExact++;
                }
                else
                {
                    curLit.Clear();
                    var (cmin, cmax) = AstLenBounds(p, cid);
                    prefixExact = (prefixExact >= 0 && cmin == cmax && cmax >= 0 && prefixExact + cmax <= 256) ? prefixExact + cmax : -1;
                }
            }
            if (bestLit.Count >= 2 || (bestLit.Count == 1 && bestOff == 0))
            {
                re._preMode = PreFixedInner;
                re._lits = [[.. bestLit]];
                re._fixedOffset = bestOff;
            }
        }

        List<Bitmap256> sharedClasses = [];
        var bVm = new NfaBuilder(sharedClasses);
        int s0 = bVm.Emit(OpSave);
        var is0 = bVm.Insts[s0]; is0.SlotOrCls = 0; bVm.Insts[s0] = is0;
        var (vms, vme) = CompileAst(p, bVm, root, false, true);
        is0 = bVm.Insts[s0]; is0.Out1 = vms; bVm.Insts[s0] = is0;
        int s1 = bVm.Emit(OpSave);
        var is1 = bVm.Insts[s1]; is1.SlotOrCls = 1; bVm.Insts[s1] = is1;
        var ivme = bVm.Insts[vme]; ivme.Out1 = s1; bVm.Insts[vme] = ivme;
        int mVm = bVm.Emit(OpMatch);
        is1 = bVm.Insts[s1]; is1.Out1 = mVm; bVm.Insts[s1] = is1;

        var bFwd = new NfaBuilder(sharedClasses);
        var (fws, fwe) = CompileAst(p, bFwd, root, false, false);
        int mFwd = bFwd.Emit(OpMatch);
        var ifwe = bFwd.Insts[fwe]; ifwe.Out1 = mFwd; bFwd.Insts[fwe] = ifwe;

        var bRev = new NfaBuilder(sharedClasses);
        var (rvs, rve) = CompileAst(p, bRev, root, true, false);
        int mRev = bRev.Emit(OpMatch);
        var irve = bRev.Insts[rve]; irve.Out1 = mRev; bRev.Insts[rve] = irve;

        re.VmInsts = [.. bVm.Insts]; re._vmStart = s0;
        re.FwdInsts = [.. bFwd.Insts]; re._fwdStart = fws;
        re.RevInsts = [.. bRev.Insts]; re._revStart = rvs;
        re._classes = [.. sharedClasses];

        ulong[] sigLo = new ulong[256], sigHi = new ulong[256];
        int bitIdx = 0;
        foreach (var ins in re.FwdInsts)
        {
            if (bitIdx >= 128) break;
            if (ins.Op == OpByte)
            {
                if (bitIdx < 64) sigLo[ins.ByteVal] |= 1UL << bitIdx;
                else sigHi[ins.ByteVal] |= 1UL << (bitIdx - 64);
                bitIdx++;
            }
            else if (ins.Op == OpClass)
            {
                ref readonly Bitmap256 bm = ref re._classes[ins.SlotOrCls];
                for (int c = 0; c < 256; c++)
                {
                    if (bm.Test((byte)c))
                    {
                        if (bitIdx < 64) sigLo[c] |= 1UL << bitIdx;
                        else sigHi[c] |= 1UL << (bitIdx - 64);
                    }
                }
                bitIdx++;
            }
        }
        if (bitIdx >= 128)
        {
            for (int c = 0; c < 256; c++) { re._byteCls[c] = (byte)c; re._clsRep[c] = (byte)c; }
        }
        else
        {
            ulong[] rlo = new ulong[256], rhi = new ulong[256];
            int ncls = 0;
            for (int c = 0; c < 256; c++)
            {
                int found = -1;
                for (int k = 0; k < ncls; k++) if (rlo[k] == sigLo[c] && rhi[k] == sigHi[c]) { found = k; break; }
                if (found < 0)
                {
                    found = ncls++; rlo[found] = sigLo[c]; rhi[found] = sigHi[c];
                    re._clsRep[found] = (byte)c;
                }
                re._byteCls[c] = (byte)found;
            }
        }

        if (!re._hasAssertions && re.FwdInsts.Length <= 512)
        {
            uint[] vis = new uint[512];
            int[] list = new int[512];
            int cnt = 0;
            DfaEpsClosure(re.FwdInsts, re._fwdStart, 1, vis, list, ref cnt, true);
            List<byte> startBytes = [];
            bool[] seen = new bool[256];
            bool nullable = false;
            for (int i = 0; i < cnt; i++)
            {
                var ins = re.FwdInsts[list[i]];
                if (ins.Op == OpMatch) { nullable = true; break; }
                if (ins.Op == OpByte && !seen[ins.ByteVal]) { seen[ins.ByteVal] = true; startBytes.Add(ins.ByteVal); }
                else if (ins.Op == OpClass)
                {
                    ref readonly Bitmap256 bm = ref re._classes[ins.SlotOrCls];
                    for (int c = 0; c < 256; c++)
                        if (!seen[c] && bm.Test((byte)c)) { seen[c] = true; startBytes.Add((byte)c); }
                }
            }
            if (!nullable && startBytes.Count is > 0 and <= 64)
                re._startValues = SearchValues.Create([.. startBytes]);
        }

        if (!re._hasAssertions && re.VmInsts.Length is > 0 and <= 256)
        {
            int[] entryPcs = new int[128];
            int[] pcToSid = new int[256];
            Array.Fill(pcToSid, -1);
            entryPcs[0] = s0; pcToSid[s0] = 0;
            int nst = 1;
            bool ok = true;
            foreach (var ins in re.VmInsts)
            {
                if (ins.Op is OpByte or OpClass && ins.Out1 >= 0 && pcToSid[ins.Out1] < 0)
                {
                    if (nst >= 128) { ok = false; break; }
                    pcToSid[ins.Out1] = nst;
                    entryPcs[nst++] = ins.Out1;
                }
            }
            if (ok)
            {
                ulong[] tab = new ulong[nst * 256];
                Array.Fill(tab, 0xffffUL);
                byte[] hm = new byte[nst], mw = new byte[nst];
                uint[] ms = new uint[nst];
                int[] stkPc = new int[256], stkCnt = new int[256];
                uint[] stkSv = new uint[256];
                bool[] vis = new bool[256];

                for (int sid = 0; sid < nst && ok; sid++)
                {
                    Array.Clear(vis, 0, re.VmInsts.Length);
                    stkPc[0] = entryPcs[sid]; stkCnt[0] = 0; stkSv[0] = 0;
                    int sp = 1, baseOff = sid * 256;
                    bool sawCons = false;
                    while (sp > 0)
                    {
                        --sp;
                        int pc = stkPc[sp], scnt = stkCnt[sp];
                        uint sbits = stkSv[sp];
                        if (vis[pc]) { ok = false; break; }
                        vis[pc] = true;
                        var ins = re.VmInsts[pc];
                        switch (ins.Op)
                        {
                            case OpJmp: stkPc[sp] = ins.Out1; stkCnt[sp] = scnt; stkSv[sp] = sbits; sp++; break;
                            case OpSplit:
                                if (sp + 2 > 256) { ok = false; break; }
                                stkPc[sp] = ins.Out2; stkCnt[sp] = scnt; stkSv[sp] = sbits;
                                stkPc[sp + 1] = ins.Out1; stkCnt[sp + 1] = scnt; stkSv[sp + 1] = sbits;
                                sp += 2; break;
                            case OpSave:
                                if (scnt >= 4) { ok = false; break; }
                                uint nb = sbits | (((uint)ins.SlotOrCls + 1u) << (scnt * 8));
                                stkPc[sp] = ins.Out1; stkCnt[sp] = scnt + 1; stkSv[sp] = nb; sp++; break;
                            case OpAssert: ok = false; break;
                            case OpMatch:
                                hm[sid] = 1; ms[sid] = sbits;
                                if (!sawCons) mw[sid] = 1;
                                sp = 0; break;
                            case OpByte:
                                sawCons = true;
                                if ((tab[baseOff + ins.ByteVal] & 0xffffUL) != 0xffffUL) { ok = false; break; }
                                tab[baseOff + ins.ByteVal] = (uint)pcToSid[ins.Out1] | ((ulong)sbits << 16);
                                break;
                            case OpClass:
                                sawCons = true;
                                ref readonly Bitmap256 bm = ref re._classes[ins.SlotOrCls];
                                ulong ent = (uint)pcToSid[ins.Out1] | ((ulong)sbits << 16);
                                for (int c = 0; c < 256; c++)
                                {
                                    if (bm.Test((byte)c))
                                    {
                                        if ((tab[baseOff + c] & 0xffffUL) != 0xffffUL) { ok = false; break; }
                                        tab[baseOff + c] = ent;
                                    }
                                }
                                break;
                        }
                        if (!ok) break;
                    }
                }
                if (ok) { re._onepassOk = true; re._onepassTable = tab; re._onepassHasM = hm; re._onepassWins = mw; re._onepassSaves = ms; }
            }
        }
        return re;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private bool CheckWordBounds(ReadOnlySpan<byte> text, int s, int e)
    {
        int n = text.Length;
        if (_wordLeft && ((s > 0 && IsWord(text[s - 1])) == (s < n && IsWord(text[s])))) return false;
        if (_wordRight && ((e > 0 && IsWord(text[e - 1])) == (e < n && IsWord(text[e])))) return false;
        return true;
    }

    private int VerifyMultiLit(ReadOnlySpan<byte> text, int pos, byte bmask)
    {
        for (int i = 0; i < _lits.Length; i++)
        {
            if ((bmask & (1 << (i & 7))) == 0) continue;
            byte[] lit = _lits[i];
            int m = lit.Length;
            if (pos + m <= text.Length && text.Slice(pos, m).SequenceEqual(lit) && CheckWordBounds(text, pos, pos + m))
                return pos + m;
        }
        return -1;
    }

    private int DfaCompileStep(Scratch sc, bool isFwd, int sid, byte byteVal, bool trunc)
    {
        uint gen = sc.BumpGen();
        byte clsId = _byteCls[byteVal];
        byte rep = _clsRep[clsId];
        NfaInst[] insts = isFwd ? FwdInsts : RevInsts;
        int nfaStart = isFwd ? _fwdStart : _revStart;
        Scratch.LazyDfa d = isFwd ? sc.Fwd : sc.Rev;

        byte spawnStart = d.SpawnMode[sid];
        int off = d.NfaOff[sid], srcLen = d.NfaLen[sid];
        int outCnt = 0;
        bool hitM = false;

        for (int i = 0; i < srcLen; i++)
        {
            ref readonly NfaInst ins = ref insts[d.NfaPool[off + i]];
            bool ok = (ins.Op == OpByte && ins.ByteVal == rep) || (ins.Op == OpClass && _classes[ins.SlotOrCls].Test(rep));
            if (ok && DfaEpsClosure(insts, ins.Out1, gen, sc.Visited, sc.NextStates, ref outCnt, trunc))
            {
                hitM = true; break;
            }
        }
        if (!hitM && spawnStart != 0)
        {
            for (int i = 0; i < outCnt; i++) if (insts[sc.NextStates[i]].Op == OpMatch) { hitM = true; break; }
            if (!hitM) DfaEpsClosure(insts, nfaStart, gen, sc.Visited, sc.NextStates, ref outCnt, trunc);
        }

        bool firstM = outCnt > 0 && insts[sc.NextStates[0]].Op == OpMatch;
        Span<int> filt = stackalloc int[512];
        int fcnt = 0;
        byte hasM = 0;
        for (int i = 0; i < outCnt; i++)
        {
            int st = sc.NextStates[i];
            if (insts[st].Op == OpMatch) hasM = 1;
            else if (fcnt < 512) filt[fcnt++] = st;
        }

        int target;
        if (firstM) target = -1000;
        else if (fcnt == 0) target = hasM != 0 ? -1000 : -2000;
        else
        {
            byte nspawn = (spawnStart != 0 && hasM == 0) ? (byte)1 : (byte)0;
            int found = -1;
            ReadOnlySpan<int> fspan = filt[..fcnt];
            for (int s = 1; s < d.StateCount; s++)
            {
                if (d.NfaLen[s] == fcnt && d.IsMatch[s] == hasM && d.SpawnMode[s] == nspawn &&
                    d.NfaPool.AsSpan(d.NfaOff[s], fcnt).SequenceEqual(fspan))
                {
                    found = s; break;
                }
            }
            if (found >= 0) target = found;
            else if (d.StateCount >= DfaCap) target = -3000;
            else
            {
                int s = d.StateCount++;
                if (d.PoolUsed + fcnt > d.NfaPool.Length)
                    Array.Resize(ref d.NfaPool, Math.Max(d.NfaPool.Length * 2, d.PoolUsed + fcnt));
                d.NfaOff[s] = d.PoolUsed;
                d.NfaLen[s] = fcnt;
                fspan.CopyTo(d.NfaPool.AsSpan(d.PoolUsed, fcnt));
                d.PoolUsed += fcnt;
                d.IsMatch[s] = hasM; d.SpawnMode[s] = nspawn; d.FirstMatch[s] = 0;
                d.Trans.AsSpan(s * 256, 256).Fill(DfaUncompiled);
                target = s;
            }
        }

        int enc = target == -1000 ? DfaStopMatch
            : target == -2000 ? DfaDead
            : target < 0 ? DfaOverflow
            : d.IsMatch[target] != 0 ? -(DfaMatchBase | (target << 8)) : (target << 8);
        if (enc != DfaOverflow)
        {
            int baseOff = sid * 256;
            for (int c = 0; c < 256; c++) if (_byteCls[c] == clsId) d.Trans[baseOff + c] = enc;
        }
        return enc;
    }

    private void EnsureSeeded(Scratch sc)
    {
        if (sc.Fwd.StateCount > 1) return;
        uint g1 = sc.BumpGen();
        int cnt = 0;
        DfaEpsClosure(FwdInsts, _fwdStart, g1, sc.Visited, sc.NextStates, ref cnt, true);
        byte fm = (cnt > 0 && FwdInsts[sc.NextStates[0]].Op == OpMatch) ? (byte)1 : (byte)0;
        byte hm = 0; int fcnt = 0;
        for (int i = 0; i < cnt; i++)
        {
            int st = sc.NextStates[i];
            if (FwdInsts[st].Op == OpMatch) hm = 1;
            else sc.CurrStates[fcnt++] = st;
        }
        sc.Fwd.StateCount = 3;
        sc.Fwd.NfaOff[1] = 0; sc.Fwd.NfaLen[1] = fcnt;
        sc.CurrStates.AsSpan(0, fcnt).CopyTo(sc.Fwd.NfaPool);
        sc.Fwd.IsMatch[1] = hm; sc.Fwd.SpawnMode[1] = hm == 0 ? (byte)1 : (byte)0; sc.Fwd.FirstMatch[1] = fm;

        sc.Fwd.NfaOff[2] = fcnt; sc.Fwd.NfaLen[2] = fcnt;
        sc.CurrStates.AsSpan(0, fcnt).CopyTo(sc.Fwd.NfaPool.AsSpan(fcnt, fcnt));
        sc.Fwd.PoolUsed = fcnt * 2;
        sc.Fwd.IsMatch[2] = hm; sc.Fwd.SpawnMode[2] = 0; sc.Fwd.FirstMatch[2] = fm;
        sc.Fwd.Trans.AsSpan(256, 512).Fill(DfaUncompiled);

        uint g2 = sc.BumpGen();
        cnt = 0;
        DfaEpsClosure(RevInsts, _revStart, g2, sc.Visited, sc.NextStates, ref cnt, false);
        hm = 0; fcnt = 0;
        for (int i = 0; i < cnt; i++)
        {
            int st = sc.NextStates[i];
            if (RevInsts[st].Op == OpMatch) hm = 1;
            else sc.CurrStates[fcnt++] = st;
        }
        sc.Rev.StateCount = 2;
        sc.Rev.NfaOff[1] = 0; sc.Rev.NfaLen[1] = fcnt;
        sc.CurrStates.AsSpan(0, fcnt).CopyTo(sc.Rev.NfaPool);
        sc.Rev.PoolUsed = fcnt;
        sc.Rev.IsMatch[1] = hm; sc.Rev.SpawnMode[1] = 0; sc.Rev.FirstMatch[1] = 0;
        sc.Rev.Trans.AsSpan(256, 256).Fill(DfaUncompiled);
    }

    private bool VmAddThread(Scratch sc, int pc, ReadOnlySpan<byte> text, int pos, uint gen, ReadOnlySpan<int> slots, int nslots, ref int nextCnt)
    {
        if (sc.Visited[pc] == gen) return false;
        sc.Visited[pc] = gen;
        ref readonly NfaInst ins = ref VmInsts[pc];
        switch (ins.Op)
        {
            case OpJmp: return VmAddThread(sc, ins.Out1, text, pos, gen, slots, nslots, ref nextCnt);
            case OpSplit:
                if (VmAddThread(sc, ins.Out1, text, pos, gen, slots, nslots, ref nextCnt)) return true;
                return VmAddThread(sc, ins.Out2, text, pos, gen, slots, nslots, ref nextCnt);
            case OpAssert:
            {
                int n = text.Length;
                bool ok = ins.ByteVal switch
                {
                    AssertBol => pos == 0 || text[pos - 1] == '\n',
                    AssertEol => pos == n || text[pos] == '\n',
                    AssertBos => pos == 0,
                    AssertEos => pos == n,
                    AssertWord => (pos > 0 && IsWord(text[pos - 1])) != (pos < n && IsWord(text[pos])),
                    _ => (pos > 0 && IsWord(text[pos - 1])) == (pos < n && IsWord(text[pos])),
                };
                return ok && VmAddThread(sc, ins.Out1, text, pos, gen, slots, nslots, ref nextCnt);
            }
            case OpSave:
            {
                Span<int> tmp = stackalloc int[MaxGroups * 2];
                slots[..nslots].CopyTo(tmp);
                tmp[ins.SlotOrCls] = pos;
                return VmAddThread(sc, ins.Out1, text, pos, gen, tmp[..nslots], nslots, ref nextCnt);
            }
            default:
            {
                int idx = nextCnt++;
                sc.NextStates[idx] = pc;
                slots[..nslots].CopyTo(sc.VmNextSlots.AsSpan(idx * nslots, nslots));
                return ins.Op == OpMatch;
            }
        }
    }

    private bool PikevmExec(ReadOnlySpan<byte> text, int startPos, int limitEnd, bool anchored, Scratch sc, Span<int> outSlots)
    {
        int nslots = NumGroups * 2;
        Span<int> initSl = stackalloc int[MaxGroups * 2];
        initSl[..nslots].Fill(-1);
        outSlots[..nslots].Fill(-1);
        int currCnt = 0;
        bool matched = false;
        Span<int> curSl = stackalloc int[MaxGroups * 2];

        for (int pos = startPos; pos <= limitEnd; pos++)
        {
            if (pos == startPos)
            {
                uint g0 = sc.BumpGen();
                int scnt = 0;
                VmAddThread(sc, _vmStart, text, pos, g0, initSl[..nslots], nslots, ref scnt);
                sc.NextStates.AsSpan(0, scnt).CopyTo(sc.CurrStates);
                sc.VmNextSlots.AsSpan(0, scnt * nslots).CopyTo(sc.VmCurrSlots);
                currCnt = scnt;
            }
            bool hitNow = false;
            for (int i = 0; i < currCnt; i++)
            {
                if (VmInsts[sc.CurrStates[i]].Op == OpMatch)
                {
                    sc.VmCurrSlots.AsSpan(i * nslots, nslots).CopyTo(outSlots);
                    matched = hitNow = true;
                    break;
                }
            }
            if (currCnt == 0 && (matched || (anchored && pos > startPos))) break;
            if (hitNow && currCnt > 0 && VmInsts[sc.CurrStates[0]].Op == OpMatch) break;
            if (pos == limitEnd) break;

            byte b = text[pos];
            uint gen = sc.BumpGen();
            int nextCnt = 0;
            bool stopSpawn = matched;
            for (int i = 0; i < currCnt; i++)
            {
                ref readonly NfaInst ins = ref VmInsts[sc.CurrStates[i]];
                if (ins.Op == OpMatch) break;
                bool ok = (ins.Op == OpByte && ins.ByteVal == b) || (ins.Op == OpClass && _classes[ins.SlotOrCls].Test(b));
                if (ok)
                {
                    sc.VmCurrSlots.AsSpan(i * nslots, nslots).CopyTo(curSl);
                    if (VmAddThread(sc, ins.Out1, text, pos + 1, gen, curSl[..nslots], nslots, ref nextCnt))
                    {
                        stopSpawn = true; break;
                    }
                }
            }
            if (!anchored && !stopSpawn) VmAddThread(sc, _vmStart, text, pos + 1, gen, initSl[..nslots], nslots, ref nextCnt);
            (sc.CurrStates, sc.NextStates) = (sc.NextStates, sc.CurrStates);
            (sc.VmCurrSlots, sc.VmNextSlots) = (sc.VmNextSlots, sc.VmCurrSlots);
            currCnt = nextCnt;
        }
        return matched;
    }

    private bool OnepassAnchored(ReadOnlySpan<byte> text, int startPos, int limitEnd, Span<int> outSlots)
    {
        int nslots = NumGroups * 2;
        Span<int> work = stackalloc int[MaxGroups * 2];
        work[..nslots].Fill(-1);
        outSlots[..nslots].Fill(-1);
        work[0] = startPos;
        bool matched = false;
        int sid = 0, pos = startPos;
        while (pos < limitEnd)
        {
            if (_onepassHasM[sid] != 0)
            {
                work[..nslots].CopyTo(outSlots);
                ApplySaves(_onepassSaves[sid], pos, outSlots);
                matched = true;
                if (_onepassWins[sid] != 0) return true;
            }
            ulong entry = _onepassTable[(sid << 8) | text[pos]];
            int nextSid = (int)(entry & 0xffffUL);
            if (nextSid == 0xffff) return matched;
            uint saves = (uint)(entry >> 16);
            if (saves != 0) ApplySaves(saves, pos, work[..nslots]);
            sid = nextSid;
            pos++;
        }
        if (_onepassHasM[sid] != 0)
        {
            work[..nslots].CopyTo(outSlots);
            ApplySaves(_onepassSaves[sid], pos, outSlots);
            matched = true;
        }
        return matched;
    }

    private int DfaFindAnchored(ReadOnlySpan<byte> text, int startPos, Scratch sc)
    {
        EnsureSeeded(sc);
        if (sc.Fwd.FirstMatch[2] != 0) return startPos;
        int lastEnd = sc.Fwd.IsMatch[2] != 0 ? startPos : -1;
        if (sc.Fwd.NfaLen[2] == 0) return lastEnd;
        int state = 2 << 8, p = startPos, len = text.Length;
        int[] trans = sc.Fwd.Trans;
        while (p < len)
        {
            int next = trans[(state | text[p]) & DfaMask];
            if (next >= 0) { state = next; p++; continue; }
            if (next == DfaUncompiled)
            {
                next = DfaCompileStep(sc, true, state >> 8, text[p], true);
                if (next == DfaOverflow)
                {
                    Span<int> sl = stackalloc int[MaxGroups * 2];
                    return PikevmExec(text, startPos, len, true, sc, sl) ? sl[1] : -1;
                }
                if (next >= 0) { state = next; p++; continue; }
            }
            if (next == DfaStopMatch) { lastEnd = p + 1; break; }
            if (next == DfaDead) break;
            lastEnd = p + 1;
            state = (-next) & 0xff00;
            p++;
        }
        return lastEnd;
    }

    public bool FindAt(ReadOnlySpan<byte> text, int startPos, Scratch sc, out int outStart, out int outEnd)
    {
        outStart = outEnd = 0;
        int len = text.Length;
        if (startPos > len) return false;

        if (_preMode == PreExactLit)
        {
            ReadOnlySpan<byte> lit = _lits[0];
            int m = lit.Length, cur = startPos;
            while (cur + m <= len)
            {
                int rel = text[cur..].IndexOf(lit);
                if (rel < 0) return false;
                int s = cur + rel;
                if (CheckWordBounds(text, s, s + m)) { outStart = s; outEnd = s + m; return true; }
                cur = s + 1;
            }
            return false;
        }

        if (_preMode == PreMultiLit)
        {
            int pos = startPos;
            var sv = _multiFirstValues!;
            while (pos < len)
            {
                int rel = text[pos..].IndexOfAny(sv);
                if (rel < 0) return false;
                pos += rel;
                byte m = _teddyM0[text[pos]];
                if (m != 0 && _teddyTwoByte)
                {
                    if (pos + 1 >= len) return false;
                    m &= _teddyM1[text[pos + 1]];
                }
                if (m != 0)
                {
                    int ep = VerifyMultiLit(text, pos, m);
                    if (ep >= 0) { outStart = pos; outEnd = ep; return true; }
                }
                pos++;
            }
            return false;
        }

        if (_preMode == PreFixedInner)
        {
            int k = _fixedOffset, sf = startPos + k;
            ReadOnlySpan<byte> lit = _lits[0];
            int m = lit.Length;
            Span<int> sl = stackalloc int[MaxGroups * 2];
            while (sf + m <= len)
            {
                int rel = text[sf..].IndexOf(lit);
                if (rel < 0) return false;
                int hit = sf + rel, cand = hit - k;
                if (!_hasAssertions)
                {
                    int ep = DfaFindAnchored(text, cand, sc);
                    if (ep >= 0) { outStart = cand; outEnd = ep; return true; }
                }
                else if (PikevmExec(text, cand, len, true, sc, sl))
                {
                    outStart = sl[0]; outEnd = sl[1]; return true;
                }
                sf = hit + 1;
            }
            return false;
        }

        if (_startBol)
        {
            int cur = startPos;
            Span<int> sl = stackalloc int[MaxGroups * 2];
            if (cur > 0 && text[cur - 1] != '\n')
            {
                int nl = text[cur..].IndexOf((byte)'\n');
                if (nl < 0) return false;
                cur += nl + 1;
            }
            while (cur <= len)
            {
                if (PikevmExec(text, cur, len, true, sc, sl)) { outStart = sl[0]; outEnd = sl[1]; return true; }
                if (cur >= len) break;
                int nl = text[cur..].IndexOf((byte)'\n');
                if (nl < 0) break;
                cur += nl + 1;
            }
            return false;
        }

        if (!_hasAssertions)
        {
            EnsureSeeded(sc);
            if (sc.Fwd.FirstMatch[1] != 0) { outStart = outEnd = startPos; return true; }
            int lastEnd = sc.Fwd.IsMatch[1] != 0 ? startPos : -1;
            int state = 1 << 8, p = startPos;
            int[] ftrans = sc.Fwd.Trans;
            var startSv = _startValues;

            while (p < len)
            {
                if (state == 256 && startSv is not null && lastEnd < 0)
                {
                    int rel = text[p..].IndexOfAny(startSv);
                    if (rel < 0) break;
                    p += rel;
                }
                while (p < len)
                {
                    int nx = ftrans[(state | text[p]) & DfaMask];
                    if (nx < 0) break;
                    state = nx;
                    p++;
                }
                if (p >= len) break;
                byte b = text[p];
                int next = ftrans[(state | b) & DfaMask];
                if (next == DfaUncompiled)
                {
                    next = DfaCompileStep(sc, true, state >> 8, b, true);
                    if (next == DfaOverflow)
                    {
                        Span<int> sl2 = stackalloc int[MaxGroups * 2];
                        if (!PikevmExec(text, startPos, len, false, sc, sl2)) return false;
                        outStart = sl2[0]; outEnd = sl2[1]; return true;
                    }
                }
                if (next >= 0) { state = next; p++; }
                else if (next == DfaStopMatch) { lastEnd = p + 1; break; }
                else if (next == DfaDead) break;
                else { lastEnd = p + 1; state = (-next) & 0xff00; p++; }
            }
            if (lastEnd < 0) return false;
            if (lastEnd == startPos) { outStart = outEnd = startPos; return true; }

            int bestS = sc.Rev.IsMatch[1] != 0 ? lastEnd : startPos;
            int rstate = 1 << 8, q = lastEnd;
            int[] rtrans = sc.Rev.Trans;
            while (q > startPos)
            {
                while (q > startPos)
                {
                    int rnx = rtrans[(rstate | text[q - 1]) & DfaMask];
                    if (rnx < 0) break;
                    rstate = rnx;
                    q--;
                }
                if (q <= startPos) break;
                q--;
                byte rb = text[q];
                int rnext = rtrans[(rstate | rb) & DfaMask];
                if (rnext == DfaUncompiled)
                {
                    rnext = DfaCompileStep(sc, false, rstate >> 8, rb, false);
                    if (rnext == DfaOverflow)
                    {
                        Span<int> sl2 = stackalloc int[MaxGroups * 2];
                        PikevmExec(text, startPos, lastEnd, false, sc, sl2);
                        outStart = sl2[0]; outEnd = sl2[1]; return true;
                    }
                }
                if (rnext >= 0) rstate = rnext;
                else if (rnext == DfaDead) break;
                else if (rnext == DfaStopMatch) { bestS = q; break; }
                else { bestS = q; rstate = (-rnext) & 0xff00; }
            }
            outStart = bestS; outEnd = lastEnd;
            return true;
        }

        Span<int> slFallback = stackalloc int[MaxGroups * 2];
        if (!PikevmExec(text, startPos, len, false, sc, slFallback)) return false;
        outStart = slFallback[0]; outEnd = slFallback[1];
        return true;
    }

    public bool CapturesAt(ReadOnlySpan<byte> text, int startPos, Scratch sc, Span<int> outSlots)
    {
        int len = text.Length;
        if (_preMode == PreFixedInner)
        {
            int k = _fixedOffset, sf = startPos + k;
            ReadOnlySpan<byte> lit = _lits[0];
            int m = lit.Length;
            while (sf + m <= len)
            {
                int rel = text[sf..].IndexOf(lit);
                if (rel < 0) return false;
                int hit = sf + rel, cand = hit - k;
                if (_onepassOk)
                {
                    if (OnepassAnchored(text, cand, len, outSlots)) return true;
                }
                else if (!_hasAssertions)
                {
                    int ep = DfaFindAnchored(text, cand, sc);
                    if (ep >= 0) return PikevmExec(text, cand, ep, true, sc, outSlots);
                }
                else if (PikevmExec(text, cand, len, true, sc, outSlots)) return true;
                sf = hit + 1;
            }
            return false;
        }
        if (!FindAt(text, startPos, sc, out int s, out int e)) return false;
        return _onepassOk ? OnepassAnchored(text, s, e, outSlots) : PikevmExec(text, s, e, true, sc, outSlots);
    }

    public (int count, uint checksum) ScanStats(ReadOnlySpan<byte> text, Scratch sc, bool withCaptures)
    {
        sc.Fwd.Reset();
        sc.Rev.Reset();
        uint h = 2166136261u;
        int count = 0, pos = 0, len = text.Length;
        if (!withCaptures)
        {
            while (pos <= len && FindAt(text, pos, sc, out int s, out int e))
            {
                h = (h ^ (uint)s) * 16777619u;
                h = (h ^ (uint)e) * 16777619u;
                count++;
                pos = e > s ? e : s + 1;
            }
        }
        else
        {
            Span<int> slots = stackalloc int[MaxGroups * 2];
            int ng = NumGroups;
            while (pos <= len && CapturesAt(text, pos, sc, slots))
            {
                for (int g = 0; g < ng; g++)
                {
                    uint gs = slots[2 * g] < 0 ? 0xffffffffu : (uint)slots[2 * g];
                    uint ge = slots[2 * g + 1] < 0 ? 0xffffffffu : (uint)slots[2 * g + 1];
                    h = (h ^ gs) * 16777619u;
                    h = (h ^ ge) * 16777619u;
                }
                count++;
                int s = slots[0], e = slots[1];
                pos = e > s ? e : s + 1;
            }
        }
        return (count, h);
    }
}
