# PW19: Wave 19: 構文解析・パターン網羅性・計算式・名前解決・型推論・コンパイル時定数評価の誤拒否を直す（P2 の 25 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW19 |
| 分類 | Wave（実装単位の親チケット。優先度 P2 × 機能領域「構文解析・パターン網羅性・計算式・名前解決・型推論・コンパイル時定数評価の誤拒否修正」） |
| 優先度 | P2（構文解析・パターン網羅性・コンピュテーション式・名前解決・型推論・コンパイル時定数評価で、仕様どおりのコードが誤って拒否される不具合を直す） |
| 規模 | XL（子チケット 25 件：S 16 件・M 9 件） |
| 依存 | [GA67](../../_features/_completed/GA67-exhaustiveness-long-bytestring-signature.md), [GA80](../../_features/_completed/GA80-parenthesized-pattern-nested-negative-literal.md), [GC27](../../_features/_completed/GC27-function-guard-condition-read-as-pattern.md), [GD51](../../_features/_completed/GD51-multiline-application-and-let-block-layouts.md), [GD92](../../_features/_completed/GD92-contract-lines-before-record-update-body.md), [GD58](../../_features/_completed/GD58-bigint-wide-literals-type-alias-and-patterns.md), [GC40](../../_features/_completed/GC40-counted-loop-rejected-in-computation-body.md), [GD91](../../_features/_completed/GD91-implicit-builder-inference-destructuring-let-and-literals.md), [GD94](../../_features/_completed/GD94-space-before-bang-read-as-computation-keyword.md), [GA82](../../_features/_completed/GA82-unsuffixed-literal-group-typing-order.md), [GB19](../../_features/_completed/GB19-pure-def-callback-hidden-by-purity-cast.md), [GB46](../../_features/_completed/GB46-private-case-hides-own-active-pattern.md), [GB47](../../_features/_completed/GB47-instance-overlap-budget-counts-disjoint-heads.md), [GB48](../../_features/_completed/GB48-function-type-alias-parameter-count.md), [GB65](../../_features/_completed/GB65-marker-constraints-not-entailed-structurally.md), [GC31](../../_features/_completed/GC31-new-fixed-array-reports-e1005.md), [GC37](../../_features/_completed/GC37-rec-required-on-std-function-from-instance.md), [GD06](../../_features/_completed/GD06-dyn-partial-application-order.md), [GD87](../../_features/_completed/GD87-module-key-collision-between-path-and-namespace.md), [GA78](../../_features/_completed/GA78-const-utf8string-of-str-lone-surrogate.md), [GA79](../../_features/_completed/GA79-const-eval-vec-holding-locals-false-e1026.md), [GC66](../../_features/_completed/GC66-const-def-nested-vec-push-skips-nesting-limit.md), [GC33](../../_features/_completed/GC33-type-level-constant-expressions-rejected.md), [GD85](../../_features/_completed/GD85-type-alias-parenthesized-length-parameter-substitution.md), [GD86](../../_features/_completed/GD86-computed-const-in-instance-method-or-contract-type.md) |
| 後続 | – |
| 関連 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md)（前の Wave）、[PW20](../PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md)（次の Wave）、[PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GA67・GA80・GC27・GD51・GD92・GD58・GC40・GD91・GD94・GA82・GB19・GB46・GB47・GB48・GB65・GC31・GC37・GD06・GD87・GA78・GA79・GC66・GC33・GD85・GD86 |
| 状態 | done |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GC27・GD51・GD58・GA82・GD06；D-76: GD94・GD87） |
| 改善する劣位 | 括弧内負リテラルパターン、複数行適用、計算式内の計数ループや分解 `let`、サフィックスなし数値グループ、`bigint` リテラル、型別名・定数式で有効なプログラムが拒否される |
| 手本にする既存実装 | [PW08](PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `src/check.rs`（7 件）、`src/parser.rs`（7 件）、`src/parse_control.rs`（6 件）、`src/const_machine.rs`（5 件）、`src/const_type_expr.rs`（5 件）、`docs/architecture/03-frontend-and-types.md`（4 件）、`docs/language/01-overview-and-declarations.md`（4 件）、`src/check/checker_expr.rs`（4 件）、`src/polymorph.rs`（4 件）、`tests/control.rs`（4 件）、`docs/language/04-computation-and-concurrency.md`（3 件）、`src/control.rs`（3 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | なし（性能の向上は主張しない。D-75〜D-77 の方針に従い、今正しく動くプログラムの命令数・使用メモリ・確保回数・コードサイズを増やさないことを子チケットの受け入れ条件で確かめる） |

## 実装者向け早見

- このチケットは **Wave 19（PW19）の親チケット**です。優先度 **P2** のうち「**構文解析・パターン網羅性・計算式・名前解決・型推論・コンパイル時定数評価の誤拒否修正**」に属する子チケット **25 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 25 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. 128 バイト超バイト列網羅性、括弧内負数パターンと関数ガード、計算式内の計数ループ・複数行適用・分解 `let`・契約直後のレコード更新・空白付き `!`、`bigint` リテラル/型別名/パターンを正しく解析・検査する。
2. サフィックスなし数値グループの型決定（`TYP-028`、D-75）、`pure def` キャスト透過、アクティブパターン名解決、インスタンス重複予算、関数型別名引数数、構造的マーカー制約含意、`new [T; N]` 診断、`rec` 不要判定、`dyn` 部分適用順序、モジュールキー衝突を正す。
3. `const` 評価での孤立サロゲート拒否・`Vec` 局所変数誤拒否解消・入れ子 `Vec.push_mut` 上限、および型内定数式・括弧付き長さ置換・インスタンス/契約内計算定数の事前評価を整える。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 別 Wave にある前提チケット（GD51 は [PW15](PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) の [GD49](../../_features/_completed/GD49-brace-first-indented-body-ends-early.md)、GD06 は [PW13](PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) の [GC56](../../_features/_completed/GC56-dyn-slot-adapter-parameter-count.md)）を先に `main` へ着地させてから、該当する子チケットに着手すること。
- 先行する優先度の Wave（`PW12`〜`PW18`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GA67](../../_features/_completed/GA67-exhaustiveness-long-bytestring-signature.md) | 網羅性検査 | `src/exhaustiveness.rs` が 128 バイト以上の `"..."B` リテラルまたは 128 要素の配列パターンの後に `[..]` を置く網羅的 `match` を誤って `E1021` で拒否する | P2 | S |
| [GA80](../../_features/_completed/GA80-parenthesized-pattern-nested-negative-literal.md) | 構文解析の誤拒否 | 丸括弧のパターンを式かパターンか判定する走査が、括弧の先頭以外にある負の数値リテラルの `-` を演算子と読み、`((_, -1), _)` や `(Full -1)` などの有効なパターンを `E0002`・`E1020` で拒否する | P2 | M |
| [GC27](../../_features/_completed/GC27-function-guard-condition-read-as-pattern.md) | 正しいプログラムの拒否。パーサーが、関数ガードのアームを条件とパターンのどちらに読むかの判定の誤り | 関数ガードの条件に `s.ready` や `String.has_pfx "--" word` を書くと、パターンとして読まれてコンパイルエラーになる | P2 | S |
| [GD51](../../_features/_completed/GD51-multiline-application-and-let-block-layouts.md) | 誤った拒否。構文解析での改行の扱い | 丸括弧で囲んだ複数行の関数適用 `(f⏎ a⏎ b)` と、`let y =` の次の行から始まる複数の文のブロックが、仕様とヘルプのとおりに書いても `E0002` か `E1003` になる | P2 | M |
| [GD92](../../_features/_completed/GD92-contract-lines-before-record-update-body.md) | 構文解析・有効なプログラムの拒否 | 契約の行の直後にレコード更新 `{ p with x = 7 }` を書いた関数の本体を `{ }` のブロックと読み、誤った `E1033` で拒否する | P2 | S |
| [GD58](../../_features/_completed/GD58-bigint-wide-literals-type-alias-and-patterns.md) | 正しいプログラムの拒否。構文解析と名前解決の抜け | 2^128 以上のサフィックスなしの整数リテラル、型別名を宣言したプログラムの型名 `bigint`、パターンの `0n` が、仕様どおりに書いてもコンパイルエラーになる | P2 | M |
| [GC40](../../_features/_completed/GC40-counted-loop-rejected-in-computation-body.md) | 仕様が受理を約束するプログラムの拒否。構文解析の抜け | 同じ本体に `do!`・`let!`・`do` の文か末尾の `return 式` があると、`for i = 1 to 3 do` と `downto` のループが `E0002` の構文エラーになる | P2 | S |
| [GD91](../../_features/_completed/GD91-implicit-builder-inference-destructuring-let-and-literals.md) | コンピュテーション式・正しいプログラムの拒否 | ビルダー名を省略した本体で、最初の束縛の前に分解 `let` があるか、束縛の右辺がサフィックスのない数値リテラルだと、`E1018` で拒否される | P2 | M |
| [GD94](../../_features/_completed/GD94-space-before-bang-read-as-computation-keyword.md) | 構文解析・有効なプログラムの拒否と誤った値 | 空白を挟んだ `return !e`・`match !e` などの `!` をコンピュテーション式のキーワードの一部と読み、誤った `E1003`・`E1018` を出すか、独自のビルダーで否定が消える | P2 | S |
| [GA82](../../_features/_completed/GA82-unsuffixed-literal-group-typing-order.md) | 型検査の誤拒否 | サフィックスなし数値リテラルだけのグループの型がメンバーの記述順で決まり、整数リテラルが先にある `1 + 2.5`・`[1, 2.5]`・`if c then 0 else 0.5` が `E1005`（`no instance for Float<i32>`）で拒否される | P2 | M |
| [GB19](../../_features/_completed/GB19-pure-def-callback-hidden-by-purity-cast.md) | 正しいプログラムの拒否、報告の誤り、最適化の漏れ。型の `pure` だけを変える `Cast` の見落とし | `pure def` の名前をコールバックに渡すと、GPU の操作が `E1018`、リージョン量化の引数が `E1013` で拒否され、小さい `Parallel.*` の逐次の経路も使われない | P2 | S |
| [GB46](../../_features/_completed/GB46-private-case-hides-own-active-pattern.md) | 正しいプログラムの拒否。名前の解決の順序の誤り | 自分で宣言したアクティブパターンのケース名（`Empty` など）が、ほかのモジュールの `private` な共用体のケース名と同じだと、パターンに書けず `E1022` になる | P2 | S |
| [GB47](../../_features/_completed/GB47-instance-overlap-budget-counts-disjoint-heads.md) | 正しいプログラムの拒否。インスタンスの重複検査の数え方の誤り | `Iterator` を実装したレコードが 43 個あるか、`dyn` 型を使うプログラムに数百のインスタンスがあると、重なり得ないインスタンスまで重複検査の上限に数えられ、`E1017` で拒否される | P2 | S |
| [GB48](../../_features/_completed/GB48-function-type-alias-parameter-count.md) | 正しいプログラムの拒否。シグネチャの引数を数える時点の誤り | 関数型の別名をシグネチャの結果に書いた `def` やメソッドは、別名の中の引数を名前で受け取ると `E1006` で拒否される | P2 | M |
| [GB65](../../_features/_completed/GB65-marker-constraints-not-entailed-structurally.md) | 正しいプログラムの拒否。型クラスの制約の含意の判定の漏れ | インスタンスの文脈に `Copy<'a>` を書いても、`'a` のレコードやタプルが `Copy` だと認められず、`E1027` で拒否される | P2 | M |
| [GC31](../../_features/_completed/GC31-new-fixed-array-reports-e1005.md) | 誤ったプログラムでのコンパイラのパニック | `new [T; N] (count, initializer)` と書くと、`E1005` を報告せずに、コンパイラと言語サーバーがパニックして終わる | P2 | S |
| [GC37](../../_features/_completed/GC37-rec-required-on-std-function-from-instance.md) | 再帰の検査の誤り。正しいプログラムを `E1019` で拒否し、利用者には直せない | `Array.contains` などの std の関数を `Eq`・`Ord`・`Hash`・`Display` の実装から呼ぶと、`fn rec` と書いても `E1019` で拒否される | P2 | S |
| [GD06](../../_features/_completed/GD06-dyn-partial-application-order.md) | 仕様と実装の不一致。`dyn` のメソッドの段階の実行時点 | 最初の引数だけを名前で受け取るメソッドを部分適用すると、レコードではその時点で実行される最初の段階が、`dyn` の値では残りの引数がそろうまで実行されない | P2 | S |
| [GD87](../../_features/_completed/GD87-module-key-collision-between-path-and-namespace.md) | 名前解決・モジュールのキー | `A.tz` と `A/B.tz` が並ぶと、`A.B.f` が診断なしに `A::B.f` に解決される。完全名の違う 2 つのファイルのキーが重なると、`E1011` で拒否される | P2 | M |
| [GA78](../../_features/_completed/GA78-const-utf8string-of-str-lone-surrogate.md) | コンパイル時評価 | コンパイル時評価の `Utf8String.of_str` が孤立サロゲートを U+FFFD に置き換え、実行時にはトラップする呼び出しが `E1026` にならずに定数になる | P2 | S |
| [GA79](../../_features/_completed/GA79-const-eval-vec-holding-locals-false-e1026.md) | コンパイル時評価の誤拒否 | コンパイル時評価が、`Vec` を持つ局所変数を `match`・`if let`・`for` で読んだ後の再使用と、`Vec` を持たない値で作った局所変数のフィールド・要素への `Vec` を持つ値の代入を、実行時には動くのに `E1026` で拒否する | P2 | S |
| [GC66](../../_features/_completed/GC66-const-def-nested-vec-push-skips-nesting-limit.md) | コンパイラの異常終了。定数評価の資源上限の検査漏れ | `const def` がレコードか配列の中の `Vec` に `Vec.push_mut` で深い値を入れると、入れ子 128 の上限が働かず、40,000 段でコンパイラがスタックオーバーフローで異常終了する | P2 | S |
| [GC33](../../_features/_completed/GC33-type-level-constant-expressions-rejected.md) | 正しいプログラムの拒否。型の中の定数式の単一化・評価・名前の解決 | 型の中の定数式で、期待する型がある呼び出し、選ばれない分岐のゼロ除算、別のモジュールの定数が、正しいプログラムでも拒否される | P2 | M |
| [GD85](../../_features/_completed/GD85-type-alias-parenthesized-length-parameter-substitution.md) | 型検査・型別名の長さ | 括弧付きの長さを持つ型別名に関数の `const` パラメーターや名前の積を渡すと、別名の長さパラメーターが置き換わらず、正しい型が `E1003` などで拒否されるか、別の長さの型として受理される | P2 | S |
| [GD86](../../_features/_completed/GD86-computed-const-in-instance-method-or-contract-type.md) | 型検査・正しいプログラムの拒否 | 計算式で初期化した `i64`・`bool` 定数を、インスタンスのメソッド本体や契約の条件だけで長さや定数実引数に使うと、事前評価の走査から漏れて `E1005` で拒否される | P2 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 構文とパターン網羅性: 長いバイト列・負数パターンとガード・複数行適用・契約後レコード更新・`bigint` | [GA67](../../_features/_completed/GA67-exhaustiveness-long-bytestring-signature.md) → [GA80](../../_features/_completed/GA80-parenthesized-pattern-nested-negative-literal.md) → [GC27](../../_features/_completed/GC27-function-guard-condition-read-as-pattern.md) → [GD51](../../_features/_completed/GD51-multiline-application-and-let-block-layouts.md) → [GD92](../../_features/_completed/GD92-contract-lines-before-record-update-body.md) → [GD58](../../_features/_completed/GD58-bigint-wide-literals-type-alias-and-patterns.md) | `src/parse_control.rs`、`src/parser.rs`、`docs/language/05-control-and-expressions.md`、`src/frontend_cache.rs`、`src/syntax_codec.rs`、`src/syntax.rs` |
| コンピュテーション式構文と推論: 計数ループ・暗黙ビルダー分解 `let`・空白付き `!` | [GC40](../../_features/_completed/GC40-counted-loop-rejected-in-computation-body.md) → [GD91](../../_features/_completed/GD91-implicit-builder-inference-destructuring-let-and-literals.md) → [GD94](../../_features/_completed/GD94-space-before-bang-read-as-computation-keyword.md) | `docs/language/04-computation-and-concurrency.md`、`src/parser.rs`、`docs/stability.md`、`guide/language.md`、`src/computation.rs`、`src/formatter.rs` |
| 名前解決と型検査: 数値グループ・`pure` キャスト・ケース可視性・重複予算・型別名・マーカー制約・キー衝突 | [GA82](../../_features/_completed/GA82-unsuffixed-literal-group-typing-order.md) → [GB19](../../_features/_completed/GB19-pure-def-callback-hidden-by-purity-cast.md) → [GB46](../../_features/_completed/GB46-private-case-hides-own-active-pattern.md) → [GB47](../../_features/_completed/GB47-instance-overlap-budget-counts-disjoint-heads.md) → [GB48](../../_features/_completed/GB48-function-type-alias-parameter-count.md) → [GB65](../../_features/_completed/GB65-marker-constraints-not-entailed-structurally.md) → [GC31](../../_features/_completed/GC31-new-fixed-array-reports-e1005.md) → [GC37](../../_features/_completed/GC37-rec-required-on-std-function-from-instance.md) → [GD06](../../_features/_completed/GD06-dyn-partial-application-order.md) → [GD87](../../_features/_completed/GD87-module-key-collision-between-path-and-namespace.md) | `src/check.rs`、`docs/architecture/03-frontend-and-types.md`、`src/check/checker_expr.rs`、`docs/language/01-overview-and-declarations.md`、`docs/language/06-numerics-recursion-abi.md`、`src/control.rs` |
| コンパイル時評価と型内定数式: サロゲート・`Vec` 局所変数と上限・定数式・長さ置換・事前評価 | [GA78](../../_features/_completed/GA78-const-utf8string-of-str-lone-surrogate.md) → [GA79](../../_features/_completed/GA79-const-eval-vec-holding-locals-false-e1026.md) → [GC66](../../_features/_completed/GC66-const-def-nested-vec-push-skips-nesting-limit.md) → [GC33](../../_features/_completed/GC33-type-level-constant-expressions-rejected.md) → [GD85](../../_features/_completed/GD85-type-alias-parenthesized-length-parameter-substitution.md) → [GD86](../../_features/_completed/GD86-computed-const-in-instance-method-or-contract-type.md) | `src/const_machine.rs`、`src/const_type_expr.rs`、`src/check.rs`、`docs/expressions/bindings-and-values.md`、`docs/language/01-overview-and-declarations.md`、`src/polymorph.rs` |

## 受け入れ条件

- [x] 子チケット 25 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [x] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [x] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [x] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
