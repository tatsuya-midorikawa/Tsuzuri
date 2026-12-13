using System.Diagnostics;
using System.Globalization;

namespace DeflateBench;

public static class Program
{
    private static long _sink;

    private static string FmtMs(double[] vals) =>
        "[" + string.Join(",", vals.Select(v => v.ToString("F6", CultureInfo.InvariantCulture))) + "]";

    public static int Main(string[] args)
    {
        if (args.Length < 1) return 2;
        switch (args[0])
        {
            case "check":
            {
                if (args.Length != 6) return 2;
                byte[] raw = File.ReadAllBytes(args[1]);
                byte[] can = File.ReadAllBytes(args[4]);
                int cap = Deflate.MaxCompressedSize(raw.Length);
                byte[] outFast = new byte[cap];
                byte[] outDef = new byte[cap];
                byte[] outDec = new byte[raw.Length + 16];
                var scratch = new Scratch();

                int fnLen = Deflate.CompressFast(raw, outFast, scratch);
                int dnLen = Deflate.CompressDefault(raw, outDef, scratch);
                int decLen = Deflate.Decompress(can, outDec, raw.Length);
                if (fnLen == 0 || dnLen == 0 || decLen != raw.Length) return 1;

                File.WriteAllBytes(args[2], outFast.AsSpan(0, fnLen).ToArray());
                File.WriteAllBytes(args[3], outDef.AsSpan(0, dnLen).ToArray());
                File.WriteAllBytes(args[5], outDec.AsSpan(0, decLen).ToArray());
                return 0;
            }
            case "rss":
            {
                if (args.Length != 4) return 2;
                string mode = args[1];
                byte[] inBuf = File.ReadAllBytes(args[2]);
                int expected = int.Parse(args[3], CultureInfo.InvariantCulture);
                if (mode == "decompress")
                {
                    byte[] output = new byte[expected + 16];
                    int n = Deflate.Decompress(inBuf, output, expected);
                    if (n != expected) return 1;
                    if (n > 0) Volatile.Write(ref _sink, output[n >> 1]);
                }
                else
                {
                    byte[] output = new byte[Deflate.MaxCompressedSize(inBuf.Length)];
                    var scratch = new Scratch();
                    int n = mode == "fast"
                        ? Deflate.CompressFast(inBuf, output, scratch)
                        : Deflate.CompressDefault(inBuf, output, scratch);
                    if (n == 0) return 1;
                    Volatile.Write(ref _sink, output[n >> 1] ^ n);
                }
                return 0;
            }
            case "bench":
            {
                if (args.Length != 5) return 2;
                byte[] raw = File.ReadAllBytes(args[1]);
                byte[] can = File.ReadAllBytes(args[2]);
                int warmups = int.Parse(args[3], CultureInfo.InvariantCulture);
                int samples = int.Parse(args[4], CultureInfo.InvariantCulture);

                int cap = Deflate.MaxCompressedSize(raw.Length);
                byte[] outFast = new byte[cap];
                byte[] outDef = new byte[cap];
                byte[] outDec = new byte[raw.Length + 16];
                var scratch = new Scratch();

                int fnLen = Deflate.CompressFast(raw, outFast, scratch);
                if (Deflate.Decompress(outFast.AsSpan(0, fnLen), outDec, raw.Length) != raw.Length
                    || !outDec.AsSpan(0, raw.Length).SequenceEqual(raw)) return 1;

                int dnLen = Deflate.CompressDefault(raw, outDef, scratch);
                if (Deflate.Decompress(outDef.AsSpan(0, dnLen), outDec, raw.Length) != raw.Length
                    || !outDec.AsSpan(0, raw.Length).SequenceEqual(raw)) return 1;

                if (Deflate.Decompress(can, outDec, raw.Length) != raw.Length
                    || !outDec.AsSpan(0, raw.Length).SequenceEqual(raw)) return 1;

                double[] tFast = new double[samples];
                double[] tDef = new double[samples];
                double[] tDec = new double[samples];

                for (int i = -warmups; i < samples; i++)
                {
                    long t0 = Stopwatch.GetTimestamp();
                    int n = Deflate.CompressFast(raw, outFast, scratch);
                    double dt = Stopwatch.GetElapsedTime(t0).TotalMilliseconds;
                    Volatile.Write(ref _sink, outFast[n >> 1] ^ n);
                    if (i >= 0) tFast[i] = dt;
                }
                for (int i = -warmups; i < samples; i++)
                {
                    long t0 = Stopwatch.GetTimestamp();
                    int n = Deflate.CompressDefault(raw, outDef, scratch);
                    double dt = Stopwatch.GetElapsedTime(t0).TotalMilliseconds;
                    Volatile.Write(ref _sink, outDef[n >> 1] ^ n);
                    if (i >= 0) tDef[i] = dt;
                }
                for (int i = -warmups; i < samples; i++)
                {
                    long t0 = Stopwatch.GetTimestamp();
                    int n = Deflate.Decompress(can, outDec, raw.Length);
                    double dt = Stopwatch.GetElapsedTime(t0).TotalMilliseconds;
                    if (n != raw.Length) return 1;
                    if (n > 0) Volatile.Write(ref _sink, outDec[n >> 1]);
                    if (i >= 0) tDec[i] = dt;
                }

                uint crc = Deflate.Crc32(raw);
                Console.WriteLine(
                    $"{{\"raw_bytes\":{raw.Length},\"raw_crc32\":{crc},\"fast_compressed_bytes\":{fnLen},\"default_compressed_bytes\":{dnLen},\"compress_fast_ms\":{FmtMs(tFast)},\"compress_default_ms\":{FmtMs(tDef)},\"decompress_ms\":{FmtMs(tDec)}}}");
                return 0;
            }
            default:
                return 2;
        }
    }
}
