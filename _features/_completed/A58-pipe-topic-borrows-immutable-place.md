# A58: パイプライン（`|>` の `$` 段および `|?>`）が、左辺の不変の場所をムーブせずにその場所として扱う

| 項目 | 内容 |
| --- | --- |
| ID | A58 |
| 優先度 | P2（`$` の主な用途である「最終引数以外の位置への流し込み」`s \|> pad $ 10` や、所有している不変の `Maybe` 変数に対する `m \|?> len`・`m \|?> pad $ 10`・`for m in maybes` の `m \|?> $.length` で、左辺の非 `Copy` の変数がムーブされて後続で使えなくなる。同じ意味の通常呼び出し `pad s 10`・`s \|> len`・`m?.count` では起きない差であり、A57 の利用が広がる前に統一する） |
| 規模 | S（型検査の `$` 段・`|?>` 段の場所束縛経路、セマンティック索引の左辺参照保持、検査・文書） |
| 依存 | [A57](A57-optional-pipe-and-pipe-topic.md) |
| 後続 | – |
| 関連 | [A55](A55-optional-chaining-and-arena-cyclic-sugar.md)（`?.`・`build_maybe_match_of`）、[A56](A56-postfix-at-lookup-operators.md)（`is_immutable_ref_chain` は `is_simple_index_place` 専用のため変更しない）、[A59](A59-pipe-topic-borrows-immutable-place.md)（バッチトレイン 13 で仕様 1 の一部と仕様 3 を先行実装済み）、[GA02](GA02-pipe-topic-place-stage-hover-shows-root-variable.md)（本チケットの決定 D4 実装により合わせて完了） |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 12 の A57 完了報告で使い勝手の差として起票し、`|?>` の不変場所・借用ビューの対称性も合わせて確定） |
| 承認 | 済（2026-12-10） |
| 主な影響ファイル | `src/check.rs`, `src/check/checker_expr.rs`, `src/semantic.rs`, `tests/arena.rs`, `tests/frontend.rs`, `tests/lsp.rs`, `tests/fixtures/arena/Main.tz`, `tests/features.mjs`, `docs/language/05-control-and-expressions.md`, `docs/language.md` |

## 実装者向け早見

- **範囲**:
  1. **通常パイプライン `lhs |> rhs`（この段の `$` を 1 個以上含む段）**: `lhs` が「不変の場所」かつ非 `Copy` のとき、`$` を新しい局所へのムーブにせず、`lhs` の場所そのもの（型は `lhs` と同じ、`ref` なし）として解決する（`s |> f $ y` の所有権・借用の扱いを `f s y` と一致させる）。
  2. **オプショナルパイプライン `lhs |?> rhs`（`$` の有無を問わない）**: (a) `lhs` が `for m in maybes` などの読み取り専用ビューの局所（`Checker::borrowed`）であるときは、配列要素 `maybes[i]` と同じく借用として扱う。(b) `lhs` が `Maybe<T>` を直接持つ所有の不変の場所（`let m`・`own` 仮引数、および入れ子の `|?>` で生じるそのペイロード場所）かつ `T` が非 `Copy` のときは、段の入口で `m` をムーブせず、`Some` 側で `$` を `m` のペイロード場所 `UnionPayload`（型 `T`、`ref` なし）として解決する。
  3. **不変範囲**: それ以外の段（`lhs` が値、`Copy`、`let mut`、排他参照 `ref mut` の参照外しを通る場所、添字、`$` を含まない `lhs |> rhs`、参照・`Rc`・`Arc`・フィールド・要素に対する `lhs |?> rhs`）は型検査・生成 IR とも一切変えない。
- **最初に読む**: `src/parser.rs` の `pipe_stage`・`PIPE_TOPIC`、`src/check/checker_expr.rs` の `check_block_tail`・`optional_pipe_expression`・`name`・`is_known_copy`・`begin_watermark` / `rollback_watermark`・`finish_recovery`、`src/closures.rs` の `lambda`・`free_locals`、`src/semantic.rs` の `index_function`。
- **最初に書くテスト**: 下の「現状」の表の `|>` と `|?>` の各行を `tests/arena.rs` に書き、「既存テストへの影響」の 2 か所を合わせて確認する。

## 目的

A57 は、`$` を含む `lhs |> rhs` を `{ let $ = lhs; rhs }` と定め、また `lhs |?> rhs` でも `Maybe<T>` を直接持つ変数 `m` を段の入口で値としてムーブすると定めた。そのため、右辺が値を借用・読み取りするだけでも左辺の非 `Copy` 変数がムーブされ、段の後でその変数を使えない。

- `|>` では、`pad s 10` や `s |> len` は `s` をムーブしないのに、`$` の主用途である `s |> pad $ 10` だけが `s` をムーブする。また `r: ref Bag` や `rc: Rc<Bag>` の `r.label |> len $`、`for s in strings` の `s |> len $`、edition 2027/2028 のジェネリック読み取り仮引数 `x: 'a` の `x |> f $ 1` は、参照や借用ビューからムーブできず `E1012` で拒否される。
- `|?>` でも、`m?.count`・`m?.label`・`Maybe.is_some m` は `m` をムーブしないのに、ポイントフリーの `m |?> len` や `m |?> pad $ 10`・`m |?> $.count`・`rows |?> $[1][0]` がすべて `m`（`rows`）をムーブし、毎回 `(ref m) |?> ...` を強いていた。さらに `for m in maybes` の要素ビュー `m` に対する `m |?> $.length` は `E1012` で拒否されていた。

