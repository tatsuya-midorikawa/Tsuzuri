# PB52: E30 の範囲の規則のもとで、縮小解析が「root の宣言名を書く依存パッケージの本文は root に届きうる」として扱う規則（`Summary::reaching`、PB27 の Phase 3）を見直す（root と依存パッケージが同じ型の名前を宣言するだけで、依存パッケージの要約が使われない）

| 項目 | 内容 |
| --- | --- |
| ID | PB52 |
| 分類 | ビルド速度（依存パッケージを持つ project の `check`・`build`・`run`・`test` と言語サーバーの縮小解析。E30 の結果として要らなくなった保守的な判定） |
| 優先度 | P2（root が `Pair`・`Point`・`Error` のような、依存パッケージの型・ケース・モジュールと同じ名前を宣言するだけで、依存パッケージの要約が使われず、毎回全体を解析する。起票時の計測で、`check` が約 2.4〜2.9 倍） |
| 規模 | M（Phase 1 は確認とテスト、Phase 2 は `src/package_summary.rs` の判定の削除か縮小と、`benchmarks/run-packages.mjs` の変種 1 つ） |
| 依存 | [PW05](_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 後続 | [E35](../_features/E35-dependency-orphan-rule-when-packaging.md), [PW09](PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [PB27](_completed/PB27-dependency-summary-for-kg-and-resident.md)（Phase 3: `Summary::reaching`）, [PB29](_completed/PB29-dependency-summary-for-language-server-and-generic-graph-rows.md)（Phase 2: `Summary::reaching_names` と知識グラフ）, [PB20](_completed/PB20-dependency-package-analysis-and-object-cache.md)（依存パッケージの要約）, [E30](../_features/_completed/E30-package-series-isolation-and-scoped-deps.md)（パッケージの範囲の規則）, [E33](../_features/E33-isolate-packages-whose-source-namespaces-collide.md)（`package_summary::applies`） |
| 親 | [PW09](PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 2 の 1 番目のコミット） |
| 状態 | todo |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン） |
| 承認 | 不要（出力を変えない内部最適化。`check` の診断、生成 IR、知識グラフは完全解析と同じにする）。縮小解析の健全性の根拠を変えるので、PR の前に独立したレビューを受ける |
| 改善する劣位 | PB27 の Phase 3 の規則は、依存パッケージの本文が root の宣言名を書いていれば、root のコードに届きうるとみなす。関数の外の本文（型・ケース・定数・instance の宣言）が書いていれば計画を作らず、全体を解析する。E30 の前は、裸の型・ケースの名前がすべてのモジュールから解決され、依存パッケージが root のモジュールを名指せたので、この規則が要った。E30 の後は、依存パッケージは自分のモジュール、直接の `[dependencies]`、`std` しか名指せないので、名前の一致は偶然である |
| 主な影響ファイル | `src/package_summary.rs`, `src/lib.rs`, `tests/package_summary.rs`, `benchmarks/run-packages.mjs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/02-build-cache-and-platform.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-packages.mjs` の `check`・`check-no-kg`・`build-o0`（既存のワークロードと、root が依存パッケージの型の名前を宣言する新しいワークロード） |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 2 の 1 番目のコミットにする（`PB52` → `E35` → `E36` → `E37` → `E33` → `E34`）。`_features/README.md`・`_perfs/README.md`・`docs/benchmarks.md` の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- **最初に読む**: [PB27](_completed/PB27-dependency-summary-for-kg-and-resident.md) の D2・D6 と Phase 3 の実装の記録、[PB29](_completed/PB29-dependency-summary-for-language-server-and-generic-graph-rows.md) の Phase 2、`src/package_summary.rs` の先頭の文書（縮小解析が完全解析と同じになる理由）。
- Phase 1 で、依存パッケージの本文が root の宣言に名前で届く経路が E30 の後に残っていないことを確かめます。残っていなければ Phase 2 で名前による判定を外し、残っていればその種類だけに絞ります。

## 現状と計測

### 仕組み

- `RootNames`（`src/package_summary.rs`）は、root の名前（モジュールの名前の最後の区切り、型、クラス、型の別名、ケース、アクティブパターン、builder の別名、小文字で始まらない関数名）を集めます。`RootNames::spelled` は、そのうち依存パッケージの本文の単語にあるものを返します（root の instance が、ほかのパッケージも名指せるクラスと型の組なら `None`。この条件は名前でなく dispatch の経路の判定です）。
- `Summary::reaching` は、除ける関数の外の本文（`remainder`: 型・ケース・定数・instance・ヘッダー）がその名前を書けば `None`（計画を作らない。全体を解析する）を返し、そうでなければ、その名前を書く関数と、その関数を名前で参照できる関数を残します（PB27 の Phase 3）。`Summary::reaching_names` は、同じ集合を知識グラフに渡します（PB29 の Phase 2。記録の行で置き換えない `reaching_nodes`）。`Plan::reaches_root` が真なら、知識グラフを書く `check` は完全解析を使います。
- E30 は、`Names::module_path_with`・`namespace_path`・`imported`・`check_module`・`choose`・`builder_in_sight` を参照元のパッケージの範囲に絞りました。依存パッケージは root に依存できない（root を名指すマニフェストは循環になる）ので、依存パッケージの本文の名前は root の宣言に解決されません。
- E30 が書き直したテスト `package_summary::a_graph_with_a_dependency_that_reaches_the_root_uses_reduced_analysis` は、依存パッケージの関数 `near` が、root の instance を通る dispatch で root のコードに届く形です。`near` は root が呼ぶので、`reaching` が `near` を残さなくても残ります。このテストは `reaching` が壊れても失敗しません（E30 の記録）。

### 計測（2026-12-17、macOS Arm64）

`benchmarks/build/generate.mjs` の `moduleSource` で、100 モジュールの `sdk` と、その 3 モジュールを使う `app` を作った（`benchmarks/run-packages.mjs` と同じ形で、モジュールの数だけを減らした）。生成されるモジュールは、どれも `private record Pair` と `private union Shape = Dot | Span | Empty` を宣言する。`app` の本体のリテラルを変えながら `check app --no-kg` を 3 回実行し、`TSUZURI_TIME_PASSES=1` の 2 回目と 3 回目を記録した。

| コンパイラ | `app` の宣言 | 2・3 回目の経路 | 2・3 回目の total |
| --- | --- | --- | --- |
| `main` の release（`target/perf/PW05-base/tsuzuri`） | 足さない | `summary-plan`（縮小解析） | 46.3 ms・53.7 ms |
| 同上 | `record Pair { a: i64u, b: i64u }` | `summary-plan` の後に全体の `parse`・`check` | 128.0 ms・129.1 ms |
| Wave 5 の E31 の dev ビルド | 足さない | `summary-plan`（縮小解析） | 62.1 ms・54.9 ms |
| 同上 | `record Pair { a: i64u, b: i64u }` | `summary-plan` の後に全体の `parse`・`check` | 153.6 ms・160.0 ms |

- `Pair` の宣言で、`sdk` の `remainder`（`private record Pair`）が root の名前を書くことになり、`reaching` が `None` を返して計画が作られません。`main`（E30 より前）では、この判定は要ります。Wave 5 の後は、Phase 1 の確認が通れば要りません。
- 関数の本文だけが root の名前を書く場合は、計画は作られ、その関数と、それを名前で参照できる関数が残ります（残る関数が増え、知識グラフを書く `check` は完全解析になる。コードを読んで確かめた）。

## 変えてはいけない意味

1. 縮小解析の結果（`check` の診断、`build`・`run`・`test` の生成 IR、知識グラフ）を、完全解析と同じにする（PB20・PB27・PB29 の保証）。
2. dispatch の経路の判定（`RootNames::owns`。root の instance）と、メンバー関数制約の判定（`globals`）は残す。これらは名前の一致ではなく、型と instance の経路の判定である。
3. 総称宣言と特殊化の扱い（PB29 の Phase 2 の `S_dep`）。
4. `SUMMARY_FORMAT` と要約の符号は、記録する内容を変えるときだけ変える。

## 仕様

| Phase | 内容 |
| --- | --- |
| Phase 1 | 依存パッケージの本文が、名前で root の宣言に届く経路が E30 の後に残っていないことを確かめる。確かめる経路: モジュールのパス、`using`、裸の型・ケース・クラス・アクティブパターン・builder の別名、構文が呼ぶ演算子と大文字で始まる builder の操作、メンバー関数制約（`#name`）、型の別名の展開。経路ごとに、依存パッケージが root の名前を書くと解決されない（`E1002`・`E1004` など）ことのテストを足し、結果をこのチケットに書く |
| Phase 2 | Phase 1 で経路が残っていなければ、名前による判定を外す（`RootNames::spelled` が名前を返さず、`reaching`・`reaching_names` が空で、`Plan::reaches_root` が偽）。残っていれば、残った種類の名前だけを `RootNames` に集める。`benchmarks/run-packages.mjs` に、root が依存パッケージの型の名前を宣言するワークロードを足し、前後を測る |

## 計測手順

1. 着手時のコンパイラで、`node benchmarks/run-packages.mjs target/release/tsuzuri --out target/perf/PB52-before` を取る（9 サンプル）。新しいワークロードは、Phase 2 で足したスクリプトを、着手時のコンパイラでも実行する。
2. Phase 2 の後に、同じ計測機で `target/perf/PB52-after` を取り、`node benchmarks/metrics.mjs report target/perf/PB52-after --baseline target/perf/PB52-before` の表をこのチケットに添える。
3. 新しいワークロードの 2 回目以降の `check` が、`summary-plan` だけで終わる（全体の `parse` がない）ことを `TSUZURI_TIME_PASSES` で確かめる。

## テスト計画

- Phase 1 の経路ごとのテスト（`tests/packages.rs` か `tests/package_summary.rs`）。
- `src/package_summary.rs` の単体テスト: 依存パッケージの関数の本文が root の型の名前を書き、ほかから名指されない場合に、計画がその関数を除くこと。依存パッケージの `remainder` が root の型の名前を書く場合に、計画が作られること。どちらも、今の規則では失敗する（修正を戻すと失敗する）。
- `a_graph_with_a_dependency_that_reaches_the_root_uses_reduced_analysis` に、`reaching` の有無で結果が変わる検査を足すか、Phase 2 の後の規則を確かめる形に書き直す。
- 縮小解析と完全解析の知識グラフが同じであること（PB29 のテスト）と、`run-packages.mjs` が各実行で診断の同一を確かめること。

## 受け入れ条件

- [ ] Phase 1 の結果（経路ごとの確認とテスト）が、このチケットに書いてある。
- [ ] 新しいワークロードの `check`・`check-no-kg`・`build-o0` が縮小解析を使い、9 サンプルの中央値が、root の名前の重ならないワークロードの 1.1 倍以内になる。
- [ ] 既存のワークロードの変種が、`PB52-before` より 2% を超えて遅くならない。
- [ ] 縮小解析の診断・IR・知識グラフが完全解析と同じであることを確かめる既存のテストが通る。
- [ ] `docs/language/01-overview-and-declarations.md` の縮小解析の段落（root の宣言名を書く関数を残す規則）と、`docs/architecture/02-build-cache-and-platform.md` の「root へ到達しないこと」の項目、`docs/benchmarks.md` が新しい規則と結果を書いている。

## 落とし穴

- 言語サーバー（`analyze_inputs_for_editor_cached`）と常駐プロセス（`watch`・`serve`）も同じ計画を使う。PB29 の Phase 3・4 のテストを通す。
- `package_summary::applies` は、系列のセグメントを持つパッケージのあるグラフで縮小解析を使わない（E30）。計測とテストには、セグメントのないグラフを使う（[E33](../_features/E33-isolate-packages-whose-source-namespaces-collide.md) はトレイン 2 の後で、セグメントを付けるグラフを増やす）。
- 要約の記録（`words`・`globals`）は変えなくても、計画の結果が変わる。キャッシュの古い要約を使っても結果が完全解析と同じであることを確かめ、必要なら `SUMMARY_FORMAT` を上げる。

## 対象外

- 要約の鍵に入る root の interface のハッシュ（`root_world`）の見直し。E30 の後は、root の interface の変更も依存パッケージの本文の意味を変えないが、要約に記録する数（`Counter`）との関係を確かめる必要があり、Phase 1 の結果を見て別のチケットにする。
- dispatch の経路の判定（`owns`）とメンバー関数制約（`globals`）の見直し。

## 決定事項

- **D1**（委任で決定。既定案）: Phase 1 で名前の経路が残っていなければ、`RootNames` の名前による判定を外す。残っていれば、その種類の名前だけを集める。理由: E30 の範囲の規則が、この判定の前提（名前の解決がパッケージをまたぐこと）をなくした。判定を残すと、よくある名前の一致だけで、要約が使われない。
- **D2**（委任で決定。既定案）: 新しいワークロードは、`benchmarks/build/generate.mjs` が生成するモジュールが宣言する名前（`Pair`）を root が宣言する形にする。既存のワークロードの名前と記録は変えない。
