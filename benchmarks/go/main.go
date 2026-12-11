package main

import (
	"encoding/json"
	"fmt"
	"math"
	"math/bits"
	"os"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
	"unicode/utf16"
	"unicode/utf8"
)

const (
	multiplier uint64 = 6364136223846793005
	increment  uint64 = 1442695040888963407
)

var (
	inputSize atomic.Int64
	inputSeed atomic.Uint64
	sink      atomic.Uint64
	helloPart = "hello"
	worldPart = " world"
	bangPart  = "!"
)

type checkCase struct {
	Size     int64  `json:"size"`
	Seed     string `json:"seed"`
	Checksum string `json:"checksum"`
}

type sampleCase struct {
	Seed     string `json:"seed"`
	Checksum string `json:"checksum"`
}

type jobSpec struct {
	Family  string       `json:"family"`
	Name    string       `json:"name"`
	Size    int64        `json:"size"`
	Checks  []checkCase  `json:"checks"`
	Samples []sampleCase `json:"samples"`
}

type planSpec struct {
	Quick bool      `json:"quick"`
	Jobs  []jobSpec `json:"jobs"`
}

type rawSample struct {
	WallMs         float64 `json:"wall_ms"`
	Repeats        int     `json:"repeats"`
	Checksum       string  `json:"checksum"`
	AllocatedBytes uint64  `json:"allocated_bytes"`
	GCCollections  uint32  `json:"gc_collections"`
}

type workloadOut struct {
	Family              string      `json:"family"`
	Name                string      `json:"name"`
	Checks              int         `json:"checks"`
	Raw                 []rawSample `json:"raw"`
	PostMeasurementGCMs float64     `json:"post_measurement_gc_ms"`
}

type listNode struct {
	value uint64
	next  *listNode
}

type recordState[T any] struct {
	value     T
	remaining int64
}

func mix(value, salt uint64) uint64 {
	return (value^(value>>13))*multiplier + salt
}

func step(value, salt uint64) uint64 {
	return mix(value, salt+increment)
}

//go:noinline
func closureCapture(count int64, seed uint64) uint64 {
	var transform func(uint64) uint64
	if (seed & 1) == 0 {
		transform = func(v uint64) uint64 { return step(v, seed) }
	} else {
		salt := seed ^ 71
		transform = func(v uint64) uint64 { return step(v, salt) }
	}
	state := seed
	for i := int64(0); i < count; i++ {
		state = transform(state)
	}
	return state
}

//go:noinline
func closureChurn(count int64, seed uint64) uint64 {
	state := seed
	for i := int64(0); i < count; i++ {
		captured := state
		var transform func(uint64) uint64
		if (captured & 1) == 0 {
			transform = func(v uint64) uint64 { return step(v, captured) }
		} else {
			transform = func(v uint64) uint64 { return step(v, captured^71) }
		}
		copyFn := transform
		state = copyFn(state)
		state = transform(state)
	}
	return state
}

func arrayKernel(count int64, seed uint64, doCopy, isComp bool) uint64 {
	values := make([]uint64, count)
	for i := int64(0); i < count; i++ {
		if isComp {
			values[i] = mix(uint64(i), seed)
		} else {
			values[i] = (uint64(i)^seed)*multiplier + increment
		}
	}
	var duplicate []uint64
	if doCopy {
		duplicate = make([]uint64, count)
		copy(duplicate, values)
	}
	var total uint64
	scale := seed | 1
	for _, v := range values {
		if isComp {
			total += (v ^ (v >> 17)) * scale
		} else {
			total += v
		}
	}
	if doCopy {
		for _, v := range duplicate {
			total += v
		}
	}
	return total
}

func listKernel(count int64, seed uint64) uint64 {
	var head, tail *listNode
	for i := int64(0); i < count; i++ {
		node := &listNode{value: (uint64(i)^seed)*multiplier + increment}
		if tail != nil {
			tail.next = node
		} else {
			head = node
		}
		tail = node
	}
	var total uint64
	for cur := head; cur != nil; cur = cur.next {
		total += cur.value
	}
	return total
}