左辺が段の中で書き換えられない不変の場所であるときは、新しい局所へムーブせずにその場所（`|?>` では `Some` ペイロードの場所）を直接指しても、「左辺を 1 回評価し、右辺で書き換え前の値を見る」という約束と実行結果が変わらない。`|>` と `|?>` の両方でこの規則を統一し、読み取り・借用では左辺を生かしたまま、`own` 仮引数や値取り出しでは従来どおりムーブできるようにする。

## 現状

2026-12-10 の `main`（`43e63ccd`）での動作（`s: string`、`bag: Bag { label: string, count: i64 }`、`r: ref Bag`、`rc: Rc<Bag>`、`m: Maybe<Bag>`、`ms: [Maybe<Bag>]` はいずれも不変束縛。`len :: string -> i64`・`pad :: string -> i64 -> i64`・`count_of :: Bag -> i64`・`pad_bag :: Bag -> i64 -> i64` は借用関数、`consume :: own string -> i64`・`take_bag :: own Bag -> i64` は消費関数）。

| 書き方 | 今の結果 | このチケットの後 |
| --- | --- | --- |
| `len s`、`s \|> len` の後で `s` を使う | 通る | 変えない |
| `s \|> len $`、`s \|> pad $ 10` の後で `s` を使う | `E1012`（`use of moved or partially moved value 's'`） | 通る |
| `s \|> pad $ s.length` | `E1012`（`$` への束縛後の `s` の使用） | 通る（`pad s s.length` と同じ） |
| `bag.label \|> len $` の後で `bag.label` を使う | `E1012`（`bag` の部分ムーブ） | 通る |
| `r.label \|> len $`、`rc.label \|> len $`、`for s in strings` 内の `s \|> len $` | `E1012`（参照・`Rc`・要素ビューからはムーブ不可） | 通る |
| `s \|> consume $`、`s \|> $` | 通る（`s` はムーブされる） | 変えない（`s` はムーブされる） |
| `m \|?> count_of`、`m \|?> pad_bag $ 10`、`m \|?> $.count` の後で `m` を使う | `E1012`（`m` がムーブされる） | 通る |
| `m \|?> (ref $.label)` | `E1013`（段内の局所 `$` からの借用脱出） | 通る（`Maybe<ref string>`、`m` を借用） |
| `for m in ms` 内の `m \|?> $.label.length`・`m \|?> count_of` | `E1012`（要素ビュー `m` のムーブ） | 通る（`ms[i] \|?> ...` と同じく借用） |
| `m \|?> take_bag`、`m \|?> take_bag $`、`m \|?> $`、`m \|?> $.label` | 通る（`Maybe<i64>` / `Maybe<Bag>` / `Maybe<string>`、`m` はムーブ） | 変えない（結果の型も `m` のムーブも同じ） |
| `(ref s) \|> len $`、`(ref m) \|?> $.label` | 通る | 変えない |

設計の前提となる事実:

- `(ref s) |> ...` へ一律に変換する方式は採らない。`$` の型が `ref T` になり、`s |> consume $` が `E1012`、`s |> $` が `E1003`（`expected string, found ref string`）になるためである。`|?>` でも同様に、所有している `m: Maybe<Bag>` を一律に `(ref m) |?> ...` と同じ借用束縛（`$: ref Bag`）に変えると、`m |?> take_bag` が `E1012` になり、`m |?> $` や `m |?> $.label` の型が `Maybe<Bag>` / `Maybe<string>` から `Maybe<ref Bag>` / `Maybe<ref string>` に変わってしまう。`$` の型は `T` のまま場所として扱うことで、借用と移動の両方をそのまま成立させる。
- `let mut` の変数は段の中で代入し直せる。`let mut s = "abcdef"; s |> { s = "xy"; len $ }` は今 `6`（代入前の値）を返し、`let mut m = Maybe.Some "hello"; m |?> { m = Maybe.None; len $ }` は今 `Some 5` を返す。特に後者で `let mut m` を場所のまま参照すると、`m = Maybe.None` の後に `Some` ペイロードを読むことになりメモリ安全性を損なう。したがって `let mut` を根に持つ式は `|>`・`|?>` とも対象から外し、今のとおり段の入口でムーブする。
- 不変の束縛が排他参照 `ref mut` を持つとき、`r: ref mut Bag` 自体を左辺にする `r |> fill $ 1` は `r` の再借用として安全に扱える一方、参照外しを通る `r.label |> { r.label = "x"; len $ }` は段の中で参照先を書き換えられるため、対象から外す。
- `let mut a: [i64; 3]` のような `Copy` の場所は、`a |> { Array.write 0 9 (ref mut a); $[0] }` が書き換え前の複製を読む。そもそも `Copy` 型にはムーブによる利用不能の問題がないため、`Copy` と判明している型は今の束縛経路のまま変えない。

## 着手条件と停止条件

### 着手条件

- A57（PR #279）が `main` にマージ済みであること（済み）。

### 停止条件

- `$` を含まない `lhs |> rhs`、`lhs` が場所でない段、`lhs`（`|?>` では内側型 `T`）が `Copy` と判明している段、`lhs` の根が `let mut` の段、`lhs` が排他参照 `ref mut` の参照外しを通る段、および参照・`Rc`・`Arc`・フィールド・要素に対する `lhs |?> rhs` のいずれかで、型検査の結果か生成 IR が 1 バイトでも変わった場合。
- 今受理されているプログラムの実行結果が、下の「仕様 3（Drop の時点）」以外の点で 1 件でも変わった場合。
- `$` が、右辺の中で束縛し直された同名の変数を指した場合（`s |> (\s -> len $ + s) 1`、`n |> { let n = 99; $ + n }`、`m |?> (\m -> len $ + m) 1` の結果が変わった場合）、または入れ子の段の `$` の遮蔽（場所の段と束縛の段が互いに入れ子になる形を含む）が崩れた場合。
- LSP のリネーム（変数 `s`・`m` の名前変更）が右辺の `$` を書き換えた場合、または逆に `|>` の左辺に書いた `s` のリネーム・ホバー・定義ジャンプが失われた場合。

