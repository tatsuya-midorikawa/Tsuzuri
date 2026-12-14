using System.Diagnostics;
using System.Globalization;
using System.Text;

namespace RegexBench;

public static class Program
{
    private static readonly byte[] PatPrefilter = Encoding.UTF8.GetBytes(@"\b(?:ERROR|WARN|FATAL|CRITICAL|TIMEOUT|REFUSED)\b");
    private static readonly byte[] PatDfa       = Encoding.UTF8.GetBytes(@"[a-z]{3,12}_[a-z]{3,12}(?:_[0-9]{1,4})?");
    private static readonly byte[] PatCaptures  = Encoding.UTF8.GetBytes(@"\[(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})Z\]\s+(INFO|WARN|ERROR)\s+svc=([a-z0-9-]+)\s+lat=(\d+)us");

    private static long _sink;

    private static string FmtMs(double[] vals) =>
        "[" + string.Join(",", vals.Select(v => v.ToString("F6", CultureInfo.InvariantCulture))) + "]";

    private static (int val, int next) ReadUint(byte[] buf, int p, byte delim)
    {
        int v = 0;
        while (p < buf.Length && buf[p] != delim) v = v * 10 + (buf[p++] - '0');
        return (v, p + 1);
    }

    private static int RunCheck(string bundlePath, string outPath)
    {
        byte[] buf = File.ReadAllBytes(bundlePath);
        var sb = new StringBuilder();
        var (numCases, p) = ReadUint(buf, 0, (byte)'\n');

        for (int c = 0; c < numCases; c++)
        {
            bool isFind = buf[p] == 'f';
            while (p < buf.Length && buf[p] != ' ') p++;
            p++;
            var (plen, p1) = ReadUint(buf, p, (byte)' ');
            var (tlen, p2) = ReadUint(buf, p1, (byte)'\n');
            ReadOnlySpan<byte> pat = buf.AsSpan(p2, plen);
            int tstart = p2 + plen + 1;
            ReadOnlySpan<byte> text = buf.AsSpan(tstart, tlen);
            p = tstart + tlen + 1;

            var re = CompiledRegex.Compile(pat);
            var sc = new Scratch(re);
            if (isFind)
            {
                List<(int s, int e)> spans = [];
                int pos = 0;
                while (pos <= tlen && re.FindAt(text, pos, sc, out int s, out int e))
                {
                    spans.Add((s, e));
                    pos = e > s ? e : s + 1;
                }
                sb.Append(spans.Count);
                foreach (var (s, e) in spans) sb.Append(' ').Append(s).Append(':').Append(e);
                sb.Append('\n');
            }
            else
            {
                int ng = re.NumGroups;
                List<int[]> matches = [];
                int[] slots = new int[CompiledRegex.MaxGroups * 2];
                int pos = 0;
                while (pos <= tlen && re.CapturesAt(text, pos, sc, slots))
                {
                    matches.Add(slots[..(ng * 2)].ToArray());
                    int s = slots[0], e = slots[1];
                    pos = e > s ? e : s + 1;
                }
                sb.Append(matches.Count);
                foreach (var m in matches)
                {
                    sb.Append(' ');
                    for (int g = 0; g < ng; g++)
                    {
                        if (g > 0) sb.Append(',');
                        sb.Append(m[2 * g]).Append(':').Append(m[2 * g + 1]);
                    }
                }
                sb.Append('\n');
            }
        }
        File.WriteAllBytes(outPath, Encoding.ASCII.GetBytes(sb.ToString()));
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
                bool isCaps = args[1] == "captures";
                byte[] text = File.ReadAllBytes(args[2]);
                int expected = int.Parse(args[3], CultureInfo.InvariantCulture);
                var re = CompiledRegex.Compile(isCaps ? PatCaptures : PatDfa);
                var sc = new Scratch(re);
                var (cnt, csum) = re.ScanStats(text, sc, isCaps);
                if (cnt != expected) return 1;
                Volatile.Write(ref _sink, csum ^ cnt);
                return 0;
            }

            case "bench":
            {
                if (args.Length != 4) return 2;
                byte[] text = File.ReadAllBytes(args[1]);
                int warmups = int.Parse(args[2], CultureInfo.InvariantCulture);
                int samples = int.Parse(args[3], CultureInfo.InvariantCulture);

                var rePre = CompiledRegex.Compile(PatPrefilter);
                var reDfa = CompiledRegex.Compile(PatDfa);
                var reCap = CompiledRegex.Compile(PatCaptures);
                var scPre = new Scratch(rePre);
                var scDfa = new Scratch(reDfa);
                var scCap = new Scratch(reCap);

                double[] tPre = new double[samples], tDfa = new double[samples], tCap = new double[samples];
                (int cnt, uint sum) rPre = default, rDfa = default, rCap = default;
                double tickMs = 1000.0 / Stopwatch.Frequency;

                for (int i = -warmups; i < samples; i++)
                {
                    long t0 = Stopwatch.GetTimestamp();
                    rPre = rePre.ScanStats(text, scPre, false);
                    long t1 = Stopwatch.GetTimestamp();
                    Volatile.Write(ref _sink, rPre.sum);
                    if (i >= 0) tPre[i] = (t1 - t0) * tickMs;
                }
                for (int i = -warmups; i < samples; i++)
                {
                    long t0 = Stopwatch.GetTimestamp();
                    rDfa = reDfa.ScanStats(text, scDfa, false);
                    long t1 = Stopwatch.GetTimestamp();
                    Volatile.Write(ref _sink, rDfa.sum);
                    if (i >= 0) tDfa[i] = (t1 - t0) * tickMs;
                }
                for (int i = -warmups; i < samples; i++)
                {
                    long t0 = Stopwatch.GetTimestamp();
                    rCap = reCap.ScanStats(text, scCap, true);
                    long t1 = Stopwatch.GetTimestamp();
                    Volatile.Write(ref _sink, rCap.sum);
                    if (i >= 0) tCap[i] = (t1 - t0) * tickMs;
                }

                Console.WriteLine(
                    $"{{\"raw_bytes\":{text.Length},\"prefilter_matches\":{rPre.cnt},\"prefilter_checksum\":{rPre.sum}," +
                    $"\"dfa_matches\":{rDfa.cnt},\"dfa_checksum\":{rDfa.sum},\"captures_matches\":{rCap.cnt},\"captures_checksum\":{rCap.sum}," +
                    $"\"prefilter_ms\":{FmtMs(tPre)},\"dfa_ms\":{FmtMs(tDfa)},\"captures_ms\":{FmtMs(tCap)}}}");
                return 0;
            }
            default:
                return 2;
        }
    }
}
