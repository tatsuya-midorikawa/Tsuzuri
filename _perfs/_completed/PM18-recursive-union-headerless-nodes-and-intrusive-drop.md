# PM18: 再帰 union ヒープノードの 24〜32B ランタイムヘッダ除去と死蔵ペイロード侵入型反復 Drop

| 項目 | 内容 |
| --- | --- |
| ID | PM18 |
| 分類 | 省メモリ・実行速度（再帰データ構造・AST・木構造のヒープ消費量を最大 66.7% 削減＋キャッシュ局所性向上） |
| 優先度 | P0 |
| 規模 | L |
| 依存 | [PM01](_completed/PM01-value-layout.md), [PM09](_completed/PM09-stack-and-tail-calls.md), [B07](../_features/_completed/B07-user-drop.md), ([C10](../_features/_completed/C10-shared-ownership.md)) |
| 後続 | – |
| 関連 | [PM05](_completed/PM05-small-allocator.md), [PM11](_completed/PM11-small-allocator-inline-fast-path.md), [PM15](PM15-default-compact-strings-and-small-allocator-on-native-exe.md) |
| 状態 | done |
| 起票 | 2026-12-12（`v2026.12.10` `apps/binary_trees`・`tree_transform` の生成 IR `%"tz.rec.node.*"` 解析に基づく起票、HEAD `feda2d07`） |
| 承認 | 不要（言語仕様・パターンマッチ意味論・`Drop` 実行順序・深さ無制限の定数スタック解放保証を一切変えない内部表現の縮小） |
| 改善する劣位 | `src/llvm_recursive.rs` が生成するすべての再帰 `union` ヒープノード（`%"tz.rec.node.<Ty>"`）が、生存中にもかかわらず先頭に `{ ptr next, ptr drop_fn, ptr clone_fn }`（24 B）＋`i32 tag`（パディング込み 8 B）＝計 32 B のヘッダを抱えている。そのため `Tree = Leaf | Node of Tree * Tree` が 1 ノード **48 B**（C / C++ / Rust の `16 B` の **3.0 倍**、`binary_trees` で 48.86 MB 確保）、`Expr` も 1 ノード **48 B**（`tree_transform` で 38.04 MB 確保）に達し、1 ノード生成ごとに余分な 4 回のメモリストアが発生している |
| 手本にする既存実装 | 再帰型ノード生成と定数スタック反復解放／複製: `src/llvm_recursive.rs`。共用体レイアウトと `null` ニッチ: `src/llvm_layout.rs`（`PM01`） |
| 主な影響ファイル | `src/llvm_recursive.rs`, `src/llvm_layout.rs`, `src/llvm.rs`, `scripts/lldb/tsuzuri_lldb.py`, `src/runtime/tsuzuri.natvis`, `tests/recursive_types.rs`, `tests/union_types.rs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-apps.mjs` の `binary_trees`・`tree_transform` における確保バイト数（`alloc_bytes`）・ピーク RSS・ウォールタイム、および深さ $10^6$ の線形木 Drop / Clone 定数スタック検証 |

## 実装者向け早見

- 範囲: `src/llvm_recursive.rs` の再帰 `union` ヒープ表現から不要な毎ノード関数ポインタ（`drop_fn`・`clone_fn` 計 16 B）と専用 `next` フィールド（8 B）を除去し、さらに有ペイロードバリアントが 1 個のみの 2 値再帰 `union`（`Leaf | Node(...)` 等）では `i32 tag`（8 B）も省略する。
- 最初に読む: ① `src/llvm_recursive.rs` 全体 ② `src/llvm_layout.rs` の `%"tz.rec.node.*"` 構造体定義出力箇所 ③ `scripts/lldb/tsuzuri_lldb.py` と `src/runtime/tsuzuri.natvis` の再帰ノード表示箇所。

## 目的

深さ 100 万段の再帰構造でもスタックオーバーフローを起こさない反復型 Drop / Clone の保証（`PM09`）と `B07` のユーザー定義 `Drop` 順序を 100% 維持したまま、`Tree::Node` を **`48 B → 16 B`（`-66.7%`、C/Rust と完全同一サイズ）**、`Expr` を **`48 B → 24 B`（`-50.0%`）** へ縮小し、メモリ消費量と実行時間の双方を劇的に改善する。

## 着手条件と停止条件

### 着手条件
- `apps/binary_trees` と `apps/tree_transform` の変更前 `alloc_bytes`・ウォールタイム・ピーク RSS を `target/perf/PM18-before/` に保存していること。

