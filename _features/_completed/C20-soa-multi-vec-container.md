# C20: Structure-of-Arrays（SoA）コンテナの言語／コンパイラサポート（`@soa` / `MultiVec`）

| 項目 | 内容 |
| --- | --- |
| ID | C20 |
| 優先度 | P3（AST アリーナ・DFA 状態表・ECS・列指向データで「AoS の短い記述」と「SoA のキャッシュ効率・1 回確保」を両立する） |
| 規模 | XL |
| 依存 | [C09](C09-hash-map.md), [A07](A07-deriving.md), ([PR23](../../_perfs/_completed/PR23-vec-push-hot-cold-split-and-single-check.md)) |
| 後続 | – |
| 関連 | [PM01](../../_perfs/_completed/PM01-value-layout.md), [A50](A50-bit-packed-integer-records.md), [PR24](../../_perfs/_completed/PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-regex` との比較で `NodeArena.tz` が 11 本の並列 `Vec` を手書き管理して膨張・複数回 `realloc` チェックしていた分析から起票） |
| 承認 | 自律確定（`@soa` 属性による `<Name>Soa` 導出・単一容量検査・ゼロコピー列スライス射影を採用） |
| 改善する劣位 | キャッシュ局所性や SIMD 走査のために Structure-of-Arrays（SoA）を選ぶと、フィールド数分の `Vec` 宣言・初期化・`push_mut`・成長チェック・アクセサ関数をすべて手書きする必要があり、SLOC と `realloc` 分岐がフィールド数に比例して増大する |
| 主な影響ファイル | `src/syntax.rs`, `src/parser.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/formatter.rs`, `src/soa.rs`, `src/check.rs`, `src/check/builtins.rs`, `src/check/checker_expr.rs`, `src/check/names_lookup.rs`, `src/derive.rs`, `src/polymorph.rs`, `src/effects.rs`, `src/pinned_rules.rs`, `src/ownership/call_facts.rs`, `src/ownership/checker_body.rs`, `src/llvm_bulk.rs`, `src/const_rules.rs`, `src/const_static.rs`, `src/warnings.rs`, `src/semantic.rs`, `src/docgen.rs`, `src/api_diff.rs`, `src/check_incremental.rs`, `tests/small_vec.rs`, `tests/formatter.rs`, `tests/fast_backend.rs`, `tests/lsp.rs`, `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md`, `docs/architecture/03-frontend-and-types.md` |

## 目的

通常のレコード定義 `record Node { tag: i8u, flags: i8u, a: i32, b: i32, hash: i64u, ... }` 1 つから、**フィールドごとに独立した連続メモリ列を持ちつつ単一の `length` / `capacity`（およびオプションで単一スラブ確保）を共有する Structure-of-Arrays コンテナ**（Zig の `std.MultiArrayList(Node)` / Jai の `SOA` 相当）を利用できるようにし、**手書き並列 `Vec` のボイラープレート（数百 SLOC）と N 回の容量検査オーバーヘッドを同時に解消**する。

## 現状

- 正規表現 AST アリーナ（`tz-regex` の `NodeArena.tz`）、コンパイラの IR ノード表、DFA 状態メタデータ、物理／数値計算では、熱い走査ループが特定フィールド（例: `tag` と `flags` のみ）だけを読むため、AoS（`Vec<Node>`: 1 要素 48〜64 B）にするとキャッシュライン利用率が 1/16 以下に落ち、さらにアライメントパディングでメモリも膨らむ。
- そのため `tz-regex` の `NodeArena.tz` では SoA を採用したが、11 個のフィールドに対して：
  - レコード定義 11 行＋コンストラクタ `with_capacity` 11 行
  - 1 ノード追加 `alloc_raw` のたびに **11 回連続の `Vec.push_mut`（＝11 回の `len == cap` 分岐と 11 回の `length` インクリメント！）**
  - 各フィールドの getter / setter 関数群（約 120 SLOC）
  をすべて人間が手書きする必要があった。
- しかも 11 本の独立 `Vec` ではそれぞれの `len` が別変数であるため、コンパイラは「`id < tags.length` ならば `a[id]` や `hash[id]` も境界内である」ことを証明できず、フィールドを読むたびに境界検査が毎回発生する。

## 仕様（案）

D-59（主語＝最後の引数）を守りつつ、以下のいずれかの最小・明確な形で提供する（着手前に設計レビューで 1 つに確定）：

- **方式 A（`@soa` 導出／属性によるレコード専用 SoA コンテナ生成 — 最小・高親和）**:
  - `@soa`（または `deriving (Soa)`）を付けたレコード `Node` に対し、単一の `length: i64`・`capacity: i64`（および単一連続アロケーション内の列ポインタ群、または同期成長する列バッファ群）を持つ `NodeSoa` 型と操作群を自動導出する：
    - `with_capacity :: i64 -> NodeSoa`、`length :: ref NodeSoa -> i64`
    - `push_mut :: own Node -> ref mut NodeSoa -> i64`（**`len < cap` の容量検査が 1 回だけ！** 全フィールド列をまとめて 1 回で拡張し、`length` の更新も 1 回だけ！）
    - `get :: i64 -> ref NodeSoa -> Node`（`Copy` レコードの場合の再構築）、`set_mut :: i64 -> own Node -> ref mut NodeSoa -> unit`
    - **列スライスゼロコピー借用（SIMD・境界検査統合の決め手！）**: 各フィールド名に対するスライスアクセサ（例: `tags :: ref {r} NodeSoa -> ref {r} [i8u]`、`tags_mut` — ただし異なるフィールド間の同時可変スライス分割 `slices_mut` も借用規則と整合する範囲で提供）。すべて同じ `soa.length` を長さとして持つため、1 回の `id < NodeSoa.length (ref soa)` 検査で全列の境界安全性が揃う！
- **方式 B（ジェネリック組み込み型 `MultiVec<R>`）**:
  - 任意のレコード型 `R` に対してコンパイラ組み込みの `MultiVec<R>` を提供し、`MultiVec.push_mut (Node { ... }) (ref mut mv)` や列スライス射影 `MultiVec.items .tag (ref mv) -> ref [i8u]` を単相化時に展開する（Zig の `MultiArrayList(R)` と同等の使い勝手）。

## 設計

1. 非 `Copy` 所有フィールド（`string` や入れ子 `Vec`）を含むレコードに対する `Drop` / `clear` / `pop` 時の要素解放の健全性（`0 .. length` の各列要素を確実に解放し、未初期化 `length .. capacity` 領域を決して読まないこと！）を設計の中心に据える。
2. 単一チャンク確保（Zig `MultiArrayList` と同じく 1 回の `@tz.alloc` / `@tz.realloc` 内にアライメント順に全フィールド配列を配置する方式）を採用すれば、**`push` 時のアロケータ呼び出しも解放時の `@tz.free` もレコード全体のフィールド数に関わらず 1 回**で済む。
3. `src/ranges.rs`（[PR24](../../_perfs/_completed/PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md)）と連携し、`idx < MultiVec.length mv` が証明済みのブロックでは全フィールドアクセスから境界検査を除去する。
4. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 異なるサイズ・アライメント（`bool`, `i8u`, `i32`, `i64`, `f64`, `i8ux16`, 所有 `string`）を混在させたレコードで `0` 件から数万件までの `push_mut`・ランダム読み書き・列スライス `Simd.load`・`pop_mut`・スコープ脱出解放を実行し、アライメント違反・リーク・二重解放が **0 件** であることを全ホスト＋WASM（ASan 含む）で検証する。
- 11 フィールドのノード追加ループで、手書き 11 本 `Vec` と比べて `push_mut` の容量比較分岐が 11 回 → 1 回に減り、コード行数（SLOC）と実行時間の双方が改善することを検証する。

## 受け入れ条件

- [x] 単一のレコード定義から SoA コンテナを構築でき、`push_mut` の容量検査が 1 回に統合される。
- [x] 各フィールド列を連続スライス `ref [FieldType]` としてゼロコピー借用でき、`Simd.load` 等にそのまま渡せる。
- [x] アライメント・所有値 `Drop`・空コンテナ・最大長オーバーフロー検査が native / WASM で完全に健全である。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（バッチトレイン規約に従い分割章ソース `docs/language/01-overview-and-declarations.md`・`docs/language/03-types-and-memory.md`・`docs/architecture/03-frontend-and-types.md` を更新済み；`docs/language.md`・`docs/architecture.md`・`Tsuzuri-Reference` 合成は統合ブランチで一括実施）。

## 実装サマリー

- **構文解析・AST・フロントエンドキャッシュ・フォーマッタ**:
  - `src/syntax.rs`（`RecordDecl.soa`）および `src/parser.rs` で `@soa` レコード属性（非レコード宣言・重複指定・引数指定・`@packed`／`@c_layout` との併用を `E0002` で拒否）を実装し、`src/syntax_codec.rs`（`FRONTEND_FORMAT = 55`）・`src/formatter.rs` で往復符号化・インターフェースハッシュ反映・整形べき等性を実装。
- **不透明随伴レコード `<Name>Soa` と単一容量検査・単一境界検査操作群の自動導出**:
  - `src/soa.rs`・`src/check.rs`・`src/check/names_lookup.rs`・`src/check/checker_expr.rs` で、`@soa record Name<'a, ...>` から同一モジュール・同一可視性・同一型パラメーターの随伴レコード `<Name>Soa<...>`（`len: i64`・`cap: i64`・`col_k: Vec<Tk>`、`Checker::record_storage` により外部リテラル構築・フィールド参照・レコード更新・パターン分解を `E1022` で遮断）および操作群（`empty`、`with_capacity`、`length`、`capacity`、`is_empty`、`reserve_mut`、`push_mut`、`Copy` 制約付き `get`、`set_mut`、`pop_mut`、`clear_mut`、共有／排他列スライス `<f>`・`<f>_mut`・`col_<f>`・`col_<f>_mut`）と `Default<<Name>Soa<...>>`（`src/derive.rs`）を合成。
  - 0 フィールド空レコード・Region パラメーター `{r}`・借用参照フィールド（`E0002`）および `@soa` レコード／随伴コンテナへの直接 `Drop` 実装（`E1016`）を検証段階で拒否する一方、所有 `string`・配列・入れ子 `Vec`・利用者定義 `Drop` フィールドは正規 `Vec<Tk>` 列によって未初期化領域 `len ..< cap` に一切触れずスコープ脱出・早期 `return`・`clear_mut`・`set_mut` 時に確定的に自動解放。
- **内部 `Vec` プリミティブと LLVM `-O3` 境界検査統合・ツーリング対応**:
  - `src/check/builtins.rs`・`src/llvm_bulk.rs`・`src/effects.rs`・`src/ownership/`・`src/polymorph.rs` に合成関数専用の内部プリミティブ（`Vec.__grow_one_mut`・`Vec.__push_unchecked`・`Vec.__at_unchecked`・`Vec.__set_unchecked`・`Vec.__pop_unchecked`・`Vec.__slice_with_len`・`Vec.__mut_slice_with_len`）を追加。`push_mut` はホットパスで `Bool.likely (soa.len < soa.cap)` 1 回の比較分岐のみを実行して満杯時のみ `cold noinline` の `__grow_one` を呼び出し、列スライス射影は `soa.len` を直接 `%tz.array` 長さへ注入（`@llvm.assume` 付き）することで 1 回の `<Name>Soa.length` ガード配下の全列スライスアクセスから `@llvm.trap` を完全除去。`src/semantic.rs`・`src/docgen.rs`・`src/api_diff.rs`・`src/warnings.rs`・`src/check_incremental.rs` で LSP ホバー・ドキュメント生成・公開 API 差分検出・未使用 private 解析・インクリメンタル検査に対応。
- **検証**:
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`syntax_codec` 単体テスト、`suite_stdlib`（`small_vec`：異種サイズ・16 バイト SIMD `i8ux16`・所有 `string`・`Atomic` カウンタ付き利用者 `Drop` の 10,000 件追加・更新・`pop_mut`・`clear_mut`・早期 `return`・`Simd.load`／`Simd.store` 列スライス走査の Native／`wasm32` `-O0`/`-O3` 実行検証、および 11 フィールド `Node11` の `-O3` LLVM IR における `push_mut` 条件分岐 1 回・ガード付き 11 列読み出し `@llvm.trap` 0 回の検証、`std_argument_order`）、`suite_frontend`（`formatter`）、`suite_tooling`（`lsp`）、`fast_backend` 全件 PASS。

## 対象外

- 既存の通常 `Vec<T>` のメモリレイアウト変更（通常の AoS `Vec<T>` はそのまま維持する）。
