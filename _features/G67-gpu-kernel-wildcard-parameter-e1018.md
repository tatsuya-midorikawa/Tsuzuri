# G67: GPU カーネルのラムダの引数に `_` を書くと、確保・借用などを挙げる `E1018` になる

| 項目 | 内容 |
| --- | --- |
| ID | G67 |
| 優先度 | P3（`Gpu.init device n (\_ -> c)` のように添字を使わないカーネルが `check` を通らない。診断の文が原因（引数のパターン）を示さない。回避策は名前を付けること（`\_index -> c`）） |
| 規模 | S（カーネルの検査と WGSL・SPIR-V の出力が、ワイルドカードの引数を名前のない引数として扱う。または、対応しないなら引数のパターンを指す診断にする） |
| 依存 | [F07](_completed/F07-gpu-backend.md), [NC13](_completed/NC13-tensor-simd-parallel-and-gpu-kernels.md) |
| 後続 | – |
| 状態 | todo |
| 起票 | 2026-12-06（[M12](_completed/M12-gpu-presentation-to-window.md) の CI で、`std/Gpu.tz` の `Gpu.present` の文書例（`\_ -> 0xFF000000i32u`）が `targets.yml` の `test --doc std` で失敗して発見。M12 では例を `\_index` に直した。HEAD `eda87817` の release・debug のコンパイラでも同じ） |
| 承認 | 不要（今は拒否しているプログラムを受理する修正。拒否を続ける場合は診断の文だけを変える） |
| 主な影響ファイル | `src/gpu.rs`（カーネルの走査と出力）、`src/gpu/spirv.rs`、`tests/gpu.rs` |

## 現状

- 名前を付けた引数は通り、`_` だけが拒否される。

```text
$ cat Main.tz
def f :: ref Gpu.Device -> own i64 -> Gpu.Buffer<i32u>
fn f device n = Gpu.init device n (\_ -> 7i32u)
def main :: unit -> i32 = \() -> 0
$ tsuzuri check .
Main.tz:2:37: error[E1018]: GPU kernels do not support allocation, borrows, host calls, loops, tzroutines, or assertions
```

- `\i -> 7i32u` は `W1001`（未使用の局所変数）だけで通り、`\_index -> 7i32u` は警告もなく通る。
- `src/gpu.rs` のカーネルの走査（`GpuUnsupportedConstruct` を出す `match`）は、受け付ける型付き IR の式の種類を列挙し、それ以外をこの文で拒否する。ワイルドカードの引数を持つラムダの本体が、列挙にない式の種類（引数のパターンの照合か束縛）に変換されていると見られる。着手時に型付き IR で確かめる。

## 進め方

1. `\_ -> c` のラムダの型付き IR を確かめ、カーネルの走査と WGSL・SPIR-V の出力が、使われない引数として扱えるかを決める。扱うなら、`Gpu.init`・`Gpu.map`・`Gpu.map2`（片方だけ `_`）・`Gpu.reduce` の WGSL と SPIR-V が、名前を付けた引数のときと同じ計算になることを確かめる。
2. 扱わないなら、診断の位置と文を引数のパターンにする（`E1018` のまま、種類は今の `gpu_unsupported_construct`）。
3. `tests/gpu.rs` に上の例を足す。`docs/language.md` のカーネルの制限の節を、決めた動作に合わせる。

## 受け入れ条件

- [ ] 上の例が `check` を通る（または、引数のパターンを指す診断になる）。
- [ ] 名前を付けた引数のカーネルの生成 WGSL・SPIR-V・IR が変わらない。
