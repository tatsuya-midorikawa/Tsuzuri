# C20: Structure-of-Arrays（SoA）コンテナの言語／コンパイラサポート（`@soa` / `MultiVec`）

| 項目 | 内容 |
| --- | --- |
| ID | C20 |
| 優先度 | P3（AST アリーナ・DFA 状態表・ECS・列指向データで「AoS の短い記述」と「SoA のキャッシュ効率・1 回確保」を両立する） |
| 規模 | XL |
| 依存 | [C09](_completed/C09-hash-map.md), [A07](_completed/A07-deriving.md), ([PR23](../_perfs/_completed/PR23-vec-push-hot-cold-split-and-single-check.md)) |
| 後続 | – |
| 関連 | [PM01](../_perfs/_completed/PM01-value-layout.md), [A50](A50-bit-packed-integer-records.md), [PR24](../_perfs/_completed/PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-regex` との比較で `NodeArena.tz` が 11 本の並列 `Vec` を手書き管理して膨張・複数回 `realloc` チェックしていた分析から起票） |
| 承認 | 要確認（Zig `MultiArrayList(T)` 風の型駆動コンテナ `SoaVec<R>` / `@soa record` の API・スライス取得形式の確定） |
| 改善する劣位 | キャッシュ局所性や SIMD 走査のために Structure-of-Arrays（SoA）を選ぶと、フィールド数分の `Vec` 宣言・初期化・`push_mut`・成長チェック・アクセサ関数をすべて手書きする必要があり、SLOC と `realloc` 分岐がフィールド数に比例して増大する |
| 主な影響ファイル | `src/syntax.rs`, `src/check.rs`, `src/derive.rs`（またはコンパイラ組み込み生成）, `src/llvm/emitter_expr.rs`, `std/SoaVec.tz`（または組み込み `MultiVec`）, `tests/`, `docs/language.md`, `docs/architecture.md` |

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
3. `src/ranges.rs`（[PR24](../_perfs/_completed/PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md)）と連携し、`idx < MultiVec.length mv` が証明済みのブロックでは全フィールドアクセスから境界検査を除去する。
4. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 異なるサイズ・アライメント（`bool`, `i8u`, `i32`, `i64`, `f64`, `i8ux16`, 所有 `string`）を混在させたレコードで `0` 件から数万件までの `push_mut`・ランダム読み書き・列スライス `Simd.load`・`pop_mut`・スコープ脱出解放を実行し、アライメント違反・リーク・二重解放が **0 件** であることを全ホスト＋WASM（ASan 含む）で検証する。
- 11 フィールドのノード追加ループで、手書き 11 本 `Vec` と比べて `push_mut` の容量比較分岐が 11 回 → 1 回に減り、コード行数（SLOC）と実行時間の双方が改善することを検証する。

## 受け入れ条件

- [ ] 単一のレコード定義から SoA コンテナを構築でき、`push_mut` の容量検査が 1 回に統合される。
- [ ] 各フィールド列を連続スライス `ref [FieldType]` としてゼロコピー借用でき、`Simd.load` 等にそのまま渡せる。
- [ ] アライメント・所有値 `Drop`・空コンテナ・最大長オーバーフロー検査が native / WASM で完全に健全である。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- 既存の通常 `Vec<T>` のメモリレイアウト変更（通常の AoS `Vec<T>` はそのまま維持する）。
