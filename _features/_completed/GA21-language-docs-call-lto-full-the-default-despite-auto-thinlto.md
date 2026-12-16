# GA21: `docs/language.md` の PB15 の説明が `--lto full` を既定と書き、system clang の構成で 192 KiB 以上の IR を自動で thin にする現在の動作（PB43）と食い違う

| 項目 | 内容 |
| --- | --- |
| ID | GA21 |
| 分類 | 文書（既定の記述の食い違い） |
| 優先度 | P3（文書だけの食い違いで、ビルドの結果は変わらない。読み手が `--lto` の既定と、PB15 の統合が効く範囲と、ThinLTO のキャッシュの置き場所を取り違える） |
| 規模 | S（章の原稿 2 ファイルの 4 か所、`README.md` の 1 行、Tsuzuri-Reference の 2 ページ（options.md の 1 行と、cli.md のビルドキャッシュの表の 1 行の修正と行の追加）。コードは変えない） |
| 依存 | [PB43](../../_perfs/_completed/PB43-embedded-ir-runtime-reachability-pruning-and-auto-thinlto-release.md) |
| 後続 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 関連 | [PB15](../../_perfs/_completed/PB15-deduplicate-identical-generated-functions.md)（同一生成関数の統合）, [PB37](../../_perfs/_completed/PB37-default-fast-backend-bundle-and-adaptive-thinlto-buckets.md)（ThinLTO のバケット）, [PB49](../../_perfs/_completed/PB49-dominant-codegen-unit-deterministic-split.md)（ThinLTO のユニットの分け方だけを扱う。LTO の既定と自動 ThinLTO の条件は変えない）, [PB50](../../_perfs/_completed/PB50-finer-thinlto-partitions-for-edit-rebuilds.md)・[PB51](../../_perfs/_completed/PB51-whole-build-cache-evict-scans-metadata-on-every-store.md)（後の Wave で Reference の同じキャッシュの表を直す）, [GA22](GA22-reference-not-synced-with-ks03-ks06-renames.md)（Reference の同期。Reference の PR の順序）, [GA20](GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md)（同じ Wave 0 の文書の修正。`README.md` も直す） |
| 親 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に `README.md` と Reference のキャッシュの表を範囲に加えた（D1・D5） |
| 承認 | 不要（文書を HEAD の動作に合わせる。既定の LTO モード、統合の条件、同梱ツールチェーンの扱いは変えない） |
| 改善する劣位 | 性能の劣位ではない。言語仕様と `README.md` の CLI の表は `--lto` の既定を `full` とだけ書き、PB43 の自動 ThinLTO を書いていない。設計文書は同梱ランチャーも自動 ThinLTO の対象と書くが、HEAD は同梱ツールチェーンの Clang では自動で選ばない。Tsuzuri-Reference のビルドキャッシュの表は、ThinLTO の bitcode の unit（`units/`）と `thinlto/` を書いていない |
| 手本にする既存実装 | Tsuzuri-Reference の `docs/compiler/options.md:43`（`--lto` の既定の書き方）と、コンパイラの `--help` の `--lto` の説明（`default: adaptive thin on large -O2/-O3 builds where supported, else full`） |
| 主な影響ファイル | `docs/language/01-overview-and-declarations.md`, `docs/architecture/02-build-cache-and-platform.md`, `README.md`（ほかに Tsuzuri-Reference の docs/compiler/options.md と docs/compiler/cli.md） |
| 計測対象 | –（性能に影響しない） |

## 現状

起票時の調査（2026-12-14、HEAD `81f331fe`。動作はコードの読みで確かめた）。範囲を加えたときの調査は 2026-12-15、HEAD `c4c1db8e`（コードと文書は `81f331fe` と同じ）、Tsuzuri-Reference の HEAD `a9928cc`。

### HEAD の動作

