# F18: インライン・コールド経路制御属性（`@inline`・`@inline(never)`・`@cold`）

| 項目 | 内容 |
| --- | --- |
| ID | F18 |
| 優先度 | P2（ホットループ内の確実なインライン展開とコールド経路の分離を、手動コピペ展開なしで記述できる） |
| 規模 | S |
| 依存 | [A20](A20-effect-summary-and-checked-attributes.md) |
| 後続 | – |
| 関連 | [F08](F08-wide-simd-multiversioning.md), [F16](F16-unroll-hint-on-loops-llvm-cannot-unroll.md), [PR03](../../_perfs/_completed/PR03-zero-cost-abstractions.md) |
| 状態 | done |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証・ARM64 逆アセンブルから起票） |
| 承認 | 承認済み（実装時委任で確定） |
| 改善する劣位 | ホット小関数のインライン化や稀にしか通らないコールド補助関数の分離をコンパイラへ指示する手段がなく、性能のためにソース上で同じ処理を手動展開したり人工的な関数分割を行う必要が生じる |
| 主な影響ファイル | `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/parse_control.rs`, `src/check.rs`, `src/check_incremental.rs`, `src/polymorph/specializer.rs`, `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_cpu.rs`, `src/formatter.rs`, `src/docgen.rs`, `src/semantic.rs`, `src/api_diff.rs`, `tests/inline_attributes.rs`（新規）, `tests/features.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/05-llvm-wasm-and-abi.md` |

## 目的

トップレベル関数宣言に付けられる軽量な最適化ヒント属性（`@inline`／`@inline(always)`／`@inline(never)`／`@cold`）を導入し、プログラムの意味論（値・評価順序・トラップ・所有権・ABI）を一切変えることなく、ホット経路のインライン化とコールド経路の分離をソース上で宣言的に制御できるようにする。

## 現状

- 現在、Tsuzuri には関数宣言前の属性として `@cpu`・`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`・`@trusted`・`@link`・`@last_error` 等があるが、LLVM のインライン化・コールドヒントを指示する属性はない。
- 今回の DEFLATE 実装（ARM64 `-O3` 逆アセンブル）では、以下の 2 つの逆方向のインライン判定ミスが発生した：
  1. **コールド経路の過剰インライン化**: `CompressLazy.hc_longest_match` 内で 32 KiB ごとに 1 回しか呼ばれない `rebase_nodes` が 3 本ぶん先頭にインライン展開（約 300 命令の NEON ループ）され、関数全体が肥大化した。手動で別関数 `rebase_hc` へ切り出す必要があった。
  2. **ホット小関数のインライン失敗**: 毎一致・毎ワード呼ばれる `Matchfinder.lz_extend` や `load64`、`Bytes.copy_match` の共通経路が LLVM の初期インラインコスト見積もりで弾かれ、`bl` 呼び出し＋レジスタ退避（`stp x28..x19`）が残った。手動で呼び出し側へコピー展開することで大きく高速化した。

## 仕様（案）

- 置き場: 既存の `@no_alloc`・`@cpu` と同じ位置（トップレベル関数の `def` 署名の直前。`private`・`export`・`const`・`pure` より前、他属性と任意順序）。`def` 以外・`extern`・式の位置・重複・矛盾（例: `@inline(always)` と `@inline(never)` の同時指定）は構文／意味エラー（`E0002` または既存属性診断に準拠）。
- 候補属性と LLVM 属性への対応（`-O1` 以上、および `--backend fast` は無視して意味論を保つ）：
  - `@inline`: LLVM `inlinehint`
  - `@inline(always)`: LLVM `alwaysinline`（再帰関数や自身を間接参照する関数値化箇所では LLVM の規則に従い安全に扱い、無限展開しない。`export` 公開ラッパーや `extern` には付けない／内部本体へ付与）
  - `@inline(never)`: LLVM `noinline`
  - `@cold`: LLVM `cold`（必要なら `noinline` と併用可。分岐予測とコード配置でホット経路から分離される）
- **意味論の不変条件**:
  - どの属性を付け外ししても、関数の型・所有権・評価順序・数値結果・トラップ・公開 ABI は一切変わらない（`tsuzuri api-diff` でも互換な変更として扱う）。
  - `-O0` や `--backend fast` ではヒントを無視してもよい（デバッグ体験・ビルド速度を損なわない。あるいは `@inline(always)` のみ `-O0` でも安全に扱うか着手時に決定）。
  - ジェネリック関数の場合、単相化された全具体化関数へ属性を引き継ぐ。
  - 属性を使わないプログラムの生成 IR は 1 byte も変わらない。

## 設計

1. `src/syntax.rs`・`src/parser.rs`・`src/formatter.rs` で関数宣言の属性リストに `@inline` / `@inline(always)` / `@inline(never)` / `@cold` を追加する（キーワードを増やさず既存の属性名解析に載せる）。
2. `src/check.rs` で配置・重複・矛盾（`always` と `never` の併用など）を検査し、`CheckedFunction` にフラグとして保持する。
3. `src/polymorph/` で単相化時に属性を引き継ぐ。
4. `src/llvm.rs`・`src/llvm_facts.rs` で対応する LLVM 関数属性（`inlinehint`, `alwaysinline`, `noinline`, `cold`）を出力する（既存の `TZ14` による `noinline` 付与やクロージャ環境の `alwaysinline` 制御と衝突しない順序に整える）。
5. `tsuzuri doc`・`tsuzuri fmt`・LSP hover・`docs/language.md`・`Tsuzuri-Reference` へ反映する。

