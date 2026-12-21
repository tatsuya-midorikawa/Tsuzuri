# E38: `tsuzuri api-diff` と `tsuzuri doc` が、コンパイラを動かしているマシンのターゲットの宣言だけを読み、`--target` も受け付けない（ほかのターゲットだけの宣言（`@cfg(os = "windows")`、`[sources]` の `windows` のディレクトリ）の破壊的な変更を「変更なし」・終了コード 0 と報告する）

| 項目 | 内容 |
| --- | --- |
| ID | E38 |
| 分類 | 機能の追補（`api-diff`・`doc` のターゲット。公開の前の互換性の検査が、ほかのターゲットの公開 API を見落とす。E31・E32 の残り） |
| 優先度 | P2（言語仕様が公開の前に勧める `api-diff` が、ほかのターゲットだけの公開 API の破壊的な変更を、何も示さずに「変更なし」と報告する。macOS で検査したパッケージを、Windows の利用者が壊れた状態で受け取る） |
| 規模 | M（2 つのコマンドの `--target`、`api-diff` のすべてのターゲットの比較と出力、読み込みの関数のターゲットの引数、テスト、文書） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([GA37](GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md)) |
| 後続 | [GA36](GA36-watch-runs-twice-for-a-manifest-project-given-by-a-relative-path.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E31](_completed/E31-manifest-target-sources-and-check-target.md)（`[sources]` と `check`・`audit` の `--target`）, [E32](_completed/E32-cfg-conditional-compilation-attribute.md)（`@cfg`。`api-diff` と `doc` は project のターゲットで宣言を除く）, [G19](_completed/G19-editions-compatibility.md)（`api-diff`）, [GA37](GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md)（同じ読み込みの関数を変える）, [GA42](GA42-tool-outputs-show-instance-segments-of-coexisting-series.md)（`tsuzuri doc` のファイル名） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 1 の 3 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-18（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン。トレインの統合のレビューの指摘） |
| 承認 | 不要（`api-diff` が見落としていた破壊的な変更を報告し、2 つのコマンドに `--target` を足す。ソースがターゲットで変わらないパッケージの出力は変えない）。`api-diff` の既定をすべてのターゲットの比較にするのは D1 |
| 影響 | `[sources]` のターゲットのキーか `@cfg` を使うパッケージ（`Project::cache_target` が `Some`）の `api-diff`（`--effective` を含む）と `doc`。`.tzlib` の入力も同じ |
| 主な影響ファイル | `src/main.rs`, `src/driver/project.rs`, `src/api_diff.rs`, `tests/api_diff.rs`, `docs/language/01-overview-and-declarations.md`, `README.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-18）。トレイン 1 の 3 番目のコミットにする（`GA41` → `GA37` → `E38` → `GA36` → `GA39` → `GA40` → `GA38` → `GA43` → `GA42`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- 勧める形（D1）: `api-diff` は、既定で、パッケージのソースを変えうるすべてのターゲットの公開 API を比べ、`--target` で 1 つに絞れる。`doc` は `--target` を受け付ける。

## 現状

- 再現（2026-12-18、macOS Arm64、Wave 5 のトレインの release のビルド `tsuzuri-train-release`）: パッケージ `plat` 1.0.0 の 2 つの版。`Tsuzuri.toml` に `[sources] windows = ["Windows"]`。

```text
v1/Api.tz              @cfg(os = "windows")
                       export def win_only :: i64 -> i64 = \x -> x
                       def common :: i64 -> i64 = \x -> x + 1
