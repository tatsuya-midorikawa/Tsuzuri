# GC88: 演算子・タプルの比較・`Drop`・class の既定のメソッド・関数制約・`dyn` を通る呼び出しの辺が知識グラフになく、`kg callers`・`kg tests-for` が 0 件と答え、`test --affected` が失敗するテストを選ばない

| 項目 | 内容 |
| --- | --- |
| ID | GC88 |
| 分類 | 不具合（ツールの誤った答え。呼び出しの関係の漏れ） |
| 優先度 | P2（利用者の instance・既定のメソッド・関数制約を使うコードで、呼ばれている関数に「呼び出し元なし」「テストなし」と答える。コンパイルされるプログラムは誤らない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | G26・G28・PB29・A14 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索と、コンパイラとの比較で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書が約束する辺とテストを足す修正。演算子の呼び出しを `calls` に出さない G26 の D7 は変えない） |
| 影響 | `tsuzuri kg callers`・`callees`・`path`・`tests-for`・`impact`、`tsuzuri test --affected`、MCP の同じツール。最適化レベルとターゲットには関係しない |
| 主な影響ファイル | `src/kg_capture.rs`（`function_edges`・`target_of`・`declare_module`・`tested_by_edges`）, `src/recursion.rs`（`collect_references`）, `src/kg/facts.rs`（`dependency_reachable`・`collect`）, `src/kg/model.rs`, `src/kg/impact.rs`（`affected_tests`）, `tests/kg.rs`, `tests/kg_impact.rs`, `tests/kg_query.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム: ディレクトリ `base/` に次のファイルを置きます（`== ... ==` の行はファイル名）。

```text
== Tsuzuri.toml ==
[package]
name = "p"
version = "0.1.0"

== Main.tz ==
def main :: unit -> i32 = \() -> 0

== Calc.tz ==
def plus :: i64 -> i64 -> i64 = \a b -> a + b

def same :: i64 -> i64 -> bool = \a b -> a == b

def bye :: i64 -> unit = \n -> assert (n == 1)

def double :: i64 -> i64 = \n -> n * 2

== Side.tz ==
def sides :: i64 -> i64 = \n -> n * 4

== Money.tz ==
record Money { n: i64 }

instance Add<Money> { fn add a b = Money { n: Calc.plus a.n b.n } }

instance Eq<Money> {
    fn eq a b = Calc.same a.n b.n
    fn ne a b = not (Calc.same a.n b.n)
}

instance Drop<Money> { fn drop _m = Calc.bye 1 }

== Shape.tt ==
class Shape<'a> {
    def edge :: ref 'a -> i64
    def twice :: ref 'a -> i64 = \s -> Calc.double (Shape.edge s)
}

== Sq.tz ==
record Sq { side: i64 }

instance Shape<Sq> { fn edge s = Side.sides s.side }

def make :: unit -> dyn Shape = \() -> Dyn.of (Sq { side: 3 })

== Point.tz ==
record Point { x: i64 }

def size :: Point -> i64 = \p -> p.x

== Next.tz ==
def next :: 'T -> i64
    @'T : #size = \v -> 'T.size v + 1

== T.tz ==
test "operator" =
    let m = Money { n: 1 } + Money { n: 2 }
    assert (m.n == 3)

test "tuple" = assert ((Money { n: 1 }, 5) == (Money { n: 1 }, 5))

test "maybe" = assert (Some (Money { n: 1 }) == Some (Money { n: 1 }))

test "default" = assert (Shape.twice (ref Sq { side: 3 }) == 24)

test "member" = assert (Next.next (Point { x: 3 }) == 4)

test "dyn" =
    let d = Sq.make ()
    assert (Shape.edge d == 12)
