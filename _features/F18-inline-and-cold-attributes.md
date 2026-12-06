# F18: インライン・コールド経路制御属性（`@inline`・`@inline(never)`・`@cold`）

| 項目 | 内容 |
| --- | --- |
| ID | F18 |
| 優先度 | P2（ホットループ内の確実なインライン展開とコールド経路の分離を、手動コピペ展開なしで記述できる） |
| 規模 | S |
| 依存 | [A20](_completed/A20-effect-summary-and-checked-attributes.md) |
| 後続 | – |
| 関連 | [F08](_completed/F08-wide-simd-multiversioning.md), [F16](_completed/F16-unroll-hint-on-loops-llvm-cannot-unroll.md), [PR03](../_perfs/_completed/PR03-zero-cost-abstractions.md) |
| 状態 | todo |
| 起票 | 2026-12-06（`roc-deflate` を参考にした DEFLATE 実装と `libdeflate` v1.25 の比較検証・ARM64 逆アセンブルから起票） |
| 承認 | 要確認（属性の綴り: `@inline` / `@inline(always)` / `@inline(never)` / `@cold` の範囲と優先順位） |
| 改善する劣位 | ホット小関数のインライン化や稀にしか通らないコールド補助関数の分離をコンパイラへ指示する手段がなく、性能のためにソース上で同じ処理を手動展開したり人工的な関数分割を行う必要が生じる |
| 主な影響ファイル | `src/parser.rs`, `src/check.rs`, `src/llvm.rs`, `src/llvm_facts.rs`, `src/formatter.rs`, `src/doc.rs`, `tests/features.mjs`, `docs/language.md`, `docs/architecture.md` |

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

- [ ] `@inline`・`@inline(always)`・`@inline(never)`・`@cold` が正しく解析・検査・整形・LLVM 属性出力される。
- [ ] ジェネリック関数や他属性との併用、矛盾・誤配置のエラー診断がテストされている。
- [ ] native・WASM の `-O0`・`-O3` で実行結果とトラップが変わらず、属性なしのプログラムの IR が 1 byte も変わらない。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- 呼び出しサイト単位のインライン指定（式レベルの `@inline`）。
- 関数境界を跨ぐ ABI 変更や、トラップ・評価順序を変える最適化。
