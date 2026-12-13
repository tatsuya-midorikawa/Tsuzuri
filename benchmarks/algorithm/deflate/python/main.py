import json
import pathlib
import sys
import time
import deflate


def main() -> int:
    args = sys.argv[1:]
    if not args:
        return 2
    cmd = args[0]
    sink = 0

    if cmd == "check":
        if len(args) != 6:
            return 2
        raw = pathlib.Path(args[1]).read_bytes()
        can = pathlib.Path(args[4]).read_bytes()
        cap = deflate.max_compressed_size(len(raw))
        out_fast = bytearray(cap)
        out_def = bytearray(cap)
        out_dec = bytearray(len(raw) + 16)
        sc = deflate.Scratch()

        fn_len = deflate.compress_fast(raw, out_fast, sc)
        dn_len = deflate.compress_default(raw, out_def, sc)
        dec_len = deflate.decompress(can, out_dec, len(raw))
        if fn_len <= 0 or dn_len <= 0 or dec_len != len(raw):
            return 1

        pathlib.Path(args[2]).write_bytes(out_fast[:fn_len])
        pathlib.Path(args[3]).write_bytes(out_def[:dn_len])
        pathlib.Path(args[5]).write_bytes(out_dec[:dec_len])
        return 0

    if cmd == "rss":
        if len(args) != 4:
            return 2
        mode = args[1]
        in_buf = pathlib.Path(args[2]).read_bytes()
        expected = int(args[3])
        if mode == "decompress":
            out = bytearray(expected + 16)
            n = deflate.decompress(in_buf, out, expected)
            if n != expected:
                return 1
            if n > 0:
                sink ^= out[n >> 1]
        else:
            out = bytearray(deflate.max_compressed_size(len(in_buf)))
            sc = deflate.Scratch()
            n = (
                deflate.compress_fast(in_buf, out, sc)
                if mode == "fast"
                else deflate.compress_default(in_buf, out, sc)
            )
            if n <= 0:
                return 1
            sink ^= out[n >> 1] ^ n
        if sink == -1:
            print(sink, file=sys.stderr)
        return 0

    if cmd == "bench":
        if len(args) != 5:
            return 2
        raw = pathlib.Path(args[1]).read_bytes()
        can = pathlib.Path(args[2]).read_bytes()
        warmups = int(args[3])
        samples = int(args[4])

        cap = deflate.max_compressed_size(len(raw))
        out_fast = bytearray(cap)
        out_def = bytearray(cap)
        out_dec = bytearray(len(raw) + 16)
        sc = deflate.Scratch()

        fn_len = deflate.compress_fast(raw, out_fast, sc)
        if deflate.decompress(bytes(out_fast[:fn_len]), out_dec, len(raw)) != len(raw) or out_dec[: len(raw)] != raw:
            return 1
        dn_len = deflate.compress_default(raw, out_def, sc)
        if deflate.decompress(bytes(out_def[:dn_len]), out_dec, len(raw)) != len(raw) or out_dec[: len(raw)] != raw:
            return 1
        if deflate.decompress(can, out_dec, len(raw)) != len(raw) or out_dec[: len(raw)] != raw:
            return 1

        t_fast: list[float] = []
        t_def: list[float] = []
        t_dec: list[float] = []

        for i in range(-warmups, samples):
            t0 = time.perf_counter_ns()
            n = deflate.compress_fast(raw, out_fast, sc)
            dt = (time.perf_counter_ns() - t0) / 1_000_000.0
            sink ^= out_fast[n >> 1] ^ n
            if i >= 0:
                t_fast.append(round(dt, 6))

        for i in range(-warmups, samples):
            t0 = time.perf_counter_ns()
            n = deflate.compress_default(raw, out_def, sc)
            dt = (time.perf_counter_ns() - t0) / 1_000_000.0
            sink ^= out_def[n >> 1] ^ n
            if i >= 0:
                t_def.append(round(dt, 6))

        for i in range(-warmups, samples):
            t0 = time.perf_counter_ns()
            n = deflate.decompress(can, out_dec, len(raw))
            dt = (time.perf_counter_ns() - t0) / 1_000_000.0
            if n != len(raw):
                return 1
            if n > 0:
                sink ^= out_dec[n >> 1]
            if i >= 0:
                t_dec.append(round(dt, 6))

        if sink == -1:
            print(sink, file=sys.stderr)
        print(
            json.dumps(
                {
                    "raw_bytes": len(raw),
                    "raw_crc32": deflate.crc32(raw),
                    "fast_compressed_bytes": fn_len,
                    "default_compressed_bytes": dn_len,
                    "compress_fast_ms": t_fast,
                    "compress_default_ms": t_def,
                    "decompress_ms": t_dec,
                }
            )
        )
        return 0

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