func mandelbrot(size int64, seed int64) uint64 {
	if size < 0 || size > 4096 {
		panic("mandelbrot size out of range")
	}
	if size == 0 {
		return 0
	}
	dx := 3.0 / float64(size)
	dy := 2.0 / float64(size)
	offset := float64(seed) * 0.000001
	var total uint64
	limit := size * size
	for index := int64(0); index < limit; index++ {
		cr := float64(float64(float64(index%size)*dx)-2.0) + offset
		ci := float64(float64(index/size)*dy) - 1.0
		var realPart, imagPart float64
		count := 0
		for count < 256 && float64(realPart*realPart)+float64(imagPart*imagPart) <= 4.0 {
			next := float64(float64(realPart*realPart)-float64(imagPart*imagPart)) + cr
			imagPart = float64(float64(2.0*realPart)*imagPart) + ci
			realPart = next
			count++
		}
		total += uint64(count)
	}
	return total
}

func integerMix(count int64, seed uint64) uint64 {
	for i := int64(0); i < count; i++ {
		seed = mix(seed, increment)
	}
	return seed
}

func tasksKernel(name string, count int64, seed uint64) uint64 {
	if name == "task_sequence" {
		for i := int64(0); i < count; i++ {
			captured := seed
			task := func() uint64 { return captured }
			seed = mix(task(), increment)
		}
		return seed
	}
	if name == "task_sequential" {
		var total uint64
		for i := uint64(0); i < 16; i++ {
			total += integerMix(count, seed^i)
		}
		return total
	}
	var results [16]uint64
	var wg sync.WaitGroup
	wg.Add(16)
	for i := 0; i < 16; i++ {
		idx := i
		go func() {
			defer wg.Done()
			results[idx] = integerMix(count, seed^uint64(idx))
		}()
	}
	wg.Wait()
	var total uint64
	for _, v := range results {
		total += v
	}
	return total
}

func makeText(count int64, seed uint64) []uint16 {
	if count == 0 {
		return nil
	}
	var text []uint16
	if (seed & 1) == 0 {
		text = []uint16{'A', 'z', '0', '9', '-', '_', ' ', '\n'}
	} else {
		text = []uint16{'A', 0, 0x03A9, 0xD83D, 0xDE00, 0x4E2D, 'z', '\n'}
	}
	for int64(len(text)) < count {
		dup := slices.Clone(text)
		next := make([]uint16, len(dup)+len(text))
		copy(next, dup)
		copy(next[len(dup):], text)
		text = next
	}
	return text
}

func textSum(text []uint16) uint64 {
	var total uint64
	for _, u := range text {
		total += uint64(u)
	}
	return total
}

func wellFormed(text []uint16) bool {
	for i := 0; i < len(text); i++ {
		u := text[i]
		if u >= 0xD800 && u <= 0xDBFF {
			if i+1 == len(text) || text[i+1] < 0xDC00 || text[i+1] > 0xDFFF {
				return false
			}
			i++
		} else if u >= 0xDC00 && u <= 0xDFFF {
			return false
		}
	}
	return true
}

