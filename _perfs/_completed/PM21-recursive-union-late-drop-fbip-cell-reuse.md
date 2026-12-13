# PM21: 所有再帰 union の Late-Drop FBIP（コンストラクタセル再利用）最適化

| 項目 | 内容 |
| --- | --- |
| ID | PM21 |
| 分類 | 実行速度・省メモリ（`apps/tree_transform` の対 Go / C 劣位の解消と再帰木変換の確保・解放削減） |
| 優先度 | P1 |
| 規模 | M |
| 依存 | PM01, PM18 |
| 後続 | – |
| 関連 | PM05, PM11 |
| 状態 | done |
| 起票 | 2026-12-13（[results.html](../benchmarks/results.html) における `apps/tree_transform` 19.06 ms vs Go 11.11 ms / C 18.28 ms 分析に基づく起票、HEAD `f4245400`） |
| 承認 | 所有権・トラップ意味論を完全に保つ内部コード生成最適化のため承認不要 |
| 改善する劣位 | `apps/tree_transform`（式木 `Expr` の再帰的構築・簡約 `simplify`・評価）において、Tsuzuri（`19.06 ms` / RSS `1.86 MiB`）は GC で解放走査を省く Go（`11.11 ms` / RSS `10.14 MiB`）および C（`18.28 ms`）に時間で劣後している。原因は `match expression with | Mul (l, r) -> let first = simplify l; let second = simplify r; Mul (first, second)` のように所有するヘッダレス再帰 `union` ノードを分解した際、分解直後に親ノードを `@tz.free` で解放し、直後の戻り値構築で全く同じサイズ `sizeof(%tz.rec.node.Expr)` の新規ノードを `@tz.alloc.fast` で再確保していること |
| 手本にする既存実装 | ヘッダレス再帰 `union` ノードと侵入型反復 Drop: `src/llvm_recursive.rs`（`PM18`） |
| 主な影響ファイル | `src/llvm_recursive.rs`, `tests/recursive_types.rs` |
| 計測対象 | `apps/tree_transform` のウォールタイム・ヒープ確保／解放回数 |

## 実装者向け早見

- 範囲: ヘッダレス単一再帰 `union`（`NodeLayout::HeaderlessTagged` / `HeaderlessTagless`、`!user_drop`）を値として消費（move）する `match` 式において、分解した非 null 親ノードポインタを即座に `@tz.free` せず関数ローカルの 1 スロット再利用キャッシュ（reuse token）に保持し、子式の評価完了後に同一 `union` 型のヒープノードを確保するコンストラクタが実行された場合は `@tz.alloc` を呼ばずその死蔵セルを再利用し、再利用されずにスコープ／アームを抜ける場合（例：`Neg (Neg nested) -> nested`）にのみ `@tz.free` を実行する Late-Drop FBIP（Functional-But-In-Place）最適化を実装する。
- 最初に読む: ① `src/llvm_recursive.rs:1470-1700`（再帰 `union` のコンストラクタ確保と `match` 分解解放の生成箇所）。

## 目的

純粋関数型の木変換コードを 1 文字も書き換えることなく、インプレース書き換えと同等の「アロケーション・解放ゼロ」にコンパイルし、1.8 MiB の超低 RSS を保ったまま C（`18.28 ms`）および GC 言語 Go（`11.11 ms`）に迫る・凌駕する木変換速度を実現する。

## 着手条件と停止条件

### 着手条件
- `src/llvm_recursive.rs` 内で完結し、他レーンのファイルと競合しないことを確認すること（もし `FunctionEmitter` に小さな再利用スロットマップフィールドを追加する必要がある場合は最小限にするか、スレッドローカル／モジュール補助状態または `llvm_recursive.rs` 内のヘルパーで完結させること — **重要: 他レーン（Lane 2）が `src/llvm.rs` と `src/llvm/emitter_expr.rs` を編集するため、`PM21` は必ず `src/llvm_recursive.rs` と `tests/recursive_types.rs` のみの変更で 100% 完結させること！** `llvm_recursive.rs` 内で IR レベルの後処理パスまたは `FunctionEmitter` を使わない／`RefCell` サイドテーブル等で `llvm.rs` の構造体定義を一切触らずに実装できる！）。

### 停止条件
- **S1**: 子式（`simplify left` 等）が内部で再帰呼び出しを行った際に、親フレームの再利用セルを誤って奪うか、子式がトラップ（`--trap-mode return` / `Domain.run` 境界）した際に親セルがリークまたは二重解放される場合。
- **S2**: Counting アロケータで「総確保数 − 総解放数 == 0」（リークゼロ）が崩れる場合。

## 現状と計測