## テスト計画

- `-O3` の `--emit llvm` で `@inline` → `inlinehint`、`@inline(always)` → `alwaysinline`、`@inline(never)` → `noinline`、`@cold` → `cold` が出力され、`@inline(never)` 関数が呼び出し元へ展開されず、`@inline(always)` の小関数が展開されることを検証する。
- ジェネリック関数・`private` 関数・`pure def`・`@no_alloc` との併用、および `tsuzuri fmt` の往復一致を確認する。
- 矛盾指定（`@inline(always)` + `@inline(never)`）・不正引数（`@inline(foo)`）・`extern` や非 `def` 位置への指定が明確な診断で拒否されることを確認する。
- 属性を使わない既存テストの生成 IR が 1 byte も変わらないことを確認する。

## 受け入れ条件

- [x] `@inline`・`@inline(always)`・`@inline(never)`・`@cold` が正しく解析・検査・整形・LLVM 属性出力される。
- [x] ジェネリック関数や他属性との併用、矛盾・誤配置のエラー診断がテストされている。
- [x] native・WASM の `-O0`・`-O3` で実行結果とトラップが変わらず、属性なしのプログラムの IR が 1 byte も変わらない。
- [x] `docs/language/01-overview-and-declarations.md`・`docs/architecture/05-llvm-wasm-and-abi.md` が更新されている（`docs/language.md`・`docs/architecture.md` の統合生成および `Tsuzuri-Reference` 同期はバッチ統合フェーズで一括反映）。

## 決定事項（実装時、委任で決定）

1. **属性構文・競合検査と `syntax_codec` / ツール連携**:
   - トップレベル `def` 署名直前（`private`・`export`・`const`・`pure` より前、他属性と任意順序）に `@inline`・`@inline(always)`・`@inline(never)`・`@cold` を受理し、`@cold` と単一の `@inline*` 属性の併用（例：`@cold @inline(never)` → `noinline cold`）を許可した。
   - 複数の `@inline*` 指定、重複 `@cold`、不正引数、`extern`・非 `def`・式位置への指定はすべて `E0002` で拒否する。
   - `Program.codegen_attributes` を `syntax_codec.rs`（`FRONTEND_FORMAT = 45`）・`check_incremental.rs`・`formatter.rs`・`docgen.rs`・`semantic.rs`（LSP ホバー）へ統合し、`api_diff.rs` では公開 API 互換（差分なし）として扱う。
2. **LLVM IR 属性出力・再帰・`musttail`・`@cpu`・`-O0` / `--backend fast` との相互作用**:
   - `@tz.fn.*` および借用特化ワーカー `@tz.specialized.*` に対して `@inline` → `inlinehint`、`@inline(always)` → `alwaysinline`、`@inline(never)` → `noinline`、`@cold` → `cold` を出力する一方、`export def` の公開 ABI ラッパー `@tz_*` や合成ヘルパー（`FunctionOrigin::generated`）には付与しない。
   - `Globals.recursive_functions`（Kosaraju 強連結成分）に含まれる直接・相互再帰関数では `@inline(always)` を `inlinehint` へ降格して無限展開および PM09 `musttail` との競合を防止し、WebAssembly の `wasm_mega_caller_noinline` は明示指定を上書きしない。
   - `@cpu` マルチバージョニングではディスパッチスタブおよび `.cpu.baseline` に属性を維持し、拡張ターゲット機能を持つルート版（`.cpu.avx2` 等）の `alwaysinline` を `inlinehint` へ降格してベースラインスタブへの拡張命令インライン漏出を防止する。未最適化 `-g` およびネイティブ `-O0`／`-Os`／`-Oz` では `alwaysinline` を抑止し、`--backend fast` はこれらの属性を透過的に読み飛ばして同一意味論を保つ。

## 検証・計測結果

- `cargo fmt --all -- --check`: 通過。
- `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
- `cargo nextest run --locked --lib syntax_codec::tests::`: 17/17 通過。
- `cargo nextest run --locked --test suite_frontend`: 568/568 通過（`inline_attributes` での診断 28 ケース・`tsuzuri fmt` 往復・`docgen`・LSP ホバー・`api-diff` 互換性・単相化・再帰/`musttail`・`@cpu`・Clang `-O3` 実インライン展開/非展開・未付与 IR の 0 バイト差分確認を含む）。
- `cargo nextest run --locked --features fast-backend --test suite_frontend inline_attributes::`: `--backend fast` 実行結果一致を含め 3/3 通過。
- `cargo nextest run --locked --test suite_tooling -E 'test(suite_completeness::) | test(docs::) | test(api_diff::)'`: 70/70 通過。
- `cargo nextest run --locked --test suite_codegen -E 'test(multiversion::) | test(tail_recursion::)'`: 21/21 通過。
- `node tests/features.mjs target/debug/tsuzuri inline_attributes`: Native / `wasm32` の `-O0`・`-O3` で全 9 ケース＋トラップ 4 ケース＋IR 検証通過。

## 対象外

- 呼び出しサイト単位のインライン指定（式レベルの `@inline`）。
- 関数境界を跨ぐ ABI 変更や、トラップ・評価順序を変える最適化。
