using System.Buffers.Binary;
using System.Numerics;
using System.Runtime.CompilerServices;

namespace DeflateBench;

public sealed class Scratch
{
    public readonly short[] Head = new short[Deflate.HashSize];
    public readonly ushort[] Prev = new ushort[Deflate.WindowSize];
    public readonly uint[] Tokens = new uint[Deflate.BlockSize];
}

public static class Deflate
{
    public const int WindowSize = 32768;
    public const int HashBits = 15;
    public const int HashSize = 1 << HashBits;
    public const int BlockSize = 65535;

    private static readonly ushort[] LenBase = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
        35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258
    ];
    private static readonly byte[] LenExtra = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
        3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0
    ];
    private static readonly ushort[] DistBase = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
        257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577
    ];
    private static readonly byte[] DistExtra = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
        7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13
    ];
    private static readonly byte[] PrecodeOrder = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15
    ];

    private static readonly byte[] BitRev8 = new byte[256];
    private static readonly byte[] LenSlot = new byte[259];
    private static readonly byte[] DistSlot = new byte[512];
    private static readonly uint[] CrcTab = new uint[256];
    private static readonly uint[] FixedLitLen = new uint[512];
    private static readonly uint[] FixedDist = new uint[32];

    static Deflate()
    {
        for (int i = 0; i < 256; i++)
        {
            int r = 0;
            for (int b = 0; b < 8; b++) r = (r << 1) | ((i >> b) & 1);
            BitRev8[i] = (byte)r;
            uint c = (uint)i;
            for (int k = 0; k < 8; k++) c = (c & 1u) != 0 ? 0xedb88320u ^ (c >> 1) : (c >> 1);
            CrcTab[i] = c;
        }
        for (int slot = 0; slot < 28; slot++)
        {
            int span = 1 << LenExtra[slot];
            for (int j = 0; j < span; j++) LenSlot[LenBase[slot] + j] = (byte)slot;
        }
        LenSlot[258] = 28;
        for (int slot = 0; slot < 30; slot++)
        {
            int baseOff = DistBase[slot] - 1;
            int span = 1 << DistExtra[slot];
            if (slot < 16)
            {
                for (int j = 0; j < span; j++) DistSlot[baseOff + j] = (byte)slot;
            }
            else
            {
                int start = baseOff >> 7, end = (baseOff + span - 1) >> 7;
                for (int k = start; k <= end; k++) DistSlot[256 + k] = (byte)slot;
            }
        }
        Span<byte> fixedLL = stackalloc byte[288];
        Span<byte> fixedD = stackalloc byte[32];
        fixedLL[..144].Fill(8);
        fixedLL[144..256].Fill(9);
        fixedLL[256..280].Fill(7);
        fixedLL[280..288].Fill(8);
        fixedD.Fill(5);
        BuildDecodeTable(fixedLL, 9, true, FixedLitLen);
        BuildDecodeTable(fixedD, 5, false, FixedDist);
    }

    public static int MaxCompressedSize(int srcLen) => srcLen + (srcLen / BlockSize + 2) * 16 + 128;

    public static uint Crc32(ReadOnlySpan<byte> data)
    {
        uint c = 0xffffffffu;
        foreach (byte b in data) c = CrcTab[(c ^ b) & 0xffu] ^ (c >> 8);
        return ~c;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static ushort BitRevN(ushort code, int n)
    {
        int r = (BitRev8[code & 0xff] << 8) | BitRev8[(code >> 8) & 0xff];
        return (ushort)(r >> (16 - n));
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static int Hash4(uint v) => (int)((v * 0x1e35a7bdu) >> (32 - HashBits));

    private static void BuildHuffmanCodes(ReadOnlySpan<uint> freqs, int maxBits, Span<byte> lens, Span<ushort> codes)
    {
        lens.Clear();
        codes.Clear();
        Span<ushort> syms = stackalloc ushort[288];
        int active = 0;
        for (int s = 0; s < freqs.Length; s++)
        {
            if (freqs[s] > 0) syms[active++] = (ushort)s;
        }
        if (active == 0) return;
        if (active == 1)
        {
            int s0 = syms[0];
            int s1 = s0 == 0 ? 1 : 0;
            lens[s0] = 1;
            lens[s1] = 1;
            codes[0] = 0;
            codes[Math.Max(s0, s1)] = 1;
            return;
        }

        for (int gap = active >> 1; gap > 0; gap >>= 1)
        {
            for (int i = gap; i < active; i++)
            {
                ushort cur = syms[i];
                uint cf = freqs[cur];
                int j = i;
                while (j >= gap)
                {
                    ushort p = syms[j - gap];
                    uint pf = freqs[p];
                    if (pf < cf || (pf == cf && p < cur)) break;
                    syms[j] = p;
                    j -= gap;
                }
                syms[j] = cur;
            }
        }

        Span<ulong> weight = stackalloc ulong[576];
        Span<ushort> parent = stackalloc ushort[576];
        Span<byte> depth = stackalloc byte[576];
        for (int i = 0; i < active; i++) weight[i] = freqs[syms[i]];

        int leafI = 0, nodeI = active;
        for (int k = 0; k < active - 1; k++)
        {
            int internalNode = active + k;
            int a = (leafI < active && (nodeI >= internalNode || weight[leafI] <= weight[nodeI])) ? leafI++ : nodeI++;
            int b = (leafI < active && (nodeI >= internalNode || weight[leafI] <= weight[nodeI])) ? leafI++ : nodeI++;
            weight[internalNode] = weight[a] + weight[b];
            parent[a] = (ushort)internalNode;
            parent[b] = (ushort)internalNode;
        }

        int root = 2 * active - 2;
        depth[root] = 0;
        for (int node = root - 1; node >= 0; node--) depth[node] = (byte)(depth[parent[node]] + 1);

        Span<int> blCount = stackalloc int[16];
        blCount.Clear();
        int overflow = 0;
        for (int i = 0; i < active; i++)
        {
            int d = depth[i];
            if (d > maxBits) { d = maxBits; overflow++; }
            blCount[d]++;
        }

        if (overflow > 0)
        {
            int kraft = 0;
            for (int b = 1; b <= maxBits; b++) kraft += blCount[b] << (maxBits - b);
            int target = 1 << maxBits;
            while (kraft > target)
            {
                int b = maxBits - 1;
                while (blCount[b] == 0) b--;
                blCount[b]--;
                blCount[b + 1] += 2;
                blCount[maxBits]--;
                kraft--;
            }
        }

        int idx = active;
        for (int b = 1; b <= maxBits; b++)
        {
            for (int c = blCount[b]; c > 0; c--) lens[syms[--idx]] = (byte)b;
        }

        Span<ushort> nextCode = stackalloc ushort[16];
        ushort code = 0;
        blCount[0] = 0;
        for (int b = 1; b <= maxBits; b++)
        {
            code = (ushort)((code + blCount[b - 1]) << 1);
            nextCode[b] = code;
        }
        for (int s = 0; s < freqs.Length; s++)
        {
            int l = lens[s];
            if (l > 0) codes[s] = BitRevN(nextCode[l]++, l);
        }
    }

    private ref struct BitWriter(Span<byte> output)
    {
        public Span<byte> Out = output;
        public int Pos = 0;
        public ulong BitBuf = 0;
        public int BitCnt = 0;

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public void Put(ulong val, int nbits)
        {
            BitBuf |= val << BitCnt;
            BitCnt += nbits;
            BinaryPrimitives.WriteUInt64LittleEndian(Out.Slice(Pos, 8), BitBuf);
            int bytes = BitCnt >> 3;
            Pos += bytes;
            BitBuf >>= bytes << 3;
            BitCnt &= 7;
        }

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public void AlignByte()
        {
            if (BitCnt > 0)
            {
                Out[Pos++] = (byte)BitBuf;
                BitBuf = 0;
                BitCnt = 0;
            }
        }
    }

    private static void EmitBlock(ref BitWriter bw, scoped ReadOnlySpan<byte> blockRaw, scoped ReadOnlySpan<uint> tokens,
                                  scoped Span<uint> freqLL, scoped Span<uint> freqD, bool isFinal)
    {
        freqLL[256] = 1;
        Span<byte> llLens = stackalloc byte[288];
        Span<ushort> llCodes = stackalloc ushort[288];
        Span<byte> dLens = stackalloc byte[32];
        Span<ushort> dCodes = stackalloc ushort[32];
        BuildHuffmanCodes(freqLL[..286], 15, llLens[..286], llCodes[..286]);

        bool hasDist = false;
        for (int i = 0; i < 30; i++) if (freqD[i] > 0) { hasDist = true; break; }
        if (!hasDist)
        {
            dLens.Clear(); dCodes.Clear();
            dLens[0] = 1; dLens[1] = 1;
            dCodes[0] = 0; dCodes[1] = 1;
        }
        else
        {
            BuildHuffmanCodes(freqD[..30], 15, dLens[..30], dCodes[..30]);
        }

        int hlit = 286;
        while (hlit > 257 && llLens[hlit - 1] == 0) hlit--;
        int hdist = 30;
        while (hdist > 1 && dLens[hdist - 1] == 0) hdist--;

        Span<byte> combined = stackalloc byte[320];
        llLens[..hlit].CopyTo(combined);
        dLens[..hdist].CopyTo(combined[hlit..]);
        int totalLens = hlit + hdist;

        Span<byte> rleSym = stackalloc byte[320];
        Span<byte> rleExtra = stackalloc byte[320];
        Span<byte> rleEbits = stackalloc byte[320];
        Span<uint> preFreq = stackalloc uint[19];
        preFreq.Clear();
        int rleCnt = 0;
        for (int i = 0; i < totalLens;)
        {
            byte len = combined[i];
            int j = i + 1;
            while (j < totalLens && combined[j] == len) j++;
            int run = j - i;
            i = j;
            if (len == 0)
            {
                while (run >= 11)
                {
                    int n = Math.Min(run, 138);
                    rleSym[rleCnt] = 18; rleExtra[rleCnt] = (byte)(n - 11); rleEbits[rleCnt] = 7;
                    preFreq[18]++; rleCnt++; run -= n;
                }
                if (run >= 3)
                {
                    rleSym[rleCnt] = 17; rleExtra[rleCnt] = (byte)(run - 3); rleEbits[rleCnt] = 3;
                    preFreq[17]++; rleCnt++; run = 0;
                }
                while (run-- > 0)
                {
                    rleSym[rleCnt] = 0; rleExtra[rleCnt] = 0; rleEbits[rleCnt] = 0;
                    preFreq[0]++; rleCnt++;
                }
            }
            else
            {
                rleSym[rleCnt] = len; rleExtra[rleCnt] = 0; rleEbits[rleCnt] = 0;
                preFreq[len]++; rleCnt++; run--;
                while (run >= 3)
                {
                    int n = Math.Min(run, 6);
                    rleSym[rleCnt] = 16; rleExtra[rleCnt] = (byte)(n - 3); rleEbits[rleCnt] = 2;
                    preFreq[16]++; rleCnt++; run -= n;
                }
                while (run-- > 0)
                {
                    rleSym[rleCnt] = len; rleExtra[rleCnt] = 0; rleEbits[rleCnt] = 0;
                    preFreq[len]++; rleCnt++;
                }
            }
        }

        Span<byte> preLens = stackalloc byte[19];
        Span<ushort> preCodes = stackalloc ushort[19];
        BuildHuffmanCodes(preFreq, 7, preLens, preCodes);
        int hclen = 19;
        while (hclen > 4 && preLens[PrecodeOrder[hclen - 1]] == 0) hclen--;

        ulong dynBits = 17UL + (ulong)hclen * 3UL;
        for (int k = 0; k < rleCnt; k++) dynBits += (ulong)(preLens[rleSym[k]] + rleEbits[k]);
        for (int s = 0; s < 286; s++)
        {
            if (freqLL[s] > 0) dynBits += freqLL[s] * (ulong)(llLens[s] + (s >= 257 ? LenExtra[s - 257] : 0));
        }
        for (int s = 0; s < 30; s++)
        {
            if (freqD[s] > 0) dynBits += freqD[s] * (ulong)(dLens[s] + DistExtra[s]);
        }
        ulong padToByte = (ulong)((8 - ((bw.BitCnt + 3) & 7)) & 7);
        ulong storedBits = 35UL + padToByte + (ulong)blockRaw.Length * 8UL;
        ulong bfinal = isFinal ? 1UL : 0UL;

        if (blockRaw.Length <= 65535 && storedBits <= dynBits)
        {
            bw.Put(bfinal, 3);
            bw.AlignByte();
            ushort len16 = (ushort)blockRaw.Length;
            BinaryPrimitives.WriteUInt16LittleEndian(bw.Out.Slice(bw.Pos, 2), len16);
            BinaryPrimitives.WriteUInt16LittleEndian(bw.Out.Slice(bw.Pos + 2, 2), (ushort)~len16);
            bw.Pos += 4;
            blockRaw.CopyTo(bw.Out.Slice(bw.Pos, blockRaw.Length));
            bw.Pos += blockRaw.Length;
            return;
        }

        bw.Put(bfinal | (2UL << 1), 3);
        bw.Put((ulong)((hlit - 257) | ((hdist - 1) << 5) | ((hclen - 4) << 10)), 14);
        for (int i = 0; i < hclen; i++) bw.Put(preLens[PrecodeOrder[i]], 3);
        for (int k = 0; k < rleCnt; k++)
        {
            byte sym = rleSym[k];
            int nl = preLens[sym];
            bw.Put(preCodes[sym] | ((ulong)rleExtra[k] << nl), nl + rleEbits[k]);
        }

        foreach (uint tok in tokens)
        {
            if ((tok & 0x80000000u) == 0)
            {
                bw.Put(llCodes[(int)tok], llLens[(int)tok]);
            }
            else
            {
                int mlen = (int)((tok >> 16) & 0x1ffu);
                int dist = (int)(tok & 0xffffu);
                int lslot = LenSlot[mlen];
                int lsym = 257 + lslot;
                int leb = LenExtra[lslot];
                ulong lex = (ulong)(mlen - LenBase[lslot]);
                int dm1 = dist - 1;
                int dslot = dm1 < 256 ? DistSlot[dm1] : DistSlot[256 + (dm1 >> 7)];
                int deb = DistExtra[dslot];
                ulong dex = (ulong)(dist - DistBase[dslot]);

                int n1 = llLens[lsym];
                int n2 = n1 + leb;
                int n3 = n2 + dLens[dslot];
                ulong packed = llCodes[lsym]
                             | (lex << n1)
                             | ((ulong)dCodes[dslot] << n2)
                             | (dex << n3);
                bw.Put(packed, n3 + deb);
            }
        }
        bw.Put(llCodes[256], llLens[256]);
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static int ExtendMatch(ReadOnlySpan<byte> src, int a, int b, int len, int maxLen)
    {
        while (len + 8 <= maxLen)
        {
            ulong diff = BinaryPrimitives.ReadUInt64LittleEndian(src.Slice(a + len, 8))
                       ^ BinaryPrimitives.ReadUInt64LittleEndian(src.Slice(b + len, 8));
            if (diff != 0) return len + (BitOperations.TrailingZeroCount(diff) >> 3);
            len += 8;
        }
        while (len < maxLen && src[a + len] == src[b + len]) len++;
        return len;
    }

    public static int CompressFast(ReadOnlySpan<byte> src, Span<byte> dst, Scratch scratch)
    {
        int srcLen = src.Length;
        if (dst.Length < MaxCompressedSize(srcLen)) return 0;
        var bw = new BitWriter(dst);
        if (srcLen == 0)
        {
            bw.Put(3, 3);
            bw.Put(0, 7);
            bw.AlignByte();
            return bw.Pos;
        }

        Array.Fill(scratch.Head, (short)-1);
        Span<uint> freqLL = stackalloc uint[288];
        Span<uint> freqD = stackalloc uint[32];
        freqLL.Clear();
        freqD.Clear();
        int blockStart = 0, tokCnt = 0, pos = 0;

        while (pos < srcLen)
        {
            if (pos - blockStart >= BlockSize || tokCnt >= BlockSize)
            {
                EmitBlock(ref bw, src.Slice(blockStart, pos - blockStart), scratch.Tokens.AsSpan(0, tokCnt), freqLL, freqD, false);
                freqLL.Clear();
                freqD.Clear();
                blockStart = pos;
                tokCnt = 0;
            }
            if (pos + 4 <= srcLen)
            {
                uint v = BinaryPrimitives.ReadUInt32LittleEndian(src.Slice(pos, 4));
                int h = Hash4(v);
                short refLow = scratch.Head[h];
                scratch.Head[h] = (short)(pos & 0x7fff);
                if (refLow >= 0)
                {
                    int cand = (pos & ~0x7fff) | (ushort)refLow;
                    if (cand >= pos) cand = (cand >= 0x8000 && pos >= 0x8000) ? cand - 0x8000 : pos;
                    int dist = pos - cand;
                    if (dist >= 1 && dist <= WindowSize && BinaryPrimitives.ReadUInt32LittleEndian(src.Slice(cand, 4)) == v)
                    {
                        int maxL = Math.Min(258, srcLen - pos);
                        int mlen = ExtendMatch(src, pos, cand, 4, maxL);
                        scratch.Tokens[tokCnt++] = 0x80000000u | ((uint)mlen << 16) | (uint)dist;
                        freqLL[257 + LenSlot[mlen]]++;
                        int dm1 = dist - 1;
                        freqD[dm1 < 256 ? DistSlot[dm1] : DistSlot[256 + (dm1 >> 7)]]++;
                        if (pos + mlen + 4 <= srcLen)
                        {
                            int mid = pos + (mlen >> 1);
                            scratch.Head[Hash4(BinaryPrimitives.ReadUInt32LittleEndian(src.Slice(mid, 4)))] = (short)(mid & 0x7fff);
                        }
                        pos += mlen;
                        continue;
                    }
                }
            }
            byte lit = src[pos++];
            scratch.Tokens[tokCnt++] = lit;
            freqLL[lit]++;
        }

        EmitBlock(ref bw, src.Slice(blockStart, pos - blockStart), scratch.Tokens.AsSpan(0, tokCnt), freqLL, freqD, true);
        bw.AlignByte();
        return bw.Pos;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static (int Len, int Dist) FindChainMatch(ReadOnlySpan<byte> src, int pos, short headEntry,
                                                      ushort[] prev, int prevLen, int maxChain, int niceLen)
    {
        int srcLen = src.Length;
        int bestLen = Math.Max(3, prevLen);
        int bestDist = 0;
        int maxL = Math.Min(258, srcLen - pos);
        if (maxL < 4 || bestLen >= maxL || headEntry < 0) return (0, 0);

        int limit = Math.Max(0, pos - WindowSize);
        int cand = (pos & ~0x7fff) | (ushort)headEntry;
        if (cand >= pos)
        {
            if (cand < 0x8000) return (0, 0);
            cand -= 0x8000;
        }

        ushort bestEnd = BinaryPrimitives.ReadUInt16LittleEndian(src.Slice(pos + bestLen - 1, 2));
        uint head4 = BinaryPrimitives.ReadUInt32LittleEndian(src.Slice(pos, 4));

        for (int step = 0; step < maxChain && cand >= limit; step++)
        {
            if (BinaryPrimitives.ReadUInt16LittleEndian(src.Slice(cand + bestLen - 1, 2)) == bestEnd
                && BinaryPrimitives.ReadUInt32LittleEndian(src.Slice(cand, 4)) == head4)
            {
                int mlen = ExtendMatch(src, pos, cand, 4, maxL);
                if (mlen > bestLen)
                {
                    bestLen = mlen;
                    bestDist = pos - cand;
                    if (bestLen >= niceLen || bestLen == maxL) break;
                    bestEnd = BinaryPrimitives.ReadUInt16LittleEndian(src.Slice(pos + bestLen - 1, 2));
                }
            }
            ushort nextLow = prev[cand & 0x7fff];
            if (nextLow == 0xffff) break;
            int prevCand = (cand & ~0x7fff) | nextLow;
            if (prevCand >= cand)
            {
                if (prevCand < 0x8000) break;
                prevCand -= 0x8000;
            }
            if (prevCand == cand) break;
            cand = prevCand;
        }
        return bestDist > 0 ? (bestLen, bestDist) : (0, 0);
    }

    public static int CompressDefault(ReadOnlySpan<byte> src, Span<byte> dst, Scratch scratch)
    {
        int srcLen = src.Length;
        if (dst.Length < MaxCompressedSize(srcLen)) return 0;
        var bw = new BitWriter(dst);
        if (srcLen == 0)
        {
            bw.Put(3, 3);
            bw.Put(0, 7);
            bw.AlignByte();
            return bw.Pos;
        }

        Array.Fill(scratch.Head, (short)-1);
        Array.Fill(scratch.Prev, (ushort)0xffff);
        Span<uint> freqLL = stackalloc uint[288];
        Span<uint> freqD = stackalloc uint[32];
        freqLL.Clear();
        freqD.Clear();
        int blockStart = 0, tokCnt = 0, pos = 0;

        while (pos < srcLen)
        {
            if (pos - blockStart >= BlockSize || tokCnt >= BlockSize)
            {
                EmitBlock(ref bw, src.Slice(blockStart, pos - blockStart), scratch.Tokens.AsSpan(0, tokCnt), freqLL, freqD, false);
                freqLL.Clear();
                freqD.Clear();
                blockStart = pos;
                tokCnt = 0;
            }

            int mlen = 0, mdist = 0;
            if (pos + 4 <= srcLen)
            {
                int h = Hash4(BinaryPrimitives.ReadUInt32LittleEndian(src.Slice(pos, 4)));
                short prevHead = scratch.Head[h];
                scratch.Prev[pos & 0x7fff] = prevHead < 0 ? (ushort)0xffff : (ushort)prevHead;
                scratch.Head[h] = (short)(pos & 0x7fff);
                (mlen, mdist) = FindChainMatch(src, pos, prevHead, scratch.Prev, 3, 24, 64);
            }

            if (mlen >= 4)
            {
                if (mlen < 32 && pos + 5 <= srcLen)
                {
                    int h2 = Hash4(BinaryPrimitives.ReadUInt32LittleEndian(src.Slice(pos + 1, 4)));
                    short ph2 = scratch.Head[h2];
                    var (nextLen, nextDist) = FindChainMatch(src, pos + 1, ph2, scratch.Prev, mlen, 12, 64);
                    if (nextLen > mlen + 1)
                    {
                        byte lit = src[pos++];
                        scratch.Tokens[tokCnt++] = lit;
                        freqLL[lit]++;
                        scratch.Prev[pos & 0x7fff] = ph2 < 0 ? (ushort)0xffff : (ushort)ph2;
                        scratch.Head[h2] = (short)(pos & 0x7fff);
                        mlen = nextLen;
                        mdist = nextDist;
                    }
                }
                scratch.Tokens[tokCnt++] = 0x80000000u | ((uint)mlen << 16) | (uint)mdist;
                freqLL[257 + LenSlot[mlen]]++;
                int dm1 = mdist - 1;
                freqD[dm1 < 256 ? DistSlot[dm1] : DistSlot[256 + (dm1 >> 7)]]++;

                int endIns = pos + mlen;
                pos++;
                while (pos < endIns)
                {
                    if (pos + 4 <= srcLen)
                    {
                        int hk = Hash4(BinaryPrimitives.ReadUInt32LittleEndian(src.Slice(pos, 4)));
                        short ph = scratch.Head[hk];
                        scratch.Prev[pos & 0x7fff] = ph < 0 ? (ushort)0xffff : (ushort)ph;
                        scratch.Head[hk] = (short)(pos & 0x7fff);
                    }
                    pos++;
                }
                continue;
            }
            byte litByte = src[pos++];
            scratch.Tokens[tokCnt++] = litByte;
            freqLL[litByte]++;
        }

        EmitBlock(ref bw, src.Slice(blockStart, pos - blockStart), scratch.Tokens.AsSpan(0, tokCnt), freqLL, freqD, true);
        bw.AlignByte();
        return bw.Pos;
    }

    private static int BuildDecodeTable(ReadOnlySpan<byte> lens, int primaryBits, bool isLitLen, Span<uint> tab)
    {
        Span<int> count = stackalloc int[16];
        count.Clear();
        int maxLen = 0;
        foreach (byte l0 in lens)
        {
            if (l0 > 0)
            {
                if (l0 > 15) return -1;
                count[l0]++;
                if (l0 > maxLen) maxLen = l0;
            }
        }
        int primarySize = 1 << primaryBits;
        tab[..primarySize].Clear();
        if (maxLen == 0) return primarySize;

        Span<int> nextCode = stackalloc int[16];
        int code = 0;
        for (int b = 1; b <= 15; b++)
        {
            code = (code + count[b - 1]) << 1;
            nextCode[b] = code;
        }
        if ((nextCode[maxLen] + count[maxLen]) > (1 << maxLen)) return -1;

        int subAlloc = primarySize;
        for (int s = 0; s < lens.Length; s++)
        {
            int l = lens[s];
            if (l == 0) continue;
            ushort rev = BitRevN((ushort)nextCode[l]++, l);
            uint entry;
            if (isLitLen)
            {
                if (s < 256) entry = ((uint)s << 8) | (uint)l;
                else if (s == 256) entry = (2u << 29) | (uint)l;
                else if (s <= 285)
                {
                    int idx = s - 257;
                    entry = (1u << 29) | ((uint)LenBase[idx] << 8) | ((uint)LenExtra[idx] << 4) | (uint)l;
                }
                else continue;
            }
            else if (s < 30)
            {
                entry = (1u << 29) | ((uint)DistBase[s] << 8) | ((uint)DistExtra[s] << 4) | (uint)l;
            }
            else continue;

            if (l <= primaryBits)
            {
                int step = 1 << l;
                for (int idx = rev; idx < primarySize; idx += step) tab[idx] = entry;
            }
            else
            {
                int pIdx = rev & (primarySize - 1);
                uint pEnt = tab[pIdx];
                int subBase, subBits;
                if ((pEnt & 0x80000000u) == 0)
                {
                    subBits = maxLen - primaryBits;
                    int subSize = 1 << subBits;
                    if (subAlloc + subSize > tab.Length) return -1;
                    subBase = subAlloc;
                    tab.Slice(subBase, subSize).Clear();
                    subAlloc += subSize;
                    tab[pIdx] = 0x80000000u | ((uint)subBase << 8) | ((uint)subBits << 4) | (uint)primaryBits;
                }
                else
                {
                    subBase = (int)((pEnt >> 8) & 0x1fffffu);
                    subBits = (int)((pEnt >> 4) & 15u);
                }
                int subLen = l - primaryBits;
                int step = 1 << subLen;
                int totalSubSize = 1 << subBits;
                for (int idx = rev >> primaryBits; idx < totalSubSize; idx += step) tab[subBase + idx] = entry;
            }
        }
        return subAlloc;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static void Refill(ReadOnlySpan<byte> src, ref int inPos, ref ulong bitBuf, ref int bitCnt)
    {
        if (bitCnt < 56)
        {
            if (inPos + 8 <= src.Length)
            {
                bitBuf |= BinaryPrimitives.ReadUInt64LittleEndian(src.Slice(inPos, 8)) << bitCnt;
                inPos += (63 - bitCnt) >> 3;
                bitCnt |= 56;
            }
            else
            {
                while (bitCnt <= 56 && inPos < src.Length)
                {
                    bitBuf |= (ulong)src[inPos++] << bitCnt;
                    bitCnt += 8;
                }
            }
        }
    }

    public static int Decompress(ReadOnlySpan<byte> src, Span<byte> dst, int outLimit)
    {
        if (outLimit > dst.Length) return -1;
        int srcLen = src.Length;
        int inPos = 0, outPos = 0, bitCnt = 0;
        ulong bitBuf = 0;

        Span<uint> dynLitLen = stackalloc uint[2048];
        Span<uint> dynDist = stackalloc uint[1024];
        Span<uint> preTab = stackalloc uint[128];
        Span<byte> preLens = stackalloc byte[19];
        Span<byte> lens = stackalloc byte[320];

        bool isFinal = false;
        while (!isFinal)
        {
            if (bitCnt < 3) Refill(src, ref inPos, ref bitBuf, ref bitCnt);
            if (bitCnt < 3) return -1;
            isFinal = (bitBuf & 1UL) != 0;
            int btype = (int)((bitBuf >> 1) & 3UL);
            bitBuf >>= 3;
            bitCnt -= 3;

            if (btype == 0)
            {
                int skip = bitCnt & 7;
                bitCnt -= skip;
                inPos -= bitCnt >> 3;
                bitBuf = 0;
                bitCnt = 0;
                if (inPos + 4 > srcLen) return -1;
                ushort blen = BinaryPrimitives.ReadUInt16LittleEndian(src.Slice(inPos, 2));
                ushort nlen = BinaryPrimitives.ReadUInt16LittleEndian(src.Slice(inPos + 2, 2));
                inPos += 4;
                if ((ushort)~blen != nlen) return -1;
                if (inPos + blen > srcLen || outPos + blen > outLimit) return -1;
                src.Slice(inPos, blen).CopyTo(dst.Slice(outPos, blen));
                inPos += blen;
                outPos += blen;
                continue;
            }

            scoped ReadOnlySpan<uint> llTab;
            scoped ReadOnlySpan<uint> dTab;
            int llBits, dBits;

            if (btype == 1)
            {
                llTab = FixedLitLen;
                dTab = FixedDist;
                llBits = 9;
                dBits = 5;
            }
            else if (btype == 2)
            {
                if (bitCnt < 14) Refill(src, ref inPos, ref bitBuf, ref bitCnt);
                if (bitCnt < 14) return -1;
                int hlit = (int)(bitBuf & 31UL) + 257;
                int hdist = (int)((bitBuf >> 5) & 31UL) + 1;
                int hclen = (int)((bitBuf >> 10) & 15UL) + 4;
                bitBuf >>= 14;
                bitCnt -= 14;
                if (hlit > 286 || hdist > 30) return -1;

                preLens.Clear();
                for (int i = 0; i < hclen; i++)
                {
                    if (bitCnt < 3) Refill(src, ref inPos, ref bitBuf, ref bitCnt);
                    if (bitCnt < 3) return -1;
                    preLens[PrecodeOrder[i]] = (byte)(bitBuf & 7UL);
                    bitBuf >>= 3;
                    bitCnt -= 3;
                }
                if (BuildDecodeTable(preLens, 7, true, preTab) < 0) return -1;

                lens.Clear();
                int total = hlit + hdist, idx = 0;
                while (idx < total)
                {
                    if (bitCnt < 15) Refill(src, ref inPos, ref bitBuf, ref bitCnt);
                    uint pe = preTab[(int)(bitBuf & 127UL)];
                    int pb = (int)(pe & 15u);
                    if (pb == 0 || bitCnt < pb) return -1;
                    int sym = (int)((pe >> 8) & 0xffu);
                    bitBuf >>= pb;
                    bitCnt -= pb;
                    if (sym < 16)
                    {
                        lens[idx++] = (byte)sym;
                    }
                    else if (sym == 16)
                    {
                        if (idx == 0 || bitCnt < 2) return -1;
                        int rep = 3 + (int)(bitBuf & 3UL);
                        bitBuf >>= 2; bitCnt -= 2;
                        if (idx + rep > total) return -1;
                        lens.Slice(idx, rep).Fill(lens[idx - 1]);
                        idx += rep;
                    }
                    else if (sym == 17)
                    {
                        if (bitCnt < 3) return -1;
                        int rep = 3 + (int)(bitBuf & 7UL);
                        bitBuf >>= 3; bitCnt -= 3;
                        if (idx + rep > total) return -1;
                        idx += rep;
                    }
                    else
                    {
                        if (bitCnt < 7) return -1;
                        int rep = 11 + (int)(bitBuf & 127UL);
                        bitBuf >>= 7; bitCnt -= 7;
                        if (idx + rep > total) return -1;
                        idx += rep;
                    }
                }
                llBits = 10;
                dBits = 8;
                if (BuildDecodeTable(lens[..hlit], llBits, true, dynLitLen) < 0) return -1;
                if (BuildDecodeTable(lens.Slice(hlit, hdist), dBits, false, dynDist) < 0) return -1;
                llTab = dynLitLen;
                dTab = dynDist;
            }
            else return -1;

            ulong llMask = (1UL << llBits) - 1UL;
            ulong dMask = (1UL << dBits) - 1UL;

            for (;;)
            {
                if (bitCnt < 30) Refill(src, ref inPos, ref bitBuf, ref bitCnt);
                uint entry = llTab[(int)(bitBuf & llMask)];
                if (entry < 0x20000000u)
                {
                    int nb = (int)(entry & 15u);
                    if (nb == 0 || bitCnt < nb || outPos >= outLimit) return -1;
                    dst[outPos++] = (byte)(entry >> 8);
                    bitBuf >>= nb;
                    bitCnt -= nb;
                    entry = llTab[(int)(bitBuf & llMask)];
                    if (entry > 0 && entry < 0x20000000u)
                    {
                        nb = (int)(entry & 15u);
                        if (bitCnt >= nb && outPos < outLimit)
                        {
                            dst[outPos++] = (byte)(entry >> 8);
                            bitBuf >>= nb;
                            bitCnt -= nb;
                        }
                    }
                    continue;
                }
                if ((entry & 0x80000000u) != 0)
                {
                    int subBase = (int)((entry >> 8) & 0x1fffffu);
                    int subBits = (int)((entry >> 4) & 15u);
                    entry = llTab[subBase + (int)((bitBuf >> llBits) & ((1UL << subBits) - 1UL))];
                    if (entry < 0x20000000u)
                    {
                        int nb = (int)(entry & 15u);
                        if (nb == 0 || bitCnt < nb || outPos >= outLimit) return -1;
                        dst[outPos++] = (byte)(entry >> 8);
                        bitBuf >>= nb;
                        bitCnt -= nb;
                        continue;
                    }
                }
                int nb2 = (int)(entry & 15u);
                if (nb2 == 0 || bitCnt < nb2) return -1;
                bitBuf >>= nb2;
                bitCnt -= nb2;
                if ((entry & 0x40000000u) != 0) break;

                int leb = (int)((entry >> 4) & 15u);
                if (bitCnt < leb + 28) Refill(src, ref inPos, ref bitBuf, ref bitCnt);
                if (bitCnt < leb) return -1;
                int mlen = (int)((entry >> 8) & 0x1fffffu) + (int)(bitBuf & ((1UL << leb) - 1UL));
                bitBuf >>= leb;
                bitCnt -= leb;

                uint de = dTab[(int)(bitBuf & dMask)];
                if ((de & 0x80000000u) != 0)
                {
                    int subBase = (int)((de >> 8) & 0x1fffffu);
                    int subBits = (int)((de >> 4) & 15u);
                    de = dTab[subBase + (int)((bitBuf >> dBits) & ((1UL << subBits) - 1UL))];
                }
                int dnb = (int)(de & 15u);
                int deb = (int)((de >> 4) & 15u);
                if (dnb == 0) return -1;
                if (bitCnt < dnb + deb)
                {
                    Refill(src, ref inPos, ref bitBuf, ref bitCnt);
                    if (bitCnt < dnb + deb) return -1;
                }
                bitBuf >>= dnb;
                int dist = (int)((de >> 8) & 0x1fffffu) + (int)(bitBuf & ((1UL << deb) - 1UL));
                bitBuf >>= deb;
                bitCnt -= dnb + deb;

                if (dist == 0 || dist > outPos || outPos + mlen > outLimit) return -1;
                if (dist >= 8 && outPos + mlen + 8 <= dst.Length)
                {
                    int srcBase = outPos - dist;
                    for (int copied = 0; copied < mlen; copied += 8)
                    {
                        ulong w = BinaryPrimitives.ReadUInt64LittleEndian(dst.Slice(srcBase + copied, 8));
                        BinaryPrimitives.WriteUInt64LittleEndian(dst.Slice(outPos + copied, 8), w);
                    }
                }
                else if (dist == 1)
                {
                    dst.Slice(outPos, mlen).Fill(dst[outPos - 1]);
                }
                else
                {
                    for (int k = 0; k < mlen; k++) dst[outPos + k] = dst[outPos - dist + k];
                }
                outPos += mlen;
            }
        }
        return outPos;
    }
}