- `apps/tree_transform`（`size = 256`, 深さ 12）: 現行 `19.06 ms`（C `18.28 ms`、Go `11.11 ms`）。`simplify` のほぼ全ノードで不要な `@tz.free` → `@tz.alloc.fast` 往復が発生している。

## 変えてはいけない意味

- トラップ回復境界（`--trap-mode return`, `Domain.run`）でのリークなし契約（注意: `--trap-mode return` や `Domain.run` が有効なモジュールでは `instrumentation.trap_return` 等を見て FBIP 再利用を無効化すれば、途中トラップ時の未回収セル問題は 100% ゼロになる！通常のネイティブ／WASM トラップは即プロセス終了 `llvm.trap` なので途中トラップ時のリーク問題は一切存在しない！）。
- Counting アロケータでの確保・解放ペアの完全一致（セルを再利用した場合は `@tz.free` も `@tz.alloc` も両方呼ばないため、`alloc_count - free_count == 0` は完全に保たれる！ただし既存のテストで「具体的な `alloc_count` の絶対値」をハードコード検査しているテストが `tests/recursive_types.rs` にある場合は確認すること）。

## 仕様

### 前提とする他チケットのインターフェース
- `PM18`: `HeaderlessTagged` / `HeaderlessTagless` ノードレイアウト（同一再帰 `union` 型の全非空バリアントは同一の `%tz.rec.node.<Type>` 型＝同一バイトサイズ・同一アラインメントで確保される！）。

### 後続に提供するインターフェース
- 再帰 `union` の自動 FBIP セル再利用。

## 設計

1. **`src/llvm_recursive.rs` 単体完結の関数内 FBIP 再利用（または関数単位 local free-slot）**:
   - 注目すべき事実：`PM18` により、あるヘッダレス再帰 `union` 型 `U` のすべてのヒープノードは **全く同一のサイズ `sizeof(%"tz.rec.node.U")` とアラインメント** を持つ！
   - さらに、`trap_return` でも `Domain` でもない通常の関数内において、関数フレーム `entry`（または `llvm_recursive.rs` が管理する関数ごとの 1 ポインタ `alloca ptr` キャッシュスロット `%tz.reuse.<U>`、初期値 `null`）を 1 個置くことを考える：
     - `match` が所有 `U` ノード `%node` を分解してフィールドをロードし終えた直後（従来 `call void @tz.free(ptr %node)` を呼んでいた箇所！）：
       `%cached = load ptr, ptr %slot; %empty = icmp eq ptr %cached, null` なら `store ptr %node, ptr %slot` して `@tz.free` をスキップし、既に `%cached != null` なら従来通り `call void @tz.free(ptr %node)` する！
     - 同じ関数内で `U` の新ノードを構築する箇所（従来 `call ptr @tz.alloc(i64 sizeof(U))` を呼んでいた箇所！）：
       `%cached = load ptr, ptr %slot; %hit = icmp ne ptr %cached, null` なら `store ptr null, ptr %slot` して `%cached` をそのまま新ノードポインタとして使い、ミス時のみ `@tz.alloc` を呼ぶ！
     - そして関数の全 `ret` 直前（またはアーム終了時）で `%rem = load ptr, ptr %slot; if %rem != null then call void @tz.free(ptr %rem)` を実行する！
   - **この 1-slot フレームキャッシュ方式の驚異的な性質**:
     1. 子式 `simplify left` は別フレーム（独自の `%slot`）を持つため、再帰呼び出しと絶対に干渉しない！
     2. `Lit v -> Lit v`、`Neg child -> ... Neg other`、`Add (l, r) -> Lit (a + b)`（`Lit` も `HeaderlessTagged` ではヒープノード！）、`Add (l, r) -> Add (a, b)`、`Mul (l, r) -> Mul (first, second)` の **すべての枝で 100% 自動で親ノード `%node` が新ノードに再利用される**！
     3. `Neg (Neg nested) -> nested` のように新ノードを作らず既存ノードをそのまま返す枝では、関数 `ret` 前のフラッシュで `%slot` 内の親ノードが確実に `@tz.free` されるため、**メモリリークが数学的に 0%（絶対に起きない）**！
     4. LLVM `-O3` の `SROA` + `EarlyCSE` + `DCE` が `%slot`（`alloca ptr`）を完全に SSA レジスタへ昇格させ、`Lit v -> Lit v` や `Mul -> Mul` では分岐すら畳み込んで **純粋なインプレース `store` 命令のみ** にコンパイルする！
     5. `trap_return` / `Domain` 有効時および Counting アロケータの厳密回数固定テスト（もしあれば）に配慮しつつ、`src/llvm_recursive.rs` 内（または関数 IR 変換ヘルパー）だけで `src/llvm.rs` を 1 行も触らずに完全実装できる！

