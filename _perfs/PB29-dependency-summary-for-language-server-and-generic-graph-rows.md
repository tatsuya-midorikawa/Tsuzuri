# PB29: 依存パッケージの要約（PB20・PB27）の残りの適用範囲（言語サーバー、総称宣言を持つ依存パッケージの知識グラフ、常駐プロセスの縮小解析の snapshot、知識グラフの書き出しの固定費）

| 項目 | 内容 |
| --- | --- |
| ID | PB29 |
| 分類 | ビルド速度（依存パッケージを持つ project の `check` と言語サーバーのうち、PB27 が完全解析のまま残した経路と、縮小解析の後に残る知識グラフの固定費） |
| 優先度 | P3 |
| 規模 | L（Phase 1 は知識グラフの書き出しの固定費、Phase 2 は総称宣言を持つ依存パッケージの知識グラフ、Phase 3 は言語サーバー、Phase 4 は常駐プロセスの縮小解析の snapshot。互いに独立） |
| 依存 | [PB27](_completed/PB27-dependency-summary-for-kg-and-resident.md), [PB20](_completed/PB20-dependency-package-analysis-and-object-cache.md), [G27](../_features/_completed/G27-build-time-kb.md), [PB11](_completed/PB11-resident-incremental-frontend.md) |
| 後続 | – |
| 関連 | [PB08](_completed/PB08-lsp-refresh-cost.md), [PB28](_completed/PB28-dependency-body-skipping-in-builds.md) |
| 状態 | todo |
| 起票 | 2026-12-04（PB27 の実装中に範囲を確認した。PB27 は、知識グラフを書く `check` の縮小解析、常駐プロセスでの縮小解析、名前の重なりの細分化、エラーのある実行を実装した） |
| 承認 | Phase 1・2・4 は不要（出力を変えない内部最適化）。Phase 3 は PB27 の D1（言語サーバーが依存パッケージの参照されない関数の検査を省く。2026-12-04 に利用者が承認）の範囲で、補完・参照の検索・ワークスペースのシンボルを変えない形に限る |
| 改善する劣位 | PB27 の後も次が残る。① 知識グラフを書く `check` は、縮小解析が成立しても、グラフの全ファイルの書き出し（`kg-publish`）と brief カードの作成（`kg-brief`）を毎回行う。500 モジュールの依存パッケージの計測では、この 2 つが縮小解析後の時間の大半を占め、PB27 の Phase 1 の受け入れ条件（`check-no-kg` の 1.5 倍以内）に届かなかった。② 依存パッケージが総称型・総称 instance・既定メソッドを持つ class・総称の builder の演算・演算子・active pattern を宣言している project、root が依存パッケージの総称関数を名前で参照する project、依存パッケージの本文が root の宣言名を書いていてその関数を残す project（PB27 の Phase 3。残した関数の行は root の本体に従う）は、知識グラフを書く `check` が完全解析のままである。③ 言語サーバーは完全解析のままである。④ 常駐プロセスの縮小解析は、PB11 の増分検査が答えられない編集のたびに、縮小したプログラムの全体を検査し直す |
| 主な影響ファイル | `src/kg/write.rs`, `src/kg/build.rs`, `src/kg/brief.rs`, `src/kg/dependency.rs`, `src/kg/facts.rs`, `src/package_summary.rs`, `src/lib.rs`, `src/lsp.rs`, `src/semantic.rs`, `src/check_incremental.rs`, `tests/package_summary.rs`, `tests/kg.rs`, `benchmarks/run-packages.mjs`, `benchmarks/run-lsp.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-packages.mjs` の `check`（知識グラフあり）の `kg-publish`・`kg-brief` と total、言語サーバーの `didChange` から診断までの時間（`benchmarks/run-lsp.mjs` に依存パッケージを持つ project を足す）、`serve` 経由の `check` の再実行 |

## 現状（PB27 の実装時に確認）

