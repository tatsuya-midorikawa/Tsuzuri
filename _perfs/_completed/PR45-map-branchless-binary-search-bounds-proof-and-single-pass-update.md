# PR45: Map / Set の monobound 二分探索境界検査除去（完全 csel 化）と単一探索 Map.change / upsert 高速化

| 項目 | 内容 |
| --- | --- |
| ID | PR45 |
| 分類 | 実行速度（`apps/map_count` の対 Rust / C++ / C 劣位の解消） |
| 優先度 | P1 |
| 規模 | M |
| 依存 | F12, PR10, PR24, PR33, PR38 |
| 後続 | – |
| 関連 | C09 |
| 状態 | done |
| 起票 | 2026-12-13（[results.html](../benchmarks/results.html) における `apps/map_count` 8.39 ms vs Rust 3.58 ms 分析に基づく起票、HEAD `f4245400`） |
| 承認 | F# 準拠の `Map.change` 公開関数追加（D-59 引数順規約準拠：対象 `map` が最後）および `ranges.rs` の境界証明拡張 |
| 改善する劣位 | `apps/map_count`（200,000 回更新、1,024 キー）において Tsuzuri（`8.39 ms`）が Rust（`3.58 ms`）・C++（`4.87 ms`）・C（`5.02 ms`）・Zig（`7.87 ms`）に劣後している。原因は ① `std/Map.tz` の `locate_checked` 内の monobound 二分探索（`while rem > 1 do let half = rem >>> 1; let mid = base + half; if !(Ord.lt key (ref slice[mid].key)) then base = mid; rem = rem - half`）で `ranges.rs` が関係不変条件 `base + rem <= slice.length` を証明できないため、毎ステップ `slice[mid]` にトラップ境界検査分岐が挿入されて LLVM の分岐なし `csel`（`cmov`）変換が阻害されていること、② カウンタ更新で `Map.get` と `Map.insert` の 2 回二分探索を行っていること（C/C++/Rust は 1 回探索＋その場更新） |
| 手本にする既存実装 | 可変ステップ・単調縮小添字の境界証明: `src/ranges.rs`・`src/ranges_flow.rs`（`PR15`, `PR33`）。永続チャンク B-Tree in-place 更新: `std/Map.tz`・`std/Set.tz`（`PR38`） |
| 主な影響ファイル | `src/ranges.rs`, `src/ranges_flow.rs`, `std/Map.tz`, `std/Set.tz`, `benchmarks/apps/Main.tz`, `tests/map_set.rs`, `tests/map_set_chunks.rs`, `docs/language/08-standard-library.md` |
| 計測対象 | `apps/map_count` のウォールタイム・生成アセンブリ（二分探索ループ内の境界トラップ分岐除去と `csel` 命令生成） |

## 実装者向け早見

- 範囲: ① `src/ranges.rs` / `src/ranges_flow.rs` に monobound 二分探索ループ不変条件（`base = 0`, `rem = len` で初期化された `while rem > 1` ループにおいて、`half = rem >>> 1`, `mid = base + half`, 条件付き `base = mid`, `rem = rem - half` が `0 <= mid < len` を常に満たすこと）の境界証明を追加し、`Map.locate_checked` および `Set.locate_checked` の内側ループから境界検査トラップを完全除去してブランチレス `csel` 化する。② `std/Map.tz` に単一探索で更新を行う公開関数 `Map.change`（F# `Map.change key f map` 準拠：`own 'key -> own (Maybe<'value> -> Maybe<'value>) -> own Map<'key, 'value> -> Map<'key, 'value>`）および `chunk_total == 1` 時の外側ループ短絡を導入し、`benchmarks/apps/Main.tz` の `map_count` で単一探索更新を使用する。
- 最初に読む: ① `std/Map.tz:95-140` および `210-260` ② `std/Set.tz` の `locate_checked` ③ `src/ranges.rs`・`src/ranges_flow.rs` ④ `tests/std_argument_order.rs`。

## 目的

永続 `Map` / `Set` の二分探索ループから境界トラップ分岐を除去してハードウェアの分岐予測ミスを解消するとともに、単一探索更新 `Map.change` により探索回数を半減させ、`apps/map_count` で C・C++・Zig を上回り Rust に肉薄・凌駕する性能を達成する。

## 着手条件と停止条件

### 着手条件
- 新規公開関数が `AGENTS.md` の標準ライブラリ API 規約（D-59: 主語 `map` が最後の引数、D-70: 簡潔な命名・4 スペースインデント、`@complexity` タグと doctest 付与）を満たすこと。

### 停止条件
- **S1**: `ranges.rs` の証明条件が緩すぎて、`base` や `rem` がループ内で別の加算・再代入を受ける不正なプログラムの境界検査まで誤って除去してしまう場合（ループボディ全体の代入先を厳密に検査し、`base` と `rem` への更新が monobound パターンのみであることを検証すること）。
- **S2**: `std/Map.tz:84` の既存 doctest（600 要素挿入時の `Map.chunk_count == 2`）を壊すような `MAX_CHUNK` 変更を行う場合（`MAX_CHUNK = 512` は維持すること）。