- `--lto` を指定しないと、`BuildOptions::lto` は `LtoMode::Full`（`#[default]`。`src/driver.rs:905-908`）、`lto_explicit` は `false` になる（`src/main.rs:2049-2050` の `lto.unwrap_or_default()`）。
- 自動 ThinLTO（PB43）は、ビルドの後段（`src/driver.rs:5517-5535`）で、`effective_lto` だけを `Thin` にする。条件は次のすべてである。
  - `--lto` を指定していない、`-g` でない、`-O2` か `-O3` である。
  - 出力が native の実行ファイルか wasm32 の `--emit wasm`（スタック検査なし）である（`units::thinlto_eligible`、`src/driver/units.rs:144-155`）。`--emit object` などのほかの出力は `full` のままである。
  - `Domain.run` を使うプログラム（`src/driver.rs:4277`）、fast バックエンド、`--trap-mode return`、`--freestanding`、wasm の threads のビルドでない。
  - 剪定後の IR（`pre_lto_ir_len`、`:5513-5515`）が `AUTO_THINLTO_MIN_BYTES`（192 KiB。`src/driver/units.rs:121`）以上である。
  - `is_llvm_clang_tool()`（`src/driver.rs:2265-2291`）が真である。
    - `TSUZURI_CLANG` が未設定で、配布物の `bin/tsuzuri-clang` を使う構成では偽になる（`resolve_tool` が `ToolSource::Bundled` を返す。`src/driver.rs:9168-9185`。VSIX の既定の構成）。
    - `TSUZURI_CLANG` の名前（拡張子を除く）が `clang`・`clang-<数字>`（Windows は `.exe` 付き）以外のときも偽になる。`TSUZURI_CLANG` で同梱ランチャー `tsuzuri-clang` を指定した場合もこれに当たる。
  - `linker_supports_thinlto` が真である。
- `linker_supports_thinlto`（`src/driver.rs:8916`）の同梱ランチャーの腕（`bundled_launcher(clang)`、`:8917`）は、自動 ThinLTO の判定では真にならない。唯一の呼び出し元 `:5535` は `is_llvm_clang_tool()`（`:5525`）が真のときだけ評価され、そのとき `TSUZURI_CLANG` は未設定（PATH の `clang`）か、名前が `clang`・`clang-<数字>` のもので、`tsuzuri-clang` にはならない。
- 同梱ツールチェーンを自動 ThinLTO から外した理由は、どこにも記録されていない。`is_llvm_clang_tool()` を足した PB43 のコミット `befcb10d` のメッセージ、そのコミットを入れたバッチトレイン 23 の PR `#312` の本文とレビュー、PB43・PB13・PB37 のチケットのどれにも書かれていない（コードのコメントもない）。
- PB15 の統合（`llvm::deduplicate_generated_functions`）は、emit の直後（`src/driver.rs:4644`）に、`merges_generated_functions`（`:4428-4431`。`-O0` でない、`-g` でない、`options.lto == LtoMode::Full`、`--emit header` と kernel でない）が真のとき行う。
  - この判定は、自動 ThinLTO の判定（`:5517`）より前にある。`options.lto` は `--lto` が未指定なら `Full` のままなので、**未指定のビルドが後で自動で `thin` になる場合も、統合はその前に済んでいる**。
  - 統合しないのは `--lto thin` を明示したときである。その場合は分割器が unit ごとに統合する（`docs/architecture/02-build-cache-and-platform.md:54`）。
  - `TSUZURI_CODEGEN_UNITS` の直接の節の経路（`src/driver.rs:4524-4549`）は `units::eligible` が `-O0` を要求する（`src/driver/units.rs:103`）ので `-O0` でだけ働き、`-O0` では PB15 の統合をしない（`src/driver.rs:4428`）。この経路について文書に足すことはない。
- `--lto thin` を明示すれば、同梱ツールチェーンでも ThinLTO（Distributed ThinLTO）でリンクする（`docs/language/01-overview-and-declarations.md:59`）。同梱ツールチェーンで使わないのは、自動の選択だけである。

