from __future__ import annotations

import json
import sys
import time
from regex_engine import CompiledRegex, Scratch

PAT_PREFILTER = br"\b(?:ERROR|WARN|FATAL|CRITICAL|TIMEOUT|REFUSED)\b"
PAT_DFA = br"[a-z]{3,12}_[a-z]{3,12}(?:_[0-9]{1,4})?"
PAT_CAPTURES = br"\[(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})Z\]\s+(INFO|WARN|ERROR)\s+svc=([a-z0-9-]+)\s+lat=(\d+)us"


def _read_uint(buf: bytes, p: int, delim: int) -> tuple[int, int]:
    end = buf.index(delim, p)
    return int(buf[p:end]), end + 1


def _run_check(bundle_path: str, out_path: str) -> int:
    with open(bundle_path, "rb") as f:
        buf = f.read()
    num_cases, p = _read_uint(buf, 0, 10)
    lines: list[str] = []

    for _ in range(num_cases):
        is_find = buf[p] == 102
        p = buf.index(32, p) + 1
        plen, p1 = _read_uint(buf, p, 32)
        tlen, p2 = _read_uint(buf, p1, 10)
        pat = buf[p2 : p2 + plen]
        tstart = p2 + plen + 1
        text = buf[tstart : tstart + tlen]
        p = tstart + tlen + 1

        re_obj = CompiledRegex(pat)
        sc = Scratch(re_obj)
        if is_find:
            spans: list[str] = []
            pos = 0
            while pos <= tlen:
                sp = re_obj.find_at(text, pos, sc)
                if sp is None:
                    break
                s, e = sp
                spans.append(f"{s}:{e}")
                pos = e if e > s else s + 1
            lines.append("0" if not spans else f"{len(spans)} {' '.join(spans)}")
        else:
            ng = re_obj.num_groups
            matches: list[str] = []
            pos = 0
            while pos <= tlen:
                slots = re_obj.captures_at(text, pos, sc)
                if slots is None:
                    break
                matches.append(",".join(f"{slots[2 * g]}:{slots[2 * g + 1]}" for g in range(ng)))
                s, e = slots[0], slots[1]
                pos = e if e > s else s + 1
            lines.append("0" if not matches else f"{len(matches)} {' '.join(matches)}")

    with open(out_path, "wb") as f:
        f.write(("\n".join(lines) + "\n").encode("ascii"))
    return 0


def main() -> int:
    args = sys.argv[1:]
    if not args:
        return 2
    cmd = args[0]
    if cmd == "check":
        if len(args) != 3:
            return 2
        return _run_check(args[1], args[2])

    if cmd == "rss":
        if len(args) != 4:
            return 2
        is_caps = args[1] == "captures"
        with open(args[2], "rb") as f:
            text = f.read()
        expected = int(args[3])
        re_obj = CompiledRegex(PAT_CAPTURES if is_caps else PAT_DFA)
        sc = Scratch(re_obj)
        cnt, _csum = re_obj.scan_stats(text, sc, is_caps)
        return 0 if cnt == expected else 1

    if cmd == "bench":
        if len(args) != 4:
            return 2
        with open(args[1], "rb") as f:
            text = f.read()
        warmups = int(args[2])
        samples = int(args[3])

        re_pre = CompiledRegex(PAT_PREFILTER)
        re_dfa = CompiledRegex(PAT_DFA)
        re_cap = CompiledRegex(PAT_CAPTURES)
        sc_pre = Scratch(re_pre)
        sc_dfa = Scratch(re_dfa)
        sc_cap = Scratch(re_cap)

        t_pre: list[float] = []
        t_dfa: list[float] = []
        t_cap: list[float] = []
        pre_res = (0, 0)
        dfa_res = (0, 0)
        cap_res = (0, 0)

        for i in range(-warmups, samples):
            t0 = time.perf_counter_ns()
            pre_res = re_pre.scan_stats(text, sc_pre, False)
            dt = (time.perf_counter_ns() - t0) / 1e6
            if i >= 0:
                t_pre.append(round(dt, 6))

        for i in range(-warmups, samples):
            t0 = time.perf_counter_ns()
            dfa_res = re_dfa.scan_stats(text, sc_dfa, False)
            dt = (time.perf_counter_ns() - t0) / 1e6
            if i >= 0:
                t_dfa.append(round(dt, 6))

        for i in range(-warmups, samples):
            t0 = time.perf_counter_ns()
            cap_res = re_cap.scan_stats(text, sc_cap, True)
            dt = (time.perf_counter_ns() - t0) / 1e6
            if i >= 0:
                t_cap.append(round(dt, 6))

        print(json.dumps({
            "raw_bytes": len(text),
            "prefilter_matches": pre_res[0],
            "prefilter_checksum": pre_res[1],
            "dfa_matches": dfa_res[0],
            "dfa_checksum": dfa_res[1],
            "captures_matches": cap_res[0],
            "captures_checksum": cap_res[1],
            "prefilter_ms": t_pre,
            "dfa_ms": t_dfa,
            "captures_ms": t_cap,
        }))
        return 0

    return 2


if __name__ == "__main__":
    sys.exit(main())
