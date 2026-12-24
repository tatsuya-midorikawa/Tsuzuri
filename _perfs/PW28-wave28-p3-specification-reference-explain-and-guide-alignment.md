# PW28: Wave 28: 言語仕様・設計文書・`explain`・組み込みガイド・リファレンス検査を実装と一致させる（P3 の 15 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW28 |
| 分類 | Wave（実装単位の親チケット。優先度 P3 × 機能領域「言語仕様・設計文書・`explain`・組み込みガイド・リファレンス検査の整合」） |
| 優先度 | P3（言語仕様・設計文書・`README.md`・`tsuzuri explain`・`tsuzuri guide`・利用者向けリファレンスと現在のコンパイラ・標準ライブラリの記述不一致を解消する） |
| 規模 | XL（子チケット 15 件：S 14 件・M 1 件） |
| 依存 | [GB73](../_features/GB73-explain-pages-describe-removed-editions.md), [GB83](../_features/GB83-guide-denies-early-return-and-let-patterns.md), [GB74](../_features/GB74-reference-names-missing-from-std.md), [GA88](../_features/GA88-docs-mismatches-range-flags-generics-example-const-callable.md), [GC06](../_features/GC06-default-o0-backend-documents.md), [GC07](../_features/GC07-language-reference-contradictions.md), [GB76](../_features/GB76-interpolated-ref-and-nullary-call-documents.md), [GB81](../_features/GB81-vec-append-order-contradicts-argument-rule.md), [GC72](../_features/GC72-format-parse-fill-characters-in-specification.md), [GC91](../_features/GC91-trap-kind-table-lists-18-of-20.md), [GD13](../_features/GD13-jump-drops-waiting-argument-first.md), [GB71](../_features/GB71-net-reuse-port-macos-documentation.md), [GC12](../_features/GC12-gpu-reduce-operand-order-undocumented.md), [GE11](../_features/GE11-docs-tensor-arange-and-regex-errors.md), [PR90](PR90-regex-find-all-quadratic-docs.md) |
| 後続 | – |
| 関連 | [PW27](PW27-wave27-p3-cli-cache-fmt-fix-lsp-mcp-kg-and-repl.md)（前の Wave）、[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GB73・GB83・GB74・GA88・GC06・GC07・GB76・GB81・GC72・GC91・GD13・GB71・GC12・GE11・PR90 |
| 状態 | todo |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GC07・GB81・GD13・GC12；D-76: GE11） |
| 改善する劣位 | 廃止済み edition や旧既定値の説明、存在しない std 関数名、実際の規則と食い違う例や表が残っており、利用者や AI エージェントが誤った前提でコードを書く原因になる |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/language/03-types-and-memory.md`（6 件）、`docs/language/05-control-and-expressions.md`（6 件）、`docs/architecture/04-ownership-and-lowering.md`（3 件）、`docs/language/01-overview-and-declarations.md`（3 件）、`scripts/check-cli-docs.mjs`（3 件）、`docs/architecture/03-frontend-and-types.md`（2 件）、`docs/architecture/05-llvm-wasm-and-abi.md`（2 件）、`docs/language/02-io-trap-debug-test.md`（2 件）、`docs/language/06-numerics-recursion-abi.md`（2 件）、`guide/language.md`（2 件）、`README.md`（2 件）、`tests/check_cli_docs.mjs`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | 性能の子チケット（`PR90`）は、それぞれの「現状」の計測を前後で比べる。不具合の修正は D-75〜D-77 に従い、今正しく動くプログラムの速度・メモリ・コードサイズを悪化させないことを確かめる |

## 実装者向け早見

- このチケットは **Wave 28（PW28）の親チケット**です。優先度 **P3** のうち「**言語仕様・設計文書・`explain`・組み込みガイド・リファレンス検査の整合**」に属する子チケット **15 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 15 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. `tsuzuri explain` の廃止済み edition 記述、`tsuzuri guide` の早期リターン/タプルパターン記述、リファレンス内の未定義 std 名の自動検査を整備する。
2. `TSUZURI_RANGE_FLAGS` 既定値と例、`-O0` 既定バックエンド、言語リファレンス内の矛盾、補間内 `ref` と無引数関数、`Vec.append` 引数順例外、`Format.parse` 埋め文字、`TrapKind` 20 種表、ジャンプ時解放順、macOS `reuse_port`、`Gpu.reduce` 交換律、`Tensor.arange` 丸めと `Regex.compile` エラー一覧、`Regex.find_all` 計算量注記を現行仕様・実装と完全に一致させる。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 先行する優先度の Wave（`PW12`〜`PW27`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GB73](../_features/GB73-explain-pages-describe-removed-editions.md) | 文書。コンパイラに埋め込んだ診断の説明が、今の言語と違う | `tsuzuri explain` のページが、廃止した edition への移行や `--edition`・`--warn canonical` を勧め、そのとおりにするとコンパイラが拒否する | P3 | S |
| [GB83](../_features/GB83-guide-denies-early-return-and-let-patterns.md) | コンパイラに組み込んだガイドの文が、言語の変更に追いついていない | `tsuzuri guide --level 1` が、早期リターンの `return` と `let (a, b) = pair` は使えないと説明している | P3 | S |
| [GB74](../_features/GB74-reference-names-missing-from-std.md) | 文書。`tsuzuri-docs` の本文にある関数名の誤り | 利用者向けリファレンスが、存在しない 7 つの標準ライブラリの名前（`Seq.init`・`Gen.map2`・`Once.do_` など）を使うように書いている | P3 | S |
| [GA88](../_features/GA88-docs-mismatches-range-flags-generics-example-const-callable.md) | 文書（言語仕様・設計文書・`README.md`・Tsuzuri-Reference の食い違い） | `TSUZURI_RANGE_FLAGS` の既定を `off` と書く 5 文、`E1005`・`E1013` で拒否される `identity` と部分適用の例 4 か所、Tsuzuri-Reference の「`const def` から呼べる関数」の一覧にある呼べない 3 つの関数名を、現在のコンパイラの動作に合わせて直す | P3 | S |
| [GC06](../_features/GC06-default-o0-backend-documents.md) | 文書。PB42 の変更が反映されていない | 言語仕様と README が、`-O0` のビルドの既定のコード生成器を `llvm` と書き、Windows AArch64 では高速バックエンドを使えないと書いている | P3 | S |
| [GC07](../_features/GC07-language-reference-contradictions.md) | 文書と診断メッセージ。後のチケットの変更が、文書の一部にしか反映されていない | 言語仕様・アーキテクチャ文書・`tsuzuri-docs`・`E1015` のメッセージに、今のコンパイラと違う説明が残っている | P3 | M |
| [GB76](../_features/GB76-interpolated-ref-and-nullary-call-documents.md) | 文書。補間の借用の規則と、引数のない関数の型と呼び方の誤り | 文書が、受理される補間 `$"{ref (f x)}"` を `E1013` と書き、`E1006` になる `Fft.options ()` を正しい呼び方として書いている | P3 | S |
| [GB81](../_features/GB81-vec-append-order-contradicts-argument-rule.md) | 文書。引数の順序の規則と、std の関数の動作の食い違い | `Vec.append a b` は `b` の後に `a` をつなぐが、仕様は `append` が F# の順（`a`、`b`）だと書いている | P3 | S |
| [GC72](../_features/GC72-format-parse-fill-characters-in-specification.md) | 仕様書の誤記 | 仕様は `Format.parse` が制御文字の埋め文字を拒否すると書いているが、実際に拒否されるのは改行（CR・LF）だけで、タブや ESC は受理される | P3 | S |
| [GC91](../_features/GC91-trap-kind-table-lists-18-of-20.md) | 文書の誤り（トラップの番号の表と式） | `TrapKind` の番号の表が 18 種類のままで、書いてある式で `site` から種類を求めると、20 種類を使う実際の番号と合わない | P3 | S |
| [GD13](../_features/GD13-jump-drops-waiting-argument-first.md) | 仕様と実装の不一致。ジャンプのときの解放の順 | 引数の途中で `return` などで抜けると、`Some (ref (値))` のように貸した一時値が、先に作った `own` の引数より後に解放され、仕様の「作った逆の順」と違う | P3 | S |
| [GB71](../_features/GB71-net-reuse-port-macos-documentation.md) | 文書の誤り。実装は変えない | `Net.ListenOptions` の `reuse_port` は macOS でも接続を負荷分散すると文書にあるが、実際は、最後に `bind` した listener がすべての接続を受け取る | P3 | S |
| [GC12](../_features/GC12-gpu-reduce-operand-order-undocumented.md) | 仕様の抜け。`Gpu.reduce` の前提条件 | `Gpu.reduce` は 3 要素以上でオペランドの順序を入れ替えるのに、`combine` に交換律が要ることがどの文書にもなく、`Parallel.reduce` と違う値が黙って返る | P3 | S |
| [GE11](../_features/GE11-docs-tensor-arange-and-regex-errors.md) | 文書（標準ライブラリの説明と参照先の欠落） | `Tensor.arange_f64`・`arange_f32` の説明は `stop` を含まないと書くが、丸めで `stop` 以上の要素が入ることがあり、`Regex.compile` の誤りの一覧は参照先のページにない | P3 | S |
| [PR90](PR90-regex-find-all-quadratic-docs.md) | 文書の誤り（計算量の記載。D27 で消えた文） | `Regex.find_all`・`replace_all`・`split` は文字列の長さの 2 乗の時間がかかることがあるのに、文書は線形時間を約束し、2 乗になると書いた文は D27 で消えている | P3 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| コンパイラ内蔵 `explain`・組み込み `guide`・リファレンス std 名自動検査 | [GB73](../_features/GB73-explain-pages-describe-removed-editions.md) → [GB83](../_features/GB83-guide-denies-early-return-and-let-patterns.md) → [GB74](../_features/GB74-reference-names-missing-from-std.md) | `docs/architecture/04-ownership-and-lowering.md`、`docs/language/03-types-and-memory.md`、`docs/language/05-control-and-expressions.md`、`guide/language.md`、`scripts/check-cli-docs.mjs`、`src/explain/` |
| 言語仕様・アーキテクチャ文書・`README.md`・リファレンスの記述整合 | [GA88](../_features/GA88-docs-mismatches-range-flags-generics-example-const-callable.md) → [GC06](../_features/GC06-default-o0-backend-documents.md) → [GC07](../_features/GC07-language-reference-contradictions.md) → [GB76](../_features/GB76-interpolated-ref-and-nullary-call-documents.md) → [GB81](../_features/GB81-vec-append-order-contradicts-argument-rule.md) → [GC72](../_features/GC72-format-parse-fill-characters-in-specification.md) → [GC91](../_features/GC91-trap-kind-table-lists-18-of-20.md) → [GD13](../_features/GD13-jump-drops-waiting-argument-first.md) → [GB71](../_features/GB71-net-reuse-port-macos-documentation.md) → [GC12](../_features/GC12-gpu-reduce-operand-order-undocumented.md) → [GE11](../_features/GE11-docs-tensor-arange-and-regex-errors.md) → [PR90](PR90-regex-find-all-quadratic-docs.md) | `docs/language/03-types-and-memory.md`、`docs/language/05-control-and-expressions.md`、`docs/language/01-overview-and-declarations.md`、`docs/architecture/03-frontend-and-types.md`、`docs/architecture/04-ownership-and-lowering.md`、`docs/architecture/05-llvm-wasm-and-abi.md` |

## 受け入れ条件

- [ ] 子チケット 15 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [ ] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [ ] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [ ] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