func textAndMath(name string, count int64, seed uint64) uint64 {
	if name == "format_parse" {
		for i := int64(0); i < count; i++ {
			seed = step(seed, uint64(i))
			formatted := strconv.FormatUint(seed, 10)
			parsed, err := strconv.ParseUint(formatted, 10, 64)
			if err != nil {
				panic(err)
			}
			seed = parsed ^ uint64(len(formatted))
		}
		return seed
	}
	if name == "math_intrinsics" {
		state := float64((seed&65535)+1) / 16.0
		for i := int64(0); i < count; i++ {
			state = math.Sqrt(math.Abs(state) + float64(i&255))
			state = math.Floor(state*16.0)/16.0 + math.Ceil(state)/1024.0
		}
		return uint64(int64(state * 1048576.0))
	}
	text := makeText(count, seed)
	if name == "utf16_scan" {
		return textSum(text)
	}
	if name == "utf16_compare" {
		left := make([]uint16, len(text)+1)
		copy(left, text)
		if (seed & 2) == 0 {
			left[len(text)] = 'a'
		} else {
			left[len(text)] = 'b'
		}
		right := make([]uint16, len(text)+1)
		copy(right, text)
		if (seed & 4) == 0 {
			right[len(text)] = 'a'
		} else {
			right[len(text)] = 'b'
		}
		cmp := slices.Compare(left, right)
		if cmp == 0 {
			return 1
		}
		if cmp < 0 {
			return 2
		}
		return 4
	}
	if name == "utf16_validate" {
		if (seed & 8) != 0 {
			text = append(text, 0xD800)
		}
		repaired := slices.Clone(text)
		for i := 0; i < len(repaired); i++ {
			u := repaired[i]
			if u >= 0xD800 && u <= 0xDBFF {
				if i+1 < len(repaired) && repaired[i+1] >= 0xDC00 && repaired[i+1] <= 0xDFFF {
					i++
				} else {
					repaired[i] = 0xFFFD
				}
			} else if u >= 0xDC00 && u <= 0xDFFF {
				repaired[i] = 0xFFFD
			}
		}
		var wf uint64
		if wellFormed(text) {
			wf = 1
		}
		return textSum(repaired) + wf
	}
	runes := utf16.Decode(text)
	bytes := make([]byte, 0, len(text)*2)
	for _, r := range runes {
		bytes = utf8.AppendRune(bytes, r)
	}
	if !utf8.Valid(bytes) {
		panic("invalid UTF-8")
	}
	decodedRunes := make([]rune, 0, len(runes))
	for rest := bytes; len(rest) > 0; {
		r, width := utf8.DecodeRune(rest)
		decodedRunes = append(decodedRunes, r)
		rest = rest[width:]
	}
	restored := utf16.Encode(decodedRunes)
	if !slices.Equal(restored, text) {
		panic("UTF-8 roundtrip mismatch")
	}
	return textSum(restored) + uint64(len(bytes))
}

//go:noinline
func concatOwnedString(a, b string) string {
	var sb strings.Builder
	sb.Grow(len(a) + len(b))
	sb.WriteString(a)
	sb.WriteString(b)
	return sb.String()
}

func computationKernel(name string, count int64, seed uint64) uint64 {
	if name == "array_for" || name == "array_bind" {
		return arrayKernel(count, seed, false, true)
	}
	var values [256]uint64
	if name == "owned_capture" {
		for i := 0; i < 256; i++ {
			values[i] = mix(uint64(i), seed)
		}
	}
	state := seed
	for remaining := count; remaining > 0; remaining-- {
		salt := increment + uint64(remaining)
		switch name {
		case "bind":
			state = mix(state, salt)
		case "checked", "std_result":
			first := state ^ salt
			if (state & 7) == 0 {
				state = first
			} else if (first & 3) == 0 {
				state = mix(first, salt)
			} else {
				state = mix(first, salt) ^ salt
			}
		case "delayed":
			state = mix(state, salt) + mix(state^71, salt) + mix(state^113, salt)
		case "std_option":
			if (state & 7) == 0 {
				state = state ^ salt
			} else {
				state = mix(state^salt, salt)
			}
		case "std_option_owned":
			var length uint64
			if (state & 7) != 0 {
				text := concatOwnedString(helloPart, worldPart)
				length = uint64(len(concatOwnedString(text, bangPart)))
			}
			state = mix(state, salt) ^ length
		case "std_option_length":
			var length uint64
			if (state & 7) != 0 {
				length = 12
			}
			state = mix(state, salt) ^ length
		case "owned_capture":
			state = mix(values[state&255], state)
		default:
			panic("unknown computation: " + name)
		}
	}
	return state
}

