# PW24: Wave 24: フロントエンド（字句・構文・計算式・パターン・型と定数式・借用検査・`deriving`）の軽微な不具合と計算量を直す（P3 の 25 件の一括実装）

| 項目 | 内容 |
| --- | --- |
| ID | PW24 |
| 分類 | Wave（実装単位の親チケット。優先度 P3 × 機能領域「フロントエンド（字句・構文・計算式・パターン・型と定数式・借用検査・`deriving`）の軽微な不具合と計算量の修正」） |
| 優先度 | P3（字句・構文・計算式・パターン網羅性・型と定数式・借用検査と `deriving` の端の条件およびフロントエンド計算量の軽微な不具合を直す） |
| 規模 | XL（子チケット 25 件：S 23 件・M 2 件） |
| 依存 | [GE01](../_features/GE01-numeric-literal-exponent-limits-and-0byte.md), [GE02](../_features/GE02-lone-cr-handling-differs-between-tools.md), [GD54](../_features/GD54-let-if-else-owner.md), [PR94](PR94-exponential-parenthesized-type-arguments.md), [GB66](../_features/GB66-pure-function-type-nested-lambda-rejected.md), [GD34](../_features/GD34-punned-literal-of-record-named-like-builder.md), [GD35](../_features/GD35-semicolon-discard-rejected-in-do-body.md), [GA84](../_features/GA84-tuple-assignment-duplicate-element-targets.md), [GA85](../_features/GA85-false-w1003-rest-pattern-intersect-nesting-limit.md), [GC47](../_features/GC47-missing-unreachable-warning-anonymous-union-bigint.md), [GD79](../_features/GD79-type-level-comparison-operand-sort.md), [GD98](../_features/GD98-type-argument-product-factors-checked-as-lengths.md), [GD99](../_features/GD99-local-shadows-constant-in-type-position.md), [GE03](../_features/GE03-collection-iterator-records-not-opaque.md), [GC50](../_features/GC50-const-rejects-char-ascii-and-fixed-float-casts.md), [GD97](../_features/GD97-simd-alignr-offset-folder-evaluates-both-operands.md), [PB53](PB53-const-eval-quadratic-element-assignment.md), [GA83](../_features/GA83-destructuring-let-ref-rvalue-and-own-034-wording.md), [GA86](../_features/GA86-e1014-note-for-captured-let-mut.md), [GB25](../_features/GB25-parallel-map-over-closures-rejected-by-unrelated-functions.md), [GB26](../_features/GB26-routine-scope-rejects-shared-value-holding-references.md), [GD11](../_features/GD11-exclusive-reference-in-tuple-parameter.md), [GD47](../_features/GD47-callback-results-through-patterns-rejected.md), [GD78](../_features/GD78-derived-union-instance-moves-borrow-carrying-payload.md), [PR92](PR92-quadratic-in-statements.md) |
| 後続 | – |
| 関連 | [PW23](PW23-wave23-p2-stdlib-collections-serde-numerics-tensor-and-gpu.md)（前の Wave）、[PW25](PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md)（次の Wave）、[PW06](_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)・[PW07](_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)、[PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md)（形式モデル検証の調査範囲） |
| 子チケット | GE01・GE02・GD54・PR94・GB66・GD34・GD35・GA84・GA85・GC47・GD79・GD98・GD99・GE03・GC50・GD97・PB53・GA83・GA86・GB25・GB26・GD11・GD47・GD78・PR92 |
| 状態 | todo |
| 起票 | 2026-12-24（Lean 4 と F* の形式モデル検証 3 回（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と 71 領域網羅調査（`GA89`〜`GD79`・`PB53`〜`PB54`・`PR76`〜`PR97`）の全未着手 `todo` 369 件を、優先度×機能領域ごとに 15〜28 件のキリの良い実装単位 `PW12`〜`PW28` へ再編成。調査範囲は [PW12-appendix-coverage.md](_completed/PW12-appendix-coverage.md) を参照） |
| 承認 | 不要（承認が要った子チケットは、2026-12-24 にすべて承認済み。D-75: GD54・GD79・GA83・GB26・GD11；D-76: GE02・GD99・GE03） |
| 改善する劣位 | 極端な指数リテラルや単独 CR、入れ子丸括弧型引数や長い関数本体のコンパイル時間、型位置定数や分解 `let` 一時値寿命・`deriving` 共用体比較などの端のケースに軽微な不具合が残っている |
| 手本にする既存実装 | [PW08](_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)・[PW10](_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)・[PW11](_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md)（ファイル非重複レーンによるバッチトレイン実装と独立健全性レビュー） |
| 主な影響ファイル | `docs/language/05-control-and-expressions.md`（8 件）、`src/check.rs`（6 件）、`docs/architecture/03-frontend-and-types.md`（5 件）、`src/ownership/checker_body.rs`（5 件）、`docs/stability.md`（4 件）、`src/parser.rs`（4 件）、`docs/language/01-overview-and-declarations.md`（3 件）、`src/check/checker_expr.rs`（3 件）、`src/polymorph.rs`（3 件）、`tests/fixed_arrays.rs`（3 件）、`docs/architecture/04-ownership-and-lowering.md`（2 件）、`docs/expressions/bindings-and-values.md`（2 件）。共有合成ホットスポット（`_features/README.md`・`_perfs/README.md`・`docs/language.md`・`docs/architecture.md`）はトレイン統合コミットで一括更新する（G70） |
| 計測対象 | 性能の子チケット（`PR94`・`PB53`・`PR92`）は、それぞれの「現状」の計測を前後で比べる。不具合の修正は D-75〜D-77 に従い、今正しく動くプログラムの速度・メモリ・コードサイズを悪化させないことを確かめる |

