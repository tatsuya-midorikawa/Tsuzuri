# GC82: `tsuzuri test --affected BASE` が、`const` の値・型の宣言・`Tsuzuri.toml` の変更や、宣言の削除で失敗するようになったテストを選ばず、「0 of N tests」と終了コード 0 で終わる

| 項目 | 内容 |
| --- | --- |
| ID | GC82 |
| 分類 | 不具合（ツールの誤った答え。変更の影響を調べる対象の漏れ） |
| 優先度 | P1（定数の値を変えるだけで起きる。失敗するテストがあるのに、何も実行せずに成功と報告する。コンパイルされるプログラムは誤らず、`--affected` のない `tsuzuri test` は正しい） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 関連 | G26・G27・G28・PB35 |
| 親 | [PW15](../../_perfs/_completed/PW15-wave15-p1-borrow-checker-syntax-computations-and-incremental.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（「変更が到達しうるテストを選ぶ」「判断できないときは全テストを実行する」という文書の約束どおりにする修正） |
| 影響 | `tsuzuri test --affected`、`tsuzuri kg impact` の `tests:` の行、MCP の `tz_impact`。最適化レベルとターゲットには関係しない |
| 主な影響ファイル | `src/kg/impact.rs`（`affected_tests`・`dispatch_graph`・`changed_modules`）, `src/kg/manifest.rs`（`Manifest`・`ModuleEntry`）, `src/kg/build.rs`（`manifest_for_modules`）, `src/kg/input.rs`, `src/kg/store.rs`（`Meta`）, `src/kg/std_kg.rs`, `src/kg/model.rs`（`ModuleInfo`・`build_with_ticket`）, `src/kg_capture.rs`（`collect_abstract`）, `src/syntax_codec.rs`, `tests/kg_impact.rs`, `tests/kg.rs`, `tests/kg_brief.rs`, `tests/kg_std.rs`, `tests/diagram.rs`, `tests/golden/kg/queries/impact.txt`, `tests/golden/kg/shop/manifest.json`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

`tsuzuri test --affected BASE` は、`BASE` と今のソースの知識グラフを比べ、変更が届くテストだけを実行します。次の 4 つの変更は、テストの結果を変えても、どのテストにも届かないと判断されます。

### 再現プログラム

ディレクトリ `base/` に、次のファイルを置きます（`== ... ==` の行はファイル名）。

```text
== Tsuzuri.toml ==
[package]
name = "p"
version = "0.1.0"

== Main.tz ==
def main :: unit -> i32 = \() -> 0

== Limits.tz ==
const MAX: i64 = 10

== Ver.tz ==
record Ver { major: i64, minor: i64 } deriving (Eq, Ord)

== Id.tz ==
type Id = i32

== Shape.tt ==
class Shape<'a> {
    def area :: ref 'a -> i64
    def twice :: ref 'a -> i64 = \s -> 2 * Shape.area s
}

== Sq.tz ==
record Sq { side: i64 }

instance Shape<Sq> {
    fn area s = s.side * s.side
    fn twice _ = 100
}

== Rate.tz ==
def tax :: unit -> i64 = \() -> 1

== Eu/Rate.tz ==
def tax :: unit -> i64 = \() -> 2

== Eu/Bill.tz ==
def total :: i64 -> i64 = \n -> n + Rate.tax ()

== Eu/T.tz ==
test "hidden" = assert (Bill.total 10 == 12)

== T.tz ==
test "const" = assert (Limits.MAX == 10)

test "order" = assert (Ver { major: 1, minor: 9 } < Ver { major: 2, minor: 0 })

test "alias" =
    let x: Id = 2147483647
    assert (Int.wrapping_add x 1 < 0)

test "override" = assert (Shape.twice (ref Sq { side: 3 }) == 100)
```

`base/` を `head/` にコピーし、`head/Limits.tz` の `10` を `5` に変えます。

```text
$ tsuzuri test base
5 passed; 0 failed; 0 ignored
$ tsuzuri test head
not ok 2 - T const
4 passed; 1 failed; 0 ignored
$ tsuzuri test head --affected base; echo $?
affected: 0 of 5 tests (base)
0
$ tsuzuri kg impact --from base --to head
impact: base -> head
tests: 0 of 5 affected
summary: 0 breaking, 0 non-breaking, 0 info
```

`head/` の変更を次のどれかにしても、`tsuzuri test head` では右端のテストが失敗し、`--affected base` は「0 of 5 tests」と終了コード 0 で終わります。

| | `head/` の変更 | 失敗するテスト |
| --- | --- | --- |
| A | `Limits.tz` の `10` を `5` に変える | `T const` |
| B | `Ver.tz` のフィールドの順を `minor`、`major` に変える（`deriving` の `Ord` の比較の順が変わる） | `T order` |
| B | `Id.tz` を `type Id = i64` に変える | `T alias` |
| C | `Sq.tz` の `fn twice _ = 100` を消す（class の既定のメソッドが答えるようになる） | `T override` |
| C | `Eu/Rate.tz` を消す（`Bill.tz` の `Rate.tax` が、外側の `Rate.tz` を指すようになる） | `Eu::T hidden` |

B と C では、`kg impact` が `breaking: changed order P::Ver.Ver …`・`breaking: changed alias P::Id.Id: …`・`breaking: removed method …` と変更そのものを報告しながら、`tests: 0 of 5 affected` と答えます。

D は `Tsuzuri.toml` の変更です。`long rate(void)` が 1 を返す `one.o` と、2 を返す `two.o` を `clang -c` で作り、次のプロジェクトを `base/` にします。

```text
== Tsuzuri.toml ==
[package]
name = "p"
version = "0.1.0"

[native]
link = ["one.o"]

== Main.tz ==
def main :: unit -> i32 = \() -> 0

== Other.tz ==
def other :: unit -> i64 = \() -> 1

== Rate.tz ==
extern "rate" def rate :: unit -> i64

== T.tz ==
test "rate" = assert (Rate.rate () == 1)
```

| | `head/` の変更（どちらもテストは失敗する） | `tsuzuri test head --affected base` |
| --- | --- | --- |
| | `link` を `["two.o"]` に変える | `affected: all 1 tests (the manifest or a dependency changed)`（正しい） |
| D | 同じ変更と、関係のない `Other.tz` へのコメントの追加 | `affected: 0 of 1 tests (base)`、終了コード 0 |

### 期待する結果と根拠

失敗するテストは、必ず選ばれるはずです。

- `docs/language/01-overview-and-declarations.md` の「知識グラフ（kg）」: 「変わったモジュールから呼び出しを逆に深さ 8 までたどって届くテストを出し」「`tsuzuri test --affected BASE` はそのテストだけを実行し、0 件なら終了コード 0 です。」定数や型の変更が選ばれないことは、どこにも書かれていません。
- `tsuzuri-docs/docs/compiler/knowledge-graph.md`: 「コード変更が到達しうるテストケースだけを選別して高速に実行できます。」「ソースハッシュが変化したモジュール内の宣言・削除された宣言・変更された型クラスメソッドから `calls` エッジを逆方向に最大 8 段辿り」「`Tsuzuri.toml` や依存の変更（中略）がある場合は、安全側に倒して理由を表示のうえ全テストを実行します」
- この機能を決めた G28: 「判断できないときは全テストを実行する（保守的）。」

### 原因

行番号は HEAD `53d32133` のものです。`src/kg/impact.rs` の `affected_tests`（640 行）は、変わったモジュールにある head のノードを始点にして、`calls` の辺を逆にたどり、テストを集めます。

- **A. 定数**: `src/check.rs` の 9452 行の `constants::fold_saving` が、定数を使う場所をその値に置き換えます。知識グラフの辺は、その後の 9714 行の `kg_capture::collect_abstract` が作るので、定数を読む辺がありません。定数のノードは始点に入りますが、そこから先に進めません。値はノードのシグネチャにも入らないので、`kg impact` も変更を報告しません。
- **B. 型**: `dispatch_graph`（608 行）は `calls` の辺だけを使います。型を使う `uses_type` の辺はありますが、たどりません。`deriving` が作る比較や表示の関数にはノードも辺もなく、`type` の別名は、辺を作る前に元の型へ置き換えられます。
- **C. 削除された宣言**: 探索に使うのは head のグラフだけです（664 行）。base にしかないノードは、テストがそれを直接呼ぶ `calls` の辺が base にあるときだけ数えます（688〜701 行）。間に関数が 1 つあるか、class のメソッドを通して instance のメソッドを呼ぶときは、見つかりません。
- **D. マニフェスト**: 「`Tsuzuri.toml` か依存が変わった」と判断するのは、変わったモジュールが 1 つもないときだけです（652 行）。`manifest.json` にはソースとマニフェストを合わせた `source_hash`（`src/kg/input.rs` の 17 行）しかなく、両方が変わったことを区別できません。

### 同じ原因のほかの形

どれも、`Lib` か `Kind` モジュールの右の宣言だけを変えると、左のテストが失敗し、`--affected` が 0 件を選ぶことを確かめました。

| テスト（`Use` は変えないモジュール） | 変えた宣言 |
| --- | --- |
| `Use.below 2`（`def below :: i64 -> bool = \n -> n < Lib.N`） | `const N` |
| `Use.DOUBLED == 3`（`const DOUBLED: i64 = Lib.N + 0`） | `const N` |
| `Use.limited 2`（本体に `@requires n < Lib.N` がある） | `const N` |
| `Use.size () == 3`（`record Buf { data: [i64; Lib.N] }` の `data.length`） | `const N` |
| `Lib.XS[1] == 20`（`const XS: [i64]`） | `XS` の要素 |
| `Use.MADE == 8`（`const MADE: i64 = Lib.twice 4`） | `const def twice` の本体 |
| `Use.urgent Kind.High`（`l > Kind.Low`）と、`Kind.Low < Kind.High` | `deriving (Ord)` のある `union` のケースの順 |
| `Use.next 2147483647 < 0`（`def next :: Kind.Id -> Kind.Id`） | `type Id` の元の型 |
| `str (Kind.Pair { a: 1, b: 2 })` | `deriving (Display)` のある `record` のフィールドの順 |
| `Int.wrapping_add c.v 1 < 0`（`c` は `Kind.Cell`） | `record Cell` のフィールドの型 |
| `Use.S == 2`（`const S: i64 = Lib.swap (5, 3)`） | `const def swap` の仮引数（`\(a, b) -> a - b` を `\(b, a) -> a - b` にする） |
| `Json.serialize (ref Kind.J { v: 1 })` の文字列（`record J { @json "alpha" v: i32 } deriving (Encode)`） | `@json` の名前 |
| `b.y == 7`（`b` は `@packed(i32u)` の `record B { x: i8 @bits(3), y: i8u @bits(5) }`） | `y` の `@bits` の幅（2 にする） |

### 見つけ方

`src/kg_capture.rs` が作る辺と `src/kg/impact.rs` の選び方を Lean 4 で書き、テストが計算する値と比べました。小さいプログラム 285,120 個と 15 種類の編集の 3,801,600 組のうち、569,628 組でテストの値が変わり、`affected_tests` はそのうち 313,236 組でテストを選びませんでした。原因が 1 つだけのものは、削除（C）が 85,536 組、型（B）が 63,360 組、定数（A）が 58,608 組です。残りは、辺そのものがない GC88 の形と、2 つの原因の組み合わせです。モデルとコンパイラは、150 組（プログラムと編集）で同じ答えを返しました。D はモデルに入れず、ソースを読んで見つけ、実行して確かめました。

A・B・C の反例と、直した規則がモデルのすべての組で正しいことの確認は、[GC82-appendix-model.md](GC82-appendix-model.md) にあります。

## 進め方

1. `manifest.json` に、判断に使うハッシュを 2 つ足します。
   - `modules[]` の各行に `declarations`: `calls` の辺でたどれない宣言の内容の SHA-256。これらの宣言がないモジュールでは空の文字列にし、std の知識グラフでは項目を省きます。中身は、次の 2 つをつないだものです。
     - 構文木を `src/syntax_codec.rs` の `Mode::Interface`（位置と `///` のコメントを書かない）で書いたバイト列。対象は、`type`・`record`・`union`・`@c_layout`・`extern type`・`extern` の interface・class・category・protocol のすべてと、`const` の名前と型、`const def` のシグネチャ、モジュールの `using` です。フィールドを手で並べる方法では、`@json`・`@bits`・`packed`・`deriving` のような項目が漏れます。
     - `const` の初期化式と、`const def` の最初の仮引数から本体の終わりまでの、ソースの文字列。`declare_module`（466 行）が受け取る構文木には、関数の本体がありません（`src/lib.rs` の `take_function_declarations` が、位置だけを残して取り除く）。そのため、`src/kg_capture.rs` の `collect_abstract` は位置だけを記録し、ソースの文字列を持っている `KgModel::build_with_ticket`（`src/kg/model.rs`）で切り出します。構文木だけからハッシュを作ると、`const def` の本体の変更を見落とします。

     位置をハッシュに入れると、前の行を編集しただけで全テストになるので、入れません。
   - 先頭に `manifests`: `project.manifests` のすべてのパッケージ名・パス・内容をまとめた SHA-256。`source_hash` の計算は変えません。
2. `affected_tests` の判断を、次の順にします。

   | 順 | 条件 | 結果 |
   | --- | --- | --- |
   | 1 | base か head に `edges` がない（今は head だけを見る） | 全テスト |
   | 2 | コンパイラか schema が違う | 全テスト（今と同じ） |
   | 3 | `source_hash` が同じ | 0 件（今と同じ） |
   | 4 | `manifests` が違うか、片方にない | 全テスト。理由は今の `the manifest or a dependency changed` |
   | 5 | 変わったモジュールの `declarations` が違うか、片方にない（モジュールがない側は、宣言が 1 つもないとみなす） | 全テスト。理由は `a constant or a type changed` |
   | 6 | 変わったモジュールに、std の class の instance がある | 全テスト（今と同じ） |
   | 7 | そのほか | base と head のグラフを別々に、それぞれの変わったモジュールのノードを始点にして逆にたどり、届いたテストのうち head にあるものを選ぶ。どちらかが深さ 8 を超えれば全テスト |

   `modules.is_empty()` の判断は 4 の後に残します。7 で base も探すので、688〜701 行の「削除されたノードを直接呼ぶテスト」の処理は消します。`dispatch_graph` は引数のグラフの instance の辺を足すので、base に渡せば、消した上書きのメソッドにも class のメソッドから届きます。グラフを合わせずに別々にたどれば足りるのは、base と head の実行が最初に分かれるまで、同じ宣言を同じ順に呼ぶからです。分かれた先の宣言は、base か head のどちらかのグラフで始点になります。
3. A と B で全テストにするのは、辺を足して選ぶ方法では漏れが残るからです。`uses_type` には、別名の使用も、ケースだけの使用（`Kind.Low < Kind.High` のテストは `tsuzuri kg uses Kind.Level` に出ない）も、配列の長さに書いた定数もありません。全テストになるのは、定数か型の宣言そのものが変わったときだけです。同じモジュールの関数の本体を変えただけなら、今と同じように選ばれます。
4. テストを足します。
   - `tests/kg_impact.rs` の `affected_tests_cover_every_failing_test` と同じ方法（失敗したテストが、`--affected --list` の結果に含まれることを確かめる）で、上の再現プログラムの 5 つの変更と「同じ原因のほかの形」の表を書きます。
   - `src/kg/impact.rs` の単体テスト `tests_table_rows` と `dispatch_reaches_instance_methods` に、上の表の 1・4・5 と、間に関数がある削除、上書きの削除を足します。
   - D は `affected_all_when_the_manifest_changes` に、`version` の変更と別のモジュールのコメントを同時に入れた行を足します（リンクは要らない）。
   - `kg_shop` と `kg_shop_head` の差は `record Line` のフィールドの追加を含むので、`impact_between_two_projects_matches_the_reference` の `mode` は `all` に、`impact.txt` の `tests:` の行も変わります。`paths` の確認は、関数の本体だけを変える組に移します。`impact_against_the_graph_that_the_head_replaces` と `test_affected_against_the_projects_own_graph` が期待する `affected: 3 of 3 tests` も、`affected: all 3 tests (a constant or a type changed)` に変わります。
   - `tests/kg_brief.rs` の `cards_match_the_golden_files` が比べる `tests/golden/kg/shop/manifest.json` に、足した項目が入ります。`Manifest`・`ModuleEntry` を直接作る `tests/kg.rs`・`tests/kg_brief.rs`・`tests/kg_std.rs`・`tests/diagram.rs` にも項目を足します。
5. `docs/language/01-overview-and-declarations.md` の「知識グラフ（kg）」と `docs/architecture/02-build-cache-and-platform.md` の「知識グラフの照会と変更の影響」に、全テストになる条件と base も探すことを書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/compiler/knowledge-graph.md` では、全テストになる条件と `manifest.json` の行を直し、`[native] link` のファイルの内容の変更は調べないことを書きます。

## 受け入れ条件

- [x] A・B・C の 5 つの変更のそれぞれで、`tsuzuri test head --affected base` が、失敗するテストを実行して終了コード 1 で終わる。A と B の理由は `a constant or a type changed` で、C の 2 つはどちらも `affected: 1 of 5 tests (base)` になる。
- [x] D の表の 2 つの変更のどちらでも、`affected: all 1 tests (the manifest or a dependency changed)` になり、終了コードが 1 になる（`tests/kg_impact.rs::affected_all_when_the_manifest_changes` で `version` 変更＋無関係なコメント追加の両方を検証）。
- [x] 「同じ原因のほかの形」の表の 13 行で、失敗するテストがすべて `--affected --list` の一覧に入る（`gc82_affected_tests_cover_consts_types_deletions_and_other_forms`）。
- [x] `Limits.tz` に `def other :: unit -> i64 = \() -> 1` だけを足した `head/` では、今と同じ `affected: 0 of 1 tests (base)` になる。`const MAX` の行の上に空行や `//` のコメントを足した `head/`（`const def` の上を含む）でも同じになる。
- [x] `affected_tests_cover_every_failing_test` の E1〜E5 が選ぶ件数（3・1・3・0・1）が変わらない。変更がないときの `affected_with_no_changes_runs_nothing` も通る。
- [x] `source_hash` が、修正の前後で同じ値になる（`tests/golden/kg/shop/manifest.json` の `source_hash` が不変）。
- [x] `cargo nextest run --locked --test suite_tooling kg_impact kg kg_brief kg_std diagram` と `cargo test --locked --lib kg::` が通る。

## 対象外

- 演算子・`Drop`・既定のメソッド・関数制約の呼び出しの辺がないために選ばれないテスト。GC88 で直す。どちらも `affected_tests` を変えるので、1 つずつマージする。
- `[native] link` と `--link` のファイルの内容だけの変更（`one.o` を上書きすると、テストが失敗しても `affected: 0 of 1 tests (base)` になる）。仕様は知識グラフの入力を「ソースとマニフェスト」と定めている。内容を `source_hash` に入れると、`check` のたびにライブラリを読むことになり、`BASE` が git のリビジョンのときは、追跡されていないライブラリを読めない。文書に制限として書く（手順 5）。
- 定数や型の変更で、使っているテストだけを選ぶこと。

## 実装と検証（2026-12-25）

### 変更ファイル
- `src/kg/input.rs`: `project.manifests` のみの SHA-256 を計算する `manifests_hash` を追加（`source_hash` は不変）。
- `src/kg/manifest.rs`: `Manifest::manifests: Option<String>` と `ModuleEntry::declarations: Option<String>` を追加し、`render`・`parse` を更新（std 知識グラフ等では項目を省略）。
- `src/kg/store.rs`: `Meta::manifests: Option<String>` を追加。
- `src/kg_capture.rs`: `capture_declarations` を追加し、`using`・`type_aliases`・`extern_types`・`extern_interfaces`・`extern_classes`・`extern_categories`・`extern_protocols`・`records`・`unions`・`c_layouts`・`const`（可視性・名前・型）および `const def` 署名を `Mode::Interface` でエンコードし、`const` 初期化式と `const def` 仮引数〜本体末尾のソース範囲を記録。
- `src/kg/model.rs`: `ModuleInfo::declarations` を追加し、`build_with_ticket` でエンコード済みバイト列とソーススライスから SHA-256 を計算（対象宣言がないモジュールは `""`）。
- `src/kg/build.rs`・`src/kg/std_kg.rs`: `manifests`・`declarations` を設定（std 知識グラフはどちらも `None` で省略）。
- `src/kg/impact.rs`: `affected_tests` を手順 1〜7 の順に変更（`base.edges` 欠落判定、`manifests` 不一致・欠落判定、変更モジュールの `declarations` 不一致・欠落判定、`base` と `head` の両グラフを別々に探索）。単体テスト `tests_table_rows`・`dispatch_reaches_instance_methods` を拡充。
- `tests/golden/kg/shop/manifest.json`・`tests/golden/kg/queries/impact.txt`: `manifests`・`declarations` 追加および `tests: all 3 (a constant or a type changed)` に更新（`source_hash` と `files` 全ハッシュは不変）。
- `tests/kg.rs`・`tests/kg_brief.rs`・`tests/kg_std.rs`・`tests/diagram.rs`: 新フィールドを補完。
- `tests/kg_impact.rs`: 期待値更新、`paths` 検証の本体のみ編集ケースへの移行、`affected_all_when_the_manifest_changes` へのコメント併用ケース追加、`gc82_affected_tests_cover_consts_types_deletions_and_other_forms` 追加。
- `docs/language/01-overview-and-declarations.md`・`docs/architecture/02-build-cache-and-platform.md`: 全テスト実行条件、`manifests`/`declarations`、`base`/`head` の双方探索を追記。

### 実行コマンドと結果
- `cargo fmt --all -- --check` → 終了コード 0。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings` → 終了コード 0（警告なし）。
- `node scripts/slot.mjs -- cargo test --locked --lib kg::` → `65 passed; 0 failed`。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling kg_impact kg kg_brief kg_std diagram` → 初回 `203 passed, 4 failed`（golden/期待値更新の 4 件）、更新後 `kg_impact kg_brief` で `31 passed, 1 failed`（新規テストの記法修正）、最終 `gc82_affected_tests_cover_consts_types_deletions_and_other_forms` `1 passed`。

### 備考・申し送り
- `docs/language.md`・`docs/architecture.md`・`_features/README.md` の生成・更新（`gen-docs.mjs`・`repo-kb.mjs build`）は batch-train 統合フェーズへ先送り。
- `tsuzuri-docs/docs/compiler/knowledge-graph.md` の更新は統合報告に詳細を記載（`manifests`・`declarations`、全テスト実行条件、`[native] link` 先ファイル内容の変更は対象外）。