//go:noinline
func runKernel(family, name string, count int64, seed uint64) uint64 {
	if count < 0 || count > 100000000 {
		panic("count out of range")
	}
	if family == "cpp" {
		switch name {
		case "integer_mix":
			return integerMix(count, seed)
		case "mandelbrot":
			return mandelbrot(count, int64(seed))
		case "array_sum":
			return arrayKernel(count, seed, false, false)
		case "task_sequence", "task_sequential", "task_parallel":
			return tasksKernel(name, count, seed)
		default:
			return textAndMath(name, count, seed)
		}
	}
	if family == "computations" {
		return computationKernel(name, count, seed)
	}
	switch name {
	case "for_mix":
		for remaining := int32(count); remaining >= 1; remaining-- {
			seed = step(seed, uint64(remaining))
		}
		return seed
	case "while_mix", "tail_mix", "tail_if_mix", "tail_builtin_mix":
		for remaining := count; remaining > 0; remaining-- {
			seed = step(seed, uint64(remaining))
		}
		return seed
	case "match_dispatch":
		total := seed
		for i := int64(0); i < count; i++ {
			var factor uint64
			switch (seed + uint64(i)) & 15 {
			case 0:
				factor = 17
			case 1:
				factor = 3
			case 2:
				factor = 29
			case 3:
				factor = 7
			case 4:
				factor = 61
			case 5:
				factor = 11
			case 6:
				factor = 83
			case 7:
				factor = 5
			case 8:
				factor = 47
			case 9:
				factor = 19
			case 10:
				factor = 101
			case 11:
				factor = 31
			case 12:
				factor = 53
			case 13:
				factor = 23
			case 14:
				factor = 97
			default:
				factor = 13
			}
			total += factor * (uint64(i) + 1)
		}
		return total
	case "array_sum", "array_index_sum":
		return arrayKernel(count, seed, false, false)
	case "array_copy":
		return arrayKernel(count, seed, true, false)
	case "list_sum":
		return listKernel(count, seed)
	case "closure_capture":
		return closureCapture(count, seed)
	case "closure_churn":
		return closureChurn(count, seed)
	case "record_pipeline":
		rec := recordState[uint64]{value: seed, remaining: count}
		for rec.remaining > 0 {
			rec = recordState[uint64]{value: step(rec.value, uint64(rec.remaining)), remaining: rec.remaining - 1}
		}
		return rec.value
	case "integer128_mix":
		hi := seed
		lo := increment
		for remaining := count; remaining > 0; remaining-- {
			shrLo := (lo >> 43) | (hi << 21)
			shrHi := hi >> 43
			xLo := lo ^ shrLo
			xHi := hi ^ shrHi
			pHi, pLo := bits.Mul64(xLo, multiplier)
			pHi += xHi * multiplier
			var carry uint64
			lo, carry = bits.Add64(pLo, uint64(remaining), 0)
			hi = pHi + carry
		}
		return lo ^ hi
	case "float32_mix":
		single := float32(float32(seed&65535)/16.0) + 1.0
		for i := int64(0); i < count; i++ {
			single = float32(single*1.000001) + float32(float32(i&7)/16.0)
		}
		if single >= 18446744073709551616.0 {
			return ^uint64(0)
		}
		return uint64(single)
	case "float64_mix":
		realVal := float64(float64(seed&65535)/16.0) + 1.0
		for i := int64(0); i < count; i++ {
			realVal = float64(realVal*1.0000001) + float64(float64(i&7)/16.0)
		}
		if realVal >= 18446744073709551616.0 {
			return ^uint64(0)
		}
		return uint64(realVal)
	default:
		panic("unknown workload: " + family + "/" + name)
	}
}