- 計測値は [PB27 の「実装と検証」](_completed/PB27-dependency-summary-for-kg-and-resident.md#実装と検証2026-12-04) にある。
- `kg::write::publish` は、グラフの全ファイルを staging ディレクトリへ書いてから rename で差し替える（G27 の原子性の契約）。変わらないファイルも毎回書く。500 モジュールの依存パッケージでは 1,767 ファイルである。
- `kg::build::checked_files` は、併合したファイルから `KgData` を作り直して、全モジュール・全 node の brief カードを作る。依存パッケージのカードは、root からの呼び出しの辺を載せるので、root の編集で変わりうる。
- `kg::dependency` は、依存パッケージのソースの行が root の本体に依存しないことを、総称宣言に root が届かないことで保証している。総称関数の行（効果・箇所・特殊化の数）は、具体化の集合が呼び出し側で決まるので、記録した行をそのまま使えない。具体化の前の集計（`kg::facts::Collected`）を具体化ごとに保存し、縮小解析の具体化と併合すれば、行を作り直せる。同じ node の複数の具体化で効果の根拠が並ぶとき、今の実装は関数の番号の小さいほうを採るので、併合には番号によらない順序が要る（出力を変えるなら D-60 の改訂として諮る）。
- 言語サーバーは `SemanticIndex` を補完（`Module.` の後のメンバーの一覧）、ワークスペースのシンボル、参照の検索、名前の変更に使う。関数を除くと、その定義と、本体の中の参照が索引から消える。開いているファイルが root パッケージだけのときも、補完とワークスペースのシンボルは除いた関数の定義を、参照の検索は除いた本体の中の参照を要する。
- PB11 の snapshot は全関数を持つ解析のもので、縮小解析はそれを読まず、置き換えない。縮小解析の snapshot を持つには、増分検査が答えたときの「プログラム全体の計数」（`package_summary::Counter`）の上限が要る。増分検査は編集した関数の分しか数えない。

## 仕様

| Phase | 内容 |
| --- | --- |
| Phase 1 | 知識グラフの書き出しで、前のグラフと digest が一致するファイルを、書き直さずに前のディレクトリから引き継ぐ（同じファイルシステムのハードリンク。できない環境は今のとおり書く）。原子性（古いグラフ・グラフなし・新しいグラフのどれかだけが見える）と、ファイルの内容は変えない。brief カードは、依存パッケージのモジュールと node のうち、行と隣接する辺が前のグラフと同じものを作り直さない |
| Phase 2 | 総称関数・総称型・総称 instance を持つ依存パッケージでも、知識グラフを書く `check` で縮小解析を使う。依存パッケージの側だけから届く具体化の集計を保存し、縮小解析の具体化と併合する |
| Phase 3 | 言語サーバーで、依存パッケージの参照されない関数の検査を省く。完全解析が作った意味索引のうち依存パッケージのソースの部分（定義、参照、semantic token、スコープ）を保持し、縮小解析の索引と併合して、補完・ワークスペースのシンボル・参照の検索・名前の変更の結果を変えない。依存パッケージのファイルを開いているときは完全解析にする |
| Phase 4 | 常駐プロセスが縮小解析の snapshot を持ち、PB11 の増分検査を縮小したプログラムに使う。snapshot の key に計画（除いた関数の集合）を含め、増分検査が答えたときの計数の上限を、snapshot を作ったときの計数と編集した関数の大きさから求める |

## 進め方

1. Phase ごとに、上の「計測対象」を変更前に `target/perf/PB29-before/` へ記録する。
2. Phase 1: `publish` が前のディレクトリを退避する前に、前の `manifest.json` の digest と新しいファイルの digest を比べる。引き継ぐファイルは staging へハードリンクし、失敗したら書く。読み手が古いディレクトリを開いている間の扱い（Windows）を `tests/kg.rs` と `windows.yml` で確かめる。
3. Phase 2: 具体化の同一性（総称関数と型引数の組）を `polymorph` の key から取り出し、`kg::facts` の集計を具体化ごとに分ける。併合の順序が関数の番号に依らないことを、root の関数の順序を入れ替えた fixture で確かめる。
4. Phase 3: `tests/` の言語サーバーの検査に、依存パッケージを持つ project で、縮小の有無で補完・参照・シンボル・診断の応答が一致する検査を足してから実装する。
5. Phase 4: 増分検査が実行するパスと実行しないパスを列挙し、計数ごとに上限の式を決めてから実装する。上限を示せない計数が残る場合は実装しない。

## 受け入れ条件

- [ ] Phase 1: `benchmarks/run-packages.mjs` の `check`（知識グラフあり）が、`check-no-kg` の 1.5 倍以内になる（PB27 の Phase 1 から引き継いだ条件）。
- [ ] 各 Phase で、診断・警告・終了コード・知識グラフのファイル・言語サーバーの応答が、縮小解析の有無で一致する。
- [ ] PB20 の停止条件 S1〜S3 を保つ。

## 対象外

- build・run・test の依存パッケージの本体検査の省略（[PB28](_completed/PB28-dependency-body-skipping-in-builds.md)）。
