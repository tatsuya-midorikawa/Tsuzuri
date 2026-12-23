# GC69 付録: 長さの引数をバッファにまとめる規則の、長さが失われる反例

`src/bindgen_winmd.rs` の `map_api_function`（2801〜2870 行）の対応付けを写したモデルです。Lean 4.37.1 で、`sorry` なしに通ります。最後の `#eval` は、引数が 0〜5 個のシグネチャの数、今の条件で長さが失われる数、直した条件で失われる数を、`[(1, 0, 0), (2, 0, 0), (9, 0, 0), (64, 2, 0), (625, 27, 0), (7776, 364, 0)]` と表示します。

```lean
/-! `[NativeArrayInfo(CountParamIndex = c)]` のバッファと、その長さの引数の対応付け。
引数は 32 ビット整数（`int`）か、長さが引数 `c`（0 始まり）にあるバッファ（`buf c`）だけにする。 -/

inductive P | int | buf (c : Nat) deriving Repr, DecidableEq

/-- 生成した宣言の引数。`idx` は元の番号、`own` は自分の長さを C へ渡すバッファか（`@count(k, i32)`） -/
structure G where
  idx : Nat
  own : Bool
deriving DecidableEq

def params (ps : List P) : List (Nat × P) := (List.range ps.length).zip ps

/-- 長さの引数 `c` を指すバッファの数 -/
def users (ps : List P) (c : Nat) : Nat := ps.countP (· == .buf c)

/-- `src/bindgen_winmd.rs` 2801〜2870 行のループ。`merge` が真のとき、長さの引数を消してバッファにまとめる -/
def gen (merge : List P → Nat → Nat → Bool) (ps : List P) : List G :=
  ((params ps).foldl (fun (st : List Nat × List G) (idx, p) =>
    if st.1.contains idx then st else
    match p with
    | .int => (st.1, st.2 ++ [⟨idx, false⟩])
    | .buf c =>
      if merge ps idx c then (c :: st.1, st.2 ++ [⟨idx, true⟩])
      else (st.1, st.2 ++ [⟨idx, false⟩])) ([], [])).2

/-- 今の条件（2832・2853 行）: 長さの引数が直後にある整数 -/
def current (ps : List P) (idx c : Nat) : Bool := c == idx + 1 && ps[c]? == some .int

/-- 直した条件: さらに、その長さを指すバッファが 1 つだけ -/
def fixed (ps : List P) (idx c : Nat) : Bool := current ps idx c && users ps c == 1

/-- 参照する意味: C の関数は、`buf c` の先の要素を引数 `c` の数だけ読み書きする。
だから、どのバッファも、自分の長さを渡すか、長さの引数が宣言に残っているかのどちらかでなければならない。 -/
def lengthKept (merge : List P → Nat → Nat → Bool) (ps : List P) : Bool :=
  let g := gen merge ps
  (params ps).all fun (i, p) => match p with
    | .int => true
    | .buf c => ps[c]? != some .int || g.contains ⟨i, true⟩ || g.any (·.idx == c)

/-- 引数が `n` 個のシグネチャ全部 -/
def sigs (n : Nat) : List (List P) :=
  (List.range n).foldl (fun acc _ =>
    acc.flatMap fun t => (.int :: (List.range n).map .buf).map (· :: t)) [[]]

/-- 反例: `ScaleInto(result, source, count)`。`source` が `count` を消し、`result` の長さを決めるものがなくなる -/
theorem scale_into_loses_the_length : lengthKept current [.buf 2, .buf 2, .int] = false := by decide

/-- 引数が 2 個以下の反例はない -/
theorem no_smaller : ((sigs 1 ++ sigs 2).all (lengthKept current)) = true := by decide

/-- 直した条件では、引数が 3 個までの全部（75 個）で長さが残る -/
theorem fixed_keeps_the_length :
    ((sigs 1 ++ sigs 2 ++ sigs 3).all (lengthKept fixed)) = true := by decide

/-- バッファが 1 つなら、直した後も長さの引数をまとめる -/
theorem one_buffer_still_merges : gen fixed [.buf 1, .int] = [⟨0, true⟩] := by decide

#eval (List.range 6).map fun n => ((sigs n).length, (sigs n).countP (!lengthKept current ·), (sigs n).countP (!lengthKept fixed ·))
```
