package main

import (
	"bytes"
	"fmt"
	"os"
	"strconv"
	"strings"
	"sync/atomic"
	"time"
)

var sink atomic.Uint64

func fmtMs(vals []float64) string {
	parts := make([]string, len(vals))
	for i, v := range vals {
		parts[i] = fmt.Sprintf("%.6f", v)
	}
	return "[" + strings.Join(parts, ",") + "]"
}

func main() {
	if len(os.Args) < 2 {
		os.Exit(2)
	}
	switch os.Args[1] {
	case "check":
		if len(os.Args) != 7 {
			os.Exit(2)
		}
		raw, err := os.ReadFile(os.Args[2])
		if err != nil {
			os.Exit(1)
		}
		can, err := os.ReadFile(os.Args[5])
		if err != nil {
			os.Exit(1)
		}
		capLen := MaxCompressedSize(len(raw))
		outFast := make([]byte, capLen)
		outDef := make([]byte, capLen)
		outDec := make([]byte, len(raw)+16)
		scratch := new(Scratch)

		fnLen := CompressFast(raw, outFast, scratch)
		dnLen := CompressDefault(raw, outDef, scratch)
		decLen, err := Decompress(can, outDec, len(raw))
		if fnLen == 0 || dnLen == 0 || err != nil || decLen != len(raw) {
			os.Exit(1)
		}
		if os.WriteFile(os.Args[3], outFast[:fnLen], 0644) != nil ||
			os.WriteFile(os.Args[4], outDef[:dnLen], 0644) != nil ||
			os.WriteFile(os.Args[6], outDec[:decLen], 0644) != nil {
			os.Exit(1)
		}

	case "rss":
		if len(os.Args) != 5 {
			os.Exit(2)
		}
		mode := os.Args[2]
		inBuf, err := os.ReadFile(os.Args[3])
		if err != nil {
			os.Exit(1)
		}
		expected, err := strconv.Atoi(os.Args[4])
		if err != nil {
			os.Exit(1)
		}
		if mode == "decompress" {
			out := make([]byte, expected+16)
			n, err := Decompress(inBuf, out, expected)
			if err != nil || n != expected {
				os.Exit(1)
			}
			if n > 0 {
				sink.Add(uint64(out[n>>1]))
			}
		} else {
			out := make([]byte, MaxCompressedSize(len(inBuf)))
			scratch := new(Scratch)
			var n int
			if mode == "fast" {
				n = CompressFast(inBuf, out, scratch)
			} else {
				n = CompressDefault(inBuf, out, scratch)
			}
			if n == 0 {
				os.Exit(1)
			}
			sink.Add(uint64(out[n>>1]) ^ uint64(n))
		}

	case "bench":
		if len(os.Args) != 6 {
			os.Exit(2)
		}
		raw, err := os.ReadFile(os.Args[2])
		if err != nil {
			os.Exit(1)
		}
		can, err := os.ReadFile(os.Args[3])
		if err != nil {
			os.Exit(1)
		}
		warmups, _ := strconv.Atoi(os.Args[4])
		samples, _ := strconv.Atoi(os.Args[5])

		capLen := MaxCompressedSize(len(raw))
		outFast := make([]byte, capLen)
		outDef := make([]byte, capLen)
		outDec := make([]byte, len(raw)+16)
		scratch := new(Scratch)

		fnLen := CompressFast(raw, outFast, scratch)
		if n, err := Decompress(outFast[:fnLen], outDec, len(raw)); err != nil || n != len(raw) || !bytes.Equal(outDec[:len(raw)], raw) {
			os.Exit(1)
		}
		dnLen := CompressDefault(raw, outDef, scratch)
		if n, err := Decompress(outDef[:dnLen], outDec, len(raw)); err != nil || n != len(raw) || !bytes.Equal(outDec[:len(raw)], raw) {
			os.Exit(1)
		}
		if n, err := Decompress(can, outDec, len(raw)); err != nil || n != len(raw) || !bytes.Equal(outDec[:len(raw)], raw) {
			os.Exit(1)
		}

		tFast := make([]float64, samples)
		tDef := make([]float64, samples)
		tDec := make([]float64, samples)

		for i := -warmups; i < samples; i++ {
			t0 := time.Now()
			n := CompressFast(raw, outFast, scratch)
			dt := float64(time.Since(t0).Nanoseconds()) / 1e6
			sink.Add(uint64(outFast[n>>1]) ^ uint64(n))
			if i >= 0 {
				tFast[i] = dt
			}
		}
		for i := -warmups; i < samples; i++ {
			t0 := time.Now()
			n := CompressDefault(raw, outDef, scratch)
			dt := float64(time.Since(t0).Nanoseconds()) / 1e6
			sink.Add(uint64(outDef[n>>1]) ^ uint64(n))
			if i >= 0 {
				tDef[i] = dt
			}
		}
		for i := -warmups; i < samples; i++ {
			t0 := time.Now()
			n, err := Decompress(can, outDec, len(raw))
			dt := float64(time.Since(t0).Nanoseconds()) / 1e6
			if err != nil || n != len(raw) {
				os.Exit(1)
			}
			if n > 0 {
				sink.Add(uint64(outDec[n>>1]))
			}
			if i >= 0 {
				tDec[i] = dt
			}
		}

		crc := CRC32(raw)
		fmt.Printf("{\"raw_bytes\":%d,\"raw_crc32\":%d,\"fast_compressed_bytes\":%d,\"default_compressed_bytes\":%d,\"compress_fast_ms\":%s,\"compress_default_ms\":%s,\"decompress_ms\":%s}\n",
			len(raw), crc, fnLen, dnLen, fmtMs(tFast), fmtMs(tDef), fmtMs(tDec))

	default:
		os.Exit(2)
	}
}
