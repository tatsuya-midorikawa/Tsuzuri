package main

import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"time"
)

var sink uint64

func readUint(buf []byte, p int, delim byte) (int, int) {
	v := 0
	for p < len(buf) && buf[p] != delim {
		v = v*10 + int(buf[p]-'0')
		p++
	}
	return v, p + 1
}

func fmtMs(vals []float64) string {
	var sb strings.Builder
	sb.WriteByte('[')
	for i, v := range vals {
		if i > 0 {
			sb.WriteByte(',')
		}
		sb.WriteString(strconv.FormatFloat(v, 'f', 6, 64))
	}
	sb.WriteByte(']')
	return sb.String()
}

func runCheck(bundlePath, outPath string) int {
	buf, err := os.ReadFile(bundlePath)
	if err != nil {
		return 1
	}
	var out strings.Builder
	numCases, p := readUint(buf, 0, '\n')

	for c := 0; c < numCases; c++ {
		isSssp := buf[p] == 's'
		for p < len(buf) && buf[p] != ' ' {
			p++
		}
		p++
		srcID, p1 := readUint(buf, p, ' ')
		dstID, p2 := readUint(buf, p1, ' ')
		clen, p3 := readUint(buf, p2, '\n')
		csv := buf[p3 : p3+clen]
		p = p3 + clen + 1

		g := buildGraph(csv)
		sc := newScratch(g)
		var dist int32
		var rlen int
		if isSssp {
			dist, _, rlen = querySssp(g, sc, int32(srcID), int32(dstID))
		} else {
			dist, rlen = queryBidir(g, sc, int32(srcID), int32(dstID))
		}
		if dist < 0 {
			out.WriteString("UNREACHABLE\n")
		} else {
			hops := 0
			if rlen > 0 {
				hops = rlen - 1
			}
			out.WriteString(strconv.Itoa(int(dist)))
			out.WriteByte(' ')
			out.WriteString(strconv.Itoa(hops))
			out.WriteByte(' ')
			for i := 0; i < rlen; i++ {
				if i > 0 {
					out.WriteString("->")
				}
				out.WriteString(strconv.Itoa(int(sc.route[i])))
			}
			out.WriteByte('\n')
		}
	}
	if err := os.WriteFile(outPath, []byte(out.String()), 0644); err != nil {
		return 1
	}
	return 0
}

func main() {
	args := os.Args
	if len(args) < 2 {
		os.Exit(2)
	}
	switch args[1] {
	case "check":
		if len(args) != 4 {
			os.Exit(2)
		}
		os.Exit(runCheck(args[2], args[3]))
	case "rss":
		if len(args) != 5 {
			os.Exit(2)
		}
		csv, err := os.ReadFile(args[3])
		if err != nil {
			os.Exit(1)
		}
		expected, _ := strconv.ParseInt(args[4], 10, 64)
		g := buildGraph(csv)
		sc := newScratch(g)
		var metric int64
		var csum uint32
		var racc int
		if args[2] == "sssp" {
			metric, csum, racc = runSsspBatch(g, sc)
		} else {
			metric, csum, racc = runBidirBatch(g, sc)
		}
		sink ^= uint64(csum) ^ uint64(racc)
		if metric != expected {
			os.Exit(1)
		}
	case "bench":
		if len(args) != 5 {
			os.Exit(2)
		}
		csv, err := os.ReadFile(args[2])
		if err != nil {
			os.Exit(1)
		}
		warmups, _ := strconv.Atoi(args[3])
		samples, _ := strconv.Atoi(args[4])

		tBuild := make([]float64, samples)
		tSssp := make([]float64, samples)
		tBidir := make([]float64, samples)

		var g *Graph
		for i := -warmups; i < samples; i++ {
			t0 := time.Now()
			g = buildGraph(csv)
			dt := float64(time.Since(t0).Nanoseconds()) / 1e6
			sink ^= uint64(g.numNodes) ^ uint64(g.numEdges)
			if i >= 0 {
				tBuild[i] = dt
			}
		}
		buildCsum := g.checksum()
		sc := newScratch(g)

		var ssspVis, bidirReach int64
		var ssspCsum, bidirCsum uint32
		var racc int

		for i := -warmups; i < samples; i++ {
			t0 := time.Now()
			ssspVis, ssspCsum, racc = runSsspBatch(g, sc)
			dt := float64(time.Since(t0).Nanoseconds()) / 1e6
			sink ^= uint64(ssspCsum) ^ uint64(racc)
			if i >= 0 {
				tSssp[i] = dt
			}
		}
		for i := -warmups; i < samples; i++ {
			t0 := time.Now()
			bidirReach, bidirCsum, racc = runBidirBatch(g, sc)
			dt := float64(time.Since(t0).Nanoseconds()) / 1e6
			sink ^= uint64(bidirCsum) ^ uint64(racc)
			if i >= 0 {
				tBidir[i] = dt
			}
		}

		fmt.Printf(
			"{\"raw_bytes\":%d,\"num_nodes\":%d,\"num_edges\":%d,\"build_checksum\":%d,\"sssp_visited\":%d,\"sssp_checksum\":%d,\"bidir_reachable\":%d,\"bidir_checksum\":%d,\"build_ms\":%s,\"sssp_ms\":%s,\"bidir_ms\":%s}\n",
			len(csv), g.numNodes, g.numEdges, buildCsum,
			ssspVis, ssspCsum, bidirReach, bidirCsum,
			fmtMs(tBuild), fmtMs(tSssp), fmtMs(tBidir),
		)
	default:
		os.Exit(2)
	}
}