### ThinLTO のキャッシュの置き場所

- ThinLTO（明示と自動）の `-flto=thin` の bitcode の unit は、`-O0` の unit と同じく `<cache>/units/` に置く（`compile_split_units` が `src/driver/units.rs:480` で `<cache>/units/` を開く。設計文書の `docs/architecture/02-build-cache-and-platform.md:20` も同じことを書く）。
- `<cache>/thinlto/` は次のものを持つ。
  - リンカーの ThinLTO のキャッシュ。lld には `--thinlto-cache-dir` と `cache_size_bytes=1073741824:prune_interval=10m` を、macOS の ld には `-cache_path_lto` を渡す（`src/driver.rs:8981-9021`）。
  - 同梱ツールチェーンの Distributed ThinLTO の `dt-*.o`。ルートのキャッシュの掃除で 1 GiB・未使用 30 日に剪定する（`src/cache.rs:1604-1609`・`:2421-2426`）。
  - PGO のビルドは `pgo-use-<SHA-256>`・`pgo-gen-<hash>` のサブディレクトリに分ける（`src/cache.rs:1589-1599`）。
- 同じキャッシュには `tools/`（ツールとコンパイラの識別、ThinLTO・`--emit bitcode` のターゲット属性のメモ。256 項目・16 MiB まで。`src/cache.rs:16-17`・`:379`・`:930`・`:1673`）と `inputs/`（入力ビルドキーから検証済みの成果物と警告を引くメモ。512 項目・32 MiB まで。`src/cache.rs:19-20`・`:1843`・`:1908`）もある。どちらも掃除は最大 10 分に 1 回である（`src/cache.rs:24`・`:268-277`）。

### 食い違う記述

| 場所（章の原稿） | 生成物の行 | 記述 | HEAD |
| --- | --- | --- | --- |
| `docs/language/01-overview-and-declarations.md:59` | `docs/language.md:59` | 「`--lto full\|thin`（既定 `full`、PB13・PB37）」 | `--lto` 未指定の `-O2`・`-O3` は、上の条件で自動で `thin` になる。言語仕様の章には PB43 の自動選択の記述がない |
| `docs/language/01-overview-and-declarations.md:72` | `docs/language.md:72` | PB15: 「`-g` がなく `--lto full`（既定）のビルドは…統合してから最適化します」 | 統合の条件は「`--lto thin` を明示しない」こと。自動で `thin` になるビルドも統合している |
| `docs/architecture/02-build-cache-and-platform.md:46` | `docs/architecture.md:333` | 同じく「`--lto full`（既定）のビルドは…統合します」 | 同上 |
| `docs/architecture/02-build-cache-and-platform.md:20` | `docs/architecture.md:307` | 自動 ThinLTO の対象（「対象プラットフォーム・リンカが ThinLTO 対応」）の例に「同梱ランチャー」を含める | 同梱ツールチェーンの Clang では `is_llvm_clang_tool()` が偽で、自動では選ばない |
| `README.md:1027` | – | CLI の表の `--lto full\|thin` の行「（`build` と `run`、既定: `full`。PB13・PR19・PB37）」 | 言語仕様の `:59` と同じ |
| Tsuzuri-Reference `docs/compiler/options.md:43` | – | 既定の列「`-O2`/`-O3` の大規模 IR（≥ 192 KiB）は自動 `thin`、ほかは `full`」、説明「ThinLTO 対応 Clang 利用時に自動で `thin` を選択」 | 既定は正しい。同梱ツールチェーン（VSIX）の Clang では常に `full` になることが書かれていない |
| Tsuzuri-Reference `docs/compiler/cli.md:526`（「ビルドキャッシュ機構」の表、`:521-529`） | – | `units/` の行の対象が「`-O0` で `TSUZURI_CODEGEN_UNITS=auto\|split` 指定時」と macOS の debug map だけ。表に `thinlto/`・`tools/`・`inputs/` の行がない | `--lto thin` と自動 ThinLTO の bitcode の unit も `units/` に入り、`thinlto/` にリンカーの ThinLTO のキャッシュと `dt-*.o` が入る（「ThinLTO のキャッシュの置き場所」） |