func measure(family, name string, size int64, seed, expected uint64, repeats int) float64 {
	inputSize.Store(size)
	inputSeed.Store(seed)
	start := time.Now()
	for r := 0; r < repeats; r++ {
		actual := runKernel(family, name, inputSize.Load(), inputSeed.Load())
		sink.Store(actual)
		if actual != expected {
			panic(fmt.Sprintf("%s/%s: checksum mismatch: got %016x want %016x", family, name, actual, expected))
		}
	}
	return float64(time.Since(start).Nanoseconds()) / 1e6 / float64(repeats)
}

func parseU64Dec(s string) uint64 {
	v, err := strconv.ParseUint(s, 10, 64)
	if err != nil {
		panic(err)
	}
	return v
}

func parseU64Hex(s string) uint64 {
	v, err := strconv.ParseUint(s, 16, 64)
	if err != nil {
		panic(err)
	}
	return v
}

func main() {
	if len(os.Args) != 2 {
		panic("expected benchmark plan JSON path")
	}
	rawBytes, err := os.ReadFile(os.Args[1])
	if err != nil {
		panic(err)
	}
	var plan planSpec
	if err := json.Unmarshal(rawBytes, &plan); err != nil {
		panic(err)
	}
	workloads := make([]workloadOut, 0, len(plan.Jobs))
	var memBefore, memAfter runtime.MemStats
	for _, job := range plan.Jobs {
		for _, chk := range job.Checks {
			seed := parseU64Dec(chk.Seed)
			expected := parseU64Hex(chk.Checksum)
			actual := runKernel(job.Family, job.Name, chk.Size, seed)
			if actual != expected {
				panic(fmt.Sprintf("%s/%s: check mismatch at size=%d seed=%s: got %016x want %016x",
					job.Family, job.Name, chk.Size, chk.Seed, actual, expected))
			}
		}
		warmSeed := parseU64Dec(job.Samples[0].Seed)
		warmExpected := parseU64Hex(job.Samples[0].Checksum)
		for w := 0; w < 3; w++ {
			measure(job.Family, job.Name, job.Size, warmSeed, warmExpected, 1)
		}
		calibration := measure(job.Family, job.Name, job.Size, warmSeed, warmExpected, 1)
		repeats := 1
		if !plan.Quick {
			repeats = int(math.Min(10000, math.Ceil(20.0/math.Max(0.001, calibration))))
		}
		samples := make([]rawSample, 0, len(job.Samples))
		for _, smp := range job.Samples {
			seed := parseU64Dec(smp.Seed)
			expected := parseU64Hex(smp.Checksum)
			runtime.ReadMemStats(&memBefore)
			wall := measure(job.Family, job.Name, job.Size, seed, expected, repeats)
			runtime.ReadMemStats(&memAfter)
			samples = append(samples, rawSample{
				WallMs:         wall,
				Repeats:        repeats,
				Checksum:       smp.Checksum,
				AllocatedBytes: memAfter.TotalAlloc - memBefore.TotalAlloc,
				GCCollections:  memAfter.NumGC - memBefore.NumGC,
			})
		}
		gcStart := time.Now()
		runtime.GC()
		gcMs := float64(time.Since(gcStart).Nanoseconds()) / 1e6
		workloads = append(workloads, workloadOut{
			Family:              job.Family,
			Name:                job.Name,
			Checks:              len(job.Checks),
			Raw:                 samples,
			PostMeasurementGCMs: gcMs,
		})
	}
	out := map[string]any{
		"environment": map[string]any{
			"version":      runtime.Version(),
			"architecture": runtime.GOARCH,
			"os":           runtime.GOOS,
			"gomaxprocs":   runtime.GOMAXPROCS(0),
			"clock":        "time.Now monotonic wall time",
		},
		"workloads": workloads,
	}
	encoded, err := json.Marshal(out)
	if err != nil {
		panic(err)
	}
	fmt.Println(string(encoded))
}