## 変えてはいけない意味

- `$` のスコープの規則（A57 仕様 2）、段の外の `$` の `E1005`（`pipe_topic_outside_pipeline`）、`$0` の `E0002`。
- `lhs` を 1 回だけ評価すること。場所でない `lhs`（関数の結果、リテラル、ブロック式 `{ s }`、添字 `xs[i]`・`k@[xs]`、作用を持つ式）は、今のとおり合成局所へ束縛する。
- `|?>` の `None` 短絡評価、自動平坦化規則（`Maybe<U>` / `ref Maybe<U>`）、および参照・`Rc`・`Arc`・フィールド（`bag.top |?> $.label` が `Maybe<ref string>` を返す規則）・要素に対する借用規則（A57 決定 D4・D5）。
- `tsuzuri fmt` の整形結果と、構文木のバイナリ符号化（`FRONTEND_FORMAT`）。字句・構文木は一切変更しない。

## 仕様

### 1. 通常パイプライン `lhs |> rhs`（`$` を含む段）

`lhs |> rhs` の `rhs` がこの段の `$` を 1 個以上含み、次の 2 条件をどちらも満たすとき、この段を「場所の段」とする。

1. **`lhs` が不変の場所である**: 不変の局所（`let`、仮引数、パターンの束縛、`for` の要素束縛）を根とし、レコード／タプルのフィールド参照（`.field`）、共有参照 `ref T` の参照外し（edition 2027/2028 の `read_value_parameters` による自動参照外しを含む）、`Rc<T>`・`Arc<T>` の読み取り参照外し（`Rc.get`・`Arc.get`）、および共用体ペイロード射影（入れ子の場所の段の `$` から生じる `UnionPayload`）を 0 回以上たどった場所式である。`let mut` の局所を根に持つ式、排他参照 `ref mut T` の参照外しを通る式（`mut T` 仮引数の自動参照外しを含む。ただし不変束縛 `let r: ref mut T` の `r` 自身は参照外しを通らないため不変の場所である）、添字（`[i]`・`@[...]`・スライス）、一般の関数呼び出しやブロックを含む式は当たらない。
2. **`lhs` の型が `Copy` と判明していない**: `Checker::is_known_copy` が偽である（`Copy` 制約のない型変数 `'a` や、数値リテラル以外の未確定推論型 `Type::Infer` は非 `Copy` として扱う）。

どちらかを満たさない段は、今のとおり `{ let $ = lhs; rhs }` である。

場所の段の意味は次のとおりとする:

- `rhs` の中のこの段の `$` は、`lhs` の場所そのものを指す。型は `lhs` と同じで、`ref` は付かない。
- 所有権・借用・再借用・暗黙変換は、`$` を書いた各位置に `lhs` の場所があった場合と同じに決まる。読み取り仮引数へ渡せば共有借用し、`ref mut` 仮引数へ `let r: ref mut T` の `$` を渡せば再借用し、`own` 仮引数へ渡すか値の位置に置けばムーブし、非 `Copy` の同じ場所を 2 回ムーブすれば `E1012` である。
- 段の式全体（`lhs |> rhs`）自体は従来どおり場所式ではない（ブロック式の値）。したがって `ref (s |> $)` は一時値の借用（脱出すれば `E1013`）のままであり、関数の末尾位置では従来どおり末尾呼び出し最適化の対象になる。
- `E1012`・`E1013`・`E1014` の診断は、場所の段では `'$'` ではなく利用者が書いた根の変数名（`'s'`・`'bag'` など）を出し、位置（および `MovedHere` 等の関連位置）は該当する `$` の位置を指す。場所の段でない段（`"ab" |> twice $ $` など）は従来どおり `'$'` を出す。
- `rhs` の中のラムダ式・`let rec` 群・`tzroutine`・`Owned.function` が `$` を使うときは、`$` の位置に `lhs` を直接書いた場合と同じく `lhs` の根の局所を捕捉する（再利用可能なラムダ式はクロージャ捕捉規則に従い、`r: ref Bag` のような `Copy` の根を複製捕捉し、非 `Copy` の所有変数 `s` を環境へムーブする。一方、ローカル `let rec` は外側変数を借用するため段の後も `s` を継続使用できる）。
- `rhs` の中で `lhs` の根と同じ名前が束縛し直されていても（`\s -> ...`、`let s = ...`、`match` パターンなど）、`$` は外側の `lhs` の場所を指し続け、内側の同名束縛に遮蔽されない。

### 2. オプショナルパイプライン `lhs |?> rhs`

`lhs |?> rhs`（`$` を明示した段と、パーサーが `$ |> rhs` に展開した `$` 省略段の両方）において、`lhs` の種類ごとに次のとおり扱う:

