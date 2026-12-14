#![forbid(unsafe_code)]

mod dijkstra;

use dijkstra::{query_bidir, query_sssp, run_bidir_batch, run_sssp_batch, Graph, Scratch};
use std::env;
use std::fs;
use std::hint::black_box;
use std::io::Write;
use std::process::ExitCode;
use std::time::Instant;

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
        let is_sssp = buf[p] == b's';
        while p < buf.len() && buf[p] != b' ' { p += 1; }
        p += 1;
        let (src_id, p1) = read_uint(&buf, p, b' ');
        let (dst_id, p2) = read_uint(&buf, p1, b' ');
        let (clen, p3) = read_uint(&buf, p2, b'\n');
        let csv = &buf[p3..p3 + clen];
        p = p3 + clen + 1;

        let g = Graph::build(csv);
        let mut sc = Scratch::new(&g);
        let (dist, rlen) = if is_sssp {
            let (d, _vis, rl) = query_sssp(&g, &mut sc, src_id as i32, dst_id as i32);
            (d, rl)
        } else {
            query_bidir(&g, &mut sc, src_id as i32, dst_id as i32)
        };

        if dist < 0 {
            out.extend_from_slice(b"UNREACHABLE\n");
        } else {
            let hops = rlen.saturating_sub(1);
            write!(out, "{dist} {hops} ").unwrap();
            for i in 0..rlen {
                if i > 0 { out.extend_from_slice(b"->"); }
                write!(out, "{}", sc.route[i]).unwrap();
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
            let csv = fs::read(&args[3]).unwrap();
            let expected: i64 = args[4].parse().unwrap();
            let g = Graph::build(&csv);
            let mut sc = Scratch::new(&g);
            let (metric, csum, racc) = if args[2] == "sssp" {
                run_sssp_batch(&g, &mut sc)
            } else {
                run_bidir_batch(&g, &mut sc)
            };
            black_box((csum, racc));
            if metric == expected { ExitCode::SUCCESS } else { ExitCode::from(1) }
        }
        "bench" => {
            if args.len() != 5 { return ExitCode::from(2); }
            let csv = fs::read(&args[2]).unwrap();
            let warmups: isize = args[3].parse().unwrap();
            let samples: usize = args[4].parse().unwrap();

            let mut t_build = vec![0.0f64; samples];
            let mut t_sssp = vec![0.0f64; samples];
            let mut t_bidir = vec![0.0f64; samples];

            let mut g = Graph::build(&[]);
            for i in -warmups..samples as isize {
                let t0 = Instant::now();
                g = Graph::build(black_box(&csv));
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                black_box((g.num_nodes, g.num_edges));
                if i >= 0 { t_build[i as usize] = dt; }
            }
            let build_csum = g.checksum();
            let mut sc = Scratch::new(&g);
            let mut r_sssp = (0i64, 0u32, 0usize);
            let mut r_bidir = (0i64, 0u32, 0usize);

            for i in -warmups..samples as isize {
                let t0 = Instant::now();
                r_sssp = run_sssp_batch(black_box(&g), &mut sc);
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                black_box(r_sssp);
                if i >= 0 { t_sssp[i as usize] = dt; }
            }
            for i in -warmups..samples as isize {
                let t0 = Instant::now();
                r_bidir = run_bidir_batch(black_box(&g), &mut sc);
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                black_box(r_bidir);
                if i >= 0 { t_bidir[i as usize] = dt; }
            }

            println!(
                "{{\"raw_bytes\":{},\"num_nodes\":{},\"num_edges\":{},\"build_checksum\":{},\"sssp_visited\":{},\"sssp_checksum\":{},\"bidir_reachable\":{},\"bidir_checksum\":{},\"build_ms\":{},\"sssp_ms\":{},\"bidir_ms\":{}}}",
                csv.len(), g.num_nodes, g.num_edges, build_csum,
                r_sssp.0, r_sssp.1, r_bidir.0, r_bidir.1,
                fmt_ms(&t_build), fmt_ms(&t_sssp), fmt_ms(&t_bidir)
            );
            ExitCode::SUCCESS
        }
        _ => ExitCode::from(2),
    }
}