次の記述は HEAD と合っているので変えない。

- コンパイラの `--help` の `--lto`（「default: adaptive thin on large -O2/-O3 builds where supported, else full」）。
- `docs/architecture/02-build-cache-and-platform.md:54`（`--lto thin` は分割器が統合する）。
- `docs/language/01-overview-and-declarations.md:59` の後半（明示の `--lto thin` のバケットと、同梱ツールチェーンでの Distributed ThinLTO）。

### 再現（文書の行）

```sh
git grep -nF '`--lto full`（既定）' -- docs/language docs/architecture
git grep -nF '既定 `full`' -- docs/language
git grep -nF '同梱ランチャー、macOS' -- docs/architecture
git grep -nF '既定: `full`' -- README.md
grep -n 'thinlto' <Tsuzuri-Reference>/docs/compiler/cli.md      # 空
```

`docs/language` の pathspec は章の原稿のディレクトリを指し、生成物の `docs/language.md` を含まない（`docs/architecture` も同じ）。

## 原因

- PB15（2026-12-03 に完了）の時点では、`full` が既定だった。
- PB43（`befcb10d`、2026-12-14）は `--lto` 未指定の既定を適応的にした。そのコミットが直した文書は `docs/architecture/02-build-cache-and-platform.md` の 1 行（`:20`）だけで、言語仕様の `:59`・`:72`、設計文書の `:46`、`README.md:1027` の「既定」は残った。Tsuzuri-Reference の `options.md:43` は、Reference の `#47`（2026-12-14）で更新された。
- PB43 のチケット本文（`_perfs/_completed/PB43-embedded-ir-runtime-reachability-pruning-and-auto-thinlto-release.md:64`・`:92`）は、自動 ThinLTO の対象のリンカーに「同梱ランチャー」を含めていた。同じコミットの実装は、`is_llvm_clang_tool()` の `ToolSource::Bundled` の分岐（`src/driver.rs:2267-2269`）で同梱ツールチェーンを除いた。設計文書の `:20` はチケット本文に合わせて書かれた。`:20` の同梱ランチャーの記述はこのチケットが直す（PB49・PB50 はこの修正の後の文を前提にする）。
- Reference のビルドキャッシュの表は、PB13（明示の `--lto thin`）のときから ThinLTO の bitcode の unit と `thinlto/` を書いていない。PB43 で、system clang の構成の大きい `-O2`・`-O3` の既定の経路になったので、利用者にも見える。

## 進め方

依存（PB43）は done なので、このチケットは `node scripts/repo-kb.mjs train` の候補になる。ただし優先度が P3 なので、ほかに準備のできた P0〜P2 のチケットがあると `--limit` の外に出る。Wave 0 のトレインを組むときは、Wave 0 の子チケットがすべて入るように `--limit` を合わせる（PW00）。`--exclude` は使わない。除外した未完了のチケットの影響ファイルがロックされ、同じファイルを持つ Wave の子チケットが `file_conflict_with_excluded` で落ちる（`scripts/repo-kb/train.mjs:309-315`・`:340-343`）。GA15〜GA19 は PW00 に依存するので、Wave 0 のトレインには入らない。Wave 0 のバッチトレインの PR（G70）では、このチケットを 1 つの自己完結したコミットにする。同じ Wave 0 の GA20・GA23・GA24 も `README.md` を直すので、`train` はこれらを同じレーンに入れる（順に実装し、前のコミットの上に重ねる）。動作は変えず、文書を HEAD に合わせる。