1. **読み取り専用ビューの局所（`Checker::borrowed`）**: `for m in maybes` のループ変数や借用パターンの束縛など、借用元の記憶域を指す局所 `m` は、配列要素 `maybes[i]` やレコードフィールド `bag.label` と同じく借用対象（`owned = false`）とする。`T` が非 `Copy` なら `$` は `ref T` となり、`m |?> count_of`・`m |?> $.label.length`・`m |?> $.label`（`Maybe<ref FieldTy>`）がムーブエラーなしに成立する。
2. **`Maybe<T>` を直接持つ所有の不変の場所（非 `Copy` ペイロード）**: 自動参照外し前の `lhs` が `Maybe<T>` 型であり、不変かつ非ビューの局所（`!mutable_locals` かつ `!borrowed` の `Local`、または入れ子の `|?>` で生じるその `UnionPayload` 連鎖）であって、`T` が `is_known_copy` でないとき:
   - `lhs` を段の入口でムーブせず、`lhs` のタグが `Maybe.None` なら `rhs` を評価せず `Maybe.None` に短絡し、`Maybe.Some` なら `$` を `lhs` のペイロード場所（`UnionPayload`、型は `T` で `ref` なし）として `rhs` を検査する。
   - 右辺が `$` を読み取り・共有借用・`ref mut` 再借用・ローカル `let rec` 借用するだけのとき（`m |?> count_of`、`m |?> pad_bag $ 10`、`m |?> $.count`、`rows |?> $[1][0]`、`rows |?> $?[1] |?> $?[1]`、`first |?> $.next |?> $.value`、`m |?> bump`、`m |?> { let rec f: i64 -> i64 = \k -> len $ + k; f 1 }`）は `lhs` はムーブされず、段の後でも `lhs` をそのまま使える（再利用可能なラムダ式 `m |?> (\k -> len $ + k)` はクロージャ捕捉規則に従い非 `Copy` の `m` を環境へムーブする）。
   - 右辺が `m |?> (ref $.label)`（または `Maybe` フィールドに対する `m |?> (ref $.opt)`）のように明示的に共有借用を返すときは、`lhs` を借用した `Maybe<ref R>`（平坦化時は `Maybe<ref U>`）となり、`lhs` の寿命の範囲で利用できる（`lhs` の外へ脱出すれば `E1013`、借用生存中の競合は `E1014`）。
   - 右辺が `$`（またはその非 `Copy` フィールド）を値として消費・返却するとき（`m |?> take_bag`、`m |?> take_bag $`、`m |?> $`、`m |?> $.label`、`nested |?> $`）は、A57 と同じく所有型（`Maybe<T>`・`Maybe<FieldTy>`・平坦化した `Maybe<U>`）を返し、`lhs` のペイロード（または該当フィールド）をムーブ済みにする。段の後で `lhs` を使うか右辺内で二重ムーブ（`m |?> twice $ $`）すると、根の変数名 `'m'` を出した `E1012` となる。
   - ラムダ捕捉と遮蔽の規則は仕様 1 と同じである（`m |?> (\m -> len $ + m) 1` の `$` は外側の `m` のペイロードを指す）。
3. **それ以外の `lhs |?> rhs`**: 値（関数呼び出し結果・リテラル・`{ m }`）、`T` が `Copy` と判明している `Maybe<T>`、`let mut` の変数、参照・`Rc`・`Arc` 越しの `Maybe`、およびレコードのフィールド（`shelf.top`）・配列や `Arena` の要素（`xs[0]`・`g[h].name`）は A57 の規則のまま変えない。

### 3. 意味の変更（今受理されているプログラム）: Drop の時点

対象となる `|>`・`|?>` の場所の段で、今受理されているプログラムの計算値と左から右の評価順序は一切変わらない。変わるのは次の 1 点のみである:

- **Drop の時点**: これまでは `lhs` が段の入口で合成局所へムーブされていたため、右辺が消費しないユーザー定義 `Drop` 値（またはその `Maybe.Some` ペイロード）は**段の終わり**に破棄されていた。このチケットの後は、通常の関数呼び出し `f s` やオプショナル連鎖 `m?.count` と同じく、左辺の変数 `s`・`m` の**スコープの終わり**に破棄される。段の終わりに破棄したい場合は、`own` 仮引数へ渡すか、単一式のブロックで値にして `{ s } |> rhs`・`{ m } |?> rhs` と書く（`{ s }` は全 edition で場所でない式となるため、従来どおり段の局所へムーブされて段の終わりに破棄される）。

## 設計

- 構文解析（`Parser::pipe_stage`）と構文木は変更せず、判定と束縛の切り替えをすべて型検査（`src/check/checker_expr.rs`）で行う。
  - `lhs |> rhs`（`$` あり）: `check_block_tail` が `pipe_stage` 由来の単一 `PIPE_TOPIC`（`Provenance::Generated`）束縛ブロックを検査するとき、先に `lhs` を検査し、`is_immutable_pipe_place(&lhs) && !is_known_copy(&lhs.ty)` なら局所を作らず `Checker::pipe_topics` に `Some(lhs)` を積んで `rhs` を検査する。
  - `lhs |?> rhs`: `optional_pipe_expression` が、`Checker::borrowed` に属するビュー局所を借用経路（`owned = false`）へ送り、所有の不変 `Maybe<T>` 場所（非 `Copy` の `T`）では `UnionTag(raw) == 0` の `If` を組み立てて `Some` 側で `Some(UnionPayload { value: raw, case_id: 1 })` を `pipe_topics` に積んで `body` を検査する。
- `Checker::name` は `PIPE_TOPIC` の参照時に `pipe_topics.last()` を引き、場所の段なら各ノードの推論型を解決し Span を付け替えた場所式の複製を返す。`self.indexing` が有効なときは、`lhs |> rhs` の場所の段で省略された左辺 `lhs` 内のユーザー局所参照を `name_uses`（`src/semantic.rs`）に記録して LSP のホバー・定義ジャンプ・リネームを保つ。
- `do! source |> f $`・`do! source |?> f $`（A57 決定 D7）は `$do.result`（生成された不変局所）を左辺として同じ経路を通るため、追加の分岐なしで動く。