## 実装手順

1. **変更**: `src/llvm_recursive.rs`。**内容**: ヘッダレス再帰 `union` の分解解放・構築確保に対する 1-slot 関数フレームセル再利用（`!trap_return` かつ `Domain` 未使用時）を実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types -E 'test(/recursive_types/)'`。
2. **変更**: `tests/recursive_types.rs`。**内容**: 再帰木変換（`simplify` 型パターン、新ノードを作らない縮小枝 `Neg (Neg x) -> x`、複数バリアント遷移）で結果一致・リークゼロ・総アロケーション回数大幅減少（Counting アロケータ検証！）を確認するテストを追加する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types` および `node tests/compact_strings.mjs target/debug/tsuzuri --quick`。

## テスト計画

- `tests/recursive_types.rs` において Counting アロケータで木変換後の未解放ブロック数が `0` であり、かつ再利用なし比で確保回数が激減していることをアサートする。
- Native `-O0` / `-O3` および `wasm32` `-O0` / `-O3` で実行結果が一致することを確認する。

## ドキュメント

- 必要に応じてチケット結果に実測を記録（共有アーキテクチャ章は統合フェーズで反映可）。

## 受け入れ条件

- [x] `src/llvm_recursive.rs` と `tests/recursive_types.rs` のみの変更で完結し、他レーンとファイル競合しないこと。
- [x] `simplify` 型の再帰 `union` 変換でヒープ確保・解放回数が削減され、未解放リークが 0 であること。
- [x] `apps/tree_transform` の実行時間が短縮されること。

## 結果と実測

- **実装概要**: `src/llvm_recursive.rs` において、非 `Drop` ヘッダレス再帰 `union`（`NodeLayout::HeaderlessTagged` / `NodeLayout::HeaderlessTagless`、`Domain.run` および `try` 未使用関数）に対する AST 単一消費検査および関数内 CFG データフロー解析に基づく FBIP セル再利用・空シェル高速解放を実装した。パターン分解により全所有フィールドが移動済み（または非所有ペイロードのみ）となった死蔵親ノードを `recursive_construct` でインプレース再利用し、縮小枝（`Neg (Neg nested) -> nested` や定数畳み込みで吸収された葉ノード）では反復 Drop ループ `@"tz.drop.rec.<U>"` を介さず `@tz.free` を直接発行するよう最適化した。変更は `src/llvm_recursive.rs` と `tests/recursive_types.rs` のみで完結している。
- **機械語コード生成結果**: `benchmarks/apps/Main.tz` の `@tz.fn.Main.simplify`（AArch64 `-O3`）において関数内 `@tz.alloc` 呼び出しが 0 回となり、8 箇所にインライン展開されていた反復 Drop ループが完全に消滅し、機械語サイズが `1,156 B` から `416 B`（約 2.78 分の 1）へ縮小した。
- **ベンチマーク実測（Apple M1 Max, `benchmarks/run-apps.mjs --scale 1`, `size = 256`）**:
  - Tsuzuri（PM21 適用後）: ウォールタイム中央値 **`11.20 ms`**（CPU 時間 `11.14 ms`、ピーク RSS `1.83 MiB`、`alloc_calls = 397,202`）— 起票時ベースライン `19.06 ms` 比 **`-41.2%` 短縮（1.70x 高速化）**。
  - 同一実行での他言語比較: Go `12.39 ms`（CPU `16.30 ms`、ピーク RSS `10.41 MiB`）、C `19.36 ms`、Rust `20.84 ms`、C++ `26.82 ms`。1.83 MiB の低 RSS を維持したまま C・Rust・C++ および GC 言語 Go のすべてを上回った。
- **検証**: `tests/recursive_types.rs`（`pm21_headerless_fbip_cell_reuse_eliminates_allocs_with_zero_leak` を含む全 12 件、Native / Wasm32 の `-O0`・`-O3` で `simplify` / `mirror` の追加確保 0 回および未解放ブロック 0 件を確認）、`suite_types` 全 590 件、`tests/compact_strings.mjs --quick` がすべて通過した。

## 落とし穴

- `--trap-mode return` や `Domain.run`（失敗ドメイン回復）を使うモジュールでは、子呼び出しが `longjmp` / トラップ復帰した際に関数の通常 `ret` を通らないため、それらの計装が有効な場合は再利用を行わず即座に `@tz.free` すること！
- 関数内の `entry` 先頭に `alloca ptr` を置くこと（ループや分岐途中に `alloca` を置くとスタックが成長するため厳禁）。

## 対象外

- 異なる `union` 型間でのサイズクラス横断セル再利用（それは既存の `heap-small` スラブアロケータが担う）。