1. **言語仕様の `:59` を直す。** 「`--lto full|thin`（既定 `full`、PB13・PB37）」を、既定の決まり方を書く文にする。文案:
   - 「`--lto full|thin`（PB13・PB37・PB43）によりリリースビルドの最適化単位を制御できます。`--lto` を指定しないビルドは `full` です。ただし、native の実行ファイルと wasm32 の `--emit wasm` を `-O2`・`-O3` で作るビルドのうち、`-g` がなく、未到達のランタイムを剪定した後の IR が 192 KiB 以上で、システムの LLVM Clang（`TSUZURI_CLANG` の名前が `clang`・`clang-<版>` のもの、または配布物の外で使う `PATH` の `clang`）と ThinLTO に対応するリンカーを使うものは、自動で `thin` を選びます（`Domain.run` を使うプログラム、`--trap-mode return`、`--freestanding`、wasm の threads とスタック検査は `full` のままです）。同梱ツールチェーン（VSIX）の Clang を使うビルドは自動では選ばず、`full` のままです（`--lto thin` を明示すれば使えます）。」
2. **PB15 の 2 か所を直す。** 言語仕様の `:72` と設計文書の `:46` の「`--lto full`（既定）のビルド」を、「`--lto thin` を明示しないビルド（`--lto` の未指定と `--lto full`。未指定のビルドが自動で `thin` になる場合も、統合は分割の前に行います）」にする。設計文書は、判定の位置（`merges_generated_functions` が `options.lto` を見ること、自動 ThinLTO の判定がその後にあること）も書く。
3. **設計文書の `:20` を直す。** 自動 ThinLTO の対象の例から「同梱ランチャー」を外し、「同梱ランチャー `tsuzuri-clang`（`TSUZURI_CLANG` が未設定で配布物の `bin/tsuzuri-clang` を使うとき。`TSUZURI_CLANG` で `tsuzuri-clang` を指定したときも、名前が `clang` でないので同じ）では `is_llvm_clang_tool` が偽になり、自動では選ばない。明示の `--lto thin` は使える」と書く。除外の理由は書かない（「落とし穴」）。
4. **`README.md:1027` を直す。** `--lto full|thin` の行の「既定: `full`」を、`--help` と同じく「`-O2`・`-O3` の大きい IR（剪定後 192 KiB 以上）はシステムの Clang で自動 `thin`、ほかは `full`。同梱ツールチェーンの Clang は常に `full`」にする。
5. **Tsuzuri-Reference を直す**（Reference の PR は、GA22 の Reference の PR がマージされた後に出す。「落とし穴」）。
   - `docs/compiler/options.md:43` の既定の列に「同梱ツールチェーンの Clang では常に `full`」を足す。説明の「ThinLTO 対応 Clang 利用時」を「システムの LLVM Clang（同梱ツールチェーンの Clang を除く）と ThinLTO 対応のリンカーの利用時」にする。
   - `docs/compiler/cli.md:526` の `units/` の行の対象に「`--lto thin` と、`--lto` 未指定の `-O2`・`-O3` の自動 ThinLTO（システムの Clang）」を足し、内容に「`-flto=thin` の bitcode の unit」を足す。
   - 同じ表に `thinlto/` の行を足す。対象は `--lto thin` と自動 ThinLTO。内容は、リンカーの ThinLTO のキャッシュ（lld は上限 1 GiB）と、同梱ツールチェーンの Distributed ThinLTO の `dt-*.o`（上限 1 GiB、未使用 30 日）。PGO のビルドは `pgo-use-<SHA-256>`・`pgo-gen-<hash>` のサブディレクトリに分ける。
   - 同じ表に `tools/`（ツールとコンパイラの識別、ターゲット属性のメモ。256 項目・16 MiB まで）と `inputs/`（入力ビルドキーから成果物と警告を引くメモ。512 項目・32 MiB まで）の行も足す（既定案。D5）。
   - Reference には PB15 の統合の記述がない（`grep -rn '同一生成関数\|PB15' docs/` が空）ので、ほかのページは変えない。