```

- 実際の結果: `base/` を `head/` にコピーし、1 行だけ変えて `tsuzuri test head`（失敗するテスト）と `tsuzuri test head --affected base` を実行した結果と、`tsuzuri kg tests-for ID --path base`・`tsuzuri kg callers ID --depth 8 --path base` の結果です。太字が誤りです。

| 変えた関数 | 失敗するテスト | `--affected` | `kg tests-for` | `kg callers` |
| --- | --- | --- | --- | --- |
| `Calc.plus`（`a - b`） | `operator` | **0 of 6** | `operator` | `Add<Money>.add` |
| `Calc.same`（`a != b`） | `tuple`・`maybe` | **0 of 6** | **0 件** | `Eq<Money>.eq`・`ne` |
| `Calc.bye`（`n == 2`） | `operator`・`tuple`・`maybe` | **0 of 6** | **0 件** | `Drop<Money>.drop` |
| `Calc.double`（`n * 3`） | `default` | **0 of 6** | `default` | **0 件** |
| `Side.sides`（`n * 5`） | `default`・`dyn` | **`dyn` だけ** | **`default` だけ** | `Shape<Sq>.edge` |
| `Point.size`（`p.x * 2`） | `member` | **0 of 6** | `member` | **0 件** |

`0 of 6` のときは、どのテストも実行せずに終了コード 0 で終わります。`kg callees Next.next` と `kg callees Shape.twice` も 0 件です。

- 期待する結果と根拠: 失敗するテストが `--affected` と `kg tests-for` に出て、`kg callers` に、本体で呼んでいる宣言が出るはずです。
  - `tsuzuri-docs/docs/compiler/knowledge-graph-format.md`: `calls` は「関数・メソッド・テスト・`$entry`」から呼び出し先への「直接の関数呼び出しまたは関数値の参照」、`tested_by` は「テストから呼び出し深さ 8 段以内で到達する被テスト関係（1 テスト最大 200 件）」。同じ文書の「解析範囲の既知の制限」に、上の形はありません。
  - `docs/language/01-overview-and-declarations.md` の「モジュール関数の制約」は、`'T.distance` の呼び出しについて「コンパイル時に `Point.distance` が静的に直接呼び出されます」と書いています。
  - `tsuzuri-docs/docs/compiler/knowledge-graph.md`: 「コード変更が到達しうるテストケースだけを選別して高速に実行できます。」

- 原因（行番号は HEAD `53d32133` のもの）: 3 つの処理が、別々の呼び出しを見落とします。
  1. **`calls`**（`src/kg_capture.rs` の `function_edges`、1178 行）: 関数制約の呼び出し `'T.size` は `TypedExprKind::TypeFunction` ですが、`target_of`（1160〜1174 行）と `function_edges` の `match` に、その場合がありません。class の既定のメソッドの本体は、特殊化の前は class に 1 つだけある関数（名前は `$instance.default.…`）です。instance の側では、instance に定義が書かれていないので 1006〜1012 行の `continue` で飛ばされ、class のメソッドのノードにも `function` がありません。1184〜1190 行は `function` を持つノードだけを走査するので、既定のメソッドの本体は一度も走査されません。
  2. **`tested_by`**（同じファイルの `tested_by_edges`、1464 行）: 特殊化の前の参照（`recursion::collect_references`）をたどります。演算子については、`Classes::recursion_targets`（`src/polymorph/classes.rs` の 5796 行）が、オペランド自身の型の instance だけを足します。タプルや `Maybe` の中の型の `Eq`、`Drop`、`dyn` の値の後ろのメソッドは、特殊化するまで決まらないので入りません。
  3. **`test --affected`**（`src/kg/impact.rs` の `affected_tests`、640 行）: `calls` を逆にたどります。std の class の instance は `calls` の辺なしに呼ばれる（G26 の D7）ので、`std_instance_in`（590 行）が「変わったモジュールに std の class の instance があれば全テスト」としています。instance のモジュールが変わらず、instance が呼ぶ関数だけが変わったときは、探索が `Add<Money>.add` まで届いて、そこで止まります。

  特殊化した後の情報はすでにあります。`same` を、`Debug.print` を呼ぶ関数に変えると、同じ知識グラフの `facts/T.jsonl` は、`test:P::T.tuple` の効果 `debug` の経路を `["instance:Eq<P::Money.Money>.eq", "P::Same.same", "Debug.print"]` と正しく書きます（`same` を `Same.tz` に移した場合）。

- 同じ原因のほかの形: 演算子とその class を通して、instance が呼ぶ関数だけを変えたときは、次の形も `--affected` で選ばれません（それぞれ実行して確かめました）。`-m`（`Neg`）、`str m`（`Display`）、`Array.sort`・`Array.contains`・`Test.equal`、`Ord<'a>` のあるジェネリック関数の `a < b`、利用者の型を持つ `record` の `deriving (Eq)` の比較です。`$"{m}"` は `Display.display` への `calls` があるので選ばれます。
- 見つけ方: `src/kg_capture.rs` の辺と `src/kg/impact.rs` の選び方を Lean 4 で書き、テストが計算する値と比べました。値が変わる 569,628 組（プログラムと編集）のうち、関数制約だけが原因で選ばれないものが 30,096 組、既定のメソッドだけが 29,700 組、std の class の instance だけが 12,672 組ありました。GC82 と同じモデルで、縮めたものがその付録にあります。`tested_by` の漏れはモデルに入れず、失敗するテストと `kg tests-for` の結果を比べて見つけました。