### 停止条件
- **S1（定数スタック保証の厳守）**: 深さ $10^6$ の片側連結再帰 `union`（および相互再帰 `union A` / `union B`、`Rc` を含む再帰型）の Drop または Clone でコールスタック伸長（再帰呼び出し）が発生する場合。
- **S2（ユーザー `Drop` 順序の厳守）**: `B07` D8（「親ノードのユーザー `drop` が先に 1 回走り、その後に子フィールドがキューイングされる」）の実行順序が変わる場合。
- **S3（デバッガ互換性）**: LLDB フォーマッタ（`tsuzuri_lldb.py`）および Visual Studio Natvis（`tsuzuri.natvis`）での再帰 `union` 表示が壊れる場合（必ず同期更新して `tests/debugger.mjs` を通すこと）。

## 現状と計測

`apps.ll`（lines 1060–1070）で確認された現行の `Expr::Lit` 生成命令は以下のとおりである：
- `%v4 = call nonnull ptr @tz.alloc(i64 48)`
- `field 0`: `store ptr null`（反復キュー用 `next` リンク、生存中は常時 `null`）
- `field 1`: `store ptr @"tz.drop.rec.Main.Expr"`（静的に既知のデストラクタ関数ポインタ）
- `field 2`: `store ptr @"tz.clone.new.rec.Main.Expr"`（静的に既知のクローン関数ポインタ）
- `field 3`: `store i32 0`（バリアントタグ `i32` ＋ 8B 整列パディング 4 B）
- `field 4`: ペイロード（`16 B`）

結果として、実データが 8〜16 B しかないノードに対して **毎回 32 B の固定オーバーヘッドと 4 回の冗長ポインタ／タグ書き込み** が発生している。

## 変えてはいけない意味

- 再帰 `union` の値セマンティクス、空バリアントの `null` 表現条件（`user_drop` 型では `null` をムーブ済み番兵専用に残す規則）、および定数スタック解放／複製。

## 仕様

### 前提とする他チケットのインターフェース
- `PM01` / `PM09` / `B07` / `C10`: 再帰型の検出、ユーザー `Drop` 呼び出し、共有参照カウント型との相互到達処理。

### 後続に提供するインターフェース
- ヘッダオーバーヘッド 0 バイトのコンパクト再帰 `union` ノード表現。

## 設計

1. **自己完結する単一再帰 `union`（圧倒的多数ケース）のヘッダ完全ゼロ化**:
   - 型 `U` から到達する再帰ノード型が `U` 自身のみ（`Expr` や `Tree` のように他型とヘテロジニアスな `%pending` キューを共有しない）である場合、反復 Drop ループ `@tz.drop.rec.<U>` は `ptr` が常に `U` のノードであることを静的に知っている！
   - 反復 Drop 手順（侵入型死蔵スロット再利用）:
     1. ノード `p`（ユーザー `Drop` がある場合は先に実行）のタグとペイロードをレジスタへロードする。
     2. 非再帰所有フィールド（`string` 等）をその場で Drop し、子である再帰 `U` ポインタ群 `c1, c2, ...` を取り出す。
     3. 役目を終えた親ノード `p` を即座に `@tz.free(p)` し、取り出した子のうち最初の 1 つを次反復の現在ノード `cur` に据え、2 つ目以降の子 `c_k` は **まだ未処理である `c_k` ではなく、小固定長スタック配列 `[64 x ptr]`（深さ 64 以下の平衡木はヒープもリスト操作も一切ゼロで超高速走査！）＋溢れた場合のみ解放前の死蔵親ノード `p` を `@tz.free` せず一時リンクリストノード `{ ptr next_dead, ptr child_to_visit }`（再帰ノードは必ず $\ge 8\text{ B}$、2 ポインタ未満の極小ノード型のみ 16B 最小サイズ保証）として再利用する**！
     - この「解放待ち死蔵親ノードをワークリストセルに転用し、ポップ時に `@tz.free` する」方式により、**追加ヒープ確保 0 回・最大スタック深さ $O(1)$・生存時ヘッダ 0 バイト** が数学的に完全両立する！
2. **単一有ペイロードバリアントのタグ省略**:
   - `empty_case(ty)` が `Some(empty_idx)` であり、かつ残りの有ペイロードバリアントが 1 個のみ（例: `union Tree = Leaf | Node of Tree * Tree`、または `Cons of T * List` 型）の場合、`ptr == null` なら `empty_idx`、`ptr != null` なら唯一の有ペイロードバリアントと確定するため、`i32 tag` フィールド自体を除去してペイロードのみ（`Tree::Node` = `{ ptr, ptr }` **16 B**）にする。