6. **再生成と確認。** `docs/language.md`・`docs/architecture.md` は直接編集しない。単独の PR なら同じコミットで `node scripts/gen-docs.mjs` を実行する。Wave 0 のトレインでは、PW00 の締めくくりのコミットで、統合したブランチで 1 回だけ実行する（G70）。

```sh
git grep -nF '`--lto full`（既定）' -- docs/language docs/architecture    # 空
git grep -nF '既定 `full`' -- docs/language                               # 空
git grep -nF '同梱ランチャー、macOS' -- docs/architecture                  # 空
git grep -nF '既定: `full`' -- README.md                                  # 空
node scripts/gen-docs.mjs --check          # Wave 0 のトレインでは、PW00 の締めくくりのコミットの後に統合したブランチで
node scripts/check-cli-docs.mjs
# Tsuzuri-Reference のディレクトリで
TSUZURI_BIN=<Tsuzuri>/target/debug/tsuzuri TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs \
  docs/compiler/options.md docs/compiler/cli.md
node scripts/check-cli-docs.mjs --only cli --bin <Tsuzuri>/target/debug/tsuzuri --tsuzuri-repo <Tsuzuri>
```

## 受け入れ条件

- [x] 言語仕様の章（`docs/language/01-overview-and-declarations.md`）が、`--lto` 未指定の既定（`full`、条件を満たす `-O2`・`-O3` は自動で `thin`）と、自動 ThinLTO の条件（native の実行ファイルと wasm32 の `--emit wasm`、剪定後の IR が 192 KiB 以上、`-g` なし、システムの LLVM Clang、ThinLTO 対応のリンカー、`full` のままの構成）と、同梱ツールチェーンの Clang では自動で選ばないことを書いている。
- [x] PB15 の 2 か所（言語仕様と設計文書）が、統合の条件を「`--lto thin` を明示しない」と書き、未指定のビルドが自動で `thin` になる場合も統合が済んでいることを書いている。
- [x] 設計文書の `docs/architecture/02-build-cache-and-platform.md` の自動 ThinLTO の対象に、同梱ランチャーが含まれていない。同梱ツールチェーン（`TSUZURI_CLANG` で `tsuzuri-clang` を指定した場合を含む）では自動で選ばないことと、明示の `--lto thin` は使えることが書かれ、除外の理由は書かれていない。
- [x] `README.md` の `--lto` の行の既定が、`--help` と同じ決まり方（自動 `thin` と、同梱ツールチェーンの Clang では `full`）を書いている。
- [x] 「進め方」の手順 6 の 4 つの `git grep` が空で、`node scripts/gen-docs.mjs --check` と `node scripts/check-cli-docs.mjs` が通る（`docs/language.md`・`docs/architecture.md` の再合成と `gen-docs.mjs --check` は Wave 0 統合フェーズで実施）。
- [ ] Tsuzuri-Reference の `docs/compiler/options.md:43` が同梱ツールチェーンの例外を書き、`docs/compiler/cli.md` の「ビルドキャッシュ機構」の表の `units/` の行が ThinLTO の bitcode の unit を書き、`thinlto/` の行（と既定案の `tools/`・`inputs/` の行）がある。Reference の `check-docs.mjs docs/compiler/options.md docs/compiler/cli.md` と `check-cli-docs.mjs --only cli` が通る。（Wave 0 統合フェーズで GA22 Reference PR マージ後にスタックして作成）
- [x] コード（`src/`）と生成されるバイナリは変わらない（`git diff --stat` に `src/` がない）。

## 対象外

- 動作の変更（同梱ツールチェーンでの自動 ThinLTO の有効化、閾値 192 KiB（`AUTO_THINLTO_MIN_BYTES`）や条件の変更、`--lto` を指定しないビルドの既定の LTO の方式の変更）。この計画のどのチケットも扱わない（PW03 の対象外）。変える場合は、PB43 が同梱ツールチェーンを外した理由を確かめてから、要承認の別のチケットとして起票する。
- コンパイラの `--help` の文言（HEAD と合っている）。
- 完了済みのチケット（PB15・PB43）の本文と、`_features/GUIDE.md:1881`（D-55 の識別子の割り当ての記録。「既定 `full`」）。履歴として残す。
- Reference の `cli.md` のルート直下と `runtime/` の行（`:523`・`:524`）と、キャッシュの掃除の時機の記述。PB51（Wave 1）が書き足し、PB48・PB50（Wave 3）が `:524`・`:526` を後で直す。