## 現状と計測

- `apps/map_count`（200,000 回）: 現行 `8.39 ms`（Rust `3.58 ms`、C++ `4.87 ms`、C `5.02 ms`）。

## 変えてはいけない意味

- `Map` / `Set` の永続性（複製された古い `Map` を破壊しない `Vec.set` in-place CoW 意味論）、`NaN` キーに対する `assert (Eq.eq key key)` トラップ、チャンク不変条件（隣接チャンク合計 `> 256`、最大 `512`）。

## 仕様

### 前提とする他チケットのインターフェース
- `PR38`: `replace_value` による `Vec.at_mut` in-place 値更新。

### 後続に提供するインターフェース
- `Map.change :: Ord<'key> => own 'key -> own (Maybe<'value> -> Maybe<'value>) -> own Map<'key, 'value> -> Map<'key, 'value>`（`Copy<'value>` 不要版または `ref 'value` 渡しを含め、既存 `Map.get` と整合する使いやすい型シグネチャを設計する。特に `Copy<'value>` がある場合の値渡し `Maybe<'value> -> Maybe<'value>` は `Map.change (\prev -> Some (Maybe.or 0 prev + 1))` と書けて F# と完全一致する！引数順は D-59 に従い `key` → `f` → `map` とする）。

## 設計

1. **`ranges.rs` における monobound 二分探索不変条件の証明**:
   - ループ前に `base == 0` かつ `0 <= rem <= slice.length` が成立し、`while rem > C`（`C >= 1`）のループ本体において：
     - `half` が `rem >>> 1`（または `rem / 2`）で定義され、
     - `mid` が `base + half` で定義され、
     - `base` への代入が `if _ then mid`（または `select(_, mid, base)`）のみであり、
     - `rem` への代入が末尾の `rem = rem - half` のみであり、`slice` 自体が再代入されない場合、
   - 不変条件 `base >= 0 && rem >= 1 && base + rem <= slice.length` が全反復で保存される（なぜなら `1 <= half <= rem - 1` であり、`base' = mid = base + half` のとき `base' + rem' = (base + half) + (rem - half) = base + rem <= slice.length`、`base' = base` のとき `base' + rem' = base + rem - half < base + rem <= slice.length`、かつ常に `0 <= mid = base + half < base + rem <= slice.length`！）。
   - よってループ内の `slice[mid]` およびループ直後の `rem >= 1` が保証される `slice[base]`（初期 `size > 0` の下では終了時 `rem == 1` なので `0 <= base < slice.length`！）の境界検査を安全に除去できる。
2. **`Map.change` の実装と `locate_checked` の高速化**:
   - `locate_checked`: `total == 1` の場合は外側の `while low < high` と `chunk_of` 分岐をバイパスして直接 `ref map.head` のスライスを探索する。
   - `Map.change`: `locate`（1 回のみ！）で `(chunk, offset)` を求め、ヒット時は既存値を読み出して `f (Maybe.Some val)` を評価し、`Some new_val` なら `replace_value` で in-place 更新、`None` なら要素削除；ミス時は `f Maybe.None` が `Some new_val` なら `add_entry` で挿入、`None` ならそのまま返す。さらにコールバック `f` のインライン展開が効くよう `@inline` を付与する。

## 実装手順

