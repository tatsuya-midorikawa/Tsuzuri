#![forbid(unsafe_code)]

mod deflate;

use std::env;
use std::fs;
use std::hint::black_box;
use std::process::ExitCode;
use std::time::Instant;

fn fmt_ms(vals: &[f64]) -> String {
    let items: Vec<String> = vals.iter().map(|v| format!("{v:.6}")).collect();
    format!("[{}]", items.join(","))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        return ExitCode::from(2);
    }

    match args[1].as_str() {
        "check" => {
            if args.len() != 7 {
                return ExitCode::from(2);
            }
            let raw = fs::read(&args[2]).unwrap();
            let can = fs::read(&args[5]).unwrap();
            let cap = deflate::max_compressed_size(raw.len());
            let mut out_fast = vec![0u8; cap];
            let mut out_def = vec![0u8; cap];
            let mut out_dec = vec![0u8; raw.len() + 16];
            let mut scratch = deflate::Scratch::new();

            let fn_len = deflate::compress_fast(&raw, &mut out_fast, &mut scratch);
            let dn_len = deflate::compress_default(&raw, &mut out_def, &mut scratch);
            let Some(dec_len) = deflate::decompress(&can, &mut out_dec, raw.len()) else {
                return ExitCode::from(1);
            };
            if fn_len == 0 || dn_len == 0 || dec_len != raw.len() {
                return ExitCode::from(1);
            }
            fs::write(&args[3], &out_fast[..fn_len]).unwrap();
            fs::write(&args[4], &out_def[..dn_len]).unwrap();
            fs::write(&args[6], &out_dec[..dec_len]).unwrap();
            ExitCode::SUCCESS
        }
        "rss" => {
            if args.len() != 5 {
                return ExitCode::from(2);
            }
            let mode = &args[2];
            let in_buf = fs::read(&args[3]).unwrap();
            let expected: usize = args[4].parse().unwrap();
            if mode == "decompress" {
                let mut out = vec![0u8; expected + 16];
                let Some(n) = deflate::decompress(&in_buf, &mut out, expected) else {
                    return ExitCode::from(1);
                };
                if n != expected {
                    return ExitCode::from(1);
                }
                black_box(&out);
            } else {
                let cap = deflate::max_compressed_size(in_buf.len());
                let mut out = vec![0u8; cap];
                let mut scratch = deflate::Scratch::new();
                let n = if mode == "fast" {
                    deflate::compress_fast(&in_buf, &mut out, &mut scratch)
                } else {
                    deflate::compress_default(&in_buf, &mut out, &mut scratch)
                };
                if n == 0 {
                    return ExitCode::from(1);
                }
                black_box(&out[..n]);
            }
            ExitCode::SUCCESS
        }
        "bench" => {
            if args.len() != 6 {
                return ExitCode::from(2);
            }
            let raw = fs::read(&args[2]).unwrap();
            let can = fs::read(&args[3]).unwrap();
            let warmups: isize = args[4].parse().unwrap();
            let samples: usize = args[5].parse().unwrap();
            let cap = deflate::max_compressed_size(raw.len());
            let mut out_fast = vec![0u8; cap];
            let mut out_def = vec![0u8; cap];
            let mut out_dec = vec![0u8; raw.len() + 16];
            let mut scratch = deflate::Scratch::new();

            let fn_len = deflate::compress_fast(&raw, &mut out_fast, &mut scratch);
            if deflate::decompress(&out_fast[..fn_len], &mut out_dec, raw.len()) != Some(raw.len())
                || out_dec[..raw.len()] != raw[..]
            {
                return ExitCode::from(1);
            }
            let dn_len = deflate::compress_default(&raw, &mut out_def, &mut scratch);
            if deflate::decompress(&out_def[..dn_len], &mut out_dec, raw.len()) != Some(raw.len())
                || out_dec[..raw.len()] != raw[..]
            {
                return ExitCode::from(1);
            }
            if deflate::decompress(&can, &mut out_dec, raw.len()) != Some(raw.len())
                || out_dec[..raw.len()] != raw[..]
            {
                return ExitCode::from(1);
            }

            let mut t_fast = vec![0.0f64; samples];
            let mut t_def = vec![0.0f64; samples];
            let mut t_dec = vec![0.0f64; samples];

            for i in (-warmups)..(samples as isize) {
                let t0 = Instant::now();
                let n = deflate::compress_fast(black_box(&raw), &mut out_fast, &mut scratch);
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                black_box(out_fast[n >> 1] as usize ^ n);
                if i >= 0 {
                    t_fast[i as usize] = dt;
                }
            }
            for i in (-warmups)..(samples as isize) {
                let t0 = Instant::now();
                let n = deflate::compress_default(black_box(&raw), &mut out_def, &mut scratch);
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                black_box(out_def[n >> 1] as usize ^ n);
                if i >= 0 {
                    t_def[i as usize] = dt;
                }
            }
            for i in (-warmups)..(samples as isize) {
                let t0 = Instant::now();
                let Some(n) = deflate::decompress(black_box(&can), &mut out_dec, raw.len()) else {
                    return ExitCode::from(1);
                };
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                if n != raw.len() {
                    return ExitCode::from(1);
                }
                if n > 0 {
                    black_box(out_dec[n >> 1]);
                }
                if i >= 0 {
                    t_dec[i as usize] = dt;
                }
            }

            let crc = deflate::crc32(&raw);
            println!(
                "{{\"raw_bytes\":{},\"raw_crc32\":{},\"fast_compressed_bytes\":{},\"default_compressed_bytes\":{},\"compress_fast_ms\":{},\"compress_default_ms\":{},\"decompress_ms\":{}}}",
                raw.len(),
                crc,
                fn_len,
                dn_len,
                fmt_ms(&t_fast),
                fmt_ms(&t_def),
                fmt_ms(&t_dec)
            );
            ExitCode::SUCCESS
        }
        _ => ExitCode::from(2),
    }
}