## 進め方

1. `calls` に、ソースに書かれた呼び出しを足します（`src/kg_capture.rs` の `function_edges`）。
   - `TypeFunction`: `recursion::collect_references`（`src/recursion.rs` の 59〜86 行）と同じ規則で、呼び出し先を求めます。受け手が型変数なら、そのモジュールから見える同じ名前のメンバー関数のすべて、具体的な型なら決まった 1 つです。規則を 1 つの関数に取り出して共有し、`target_of` は呼び出し先の列を返すように変えます。1 つの呼び出しから、候補の数だけ辺ができます。
   - 既定のメソッド: class のメソッドのノードに、既定の本体の関数の番号（`Classes::default_function`、`src/polymorph/classes.rs` の 766 行）を新しいフィールドで持たせ、`function_edges` だけがそれを走査します。既存の `function` に入れると、`facts` の行や所有権の事象も増えるので、入れません。`Shape.edge` への辺から instance のメソッドへは、`dispatch_graph`（`src/kg/impact.rs` の 608 行）が今のとおり延ばします。
   - 演算子・比較・`str`・`Drop` は、G26 の D7 のとおり `calls` に出しません。
2. `tested_by` を、特殊化した後のモジュールから作ります。`src/kg/facts.rs` の `dependency_reachable`（131 行）は、呼び出し・クロージャ・`Drop`・`Dyn.of` の vtable をすでにたどっています。「1 つの関数から次に進む関数の列」を求める部分を取り出し、テストごとの幅優先探索（深さ 8、200 件までは今と同じ）に使います。
   - 辺は、`facts::collect` と同じ方法で元の宣言に帰属させます。リフトされたラムダ（`$lambda`・`$once`）は親と同じ深さに数えます。既定のメソッドの複製（`$instance.default.…`）は class のメソッドに帰属させるので、`kg tests-for Shape.twice` も答えられます。
   - ジェネリック関数は、テストが実際に使う型の分だけたどります。今は、`Ord<'a>` のある関数を呼ぶテストが、`Ord` のすべての instance に届くとみなされます。型 `V` だけで `Array.sort` を呼ぶテストが、別の型 `U` の `Ord` からしか呼ばれない関数の `kg tests-for` にも出ます。この余分な行は消えます。
   - 依存パッケージの事実を再利用する経路（PB29 の `dep_seed_nodes`）でも、再利用しないときと同じ辺になることを確かめます。
3. `affected_tests` で、逆向きの探索が、プロジェクトにない class（`data.node(class)` がない）の instance のメソッドに届いたら、全テストにします。理由は `an instance of a std class reaches the change` です。class の判定は `std_instance_in` と共有します。`Eq` や `Add` の instance が呼ぶ補助の関数を変えると、いつも全テストになります。`tested_by` の辺を足して選ぶ方法は、200 件の上限で切れたことがグラフから分からないので使いません。
4. テストを足します。`tests/kg.rs` に、上のプログラムの `calls` と `tested_by` の行（`tested_by_depth_and_cap` の結果は変わらない）、`tests/kg_impact.rs` の `affected_tests_cover_every_failing_test` と同じ方法で、上の表の 6 つの変更を書きます。`tests/kg_query.rs` には `callers`・`callees`・`tests-for` の出力を書きます。
5. `tsuzuri-docs/docs/compiler/knowledge-graph-format.md` の「解析範囲の既知の制限」に、`calls` が演算子・比較・`str`・`Drop` の呼び出しを含まないことと、`dyn` の呼び出しの終点が class のメソッドであることを書きます。`knowledge-graph.md` の全テストになる条件に、手順 3 の条件を足します。`docs/architecture/02-build-cache-and-platform.md` の「知識グラフ（G26、D-60）」の `tested_by` の説明も直し、`node scripts/gen-docs.mjs` を実行します。

## 受け入れ条件

