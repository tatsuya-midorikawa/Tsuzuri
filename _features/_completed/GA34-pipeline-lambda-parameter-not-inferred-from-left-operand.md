# GA34: パイプラインの右辺の関数に渡すラムダ式で、仮引数の型が左辺から決まらず、`deref` が `E1005` になる（`Iter.slice (ref xs) |> Iter.fold (\acc v -> acc + deref v) 0`。直接の呼び出しの形は通る）

| 項目 | 内容 |
| --- | --- |
| ID | GA34 |
| 分類 | 不具合（型推論の順序。パイプラインの形と直接の呼び出しの形で結果が違う） |
| 優先度 | P2（パイプラインは関数型の書き方の中心の形である。標準ライブラリの引数の順序の規約は、`x \|> M.f a` と `M.f a x` が同じに使えることを前提にしている。ラムダ式の仮引数に型を書くか、直接の呼び出しの形にすれば通る） |
| 規模 | S〜M（原因の特定を含む） |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([GA31](GA31-inline-partial-application-as-read-callback-fails-with-e1003.md)) |
| 後続 | [GA33](GA33-iter-zip-as-direct-argument-fails-with-e1005.md), [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [A58](A58-pipe-topic-borrows-immutable-place.md)・[A59](A59-pipe-topic-borrows-immutable-place.md)（パイプラインの左辺の扱い）, [PR55](../../_perfs/_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md)（パイプラインの呼び出しの下降）, [GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)・[PX08](../../_perfs/_completed/PX08-paired-style-benchmarks-and-special-case-ledger-test.md)（調査と計測の中で見つけた） |
| 親 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 1 のレーン A） |
| 状態 | done |
| 起票 | 2026-12-17（性能の Wave 7 の起票の調査で見つけた既存の問題。HEAD `83f62df9`、`tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する。推論の規則を文書と違う形に変える必要が分かった場合は、手順 1 で止めて判断を仰ぐ） |
| 影響 | パイプラインの左辺の型から決まる型変数を仮引数に持つラムダ式の本体で、型が決まっていないと検査できない演算（`deref`）を使う形。反復子の要素が参照のとき（`Iter.slice`）に当たる |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/frontend.rs`, `tests/iteration_protocol.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-17、macOS Arm64、`target/release/tsuzuri check <dir> --no-kg`）:

```text
let xs = [1, 2, 3, 4]
Iter.slice (ref xs) |> Iter.fold (\acc v -> acc + deref v) 0
// 2:57: error[E1005]: 'deref' requires a reference
```

- 範囲（同じ日に確かめた結果）:

| 形 | 結果 |
| --- | --- |
| `Iter.slice (ref xs) \|> Iter.fold (\acc v -> acc + deref v) 0` | `E1005` |
| 左辺を `let it = Iter.slice (ref xs)` と束縛してから `it \|> Iter.fold …` | `E1005` |
| `Iter.slice (ref xs) \|> Iter.each (\v -> Debug.print (deref v))`、`\|> Iter.any …`、`\|> Iter.map (\v -> deref v * 2)` | `E1005` |
| 直接の呼び出し `Iter.fold (\acc v -> acc + deref v) 0 (Iter.slice (ref xs))` | 通る |
| ラムダ式の仮引数に型を書く `\acc (v: ref i64) -> acc + deref v` | 通る |
| `Iter.range 0 4 \|> Iter.filter (\v -> deref v > 1)`（仮引数の型が署名で `ref 'a` と決まっている） | 通る |
| `ps \|> Array.foldr (\acc p -> acc + p.x) 0`（フィールドの参照） | 通る |

- 直接の呼び出しの形では、コールバックの実引数の検査が、ほかの実引数の後に回される（[GA29](GA29-let-bound-lambda-as-callback-fails-with-e1003.md) の調査。`src/check/checker_expr.rs:1434-1443`・`1488-1510`）。パイプラインの形では、左辺を先に検査するのに、右辺のラムダ式の仮引数の型に左辺の型が届いていない。原因の箇所は特定していない。

## 進め方

1. 原因を特定する。パイプラインの検査で、左辺の型が右辺の関数の主語の仮引数と単一化される時点と、右辺のコールバックの実引数が検査される時点を確かめる。
2. 右辺の関数の主語の仮引数を左辺の型と単一化してから、右辺のコールバックの実引数を検査する。評価の順序（左辺が先）は変えない。確認: `cargo nextest run --locked --test suite_frontend frontend::` と `cargo nextest run --locked --test suite_stdlib iteration_protocol::` が通る。
3. 「現状」の表の各行をテストに足す。期待値は、直接の呼び出しの形の結果（合計 10）にする。
4. 言語仕様のパイプラインの節（`docs/language/05-control-and-expressions.md`）に、型推論の順序の記述があれば、直した後の動作に合わせる。

## 受け入れ条件

- [x] 「現状」の表で `E1005` の形が受理され、直接の呼び出しの形と同じ結果を返す。
- [x] 表で「通る」の形と、A58・A59 のテストが変わらず通る。
- [x] パイプラインの評価の順序（左辺、右辺の順）を確かめる既存のテストが変わらず通る。

## 対象外

- `Iter.filter` を参照の要素の反復子に重ねたときの `E1014`（[GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)）。

## 実装と検証（2026-12-18）

GA31 のコミット `1c3cf0cb` の上で、手順 1〜4 を実施した。

### 原因（手順 1）

- `Iterator<'it, 'a>` の制約を持つ総称の関数（`Iter.fold`・`Iter.each`・`Iter.any`・`Iter.map`）を呼ぶと、制約は型族 `IteratorItem`（入力 `'it`、出力 `'a`）として `families` に積まれる（`src/polymorph.rs` の `function`）。要素の型 `'a` は、`solve_families` が、`'it` に決まった型の `Iterator` のインスタンス（`Iterator<SliceIter<'a>, ref 'a>` など）から求める。
- `call_expression_with_soft`（`src/check/checker_expr.rs`）は、`solve_families(false)` を呼び出しの検査の最後だけで呼んでいた（ほかに呼ぶのは、パイプラインの二項演算の検査の最後と、関数の検査の最後の `solve_families(true)` である）。
- パイプラインの形では、左辺の型と右辺の関数の主語の仮引数 `'it` の単一化（`apply_piped`）は、実引数の検査の前に行われていた。手順 1 で確かめる 2 つの時点の順序は正しく、足りなかったのは単一化の後に型族を解く処理である。そのため、ラムダ式は要素の型 `'a` が決まらないまま検査されていた（ほかの実引数の後に回したラムダ式は `lambda_arguments` で、ラムダ式だけを渡す段は実引数のループで）。`v` の型が推論変数のままなので、`deref v` が `E1005` になる。
- 直接の呼び出し `Iter.fold (\acc v -> acc + deref v) 0 (Iter.slice (ref xs))` が通るのは、主語の実引数が呼び出しだからである。実引数 `Iter.slice (ref xs)` の検査の最後の `solve_families(false)` が外側の `Iter.fold` の型族も解くので、後に回したラムダ式を検査する前に `'a` が `ref i64` に決まる。
- 主語を `let` に束縛した直接の呼び出し `Iter.fold (\acc v -> acc + deref v) 0 it` は、パイプラインの形と同じく `E1005` になった（HEAD の dev ビルドの CLI で確かめた）。「現状」の「直接の呼び出しの形は通る」は、主語の実引数が呼び出しのときだけ成り立つ。
- 表で「通る」の形が通る理由:
  - 型注釈を書いた形は、仮引数の型を注釈が決める。
  - `Iter.filter` は仮引数の型が署名で `ref 'a` なので、`deref v` は `'a` が決まるのを待たない。
  - `Array.foldr` は要素の型が主語の型 `ref ['a]` にそのまま現れ、型族を通らない。

### 変更（手順 2）

- `call_expression_with_soft` の 2 か所で `solve_families(false)` を呼ぶようにした（コメントを含めて 6 行）。
  - `apply_piped` の直後。左辺の型が決めた型族を、右辺の実引数を検査する前に解く。
  - 後に回したラムダ式を検査する `lambda_arguments` の直前。ほかの実引数が決めた型族を、ラムダ式を検査する前に解く（主語を `let` に束縛した直接の呼び出し）。
- 入力が決まっていない型族は今までどおり残り、呼び出しの最後の `solve_families(false)` でもう一度解かれる。直接の呼び出しで主語の実引数が呼び出しのときに起きていたことが、パイプラインと、束縛した主語の形でも同じ時点で起きる。
- 評価の順序とコード生成は変えていない。変えたのは、型検査で型族を解く時点だけである。

### 追加したテスト（手順 3）

- `tests/frontend.rs` の末尾の `ga34_pipeline_lambdas_take_the_item_type_of_the_left_operand`。1 つのプログラムを CLI の `run --no-cache -O0` で実行する（G99 のテストと同じ形）。
  - 「現状」の表で `E1005` の形: パイプラインの `Iter.fold`、`let` に束縛した反復子のパイプライン、`Iter.each (\v -> Debug.print (deref v))`、`Iter.any (\v -> deref (deref v) == 3)`、`Iter.map (\v -> deref v * 2)` の後の `Iter.fold`。`Iter.any` の述語は要素への参照 `ref 'a` を受け取り、要素が `ref i64` なので `deref` を 2 回書く。表にない、主語を束縛した直接の呼び出し `Iter.fold (\acc v -> acc + deref v) 0 it` も足した。
  - 比べる直接の呼び出しの形: `Iter.fold`・`Iter.each`・`Iter.any`・`Iter.map` に、主語の実引数として `Iter.slice (ref xs)` を直接書く。
  - 表で「通る」の形: 型注釈を書いたラムダ式、`Iter.range 0 4 |> Iter.filter (\v -> deref v > 1)`、`ps |> Array.foldr (\acc p -> acc + p.x) 0`。
  - 期待値は手で計算した。`[1, 2, 3, 4]` の合計は 10、`3` を含むので `true`、2 倍の合計は 2 + 4 + 6 + 8 = 20、`Iter.range 0 4` のうち 1 より大きい要素の合計は 2 + 3 = 5 である。標準出力は `10 10 10 10 true true 20 20 10 5 10`、標準エラーは、直接の呼び出しとパイプラインの `Iter.each` がそれぞれ出す `1`〜`4` の 8 行である。

### 実行したコマンドと結果

重いコマンドはすべて `node scripts/slot.mjs --` を通して実行した。

- 手順 1: HEAD（`1c3cf0cb`）の dev ビルドの CLI で、「現状」の表の各行と、主語を束縛した直接の呼び出しを確かめた。`E1005` の行（5 つの形）と、束縛した直接の呼び出しは `E1005` になった。「通る」の 4 行は通った（直接の呼び出し 10、型注釈 10、`Iter.filter` 5、`Array.foldr` 10）。
- 修正の後: 同じプログラムはすべて通り、直接の呼び出しの形と同じ値（10、`1`〜`4` の出力、`true`、20）を出力した。
- テストの確かめ: `src/` の変更だけを戻したビルドでは、新しいテストが 6 か所の `E1005`（パイプラインの 4 つの形と、束縛した反復子の 2 つの形）で失敗した。変更を戻すと通った。
- `cargo nextest run --locked --test suite_frontend frontend::` は 12 件、`--test suite_stdlib iteration_protocol::` は 10 件、`--test suite_ownership parameter_conventions::` は 62 件がすべて通った。
- パイプラインのテストを持つモジュール（`grep -rn "fn .*pipe" tests/*.rs` で探した）は、次のとおりすべて通った。
  - `suite_frontend` の `currying::`・`borrow_syntax::`・`modules::`・`constants::`・`const_eval::`・`formatter::`・`removed_features::`: 180 件
  - `suite_stdlib` の `std_argument_order::`・`arrays::`・`checksum::`・`fixed_arrays::`・`vec::`・`vec_dotnet::`: 106 件（名前が一致した `small_vec::` を含む）
  - `suite_ownership` の `arena::`（A57・A58・A59）・`rc::`・`loop_growth::`: 146 件（名前が一致した `bump_arena::` を含む）
  - `suite_codegen` の `call_specialization::`（PR55 のパイプラインの評価の順序）・`tail_recursion::`・`trap_locations::`: 45 件
  - `suite_types` の `anonymous_unions::`・`contracts::`: 208 件
  - `suite_tooling` の `lsp::`（A58 のパイプトピック）・`kg::`: 140 件
  - `suite_concurrency` の `job::`・`concurrency::`: 24 件
- `--test suite_frontend frontend:: diagnostics:: diagnostic_v2:: diagnostic_kinds::` は 85 件がすべて通った。
- `cargo build` の後の `node tests/features.mjs target/debug/tsuzuri <suite>` は、`arena`（A57・A58・A59 の E2E）36 件、`conventions` 72 件、`iteration_protocol` 26 件が、ネイティブと WASM の `-O0`・`-O3` で通った。
- T0: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --locked --test suite_frontend -- -D warnings` が通った。

### 文書（手順 4）

- `docs/language/05-control-and-expressions.md` のパイプラインの段落は評価の順序だけを書いており、型検査の順序は書いていないので、変えていない。
- 型検査の順序は、`docs/language/01-overview-and-declarations.md` のラムダ式の段落（「パイプライン演算子 `xs |> f` では左辺の `xs` が先行して検査されるため」）にある。修正の後の動作はこの記述と合うので、変えていない。修正の前は、型族を通って決まる仮引数の型について、この記述が成り立っていなかった。

### チケットからの逸脱

- 「現状」の表にない、主語を `let` に束縛した直接の呼び出し（`Iter.fold (\acc v -> acc + deref v) 0 it`）も直した。原因は同じ（型族を解く前にラムダ式を検査する）で、同じ関数の 2 行で直る。直さないと、パイプラインの形と直接の呼び出しの形の違いが、反対側に残る。
- 手順 2 の「右辺の関数の主語の仮引数を左辺の型と単一化してから、右辺のコールバックの実引数を検査する」は、HEAD ですでにこの順序だった。足したのは、単一化の後に型族を解く処理である。
- テストは `tests/frontend.rs` に足し、`tests/iteration_protocol.rs` には足していない（トレインのレーンの分担による）。

### 確かめていないこと

- `cargo nextest run --locked --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/gen-docs.mjs --check`、`node scripts/check-cli-docs.mjs`、`node scripts/check-pr-ready.mjs`。レーンの検証は T0・T1 に限り、統合のときに実行する。
- Tsuzuri-Reference。`docs/types/type-inference.md` と `docs/expressions/lambdas.md` は、ラムダ以外の実引数とパイプラインの左辺を先に検査して型パラメータを確定させると書いており、修正の後の動作と合う。
- 入力の一部だけが決まった型族（`Zip<RangeIter, 未定の型>`）を解くと `no Iterator instance` になる問題は、[GA33](GA33-iter-zip-as-direct-argument-fails-with-e1005.md) の対象である。このチケットで足した 2 か所で解く型族の入力は、検査を終えた左辺や実引数の型なので、入力の一部だけが決まった形は見つけていない。