## 決定事項

- **D1 `Checker::pipe_topics` スタックによる型付き場所の解決（AST 置換は採らない）**:
  - `rhs` の構文木の `$` を検査前に `lhs` の `Expr` 複製へ置き換える方式は、(1) `rhs` 内に `lhs` の根と同名の束縛があるときに内側の束縛へ誤解決される（遮蔽される）、(2) `$` の出現ごとに `lhs` を再型検査してしまう、(3) `|?>` の `UnionPayload`（構文木に対応する式がない）を表せないため採らない。
  - 代わりに構文解析（`Parser::pipe_stage`）は一切変えず、`Checker` に `pipe_topics: Vec<Option<TypedExpr>>` を持たせる（投機的試行の `CheckerWatermark` とエラー回復の `RecoveryMark` の両方で長さを保存・切り詰める）。
  - `$` を束縛するすべての段（`check_block_tail` が検出する `Parser::pipe_stage` 由来の単一 `PIPE_TOPIC` 束縛ブロック、および `optional_pipe_expression`）で、`lhs` の検査を終えた**後**・`rhs` の検査に入る**前**に `pipe_topics` へ 1 要素 push し、`rhs` の検査後に pop する:
    - 場所の段では `Some(place)` を push し、局所 `"$"` は `scopes` に束縛しない（`check_block_tail` は `TypedExprKind::Block { bindings: Vec::new(), result }` を返す）。
    - 通常の束縛の段では `scopes` に局所 `"$"` を束縛した上で `None` を push する。これにより、場所の段の内側に束縛の段が入れ子になった形（`s |> (len $ + (10 |> $ + 1))`）でも、束縛の段の内側に場所の段が入れ子になった形（`10 |> ($ + (s |> len $))`）でも、常に `pipe_topics.last()` が最も内側の段を正確に選ぶ（`Some(Some(place))` なら場所の複製、`Some(None)` なら `self.local("$")`、`None` なら `PipeTopicOutsidePipeline`）。また `resolve_type_apply_callee`（`$::<T>`）でも `pipe_topics` が有効なら局所と同じ `CallNonFunction` にする。
  - ラムダ・`let rec`・`tzroutine` の捕捉抽出（`src/closures.rs` の `free_locals`）は名前ではなく検査後の `TypedExpr` 内の `TypedExprKind::Local(id)` を走査し、`outer` は `self.scopes` 内の全スコープの `Local` を `id` で保持しているため、`$` が `Local(root_id)` を根に持つ `TypedExpr` へ解決されれば、追加の仕組みなしで根の局所が捕捉され、内側の同名束縛にも遮蔽されない。
- **D2 `|?>` の所有不変場所に対するインライン `If` + `UnionPayload` 展開**:
  - 仕様 2.2 の条件を満たす `lhs`（`raw`）では、`UnionTag(raw) == 0` を条件とする `TypedExprKind::If` を組み立て、`then_branch` を `Maybe.None`、`else_branch` を `Some(UnionPayload { value: raw, case_id: 1 })` を `pipe_topics` に積んで検査した `body`（平坦化・`Maybe.Some` 包み規則は既存の `optional_pipe_expression` と共通）とする。
  - `Some` 側でペイロード（またはそのフィールド）がムーブされた場合、LLVM バックエンドの `read_place` は該当スロットを `zeroinitializer` でクリアする。Tsuzuri の `drop_value` はすべての型・レイアウト（通常タグ共用体、`Niche::NegativeLength` / `NullPointer` / `NullDescriptor`、再帰共用体、ユーザー定義 `Drop` の `drop_flag`、`Rc` / `Arc` / `ObjC` / `COM`）でゼロクリア済み記憶域の解放が無操作になる不変条件を持っているため、スコープ末尾での `m` の解放は二重解放もリークも起こさない（`Maybe<Pair>` の片方のフィールドだけを `m |?> $.a` でムーブした場合も、残りのフィールド `b` だけがスコープ末尾で正確に解放される）。
- **D3 `is_immutable_ref_chain` は変更せず `is_immutable_pipe_place` を定義する**:
  - 既存の `Checker::is_immutable_ref_chain` は A56 の `is_simple_index_place`（`key@[container]` のプレース順序判定および通常添字のベース一時退避判定）から呼ばれており、そこでは「参照変数自体が `let mut` で付け替えられないこと」を意味する（`xs: mut [i64]` や `let xs: ref mut [i64]` の `(f ())@[xs] = v` を通す必要がある）。これを書き換えると A56 のテストおよび `$` を含まない添字式の生成 IR が変わるため、`is_immutable_ref_chain` には手を触れず、パイプ用の `is_immutable_pipe_place` を別に定義する。
  - `is_immutable_pipe_place` は、(a) `!mutable_locals.contains(id)` の `Local(id)`、(b) その `Field` または `UnionPayload`、(c) `inner.ty`（推論解決後）が共有参照 `Type::Reference(_, false)` である `Dereference(inner)`、(d) `autoderef_read` が作る `Rc.get` / `Arc.get` 呼び出し（引数が不変の場所への共有 `Borrow`）の `Dereference` を再帰的に認める。