- [x] 表の 6 つの変更のそれぞれで、失敗するテストがすべて `tsuzuri test head --affected base --list` の一覧に入る。`Calc.tz` の 4 つは `affected: all 6 tests (an instance of a std class reaches the change)`、`Side.sides` は `affected: 2 of 6 tests (base)`、`Point.size` は `affected: 1 of 6 tests (base)` になる。
- [x] `tsuzuri kg tests-for` が、表の 6 つの関数のそれぞれで「失敗するテスト」の列のテストをすべて答える。`Calc.double` と `Shape.twice` は `default` と `dyn` を答える（`Dyn.of` は、呼ばれないメソッドも含めて vtable のすべてのメソッドに届くとみなす）。残りの 5 つの関数は、列と同じテストだけを答える。
- [x] `kg callers Calc.double` が `P::Shape.Shape.twice` を、`kg callers Point.size` が `P::Next.next` を答える。`kg callees Shape.twice` は `P::Calc.double` と `P::Shape.Shape.edge` を、`kg callees Next.next` は `P::Point.size` を答える。
- [x] `Point` のほかに `def size` を持つ `record` のモジュールを足すと、`kg callees Next.next` は両方の `size` を答え、`kg tests-for` は、テストが使う `Point.size` にだけ `member` を答える。
- [x] 知識グラフを作っても作らなくても、生成される LLVM IR と診断が同じである（`analysis_with_capture_keeps_the_ir_identical`、`ownership_sink_does_not_change_diagnostics`）。
- [x] `cargo nextest run --locked --test suite_tooling kg` と `cargo test --locked --lib kg` が通る。

## 対象外

- 定数・型の変更と、宣言の削除。GC82 で直す。`affected_tests` を両方で変えるので、1 つずつマージする。
- 演算子の呼び出しを `calls` に出すこと（G26 の D7 の拡張点）。
- `effects` が `dyn` とクロージャの先を追わないこと。文書に書かれた制限である。

## 実装と検証（2026-12-26）

- `calls`（`src/recursion.rs`, `src/kg_capture.rs`）: `recursion::type_function_targets` を共有関数として抽出し、`target_of` が呼び出し先の列を返すように変更して `TypedExprKind::TypeFunction` を `calls` に反映。`CapturedNode::default_function`（`facts`・所有権事象には入れない）と `Capture::default_function_ids` を追加し、class の既定のメソッド本体も `function_edges` で走査する。演算子・比較・`str`・`Drop` は G26 D7 のとおり `calls` に出さない。
- `tested_by`（`src/kg/facts.rs`, `src/kg/model.rs`）: 宣言視点の `kg_capture::tested_by_edges` を廃止し、`dependency_reachable` の後続展開を `Reachability::outgoing` へ共有化したうえで、特殊化後の `CheckedModule` から 0-1 幅優先探索（深さ 8・1 テスト 200 件・`$lambda` / `$once` は親と同じ深さ・既定メソッドは `default_function_ids` 経由で class のメソッドへ帰属）で生成する。
- `affected_tests`（`src/kg/impact.rs`）: `instance_classes`・`is_std_instance` を `std_instance_in` と `std_instance_methods` で共有し、逆向きの探索がプロジェクト外の class の instance のメソッドに届いた場合に `an instance of a std class reaches the change` 理由で全テストを選択する。
- テスト: `tests/kg.rs`（`gc88_calls_and_tested_by_cover_implicit_paths_and_keep_member_precision`）、`tests/kg_impact.rs`（`gc88_affected_tests_cover_std_instances_defaults_and_type_functions`）、`tests/kg_query.rs`（`gc88_queries_report_callers_callees_and_tests_for`）を追加。
- 検証:
  - `cargo fmt --all -- --check`: 成功
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功
  - `cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_tooling kg`: 146 passed / 147（新規 `gc88_affected_tests_cover_std_instances_defaults_and_type_functions` の `numbers()` 二重減算を修正して 1 passed / 1、計 147 passed）
  - `cargo test --locked --lib kg`: 65 passed, 0 failed
- 文書: `docs/architecture/02-build-cache-and-platform.md` を更新（`docs/architecture.md` の再生成は統合時に実施）。統合時に `tsuzuri-docs` の `docs/compiler/knowledge-graph-format.md` と `docs/compiler/knowledge-graph.md` の更新が必要。
- 変更ファイル: `docs/architecture/02-build-cache-and-platform.md`, `src/kg/facts.rs`, `src/kg/impact.rs`, `src/kg/model.rs`, `src/kg_capture.rs`, `src/recursion.rs`, `tests/kg.rs`, `tests/kg_impact.rs`, `tests/kg_query.rs`, `_features/_completed/GC88-kg-missing-implicit-call-edges.md`。
