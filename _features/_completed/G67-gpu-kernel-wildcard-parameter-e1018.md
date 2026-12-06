# G67: GPU カーネルのラムダの引数に `_` を書くと、確保・借用などを挙げる `E1018` になる

| 項目 | 内容 |
| --- | --- |
| ID | G67 |
| 優先度 | P3（`Gpu.init device n (\_ -> c)` のように添字を使わないカーネルが `check` を通らない。診断の文が原因（引数のパターン）を示さない。回避策は名前を付けること（`\_index -> c`）） |
| 規模 | S（カーネルの検査と WGSL・SPIR-V の出力が、ワイルドカードの引数を名前のない引数として扱う。または、対応しないなら引数のパターンを指す診断にする） |
| 依存 | [F07](F07-gpu-backend.md), [NC13](NC13-tensor-simd-parallel-and-gpu-kernels.md) |
| 後続 | – |
| 状態 | done（2026-12-06。無条件単一アーム `TypedExprKind::Match` を GPU カーネル抽出・WGSL・SPIR-V で処理し、`\_ -> c` 等を受理。末尾の「実装と検証（2026-12-06）」） |
| 起票 | 2026-12-06（[M12](M12-gpu-presentation-to-window.md) の CI で、`std/Gpu.tz` の `Gpu.present` の文書例（`\_ -> 0xFF000000i32u`）が `targets.yml` の `test --doc std` で失敗して発見。M12 では例を `\_index` に直した。HEAD `eda87817` の release・debug のコンパイラでも同じ） |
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

- [x] 上の例が `check` を通る（または、引数のパターンを指す診断になる）。
- [x] 名前を付けた引数のカーネルの生成 WGSL・SPIR-V・IR が変わらない。

## 実装と検証（2026-12-06）

- **原因**: `src/parse_control.rs` の `explicit_lambda` は、`\_` や型注釈付きパラメータ（`\(_: i32)`・`\(x: i32)` 等）を生成識別子 `$lambda...` と `MatchOrigin::LambdaDestructuring` の単一アーム `ExprKind::Match` に脱糖し、`src/control.rs` がガードなし・単一選択肢・空の `steps` を持つ `TypedExprKind::Match` へ変換する（この AST 形式は `src/parse_canonical.rs` 等の既存規約と整合するため維持した）。`src/gpu.rs` の `extract_kernel_arity`・WGSL 生成器および `src/gpu/spirv.rs` の SPIR-V 生成器が `TypedExprKind::Match` を未対応として `E1018`（`GpuUnsupportedConstruct`）で拒否していた。
- **変更内容**:
  - `src/gpu.rs`: 単一アーム・ガードなし・単一選択肢・空 `steps` の `TypedExprKind::Match` を判定する `unconditional_match` を追加し、`extract_kernel_arity` で全子式を走査対象に含めた。また、`Wgsl::bind_local` を抽出して `TypedExprKind::Block` と無条件 `TypedExprKind::Match`（対象値とパターン束縛を順に評価・束縛して本体を評価）で共有した。
  - `src/gpu/spirv.rs`: `Emitter::bind_local` を抽出して `TypedExprKind::Block` と無条件 `TypedExprKind::Match` で共有し、`unit` 型の `TypedExprKind::Local` 参照を無値（`None`）として扱う処理を追加した。不変ローカル束縛は命令を追加せず既存の SSA 値を共有するため、`\_ -> c`・`\_ y -> ...`・`\x _ -> ...`・`\_ _ -> c` の SPIR-V バイナリおよび `weight` は命名引数版と一致する。命名引数のみの既存カーネルは `TypedExprKind::Match` を経由しないため、WGSL・SPIR-V・LLVM IR は不変。
  - `tests/gpu.rs`・`tests/gpu_spirv.rs`・`tests/gpu.mjs`・`tests/gpu_ops.mjs`: 再現ケース（警告ゼロ検証）、`Gpu.init`・`Gpu.map`・`Gpu.map2`（左・右・両側 `_`）・`Gpu.reduce`（左・右・両側 `_`）・`_relaxed`（`f32` / `f16`）・型注釈付き引数・`mut _`・副作用付きスカラー／`unit` 対象式（`i32` 折り返しを含む `input + 1` 参照検証および WGSL/SPIR-V の単一事前評価検証）・`unit` 対象式の検証、ならびに複数アーム `match`・ガード付きラムダ・非スカラー対象式・禁止構文・厳密 WGSL の `f32` 対象式の `E1018` 拒否テストを追加した。
  - `docs/language/05-control-and-expressions.md` および `docs/language.md`: GPU カーネル制約の節を更新し、ワイルドカード引数（`_`）や型注釈付きスカラー引数等の無条件単一アームパターン束縛の許容、および複数アーム・ガード・値照合付き `match` の `E1018` 拒否を明記した（`Tsuzuri-Reference` の `docs/stdlib/numeric/gpu.md` には `_` 禁止の記載がないため変更不要）。
- **検証結果**:
  - `cargo fmt --all -- --check`: 通過
  - `cargo clippy --workspace --all-targets -- -D warnings`: 通過
  - `cargo test --locked --test suite_codegen gpu`: 46 passed, 0 failed
  - `cargo nextest run --locked --workspace`: 4077 passed, 0 failed, 4 skipped
  - `node tests/gpu.mjs target/debug/tsuzuri`: 通過（1305 integer / 1315 relaxed f32 references, native/WASM O0/O3）
  - `node tests/gpu_ops.mjs target/debug/tsuzuri`: 11 checks passed（CPU / Vulkan 実機 / Auto / WASM）
  - `TSUZURI_BIN=target/debug/tsuzuri.exe node scripts/gen-docs.mjs --check && node scripts/check-cli-docs.mjs`: 通過（11 blocks 0 stale, 4 CLI checks 0 failed）
  - 再現ケースの `tsuzuri check`: 終了コード 0・警告なし
- **変更ファイル**: `src/gpu.rs`, `src/gpu/spirv.rs`, `tests/gpu.rs`, `tests/gpu_spirv.rs`, `tests/gpu.mjs`, `tests/gpu_ops.mjs`, `docs/language/05-control-and-expressions.md`, `docs/language.md`, `_features/_completed/G67-gpu-kernel-wildcard-parameter-e1018.md`, `_features/README.md`, `_features/_completed/M12-gpu-presentation-to-window.md`