3. **相互再帰・ヘテロジニアス再帰型のフォールバック**:
   - 複数の異なる再帰型や `Rc` サイクルを跨ぐ一般ケースは、タグ付きポインタまたはコンパクトな最小ディスクリプタ（あるいは既存の汎用 `%pending` 経路）をそのまま維持することで複雑化を防ぐ。

## 実装手順

1. **変更**: `src/llvm_layout.rs`, `src/llvm_recursive.rs`。**内容**: 単一自己再帰 `union` の判定、ヘッダレス構造体定義（および 2 値 null ニッチ時のタグレス構造体）、死蔵親セル転用（＋小インライン配列）による定数スタック Drop / Clone 生成を実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types -E 'test(/recursive|union/)'`。
2. **変更**: `scripts/lldb/tsuzuri_lldb.py`, `src/runtime/tsuzuri.natvis`, DWARF 出力（`src/llvm_debug.rs` 該当箇所）。**内容**: 新ノードレイアウトに合わせてデバッガ表示を更新する。**確認**: `node tests/debugger.mjs target/debug/tsuzuri`。

## テスト計画

- `tests/recursive_types.rs` に、① 深さ $10^6$ の右偏・左偏二分木および多分岐木の構築・Clone・Drop（`-O0` / `-O3`、native / WASM）がスタックオーバーフローせず `Alloc` リーク 0 バイトで完走すること、② `user_drop` 付き再帰型の解放順序テスト、③ 相互再帰 `union` テストを追加する。

## ドキュメント

- `docs/architecture/04-ownership-and-lowering.md` の再帰型表現仕様および `docs/benchmarks.md` を更新する。

## 受け入れ条件

- [x] `apps/binary_trees` の `alloc_bytes` が `48,864,000 B` から `16,288,000 B`（`−66.7%`）へ、`apps/tree_transform` の `alloc_bytes` が `38,043,072 B` から `19,021,536 B`（`−50.0%`）へ減少すること。
- [x] 両ワークロードのウォールタイムが有意に短縮され、深さ $10^6$ の解放・複製テストおよび `tests/debugger.mjs` が全通過すること。

## 計測結果（検証済み）

`benchmarks/run-apps.mjs target/release/tsuzuri`（macOS ARM64、`-O3`、システムアロケータ、中央値）の実装前後比較:

| ワークロード | 指標 | 変更前 | 変更後 | 変化 |
| --- | --- | ---: | ---: | ---: |
| `binary_trees` | `alloc_bytes` | `48,864,000 B` | `16,288,000 B` | `-66.7%` |
| `binary_trees` | `wall_time` | `25.416 ms` | `22.923 ms` | `-9.8%` |
| `binary_trees` | `cpu_time` | `25.363 ms` | `22.867 ms` | `-9.8%` |
| `binary_trees` | `peak_rss` | `1,933,312 B` | `1,835,008 B` | `-5.1%` |
| `tree_transform` | `alloc_bytes` | `38,043,072 B` | `19,021,536 B` | `-50.0%` |
| `tree_transform` | `wall_time` | `19.939 ms` | `19.102 ms` | `-4.2%` |
| `tree_transform` | `cpu_time` | `19.918 ms` | `19.060 ms` | `-4.3%` |
| `tree_transform` | `peak_rss` | `2,015,232 B` | `1,949,696 B` | `-3.3%` |

深さ $10^6$ 右偏・左偏木および `[64 x ptr]` 溢れを誘発する二分・三分多分岐木の構築・Clone・Drop（`tests/recursive_types.rs`、Native / Wasm32、`-O0` / `-O3`、リーク 0 バイト）、`B07` D8 の `user_drop` 順序検証、`tests/debugger.mjs`、および `fast_backend` スイートの全通過を確認した。

## 落とし穴

- 単一フィールドの自己再帰型（例: `union Peano = Zero | Succ of Peano`、ペイロード `8 B`）で死蔵親セルをワークリストに使う場合、子は 1 個しかないためそもそもワークリストへのプッシュ自体が発生しない（単純な `while (cur != null) { next = *cur; free(cur); cur = next; }` の 1 ポインタ追跡ループだけで完走する！）。子が 2 個以上あるバリアントはペイロード自体が必ず $\ge 16\text{ B}$（WASM 32-bit では $\ge 8\text{ B} = 2 \times \text{ptr}$）あるため、常に `{ ptr next_work, ptr deferred_child }` の 2 ポインタが死蔵セル内に収まる！

## 対象外

- ユーザーコードのアリーナ自動変換（値セマンティクスのまま各ノードを最小化する）。

## 決定事項

- **D1（既定案）**: 相互再帰を含まない単一再帰 `union` にヘッダレス＋死蔵親セル転用ワークリストを適用し、相互再帰 SCC は既存の汎用ヘッダ経路を維持する。
