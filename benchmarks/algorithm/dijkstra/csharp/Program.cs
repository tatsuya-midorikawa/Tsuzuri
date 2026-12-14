using System.Diagnostics;
using System.Globalization;
using System.Text;
using DijkstraBench;

static class Program
{
    private static volatile int Sink;

    private static (int Val, int Next) ReadUint(ReadOnlySpan<byte> buf, int p, byte delim)
    {
        int v = 0;
        while (p < buf.Length && buf[p] != delim)
            v = v * 10 + (buf[p++] - '0');
        return (v, p + 1);
    }

    private static string FmtMs(double[] vals)
    {
        var sb = new StringBuilder("[");
        for (int i = 0; i < vals.Length; i++)
        {
            if (i > 0) sb.Append(',');
            sb.Append(vals[i].ToString("F6", CultureInfo.InvariantCulture));
        }
        sb.Append(']');
        return sb.ToString();
    }

    private static int RunCheck(string bundlePath, string outPath)
    {
        byte[] buf = File.ReadAllBytes(bundlePath);
        var sb = new StringBuilder(4096);
        var (numCases, p) = ReadUint(buf, 0, (byte)'\n');

        for (int c = 0; c < numCases; c++)
        {
            bool isSssp = buf[p] == (byte)'s';
            while (p < buf.Length && buf[p] != (byte)' ') p++;
            p++;
            var (srcId, p1) = ReadUint(buf, p, (byte)' ');
            var (dstId, p2) = ReadUint(buf, p1, (byte)' ');
            var (clen, p3) = ReadUint(buf, p2, (byte)'\n');
            var csv = buf.AsSpan(p3, clen);
            p = p3 + clen + 1;

            var g = Graph.Build(csv);
            var sc = new Scratch(g);
            int dist, rlen;
            if (isSssp)
            {
                (dist, _, rlen) = Graph.QuerySssp(g, sc, srcId, dstId);
            }
            else
            {
                (dist, rlen) = Graph.QueryBidir(g, sc, srcId, dstId);
            }

            if (dist < 0)
            {
                sb.Append("UNREACHABLE\n");
            }
            else
            {
                int hops = rlen > 0 ? rlen - 1 : 0;
                sb.Append(dist).Append(' ').Append(hops).Append(' ');
                for (int i = 0; i < rlen; i++)
                {
                    if (i > 0) sb.Append("->");
                    sb.Append(sc.Route[i]);
                }
                sb.Append('\n');
            }
        }
        File.WriteAllText(outPath, sb.ToString(), new UTF8Encoding(false));
        return 0;
    }

    public static int Main(string[] args)
    {
        if (args.Length < 1) return 2;
        switch (args[0])
        {
            case "check":
                return args.Length == 3 ? RunCheck(args[1], args[2]) : 2;
            case "rss":
            {
                if (args.Length != 4) return 2;
                byte[] csv = File.ReadAllBytes(args[2]);
                long expected = long.Parse(args[3], CultureInfo.InvariantCulture);
                var g = Graph.Build(csv);
                var sc = new Scratch(g);
                var (metric, csum, racc) = args[1] == "sssp"
                    ? Graph.RunSsspBatch(g, sc)
                    : Graph.RunBidirBatch(g, sc);
                Sink ^= (int)csum ^ racc;
                return metric == expected ? 0 : 1;
            }
            case "bench":
            {
                if (args.Length != 4) return 2;
                byte[] csv = File.ReadAllBytes(args[1]);
                int warmups = int.Parse(args[2], CultureInfo.InvariantCulture);
                int samples = int.Parse(args[3], CultureInfo.InvariantCulture);

                var tBuild = new double[samples];
                var tSssp = new double[samples];
                var tBidir = new double[samples];

                Graph g = null!;
                for (int i = -warmups; i < samples; i++)
                {
                    long t0 = Stopwatch.GetTimestamp();
                    g = Graph.Build(csv);
                    double dt = Stopwatch.GetElapsedTime(t0).TotalMilliseconds;
                    Sink ^= g.NumNodes ^ g.NumEdges;
                    if (i >= 0) tBuild[i] = dt;
                }
                uint buildCsum = g.Checksum();
                var sc = new Scratch(g);

                (long Primary, uint Checksum, int RouteAcc) rSssp = default, rBidir = default;
                for (int i = -warmups; i < samples; i++)
                {
                    long t0 = Stopwatch.GetTimestamp();
                    rSssp = Graph.RunSsspBatch(g, sc);
                    double dt = Stopwatch.GetElapsedTime(t0).TotalMilliseconds;
                    Sink ^= (int)rSssp.Checksum ^ rSssp.RouteAcc;
                    if (i >= 0) tSssp[i] = dt;
                }
                for (int i = -warmups; i < samples; i++)
                {
                    long t0 = Stopwatch.GetTimestamp();
                    rBidir = Graph.RunBidirBatch(g, sc);
                    double dt = Stopwatch.GetElapsedTime(t0).TotalMilliseconds;
                    Sink ^= (int)rBidir.Checksum ^ rBidir.RouteAcc;
                    if (i >= 0) tBidir[i] = dt;
                }

                Console.WriteLine(
                    string.Create(CultureInfo.InvariantCulture,
                        $"{{\"raw_bytes\":{csv.Length},\"num_nodes\":{g.NumNodes},\"num_edges\":{g.NumEdges},\"build_checksum\":{buildCsum},\"sssp_visited\":{rSssp.Primary},\"sssp_checksum\":{rSssp.Checksum},\"bidir_reachable\":{rBidir.Primary},\"bidir_checksum\":{rBidir.Checksum},\"build_ms\":{FmtMs(tBuild)},\"sssp_ms\":{FmtMs(tSssp)},\"bidir_ms\":{FmtMs(tBidir)}}}"));
                return 0;
            }
            default:
                return 2;
        }
    }
}