## 実装者向け早見

- このチケットは **Wave 24（PW24）の親チケット**です。優先度 **P3** のうち「**フロントエンド（字句・構文・計算式・パターン・型と定数式・借用検査・`deriving`）の軽微な不具合と計算量の修正**」に属する子チケット **25 件**を束ねています。
- 全未着手 `todo` 369 件は、優先度順（P0: `PW12`〜`PW13`、P1: `PW14`〜`PW17`、P2: `PW18`〜`PW23`、P3: `PW24`〜`PW28`）かつ機能領域ごとに 17 個の Wave に分割しています（D1）。
- 「依存」のない子チケットは互いに独立して着手でき、同じファイル群を触るものだけ下の「レーン」の順に直列マージします。並列作業の前に `node scripts/repo-kb.mjs train --limit 25 --lanes <K>` でファイル非重複を確認してください（D2）。
- すべての修正は [GUIDE.md D-75〜D-77](../_features/GUIDE.md#d-75-性能を優先した決定の承認gc34-など-72-件) の性能最優先方針に従います。今正しく動くプログラムの実行命令数・メモリ使用量・確保回数・コードサイズを増やさない形を保ってください。

## 目的

1. 数値リテラル指数限界と `0B`、単独 CR の扱い、`let x = if` の `else` 帰属、丸括弧型引数の線形解析、`pure` 関数型への入れ子ラムダ、ビルダー同名レコード省略記法、`do!` 本体のセミコロン破棄を正す。
2. タプル一括代入の重複要素検査、129 要素超残りパターン交差の偽 `W1003` 解消、匿名共用体/`BigInt` の到達不能警告を正す。
3. 型内比較の型決定と計算量、型引数積因子、ローカル変数と型定数のシャドーイング、反復子レコードの不透明性（D-76）、`const` 文字/固定小数点変換、`Simd.alignr` 畳み込み、`const def` 表代入の線形化、および分解 `let` `ref <rvalue>` 寿命・捕捉 `let mut` 診断・`Parallel`/`Routine.scope`/タプル排他引数/パターン経由コールバック/`deriving` 共用体ペイロード・多文関数の線形検査を整える。

## 着手条件と停止条件

### 着手条件

- `main` の最新の `ci.yml` が成功していること。
- 着手する子チケットの再現プログラムが、その時点のコンパイラでも再現すること。先行する修正ですでに解消していた場合は、解消したコミットと回帰テストを子チケットに記録して閉じること。
- 別 Wave にある前提チケット（GD35 は [PW15](_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) の [GD81](../_features/_completed/GD81-brace-block-branch-with-do-bang-not-executed.md)、GD11 は [PW13](_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) の [GD48](../_features/_completed/GD48-reject-writes-through-shared-references.md)、GD11 は [PW18](_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) の [GB14](../_features/_completed/GB14-move-of-shared-reference-holder-rejected-while-reborrowed.md)、GD47 は [PW15](_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) の [GD69](../_features/_completed/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md)、GD78 は [PW13](_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) の [GD64](../_features/_completed/GD64-operand-of-operator-not-borrowed.md)、GD78 は [PW15](_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) の [GB02](../_features/_completed/GB02-operand-store-target-loses-borrow.md)）を先に `main` へ着地させてから、該当する子チケットに着手すること。
- 先行する優先度の Wave（`PW12`〜`PW23`）と同じファイルを変更するチケットは、先行 Wave 側の該当チケットが `main` にマージされた後に着手すること。

### 停止条件

- **S1**: 子チケットの修正で、今受理されて正しく動いているプログラムが拒否されるか結果が変わる場合（承認済みの仕様変更を除く）、または D-75〜D-77 に反する性能退行が見つかった場合。そのチケットをトレインから外し、測定値を添えて `blocked` にする。
- **S2**: バッチトレインの CI で 1 つの子チケットだけが失敗する場合。`git rebase --onto` でそのコミットを切り離し、健全なコミット群を先に着地させる（G70）。

## 現状と計測

再現手順・形式モデルの反例（`<ID>-appendix-model.md`）・根本原因の位置は各子チケットの「現状」にあります。

| ID | 種別 | 内容 | 優先 | 規模 |
| --- | --- | --- | --- | --- |
| [GE01](../_features/GE01-numeric-literal-exponent-limits-and-0byte.md) | コンパイラのパニック・リテラルの受理と拒否 | 指数が `i32`・`i64` の限界にある 10 進・有理数・固定小数点のリテラルがパニック・誤受理・誤拒否になり、`0byte` が `E0001` になる | P3 | S |
| [GE02](../_features/GE02-lone-cr-handling-differs-between-tools.md) | 仕様の未定義と実装の不一致（字句解析器・言語サーバー） | LF が続かない CR を構文解析器は改行と読むが、`//` コメントと言語サーバーは改行と読まず、コメントの後のコードが実行されない | P3 | S |
| [GD54](../_features/GD54-let-if-else-owner.md) | 構文解析。`else` の持ち主の判定と、仕様の抜け | `let x = if … then …` の `else` を、次の行の `if` より左に書くと、`let … else` の `else` として読まれ、`E1003` になるか、`else` の本体が実行されない | P3 | S |
| [PR94](PR94-exponential-parenthesized-type-arguments.md) | 構文解析の計算量 | 丸括弧で始まる型引数 `Maybe<(i64 * …)>` を入れ子にすると、構文解析の時間が 1 段ごとに 2 倍になり、30 段の 500 バイトほどのソースが終わらない | P3 | S |
| [GB66](../_features/GB66-pure-function-type-nested-lambda-rejected.md) | 正しいプログラムの拒否。続けて書いたラムダの引数をまとめる処理の誤り | `pure` の関数型が期待される場所に `\a -> \b -> 式` を書くと `E1003`、`pure` な関数を返す普通の `def` を `\k -> \a -> 式` と書くと `E1006` で拒否される | P3 | S |
| [GD34](../_features/GD34-punned-literal-of-record-named-like-builder.md) | 仕様が受理を約束するプログラムの拒否と、原因の分からない診断 | ビルダーと同じ名前でフィールドが 1 つのレコードは、省略記法のリテラル `Result { value }` がコンピュテーション式と解釈されて `E1003` になる | P3 | S |
| [GD35](../_features/GD35-semicolon-discard-rejected-in-do-body.md) | 仕様が受理を約束するプログラムの拒否 | 本体に `do!` か `do` の文が 1 つでもあると、値を捨てる文 `x + 10;` が `E1003` で拒否される | P3 | S |
| [GA84](../_features/GA84-tuple-assignment-duplicate-element-targets.md) | 型検査の誤受理 | タプル一括代入の重複検査が、境界付きの排他スライス（`ref mut xs[0..]`）を通る要素と、先に代入した変数を添字にする要素（`(i, xs[i], xs[i]) = ...`）を比較せず、同じ配列要素へ 2 回書く代入を `E1014` にしないで受理する | P3 | S |
| [GA85](../_features/GA85-false-w1003-rest-pattern-intersect-nesting-limit.md) | 診断の誤り・到達不能の警告 | `match` の到達不能検査の `intersect` が、要素が合計 129 個以上になる残りパターン 2 つの AND と、129 バイト以上のバイト列リテラルと同じ長さの配列パターンの AND を空と扱い、実行時に選ばれる OR パターンの節に誤った `W1003` を出す | P3 | S |
| [GC47](../_features/GC47-missing-unreachable-warning-anonymous-union-bigint.md) | 到達不能の警告の抜け。網羅性検査が、リテラルどうしと、型テストとリテラルを比べていない | 匿名共用体と `BigInt` の `match` で、前のアームに覆い隠されたリテラルのアームに、到達不能の警告 `W1003` が出ない | P3 | S |
| [GD79](../_features/GD79-type-level-comparison-operand-sort.md) | 型検査。比較の被演算子の型を、`i64` と `bool` の順に試して決める | 型の中の定数式の比較で、`if` を入れ子にすると検査の時間が 1 段ごとに 2 倍になり、`bool` どうしの `<` が受理される | P3 | S |
| [GD98](../_features/GD98-type-argument-product-factors-checked-as-lengths.md) | 型検査。正しいプログラムの拒否 | 型引数の積 `Row<(A * B)>` や `fix64<(A * B)>` で、積の値ではなく因子を 1 つずつ範囲検査するため、負の定数どうしの積など値が範囲内の正しい型が拒否される | P3 | S |
| [GD99](../_features/GD99-local-shadows-constant-in-type-position.md) | 不具合（型検査。誤ったプログラムの受理）と仕様の矛盾 | 定数や `const` パラメーターと同じ名前のローカル変数があると、`f::<K>` が `E1005` にならず隠れた定数の値で特殊化され、同じ式の中の `K` が 2 つの値を持つ | P3 | S |
| [GE03](../_features/GE03-collection-iterator-records-not-opaque.md) | 型検査の誤受理 | コレクションの反復子レコード 8 種が `opaque_record` にないため、モジュールの外から内部のフィールドを読み書きでき、`HashSet` の内部の `HashMap` も取り出せる | P3 | S |
| [GC50](../_features/GC50-const-rejects-char-ascii-and-fixed-float-casts.md) | 正しいプログラムの拒否。コンパイル時評価の未対応 | 仕様が定数の計算に使えると書いている `Char` の ASCII 関数と、固定小数点・有理数と 2 進浮動小数点の間の `as` が、`const` で拒否される | P3 | M |
| [GD97](../_features/GD97-simd-alignr-offset-folder-evaluates-both-operands.md) | 型検査。正しいプログラムの拒否 | `Simd.alignr` のオフセットに書いた `K == 0 \|\| 16 / K > 2` のようなガードで、評価されない右辺のゼロ除算まで計算し、正しいプログラムを `E1026` で拒否する | P3 | S |
| [PB53](PB53-const-eval-quadratic-element-assignment.md) | コンパイル時間。定数の評価器が、要素の代入のたびに表全体を走査する | `const def` の中の表で、要素を浅い値に置き換える代入（`table[i] = None` など）を繰り返すと、`tsuzuri check` の時間が要素数の 2 乗で増える | P3 | S |
| [GA83](../_features/GA83-destructuring-let-ref-rvalue-and-own-034-wording.md) | 不具合（所有権検査の誤受理）・文書の矛盾 | パターンで分解する `let` と `let ... else` の初期化式の `ref <rvalue>` の一時値がブロックの終わりまで生き、OWN-034 が `E1013` と定める借用の持ち越しが受理される。呼び出しへ直接渡した `ref <rvalue>` の解放の時点と順序の記述も文書どうしで矛盾する | P3 | M |
| [GA86](../_features/GA86-e1014-note-for-captured-let-mut.md) | 診断の note・help の誤り | 関数値・`let rec`・`tzroutine` の本体から捕捉した `let mut` 変数全体へ書き込むと、`E1014` の note が `let mut` の宣言を「`mut` なしで宣言した」と示し、help がすでに書いてある `let mut` を勧める | P3 | S |
| [GB25](../_features/GB25-parallel-map-over-closures-rejected-by-unrelated-functions.md) | 正しいプログラムの拒否。`Parallel` がコールバックに渡す要素の、借用の事実の誤り | 関数値の配列を `Parallel.map_ref` で呼ぶ関数が、同じモジュールに無関係な関数を足すと `E1013` になる | P3 | S |
| [GB26](../_features/GB26-routine-scope-rejects-shared-value-holding-references.md) | 正しいプログラムの拒否。共有する値の検査の条件の誤り | `Routine.scope` に参照を持つレコード・タプル・`Tensor.View` を共有させると、関数値がなくても `E1013` で拒否される | P3 | S |
| [GD11](../_features/GD11-exclusive-reference-in-tuple-parameter.md) | 正しいプログラムの拒否と、誤った説明の診断 | タプルの引数で受け取ったレコードの排他参照に `deref c.value = v` と書き込むと、排他参照なのに「排他参照が必要」という `E1014` で拒否される | P3 | S |
| [GD47](../_features/GD47-callback-results-through-patterns-rejected.md) | 借用検査の誤った拒否。「結果が借用を持たない」と証明する関数に、`match` の規則がない | `Mutex.with_lock`・`OnceValue.get`・`Parallel.map` などのコールバックがパターンを使うと、値のコピーだけを捕捉した関数を返しても `E1013` になる | P3 | S |
| [GD78](../_features/GD78-derived-union-instance-moves-borrow-carrying-payload.md) | 仕様が受理すると書いているプログラムの拒否。`deriving` が合成した本体で、ペイロードの束縛をムーブと数える | 所有値と関数値（または参照）を両方持つ値を `Maybe`・`Result`・共用体に入れると、`==` や `deriving` が `E1012` で拒否される | P3 | S |
| [PR92](PR92-quadratic-in-statements.md) | コンパイル時間。文ごとに、残りの文の数に比例する処理をする | 1 つの関数の文の数が 2 倍になると、`tsuzuri check` とコード生成の時間がほぼ 4 倍になる | P3 | S |

## 仕様

### レーン

同じレーンの子チケットは変更ファイルや周辺ロジックが重なるため、表の順にコミット・統合します。異なるレーンを並列 Worktree で進める際は、共有ホットスポット（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`）を各レーンでは編集せず、章原稿（`docs/language/*.md`・`docs/architecture/*.md`・`std/tensor/*.part`）と `_completed/` への移動のみを行い、統合ブランチの最終コミットで一括合成します（G70）。

| レーン | 子チケット（着手の順） | 主に変えるファイル |
| --- | --- | --- |
| 字句・構文・コンピュテーション式: 指数限界・単独 CR・`else` 帰属・型引数括弧・`pure` ラムダ・`do!` 文 | [GE01](../_features/GE01-numeric-literal-exponent-limits-and-0byte.md) → [GE02](../_features/GE02-lone-cr-handling-differs-between-tools.md) → [GD54](../_features/GD54-let-if-else-owner.md) → [PR94](PR94-exponential-parenthesized-type-arguments.md) → [GB66](../_features/GB66-pure-function-type-nested-lambda-rejected.md) → [GD34](../_features/GD34-punned-literal-of-record-named-like-builder.md) → [GD35](../_features/GD35-semicolon-discard-rejected-in-do-body.md) | `src/parser.rs`、`docs/language/05-control-and-expressions.md`、`docs/language/01-overview-and-declarations.md`、`docs/language/04-computation-and-concurrency.md`、`docs/stability.md`、`src/check.rs` |
| タプル代入重複検査とパターン到達不能警告 | [GA84](../_features/GA84-tuple-assignment-duplicate-element-targets.md) → [GA85](../_features/GA85-false-w1003-rest-pattern-intersect-nesting-limit.md) → [GC47](../_features/GC47-missing-unreachable-warning-anonymous-union-bigint.md) | `docs/architecture/03-frontend-and-types.md`、`src/exhaustiveness.rs`、`docs/architecture/04-ownership-and-lowering.md`、`docs/language/05-control-and-expressions.md`、`src/check/checker_expr.rs`、`src/exceptions.rs` |
| 型内定数式・反復子不透明判定・コンパイル時評価と計算量 | [GD79](../_features/GD79-type-level-comparison-operand-sort.md) → [GD98](../_features/GD98-type-argument-product-factors-checked-as-lengths.md) → [GD99](../_features/GD99-local-shadows-constant-in-type-position.md) → [GE03](../_features/GE03-collection-iterator-records-not-opaque.md) → [GC50](../_features/GC50-const-rejects-char-ascii-and-fixed-float-casts.md) → [GD97](../_features/GD97-simd-alignr-offset-folder-evaluates-both-operands.md) → [PB53](PB53-const-eval-quadratic-element-assignment.md) | `docs/language/05-control-and-expressions.md`、`docs/stability.md`、`src/check.rs`、`src/constants.rs`、`crates/tsuzuri-stdlib/src/lib.rs`、`docs/expressions/bindings-and-values.md` |
| 所有権・借用検査・`deriving` ペイロード・多文関数の検査計算量 | [GA83](../_features/GA83-destructuring-let-ref-rvalue-and-own-034-wording.md) → [GA86](../_features/GA86-e1014-note-for-captured-let-mut.md) → [GB25](../_features/GB25-parallel-map-over-closures-rejected-by-unrelated-functions.md) → [GB26](../_features/GB26-routine-scope-rejects-shared-value-holding-references.md) → [GD11](../_features/GD11-exclusive-reference-in-tuple-parameter.md) → [GD47](../_features/GD47-callback-results-through-patterns-rejected.md) → [GD78](../_features/GD78-derived-union-instance-moves-borrow-carrying-payload.md) → [PR92](PR92-quadratic-in-statements.md) | `src/ownership/checker_body.rs`、`docs/architecture/03-frontend-and-types.md`、`src/check.rs`、`src/ownership_control.rs`、`src/ownership.rs`、`docs/architecture/04-ownership-and-lowering.md` |

## 受け入れ条件

- [ ] 子チケット 25 件が完了し、それぞれの受け入れ条件を満たして `_completed/` に移動されている（トレインから外すチケットがある場合は、理由と状態を記録する）。
- [ ] 各子チケットの再現プログラムがすべて回帰テストとして `tests/` に追加されている。
- [ ] ローカル T2 検証、`node scripts/check-pr-ready.mjs`、および必要な `ci:*` ラベルを含む CI がすべて通過している。
- [ ] 公開文書（`docs/language.md`・`docs/architecture.md`・`_features/README.md`・`_perfs/README.md`・`tsuzuri-docs`）が修正後の動作と同期している。

## 決定事項

- **D1**（2026-12-24、利用者の指示による再編成）: 全未着手 `todo` 369 件を、巨大 Wave を避けて優先度×機能領域ごとに 15〜28 件のキリの良い Wave（`PW12`〜`PW28` の全 17 Wave）へ再編成する。子チケット間の明示的な前提依存が優先度をまたぐ箇所（`GC61 → GC56`、`GC79 → GC77`、`GA77 → GB89 → GD14`）は先行側の Wave に同梱し、Wave 番号順（`PW12 → … → PW28`）だけで依存が逆転しない DAG にする。
- **D2**（既定案）: 子チケットの `依存` 欄には前の Wave の親 ID を入れず、真に前提となる個別チケットのみを書く。これにより `node scripts/repo-kb.mjs train` が個別チケットの完了状態から即座に並列レーンを計算できる。
- **D3**（既定案）: 各子チケットの修正と同じコミットに再現プログラムの回帰テストを含め、1 チケット = 1 自己完結コミットのバッチトレイン（G70）で着地させる。