## 落とし穴

- **生成物を直接直さない。** `docs/language.md`・`docs/architecture.md` は `node scripts/gen-docs.mjs` が章の原稿から作る。
- **「同梱ツールチェーンでは ThinLTO が使えない」と書かない。** 同梱ツールチェーンで使わないのは自動の選択だけで、明示の `--lto thin` は Distributed ThinLTO で動く（`docs/language/01-overview-and-declarations.md:59`）。
- **除外の理由を書かない。** 同梱ツールチェーンを自動 ThinLTO から外した理由は、`befcb10d` のメッセージにも PR `#312` にも PB43 のチケットにも記録されていない（「HEAD の動作」）。設計文書に推測の理由を書かない。
- **`linker_supports_thinlto` から、同梱ツールチェーンの自動 ThinLTO の対応を推し量らない。** `src/driver.rs:8917` の同梱ランチャーの腕は、唯一の呼び出し元 `:5535` では真にならない（`:5525` の `is_llvm_clang_tool()` が先に偽になる）。この腕を根拠に「同梱ランチャーも自動 ThinLTO の対象」と書かない。
- **「`thin` のビルドは統合しない」と書かない。** 未指定のビルドが自動で `thin` になる場合は、統合が済んでいる。統合しないのは `--lto thin` を明示したときだけである。
- **自動 ThinLTO の対象の出力を広げて書かない。** `--emit object`・`llvm`・`shared`・`bitcode` は、IR が 192 KiB 以上でも `full` のままである（`units::thinlto_eligible`）。
- **システムの Clang の条件は実装どおりに書く。** `is_llvm_clang_tool()` は、`TSUZURI_CLANG` の名前（拡張子を除く）が `clang` か `clang-<数字>` のときだけ真になる。`/usr/bin/cc`、`zig cc` のラッパー、`clang++` は対象外である。`TSUZURI_CLANG` が未設定でも、配布物の `bin/tsuzuri-clang` があれば同梱ツールチェーンとして扱う。
- **192 KiB はソースの大きさではない。** 未到達のランタイムを剪定した後の IR のバイト数（`pre_lto_ir_len`）である。
- **統合の順序を確かめたいとき。** `TSUZURI_CLANG` に、渡された引数と入力の IR を記録するラッパー（名前は `clang` にする。`is_llvm_clang_tool()` の条件）を置き、192 KiB 以上のプロジェクト（たとえば `benchmarks/algorithm/regex/tsuzuri`）を `-O3` でビルドする。`-flto=thin` の unit の IR に、本文が同じ生成関数が重ならないことを見る。文書だけの修正なので必須ではない（D3）。
- **Reference の PR の順序。** Reference の `cli.md` のコード例は、今は 3 個のうち 2 個が `E1040`（`IO.writeln`）で失敗する（GA22 の起票時の調査）。Reference の PR の検査は変えたページの例をすべて検査するので、このチケットの Reference の PR は、GA22 の Reference の PR がマージされた後に、その上に重ねる。
- **トレインでは Reference の同期が漏れやすい。** Wave 0 のトレインの PR 本文に、Reference の PR を書く。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（範囲）**: 性能改善計画（改訂 2）の発見事項 F-9 が挙げた PB15 の 1 文（言語仕様の `:72`）だけでなく、同じ食い違いの 5 か所（言語仕様の `:59`・`:72`、設計文書の `:20`・`:46`、`README.md:1027`）と、Tsuzuri-Reference の 2 ページ（options.md の 1 行と、cli.md のビルドキャッシュの表）を直す。理由: `:72` だけを直すと、`:59` と `README.md` の「既定 `full`」が残り、言語仕様と CLI の要約に PB43 の既定が書かれないままになる。`README.md:1027` は 2026-12-15 の見直しで加えた。
- **D2（同梱ツールチェーンの扱い）**: 文書を HEAD の実装（同梱ツールチェーンの Clang では自動 ThinLTO を選ばない）に合わせ、動作は変えない。理由: VSIX の利用者にとっては `full` が実際の既定で、計画の検証もこの条件を指摘した。動作を変えるかどうか（実装と PB43 の起票時の設計のどちらを正とするか）は、この計画のどのチケットも扱わない（PW03 の対象外）。変える場合は、PB43 が同梱ツールチェーンを外した理由を確かめてから、要承認の別のチケットとして起票する。
- **D3（テスト）**: 文書だけの修正なので、テストは足さない。統合と自動 ThinLTO の順序は、コードの読み（`src/driver.rs:4428-4431`・`:4644`・`:5517-5535`）で確かめた。
- **D4（再生成の時機）**: Wave 0 のトレインでは、このチケットのコミットは章の原稿と `README.md` だけを直し、`docs/language.md`・`docs/architecture.md` の再生成は PW00 の締めくくりのコミットで、統合したブランチで 1 回行う。単独の PR にする場合は同じコミットで再生成する。
- **D5（Reference のキャッシュの表。2026-12-15）**: `cli.md` の「ビルドキャッシュ機構」の表もこのチケットで直す。`units/` の行に ThinLTO の bitcode の unit を書き、`thinlto/` の行を足す。同じ表に欠けている `tools/`・`inputs/` の行も足す（既定案）。理由: ThinLTO のキャッシュの欠けは PB13 からのもので、PB43 で system clang の構成の既定の経路になった。後でこの表を直す PB50 は Wave 3 の要承認のチケットで、着手されないことがある。

