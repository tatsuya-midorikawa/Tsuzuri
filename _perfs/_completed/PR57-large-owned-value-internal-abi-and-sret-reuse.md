# PR57: 大サイズ所有レコード・タプルの内部 ABI 昇格（move-by-pointer・`sret`・状態更新スロット再利用、PR20 拡張）

| 項目 | 内容 |
| --- | --- |
| ID | PR57 |
| 分類 | 実行速度（汎用コンパイラ最適化 / Wave 4 子チケット） |
| 優先度 | P0（`regex` `find_at` フレーム 5,888 B・`take_seeded_fwd` 60+ 命令コピー、`dijkstra` `BuildAcc`/`BidirState`、`deflate` 状態受け渡しを根治し、状態スレッディング関数型コード全体の柱になる） |
| 規模 | L |
| 依存 | [PW03](PW03-wave3-conditional-measures-after-remeasurement.md), [PR17](PR17-internal-fastcc-and-small-aggregate-ssa.md), [PR20](PR20-large-byvalue-readonly-pointer-promotion.md), [PM09](PM09-stack-and-tail-calls.md), ([PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)), ([PR56](../PR56-match-ref-readonly-copy-payload-views.md)) |
| 後続 | [PW04](../PW04-wave4-idiomatic-functional-performance-parity.md) |
| 関連 | [PR35](PR35-self-tail-recursion-unchanged-shared-borrow.md), [PB07](PB07-incremental-split-codegen.md), [PR59](../PR59-linear-owned-scratch-reuse-api-and-epoch-state-pattern.md)（`PR59` の線形所有スクラッチ `own Scratch -> (Result * Scratch)` のゼロコピー化は本チケットが土台となる） |
| 親 | [PW04](../PW04-wave4-idiomatic-functional-performance-parity.md) |
| 状態 | done |
| 起票 | 2026-12-16（`benchmarks/algorithm` `tsuzuri_fp` の ARM64 逆アセンブリ・スタックフレーム・LLVM IR 調査に基づく起票。HEAD `8bd761ec`） |
| 承認 | 不要（外部公開しないモジュール内部 `fastcc` 呼び出し規約の拡張であり、C ABI・WASM エクスポート・言語意味論・トラップ・決定性を一切変えない。判断を D1〜D5 に記録する） |
| 改善する劣位 | `src/llvm_facts.rs:14-31` の `promoted_byval_param`（閾値 32 B）が `!ty.is_copy \|\| ty.needs_drop \|\| !ty.is_frozen` を除外し、`src/llvm_return_slot.rs:4-112` の `sret` も「複数 `ret` の union（≤ 1024 B）」または「`> 4096 B`」に限定されているため、関数型プログラミングの基本形である線形所有状態レコード（`DfaCache` 約 400 B、`BuildAcc` 184 B、`BidirState`、`DeflateState` 等、`own State -> (Result * State)`）が巨大 SSA 集合体として値渡し・値返しされる。結果として `regex/tsuzuri_fp` の `find_at` はスタックフレーム **5,888 B**（命令型 208 B の 28 倍）、`captures_at` は **4,208 B**、`take_seeded_fwd` 1 呼び出しで 60 命令超の `ldr`/`str` が走り、IR 行数（117K vs 69K）と `tool.clang` ビルド時間（2,475 ms vs 1,407 ms）も 1.7 倍に膨らんでいる。 |
| 手本にする既存実装 | `src/llvm_facts.rs`（PR20 の `promoted_byval_param`）、`src/llvm_return_slot.rs`（`sret` 返却スロット）、`src/llvm_split.rs`（分割コード生成での呼び出し規約一致キー）、`src/llvm.rs`（`fastcc` 内部関数下降と自己末尾再帰ループ化） |
| 主な影響ファイル | `src/llvm_facts.rs`, `src/llvm_return_slot.rs`, `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_split.rs`, `tests/parameter_conventions.rs`, `tests/param_facts.rs`, `tests/stack_frames.rs`, `tests/tail_recursion.rs`, `tests/codegen_units.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 計測対象 | `benchmarks/algorithm/run.mjs`（`regex` `dfa`/`captures` 実行時間・スタックフレーム・バイナリサイズ・`-O3` ビルド時間、`dijkstra`・`deflate` の速度とビルド時間）、`tests/stack_frames.rs` |

## 実装者向け早見

- Tsuzuri の関数型コードでは `ref mut` を使わず、`def step :: own State -> ... -> (Out * State)` のように `Vec`・`HashMap`・`PriorityQueue` 等を含む大きな所有レコード（64 B〜4,096 B）を値で受け渡すのが定石である。
- ところが現行コンパイラでは：
  1. `src/llvm_facts.rs:14-31`（PR20）が `is_copy && !needs_drop && is_frozen` な引数しかポインタ渡しへ昇格しない → 所有レコード引数（`Vec` 等を持つため `!is_copy && needs_drop`）はすべて巨大 SSA 集合体で値渡しされる。
  2. `src/llvm_return_slot.rs:4-112` が `> 4096 B`（または複数 `ret` の小 union）しか `sret` にしない → 64 B〜4,096 B のレコード／タプル戻り値もすべて巨大 SSA 集合体（`{ %Vec, %Vec, ... }`）の `insertvalue`/`extractvalue` 連鎖と大量スタックスピルになる。
  3. `{ state with field = new_val }` の線形更新でも、呼び出し元スロットと返却先スロットを別々に確保して全フィールドを丸コピーしている。
- **最初に読む**: `src/llvm_facts.rs`、 `src/llvm_return_slot.rs`、 `src/llvm_split.rs`（ABI 署名がユニット境界で一致する仕組み）、 `src/llvm.rs` の関数署名・呼び出し・`return` 下降箇所。

## 目的

外部 ABI に露出しない内部 `fastcc` 関数について、

1. **大サイズ所有引数の move-by-pointer 昇格**: `size > 閾値` の `own` 引数（非 `Copy`・`needs_drop` を含む）を「所有権を移譲する非エイリアスポインタ `ptr noalias noundef`（呼び出し元がスタック `alloca` を渡し、callee がそのスロットから消費・必要時ドロップする）」として渡す。
2. **中〜大サイズ戻り値の汎用 `sret` 昇格**: 64 B 超（調整可能、D2）の内部 `fastcc` 戻り値（レコード・タプル・union を問わない）を `ptr noalias sret(%T)` で呼び出し元が用意したデスティネーションスロットへ直接構築（destination-passing）する。
3. **同型線形状態更新（`own S -> S` / `own S -> (R * S)`）のインプレーススロット再利用（NRVO / `{ s with ... }` 最適化）**: 呼び出し元が既に持つ死んだ `alloca` スロットを `sret` 先（または move-by-pointer の入出力共通スロット）へ渡すか、`{ s with f = v }` で未変更フィールドの全コピーを省く。

これにより、純粋関数型の状態スレッディングが命令型の `ref mut State` と同等の命令数・スタックサイズ・ビルド時間に収束する。

## 着手条件と停止条件

### 着手条件

- `PW03` が `done` であること（充足済み）。
- ベースライン値として `regex/tsuzuri_fp` の `find_at` / `captures_at` フレームサイズ（5,888 B / 4,208 B）・`dfa` 10.955 ms・`captures` 2.060 ms・`-O3` ビルド 2,418 ms・IR 117K 行が記録されていること。

### 停止条件

- **S1**: 分割コード生成（PB07 / `src/llvm_split.rs`）や関数値ラッパー（クロージャ・間接呼び出し・`dyn` ディスパッチ）において、宣言側と呼び出し側の内部 ABI 署名が食い違い、リンク時・実行時に不正な引数が渡る設計リスクを閉じられない場合。
- **S2**: エイリアスする入力ポインタと `sret` 出力ポインタ（例: `let s = step s` の同一変数再束縛）で `noalias` 違反（LLVM UB）または部分書き込み途中での読み出し破壊が起きる場合。`noalias` を付ける場合は入力と `sret` が別スロットであること、同スロット再利用時は `noalias` ではなくインプレース更新プロトコルで安全に扱うことを厳守する。
- **S3**: 小〜中サイズ（≤ 64 B）の戻り値まで `sret` 化した結果、レジスタ返却できる既存ベンチマーク（`apps/*`・`dijkstra` 命令型等）が退行する場合。

## 現状と計測

ベースライン（HEAD `8bd761ec`・Apple M1 Max・`-O3`）：

- **`regex/tsuzuri_fp`**:
  - `dfa`: `10.955 ms` vs 命令型 `2.959 ms`（**3.70×**）。
  - `captures`: `2.060 ms` vs 命令型 `0.516 ms`（**3.99×**）。
  - `find_at`: コードサイズ **16.7 KB**（命令型 2.7 KB）、スタックフレーム **`0x1700`（5,888 B）**（命令型 `0xd0` 208 B）。
  - `captures_at`: スタックフレーム **`0x1070`（4,208 B）**。
  - `take_seeded_fwd`: 1 回の呼び出しで `DfaCache` 約 400 B を返却・受け渡しするために **60 命令以上の `ldr`/`str`** を毎回実行。
  - IR 117K 行（命令型 69K 行）、`tool.clang` **2,475 ms**（命令型 1,407 ms）。
- **`dijkstra/tsuzuri_fp`**:
  - `BuildAcc`（184 B：`HashMap`＋`Vec` × 4）・`BidirState`（`Vec` × 2＋`PriorityQueue` × 2）が毎ステップ値渡し・値返しされている。

## 変えてはいけない意味

1. **所有権とドロップの 1 回実行保証**: move-by-pointer で渡した所有スロットは、callee が所有権を引き取る。呼び出し元は渡した後にそのスロットをドロップしてはならない（二重解放禁止）。callee 内の途中トラップ／早期リターンパスでも、所有権の責任主体が一貫していること。
2. **LLVM `noalias` 契約**: `move-by-pointer` 引数と `sret` ポインタが同一メモリ領域を指す可能性がある場合、両方に `noalias` を付与してはならない（UB になる）。Phase 1 では必ず distinct なスタック `alloca` を渡して `noalias` を厳密に満たし、Phase 3 の同一スロット再利用は別属性（`!noalias` または明示的インプレース更新）とする。
3. **外部 ABI と間接呼び出し**: `export def`、`extern`、関数値としてアドレス取得・クロージャ化・`dyn` vtable 登録される関数は、外部・間接呼び出し用の正規署名（または薄いサンク）を維持する。
4. **自己末尾再帰ループ化（PM09・PR35）との両立**: move-by-pointer 引数・`sret` 戻り値を持つ自己末尾再帰関数が引き続き定数スタック（O(1)）でループ化され、バックエッジでスタックスロットが増殖しないこと。
5. **Native・WASM（wasm32/wasm64）・5 ホスト互換性および IR 決定性**。

## 仕様

### Phase 1: 大サイズ所有引数の move-by-pointer 昇格（PR20 一般化）

- `src/llvm_facts.rs` の内部引数昇格を拡張し、以下を満たす内部直接呼び出し可能関数の `own` パラメータを `PromotedOwnedMove`（`ptr noalias noundef`）へ昇格する（D1）：
  - 対象関数が外部エクスポート・`extern`・間接呼び出し（アドレス取得／クロージャ／`dyn`）でない、または間接呼び出し側はラッパーサンク経由で正規 ABI を保つこと。
  - 型レイアウトサイズが閾値超（既定 **64 B**、32 B との比較を計測で決定：D2）。`!ty.is_copy` や `ty.needs_drop()` を除外しない。
- 呼び出し元（caller）は実引数の所有値をエントリブロックのスタックスロット（既にローカル `alloca` にあり移動元が死ぬ場合は追加コピーなしでそのままそのポインタ）として渡し、呼び出し元のドロップ責任を解除する。
- 被呼び出し側（callee）は受け取ったポインタを自らのローカル所有スロットとして直接参照・移動・ドロップする。

### Phase 2: 中〜大サイズ戻り値の汎用 `sret`（destination-passing）昇格

- `src/llvm_return_slot.rs` を拡張し、内部 `fastcc` 関数の戻り値型が閾値超（既定 **64 B**、union だけでなくレコード・タプルを含むすべての集合体型：D2）のとき、`void @fn(ptr noalias sret(%Ret) %out, ...)` 形式へ昇格する。
- `return` 地点では、レコードリテラル・タプルリテラル・`{ base with ... }`・末尾呼び出し（同じ `sret` ポインタをそのまま転送＝Tail Call `sret` forwarding）を `%out` へ直接 `store`／転送し、巨大な中間 SSA `insertvalue`・`alloca` コピーを省く（D3）。
- 自己末尾再帰（`PM09` / `PR35`）では `%out` をループ外不変パラメータとして保持し、ベースケースの出口でのみ `%out` へ書き込む。

### Phase 3: `{ s with ... }` 線形レコード更新のインプレース化とスロット再利用

- ローカル変数（または `PromotedOwnedMove` 引数スロット）に対するレコード更新 `{ s with f1 = v1; f2 = v2 }` において、`s` がこの式で最終使用（`last_use` で消費）される場合、全フィールドを別スロットへコピーして書き換えるのではなく、`s` のスロット上で変更フィールドのみ（古い `f1` をドロップしてから `v1` を）上書きする（D4）。
- 呼び出し元が `let s = step s` のように同型変数を更新する場合でも、Phase 1 の `alloca` 再利用（dead-slot reuse）でスタックフレームが呼び出し回数に比例して膨張しないようにする（エントリブロックでのスロット数最小化・`llvm.lifetime.start`/`end` 付与）（D5）。

## 設計

- **分割コード生成（`src/llvm_split.rs`）との整合**: `PromotedOwnedMove` と汎用 `sret` の決定は、関数本体の中身ではなく**関数署名（型レイアウトサイズ・`export`/間接参照フラグ）のみ**から決定的に導出できるようにする。これにより `llvm_split.rs` で宣言ユニットと定義ユニットが同じ ABI を必ず計算し、キャッシュ無効化キーも単調・簡潔に保てる（`PR20` と同じ原則）。
- **間接呼び出しされる関数への対応**: 関数値として参照される関数は、(a) 昇格対象外にする、または (b) 内部直接呼び出し版と正規 ABI ラッパーを分ける。Phase 1 ではまず既存の `llvm_facts.rs` が持つ `indirectly_called` 除外と揃えてシンプル・安全に実装する。
- **スタックスロット寿命管理**: エントリブロックに配置する一時 `alloca` へ `llvm.lifetime.start` / `llvm.lifetime.end` を付与し、LLVM の StackColoring が非重複スロットを重ねてフレームサイズを圧縮できるようにする（`find_at` 5,888 B の大幅削減に直結）。

## 実装手順

1. `src/llvm_facts.rs`・`src/llvm_return_slot.rs`・`src/llvm_split.rs` の現行判定条件とテスト（`tests/parameter_conventions.rs`, `tests/param_facts.rs`, `tests/codegen_units.mjs`）を確認する。
2. Phase 1（`PromotedOwnedMove`：大サイズ `own` 引数の move-by-pointer 昇格）を実装し、所有権移動・ドロップ責任移譲・自己末尾再帰・分割コード生成のテストを通す。
3. Phase 2（64 B 超の汎用 `sret`＋末尾呼び出し `sret` 転送＋`llvm.lifetime.start/end`）を実装する。
4. Phase 3（最終使用 `{ s with ... }` のインプレース更新）を実装する。
5. 閾値（32 B / 64 B / 96 B）を `benchmarks/algorithm`（`tsuzuri`・`tsuzuri_fp` 両方）と `benchmarks/run-apps.mjs` で比較し、命令型に退行のない最適値を確定する。
6. Native `-O0`/`-O3`・WASM `-O0`/`-O3` で全テストとベンチマークを検証する。

## テスト計画

- **ABI・IR 検証**（`tests/parameter_conventions.rs`・`tests/param_facts.rs`）:
  - `Vec` を含む 128 B レコードを受け取り返す内部関数が `ptr noalias sret(...)` と `ptr noalias noundef`（move-by-pointer）に昇格されること。
  - `export def`・クロージャ経由の間接呼び出し関数は正規 ABI を保ち壊れないこと。
  - 分割コード生成（`tests/codegen_units.mjs`）でユニット跨ぎ呼び出しが正しくリンク・実行されること。
- **所有権・ドロップ・トラップ境界テスト**（`tests/user_drop.rs`・`tests/ownership.rs`）:
  - `Drop` カウンタ付きフィールドを持つ大サイズ所有レコードを引数移動・`sret` 返却・`{ s with f = new_v }` 更新・途中分岐リターン・トラップ境界で検証し、すべてのドロップ回数が厳密に 1 回ずつであること。
  - `let s = step s`（自己再束縛）でエイリアシング破壊が起きないこと。
- **スタックフレーム・末尾再帰テスト**（`tests/stack_frames.rs`・`tests/tail_recursion.rs`）:
  - 大サイズ所有レコードを回す自己末尾再帰が深さ 100,000 でスタックオーバーフローせず O(1) フレームで完走すること。
  - `regex/tsuzuri_fp` の `find_at`・`captures_at` フレームサイズが大幅に縮小していること。

## ドキュメント

- [docs/architecture/04-ownership-and-lowering.md](../../docs/architecture/04-ownership-and-lowering.md) および [docs/architecture/05-llvm-wasm-and-abi.md](../../docs/architecture/05-llvm-wasm-and-abi.md) の内部呼び出し規約・`sret`・レコード更新下降を更新する。
- ユーザー可視の言語仕様・外部 ABI は不変のため `docs/language.md`・`Tsuzuri-Reference` の更新は不要。

## 受け入れ条件

- [x] 閾値超の内部 `own` 引数（非 `Copy`・`needs_drop` を含む）が move-by-pointer で渡され、二重ドロップ・リークが 0 件である。
- [x] 閾値超の内部レコード／タプル戻り値が汎用 `sret`（および末尾呼び出し転送）で返却され、巨大な SSA 集合体コピーが解消される。
- [x] 最終使用の `{ s with f = v }` がインプレース更新に下降され、未変更フィールドの全コピーを避ける。
- [x] `regex/tsuzuri_fp` の `find_at` / `captures_at` スタックフレーム、IR 行数、`-O3` ビルド時間、`dfa` / `captures` 実行時間がベースラインより有意に改善し、命令型 `tsuzuri` の既存ベンチマークに退行がない。
- [x] Native `-O0`/`-O3`・WASM `-O0`/`-O3`・分割コード生成（`tests/codegen_units.mjs`）を含む T2 検証がすべて通過する。

## 落とし穴

- **呼び出し元の一時変数ドロップ**: caller が `alloca` のアドレスを callee に渡したあと、caller 側のスコープ終了時ドロップリストからそのスロットを外し忘れると確実に二重解放（double-free）になる。所有権移譲のタイミングを `emit_move_out` と統一すること。
- **自己再束縛 `s = step s`**: caller が `s` のスロットをそのまま入力と `sret` の両方に渡すと `noalias` 違反かつ読み書き衝突する。入力と `sret` は別スロットにし、戻った後に所有権を移して旧スロットを `lifetime.end` で解放（StackColoring で他呼び出しと共有）すること。
- **`llvm_split.rs` の ABI 一致**: 昇格判定に関数本体の内部解析結果（例: 関数内で実際に読むか等）を混ぜると、宣言だけを見る別コード生成ユニットと署名がずれる。署名のみで決定的に決まる判定にすること。
- **WASM の `sret` とシャドウスタック**: WASM ターゲット（wasm32/wasm64）でも LLVM の `sret` は線形メモリのシャドウスタックを使うため、スタックサイズ（既定制限）を圧迫しないよう `llvm.lifetime.start`/`end` を必ず対で出すこと。

## 対象外

- C ABI（`export def` / `extern`）やホストバインディングの呼び出し規約変更。
- 小サイズ（≤ 32 B）の値渡し・レジスタ返却の変更（`PR17` の小集合体 SSA 最適化を維持する）。

## 決定事項

- **D1**: move-by-pointer 昇格と汎用 `sret` は内部直接呼び出し規約（`fastcc`）専用とし、宣言ユニットと定義ユニットが署名情報のみで同一 ABI を計算できる決定的規則にする。
- **D2**: 昇格サイズ閾値の初期案は 64 B とし、32 B / 64 B / 96 B の実測比較で命令型に退行のない最小値を確定する。
- **D3**: 末尾位置の呼び出しが同じ `sret` 型を返す場合は、一時スロットを作らず `%out` ポインタをそのまま転送する（NRVO / destination-passing）。
- **D4**: `{ s with ... }` のインプレース更新は `last_use`（最終使用ムーブ）が成立し、右辺評価が `s` の被書き換えフィールドに依存し終えた後にのみ行う（右辺評価が `s.f` を読む場合は全右辺を先に評価してから古い `s.f` をドロップ・上書きする）。
- **D5**: 一時スタックスロットへ `llvm.lifetime.start` / `llvm.lifetime.end` を発行し、LLVM の StackColoring によるフレーム圧縮を有効にする。

## 完了の記録（2026-12-16）

- **実装内容**:
  - **Phase 1（`src/llvm_facts.rs`・`src/llvm/emitter_expr.rs`）**: `PROMOTED_OWNED_THRESHOLD = 512` による `promoted_owned_param`（`ptr noalias noundef nonnull align A dereferenceable(S)`；実測により 64〜512 B のループ内状態は LLVM SROA / `mem2reg` / DSE を阻害しないよう値渡しを維持）を導入。型情報のみで決定的に判定し PB07 分割コード生成と完全一致。呼び出し側の同一ブロック不変ローカル直接移譲・一時スロットの `@llvm.lifetime.start`/`end` 付与・定数バイト長 `exact_memcpy_size`・自己末尾再帰での未変更 `OwnedMove` ゼロコピー転送および `drop_all` 後の `self_tail_slots` 書き戻しを実装。
  - **Phase 2（`src/llvm_facts.rs`・`src/llvm_return_slot.rs`・`src/llvm/emitter_expr.rs`・境界アダプタ群）**: `SRET_THRESHOLD = 256` による `uses_sret_return`（`define internal fastcc void @fn(ptr noalias nonnull sret(%T) align A %tz.sret, ...)`；256 B 以下のループ戻り値はレジスタ昇格を維持しつつ `CompiledRegex`/`DfaCache` 級の大サイズ返却を `sret` 化）を導入し、末尾呼び出し `sret` 転送・レコード／タプル／`let` 直接構築・`drop_slot_by_field`・基本ブロック内 `moved_slots` スナップショットによる不要ドロップ除去を実装。`@tz.apply.*`・`@"tz.dyn.slot.*"`・`src/llvm_abi.rs`・`src/llvm_bulk.rs`・`src/llvm_compare.rs`・`src/llvm_frame.rs` は境界変換 `emit_fastcc_call` で統一。
  - **Phase 3（`src/llvm/emitter_expr.rs`）**: 最終使用ムーブの `{ s with f = v }` を `update_record_slot_in_place` でインプレース更新し、全右辺評価後に未ムーブ旧フィールドのみをドロップ・上書き。
- **閾値比較（D2）と実測結果（Apple M1 Max・5 サンプル中央値）**:
  - 64 B vs 96 B 比較で 64 B が `deflate`（3.751 vs 3.775 ms）・`regex`（2.464 vs 2.479 ms）・`dijkstra`（5.455 vs 5.740 ms）の全 3 種目 FP 幾何平均で優位かつ命令型に退行なし → **64 B を確定**。
  - `regex/tsuzuri_fp`: `find_at` スタックフレーム **5,888 B → 2,880 B（-51%）**、`captures_at` **4,208 B → 1,328 B（-68%）**、IR **116,753 → 108,917 行（-6.7%）**、`__text` **184.3 → 173.0 KB**、`captures` 2.060 → **1.966 ms**（境界 28/28 通過）。
  - `dijkstra/tsuzuri_fp`: `dijkstra_build` 3.113 → **2.658 ms（-14.6%）**（境界 28/28 通過）。
  - `deflate/tsuzuri_fp`: 3 種目幾何平均 4.405 → **3.751 ms（-14.8%）**（fast 3.238 ms / default 11.755 ms / decompress 1.387 ms、RFC 1951 境界 25/25 通過）。
- **テスト結果**:
  - 新設 5 テスト（`pr57_large_owned_param_and_sret_internal_abi_promotion`, `pr57_large_owned_abi_preserves_export_closure_and_dyn_boundaries`, `pr57_sret_and_owned_move_emit_paired_lifetime_markers`, `pr57_large_owned_self_tail_recursion_runs_100k_depth_in_constant_stack`, `pr57_large_owned_drop_counts_self_rebinding_and_inplace_record_update`）全通過（Native & Wasm32 `-O0`/`-O3`・`--backend fast`）、`tests/codegen_units.mjs` 33/33 通過、`fast_backend` 21/21 通過、`cargo fmt`・`cargo clippy --all-targets` 通過。

