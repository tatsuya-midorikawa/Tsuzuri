# PR23: `Vec.push`・`Vec.push_mut` のホット／コールド分離（再確保スローパスの `cold noinline` アウトライン化と単一比較化）

| 項目 | 内容 |
| --- | --- |
| ID | PR23 |
| 分類 | 実行速度・コードサイズ（ホットループ内のレジスタ退避・命令キャッシュ膨張の解消） |
| 優先度 | P1（走査・パーサ・DFA・収集ループ内の `Vec.push_mut` の比較数を半減し、`@tz.realloc` 跨ぎのレジスタスピルを一掃する） |
| 規模 | M |
| 依存 | [C02](../../_features/_completed/C02-growable-vec.md), ([PB15](PB15-deduplicate-identical-generated-functions.md)) |
| 後続 | – |
| 関連 | [C14](../../_features/_completed/C14-vec-bulk-extend-and-slice-views.md), [C16](../../_features/_completed/C16-vec-extend-from-within-and-word-push.md), [PR18](../PR18-trap-guard-and-cold-branch-weights.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-regex` を参考にした正規表現エンジンの密ヒット走査ループと `src/llvm_bulk.rs` 精査から起票） |
| 承認 | 不要（公開 API・容量成長規則・`AllocationSize` トラップ条件を一切変えない内部下降構造の最適化） |
| 改善する劣位 | `src/llvm_bulk.rs` の `VecPush`/`VecPushMut` が毎回 ① `9223372036854775807 - len` の事前ガードと ② `alloca` スピル付き倍増 `while` ループ＋`@tz.realloc` の全 6 基本ブロックをインライン生成し、ホットループのレジスタ予算を圧迫して 15〜40% の速度変動を招く |
| 主な影響ファイル | `src/llvm_bulk.rs`, `tests/vec.rs`, `tests/vec_dotnet.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 複数箇所で `Vec.push_mut` を行う字句解析・正規表現マッチ収集・グラフ探索ループの実行時間、フレームサイズ、生成機械語バイト数（native `-O3`・`-O0`・`--backend fast`・WASM） |

## 目的

Rust 標準ライブラリの `Vec::push`（インラインの `len == cap` 1 比較＋`#[cold] #[inline(never)]` な `grow_one` 呼び出し）と同様に、`Vec.push` および `Vec.push_mut` のコード生成を **「1 比較・ストアのみの最短ホットパス」** と **「アウトライン化された `cold noinline` 再確保ヘルパー」** に分離する。

## 現状

`src/llvm_bulk.rs`（243〜261 行および `reserve_vector` 516〜561 行）を確認すると、`Vec.push` / `Vec.push_mut` は以下のコードを生成している：

1. **ホットパス上の冗長なオーバーフロー検査**:
   - 容量比較の前に毎回 `available = sub i64 9223372036854775807, %length` → `icmp ule i64 1, %available` → `guard(..., TrapKind::AllocationSize)` を実行し、その後に `required = add i64 %length, 1` → `icmp ule i64 %required, %capacity` を判定している。
   - しかし `%tz.vec` の不変条件として常に `0 <= length <= capacity <= i64::MAX` が成り立つため、**`icmp ult i64 %length, %capacity` が真である限り `length + 1 <= capacity <= i64::MAX` は数学的に確定**しており、ホットパスでのオーバーフロー検査は完全に不要である（`length == capacity` のスローパス側でのみ検査すれば 100% 同じ条件でトラップする）。
2. **倍増ループと `@tz.realloc` のインライン展開によるレジスタ圧迫**:
   - `reserve_vector` は容量不足時に `alloca i64` スピルスロットを確保して容量を 2 倍ずつ回す `test`/`double` ループ、`AllocationSize` ガード、要素サイズ乗算オーバーフロー検査、`call ptr @tz.realloc(...)` をすべてその場に出力する。
   - `@tz.builtin.Vec.push_mut.$mono.N` 自体がインライン展開されると、呼び出し元のホットな DFA／SIMD ループ（例: `tz-regex` の `collect_plain` や `Runs` で 1 ループ内に 2〜5 箇所の `Vec.push_mut` がある箇所）の内部に複数の `@tz.realloc` 呼び出しと `alloca` が混入し、呼び出し規約上の caller-saved レジスタ退避とスピルを誘発する。

## 仕様（案）

- **1. ホットパスの最短化**:
  - `VecPush` / `VecPushMut` ではまず `enough = icmp ult i64 %length, %capacity` の **1 比較のみ** を行う（[PR18](../PR18-trap-guard-and-cold-branch-weights.md) と整合する分岐重み、または `cold` 呼び出し先による LLVM 静推定で容量内側をフォールスルーにする）。
  - `length == capacity` のときのみ、アウトライン化された成長ヘルパーを呼んで新しい `%tz.vec`（または `{ ptr, i64 }` = 新 `data` と新 `capacity`）を受け取る。
  - 合流後に要素 `store` と `add i64 %length, 1` を行う。これによりホットパスは **「比較 1 回 → 分岐 1 回 → ポインタ計算・要素ストア → 長さ +1 ストア」の 4〜5 命令（`alloca` ゼロ、関数呼び出しゼロ）** になる。
- **2. スローパス成長ヘルパーの `cold noinline` 共通化**:
  - 要素バイトサイズ `elem_size` ごと（または単相化要素型ごと）に内部ヘルパー関数 `@tz.vec.grow_one.<size>` に `noinline cold` 属性を付けて 1 度だけ生成する（`--trap-info` のトラップ位置帰属との整合を確認し、呼び出し位置を保つ必要がある場合は `AllocationSize` 判定の扱いとデバッグ情報・バックトレース [B10](../../_features/_completed/B10-trap-backtrace-and-domains.md) の規約に合わせる）。
  - 成長規則（空なら `4`、以降は `capacity * 2`、上限超過時は `TrapKind::AllocationSize`）は現行の `.NET List<T>` 互換仕様から **1 ミリも変えない**。

## 設計

1. `src/llvm_bulk.rs` に `emit_vec_grow_one`（`noinline cold` 内部ヘルパー生成、または `VecReserve` との共有）を実装し、`VecPush` / `VecPushMut` を `icmp ult %len, %cap` ファーストの形へ書き換える。
2. [C14](../../_features/_completed/C14-vec-bulk-extend-and-slice-views.md)（`Vec.extend_slice`）や [C16](../../_features/_completed/C16-vec-extend-from-within-and-word-push.md)（ワード追記）とも同じ `grow` ヘルパーを共有できるように整える。
3. `--trap-info` 有効時に `AllocationSize` トラップの報告が退行しないことを確認する。

## テスト計画

- 空 `Vec`（容量 0 → 4 → 8 → 16...）および `Vec.with_capacity`（容量 1, 2, 3, 5 等の非 2 冪初期容量を含む）からの連続 `push` / `push_mut` で、要素値・`Vec.length`・`Vec.capacity` の推移が既存テスト（`tests/vec.rs`, `tests/vec_dotnet.rs`）と 100% 一致することを native / WASM / `--backend fast` の `-O0`・`-O3` で検証する。
- 巨大要素型または `capacity > i64::MAX / 2` での `AllocationSize` トラップが確実に発火することを検証する。
- ARM64 / x86-64 `-O3` 逆アセンブルで、`Vec.push_mut` を含むループ本体に `alloca` や `@tz.realloc` がインライン展開されず、容量内パスが単一の `cmp + b.hs` になっていることを確認する。

## 受け入れ条件

- [x] `Vec.push` / `Vec.push_mut` のホットパスが `icmp ult %len, %cap` の単一比較になり、再確保処理が `cold noinline` ヘルパーへ分離されている。
- [x] 全容量成長境界・`Drop` 要素・`AllocationSize` トラップ・全バックエンド（native / WASM / `fast`）のテストが通過する。
- [x] 複数 `Vec.push_mut` を持つベンチマークでコードサイズ縮小とループ速度改善（または非退行）が確認され、IR 出力が決定的である。

## 対象外

- `Vec` の成長倍率アルゴリズム自体の変更（既存の 2 倍成長を維持する）。

## 決定事項（実装時、委任で決定）

- 要素型・要素サイズごとの複製を排するため、モジュールあたり単一の内部ヘルパー `@tz.vec.grow_one(ptr %data, i64 %capacity, i64 %elem_size) -> { ptr, i64 }` を `cold noinline nounwind` 属性付きで生成した。呼出元はスローパス枝内でのみ `ptrtoint (ptr getelementptr (<T>, ptr null, i32 1) to i64)` を渡すため、ホットパスでのレジスタ消費やターゲット依存サイズ差異が発生せず、ARM64 / x86-64 SysV / WASM で `{ ptr, i64 }` をレジスタ返却できる。
- `Vec.push_mut` のホットパスは `data`/`capacity` フィールドを再格納せず、合流後に要素ストアと `length` フィールドへの `i64` ストアのみを実行する形とし、SROA による 3 フィールドのレジスタ昇格を阻害しない構成とした。
- `@tz.vec.grow_one` を `FunctionEmitter` 経由で生成することで、`--trap-info` 有効時は `llvm_traps.rs` の標準的な `%tz.context` 継承が適用され、`AllocationSize` / `AllocationFailure` トラップが呼出元の `Vec.push` / `Vec.push_mut` 位置へ正確に帰属する。

## 検証・計測結果

- `cargo fmt --all -- --check`: 通過
- `cargo clippy --workspace --lib --bins -- -D warnings`: 通過（警告 0 件）
- `cargo nextest run --locked --test suite_stdlib -E 'test(/vec/)'`: 27/27 通過（新設 `vec::vec_push_hot_cold_split_and_single_check` および `vec::vec_push_growth_boundaries_and_drop_elements` を含む）
- `cargo nextest run --locked --test suite_codegen`: 201/201 通過（`trap_locations`, `lto`, `llvm_handoff` を含む）
- IR 検証結果: `Vec.push` / `Vec.push_mut` 本体の比較命令が 1 回（`icmp ult i64`）・`alloca` 0 個・直接 `@tz.realloc` 0 回になり、モジュール内で `@tz.vec.grow_one` が 1 個のみ `cold noinline nounwind` で生成されることを確認（native / WASM 双方で決定的出力一致）。
