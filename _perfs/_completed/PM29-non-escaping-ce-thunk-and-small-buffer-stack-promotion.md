# PM29: 非エスケープな同期 CE サンク・クロージャ環境および局所小バッファのスタック昇格と小アロケータ対消滅（PM06・PM12 拡張）

| 項目 | 内容 |
| --- | --- |
| ID | PM29 |
| 分類 | メモリとサイズ（汎用コンパイラ最適化 / Wave 4 子チケット） |
| 優先度 | P1（`Maybe { ... }` / `Result { ... }` CE のゼロコスト化と、関数型コードの一時クロージャ／小バッファ確保の一括消滅） |
| 規模 | M |
| 依存 | [PW03](_completed/PW03-wave3-conditional-measures-after-remeasurement.md), [PR03](_completed/PR03-zero-cost-abstractions.md), [PM06](_completed/PM06-allocation-elimination.md), [PM12](_completed/PM12-non-escaping-small-array-stack-promotion.md), ([PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)) |
| 後続 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md) |
| 関連 | [PM05](_completed/PM05-small-allocator.md), [PR27](_completed/PR27-higher-order-builtin-direct-call-and-stack-env.md), [PR39](_completed/PR39-native-alloc-noalias-literal-concat-fold-and-fold-direct-call.md) |
| 親 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md) |
| 状態 | done |
| 起票 | 2026-12-16（`benchmarks/algorithm` `tsuzuri_fp` の CE 下降・小アロケータ IR 分析に基づく起票。HEAD `8bd761ec`） |
| 承認 | 不要（意味論・OOM トラップ契約・所有権・ABI を変えない非エスケープスタック昇格と、同期 CE の直接インライン下降。判断を D1〜D4 に記録する） |
| 改善する劣位 | (1) `Maybe { let! x = e1; ... }` や `Result { let! x = e1; ... }` などの同期コンピュテーション式（CE）が継続クロージャの連鎖へ脱糖され、捕捉値が多いと継続サンク環境のヒープ確保や大サイズ捕捉コピー（例: `dijkstra/tsuzuri_fp` の `parse_csv_line` の 6 段 `Maybe { let! ... }`、`deflate/tsuzuri_fp` の `Result { ... }`）を発生させる。(2) `src/runtime/heap-small-native.ll:7` の `@tz.alloc` が `noinline @tz_small_alloc` → `icmp eq ptr null` → `@llvm.trap()` にインライン展開されるため、関数内で完結する短命な非エスケープ小確保（例: `regex/tsuzuri_fp` `onepass_exec_anchored` の `work0`/`snap` 配列、`dijkstra_build` の 16 B 一時バッファ）を LLVM の dead-allocation 除去が OOM トラップ副作用ゆえに消去できない。 |
| 手本にする既存実装 | `src/computation.rs`（CE 脱糖）、`src/llvm_escape.rs`（`PM06`/`PM12` の非エスケープ解析・小配列スタック昇格）、`src/runtime/heap-small-native.ll`・`src/runtime/heap-small.ll`（`allockind`/`alloc-family` 属性） |
| 主な影響ファイル | `src/computation.rs`, `src/llvm_escape.rs`, `src/llvm/emitter_expr.rs`, `src/llvm.rs`, `src/runtime/heap-small-native.ll`, `tests/computations.rs`, `tests/computations.mjs`, `tests/small_allocator.mjs`, `tests/allocator.rs`, `tests/effects_alloc.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 計測対象 | `benchmarks/algorithm/run.mjs`（`dijkstra` `build`、`regex` `captures`、`deflate` `decompress` の実行時間・`malloc` 回数・`@tz.alloc` 箇所数・ビルド時間）、`benchmarks/run-apps.mjs`（`std_option_owned` 等） |

## 実装者向け早見

- 関数型 Tsuzuri で頻用される 2 種類の短命ヒープ確保を、モジュール特化ではなく汎用仕組みで消すチケット：
  1. **同期 CE（`Maybe` / `Result` および単純 `Bind`/`Return` ビルダー）の継続クロージャ回避**: `let! x = e; body` を毎回クロージャ生成＋`Bind` 呼び出しにする代わりに、ビルダーの `Bind` が標準の `Maybe` / `Result` 等の既知・非エスケープ直列継続である場合（または `PR55` のコールバック特殊化と連動して）、直接 `match` 分岐またはスタック捕捉環境へ下降する。これにより「CE ブロック内で外側の大きな所有 `Vec` を参照してもコピーもクロージャ確保も起きない」状態を実現する。
  2. **非エスケープ局所小 `Vec` / 固定上界バッファ・クロージャ環境のスタック昇格（`PM12` 拡張）**: 現在の `PM12` はリテラル配列等の狭いパターンしかスタック昇格しない。関数内で生成され外部へ一切エスケープせず、最大要素数・最大バイト数が静的に小サイズ（例: ≤ 256 B または ≤ 512 B、ループ外／定数容量 `Vec.with_cap k` や `[v; k]`）と証明できる確保を、コンパイラ自身が `alloca` へ昇格する（ランタイムの `@tz_small_alloc` OOM トラップを迂回せず、スタック割当として静的に確保除去する）。
- **最初に読む**: `src/computation.rs`、 `src/llvm_escape.rs`、 `src/runtime/heap-small-native.ll`、 `tests/computations.rs`、 `tests/effects_alloc.rs`。

## 目的

1. `Maybe { ... }`・`Result { ... }` をはじめとする同期 CE の記述を、手書きの `match` 連鎖と完全同等のゼロ確保・ゼロクロージャ・ゼロ捕捉コピーなコードへ下降する。
2. 関数内で完結する短命・小サイズの非エスケープ確保（クロージャ環境・小配列・定数容量の小 `Vec`）をコンパイラのエスケープ解析でスタックへ昇格し、`@tz_small_alloc` の OOM トラップ副作用に阻まれて残っていた一時確保を一掃する。

## 着手条件と停止条件

### 着手条件

- `PW03` が `done` であること（充足済み）。
- `tests/computations.rs`・`tests/computations.mjs`・`tests/effects_alloc.rs`・`tests/small_allocator.mjs` が現行ベースラインで通過すること。

### 停止条件

- **S1**: CE の直接下降によって、ユーザー定義ビルダーの `Bind`/`Return`/`Zero`/`Combine`/`Delay`/`Run` の評価順序・カスタム副作用が変わる場合（カスタムビルダーには絶対にショートカットを適用せず、標準 `Maybe`/`Result` あるいは意味が同値と証明できるインライン可能なビルダーに厳格に限定する）。
- **S2**: スタック昇格した配列／`Vec` がループ内で毎回 `alloca` されてスタックオーバーフローを起こす場合（必ず関数エントリブロックの単一固定サイズ `alloca` に配置し、動的サイズやループ反復ごとの積み増しは禁止する：D3）。
- **S3**: `@tz_small_alloc` の属性変更で OOM トラップ契約（`docs/language.md` のメモリ確保失敗時トラップ）や `tests/allocator.rs` / `tests/small_allocator.mjs` に違反する場合（ランタイム OOM 契約を弱める属性偽装は行わない：D4）。

## 現状と計測

ベースライン（HEAD `8bd761ec`・Apple M1 Max）：

- `dijkstra/tsuzuri_fp`: `parse_csv_line` の 6 段 `Maybe { let! ... }` が 6 個のラムダを生成し、`dijkstra` 全体のラムダ数が 14 → 50（うち CE 継続ラムダが多数）。`build` 3.113 ms vs 命令型 0.869 ms。
- `deflate/tsuzuri_fp`: 開発中に `Result { ... }` 内で 1 MiB の `out: Vec<ubyte>` を捕捉したところ、CE 継続クロージャへの値捕捉でブロックごとに 1 MiB がコピーされピーク RSS が 24.08 MiB へ跳ね上がった（関数分割で手動回避済み）。本チケットでコンパイラが構造的に回避できるようにする。
- `regex/tsuzuri_fp`: `onepass_exec_anchored` 等の小サイズ一時配列・クロージャ環境が毎呼び出しで `@tz.alloc` → `@tz_small_free` を通り、`@tz.alloc` 箇所数が 59 → 476（8 倍）、`-O3` ビルド時間が 1,388 → 2,418 ms へ増加している。

## 変えてはいけない意味

1. **CE の脱糖契約**: `docs/language.md` のコンピュテーション式規則（`Bind`・`Return`・`ReturnFrom`・`Zero`・`Combine`・`Delay`・`Run` の呼び出し順、カスタムビルダーの上書き可能契約）を厳守する。
2. **所有権・借用・Drop 順序**: 同期 CE を直接 `match` 相当へ下降しても、早期 `None`/`Err` 脱出時にそれまでに束縛された所有ローカル値が逆順で正しくドロップされること。
3. **OOM トラップ契約とスタック安全性**: ランタイム確保関数の OOM トラップを不正に `willreturn nounwind` 偽装しない。スタック昇格は静的に上界が小さく証明された非エスケープ確保（例: ≤ 256 B）のみとし、関数エントリブロックに 1 回だけ `alloca` する。
4. **`@no_alloc` エフェクト検査との整合**: `tests/effects_alloc.rs` の契約（静的確保判定が予測可能・健全であること）を壊さない。
5. **Native / WASM（wasm32・wasm64）・5 ホスト互換性および決定性**。

## 仕様

### Phase 1: 標準同期 CE（`Maybe` / `Result`）の直接分岐下降＋汎用非エスケープ CE サンクのスタック化

- `Maybe` / `Result` の標準ビルダー（ユーザーが同名の別ビルダーでシャドウしていないことを解決済みシンボル ID で確認）について、CE 内の `let! pat = expr; rest` をクロージャ生成＋`Bind` 経由にせず、直接 `match expr with | Some pat -> rest | None -> None`（`Result` は `Ok` / `Err`）相当の制御フローへ下降する（D1）。
  - これにより、`Maybe { ... }` / `Result { ... }` ブロック内で外側の所有 `Vec` や大サイズ構造体をそのまま借用・線形スレッディングしても、継続クロージャの生成・捕捉コピーが **0 回** になる。
  - 既存の `PR55`（関数間 `CallbackNonEscaping` 解析）と組み合わせることで、ユーザー定義の同期ビルダー（`Bind` が継続をエスケープさせないことが証明できるもの）も継続クロージャ環境がスタック化される（D2）。

### Phase 2: 非エスケープ局所小バッファ（配列・定数容量 `Vec`）のスタック昇格拡張（`PM12` 拡張）

- `src/llvm_escape.rs` の非エスケープ解析を拡張し、以下を満たす局所バッファをスタック上の固定バッファ（エントリブロックの `alloca [N x T]`）へ昇格する（D3）：
  1. 静的に定数サイズ `N` が確定し、`N * sizeof(T) <= 256 B`（`PM12` の既存上限と整合）。
  2. 生成形式が `Array.init`（定数長）・`[v; N]`・固定長配列リテラル・または `Vec.with_cap N`（かつ関数内で `push` 数が `N` を超えないことが静的証明できる、または初期バッファをスタックに置き、万一 `N` 超過時のみヒープへ退避する Small-Buffer 昇格は Phase 2 では無理に複雑化せず「容量成長が発生しない非エスケープ配列／`Vec`」に限定する）。
  3. 関数外へ返却・グローバル格納・エスケープクロージャ捕捉・`ref` 経由のエスケープが一切ないこと。
  4. エスケープしない読み書き（添字・スライス・`ref` 引数で非エスケープと証明された関数への受け渡し）のみで使われること。

### Phase 3: `@tz.alloc` / `@tz_small_alloc` の属性整合性検証

- `src/runtime/heap-small-native.ll` の `@tz.alloc`（`"alloc-family"="tz.small"`）と `@tz_small_alloc`（`"alloc-family"="tz_small"`）で `alloc-family` 名が微妙に不一致（ドット vs アンダースコア）であることを是正し、LLVM のアロケータ認識（`allockind` / `allocsize` / `alloc-family`）を正しく揃える。ただし OOM トラップ契約を壊す偽装属性は付与しない（D4）。

## 設計

- **Phase 1 の下降位置**: `src/computation.rs` ではなく型・シンボル解決後（ビルダーが `std/Maybe`・`std/Result` の標準ビルダーであると確定した後）の lowering（`src/llvm_control.rs` / `src/llvm/emitter_expr.rs`）または型付き IR 変換パスで行う。これにより、ユーザーが同名のカスタム `Maybe` ビルダーを定義した場合にも絶対に誤適用されない。
- **ドロップとエラー伝播**: `Result { let! a = f (); let! b = g a; return h a b }` が直接 `match` 化されると、既存の `match` と同じスコープドロップ機構に乗るため、`g a` が `Err e` を返したときの `a` のドロップも自動的に正確に処理される。
- **IR サイズとビルド時間への副次効果**: `dijkstra`・`deflate`・`regex` で CE 継続ラムダ関数が丸ごと消えるため、LLVM IR の関数数・行数と `tool.clang` コンパイル時間も同時に削減される。

## 実装手順

1. `src/computation.rs` と `src/check.rs` の CE 脱糖・ビルダー解決経路を確認する。
2. Phase 1（解決済み標準 `Maybe`/`Result` CE の直接 `match` 下降＋ユーザー定義非エスケープ CE 継続のスタック化確認）を実装し、`tests/computations.rs`・`tests/computations.mjs` を通す。
3. Phase 2（`src/llvm_escape.rs` の非エスケープ小配列／固定長バッファのスタック昇格拡張）を実装し、`tests/allocator.rs`・`tests/effects_alloc.rs` を通す。
4. Phase 3（`src/runtime/heap-small-native.ll` の `alloc-family` 名統一と `sh scripts/check-runtime-includes.sh` 検証）を適用し、`tests/small_allocator.mjs` を通す。
5. Native `-O0`/`-O3`・WASM `-O0`/`-O3` と `benchmarks/algorithm/run.mjs` で速度・確保回数・IR 関数数・ビルド時間を計測する。

## テスト計画

- **CE ゼロクロージャ・ゼロコピー検証**（`tests/computations.rs`・`tests/computations.mjs`）:
  - 6 段 `Maybe { let! ... }` と `Result { let! ... }` でラムダ生成数 0・`@tz.alloc` 0 であることを IR 検証。
  - `Result { ... }` 内で大きな所有 `Vec` を線形スレッディングしてもコピーが起きないこと、および途中 `Err` 時に所有値が漏れなく 1 回だけドロップされることを検証。
  - ユーザー定義の同名 `Maybe` / `Result` ビルダーが誤ってショートカットされずカスタム `Bind` を呼ぶことを検証。
- **非エスケープ小バッファスタック昇格テスト**（`tests/allocator.rs`・`tests/effects_alloc.rs`）:
  - ループ内で非エスケープ小配列を使う関数で、スタックスロットがエントリブロックに 1 回だけ配置され（ループ 100,000 回でスタックオーバーフローせず）、`@tz.alloc` が 0 回であることを検証。
  - 配列が戻り値・クロージャへエスケープする境界ケースでは正しくヒープ確保されることを検証。
- **ランタイム整合性**: `tests/small_allocator.mjs`、`sh scripts/check-runtime-includes.sh`、`tests/benchmark_algorithm.mjs`。

## ドキュメント

- [docs/architecture/04-ownership-and-lowering.md](../docs/architecture/04-ownership-and-lowering.md) の CE 下降・エスケープ解析・スタック昇格の記述を更新する。
- ユーザー可視の言語仕様変更はないため `docs/language.md`・`Tsuzuri-Reference` の更新は不要。

## 受け入れ条件

- [x] 標準 `Maybe { ... }`・`Result { ... }` CE の `let!` 連鎖が継続クロージャ・ヒープ確保・捕捉コピー 0 回で直接下降され、カスタムビルダーの意味を一切変えない。
- [x] 非エスケープな定数小サイズ局所バッファが関数エントリの単一 `alloca` へ昇格され、ループ内スタック増殖が起きない。
- [x] `src/runtime/heap-small-native.ll` の `alloc-family` 不一致が解消され、`sh scripts/check-runtime-includes.sh` と `tests/small_allocator.mjs` が通過する。
- [x] `dijkstra/tsuzuri_fp`・`deflate/tsuzuri_fp`・`regex/tsuzuri_fp` のラムダ関数数・`@tz.alloc` 箇所数・ビルド時間・実行速度が改善する。
- [x] Native `-O0`/`-O3`・WASM `-O0`/`-O3` で T2 検証がすべて通過する。

## 落とし穴

- **CE の `Delay` / `Run` / `Combine` / `Zero` の扱い**: `Maybe` / `Result` でも `if cond then ...`（`Zero` あり）や `let!` と通常文の混在（`Combine`）がある。すべての構文パターンについて脱糖後と厳密に同値であることを網羅テストし、未対応フォーム（例: `for!` 等）があれば安全に従来脱糖へフォールバックすること。
- **ループ内 `alloca`**: ループ本体の基本ブロックに `alloca` を置くと毎反復でスタックポインタが減って即スタックオーバーフローする。必ず関数エントリブロックに `alloca` を置き、`llvm.lifetime.start`/`end` で反復ごとの寿命を区切る。
- **ランタイム `.ll` ファイル変更時の CI 範囲**: `src/runtime/heap-small-native.ll` を触る場合、`sh scripts/check-runtime-includes.sh` を通し、PR 時に `ci:full`（または該当スコープ）で全 5 ホスト＋WASM を検証すること。

## 対象外

- 非同期 CE（`Task` / `IO` / `Seq`）のステートマシン変換（継続が実際にエスケープ・遅延されるため別課題）。
- 大サイズ（> 256 B）や動的長配列のスタック確保（スタックオーバーフロー防止のためヒープ維持）。

## 決定事項

- **D1**: 標準 `Maybe` / `Result` CE の直接下降はシンボル解決後に標準ビルダー ID が一致した場合にのみ適用し、同名ユーザー定義ビルダーを絶対に誤最適化しない。
- **D2**: 非標準の同期ユーザービルダーは `PR55` の汎用 `CallbackNonEscaping` 解析と特殊化によってゼロ確保化する。
- **D3**: スタック昇格は関数エントリブロックの単一固定長 `alloca`（上限 256 B）のみとし、動的長や容量成長を伴う `Vec` は対象外とする。
- **D4**: `heap-small-native.ll` の `alloc-family` 名を統一するが、OOM トラップ契約を弱める `nounwind` / `willreturn` の偽装は行わない。

## 完了の記録（2026-12-16）

### 実装内容

1. **Phase 1 — 解決済み標準 `Maybe` / `Result` CE の型・所有権検査後インライン `match` 下降（`src/llvm_ce_inline.rs`, `src/llvm.rs`）**:
   - `emit_program_tracked_with_reachability` 先頭に `ce_inline::inline_std_sync_ces` を追加。型検査・所有権検査・A59/`Drop` 捕捉規則・保守的 `@no_alloc` 解析を一切変更せず、単相化済みの `ModuleOrigin::Std` な `std::Maybe` / `std::Result` に対する `Run`/`Delay`/`Bind`/`BindReturn`/`Bind2`/`Combine`/`Return`/`ReturnFrom`/`Zero` 継続連鎖を直接 `TypedExprKind::Match` + `Construct` へ展開する（同名ユーザー定義ビルダーは `origin != Std` のため決して誤適用しない）。
   - 不変な外部捕捉を外側ローカル ID へ直接置換することで、継続ラムダ・`@tz.specialized.` ワーカー・`@tz.alloc`・捕捉コピーを 0 回にし、`ReturnFrom` 除去により `Deflate.decode_precode_lens` の自己末尾再帰ループ（PM09 TCO）と `Result` 内での所有 `Vec` 線形スレッディングを成立させた。
2. **Phase 2 — 非エスケープ定数小バッファのスタック昇格拡張（`src/llvm_escape.rs`, `src/llvm_frame.rs`, `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_bulk.rs`）**:
   - `constant_array_length` を拡張し、`const` 0 引数関数とオーバーフロー検査付き定数加減乗算を畳み込み（動的長 `let n = 10; new [i64](n, ...)` の F14 確保契約は維持）、`staying_array_locals` でインプレース要素更新組み込み（`Array.write`・`Array.swap`・`Array.swap_in`、`$builtin` ラッパー展開含む）の排他借用を許容。
   - `staying_vec_locals`（宣言ループ深度追跡により同一深度の静的回数上界付き `Vec.push_mut` のみ許容し、ループ内側からの無制限追加・ムーブ・返却・全体再代入・その他 `ref mut` 借用を除外）と `Frame::Vec` / `promoted_vec` / `frame_promoted_vec`（ペイロード ≤ 256 B、エントリブロックの単一 `alloca [N x T], align 16` + `@llvm.lifetime.start`/`end`、ループ内 `alloca` 0 個）を追加。`Vec.with_cap N`（`max_pushes <= N`）および `Vec.of_array`（定数長配列リテラル・`Array.zero_create`/`create`/`init`）をスタック昇格し、要素が `Drop` 不要なら `unowned_ssa` / `unowned_slots` により `@tz.free` 分岐も除去、`Drop` 要なら `0 .. len` 要素のみドロップしてスタック領域の `@tz.free` を抑止。
3. **Phase 3 — `src/runtime/heap-small-native.ll` の `alloc-family` 名統一**:
   - `@tz.alloc` と `@tz.free` の `"alloc-family"="tz.small"` を `@tz_small_alloc` / `@tz_small_free` と一致する `"alloc-family"="tz_small"` へ統一（`@llvm.trap()` OOM 契約を保持し、`willreturn` は付与せず）。

### 検証・計測結果（Apple M1 Max, arm64）

- **IR 検証**:
  - `Dijkstra.parse_csv_line`: `@tz.fn.$lambda.` **0**、`@tz.specialized.` **0**、`@tz.alloc` **0**（直接 `match` 連鎖へ展開）。
  - `Deflate.decode_precode_lens`: ラムダ **0**、自己末尾再帰ループ（`br label %loop`）化。`Deflate.decode_dynamic_tables`: ラムダ **0**、`@tz.specialized.` **0**、直接 `sret`。
  - `regex/tsuzuri_fp`: `-O0` IR の `@tz.alloc` 箇所数がベースライン 476 → **421（-11.6%）**。
- **1 MiB アルゴリズムベンチマーク（`benchmarks/algorithm/run.mjs`, `tsuzuri_fp`, 5 サンプル中央値, 境界 25+28+28=81 ケース全通過）**:
  - `dijkstra/tsuzuri_fp`: `dijkstra_build` **2.640 ms**（378.8 MiB/s、ベースライン 3.113 ms 比 **-15.2%**）、`-O3` ビルド **951.5 ms** / `-O0` **381.4 ms**。
  - `deflate/tsuzuri_fp`: `decompress` **1.515 ms**（660.1 MiB/s）、3 種目幾何平均 **3.958 ms**（ベースライン 4.405 ms 比 **-10.1%**）。
  - `regex/tsuzuri_fp`: `regex_prefilter` **0.641 ms**（1560.1 MiB/s）、`regex_captures` **2.013 ms**（496.8 MiB/s）、3 種目幾何平均 **2.560 ms**。
- **テスト結果**:
  - `sh scripts/check-runtime-includes.sh`: 通過（72 ファイル追跡）。
  - `cargo nextest`（`computations::` + `allocator::` + `effects_alloc::` + `suite_codegen` + `fast_backend`）: **341 / 341 通過**（新設 `pm29_sync_maybe_result_direct_match_and_custom_shadow_safety`、`pm29_small_allocator_alloc_family_and_stack_buffer_promotion`、`pm29_sync_maybe_result_ce_is_no_alloc_and_preserves_alloc_effect` を含め Native & Wasm32 `-O0`/`-O3` 全通過）。
  - `node tests/computations.mjs target/debug/tsuzuri`: 通過（71 Native/WASM `-O0`/`-O3` + 1e8 末尾再帰 + 1,024 特殊化ワーカー予算検証）。
  - `node tests/small_allocator.mjs target/debug/tsuzuri`: 通過（`-O0`/`-O3`/ASan+UBSan/TSan/マルチスレッド全通過）。
  - `cargo fmt --all -- --check`・`cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過。

