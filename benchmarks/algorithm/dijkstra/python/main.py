from __future__ import annotations

import json
import pathlib
import sys
import time

from dijkstra import Graph, Scratch, query_bidir, query_sssp, run_bidir_batch, run_sssp_batch


def _read_uint(buf: bytes, p: int, delim: int) -> tuple[int, int]:
    end = buf.index(delim, p)
    return int(buf[p:end]), end + 1


def run_check(bundle_path: str, out_path: str) -> int:
    buf = pathlib.Path(bundle_path).read_bytes()
    num_cases, p = _read_uint(buf, 0, 10)
    lines: list[str] = []

    for _ in range(num_cases):
        sp0 = buf.index(32, p)
        mode = buf[p:sp0]
        src_id, p = _read_uint(buf, sp0 + 1, 32)
        dst_id, p = _read_uint(buf, p, 32)
        clen, p = _read_uint(buf, p, 10)
        csv = buf[p : p + clen]
        p += clen + 1

        g = Graph(csv)
        sc = Scratch(g)
        if mode == b"sssp":
            dist, _vis, route = query_sssp(g, sc, src_id, dst_id)
        else:
            dist, route = query_bidir(g, sc, src_id, dst_id)

        if dist < 0:
            lines.append("UNREACHABLE")
        else:
            hops = max(len(route) - 1, 0)
            lines.append(f"{dist} {hops} {'->'.join(map(str, route))}")

    pathlib.Path(out_path).write_text("\n".join(lines) + "\n", encoding="utf-8")
    return 0


def main() -> int:
    args = sys.argv[1:]
    if not args:
        return 2
    cmd = args[0]

    if cmd == "check":
        if len(args) != 3:
            return 2
        return run_check(args[1], args[2])

    if cmd == "rss":
        if len(args) != 4:
            return 2
        csv = pathlib.Path(args[2]).read_bytes()
        expected = int(args[3])
        g = Graph(csv)
        sc = Scratch(g)
        primary, _csum, _racc = run_sssp_batch(g, sc) if args[1] == "sssp" else run_bidir_batch(g, sc)
        return 0 if primary == expected else 1

    if cmd == "bench":
        if len(args) != 4:
            return 2
        csv = pathlib.Path(args[1]).read_bytes()
        warmups = int(args[2])
        samples = int(args[3])

        t_build: list[float] = []
        t_sssp: list[float] = []
        t_bidir: list[float] = []

        g: Graph | None = None
        for i in range(-warmups, samples):
            t0 = time.perf_counter()
            g = Graph(csv)
            dt = (time.perf_counter() - t0) * 1000.0
            if i >= 0:
                t_build.append(round(dt, 6))
        assert g is not None

        build_csum = g.checksum()
        sc = Scratch(g)
        r_sssp = (0, 0, 0)
        r_bidir = (0, 0, 0)

        for i in range(-warmups, samples):
            t0 = time.perf_counter()
            r_sssp = run_sssp_batch(g, sc)
            dt = (time.perf_counter() - t0) * 1000.0
            if i >= 0:
                t_sssp.append(round(dt, 6))

        for i in range(-warmups, samples):
            t0 = time.perf_counter()
            r_bidir = run_bidir_batch(g, sc)
            dt = (time.perf_counter() - t0) * 1000.0
            if i >= 0:
                t_bidir.append(round(dt, 6))

        print(
            json.dumps(
                {
                    "raw_bytes": len(csv),
                    "num_nodes": g.num_nodes,
                    "num_edges": g.num_edges,
                    "build_checksum": build_csum,
                    "sssp_visited": r_sssp[0],
                    "sssp_checksum": r_sssp[1],
                    "bidir_reachable": r_bidir[0],
                    "bidir_checksum": r_bidir[1],
                    "build_ms": t_build,
                    "sssp_ms": t_sssp,
                    "bidir_ms": t_bidir,
                }
            )
        )
        return 0

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
