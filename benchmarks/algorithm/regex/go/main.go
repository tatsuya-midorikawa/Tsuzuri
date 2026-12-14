package main

import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"sync/atomic"
	"time"
)

var (
	patPrefilter = []byte(`\b(?:ERROR|WARN|FATAL|CRITICAL|TIMEOUT|REFUSED)\b`)
	patDfa       = []byte(`[a-z]{3,12}_[a-z]{3,12}(?:_[0-9]{1,4})?`)
	patCaptures  = []byte(`\[(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})Z\]\s+(INFO|WARN|ERROR)\s+svc=([a-z0-9-]+)\s+lat=(\d+)us`)
	sink         atomic.Uint64
)

func fmtMs(vals []float64) string {
	parts := make([]string, len(vals))
	for i, v := range vals {
		parts[i] = fmt.Sprintf("%.6f", v)
	}
	return "[" + strings.Join(parts, ",") + "]"
}

func readUint(buf []byte, p int, delim byte) (int, int) {
	v := 0
	for p < len(buf) && buf[p] != delim {
		v = v*10 + int(buf[p]-'0')
		p++
	}
	return v, p + 1
}

func runCheck(bundlePath, outPath string) int {
	buf, err := os.ReadFile(bundlePath)
	if err != nil {
		return 1
	}
	var sb strings.Builder
	numCases, p := readUint(buf, 0, '\n')
	for c := 0; c < numCases; c++ {
		isFind := buf[p] == 'f'
		for p < len(buf) && buf[p] != ' ' {
			p++
		}
		p++
		plen, p1 := readUint(buf, p, ' ')
		tlen, p2 := readUint(buf, p1, '\n')
		pat := buf[p2 : p2+plen]
		tstart := p2 + plen + 1
		text := buf[tstart : tstart+tlen]
		p = tstart + tlen + 1

		re := Compile(pat)
		sc := NewScratch(re)
		if isFind {
			var spans [][2]int
			pos := 0
			for pos <= tlen {
				s, e, ok := re.FindAt(text, pos, sc)
				if !ok {
					break
				}
				spans = append(spans, [2]int{s, e})
				if e > s {
					pos = e
				} else {
					pos = s + 1
				}
			}
			sb.WriteString(strconv.Itoa(len(spans)))
			for _, sp := range spans {
				fmt.Fprintf(&sb, " %d:%d", sp[0], sp[1])
			}
			sb.WriteByte('\n')
		} else {
			ng := re.NumGroups()
			var matches [][]int
			var slots [MaxGroups * 2]int
			pos := 0
			for pos <= tlen && re.CapturesAt(text, pos, sc, slots[:]) {
				cp := make([]int, ng*2)
				copy(cp, slots[:ng*2])
				matches = append(matches, cp)
				s, e := slots[0], slots[1]
				if e > s {
					pos = e
				} else {
					pos = s + 1
				}
			}
			sb.WriteString(strconv.Itoa(len(matches)))
			for _, m := range matches {
				sb.WriteByte(' ')
				for g := 0; g < ng; g++ {
					if g > 0 {
						sb.WriteByte(',')
					}
					fmt.Fprintf(&sb, "%d:%d", m[2*g], m[2*g+1])
				}
			}
			sb.WriteByte('\n')
		}
	}
	if os.WriteFile(outPath, []byte(sb.String()), 0644) != nil {
		return 1
	}
	return 0
}

func main() {
	if len(os.Args) < 2 {
		os.Exit(2)
	}
	switch os.Args[1] {
	case "check":
		if len(os.Args) != 4 {
			os.Exit(2)
		}
		os.Exit(runCheck(os.Args[2], os.Args[3]))
	case "rss":
		if len(os.Args) != 5 {
			os.Exit(2)
		}
		isCaps := os.Args[2] == "captures"
		text, err := os.ReadFile(os.Args[3])
		if err != nil {
			os.Exit(1)
		}
		expected, err := strconv.Atoi(os.Args[4])
		if err != nil {
			os.Exit(1)
		}
		pat := patDfa
		if isCaps {
			pat = patCaptures
		}
		re := Compile(pat)
		sc := NewScratch(re)
		cnt, csum := re.ScanStats(text, sc, isCaps)
		if cnt != expected {
			os.Exit(1)
		}
		sink.Add(uint64(csum) ^ uint64(cnt))
	case "bench":
		if len(os.Args) != 5 {
			os.Exit(2)
		}
		text, err := os.ReadFile(os.Args[2])
		if err != nil {
			os.Exit(1)
		}
		warmups, _ := strconv.Atoi(os.Args[3])
		samples, _ := strconv.Atoi(os.Args[4])

		rePre := Compile(patPrefilter)
		reDfa := Compile(patDfa)
		reCap := Compile(patCaptures)
		scPre := NewScratch(rePre)
		scDfa := NewScratch(reDfa)
		scCap := NewScratch(reCap)

		tPre := make([]float64, samples)
		tDfa := make([]float64, samples)
		tCap := make([]float64, samples)
		var preCnt, dfaCnt, capCnt int
		var preSum, dfaSum, capSum uint32

		for i := -warmups; i < samples; i++ {
			t0 := time.Now()
			preCnt, preSum = rePre.ScanStats(text, scPre, false)
			dt := float64(time.Since(t0).Nanoseconds()) / 1e6
			sink.Add(uint64(preSum))
			if i >= 0 {
				tPre[i] = dt
			}
		}
		for i := -warmups; i < samples; i++ {
			t0 := time.Now()
			dfaCnt, dfaSum = reDfa.ScanStats(text, scDfa, false)
			dt := float64(time.Since(t0).Nanoseconds()) / 1e6
			sink.Add(uint64(dfaSum))
			if i >= 0 {
				tDfa[i] = dt
			}
		}
		for i := -warmups; i < samples; i++ {
			t0 := time.Now()
			capCnt, capSum = reCap.ScanStats(text, scCap, true)
			dt := float64(time.Since(t0).Nanoseconds()) / 1e6
			sink.Add(uint64(capSum))
			if i >= 0 {
				tCap[i] = dt
			}
		}

		fmt.Printf(
			"{\"raw_bytes\":%d,\"prefilter_matches\":%d,\"prefilter_checksum\":%d,\"dfa_matches\":%d,\"dfa_checksum\":%d,\"captures_matches\":%d,\"captures_checksum\":%d,\"prefilter_ms\":%s,\"dfa_ms\":%s,\"captures_ms\":%s}\n",
			len(text), preCnt, preSum, dfaCnt, dfaSum, capCnt, capSum,
			fmtMs(tPre), fmtMs(tDfa), fmtMs(tCap),
		)
	default:
		os.Exit(2)
	}
}
