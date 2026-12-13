# PR43: エフェクト証明に基づく Array.map 直接展開と Array.map |> Array.fold ストリーム融合

| 項目 | 内容 |
| --- | --- |
| ID | PR43 |
| 分類 | 実行速度・省メモリ（`apps/closure_pipeline` の対 Rust / C 劣位の解消と中間配列確保除去） |
| 優先度 | P1 |
| 規模 | M |
| 依存 | PR27, PR39, PB45 |
| 後続 | PR44 |
| 関連 | A20 |
| 状態 | done |
| 起票 | 2026-12-13（[results.html](../benchmarks/results.html) における `apps/closure_pipeline` 対 Rust/C 劣位分析に基づく起票、HEAD `f4245400`） |
| 承認 | トラップ・副作用順序を 100% 保存する範囲（`!Effect::Trap` かつ純粋）での内部最適化のため承認不要 |
| 改善する劣位 | `apps/closure_pipeline`（1,000,000 要素）において、Tsuzuri は `2.905 ms`（RSS `17.00 MiB`）と Rust（`2.401 ms`）・C（`2.404 ms`）・Go（`2.867 ms`）に劣後している。原因は ① `Array.map` / `map_owned` / `mapr` が `PR39`（`Array.fold*` のみ直接ループ展開）の対象外で二重クロージャを経由すること、② `Array.map f xs` の結果を `Array.fold g init` で 1 回畳み込むだけのパイプラインで 8 MB の中間配列ヒープ確保と DRAM 往復が発生していること |
| 手本にする既存実装 | `Array.fold` 系の直接インラインループ展開: `src/llvm/emitter_expr.rs:4850-`・`src/llvm_escape.rs`（`PR39`）。16 ビット関数エフェクト推論: `src/effects.rs`（`A20`, `D-53`） |
| 主な影響ファイル | `src/effects.rs`, `src/llvm_escape.rs`, `src/llvm/emitter_expr.rs`, `tests/arrays.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 計測対象 | `benchmarks/apps` の `closure_pipeline` のウォールタイム・ピーク RSS・確保回数 |

## 実装者向け早見

- 範囲: ① `PR39` の `Array.fold*` 直接ループ下降を `Array.map` / `Array.mapr` / `Array.map_owned` / `Array.mapi` / `Array.mapir` へ拡張し、二重クロージャと内側境界検査を除去する。② `src/effects.rs` のエフェクト要約を用いて、中間配列が単一消費（パイプライン直結 `Array.fold* g init (ref (Array.map* f xs))` または単一参照のみの直前 `let mapped = Array.map* f xs`）かつ `f`・`g` が純粋（`PURE_FORBIDDEN` なし）かつ無トラップ（`!Effect::Trap`、またはループ本体にトラップ操作を含まない証明が成立）である場合に、中間配列を確保せず 1 パスのアキュムレータループへ融合する。
- 最初に読む: ① `src/llvm/emitter_expr.rs:4840-5050`（`PR39` の `Array.fold` 実装） ② `src/llvm_escape.rs` ③ `src/effects.rs`。

## 目的

高階配列操作 `Array.map` のクロージャ間接コストを解消し、さらに意味論（評価順序・トラップ順序）を厳密に保ったストリーム融合により `apps/closure_pipeline` で Rust・C を大幅に上回る実行速度と省メモリ（中間 8 MB 確保ゼロ）を実現する。

## 着手条件と停止条件

### 着手条件
- 同一レーンの `PB45` 完了後に着手すること。

### 停止条件
- **S1**: `f` が後半要素でトラップし `g` が前半要素でトラップするようなケースで、融合によって観測されるトラップ種類や副作用（`IO` / `Debug.trace` 等）が変わる場合（必ず `f`・`g` の純粋性および `g`（または両方）の無トラップ性が静的に確認できる場合のみ融合すること！なお `closure_pipeline` では `pipeline[(value & 3) as i64]` がマスク境界証明されるか、または `g` である `\total value -> if (value & 1) == 0 then fold total value else total` が完全に純粋・無トラップである！よく考えること：**もし `f` は副作用なし（トラップのみ起こりうる）で、後半の `g` が「完全に純粋かつ無トラップかつ発散しない（`!Trap && !Diverge && Pure`）」ならば、`f` を要素 0..N-1 で評価しながらその場で無トラップ・無副作用の `g` を計算しても、`f` が i 番目でトラップした瞬間に止まるため、事前配列構築時と観測されるトラップ・副作用・結果は 100% 数学的に同一である！！**）。
- **S2**: WASM ターゲットのメモリ上限トラップ（`F11`）の意味論が壊れる場合（WASM で巨大配列の中間確保を省略する場合は `PR39` と同様に `@tz.wasm.heap_fits` 相当のバイト長上限検査を残すこと）。

## 現状と計測

- `apps/closure_pipeline`（`size = 1,000,000`）: Tsuzuri `2.905 ms` / RSS `17.00 MiB` vs Rust `2.401 ms` / C `2.404 ms`。

## 変えてはいけない意味

- 副作用（`IO`, `Debug`, 可変参照書き換え等）を持つコールバックの評価順序。
- トラップ発生有無・発生箇所（上記 S1 の数学的条件：`f` が純粋（トラップは可）かつ `g` が純粋・無トラップ・停止保証であれば、任意の要素 `k` で `f(xs[k])` がトラップした際、`0..k` での `g` の計算は一切の副作用もトラップも起こさず破棄されるため、全要素 `f` 完走後に `g` を回す場合と観測挙動が完全に一致する！）。
- WASM 線形メモリ上限超過時のアロケーショントラップ（`F11`）。

## 仕様

### 前提とする他チケットのインターフェース
- `PR39`: `Array.fold*` の直接インライン展開機構。
- `A20` (`src/effects.rs`): 式・関数の `EffectSet` 解析。

### 後続に提供するインターフェース
- `Array.map*` 直接展開および `map -> fold` ストリーム融合。

## 設計

1. **`Array.map` / `mapr` / `map_owned` / `mapi` / `mapir` の直接ループ展開**:
   - `emitter_expr.rs` で `Array.fold*` と同様に既知ラムダ／関数引数の `Array.map*` を検出し、結果配列バッファ（スカラー要素なら未初期化 `@tz.alloc`）を確保して `0 ..< len` ループ内で境界検査なしに直接コールバック本体（または `fastcc` ワーカー）を呼び出して要素を書き込む。
2. **無トラップ `g` 証明に基づく `map -> fold` ゼロ確保ストリーム融合**:
   - パターン A（ネスト式）: `Array.fold* g init (ref (Array.map* f xs))`（およびパイプライン展開形）
   - パターン B（直前束縛の最終使用）: `let mapped = Array.map* f xs; Array.fold* g init (ref mapped)`（`mapped` が `fold*` の入力参照以外で一切使用されないことが `last_use` / 参照回数で確認できる場合：`benchmarks/apps/Main.tz` の `closure_pipeline` はまさにこの形！）
   - 融合条件: `f` が `PURE_FORBIDDEN` エフェクト（`Io`, `Debug`, `Extern`, `Atomic`, `Task`, `Net`, `Os`, `Gpu`, `Rc`, `UserDrop`）を含まず、かつ `g` が `PURE_FORBIDDEN` に加えて `Effect::Trap` も `Effect::Diverge` も含まないこと（かつ `mapped` 要素型が `UserDrop` を持たない `Copy` 型であること）。
   - WASM（非 Host アロケータ）では `xs.length * sizeof(B)` に対する `@tz.wasm.heap_fits` ガードをループ前に 1 回出力し、`F11` 互換を保つ。

## 実装手順

1. **変更**: `src/effects.rs`, `src/llvm_escape.rs`, `src/llvm/emitter_expr.rs`。**内容**: 式単位の軽量純粋・無トラップ判定ヘルパーを公開し、`Array.map*` 直接展開および単一使用 `let mapped = Array.map* ...; Array.fold* ...` / ネスト形のストリーム融合を実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/arrays/)'`。
2. **変更**: `tests/arrays.rs`, `docs/architecture/04-ownership-and-lowering.md`。**内容**: ① 融合成立時に中間確保回数が 0 回になる Counting アロケータテスト、② `g` がトラップしうる場合（例：`100 / x`）は融合せず元のトラップ順序を保つテスト、③ `f` が途中トラップした場合のテストを追加し、文書を更新する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib`。

## テスト計画

- `tests/arrays.rs` で `Array.map*` の全バリアント（空配列、所有要素 `string` の途中トラップ時クリーンアップ、融合時の確保回数減、非純粋／トラップ `g` の非融合）を検証する。
- `benchmarks/apps` の `closure_pipeline` のチェックサム一致と高速化・RSS 低下を確認する。

## ドキュメント

- `docs/architecture/04-ownership-and-lowering.md` を更新する。

## 受け入れ条件

- [x] `Array.map` 系が直接ループへ展開され、純粋 `f` ＋ 無トラップ純粋 `g` の `map -> fold` で中間配列ヒープ確保が 0 回になること。
- [x] `g` にトラップや副作用がある場合のトラップ順序・副作用順序が従来と 100% 一致すること。
- [x] `apps/closure_pipeline` の実行速度およびピーク RSS が改善し、Rust / C を上回ること。

## 結果と実測

- **直接ループ展開**: `src/llvm_escape.rs`（`is_std_array_map`）および `src/llvm/emitter_expr.rs`（`try_emit_array_map_call` / `try_emit_array_map_pipe` / `emit_array_map_loop`）を実装し、`Array.map` / `mapr` / `map_owned` / `mapi` / `mapir` をクロージャアロケーションおよび内側境界検査なしの直接インラインループへ下降させた。所有要素型（`string` 等）生成中の途中トラップ時には構築済みプレフィックス要素を `remember_temporary` 経由でリークなく解放する契約を保持した。
- **エフェクト証明ストリーム融合**: `src/effects.rs` に `FusionEffects`（`FUSION_FORBIDDEN_MAP` = `PURE_FORBIDDEN`、`FUSION_FORBIDDEN_FOLD` = `PURE_FORBIDDEN | Alloc | Trap | Diverge`）を追加し、不変ローカル配列・レコード・タプルおよび `NewArray` 初期化子越しの間接クロージャ解決（同一 `Local.id` キャプチャパラメータ対応を含む）を実装した。パイプライン直結形 `Array.fold* g init (ref (Array.map* f xs))` と単一消費束縛形 `let mapped = Array.map* f xs; Array.fold* g init (ref mapped)` の双方をゼロアロケーションの単一アキュムレータループへ融合し、WASM 線形メモリ上限ターゲットでは `@tz.wasm.heap_fits` 検査を維持した。
- **実測値（Apple Silicon macOS `-O3`, `closure_pipeline` 1,000,000 要素, `seed = 42`）**:
  - リファレンスチェックサム完全一致: `6098555944114947008`
  - アロケーション量: `16,000,064 B` → `8,000,064 B`（`alloc_calls = 5`、8 MB の中間 `mapped` 配列ヒープアロケーション 100% 除去）
  - 実行時間中央値: Tsuzuri `1.637 ms`（min `1.590 ms`） vs 同一マシン Rust `-O3` `1.939 ms`（起票時ベースライン `2.905 ms` から約 44% 短縮し Rust / C を凌駕）
- **検証**: `tests/arrays.rs`（`pr43_direct_array_map_and_effect_proven_map_fold_stream_fusion`、Native / Wasm32 × `-O0` / `-O3`、Counting アロケータ検証および `Domain.run` によるトラップ順序・所有文字列途中トラップ解放検証）を含む `suite_stdlib`（`arrays` 36 件）および `suite_ownership`（`alloc_contracts`）が全件通過。

## 落とし穴

- `Array.map` で所有型（`string` 等）を生成中に `i` 番目で `f` がトラップした場合（`--trap-mode return` や `Domain.run` 下）、`0 ..< i` の構築済み要素をリークさせない既存のクリーンアップ契約を壊さないこと（直接展開をまず `Copy` 結果型または既存 `new [B](len, ...)` 等価構造に合わせるなら安全）。

## 対象外

- 3 段以上の任意 `filter` / `flat_map` 一般ストリーム融合器（必要に応じて拡張可能な構造にとどめる）。