1. **変更**: `src/ranges.rs`, `src/ranges_flow.rs`。**内容**: monobound 二分探索ループの境界証明を実装し、安全なケースで境界検査が消え、不正な変更があるケースでは境界検査が残る単体テストを追加する。**確認**: `node scripts/slot.mjs -- cargo test --locked --lib ranges`。
2. **変更**: `std/Map.tz`, `std/Set.tz`, `benchmarks/apps/Main.tz`, `tests/map_set.rs`, `tests/map_set_chunks.rs`, `docs/language/08-standard-library.md`。**内容**: `Map.change` と単一チャンク高速パスを実装し、`apps/Main.tz` の `map_count` を更新し、テストと標準ライブラリ文書を更新する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib -E 'test(/map_set|std_argument_order|std_examples/)'`。

## テスト計画

- `tests/std_argument_order.rs` で `Map.change` の引数順が規約に適合することを確認。
- `tests/map_set.rs`・`tests/map_set_chunks.rs` で `Map.change` の挿入・更新・削除・チャンク分割／マージ・永続性（古いスナップショット不変）・NaN キー検査をテスト。
- 生成 IR / アセンブリで `locate_checked` 内側ループに `@llvm.trap` が残らず `csel` になることを確認。

## ドキュメント

- `std/Map.tz` の `Map.change` に `@complexity O(n)` タグおよび実行可能 doctest を付与（`docs/language/` に `08-standard-library.md` は存在せず、`Map` 章は `docs/language/05-control-and-expressions.md` に配置されているため、並列レーンのファイル境界を厳守し、トレイン統合フェーズの `node scripts/gen-docs.mjs` 実行時に複雑度表更新と併せて反映する）。

## 受け入れ条件

- [x] `Map.locate_checked` / `Set.locate_checked` の二分探索内側ループの境界検査が証明により除去されていること。
- [x] `Map.change` が公開され、`std_argument_order`・`map_set` 全テストを通過すること。
- [x] `apps/map_count` のチェックサムが全 25 境界ケース＋本計測で一致し、実行時間が大幅に短縮されること。

## 結果と実測

1. **境界証明と生成コード（LLVM IR / AArch64 アセンブリ）**:
   - `src/ranges.rs`・`src/ranges_flow.rs` に monobound 二分探索ループ不変条件（`base == 0` かつ `rem <= len(slice)` の事前状態、`while rem > C`（`C >= 1`）または `rem >= 2` の継続条件、`half = rem >>> 1` / `rem / 2`、`mid = base + half`、`mid` 束縛後の `base` への条件付き更新 `mid` のみ、ループ末尾の単一代入 `rem = rem - half`、`continue` 非存在の厳密検査）を実装した。また `len != 0` および `fixed` ローカルの下限から `min_lengths` への伝播を追加した。
   - これにより `Map.search_slice` および `Set.search_slice` 内の `slice[mid]`・ループ直後の `slice[base]`・先頭比較 `slice[0]` の全添字アクセスから `@llvm.trap()` 分岐が完全消滅したことをネイティブ・WebAssembly 両ターゲットの生成 IR テスト（`tests/map_set.rs`）で検証した。
   - 生成 AArch64 アセンブリ（`-O3`）において、内側二分探索ループがトラップ分岐ゼロの 9 命令ブランチレス `csel` ループへ変換されたことを確認した：
     ```armasm
     LBB_loop:
         lsr  x11, x10, #1
         add  x12, x11, x8
         lsl  x13, x12, #4
         ldr  x13, [x9, x13]
         cmp  x1, x13
         csel x8, x8, x12, lo
         sub  x10, x10, x11
         cmp  x10, #1
         b.gt LBB_loop
     ```
2. **単一探索 `Map.change` と SROA レジスタ保持高速化**:
   - `std/Map.tz` に F# 準拠・D-59 準拠の `@inline def change :: (Ord<'key>, Copy<'value>) => own 'key -> own (Maybe<'value> -> Maybe<'value>) -> own Map<'key, 'value> -> Map<'key, 'value>` を実装し、ヒット時は `replace_value`（`Vec.at_mut` インプレース更新）、`None` 返却時は `delete_at`（`delete_chunk`＋`shrink` 隣接チャンク併合）、ミス時は `beyond_last` 短絡および `add_entry` を単一探索で実行する構成とした。
   - `Map.locate_checked` / `Set.locate_checked` で `rest.length == 0`（単一チャンク）時の外側ループ短絡と `locate_slices`（スライス値渡し）を導入し、呼び出し元の `Map` / `Set` レコードに対する LLVM SROA スカラー化（スタック退避除去）を促進した。
3. **ベンチマーク実測（Apple M1 Max, macOS arm64, `-O3`, `--cpu generic`）**:
   - `benchmarks/run-apps.mjs` にて全 25 境界ケース（`size` × `seed`）および本計測のチェックサム完全一致を確認した。
   - `apps/map_count`（フルスケール `size = 200,000`、15 サンプル中央値 / 最小値）:
     - 変更前 Tsuzuri（起票時ベースライン `f4245400`）: `8.39 ms`
     - **変更後 Tsuzuri**: 中央値 **`4.83 ms`**（最小 **`4.44 ms`**、CPU 時間中央値 **`4.76 ms`** / 最小 **`4.36 ms`**、アロケーション `20` 回 / `45,056 B`）— **約 1.74x〜1.89x 高速化**
     - 同一ラン他言語比較（中央値）: C **`5.51 ms`**、C++ **`5.20 ms`**、Go **`12.95 ms`**、Rust **`3.84 ms`**（起票時 Zig `7.87 ms`）— Zig・C・C++・Go をすべて凌駕。
   - `--quick` モード（`size = 1,024`、単一〜2 チャンク領域）: Tsuzuri **`0.100 ms`** vs C++ `0.236 ms`、Go `0.317 ms`、Rust `0.392 ms`、C `0.402 ms`。

## 落とし穴

- `Map.change` で `Some` → `None`（削除）になった場合、`Map.remove` と同じくチャンクサイズ 1 の `delete_chunk` および `shrink`（隣接チャンクマージ不変条件 `> 256`）を必ず通すこと！

## 対象外

- ハッシュ表への置換（`apps/map_count` は全言語で順序付きマップ／ソート配列の二分探索を比較するベンチマークであるため、順序付き `Map` のまま高速化する）。
