#![forbid(unsafe_code)]

mod regex_engine;

use regex_engine::{Regex, Scratch, MAX_GROUPS};
use std::env;
use std::fs;
use std::hint::black_box;
use std::io::Write;
use std::process::ExitCode;
use std::time::Instant;

const PAT_PREFILTER: &[u8] = br"\b(?:ERROR|WARN|FATAL|CRITICAL|TIMEOUT|REFUSED)\b";
const PAT_DFA: &[u8] = br"[a-z]{3,12}_[a-z]{3,12}(?:_[0-9]{1,4})?";
const PAT_CAPTURES: &[u8] = br"\[(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})Z\]\s+(INFO|WARN|ERROR)\s+svc=([a-z0-9-]+)\s+lat=(\d+)us";

fn fmt_ms(vals: &[f64]) -> String {
    let items: Vec<String> = vals.iter().map(|v| format!("{v:.6}")).collect();
    format!("[{}]", items.join(","))
}

fn read_uint(buf: &[u8], mut p: usize, delim: u8) -> (usize, usize) {
    let mut v = 0usize;
    while p < buf.len() && buf[p] != delim {
        v = v * 10 + usize::from(buf[p] - b'0');
        p += 1;
    }
    (v, p + 1)
}

fn run_check(bundle_path: &str, out_path: &str) -> ExitCode {
    let buf = fs::read(bundle_path).unwrap();
    let mut out = Vec::with_capacity(4096);
    let (num_cases, mut p) = read_uint(&buf, 0, b'\n');

    for _ in 0..num_cases {
        let is_find = buf[p] == b'f';
        while p < buf.len() && buf[p] != b' ' { p += 1; }
        p += 1;
        let (plen, p1) = read_uint(&buf, p, b' ');
        let (tlen, p2) = read_uint(&buf, p1, b'\n');
        let pat = &buf[p2..p2 + plen];
        let tstart = p2 + plen + 1;
        let text = &buf[tstart..tstart + tlen];
        p = tstart + tlen + 1;

        let re = Regex::compile(pat);
        let mut sc = Scratch::new(&re);
        if is_find {
            let mut spans = Vec::new();
            let mut pos = 0usize;
            while pos <= tlen {
                let Some((s, e)) = re.find_at(text, pos, &mut sc) else { break; };
                spans.push((s, e));
                pos = if e > s { e } else { s + 1 };
            }
            write!(out, "{}", spans.len()).unwrap();
            for (s, e) in spans { write!(out, " {s}:{e}").unwrap(); }
            out.push(b'\n');
        } else {
            let ng = re.num_groups();
            let mut slots = [-1isize; MAX_GROUPS * 2];
            let mut matches = Vec::new();
            let mut pos = 0usize;
            while pos <= tlen && re.captures_at(text, pos, &mut sc, &mut slots) {
                matches.push(slots[..ng * 2].to_vec());
                let (s, e) = (slots[0] as usize, slots[1] as usize);
                pos = if e > s { e } else { s + 1 };
            }
            write!(out, "{}", matches.len()).unwrap();
            for m in matches {
                out.push(b' ');
                for g in 0..ng {
                    if g > 0 { out.push(b','); }
                    write!(out, "{}:{}", m[2 * g], m[2 * g + 1]).unwrap();
                }
            }
            out.push(b'\n');
        }
    }
    fs::write(out_path, out).unwrap();
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 { return ExitCode::from(2); }

    match args[1].as_str() {
        "check" => {
            if args.len() != 4 { return ExitCode::from(2); }
            run_check(&args[2], &args[3])
        }
        "rss" => {
            if args.len() != 5 { return ExitCode::from(2); }
            let is_caps = args[2] == "captures";
            let text = fs::read(&args[3]).unwrap();
            let expected: usize = args[4].parse().unwrap();
            let re = Regex::compile(if is_caps { PAT_CAPTURES } else { PAT_DFA });
            let mut sc = Scratch::new(&re);
            let (cnt, csum) = re.scan_stats(&text, &mut sc, is_caps);
            if cnt != expected { return ExitCode::from(1); }
            black_box((cnt, csum));
            ExitCode::SUCCESS
        }
        "bench" => {
            if args.len() != 5 { return ExitCode::from(2); }
            let text = fs::read(&args[2]).unwrap();
            let warmups: isize = args[3].parse().unwrap();
            let samples: usize = args[4].parse().unwrap();

            let re_pre = Regex::compile(PAT_PREFILTER);
            let re_dfa = Regex::compile(PAT_DFA);
            let re_cap = Regex::compile(PAT_CAPTURES);
            let mut sc_pre = Scratch::new(&re_pre);
            let mut sc_dfa = Scratch::new(&re_dfa);
            let mut sc_cap = Scratch::new(&re_cap);

            let mut t_pre = vec![0.0f64; samples];
            let mut t_dfa = vec![0.0f64; samples];
            let mut t_cap = vec![0.0f64; samples];
            let mut pre_res = (0usize, 0u32);
            let mut dfa_res = (0usize, 0u32);
            let mut cap_res = (0usize, 0u32);

            for i in -warmups..samples as isize {
                let t0 = Instant::now();
                pre_res = re_pre.scan_stats(black_box(&text), &mut sc_pre, false);
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                black_box(pre_res);
                if i >= 0 { t_pre[i as usize] = dt; }
            }
            for i in -warmups..samples as isize {
                let t0 = Instant::now();
                dfa_res = re_dfa.scan_stats(black_box(&text), &mut sc_dfa, false);
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                black_box(dfa_res);
                if i >= 0 { t_dfa[i as usize] = dt; }
            }
            for i in -warmups..samples as isize {
                let t0 = Instant::now();
                cap_res = re_cap.scan_stats(black_box(&text), &mut sc_cap, true);
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                black_box(cap_res);
                if i >= 0 { t_cap[i as usize] = dt; }
            }

            println!(
                "{{\"raw_bytes\":{},\"prefilter_matches\":{},\"prefilter_checksum\":{},\"dfa_matches\":{},\"dfa_checksum\":{},\"captures_matches\":{},\"captures_checksum\":{},\"prefilter_ms\":{},\"dfa_ms\":{},\"captures_ms\":{}}}",
                text.len(), pre_res.0, pre_res.1, dfa_res.0, dfa_res.1, cap_res.0, cap_res.1,
                fmt_ms(&t_pre), fmt_ms(&t_dfa), fmt_ms(&t_cap)
            );
            ExitCode::SUCCESS
        }
        _ => ExitCode::from(2),
    }
}