## 実装と検証（2026-12-15）

### 変更点
- `docs/language/01-overview-and-declarations.md`:
  - `:59`: `--lto` 未指定時の既定動作（`full`、および `-O2`/`-O3`・`-g` なし・剪定後 IR ≥ 192 KiB・システム LLVM Clang・ThinLTO 対応リンカー時の自動 `thin`、例外構成、同梱ツールチェーン Clang は常に `full` で明示 `--lto thin` のみ使用可能）を記載。
  - `:72`: PB15 同一生成関数統合の条件を「`--lto thin` を明示しないビルド（未指定ビルドが自動 `thin` になる場合も分割前に統合完了）」へ更新。
- `docs/architecture/02-build-cache-and-platform.md`:
  - `:20`: 自動 ThinLTO 対象から同梱ランチャーを除外し、`is_llvm_clang_tool()` 条件および同梱 `tsuzuri-clang` では自動選択されず明示 `--lto thin` のみ Distributed ThinLTO となる旨を記載（推測理由は非記載）。
  - `:46`: PB15 の条件を `--lto thin` 非明示に更新し、`merges_generated_functions` が後段の自動 ThinLTO 判定より前に `options.lto == LtoMode::Full` を評価する順序を明記。
- `README.md`:
  - `:1027`: `--lto full|thin` の既定を `--help` と一致する自動 `thin`・同梱ツールチェーン Clang は常に `full` の説明へ更新。
- `docs/language.md`・`docs/architecture.md` の再合成は Wave 0 統合フェーズで実施、`Tsuzuri-Reference`（`docs/compiler/options.md`, `docs/compiler/cli.md`）は GA22 Reference PR マージ後にスタックして更新。

### 検証結果
- 手順 6 の 4 つの `git grep` チェック: 4 件とも空（0 件一致）
- `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-cli-docs.mjs`: `check-cli-docs: 4 checks, 0 failed`
- `src/` の変更なし（`git diff --stat` に `src/` なし）