- **D4 `$` 出現ごとの型解決・Span 付け替えと LSP（ホバー・定義ジャンプ・リネーム）の保全**:
  - `Checker::name` が `pipe_topics` から `place` を複製して返す際、各ノードの `ty` を `self.inference.resolve` で最新化した上で（未注釈ラムダ `\s -> s |> pad $ $.length` で 1 個目の `$` が確定させた `string` 型を 2 個目の `$.length` が即座に見えるようにするため）、**内側の子ノードの `span` は `dollar_span.start` の長さ 0 の `Span` にし、最外殻ノードの `span` だけを `dollar_span` にする**。
    - 理由 1（LSP ホバー）: `SemanticIndex::at` は同じ長さの `Span` が重なると `Local`（`priority: 0`）を `Field`・`UnionPayload`（`priority: 1`）より優先する。内側ノードを長さ 0 にすることで、`bag.label |> len $` や `m |?> len $` の `$` にホバーしたときに `bag: Bag` や `m: Maybe<Bag>` ではなく `$` 自身の型（`string`・`Bag`）が表示される。`s |> len $` のように最外殻自身が `Local(s)` のときは `s: string` のホバーと `s` の宣言への定義ジャンプが得られ、`SemanticIndex::retain_spelled` がソース綴り（`"$"` ≠ `"s"`）を照合するため `s` のリネームで `$` が書き換えられることは決してない。
    - 理由 2（診断位置とデバッグ検査）: 所有権診断（`E1012`・`E1013`・`E1014`・`MovedHere`）とデバッグビルドの暗黙コピー照合（`note_copy`）が、左辺ではなく各 `$` の正確な位置を個別に指す。
  - 一方、`lhs |> rhs` が場所の段になると `TypedExprKind::Block` の `bindings` が空になり、左辺 `lhs` の `TypedExpr` が関数の本体木から消える。そのままでは LSP で `s |> pad $ 10` の**左辺の `s`** のホバー・定義ジャンプ・リネームが失われるため、`self.indexing` が有効なときは消去される `lhs` 内のユーザー局所参照を `name_uses`（`src/semantic.rs` の `index_function`）へ記録し、左辺の `s` のホバー・定義ジャンプ・参照検索・リネームを完全に保つ（`|?>` の場所の段では条件式 `UnionTag(raw)` に元の `raw` が残るため自然に保たれる）。
- **D5 段の終わりで破棄する書き方は `{ s } |> rhs`・`{ m } |?> rhs`**:
  - Tsuzuri には `move` キーワードはない。単一式のブロック `{ s }`・`{ m }` は全 edition で `TypedExprKind::Block`（非プレース）になるため、場所の段にならず段の局所へムーブされ、段の終わりに確実に破棄される。

## 実装手順

1. `tests/arena.rs`・`tests/frontend.rs`・`tests/lsp.rs` に下のテスト計画のケースを追加（および「既存テストへの影響」の 2 か所を更新）し、実装前に意図どおり失敗することを確かめる。
2. `src/check.rs`・`src/check/checker_expr.rs` に `pipe_topics`（`CheckerWatermark`・`RecoveryMark` 連動）、`is_immutable_pipe_place`、`check_block_tail` の場所の段分岐、`optional_pipe_expression` の `borrowed` 局所借用および所有不変 `Maybe` のペイロード場所分岐、`Checker::name`・`resolve_type_apply_callee` の解決を実装する。また `src/semantic.rs` に `|>` の場所の段で省略された左辺の局所参照・ホバー記録を繋ぐ。
3. `tests/fixtures/arena/Main.tz` と `tests/features.mjs` に、`|>`・`|?>` の不変場所借用、部分ムーブ、捕捉・遮蔽、およびユーザー定義 `Drop` の破棄時点（通常はスコープ末尾、`{ s } |> ...`・`{ m } |?> ...` では段の終わり）の E2E 検査（native と WebAssembly の `-O0`・`-O3`、確保リーク `live == 0` 検査込み）を追加する。
4. 停止条件の IR 不変検査として、A57 で検証に使ったパイプライン多用 fixture（`rational`・`in_place_writes`・`conventions`・`vec_dotnet`）の `--emit llvm`（`-O0`・`-O3`）が変更前後でバイト単位で一致することを確かめる。
5. `docs/language/05-control-and-expressions.md` の「オプショナルパイプライン（`|?>`）とパイプトピック（`$`、A57）」の節を更新して `node scripts/gen-docs.mjs` を実行し、`Tsuzuri-Reference` の `docs/expressions/operators.md`（および必要に応じて `docs/stdlib/core/maybe.md`）を同期して `check-docs.mjs` で検証する。

## テスト計画

### 既存テストへの影響

`tests/arena.rs` の `a57_optional_pipe_and_pipe_topic_ownership` にある次の 2 か所は、A57 時点の「不変変数も段の入口で `$` へムーブする」動作を固定していたため、本チケットの仕様に合わせて更新する（無関係な既存テストの期待値は一切変更しない）:

1. `let s = "ab"; s |> twice $ $` の診断文言検査（`use of moved or partially moved value '$'`）: `s` が不変の場所であるため、新しい仕様では `'s'` を名前に出す。一時値 `"ab" |> twice $ $`（または `{ s } |> twice $ $`）が引き続き `'$'` を出す検査と、`s |> twice $ $` が `'s'` を出す検査の両方に分ける。
2. `let s = "ab"; let n = s |> len $; n + s.length` の `rejects_2028(..., "E1012")`: 新しい仕様では受理される（`emits_2028` へ移す）。代わりに `let mut s = "ab"; let n = s |> len $; n + s.length` が引き続き `E1012` で拒否されることを検査する。

### 追加するテストと検証項目

- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership arena`
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend frontend formatter`
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling lsp`
- `node scripts/slot.mjs -- cargo build --locked --bin tsuzuri && node tests/features.mjs target/debug/tsuzuri arena`
- 検証項目:
  - **通常パイプライン `|>` の場所の段**:
    - `s |> len $`、`s |> pad $ 10`、`s |> pad $ s.length`、`bag.label |> len $` の後で `s`・`bag.label` を使えること。
    - `r: ref Bag` の `r.label |> len $`、`rc: Rc<Bag>` / `arc: Arc<Bag>` の `rc.label |> len $`、`for s in strings` 内の `s |> len $`、ジェネリック読み取り仮引数 `def f :: 'a -> ('a -> i64 -> i64) -> i64 = \x g -> (x |> g $ 1) + (x |> g $ 2)`、未注釈ラムダ `\s -> (s |> pad $ $.length) + s.length`、不変の排他参照束縛 `let r = ref mut bag` の再借用 `r |> fill $ 1` の後の `fill r 2` がすべて通ること。
    - `s |> consume $` の後の `s` の使用と `s |> twice $ $` が `E1012` となり、メッセージが `'s'`（`bag.label |> twice $ $` なら `'bag'`）を名前に出し、`"`ab`" |> twice $ $` は `'$'` を名前に出すこと。
    - `s |> $` と `s |> ($, 1)` の型が `string` と `(string * i64)` で `s` がムーブされること、`ref (s |> $)` のスコープ外脱出が `E1013` のままであること。
    - `m_mut: ref mut Bag`（および `mut Bag` 仮引数）の `m_mut.label |> len $` と、`let mut s` の `s |> len $`（後続使用あり）が従来どおり `E1012` で拒否され、`let mut s = "abcdef"; s |> { s = "xy"; len $ }` が `6` のままであること。
  - **オプショナルパイプライン `|?>` の不変の場所**:
    - `let m = Maybe.Some (Bag { label: "hello", count: 4 })` に対する `m |?> count_of`・`m |?> pad_bag $ 10`・`m |?> $.count`・`m |?> $.label.length` の後で `m` を続けて使えること。
    - `rows: Maybe<[[i64]]>` に対する `rows |?> $[1][0]`・`rows |?> $?[1] |?> $?[1]`、`first: Maybe<Rc<PipeLink>>` に対する `first |?> $.next |?> $.value`、`m_ref_mut: Maybe<ref mut Bag>` に対する再借用 `m_ref_mut |?> bump` の後で左辺変数を続けて使えること。
    - `m |?> (ref $.label)` が `Maybe<ref string>`（`m` の寿命に紐づく借用）を返し、`m` の生存中は使え、スコープ外へ返すと `E1013`、借用中に競合すると `E1014` になること。
    - `for m in maybes` 内の `m |?> count_of`・`m |?> $.label.length`・`m |?> $.label`（`Maybe<ref string>`）が通ること。
    - `m |?> take_bag`・`m |?> take_bag $`・`m |?> $`（`Maybe<Bag>`・`Maybe<Rc<Bag>>`・`Maybe<ref mut { r } Bag>`）・`m |?> $.label`（`Maybe<string>`）の型と動作が変わらず、段の後の `m` の使用や `m |?> twice $ $` が `'m'` を名前に出した `E1012` になること。また `record Pair { a: string, b: string }` の `m |?> $.a` で片方のフィールドだけムーブしたとき、残りの `b` がスコープ末尾で漏れなく 1 回だけ解放されること（`live == 0`）。
    - `let mut m = Maybe.Some "hello"; m |?> { m = Maybe.None; len $ }` が従来どおり `Maybe.Some 5` を返し、後続の `m`（再代入後）も安全に読めること。
  - **捕捉・遮蔽・入れ子・Drop・LSP**:
    - ローカル `let rec` や `Copy` 参照根（`r_bag.label |> (\extra -> len $ + extra)`）による捕捉の後で左辺変数が使え、所有非 `Copy` 変数の再利用可能ラムダ捕捉（`s |> (\extra -> len $ + extra)`、`m |?> (\extra -> len $ + extra)`）も直接記述時と同一の捕捉・結果になること。
    - 同名束縛による遮蔽を受けないこと: `s |> (\s -> len $ + s) 1`、`s |> { let s = 1; len $ + s }`、`m |?> (\m -> len $ + m) 1`、`n |> { let n = 99; $ + n }`。
    - 入れ子の段: `s |> ($ |> pad $ 1)`、`s |> (len $ + (10 |> $ + 1))`、`10 |> ($ + (s |> len $))`、`nested |?> ($ |?> $.length)`、`10 |> ($ + (2 |> $ * 3))`。
    - `do! source |> f $` と `do! source |?> f $` の結果が変わらないこと。
    - `Drop` 型の破棄時点が、`s |> borrow_drop $`・`m |?> borrow_drop` ではスコープの終わり、`{ s } |> borrow_drop $`・`{ m } |?> borrow_drop` では段の終わりになること。
    - `Copy` 配列 `let mut a: [i64; 3] = [1, 2, 3]; a |> { Array.write 0 9 (ref mut a); $[0] }` が `1` のままで、`rational`・`in_place_writes`・`conventions`・`vec_dotnet` の生成 IR が `-O0`・`-O3` で完全一致すること。
    - LSP（`tests/lsp.rs`）: `s |> pad $ 10` と `bag.label |> pad $ 10` と `m |?> pad_bag $ 10` で、左辺の `s`・`bag`・`m` をリネームすると左辺の出現は書き換わり右辺の `$` は書き換わらないこと、および `$` へのホバーが `$` 自身の型（`string`・`Bag`）を返すこと。

## ドキュメント

- `docs/language/05-control-and-expressions.md` の「オプショナルパイプライン（`|?>`）とパイプトピック（`$`、A57）」の「`lhs |> rhs` と `$`」および「`lhs |?> rhs`（借用と所有）」の項（仕様 1〜3 と `{ s } |> rhs`・`{ m } |?> rhs` による段末破棄を明記）と、`node scripts/gen-docs.mjs` による `docs/language.md` の合成。
- `Tsuzuri-Reference` の `docs/expressions/operators.md`（「パイプトピック `$`」の「束縛」と「オプショナルパイプライン `|?>`」の「借用と所有」）、および `docs/stdlib/core/maybe.md`（該当記述がある場合）。

## 受け入れ条件

- [x] 不変の非 `Copy` の場所を左辺にした `$` の `|>` 段が、左辺をムーブせず、`$` の各位置に `lhs` を書いた場合と同じ所有権・借用の検査を受ける。
- [x] `|?>` でも、読み取り専用ビュー局所（`for m in maybes` 等）が借用として扱われ、所有の不変 `Maybe<T>` 場所（非 `Copy` の `T`）が読み取り・借用の右辺でムーブされず、消費・値取り出しの右辺では従来どおりの所有型とムーブ意味論を保つ。
- [x] ラムダ・`let rec`・`tzroutine` による捕捉、右辺内の同名束縛に対する非遮蔽、および場所の段と束縛の段が混在する入れ子の遮蔽が仕様どおりに動く。
- [x] 対象外の段（値、`Copy`、`let mut`、`ref mut` 参照外し先、`$` なし `|>`、参照・`Rc`・`Arc`・フィールド・要素の `|?>`）の型検査結果と生成 IR が一切変わらない。
- [x] LSP のリネーム・ホバー・定義ジャンプが左辺の変数と右辺の `$` の双方で正しく動く。
- [x] `docs/language.md` と `Tsuzuri-Reference` が新しい規則と Drop の時点（および `{ s } |> ...`・`{ m } |?> ...` の書き方）を記載している。
- [x] native と WebAssembly（`-O0`・`-O3`）の E2E が確保リーク・二重解放なし（`live == 0`）で通過する。

## 落とし穴

- **`is_immutable_ref_chain` を直接変更しない**: A56 の `is_simple_index_place` と共有されているため、ここを変えると `(f ())@[xs] = v`（`xs: mut [i64]`）が `E1005` になり、`$` のない通常添字の IR も変わる（決定 D3）。
- **`let mut m` を `|?>` の場所の段に入れない**: `let mut m = Maybe.Some "hello"; m |?> { m = Maybe.None; len $ }` で `m` が `None` に書き換えられた後に `UnionPayload` を読むと未定義動作（`Niche::NegativeLength` の長さ `-1` 読み出し等）になる。必ず `!mutable_locals.contains(&id)` かつ `!borrowed.contains(&id)` に限定する。
- **チェックポイント巻き戻し**: `Checker::pipe_topics` の長さを `CheckerWatermark`（演算子の投機的試行 A40・シフト演算子等）と `RecoveryMark`（エラー回復）の両方で保存・復元しないと、右辺内で試行ロールバックが起きた際にスタックがずれる。
- **Span と LSP ホバー優先度**: `SemanticIndex::at` は同じ長さの Span で `Local`（優先度 0）を `Field`・`UnionPayload`（優先度 1）より優先するため、`$` に複製した場所式の内側ノードは長さ 0 の Span にし、最外殻ノードだけに `$` の Span を与える。また `|>` の場所の段では `bindings` が空になるため、`self.indexing` 時に省略された左辺 `lhs` の局所参照を `name_uses` へ渡すのを忘れないこと（決定 D4）。

## 対象外

- `let mut` の非 `Copy` 変数を左辺にした `|>`・`|?>` の段（右辺内での再代入・書き換えに対して評価順序とメモリ安全性を保つため、今のとおり段の入口でムーブする。残したいときは `(ref s) |> f $`・`(ref m) |?> f` と書く）。
- 排他参照 `ref mut` の参照外しを通る場所（`m: ref mut Bag` や `b: mut Bag` の `m.label`）を左辺にした段（右辺内で参照先を書き換えられるため対象外とする）。
- 添字式（`xs[i]`・`k@[xs]`）を左辺にした `|>` の段（添字式の再評価や境界検査の重複を避けるため対象外とする。借用したいときは `(ref xs[i]) |> f $` と書く）。
- `Copy` と判明している型の場所を左辺にした段（所有権の問題がもともと無く、既存の生成 IR を完全に保つため今のままとする）。

## 実装と検証（2026-12-10）

### 実装概要

- **パイプライン場所の段スタック（`Checker::pipe_topics`）**: `src/check.rs`・`src/check/checker_expr.rs` の `topic_places` を統合置換する形で `pipe_topics: Vec<Option<TypedExpr>>`（`CheckerWatermark`・`RecoveryMark` 連動）を導入し、`|>` の不変場所範囲を `Rc` / `Arc` 読み取り参照外し・不変 `ref mut` 束縛・共用体ペイロード射影まで拡張、各 `$` の推論型最新化と Span 付け替え（内側ノードは長さ 0、最外殻のみ `$` の Span）を実装した。
- **オプショナルパイプライン `|?>` のビュー局所借用と所有不変プレース展開**: `optional_pipe_expression` で `Checker::borrowed` の読み取り専用ビュー局所を借用経路へ送り、所有の不変 `Maybe<T>` プレース（非 `Copy` の `T`）ではインライン `If` + `UnionPayload` プレースの `pipe_topics` 解決へ切り替えた。
- **LSP セマンティック索引保全（GA02 同時解消）**: `NameTarget::ElidedExpr` により省略された左辺 `TypedExpr` ツリー全体を `src/semantic.rs` の走査対象へ引き渡し、左辺の局所参照・フィールド型ホバー・ドット補完レシーバ情報および右辺 `$` の型ホバー・リネーム非干渉を完全に保全した。