v1/Windows/Native.tz   def handle :: i64 -> i64 = \h -> h
v2/Api.tz              win_only の結果の型を string にした（ほかは v1 と同じ）
v2/Windows/Native.tz   def handle :: i64 -> i64 -> i64 = \h flags -> h + flags
```

| 実行 | 結果 |
| --- | --- |
| `tsuzuri api-diff v1 v2` | `summary: 0 breaking, 0 non-breaking`、終了コード 0 |
| `tsuzuri api-diff v1 v2 --effective` | 同じ |
| `tsuzuri api-diff v1 v2 --json` | `{"type":"summary","breaking":0,"non_breaking":0,"omitted":0,"old_version":"1.0.0","new_version":"1.0.0","compatible_versions":true}`、終了コード 0 |
| `tsuzuri api-diff v1 v2 --target x86_64-pc-windows-msvc` | `E2000`（`usage: tsuzuri api-diff old new [--effective] [--json]; …`）、終了コード 2 |
| 比べるための v3（`common` の結果の型だけを `string` にした）との `api-diff v1 v3` | `breaking: changed def Plat::Api.common: …`、`summary: 1 breaking, 0 non-breaking` と、版を上げることを勧める `note`、終了コード 1 |
| `tsuzuri doc v2 -o out` | `Api.md` と `index.md` だけで、`win_only` と `Plat::Windows::Native` はない |
| `tsuzuri doc … -o out --target x86_64-pc-windows-msvc` | `E2000`（`--output requires build or doc; --target and --emit require a supported build/test action`）、終了コード 2 |

- 原因: `api-diff` は `Project::load_for_api_with_parallelism`（`--effective` は `load_for_docs_with_parallelism`）で 2 つの版を読み、どちらも `TargetProfile::host()` で読みます（`src/driver/project.rs`）。`[sources]` のほかのターゲットのディレクトリのソースは読み込みが外し（E31）、`@cfg` の宣言は `api_diff.rs` が project のターゲットで除きます（E32）。`doc` は `cli` の読み込み（`load_for_target`）を通りますが、`--target` を引数の検査が拒否するので、ターゲットはいつもこのマシンです。
- 文書（Wave 5 のトレインの言語仕様 `docs/language/01-overview-and-declarations.md`）: `doc`・`api-diff` のターゲットがコンパイラを動かしているマシンであることは、3 か所に書いてあります。E31 の「ターゲット別のソース（`[sources]`）」の節（`` `doc`・`api-diff`・言語サーバーなど、`--target` を持たないコマンドのターゲットも、コンパイラを動かしているマシンです。 ``）と、E32 の「宣言ごとのターゲットの条件（`@cfg`）」の節の 2 か所（ターゲットの決まり方と、ターゲットの宣言だけを見るコマンドの一覧）です。「公開 API の差分（api-diff）」の節はターゲットについて何も書いておらず、その結果（ほかのターゲットの宣言やディレクトリの変更を報告せず、終了コード 0 で終わること）は、どの章にも書いてありません。公開の前に `api-diff` で確かめることを勧める `publish` の段落にもありません。Wave 5 のトレインは、この結果を書く 1 文を、E31 のコミットで「公開 API の差分（api-diff）」の節に足します（トレインの統合のレビューの対応）。このチケットは、その文を新しい動作の説明に置き換えます。

## 修正方針

1. `api-diff` と `doc` に `--target <native|wasm32|wasm64|TRIPLE>` を足す（`check`・`audit` と同じ値と診断。未知のターゲットは `E2000`（`unknown_target`））。`load_for_api_with_parallelism`・`load_for_docs_with_parallelism` にターゲットの引数を足す。
2. `api-diff` の既定（`--target` なし）は、パッケージのソースを変えうるすべてのターゲットを比べる（D1）。
   - 2 つの版のどちらかの `Project::cache_target` が `Some`（`[sources]` のターゲットのキーか語の `cfg` がある）ときだけ、サポートするターゲットのプロファイル（`TargetProfile`）ごとに公開 API を求め、選ばれるソースと残る宣言が同じプロファイルは 1 つにまとめて比べる。どちらも `None` なら、今のとおり 1 回だけ比べる（出力は 1 byte も変えない）。
   - 変更の行は、すべてのプロファイルで同じ変更なら今の形のまま、一部のプロファイルだけの変更ならプロファイルを付ける（例: `breaking: changed def Plat::Api.win_only [windows]: …`。JSON は `"targets": [...]`）。どれかのプロファイルで破壊的なら終了コード 1。
   - `--effective` は、まとめた後のプロファイルごとに型検査する（ソースがターゲットで変わらないパッケージは今のとおり 1 回）。
3. `doc` は `--target` のターゲットの宣言の文書を書く。既定はこのマシンのまま（D2）。
4. 文書: 「公開 API の差分（api-diff）」の節の、トレインが足した制限の文を、既定ですべてのターゲットを比べることと `--target` の説明に置き換える。`[sources]` と `@cfg` の節の「`doc`・`api-diff` もそのマシン」の 3 か所を新しい動作に、`publish` の段落の勧めを、ほかのターゲットも比べることに合わせる。`README.md` のコマンド書式、`--help`、Tsuzuri-Reference（`docs/compiler/cli.md`・`docs/modules/packages.md`）も合わせる（`node scripts/check-cli-docs.mjs`）。

## 変えてはいけない意味

- ソースがターゲットで変わらないパッケージの `api-diff`（`--effective` を含む）と `doc` の出力と終了コード。
- 変更の分類（破壊的・非破壊的）の規則（G19）。
- `--target` を書いた `api-diff` が、そのターゲットだけを今の規則で比べること。

## テスト計画

- `tests/api_diff.rs`: 「現状」の v1・v2 で、既定の `api-diff` が `win_only` と `handle` の変更を `[windows]` 付きの破壊的な変更として報告して終了コード 1、`--target x86_64-pc-windows-msvc` で同じ 2 つを付けずに報告、`--target aarch64-apple-darwin` で `0 breaking`、`--json` に `"targets"` があること。v1・v3 の出力が今と同じであること。ソースがターゲットで変わらないパッケージの既存のテストの期待値を変えないこと。
- `doc --target x86_64-pc-windows-msvc` の出力に `win_only` と `Plat::Windows::Native` のページがあり、既定の出力は今と同じであること。
- 未知のターゲットが `E2000`（`unknown_target`）になること。

## 受け入れ条件

- [x] 「現状」の v1・v2 の既定の `api-diff` が、ほかのターゲットだけの 2 つの破壊的な変更を報告し、終了コード 1 を返す。
- [x] `api-diff` と `doc` が `--target` を受け付ける。
- [x] ソースがターゲットで変わらないパッケージの出力が変わらない。
- [x] 言語仕様・`README.md`・`--help`・Tsuzuri-Reference が新しい動作を書いている（`check-cli-docs.mjs` が通る）。（注: 本章ソース `docs/language/01-overview-and-declarations.md`・`README.md`・`--help` を更新済み。`docs/language.md` の再合成と `check-cli-docs.mjs`・`Tsuzuri-Reference` の同期は統合時に実施）

## 落とし穴

- プロファイルの数（サポートするターゲット。ネイティブの OS とアーキテクチャの組と `wasm32`・`wasm64`）だけ読み込むと、`--effective` の時間が増える。選ばれるソースと残る宣言で同じプロファイルをまとめ、ソースがターゲットで変わらないパッケージでは 1 回にする。
- [GA37](GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md) が、同じ読み込みの関数の選び方を変える。GA37 の後に着手する（弱い依存）。
- `doc` の出力先の検査（`protect_documentation`）は、`--target` でも今のとおり働く。

## 対象外

- すべてのターゲットの宣言を 1 つの文書にまとめる `doc`（ターゲットの注記付きの文書）。D2 の別案。
- `publish` が `api-diff` を自動で走らせること。

## 決定事項

- **D1**（委任で決定。既定案）: `api-diff` は、既定でソースを変えうるすべてのターゲットを比べ、`--target` で 1 つに絞れるようにする。`--target` だけを足す形は採らない。理由: `api-diff` は公開の前の互換性の検査で、公開したパッケージはどのターゲットの利用者も使う。`--target` だけでは、ターゲットごとに実行することを利用者が覚えている必要があり、忘れたときの結果は今と同じ「変更なし」になる。すべてのターゲットの比較の費用は、ソースがターゲットで変わるパッケージだけにかかり、同じ API のプロファイルはまとめる。
- **D2**（委任で決定。既定案）: `doc` は `--target` で 1 つのターゲットの文書を書き、既定はこのマシンのままにする。理由: 文書は読む人のターゲットのものが要り、すべてのターゲットを 1 つにまとめる形は、宣言ごとのターゲットの注記の設計が要る。別案: すべてのターゲットの宣言を、ターゲットの注記を付けて 1 つの文書にする。

## 実装と検証

- `crates/tsuzuri-diagnostics/src/target.rs`: `TargetProfile::from_target` を `pub const fn` に変更し、`TargetProfile::ALL`（7 プロファイル、正準順）と `TargetProfile::from_cache_key` を追加。
- `src/driver/project.rs`: `Project::load_for_api_for_target` と `Project::load_for_docs_for_target` を追加（既存の `load_for_api_with_parallelism`・`load_for_docs_with_parallelism` はホストプロファイルへ委譲）。
- `src/api_diff.rs`: `Change::targets`（全プロファイル共通／単一ターゲットでは空で従来どおりのバイト列）、`target_labels`（`[windows]`・`[macos]`・`[linux]`・`[unix]`・`[wasm]` または `cache_key` へ畳み込み）、`target_signature`（選択されたソースと `@cfg` 後の除外宣言によるグループ化キー）、`merge_reports` を追加。JSON は一部プロファイルのみの変更に `"targets"` を付与。
- `src/main.rs`: `doc` と `api-diff` で `--target <native|wasm32|wasm64|TRIPLE>`（未知は `E2000` `unknown_target`、終了コード 2）を受理。`api-diff` の `--target` 省略時は、どちらかの `cache_target` が `Some` のときのみ `TargetProfile::ALL` を走査して同一署名をまとめて計算・統合する（どちらも `None` なら従来の 1 回比較で出力不変）。`--help` を更新。
- テスト: `tests/api_diff.rs` に `api_diff_and_doc_handle_target_conditional_sources_and_cfg` を追加し、`the_command_rejects_bad_usage_inputs_and_sources` の usage 文字列を更新。
- 文書: `README.md`、`docs/language/01-overview-and-declarations.md`（`doc`、`api-diff`、`publish`、`[sources]`、`@cfg`）を更新。
- 検証: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked -p tsuzuri-diagnostics`、`cargo nextest run --locked --test suite_tooling -E 'test(/^api_diff::/)'` 通過（58/58）。
