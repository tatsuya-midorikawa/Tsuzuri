# PB51: 成果物キャッシュの保存のたびに `BuildCache::evict` が最大 4,096 項目の `metadata.json` を読み直し、コールドビルドの `cache` 段が項目数に比例して伸びる（4,096 項目を超えると 2 GiB の上限も効かない。`TSUZURI_CACHE_DIR=""` でもキーを計算する）

| 項目 | 内容 |
| --- | --- |
| ID | PB51 |
| 分類 | ビルド速度（成果物キャッシュの追い出し） |
| 優先度 | P1（既定の経路の問題。ソースを変えたあとの `build`・`run`、`test`・`bench` のランナーは、どれも whole-build のキャッシュに保存して走査の費用を払う。開発機で合成の項目 1,000 個なら `cache` 段が +225 ms、4,000 個なら +1.06 s（hello `-O3` の合計 322 → 1,487 ms。実測、高負荷下）。文書の 2 GiB の上限は 4,096 項目を超えると効かず、開発機の既定のキャッシュには約 19 万項目・約 55 GB がある（実測）。成果物は正しく、失うのは時間とディスク） |
| 規模 | M（Phase 1: `src/cache.rs` の掃除の方式と whole-build の呼び出し側、単体テスト、`tests/cache.mjs`、文書。Phase 2（キャッシュのルートがないときの鍵と識別）は S） |
| 依存 | [PW00](PW00-wave0-measurement-correction-and-rebaseline.md), [PB07](PB07-incremental-codegen.md), [PB38](PB38-warm-build-canonicalize-hoisting-and-output-stat-memo.md), ([GA18](../../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)) |
| 後続 | [PB47](../PB47-overlap-runtime-object-compiles-with-codegen-units.md), [PW01](../PW01-wave1-approval-free-p0-measures.md) |
| 関連 | [PX05](PX05-benchmark-cache-conditions-and-build-rebaseline.md)（「`run-build.mjs` の条件」と「対象外」の節。空に近いキャッシュでは `evict` の走査が見えないこと、`cache` 段の固定費をどのチケットも扱わないこと）, [PB01](PB01-prebuilt-runtime.md)（`:799-802`。大きい既定のキャッシュで CLI が遅い件を掃除の走査とし、方針は変えなかった）, [PB09](PB09-fast-backend-unit-cache.md)（fast バックエンドの unit の鍵の接頭辞）, [PB17](PB17-pre-analysis-build-cache-short-circuit.md)・[PB18](PB18-tool-identity-memo-and-parallel-sha256.md)（事前の照会と、ルートがないと使えないツールのメモ）, [PB23](PB23-macos-debug-map-lazy-dwarf.md)（項目の `artifact` を書き換えない約束）, [G34](../../_features/_completed/G34-doc-tests.md)（走査の間に消えた項目を飛ばす）, [PM22](../PM22-eliminate-remaining-data-section-in-single-thread-executables.md)（同じ Wave 1。`src/driver.rs` と章の原稿を共有する）, [GA18](../../_features/_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md)（中断した保存が残す `.lock-<key>`。`evict` の同じループと `docs/architecture/02-build-cache-and-platform.md:12-13` を直す）, [GA21](../../_features/_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md)・[GA22](../../_features/_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md)（Wave 0。Tsuzuri-Reference の docs/compiler/cli.md の同じ表と、そのページの例の失敗を先に直す）, [PB48](../PB48-numeric-runtime-family-partition-for-embedded-builds.md)・[PB50](../PB50-finer-thinlto-partitions-for-edit-rebuilds.md)（Tsuzuri-Reference の同じ表を Wave 3 で直す）, [GA14](../../_features/_completed/GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md)（ビルド時間の条件の名前。この施策の値は既定の経路の値で、`--no-cache` の値ではない） |
| 親 | [PW01](../PW01-wave1-approval-free-p0-measures.md) |
| 状態 | done |
| 起票 | 2026-12-15（性能改善計画（改訂 2）の起票中の検証で見つけた既存の問題。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 不要（判断の記録は D9。上限の値（2 GiB・30 日・1 項目 256 MiB）と、保存したときだけ掃除する方針（PB38 D1）は変えない。変えるのは掃除の頻度・統計の取り方・1 回に調べる範囲と、ルートがないときの鍵の計算の省略で、成果物・キャッシュキーは変わらない。メッセージは、掃除の失敗（D6）と、ルートがない構成での識別の失敗（D7）のものが出なくなるだけである。文書の上限は今は 4,096 項目を超えると守られておらず、この変更で守られる） |
| 改善する劣位 | 既定の経路で、whole-build のキャッシュに保存するビルドのたびに、`BuildCache::evict` がルート直下の最大 4,096 項目の `metadata.json` を開いて解析する（開発機で 1 項目 約 0.2〜0.3 ms。実測、高負荷下）。走査は先頭 4,096 個の名前だけなので、平均 512 KiB 未満の項目が 4,096 個を超えると 2 GiB の上限は効かない。`<cache>/runtime/` の保存も同じ走査をする（開発機で約 1,800 項目）。`TSUZURI_CACHE_DIR=""`（`--no-cache` なし）のビルドは、使わない鍵のために `clang --version` を 2 回起動してコンパイラ全体を読み、`cache` 段に 210〜238 ms（同梱ツールチェーンの写しでは約 6.3 s）かかる（実測、高負荷下）。`TSUZURI_CODEGEN_UNITS=split\|auto` の fast バックエンドの unit も、ルートがないのにコンパイラ全体を読む |
| 手本にする既存実装 | unit のキャッシュの間隔つきの掃除: `src/cache.rs` の `for_units`（`:2064-2072`）・`evict_if_due`（`:2333-2345`）と呼び出し（`src/driver/units.rs:695-700`・`:741-745`）。メタデータを読まない統計: `evict` の `from_file_system`（`src/cache.rs:2361-2375`）。時刻を引数にした掃除: `src/frontend_cache.rs` の `evict_with`（`:750-759`）。掃除の失敗を無視する前例: `src/frontend_cache.rs:490`・`:508`・`:674`。ルートを確かめてから識別を求める前例: `src/test_runner.rs:1068-1074` |
| 主な影響ファイル | `src/cache.rs`, `src/driver.rs`, `src/runtime_cache.rs`, `src/frontend_cache.rs`（`:49` のコメントだけ）, `tests/cache.mjs`, `scripts/toolchain/smoke.mjs`, `docs/architecture/02-build-cache-and-platform.md`（生成物の docs/architecture.md は統合したトレインのブランチで gen-docs が作り直す。Tsuzuri-Reference の docs/compiler/cli.md も同じ組の PR で直す） |
| 計測対象 | PX01 形式の記録（suite `cache-evict`。workload `hello-cold-store`（掃除の間隔の内の保存）と `hello-cold-store-due`（間隔の過ぎた保存）、size は合成の whole-build の項目数 0・1,000・4,000）の `phase_time`（`cache`・`total`）。補助: `TSUZURI_CACHE_DIR=""` の hello `-O3` の `cache` 段、`TSUZURI_CODEGEN_UNITS=split` の合成 20 モジュール `-O0` の `tool.backend.fast` 段（ルートなし対 `--no-cache`）、6,000 項目 × 400,000 B のキャッシュが 2 GiB 以下になるまでの保存の回数、同梱ツールチェーンの写しでの `cache` 段（macOS だけ、参考）。前後の負荷平均 |

## 実装者向け早見

- 範囲:
  - Phase 1（掃除の方式）: whole-build のルートと `<cache>/runtime/` の保存のたびに走る `BuildCache::evict` を、unit のキャッシュと同じく 10 分に 1 回の `evict_if_due` にする。走査は `metadata.json` を読まず、stat で最終使用と大きさを取る。1 回に stat する項目を約 4,096 個の窓（鍵の先頭 2 桁の区画の範囲）に限り、窓を掃除のたびに進める（開始の区画は `.evicted` に記録する）。2 GiB の上限は窓の区画の割合で按分し、30 日の期限とともにルート全体に効かせる。whole-build の掃除は成果物の公開の後に回す。
  - Phase 2（ルートがないとき。S）: `TSUZURI_CACHE_DIR=""` で `--no-cache` を付けないビルドが、使わないキャッシュのために clang の識別（`clang --version`）と鍵（コンパイラ自身の SHA-256 を含む）を計算しないようにする。fast バックエンドの unit の鍵の接頭辞も同じ。同梱ツールチェーンの事前ビルドのランタイム（`src/runtime_cache.rs:301-325`）は今のまま使う。
- 変えないもの: キャッシュキーと項目の形式、成果物、警告とメッセージとその順序（D6・D7 の例外を除く）、終了コード、上限の値、保存したときだけ掃除する方針（PB38 D1）、`TSUZURI_TIME_PASSES` の段の名前。
- Wave: Wave 1 の子チケットで、親は PW01。承認が要らず、既定の経路（ソースを変えたあとのビルド）に効くので Wave 1 に入れた。Wave 2 の PB47 がこのチケットの `evict_if_due(EVICT_INTERVAL_MS)` を使うので、PB47 より前の Wave に置く。Wave 1 全体を 1 つのバッチトレインの PR（AGENTS.md の G70）にまとめ、このチケットは自己完結した 1 つのコミットにする。PW00 に依存するので、`node scripts/repo-kb.mjs train` は Wave 0 が閉じた後にこのチケットを選ぶ。
- 重なるチケットとの関係と順序:
  - PX05（Wave 0。ハーネスだけを直す）: 「`run-build.mjs` の条件」と対象外の節で、項目数に比例する `evict` の走査と `TSUZURI_CACHE_DIR=""` での鍵の計算をこのチケットに回し、空に近いキャッシュでの照会と保存の固定費（std・ランタイム warm の hello `-O3` の `cache` 段 45〜140 ms の大半）は、どのチケットも扱わないとした。このチケットもその固定費を扱わない（対象外）。
  - PB47（Wave 2）: このチケットに依存し、並行にしたランタイムのオブジェクトの保存の後に、`<cache>/runtime/` の `evict_if_due(EVICT_INTERVAL_MS)` を 1 回だけ呼んで結果を捨てる（PB47 の D6）。その形は「後続に提供するインターフェース」で決める。
  - PM22（同じ Wave 1）: `src/driver.rs` と `docs/architecture/02-build-cache-and-platform.md` を共有する（PM22 は `src/driver.rs:4654-4682` と章の `:81`、このチケットは `src/driver.rs:3534-3697`・`:5310-5389`・`:5606-5610`・`:5684-5688`・`:7037-7060` と章の `:8`・`:13`）。`repo-kb train` は PM23・PM22 と同じレーンに入れる。順序は弱い依存（PM22 の `(PM23)` と、このチケットの `(GA18)`）と、優先度・CI の範囲・規模・ID で決まり、PM23 → PM22 → GA17 → GA15 → GA18 → このチケット → GA16 になる（PW01 の設計）。変える行は重ならない。
  - GA18（Wave 1 の子チケット。`c4c1db8e`（#322）で起票され、修正は未実装。中断した保存が残す `.lock-<key>`）: `src/cache.rs` の `evict` の同じループ、`tests/cache.mjs`、章の `:12-13` を直す。同じレーンで GA18 → このチケットの順に進める。この順は依存の欄の弱い依存 `(GA18)` で `repo-kb train` に伝える（弱い依存は着手を止めない。GA18 が見送られた場合は待たない）。GA18 の古いロックの閾値（`STALE_LOCK_MS`、10 分）は、このチケットのロックとステージングの段（設計 Phase 1 の 5）に置く。
  - Tsuzuri-Reference の docs/compiler/cli.md の「ビルドキャッシュ機構」の表: GA21（Wave 0）が `units/` の行（`:526`）を直し、`thinlto/`・`tools/`・`inputs/` の行を足す。このチケットはルート直下と `runtime/` の行（`:523`・`:524`）と表の後の段落を直し、GA21 が足した `thinlto/` の行の剪定に時機を足す。後で PB48（Wave 3）は記述が変わる場合に `runtime/` の行を、PB50（Wave 3）は分割の変更で中身が変わる場合だけ `units/`・`thinlto/` の行を直す。GA21 の後は行番号がずれうるので、行は内容で探す。cli.md のコード例は今 3 個のうち 2 個が `E1040`（`IO.writeln`）で失敗する（起票後に確かめた）。GA22（Wave 0）の Reference の PR がこれを直すので、このチケットの Reference の PR はその後に出す。
- 最初に読む: ① `src/cache.rs:2017-2072`（`open` の既定値と `for_units`）② `:2225-2244`（`touch`・`store`）③ `:2332-2429`（`evict_if_due`・`evict`）④ `src/driver.rs:7037-7060`（whole-build の保存と公開）⑤ Phase 2 は `src/driver.rs:3534-3697`・`:5310-5389`・`:5600-5700`、`src/driver/units.rs:457-487`、`src/runtime_cache.rs:301-325`。

## 目的

項目の多いキャッシュでも、コールドビルドの `cache` 段を項目数によらない長さにし、文書の上限（2 GiB・未使用 30 日）をルート全体で守る。あわせて、キャッシュのルートがないビルドが、使わない鍵のために外部ツールを起動したりコンパイラ全体を読んだりしないようにする。

## 着手条件と停止条件

### 着手条件

- PW00 が `done` で、PX06 の記録の規約（main のコミット、コンパイラの版と SHA-256、負荷、生データの保存先、試行の回数）が `docs/benchmarks.md` にあること。
- GA18 の修正が入っているかを確かめる: `grep -n 'STALE_LOCK_MS' src/cache.rs`（GA18 が `done` なら `_features/_completed/` にある。チケット自体は `c4c1db8e`（#322）から main にある）。入っていれば、その古いロックの扱いを新しい走査へ移す（設計 Phase 1 の 5）。
- Tsuzuri-Reference で GA22 と GA21 の PR がマージされ、cli.md の例が通ること。Reference のディレクトリで `TSUZURI_BIN=<Tsuzuri>/target/release/tsuzuri TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs docs/compiler/cli.md`。実装手順 6 の `check-cli-docs.mjs --reference-dir` も、GA22 の `STD_PAGES` と Reference の同期の後でなければ通らない（GA22 の「ほかのチケットの Reference の編集」の節）。通らなければ、このチケットの Reference の PR だけを後に回す（コードのコミットは進めてよい）。
- before を `target/perf/PB51-before` に保存していること（実装手順 1）。計測はほかの重い処理が止まっている時間に行い、前後の `uptime` を記録する。

### 停止条件

- **S1**: 成果物（実行ファイル・WASM・サイドカー）、キャッシュキー、警告とメッセージとその順序（D6 の掃除の失敗のメッセージと、D7 の例外を除く）、終了コードが変わる場合。承認不要の前提（D9）が崩れるので、止めて報告する。
- **S2**: Windows の CI（windows.yml の W3・W6）で、`touch` の後に `metadata.json` の mtime が新しくならない、または E2E の「使った項目は残る」が落ちる場合。D2 の最終使用の取り方を見直すまで進めない。
- **S3**: after の計測で、合成 4,000 項目の `hello-cold-store` の `cache` 段の中央値が、同じ実行の 0 項目の `[最小..最大]` に入らない場合。間隔の判定が効いていない（毎回掃除している）などの原因を調べる。
- **S4**: 同梱ツールチェーンの smoke（vscode.yml）で、`TSUZURI_CACHE_DIR=""` のビルドが事前ビルドのオブジェクトを使わなくなる場合。Phase 2 をこのコミットから外し（D11）、Phase 1 だけを入れる。
- **S5**: after の `hello-cold-store-due`（間隔の過ぎた保存）の 4,000 項目の `cache` 段が、before の `hello-cold-store` の 4,000 項目（毎回の走査）より長い場合。D2〜D4 の値と方式を見直す。

## 現状と計測

### コードの流れ（HEAD `81f331fe`。`src/` は `c4c1db8e` でも同じ）

1. **保存と掃除**: `BuildCache::store`（`src/cache.rs:2233-2244`）は、`store_entry` が項目を書いたとき（`true`）に続けて `self.evict()` を呼ぶ。呼び出し側は whole-build（`src/driver.rs:7040`。`:7039` で始まる `cache` 段の中で、成果物の公開 `:7048-7056` より前）、ランタイムのオブジェクト（`:9150`）、テストとベンチのランナー（`src/test_runner.rs:1262`・`:1684`）。読み出しのヒットでは掃除しない（PB38 D1）。
2. **既定値**: `BuildCache::open`（`src/cache.rs:2050-2058`）は、`max_bytes` 2 GiB、`max_age_ms` 30 日、`scan_entries` 4,096、`remove_entries` 128、`touch_ms` 0、`file_system_stats` false にする。`<cache>/runtime/` も同じ既定値で開く（`src/driver.rs:9102-9103`）。
3. **走査**: `evict`（`src/cache.rs:2347-2429`）は `fs::read_dir(&self.root)?.take(self.scan_entries)`（`:2350`）で先頭 4,096 個の名前だけを見る。`file_system_stats` が偽なので、64 桁の名前ごとに `self.metadata(key)`（`:2381`）を呼ぶ。これは `symlink_metadata`、`metadata.json` の `read_regular`、`serde_json` の解析を行う（`:2074-2090`）。合計 `total` は見た名前の分だけである（`:2402`）。
4. **削除**: 最終使用の古い順に並べ（`:2405`）、`remove_entries`（128）件まで消す。見た範囲の合計が 2 GiB 以下で、30 日以内の項目に来たら止める（`:2407-2410`）。1 件ごとに新しいステージングのディレクトリへ rename して消す（`:2414-2419`）。続けて `prune_distributed_thinlto` が `<cache>/thinlto/` を走査する（`:2421-2427`。条件の `!self.file_system_stats` は「unit のキャッシュでない」の意味で使われている）。
5. **unit のキャッシュはこれを避けている**: `for_units`（`:2064-2072`）は `file_system_stats: true`・走査 32,768・削除 1,024 にし、保存の後は `evict_if_due(UNIT_EVICT_INTERVAL_MS)`（`:2333-2345`。`.evicted` の mtime から 10 分。定数は `:21-26`）だけを呼ぶ（`src/driver/units.rs:695-700`・`:741-745`）。`.evicted` は空のファイルで、番を取るときに空で書き直す（`src/cache.rs:2343` の `fs::write(&marker, b"")`）。
6. **最終使用の記録**: `touch`（`src/cache.rs:2225-2231`）は、ステージングで書いた `metadata.json` を項目のディレクトリへ rename して置き換える。whole-build とランタイムは `touch_ms` 0 なので、`load` のヒットのたびに書く。`store_files`（`:2261-2330`）も `metadata.json` を最後に書く。PB38 の UpToDate のヒット（`src/driver.rs:3650-3669`）は `has_entry_metadata` だけを見て `load` を呼ばないので、最終使用を更新しない。
7. **ルートがないとき（Phase 2）**: `default_root()`（`src/cache.rs:864-867`）は、`TSUZURI_CACHE_DIR` が空なら `None` を返す。
   - 事前の照会 `lookup_pre_analysis_cache`（`src/driver.rs:3534-3697`）は、`cache` 段（`:3613`）の中で `tool_identity`（`:3614-3624`）と `input_build_key`（`:3625-3637`。`compiler_digest` を含む。`src/cache.rs:1738`）を計算してから、ルートを確かめる（`:3639-3641`。`BuildCache::open` は `:3642-3644`）。ルートがないと `tools/` のメモ（PB18、`src/cache.rs:257-266`）が使えないので、`tool_identity_with_path` はメモの条件（`:376-381`）を満たさず、`:477-481` の分岐の `read_identity`（`:523`）が `version_of`（`:513-519`）で `clang --version` を起動し、clang の実行ファイル全体のダイジェストも取る（`:527`）。`compiler_digest_memoized` も同じ理由でコンパイラの実行ファイル全体を読む（`:927-967` の `:966`）。識別は外れのときだけ whole-build の経路へ渡す（`src/driver.rs:3691-3693`、`PRE_ANALYSIS_CLANG_IDENTITY` は `:3367`）ので、ルートがないと渡らない。
   - whole-build の経路（`src/driver.rs:5310-5331`）は、`options.cache` のとき識別をもう一度求める（`:5320`）。識別が失敗すると `runtime object cache disabled: <error>` を積む（`:5322-5323`。ルートの有無によらない）。そのあと `default_root()` が `None` なので `build cache disabled: no cache directory is configured` を積む（`:5338-5339`・`:5383`）。鍵（`build_key`）はルートの確認の後なので計算しない。
   - `TSUZURI_CODEGEN_UNITS=split|auto` で fast バックエンドの unit を使うビルド（PB09）は、`cache_enabled: options.cache`（`src/driver.rs:5609`・`:5687`）なので、unit の鍵の接頭辞 `fast_unit_key_prefix`（`src/cache.rs:683-687`）が `compiler_digest()` でコンパイラ全体を読み、その後でルートを確かめる（`src/driver/units.rs:470-479`）。既定の `single` では起きない。
   - 同梱ツールチェーンの事前ビルドのランタイム（`runtime_cache::prebuilt`、`src/runtime_cache.rs:301-325`）は、同梱の Clang（`ToolSource::Bundled`）で上書きの環境変数がなく、配布物のルートがあるときに、識別で配布物の指紋を照合する（`:347-352`）。同梱のランチャーの識別は、ルートがないと `bundle/` のメモがなく（`src/cache.rs:585-587`）、`bundle_identity::resolve` が配布物の全ファイルを読む（`src/bundle_identity.rs:397-409`）。
   - テストのランナーは、ルートを先に確かめてから識別を求めている（`src/test_runner.rs:1068-1074`・`:1400`）。そのため、ルートがないランナーは事前ビルドも使わない。

### 計測（起票時の調査）

環境: Apple M1 Max（10 コア）、macOS 27.2.1、Apple clang 21.0.0、リリースビルド `tsuzuri 2026.12.14+stable.1`（`src/` は HEAD `81f331fe` と同じ。SHA-256 `5c1df84c354f89be…`）。Microsoft Defender の Endpoint Security 拡張（`com.microsoft.wdav.epsext`）が有効で、ほかのセッションの重い処理が同時に走っていた（負荷平均 12〜49）。時間はすべて高負荷下の値で暫定である。条件を交互に実行して比べた。

1. **項目数による伸び**【実測】: キャッシュを `examples/io` の `-O3` ビルドで作り（マーカー・`runtime/`・`tools/`・`frontend/`）、合成の whole-build の項目を N 個足し、`examples/hello/Main.tz` を新しいパスに写した `-O3` のコールドプロジェクトのビルドを測った（再現の手順は下）。

   | 合成の項目数 N | 検証時: `cache` 段の中央値 [最小..最大]、合計の中央値（負荷平均 20.1〜23.4、5 標本） | 起票時の再確認: 同じ（負荷平均 35.7〜41.4、5 標本） |
   | ---: | --- | --- |
   | 0 | 36.6 [13.4..63.1] ms、321.9 ms | 56.2 [32.3..75.0] ms、460.3 ms |
   | 1,000 | 260.9 [238.2..399.3] ms、605.0 ms | 357.2 [268.1..364.5] ms、792.3 ms |
   | 4,000 | 1,093.1 [781.3..1,542.8] ms、1,486.5 ms | 877.8 [816.1..973.0] ms、1,376.4 ms |

   1 項目あたり約 0.2〜0.3 ms である。検証時の追跡では、N = 4,000 のビルドは保存の区間で 40,098 回のファイル操作を行い、うち 4,006 回が `metadata.json` を開く操作だった。ほかの区間は N で変わらなかった。独立レビューの再現でも、合成 2,000 項目で `cache` 段が約 +0.33 s だった。

2. **上限が効かない**【実測、再確認済み】: 6,000 項目 × 400,000 B（合計 2.24 GiB。先頭 4,096 個の分は 1.53 GiB）のキャッシュで、1 回の保存が消した項目は 0 個。3,000 項目 × 1,000,000 B（2.79 GiB）では 128 個（上限 `remove_entries`）。

3. **1 項目あたりの費用**【実測。Python 3.14（`-I`）の `os.lstat`・`os.scandir` で近似。作ったばかりの合成 4,006 項目、2 回、負荷平均 24.5〜28.3】:

   | 統計の取り方 | 1 項目あたり |
   | --- | ---: |
   | 名前の列挙だけ | 0.8 µs |
   | `metadata.json` を開いて解析する（今の `evict`） | 165〜202 µs |
   | ディレクトリの lstat と `artifact` の stat | 6.7〜10.3 µs |
   | さらに `dwarf`・`pdb` の stat（ないときは ENOENT） | 15.4〜17.1 µs |
   | 項目が持ちうる 8 つのファイル名をすべて stat | 30.4〜48.9 µs |
   | 項目のディレクトリを開いて列挙し、各ファイルを lstat | 115〜124 µs |

   ディレクトリを開く操作は、`metadata.json` を開くのと大差がない（Defender の検査が開く操作に掛かるためと考えられる。未確認）。

4. **開発機の既定のキャッシュ**【実測、読み取りだけ】: `~/Library/Caches/tsuzuri/build-cache` のルート直下に whole-build の項目が約 19 万個（191,517〜191,554 個）あり、`artifact`・`dwarf`・`pdb` の合計は 54.9 GB、最も古い項目は 16.6 日前だった（全体は約 57 GB。30 日の期限はまだ効いていない）。`runtime/` は約 1,800 項目、`units/` は 570 項目、`thinlto/` は 516 ファイル、`frontend/` は 2,526 ファイル、ロック `.lock-*` が 4 個、ステージング `.tsuzuri-*` が 6 個。全項目のディレクトリの lstat と `artifact`・`dwarf`・`pdb` の stat は、1 回目が列挙 2,226 ms・stat 30,056 ms（157 µs/項目）、続けた 2 回目が列挙 387 ms・stat 8,801 ms（46 µs/項目）だった（名前の列挙だけなら、温まっていれば 209〜236 ms）。`kern.num_vnodes` が上限の `kern.maxvnodes`（263,168）に張り付いており、温めても多くの stat がディスクを読む。ルート全体を毎回 stat する方式は採れない（D3）。このキャッシュでビルドはしていない（書き込みを避けた）ので、保存 1 回の今の走査の時間は未計測である。

5. **削除の費用**【実測。Python で近似、合成 1,000 項目ずつ、負荷平均 25〜27】: 今の方式（1 件ごとにステージングのディレクトリを作り、rename し、ディレクトリごと消す）は 1 件 8.7 ms。1 つのステージングのディレクトリにまとめると 1 件 4.6 ms（rename だけで 1.7 ms）。開発機では、1 回の掃除で 128 件を消すと約 1.1 s かかる【推定】。Windows（NTFS と Microsoft Defender）では測っていない【未計測】。

6. **Phase 2: ルートがないビルド**【実測。hello `-O3`、system clang、3 標本、負荷平均 42〜44】:

   | 条件 | `cache` 段 | 合計 |
   | --- | --- | --- |
   | `TSUZURI_CACHE_DIR=""`（`--no-cache` なし） | 210.3・234.9・238.2 ms | 673.7〜710.6 ms |
   | `TSUZURI_CACHE_DIR=""` と `--no-cache` | 0.0 ms | 370.0〜431.7 ms |

   前者の stderr には `build cache disabled: no cache directory is configured` が出る。呼び出しを記録する Clang のラッパー（Node のスクリプト。PB18 D2 によりメモされない）では、`--version` の起動はルートなしで 2 回、`--no-cache` で 0 回、専用のキャッシュで 1 回だった。コンパイルの起動はどれも 2 回で、3 つの実行ファイルはバイト単位で同じだった。検証時の追跡では、ルートなしのビルドはコンパイラの実行ファイル（32 MB）を 64 KiB ずつ 501 回読んでいた。

   fast バックエンドの unit【実測、起票後の確認。3 標本、負荷平均 29〜38】: 合成 20 モジュール（`benchmarks/build/generate.mjs` の `writeProject(dir, 20)`）の `-O0`、`TSUZURI_CODEGEN_UNITS=split`（自動の fast バックエンド）で、`TSUZURI_CACHE_DIR=""` の `tool.backend.fast` 段は 196.6・199.9・208.8 ms、`TSUZURI_CACHE_DIR=""` と `--no-cache` は 52.3・43.5・23.7 ms だった。自動の fast バックエンドの unit は `without_timings`（`src/driver.rs:5690`）の中で動き、時間は `tool.backend.fast` に入る（`units` 段は出ない。`--backend fast` を明示した経路（`:5594-5671`）は `units` 段に入る）。差の大半は `fast_unit_key_prefix` のコンパイラ全体の読み出しとハッシュと推定する（`--no-cache` は `cache_enabled` が偽で接頭辞を計算しない）。既定の `single` のルートなしでは、`tool.backend.fast` は 15.7〜20.0 ms だった。

7. **Phase 2: 同梱ツールチェーン**【実測、参考】: 開発機の `target/toolchain`（2026-10-11 の同梱ツールチェーン、763 MB）を APFS の複製（`cp -cR`）で写し、`bin/tsuzuri` を HEAD のリリースビルドに置き換えて、`distribution_root()` と `resolve_tool` が同梱の構成と判断する状態で測った（負荷平均 29〜40、各 1〜2 標本）。

   | 条件 | `cache` 段 | 合計 |
   | --- | --- | --- |
   | `TSUZURI_CACHE_DIR=""`（1 回目。ページキャッシュが冷えていた） | 12,061.9 ms | 13,112.2 ms |
   | `TSUZURI_CACHE_DIR=""`（2・3 回目） | 6,280.2・6,271.1 ms | 7,148.2・7,000.7 ms |
   | 空の専用のキャッシュ（1 回目。識別を `bundle/` に記録する） | 3,407.3 ms | 4,074.8 ms |
   | 同じキャッシュで新しいプロジェクト | 16.4 ms | 515.6 ms |
   | `--no-cache` | 0.0 ms | 755.4 ms |

   ルートがないと、配布物の全ファイルを読む識別を 1 ビルドに 2 回求める（`cache` 段の大半で、1 回 約 3.1 s と推定）。古いツールチェーンなので事前ビルドのオブジェクトは版が合わず使われず、出力のバイト列は回ごとに違った（古いランチャーの性質で、キャッシュの条件によらない）。出力の比較には使わない。

8. **PX05 の条件では見えない**: PX05 の std・ランタイム warm のキャッシュは whole-build の項目をほとんど持たないので、走査の費用は現れない（PX05 の「`run-build.mjs` の条件」の節）。日常の既定のキャッシュ（数千〜十数万項目）での `cache` 段は、その条件の値より大きい。

### 再現

合成の項目を作るスクリプト（`target/scratch/PB51/entries.mjs`）。`artifact` は `metadata.json` に書いた大きさの sparse ファイルにする（メタデータから測る今の方式と、stat から測る変更後の方式で、同じ大きさが見えるようにする）。

```js
// usage: node target/scratch/PB51/entries.mjs <cache root> <N> [SIZE=34776]
import { mkdirSync, truncateSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { randomBytes } from "node:crypto";
const [root, count, size = "34776"] = process.argv.slice(2);
const bytes = Number(size);
const now = Date.now();
for (let index = 0; index < Number(count); index++) {
  const key = randomBytes(32).toString("hex");
  const entry = join(root, key);
  mkdirSync(entry);
  writeFileSync(join(entry, "artifact"), "");
  truncateSync(join(entry, "artifact"), bytes);
  writeFileSync(join(entry, "metadata.json"), JSON.stringify({
    format: 1, key, files: { artifact: { size: bytes, sha256: "0".repeat(64), mode: 493 } },
    messages: [], created_unix_ms: now, last_used_unix_ms: now,
  }));
}
```

項目数による伸び（リポジトリのルートで実行する。`TSUZURI_TIME_PASSES` の JSON の `cache` 段を読む）:

```sh
S=target/scratch/PB51; T=target/release/tsuzuri
mkdir -p $S/io $S/out && cp examples/io/Main.tz $S/io/
for N in 0 1000 4000; do
  rm -rf $S/c$N
  TSUZURI_CACHE_DIR=$S/c$N $T build $S/io -O3 -o $S/out/prime$N
  node $S/entries.mjs $S/c$N $N
done
uptime
for i in 1 2 3 4 5; do for N in 0 1000 4000; do
  mkdir -p $S/p$N-$i && cp examples/hello/Main.tz $S/p$N-$i/
  TSUZURI_TIME_PASSES=1 TSUZURI_CACHE_DIR=$S/c$N $T build $S/p$N-$i -O3 -o $S/out/h$N-$i 2>$S/out/t$N-$i.json
done; done
uptime
```

上限が効かないこと（zsh は変数を単語に分けないので、関数の引数で渡す）:

```sh
cap() { n=$1; size=$2; c=$S/cap$n; rm -rf $c
  TSUZURI_CACHE_DIR=$c $T build $S/io -O3 -o $S/out/primecap$n
  node $S/entries.mjs $c $n $size
  before=$(ls -f $c | grep -c -E '^[0-9a-f]{64}$')
  mkdir -p $S/pcap$n && cp examples/hello/Main.tz $S/pcap$n/
  TSUZURI_CACHE_DIR=$c $T build $S/pcap$n -O3 -o $S/out/hcap$n
  after=$(ls -f $c | grep -c -E '^[0-9a-f]{64}$')
  echo "entries=$n size=$size removed=$((before + 1 - after))"; }
cap 6000 400000     # 起票時: removed=0
cap 3000 1000000    # 起票時: removed=128
```

Phase 2（ルートなしと `--no-cache` の hello `-O3`、続けて fast バックエンドの unit）:

```sh
for i in 1 2 3; do
  mkdir -p $S/pe$i $S/pn$i && cp examples/hello/Main.tz $S/pe$i/ && cp examples/hello/Main.tz $S/pn$i/
  TSUZURI_TIME_PASSES=1 TSUZURI_CACHE_DIR= $T build $S/pe$i -O3 -o $S/out/he$i
  TSUZURI_TIME_PASSES=1 TSUZURI_CACHE_DIR= $T build $S/pn$i -O3 --no-cache -o $S/out/hn$i
done
node --input-type=module -e "const m = await import('$PWD/benchmarks/build/generate.mjs'); for (let i = 1; i <= 6; i++) m.writeProject('$S/g' + i, 20);"
for i in 1 2 3; do
  TSUZURI_CODEGEN_UNITS=split TSUZURI_TIME_PASSES=1 TSUZURI_CACHE_DIR= $T build $S/g$i -O0 -o $S/out/g$i 2>$S/out/tg$i.json
  TSUZURI_CODEGEN_UNITS=split TSUZURI_TIME_PASSES=1 TSUZURI_CACHE_DIR= $T build $S/g$((i+3)) -O0 --no-cache -o $S/out/g$((i+3)) 2>$S/out/tg$((i+3)).json
done
```

`--version` の回数は、次のラッパー（`$S/wrap/clang`。`chmod 755`）を `PB51_LOG=$S/clang.log TSUZURI_CLANG=$S/wrap/clang` で使い、記録の行で数える。ファイル名は拡張子なしの `clang` にする（`is_llvm_clang_tool`、`src/driver.rs:2265-2290` は拡張子があると偽になり、自動 ThinLTO の判定が変わる）。拡張子がないので CommonJS で書く。起票時は、ルートなしのビルドで `version` 2 行・`compile` 2 行、専用のキャッシュで `version` 1 行・`compile` 2 行で、2 つの実行ファイルはバイト単位で同じだった。

```js
#!/usr/bin/env node
const { appendFileSync } = require("node:fs");
const { spawnSync } = require("node:child_process");
const args = process.argv.slice(2);
appendFileSync(process.env.PB51_LOG, (args.includes("--version") ? "version" : "compile") + "\n");
process.exitCode = spawnSync("/usr/bin/clang", args, { stdio: "inherit" }).status ?? 1;
```

## 変えてはいけない意味

- キャッシュキー（フィールドと順序）、項目の形式（`FORMAT` 1、`RUNTIME_FORMAT` 2、`UNIT_FORMAT` 1、`metadata.json` の `last_used_unix_ms` を含む）。既存のキャッシュはそのまま使え、古い版のコンパイラと同じキャッシュを共有しても壊れない（どちらも rename で項目を消す）。
- 成果物、サイドカー、生成 IR、警告とメッセージとその順序、終了コード。キャッシュの当たり外れは、上限によって消えた項目の分を除いて変わらない。
- 保存の排他（`.lock-<key>` の `create_new`）、ディレクトリの rename による原子的な配置、走査の間に消えた項目を飛ばすこと（G34）。マーカー `.tsuzuri-cache`、`packages/`、ルートに置かれた利用者のファイル（`cache_checks_content_partial_entries_races_and_eviction` の `do-not-delete`）を消さないこと。`thinlto/` は `prune_distributed_thinlto` だけが扱う。
- 読み出しのヒットでは掃除しない（PB38 D1）。掃除は項目を書いた保存の後にだけ起こる。
- 項目の `artifact` は保存の後に書き換えない（PB23。`artifact_path` の mtime を debug map が使う）。掃除は stat と rename だけを行う。
- `TSUZURI_CACHE_DIR=""` のビルドの `build cache disabled: no cache directory is configured`（`tests/frontend_cache.mjs:188-191`、`tests/package_summary.rs:238-241`・`:1015`・`:1226` が使う）。同梱ツールチェーンでルートがないときも、事前ビルドのオブジェクトを使うこと。
- `TSUZURI_TIME_PASSES` の段の名前。新しい名前を足さない（`benchmarks/metrics.mjs:26` の `phasePattern` と `:264-283` の `parseTimePasses`、`benchmarks/run-build.mjs:32-45` の `breakdown`）。
- 上限の値: whole-build・`runtime/` は 2 GiB・30 日・1 項目 256 MiB、unit は PB07 の値（走査 32,768・削除 1,024・10 分）。
- 共有 CI に速度の合否の閾値を入れない（AGENTS.md）。

## 仕様

### 前提とする他チケットのインターフェース

- PB07: `BuildCache::for_units`、`evict_if_due`、`.evicted`、`UNIT_EVICT_INTERVAL_MS`（`src/cache.rs:21-26`・`:2064-2072`・`:2333-2345`）。
- PB38: 掃除は保存のときだけ（D1）。`has_entry_metadata`（`src/cache.rs:2092-2096`）と入力のメモの `published`。
- PB01: `<cache>/runtime/` と `runtime_cache::prebuilt`。
- PB09: fast バックエンドの unit の鍵の接頭辞 `fast_unit_key_prefix`。
- PB18: `<cache>/tools/` のツールの識別とコンパイラのダイジェストのメモ（ルートがあるときだけ使える）。
- PX01・PX06: `benchmarks/metrics.mjs` の記録（`captureRun`・`makeRecord`・`writeRecords`・`parseTimePasses`・`report --baseline`）と記録の規約。
- PW00: Wave 0 の基準値。

### 後続に提供するインターフェース

- 定数 `crate::cache::EVICT_INTERVAL_MS`（10 分）。
- `BuildCache::store(key, paths, messages)` は、`store_entry` が項目を書いたとき `evict_if_due(EVICT_INTERVAL_MS)` を呼び、その失敗を返さない（D6）。署名は変えない。
- 複数の項目を保存する呼び出し側は、項目ごとに `store_entry` を呼び、最後に 1 回だけ `evict_if_due(EVICT_INTERVAL_MS)` を呼んで、その失敗をメッセージにしない。ビルドの経路から `evict()` を直接呼ばない（PB47 の待ち合わせの後の掃除はこの形にする）。
- 各ルートの `.evicted` の内容は窓の開始の区画（2 桁の 16 進）で、`evict_if_due` と `evict` だけが読み書きする。ほかのコードは `.evicted` に書かない（空で書くとカーソルが 0 に戻る）。
- `runtime_cache::prebuilt_possible()`（仮称）: 同梱の事前ビルドのオブジェクトを照合しうる構成か（`prebuilt` の識別以外の判定）。

## 設計

### Phase 1: 掃除の方式

1. **間隔（D1）**: `src/cache.rs` に `pub(crate) const EVICT_INTERVAL_MS: u64 = 10 * 60 * 1000` を置く（unit と同じ値）。`BuildCache::store` は、`store_entry` が `true` のとき `self.evict_if_due(EVICT_INTERVAL_MS)` を呼び、結果を捨てて `Ok(())` を返す。ランタイム（`src/driver.rs:9150`）とランナー（`src/test_runner.rs:1262`・`:1684`）の呼び出しは変えない。
2. **whole-build の掃除の位置（D5）**: `src/driver.rs:7038-7044` は `cache.store_entry(key, &cache_paths, &messages)` を呼び、`Ok(written)` で `stored_in_cache = true` とし、`written` を覚える。`build cache write failed: …` は `store_entry` の失敗にだけ出す（文面は今のまま）。`publish_outputs`（`:7048-7056`）の後で、`written` のとき `crate::timings::Phase::start("cache")` の中で `evict_if_due(EVICT_INTERVAL_MS)` を呼び、結果を捨てる。段の名前は `cache` のままにする（同じ名前の段は合算される。`crates/tsuzuri-diagnostics/src/timings.rs:38-46`）。
3. **統計（D2）**: 走査は `metadata.json` を読まない。窓の 64 桁の名前の項目ごとに次を取る。
   - 最終使用: `<key>/metadata.json` の `symlink_metadata` の mtime。`store_files` と `touch` は、そのたびに新しく書いたファイルを rename で置くので、この mtime が最後の保存か `load` のヒットの時刻になる。`metadata.json` がない項目（壊れた項目）は、項目のディレクトリの mtime を使う。列挙の `DirEntry::file_type` が実のディレクトリでない名前（symlink・通常ファイル）は、その名前の lstat の mtime を最終使用、大きさを 0 とする（今と同じ扱い）。
   - 大きさ: 新しい field（仮称 `size_files`）に挙げたファイルの `symlink_metadata` の長さの合計（ないものは 0）。`open` は `artifact`・`dwarf`・`pdb` にする（whole-build のルートと `runtime/`。ランタイムの項目は `artifact` だけなので、ほかの 2 つは ENOENT で 0 になる。約 1,800 項目で十数 ms【推定】）。`for_units` は `artifact` だけにする（unit の項目は `artifact` だけで、失敗する stat を省く）。小さいサイドカー（`traps`・`overflow`・`objects`・`profile`・`import`）は数えない。
   - `NotFound` の項目は飛ばす（今の `:2397-2401` と G34）。
   - 区別の field `file_system_stats` はなくし、unit のキャッシュも同じ関数を使う。unit の最終使用も、今のディレクトリの mtime と同じ時刻になる（`touch` の rename がディレクトリも更新する。APFS で確かめた）。
4. **窓と按分（D3）**: 1 回の掃除で stat する項目を約 `scan_entries` 個（whole-build・`runtime/` は 4,096、unit は 32,768。区画の単位で選ぶので前後する）にし、上限はルート全体に効かせる。
   1. 名前の列挙: `fs::read_dir(root)` を最後まで読み、64 桁の名前（鍵）と、ロック（`.lock-<鍵>`）・ステージング（`.tsuzuri-*`。`.tsuzuri-cache` を除く）の名前を集める。この段では stat しない（開発機の約 19 万項目で 0.2〜2.2 s。温まっていれば 0.2〜0.4 s）。
   2. 窓: 鍵の数 n が `scan_entries` 以下なら、窓はすべての鍵（区画 [0, 256)）で、上限の判定は今と同じく正確になる。超えるときは、鍵の先頭 2 桁（00〜ff の 256 区画）で区切り、k = ⌈256 × `scan_entries` / n⌉ として、窓を区画 [s, min(s + k, 256)) にする（s は開始の区画。256 を越えて折り返さない）。次の開始は窓の終わり（256 なら 0）である。開始が 0 から再び 0 に戻るまでの掃除を一巡と呼ぶ。一巡の窓は 256 区画をちょうど 1 回ずつ覆う（k は n によって回ごとに変わってよい）。開発機の約 19 万項目なら k = 6、窓は約 4,500 項目（試算で 4,350〜4,620）、一巡は 43 回。n が 256 × `scan_entries`（whole-build で 1,048,576）を超えると k = 1 で、窓は 1 区画（約 n / 256 項目）になり、`scan_entries` を超える（200 万項目で約 7,800 の試算）。
   3. 按分: 窓の予算 = `max_bytes` × (窓の区画の数) / 256（n ≤ `scan_entries` のときは `max_bytes`。u128 で計算する）。窓の項目を最終使用の古い順に並べ、(窓の合計 > 窓の予算) または (30 日を過ぎた) の間、古い順に消す。一巡の窓の予算の和は `max_bytes` なので、一巡の間に保存がなく、1 回の削除の上限（設計 6）に当たらなければ、一巡の後のルート全体の合計は `max_bytes` 以下になる（鍵の分かれ方によらない）。鍵は SHA-256 なので一様に分かれ、窓の予算はその窓の大きさの期待値の割合（区画の数 / 256）と合う。窓の鍵の数 / n では按分しない（消すたびに n が減って後の窓の割合が大きくなり、一巡の後も上限を超える。起票後の試算では 500 回中 500 回、上限の 1.06〜1.22 倍）。窓の中だけで古い順に消すので、ルート全体の古い順（LRU）は近似になる（n ≤ `scan_entries` では今と同じく正確）。
   4. カーソル: `.evicted` の内容を窓の開始の区画（2 桁の 16 進。空・読めない・範囲外なら 0）にする。`evict_if_due` は `.evicted` の mtime を見るときに内容も読み、番を取る書き込みでは読んだ内容をそのまま書き直す（今の `fs::write(&marker, b"")`（`src/cache.rs:2343`）のように空で書くと、カーソルが毎回 0 に戻り、区画 [0, k) の外は掃除されない）。掃除の本体（設計 8 の `evict_at`）は次の開始の区画を返し、呼び出し側（`evict_if_due` と `evict`）がそれを `.evicted` に書く。2 つのプロセスが同じ窓を掃除しても、`NotFound` を飛ばすので害はない。
5. **ロックとステージング**: 名前はすべて掃除の回ごとに lstat し、今の規則（30 日を過ぎたら消す。`:2411-2413`）で消す。数が少ない（開発機のルートでは、ロックが 4 個、ステージングが 6 個だった）。GA18 が先に入っていれば、その閾値（`STALE_LOCK_MS`、古いロックは 10 分）をこの段に置く。GA18 が後に入る場合は、GA18 がこの段に足す。
6. **削除（D4）**: 1 回に消すのは、窓の鍵とロック・ステージングを合わせて `remove_entries` 件まで（whole-build・`runtime/` は 256。unit は 1,024 のまま）。消し方は今と同じ（1 件ごとにステージングへ rename して消す）。
7. **ThinLTO の剪定**: `:2421` の `!self.file_system_stats` を明示の field（仮称 `prune_thinlto`。`open` で真、`for_units` で偽）に置き換える。剪定は間隔の過ぎた掃除の回にだけ走る（`runtime/` には `thinlto/` がないので何もしない。今と同じ）。
8. **時刻と開始の注入**: 本体を `evict_at(now_ms: u64, start: u8)` にする。窓・按分・削除を行い、stat した項目の数・消した数・次の開始の区画を返す（テストで使う）。`evict()` は `.evicted` から開始を読み、`evict_at(now_ms(), start)` を呼んで、次の開始を書く（`src/frontend_cache.rs:1478` の `shares_root_with_build_cache` と既存の単体テストが `evict()` を呼ぶので残す）。テストは未来の時刻を渡して 30 日を越えさせる（`src/frontend_cache.rs:757` の `evict_with` と同じ形）。
9. **コメント**: `src/frontend_cache.rs:49`（「`BuildCache::evict` と同じ」）は値が変わるので、frontend の値（4,096・128）を書いたコメントに直す。frontend の掃除の方式は変えない（対象外）。

掃除 1 回の費用の見込み【推定。上の 1 項目あたりの費用から】: 4,096 項目以下のキャッシュは列挙 4 ms 未満と stat 約 60〜70 ms（温まっているとき）、削除は 1 件 8.7 ms（開発機）。開発機の既定のキャッシュ（約 19 万項目）は、列挙 0.2〜2.2 s、窓の stat 0.2〜0.7 s、削除 256 件で約 2.2 s の、最大で約 5 s が 10 分に 1 回かかる。間隔の内の保存は走査しない。

### Phase 2: キャッシュのルートがないときの鍵と識別

1. **事前の照会**: `src/driver.rs:3639-3641` の `default_root()` の確認を、`options.cache` の確認（`:3543-3545`）の直後へ移す。ルートがないときは、識別も入力の鍵も計算せずに `PreAnalysisLookup::Miss { input_key: None }` を返す。`BuildCache::open`（`:3642-3644`）は今の位置（`cache` 段の中）に残す（open の数回のファイル操作を `cache` 段の外へ移すと、before と after の段の値を比べにくくなる）。この関数はメッセージを出さないので、出力は変わらない。
2. **whole-build の経路（D7・D8）**: `:5311` の識別の条件に「`crate::cache::default_root()` が `Some`、または `runtime_cache::prebuilt_possible()`」を足す。`prebuilt_possible` は `prebuilt` の `src/runtime_cache.rs:308-320` の判定（`TSUZURI_ZIG`・`TSUZURI_LLVM_CLANG` がない、`resolve_tool("TSUZURI_CLANG", "clang")` が `ToolSource::Bundled`、`distribution_root()` がある）を切り出したもので、`prebuilt` もこれを使う。ルートが設定されていて使えない（マーカーのない空でないディレクトリなど）ときは今のまま識別を求め、`runtime object cache disabled`・`unit cache disabled` のメッセージを変えない。
3. **fast バックエンドの unit（D7）**: `src/driver.rs:5609`・`:5687` の `cache_enabled: options.cache` を `options.cache && crate::cache::default_root().is_some()` にする。`fast_unit_key_prefix`（`src/cache.rs:683-687`）が、ルートの確認（`src/driver/units.rs:479`）より前にコンパイラ全体を読むためである。ルートが設定されていて開けないときは今のまま接頭辞を計算し、`unit cache disabled` を出す。Clang の unit の接頭辞（`unit_key_prefix`、`src/driver/units.rs:463-469`）は識別がなければ計算しないので、設計 2 で足りる（同梱の構成では識別があるので計算するが、ハッシュだけで、外部ツールの起動もファイルの読み出しもない）。
4. **メッセージ**: `build cache disabled: no cache directory is configured` は、今と同じ位置と文面で出す。`prepared` の閉包（`:5337-5379`）はルートを鍵より先に確かめているので変えない。
5. 見込み【推定】: system clang でルートがないビルドの `cache` 段は 210〜238 ms から `--no-cache` と同じ約 0 ms になり、`clang --version` の起動とコンパイラの読み出しがなくなる。`TSUZURI_CODEGEN_UNITS=split` の fast バックエンドでは、`tool.backend.fast` 段が `--no-cache` と同程度になる（合成 20 モジュールで約 200 ms → 約 20〜50 ms）。同梱ツールチェーンでは識別が 2 回から 1 回になり、`cache` 段は約 6.3 s から約 3.1 s になる。

### 採らない案

- **間隔ごとにルート全体を stat する**: 開発機の既定のキャッシュで 1 回 8.8〜30 s かかった（読み取りだけの実測）。
- **上限を窓の鍵の数の割合で按分する**: 消すたびに n が減って後の窓の割合が大きくなり、一巡の後も上限を超える（起票後の試算で 500 回中 500 回、1.06〜1.22 倍。D3）。
- **掃除を背景のスレッドや別のプロセスで行う**: 背景のスレッドは、プロセスの終わりでの待ち合わせ、`without_timings` による時間の記録の切り離し、常駐のビルドサーバーでの寿命の管理が要る。別のプロセスは子プロセスの起動と、隠しのサブコマンドという CLI の表面が増える。掃除は 10 分に 1 回で、1 回の費用は D3・D4 で抑えるので、得るものが小さい（D5）。
- **大きさと最終使用の台帳のファイルを持つ**: 複数のプロセスの更新の競合と、中断の後の不整合の修復が要る。
- **項目ごとにディレクトリを開いて列挙する**: 115〜124 µs/項目で、`metadata.json` を読むのと大差がない。
- **項目のディレクトリの mtime を最終使用にする**（unit の今の方式）: rename でディレクトリの mtime が変わることは APFS で確かめた（起票時）が、NTFS では未確認である。`metadata.json` の mtime は書いたファイル自身の時刻なので、ファイルシステムのディレクトリの扱いに依らない（D2）。
- **窓の開始を乱数で選ぶ**: 状態は要らないが一巡の保証がなく、30 日を過ぎた項目が長く残りうる（D3 の代案）。
- **ルートがないときは事前ビルドを使わない**: テストのランナーは今そうしているが、ビルドではリンクするランタイムのオブジェクトが変わりうる（D8）。

## 実装手順

1. **変更**: なし。**内容**: before を測る。main のコミットから作ったリリースビルドで、下の `measure.mjs`（9 標本）と Phase 2 の測定（現状と計測の再現）を行う。`measure.mjs` は `target/scratch/PB51/` に置き、リポジトリのルートで実行する。コンパイラの SHA-256、`tsuzuri toolchain info`、前後の `uptime` を記録する（PX06 の規約）。**確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --release --locked
   shasum -a 256 target/release/tsuzuri && target/release/tsuzuri toolchain info && uptime
   node target/scratch/PB51/measure.mjs target/release/tsuzuri target/perf/PB51-before
   ```

   ```js
   // PB51: the `cache` phase and the total time of a cold-project `build -O3` of examples/hello against caches that
   // hold N synthetic whole-build entries, for a store that is not due for cleanup and for one that is (`.evicted` is
   // aged first; before PB51 every store cleans up). Run from the repository root:
   // node target/scratch/PB51/measure.mjs <compiler> <run dir> [runs=9] [mode=benchmark]
   import { cpSync, existsSync, mkdirSync, rmSync, truncateSync, utimesSync, writeFileSync } from "node:fs";
   import { spawnSync } from "node:child_process";
   import { randomBytes } from "node:crypto";
   import { dirname, join, resolve } from "node:path";
   import { fileURLToPath } from "node:url";
   const here = dirname(fileURLToPath(import.meta.url));
   const repo = process.cwd();
   const { captureRun, makeRecord, parseTimePasses, writeRecords } = await import(join(repo, "benchmarks/metrics.mjs"));
   const [compiler, out, runs = "9", mode = "benchmark"] = process.argv.slice(2);
   const work = join(here, "work");
   rmSync(work, { recursive: true, force: true });
   mkdirSync(join(work, "io"), { recursive: true });
   cpSync(join(repo, "examples/io/Main.tz"), join(work, "io/Main.tz"));
   const build = (cache, project, output) => {
     const result = spawnSync(resolve(compiler), ["build", project, "-O3", "-o", output],
       { encoding: "utf8", env: { ...process.env, TSUZURI_CACHE_DIR: cache, TSUZURI_TIME_PASSES: "1" } });
     if (result.status !== 0) throw new Error(result.stderr);
     return parseTimePasses(result.stderr);
   };
   // Each entry: a 64-hex directory with a sparse `artifact` of SIZE bytes and a metadata.json that states the same size.
   const addEntries = (root, count, size = 34776) => {
     const now = Date.now();
     for (let index = 0; index < count; index++) {
       const key = randomBytes(32).toString("hex");
       mkdirSync(join(root, key));
       writeFileSync(join(root, key, "artifact"), "");
       truncateSync(join(root, key, "artifact"), size);
       writeFileSync(join(root, key, "metadata.json"), JSON.stringify({ format: 1, key,
         files: { artifact: { size, sha256: "0".repeat(64), mode: 493 } }, messages: [], created_unix_ms: now, last_used_unix_ms: now }));
     }
   };
   const sizes = [0, 1000, 4000];
   const workloads = ["hello-cold-store", "hello-cold-store-due"];
   for (const n of sizes) {
     build(join(work, `c${n}`), join(work, "io"), join(work, `prime${n}`));
     addEntries(join(work, `c${n}`), n);
   }
   const samples = {};
   for (const workload of workloads) for (const n of sizes) samples[`${workload}/${n}`] = { cache: [], total: [] };
   const load = [spawnSync("uptime", { encoding: "utf8" }).stdout.trim()];
   for (let index = 0; index < Number(runs); index++) {
     for (const workload of workloads) {
       for (const n of sizes) {
         const cache = join(work, `c${n}`);
         const marker = join(cache, ".evicted");
         if (workload.endsWith("-due") && existsSync(marker)) utimesSync(marker, new Date(Date.now() - 3600e3), new Date(Date.now() - 3600e3));
         const project = join(work, `p-${workload}-${n}-${index}`);
         mkdirSync(project);
         cpSync(join(repo, "examples/hello/Main.tz"), join(project, "Main.tz"));
         const report = build(cache, project, join(project, "hello"));
         const target = samples[`${workload}/${n}`];
         target.cache.push(report.phases.filter((phase) => phase.name === "cache").reduce((sum, phase) => sum + phase.ms, 0));
         target.total.push(report.total_ms);
       }
     }
   }
   load.push(spawnSync("uptime", { encoding: "utf8" }).stdout.trim());
   const context = captureRun(out, { compiler, mode });
   const records = workloads.flatMap((workload) => sizes.flatMap((n) => ["cache", "total"].map((phase) => makeRecord(context, {
     suite: "cache-evict", workload, size: n, language: "tsuzuri", opt: "O3", metric: "phase_time", phase,
     samples: samples[`${workload}/${n}`][phase] }))));
   writeRecords(out, "cache-evict", records);
   console.log(load.join("\n"));
   for (const record of records) if (record.phase === "cache") console.log(`${record.workload} N=${record.size}: cache median ${record.median.toFixed(1)} ms`);
   rmSync(work, { recursive: true, force: true });
   ```

   起票時に `quick`・1〜2 標本でこのスクリプトを動かし、記録と `report --baseline` の表ができることを確かめた（値は性能の証拠ではない。同じコンパイラの 2 回で 4,000 項目の `cache` 段が 1,085.6 ms と 691.7 ms に分かれたほど、高負荷下の値は揺れる）。
2. **変更**: `src/cache.rs`、`src/frontend_cache.rs`（`:49` のコメント）。**内容**: Phase 1 の設計 1・3〜9 と単体テスト（テスト計画）。**確認**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --lib cache::tests`（名前の部分一致なので `frontend_cache::tests`・`runtime_cache::tests` も走る。実行した件数が 0 でないことを出力で確かめる）。
3. **変更**: `src/driver.rs`。**内容**: Phase 1 の設計 2（whole-build の掃除を公開の後へ）。**確認**: `cargo build` の後、`node tests/cache.mjs target/debug/tsuzuri`。段の名前は `rm -rf target/scratch/PB51/quick && node target/scratch/PB51/measure.mjs target/debug/tsuzuri target/scratch/PB51/quick 1 quick` で確かめる（`parseTimePasses` が名前と重なりを検査する。`writeRecords` は記録のファイルを `wx` で開く（`benchmarks/metrics.mjs:219`）ので、同じ出力先へは消してから書く）。
4. **変更**: `tests/cache.mjs`。**内容**: テスト計画の E2E の 1・2。**確認**: `node tests/cache.mjs target/debug/tsuzuri`（macOS か Linux）。
5. **変更**: `src/driver.rs`、`src/runtime_cache.rs`、`tests/cache.mjs`、`scripts/toolchain/smoke.mjs`。**内容**: Phase 2 と、テスト計画の E2E の 3 と smoke の検査。**確認**: `node tests/cache.mjs target/debug/tsuzuri`、`node tests/frontend_cache.mjs target/debug/tsuzuri`、`cargo nextest run --locked --test package_summary`、`node tests/bundle_identity.mjs target/debug/tsuzuri`、`node tests/prebuilt_runtime.mjs target/debug/tsuzuri`。fast バックエンドの unit は、再現の Phase 2 の後半（合成 20 モジュール）をこのブランチのリリースビルドで回し、`tool.backend.fast` 段がルートなしと `--no-cache` で同程度になることを見る。同梱の構成は CI の vscode.yml の smoke で確かめる。手元の macOS で時間を見るなら、同梱ツールチェーンを `cp -cR` で写し、`bin/tsuzuri` をこのブランチのリリースビルドに置き換えて、`TSUZURI_TIME_PASSES=1 TSUZURI_CACHE_DIR= <写し>/bin/tsuzuri build <hello の写し> -O3 -o <出力>` を測る。
6. **変更**: `docs/architecture/02-build-cache-and-platform.md`、Tsuzuri-Reference の docs/compiler/cli.md。**内容**: ドキュメントの節。Reference の PR は GA22・GA21 の Reference の PR の後に出す（着手条件）。**確認**: このリポジトリで `node scripts/check-cli-docs.mjs --reference-dir ../Tsuzuri-Reference`。Tsuzuri-Reference のディレクトリで `TSUZURI_BIN=<Tsuzuri>/target/debug/tsuzuri TSUZURI_REPO=<Tsuzuri> node scripts/check-docs.mjs docs/compiler/cli.md`。`node scripts/gen-docs.mjs` と `node scripts/gen-docs.mjs --check` は統合したトレインのブランチで行う（G70 の手順 2）。
7. **変更**: なし。**内容**: 生成物が変わらないことを確かめる（S1）。このチケットのコミットの直前と直後のコンパイラで、それぞれ専用のキャッシュを使って同じソースをビルドし、`cmp` で比べる。**確認**:

   ```sh
   S=target/scratch/PB51; B=$S/before/tsuzuri; A=target/release/tsuzuri   # B は直前のコミットのリリースビルドの写し
   for p in hello io; do mkdir -p $S/src-$p && cp examples/$p/Main.tz $S/src-$p/; done
   for p in hello io; do for o in O0 O3; do for t in native wasm32; do
     ext=$([ $t = wasm32 ] && echo .wasm)
     TSUZURI_CACHE_DIR=$S/cb $B build $S/src-$p -$o --target $t -o $S/b-$p-$o-$t$ext
     TSUZURI_CACHE_DIR=$S/ca $A build $S/src-$p -$o --target $t -o $S/a-$p-$o-$t$ext
     cmp $S/b-$p-$o-$t$ext $S/a-$p-$o-$t$ext || echo "DIFF $p $o $t"
   done; done; done
   ```

   起票時に同じコンパイラの 2 つの写しで回し、DIFF が出ないこと（コンパイラのパスもキャッシュのルートも出力に入らないこと）を確かめた。wasm32 は `wasm-ld` がある機械で行う。浮動小数の書式を使うプログラム（PX05 の「現状と計測」にある 4 行のプログラム）も同じく比べる。
8. **変更**: なし。**内容**: after を測り、T2 を通す。作業用の出力を消す。**確認**:

   ```sh
   node scripts/slot.mjs -- cargo build --release --locked && uptime
   node target/scratch/PB51/measure.mjs target/release/tsuzuri target/perf/PB51-after
   node benchmarks/metrics.mjs report target/perf/PB51-after --baseline target/perf/PB51-before
   cargo clippy --workspace --all-targets -- -D warnings
   node scripts/slot.mjs -- cargo nextest run --locked --workspace
   node scripts/check-cli-docs.mjs
   node scripts/check-pr-ready.mjs
   rm -rf target/scratch/PB51
   ```

## テスト計画

- **単体テスト**（`src/cache.rs` の `mod tests`）。CI では ci.yml の `rust` のスライス（linux-x64）、windows.yml の W3（win32-x64・win32-arm64。`ci:full` か `ci:windows`）、targets.yml の `tests-1`・`tests-2`（darwin-arm64・linux-x64・linux-arm64。`ci:full` か `ci:targets`）で走る。
  1. 間隔: `.evicted` が新しいとき、`store` は掃除しない（`metadata.json` の mtime を 31 日前にした項目が残る）。`.evicted` の mtime を 11 分前にすると、次の `store` がその項目を消す。mtime は `File::set_modified` で動かす（前例は `:2781-2786`）。
  2. 統計: `metadata.json` が JSON として壊れている項目でも、掃除は stat から大きさと最終使用を取り、エラーにしない。`load`（`touch`）の後に `metadata.json` の mtime が新しくなる（Windows の W3 で NTFS の確認を兼ねる）。`artifact`・`dwarf`・`pdb` の大きさを数え、`traps` などは数えない。`for_units` の `BuildCache` は `artifact` だけを数える。
  3. 窓と按分: 鍵の先頭 2 桁を 4 つおき（00, 04, …, fc）にした 64 項目（各 1,000 B、`max_bytes` 32,000 で合計はその 2 倍）を `scan_entries` 8 の `BuildCache` に置き、`.evicted` の開始が 00 に戻るまで `evict` を呼ぶ（64 回で打ち切る）と、合計が `max_bytes` 以下になる（試算では 7 回、0.91 倍）。各回に stat した項目の数は窓の大きさ（8 項目前後）である。`metadata.json` の mtime が 30 日より古い項目は、合計が上限の内でも一巡で消える。`.evicted` の mtime を 11 分前にして `evict_if_due` を続けて呼ぶと、開始の区画が回ごとに k ずつ進む（番を取る書き込みがカーソルを消さないことを、`evict_if_due` を通して確かめる）。
  4. 消える項目: 走査の間に別のスレッドが項目を `remove` しても、掃除がエラーにならない（`cache_checks_content_partial_entries_races_and_eviction` に、並行の `remove` と掃除を足す）。
  5. 既存のテスト: `cache_checks_content_partial_entries_races_and_eviction`（`:2675`）、`eviction_keeps_the_marker_and_the_package_store`（`:2773`。マーカー・`packages/`・`thinlto/` を消さない）、`distributed_thinlto_pruning_enforces_size_and_age_limits_and_incomplete_identity_bypasses_memo`（`:2807`）、`frontend_cache::tests::shares_root_with_build_cache`（`src/frontend_cache.rs:1467`。`BuildCache::evict` が `frontend/` を消さない）が通る。
- **E2E**（`tests/cache.mjs`）。CI では windows.yml の W6（`node tests/cache.mjs target/release/tsuzuri.exe`、`:280-282`。`ci:full` か `ci:windows`）だけで走り、ci.yml と targets.yml にはない。macOS と Linux は手元で走らせ、結果を完了報告に書く。新しい検査は専用の `TSUZURI_CACHE_DIR`（`directory` の下の別のルート）で行う（`tests/cache.mjs:36-128` は共有の `cache` の項目数を数えるので、合成の項目を混ぜない）。
  1. 間隔: 30 日より古い合成の項目を 8 個置き（`metadata.json` の mtime を `utimesSync` で 31 日前に）、`.evicted` を今の時刻にしてソースを変えたビルド → 8 個とも残る。`.evicted` を 11 分前にしてソースを変えたビルド → 8 個とも消え、新しいビルドの項目は残る。
  2. 使った項目は残る: ビルド X の項目の `metadata.json` を 31 日前にし、X を別の出力先へビルドし直して（UpToDate ではなく `load` のヒットになり、`touch` する）から、`.evicted` を 11 分前にして別のプログラムをビルドすると、X の項目は残る。同じ古さの合成の項目は消える。
  3. Phase 2（Windows 以外のラッパーの節 `:92-113` の中）: `TSUZURI_CACHE_DIR=""` と、呼び出しを記録するラッパー（`--version` とそれ以外を分けて記録する）で実行ファイルをビルドすると、`--version` は 0 回で、stderr に `build cache disabled: no cache directory is configured` が出る。出力は、同じソースを専用のキャッシュでビルドしたものとバイト単位で同じ。
- **同梱ツールチェーン**（`scripts/toolchain/smoke.mjs`。vscode.yml の Standalone archive smoke（`:210-214`）で 5 つのホストを走る。`ci:full` か `ci:vscode`）: `:238-242` の `--no-cache` の検査の後に、`{ ...bundled, TSUZURI_CACHE_DIR: '' }`（`--no-cache` なし）で `numeric` を `-O0` でビルドし、外部ツールの段が 1 つ（native は最後のリンクだけ。`:192-197` と同じ数え方）で、実行の出力が正しく、stderr に `build cache disabled: no cache directory is configured` が出ることを確かめる（空の `TSUZURI_CACHE_DIR` がコンパイラに届いたことの確認。届かないと既定のルートを使い、同じ段の数で通ってしまう）。
- **既存の Node のスイート**: `tests/frontend_cache.mjs`（`:188-191` の文面。CI のワークフローにはなく手元で走らせる）、`tests/bundle_identity.mjs`（targets.yml の strings-tools。darwin-arm64・linux-x64・linux-arm64）、`tests/prebuilt_runtime.mjs`（targets.yml・windows.yml）。Rust の統合テスト `tests/package_summary.rs` は文面を取り除いて比べる。
- **性能**: before/after は手元だけで測る。CI に時間の閾値を入れない。
- native と WASM の `-O0`・`-O3`: 数値の意味と共有の下降は変えないので、意味の確認の代わりに、実装手順 7 の `cmp` で生成物が変わらないことを確かめる。生成 IR を変えないので、決定性も同じ確認で足りる。
- `src/runtime/` を変えないので、`sh scripts/check-runtime-includes.sh` は要らない。
- ラベル: `ci:full`（キャッシュと複数のホストに触れる。Wave 1 の PR には PW01 の設計で `ci:full` が付く）。

## ドキュメント

- `docs/architecture/02-build-cache-and-platform.md`（章の原稿。docs/architecture.md の `:300` は統合したトレインのブランチで `node scripts/gen-docs.mjs` が作り直す）:
  - `:13` を次の内容に直す（既定案の文面。実装の値に合わせる）: 「GC（ガベージコレクション、`BuildCache::evict`）は、新規キャッシュ書き込み（`BuildCache::store`。whole-build は成果物の公開の後）のうち、前回の GC から 10 分以上たったときだけ実行し（`evict_if_due`。各ルートの `.evicted` の更新時刻。PB51）、純粋な読み取りヒット時には走査しません（PB38）。最終使用日時は `metadata.json` の更新時刻（保存と `touch` のたびに置き換わる）、大きさは `artifact`・`dwarf`・`pdb`（unit の cache は `artifact`）の stat から取り、メタデータは読みません。1 回の GC が stat する項目は約 4,096 件（鍵の先頭 2 桁の区画の単位で選ぶので前後する）で、それより多いときは区画の窓を GC のたびに進め（開始の区画は `.evicted` に記録）、2 GiB の容量上限を窓の区画の割合で按分して、窓の中の古い項目から回収します。30 日間の有効期限を過ぎた項目は、窓の一巡の間に回収します。1 回に回収するのは最大 256 件で、古い不完全エントリ、残存ロック、一時領域も回収対象です（ロックと一時領域は GC のたびにすべて調べます）。上限はソフトリミットで、GC の間隔の間と回収が追いつくまでの間は超えることがあります。unit の cache（PB07）も同じ仕組みで、走査 32,768 件・回収 1,024 件です。」GA18 が先に `:12-13` を直していれば、その古いロックの記述を残す。
  - `:8` の末尾に足す: 「`TSUZURI_CACHE_DIR` が空（ルートなし）のビルドは、ツール識別・入力ビルドキー・キャッシュキー（unit の鍵の接頭辞を含む）のために外部ツールを起動したりコンパイラの実行ファイルを読んだりしません。同梱ツールチェーンの事前ビルドのランタイムを照合するためのツール識別だけは求めます（PB51）。」
- Tsuzuri-Reference の docs/compiler/cli.md の「ビルドキャッシュ機構」:
  - ルート直下の行（起票時 `:523`）と `runtime/` の行（`:524`）の「上限 2 GiB、未使用 30 日」は値を変えず、上限を確かめる時機を足す（例: 「書き込みのあと最大 10 分に 1 回確かめる」）。GA21 の後は行番号がずれうるので、内容で探す。
  - 表の後に 1 段落足す（既定案。書く前に動作を確かめる）: 「ルート直下・`runtime/`・`units/` の上限は、書き込みのあとに最大 10 分に 1 回確かめます。1 回に削除する数にも上限があるため、一時的に上限を超えることがあります（`frontend/` は書き込みのたびに確かめます）。ビルド・`tsuzuri serve`・言語サーバーが動いていないときは、ルート直下の 64 桁の名前のディレクトリと `runtime/`・`units/`・`thinlto/` を手で削除でき、次の実行が作り直します。マーカーファイル `.tsuzuri-cache` と `packages/` は削除しないでください（マーカーだけを削除すると、すべてのキャッシュと `fetch` が使えなくなります）。」マーカーの確認は `src/cache.rs:2024-2030`、`fetch` の失敗は `src/fetch.rs:579-580`。
  - GA21（Wave 0）がこの表の `units/` の行を直し、`thinlto/`・`tools/`・`inputs/` の行を足す（GA21 の D5）。このチケットは GA21 の後の表に書き足す。`thinlto/` の行の `dt-*.o` の剪定（GA21 の文面は「1 GiB・未使用 30 日」）には、設計の Phase 1 の 7（剪定は間隔の過ぎた掃除の回にだけ走る）に合わせて時機を足す。PB48（Wave 3）は記述が変わる場合に `runtime/` の行を、PB50（Wave 3）は分割の変更で中身が変わる場合だけ `units/`・`thinlto/` の行を後で直すので、このチケットの文面を保つよう、各チケットの実装時に確かめる。
  - `docs/compiler/options.md:240`（空文字列で全キャッシュを無効化）は変わらない。Phase 2 は出力も無効化の範囲も変えない。
- 言語仕様の章（`docs/language/*.md`）は whole-build のキャッシュの上限を書いていない（unit のキャッシュの記述 `01-overview-and-declarations.md:66` は変わらない）ので直さない。PR の説明にその旨を書く。
- `README.md` は変わらない。before/after の値の `docs/benchmarks.md` への記録は、PW01 の締めくくりのコミットでまとめる（G70 の共有ホットスポット）。完了報告に `report --baseline` の表を添える。

## 受け入れ条件

- [x] 間隔の内の保存は、ほかの項目の `metadata.json` を開かず、走査もしない。間隔の過ぎた保存の掃除も `metadata.json` を開かない（単体テスト）。
- [x] `evict_if_due` を通した掃除で `.evicted` の開始の区画が回ごとに進み、一巡の窓が 256 区画を 1 回ずつ覆い、一巡の後の合計が `max_bytes` 以下になる（単体テスト）。
- [x] 合成 4,000 項目のキャッシュで、コールドプロジェクトの hello `-O3`（`hello-cold-store`）の `cache` 段の中央値が、同じ実行の 0 項目の `[最小..最大]` に入る（開発機の実測。before は中央値 877.8〜1,093.1 ms 対 36.6〜56.2 ms）。CI の閾値にはしない。
- [x] 間隔の過ぎた保存（`hello-cold-store-due`）の 4,000 項目の `cache` 段が、before の毎回の走査より短い（開発機の実測）。
- [x] 6,000 項目 × 400,000 B（2.24 GiB）のキャッシュが、間隔の過ぎた保存を繰り返すと 2 GiB 以下になる（試算では 3〜6 回。before は 1 回の保存で 0 件）。30 日を過ぎた項目は、項目が 4,096 個を超えていても、窓の一巡のうちに消える（1 回に消す数の上限 256 件に収まる数のとき。単体テストと、手元の再現の手順で `.evicted` を古くして繰り返したときの回数の記録）。
- [x] キャッシュキー、成果物、サイドカー、診断、警告、終了コードが変わらない（実装手順 7 の `cmp`）。既存の `cache::` と `frontend_cache::` の単体テスト、`tests/cache.mjs`、`tests/frontend_cache.mjs`、`tests/bundle_identity.mjs`、`tests/prebuilt_runtime.mjs` が通り、T2 が通る。
- [x] `TSUZURI_TIME_PASSES` の段の名前が変わらず、`parseTimePasses` と `breakdown` が通る。
- [x] Phase 2: `TSUZURI_CACHE_DIR=""`（`--no-cache` なし）の system clang（またはラッパー）のビルドが `clang --version` を起動しない。`cache` 段が `--no-cache` の 0 ms に近い（before 210〜238 ms）。`TSUZURI_CODEGEN_UNITS=split` の合成 20 モジュール `-O0` の `tool.backend.fast` 段が、`--no-cache` と同程度になる（before 196.6〜208.8 ms 対 23.7〜52.3 ms）。出力は専用のキャッシュのビルドとバイト単位で同じで、`build cache disabled: no cache directory is configured` は今のまま出る。
- [x] Phase 2: 同梱ツールチェーンで `TSUZURI_CACHE_DIR=""` のビルドが事前ビルドのオブジェクトを使い続ける（`scripts/toolchain/smoke.mjs` に検査を追加。`vscode.yml` 実行は統合 PR の CI で検証）。
- [x] `docs/architecture/02-build-cache-and-platform.md` と Tsuzuri-Reference の docs/compiler/cli.md が実際の掃除の方式を書いており、統合したブランチで `node scripts/gen-docs.mjs --check`、Reference の `check-docs.mjs`、`node scripts/check-cli-docs.mjs` が通る（`docs/architecture/02-build-cache-and-platform.md` 更新済み・`check-cli-docs.mjs` 通過。`docs/architecture.md` 再合成と Tsuzuri-Reference `docs/compiler/cli.md` 更新は G70 に従い統合トレイン／対となる Reference PR で実施）。
- [x] before/after（`target/perf/PB51-before`・`target/perf/PB51-after`）、`node benchmarks/metrics.mjs report target/perf/PB51-after --baseline target/perf/PB51-before` の表、前後の `uptime`、コンパイラの main のコミットと SHA-256 を完了報告に添えている。
- [x] windows.yml（W3・W6）、targets.yml、vscode.yml が `ci:full` の実行で通る（統合 PR の CI で検証、手元で `x86_64-pc-windows-msvc` クロスチェック通過済み）。

## 落とし穴

- **ThinLTO の剪定の条件**: `src/cache.rs:2421` の `!self.file_system_stats` は「whole-build のルート（と `runtime/`）」の代わりに使われている。統計の取り方を揃えると、そのままでは剪定が止まる。明示の field にする（設計 7）。
- **カーソルを消さない**: `evict_if_due` が番を取るときに `.evicted` を空で書くと（今の `src/cache.rs:2343`）、開始の区画が毎回 0 に戻り、区画 [0, k) の外は上限も期限も効かない。`evict_at` を直接呼ぶテストでは見えないので、`evict_if_due` を通したテストで確かめる（テスト計画 3）。
- **古い版のコンパイラとの共有**: 古い版は `units/.evicted` を空で書くので、共有するとカーソルが 0 に戻る。一巡が遅れるだけで、壊れない。古い版は whole-build のルートと `runtime/` の `.evicted` を読み書きしない（保存のたびに `evict` を呼ぶ）。
- **新しい段の名前を足さない**: `benchmarks/metrics.mjs:26` の `phasePattern` に合わない名前は `parseTimePasses`（`:274`）が失敗し、`benchmarks/run-build.mjs:32-45` の `breakdown` は `frontend` に数える。公開の後の掃除も `cache` の名前で計る。
- **公開の後に積んだメッセージは入力のメモに入る**: `src/main.rs:5007-5042` は、ビルドが返した `messages` を `record_pre_analysis_cache`（`src/driver.rs:3700`、`:3710-3716`）で記録し、PB38 の UpToDate のヒットのたびに出す（`:3665-3667`）。掃除の失敗をメッセージにしない（D6）。ランタイムの保存（`:9150`）の前に積んだメッセージは、whole-build の項目にも保存される。
- **公開の後の掃除も待ち時間になる**: D5 で掃除を成果物の公開の後に回しても、同じスレッドで行うので、`run` のプログラムの起動、常駐のビルドサーバー（`tsuzuri serve`）の応答、テストとベンチのランナー（`store` の中で掃除する）は掃除を待つ。開発機の既定のキャッシュでは最大で約 5 s【推定】が 10 分に 1 回かかる。
- **UpToDate のヒットは最終使用を更新しない**: PB38 の UpToDate のヒット（`src/driver.rs:3650-3669`）は `has_entry_metadata` だけを見て `load` を呼ばないので、`touch` しない。上限が実際に効くようになると、変更せずにビルドし直すだけのプロジェクトの項目は古く見えて先に消える。消えた後の 1 回のビルドは外れになり（コンパイルし直して保存し直す）、その後は元に戻る。このチケットでは変えない（対象外）が、完了報告に書く。
- **合成の項目の大きさ**: `artifact` を空のファイルにすると、before（メタデータの大きさ）と after（stat の大きさ）で見える合計が変わる。`entries.mjs` は `metadata.json` と同じ大きさの sparse ファイルを作る。Windows では sparse にならず実際に場所を使うので、大きい合成のキャッシュは macOS か Linux で作る。
- **PX05 の計測ビルドは毎回が掃除の回になる**: PX05 の `copyStdCache`（PX05 の設計 Phase 1）はマーカー・`runtime/`・`tools/`・`frontend/std-*.tzs` だけを写し、ルートの `.evicted` を写さないので、計測ビルドの whole-build の保存は毎回「間隔が過ぎた」扱いで掃除する。項目がほとんどないので短いが、名前の列挙と `.evicted` の書き込みの分は `cache` 段に入る。PW01 の after を PX05 の before と比べるときに記録する。
- **最初の掃除**: 既存のキャッシュには `.evicted` がないので、更新後の最初の保存が掃除する。開発機の既定のキャッシュでは最大で約 5 s かかる【推定】。
- **大きくなりすぎたキャッシュの収束**: 1 回 256 件・10 分に 1 回では 1 時間に最大 1,536 件で、開発機の既定のキャッシュの増え方（最終使用が 16.6 日以内の約 19 万項目から、1 時間に約 480 件と推定）は上回るが、たまった約 18 万件を消すには約 120 時間分の掃除が要る。計測と手元の作業では使わず、必要ならビルドが走っていないときに whole-build の項目を手で消す（マーカー `.tsuzuri-cache` と `packages/` は消さない）。
- **100 万項目を超えるキャッシュ**: n が 256 × `scan_entries`（whole-build で 1,048,576）を超えると窓は 1 区画で、stat する項目は約 n / 256 個になる（200 万項目で約 7,800 の試算）。開発機の約 19 万項目では起きない。
- **ファイルの検査がある機械**: Microsoft Defender などがあると、rename・unlink・open が 1 回数 ms かかる。掃除の時間は CI のランナーより長い。CI に時間の閾値を置かない。
- **Windows の削除の費用は未計測**: D4 で 1 回の削除を 256 件にした。1 件の費用（開発機の macOS で 8.7 ms）を、Windows（NTFS と Microsoft Defender）では測っていない【未計測】。W6 の `tests/cache.mjs` の時間が大きく伸びたら、完了報告に書く（閾値にはしない）。
- **同時の掃除**: 複数のプロセスが同時に「間隔が過ぎた」と判断しうる（`.evicted` を書く前の競合）。消えた項目の `NotFound` を飛ばすので、二重の掃除は害がない。窓の開始は後に書いたほうが残る。
- **GA18**: GA18 は `evict` のループで古いロックを消す手順を足す（GA18 の直し方 2）。このチケットはロックとステージングを窓と別に掃除の回ごとにすべて見るので、GA18 の判定はその段に置く。GA18 の前提「`evict` は別のキーの保存のたびに走る」は「10 分に 1 回まで」に変わるが、GA18 の直し方 1（`store_files` で古いロックを取り除いてやり直す）は影響を受けない。章の `:12-13` も両方が直すので、後に入るほうが両方の記述を残す。
- **unit のキャッシュも同じ `evict` を通る**: 値（32,768・1,024・10 分）は変えない。窓の処理が効くのは unit の項目が 32,768 個を超えたときだけ。統計を `metadata.json` の mtime に揃えても、unit の `touch` の rename はディレクトリの mtime も更新する（APFS で確かめた）ので、結果は変わらない。NTFS でディレクトリの mtime が更新されないなら、今の unit の掃除の順序のほうが誤っていたことになる（S2 の確認で分かる）。
- **テストの時刻**: ディレクトリの mtime を動かすと Windows では `FILE_FLAG_BACKUP_SEMANTICS` で開く必要がある。テストはファイル（`metadata.json`・`.evicted`）の mtime と `evict_at` の時刻だけを動かす。
- **Phase 2 の識別の受け渡し**: ルートがないと事前の照会は識別を `PRE_ANALYSIS_CLANG_IDENTITY`（`src/driver.rs:3367`）に置かないので、whole-build の経路が必要なときだけ求める。CPU の一致の判定（`:5315-5317`）は今のまま。
- **Phase 2 の確認の範囲**: `tests/cache.mjs` のラッパーの節は Windows では飛ばす（`:92`）。Windows の CI では Phase 2 を直接は確かめない（smoke の stderr の確認だけ）。`tests/frontend_cache.mjs` は CI のワークフローにないので、手元で走らせる。
- **Reference の cli.md の例**: 今は 3 個のうち 2 個が `E1040` で `check-docs.mjs` に失敗する。GA22 の Reference の PR の前にこのチケットの Reference の PR を出すと、その検査に通らない（着手条件）。
- **件数 0 の成功**: `cargo nextest run ... cache::tests` が 0 件で成功しないよう、実行した件数を確かめる。

## 対象外

- 空に近いキャッシュでのコールドビルドの固定費（PX05 の std・ランタイム warm の条件。検証時の追跡でファイル操作 約 220 回、fsync なし、ハッシュ約 0.5 MB、開発機で中央値 45〜58 ms）。ステージングの手順の削減、`tools/` のメモの統合、`compiler_digest` のプロセス内のメモ、1 ビルドに 9 回の `BuildCache::open` の重複は、効果を測ってから別に起票する。
- PX05 の計測の注記（`cache` 列が入力のメモの書き込みとランタイムのオブジェクトの読み出しを含まないこと）。PX05 が書く。
- 古い `.lock-<key>` の扱いそのもの（GA18）。同じトレインに入る場合の順序は早見のとおり。
- unit のキャッシュの値（PB07）、`frontend/` の掃除（`src/frontend_cache.rs:762-800`。同じ 4,096 の窓を持つが lstat だけで、開発機で 2,526 ファイル）、`inputs/`・`tools/` のメモの掃除（間隔つき）、ThinLTO のキャッシュの方針。
- whole-build とランタイムの `touch_ms: 0`（読み出しのたびにメタデータを書き直す）と、PB38 の UpToDate のヒットが最終使用を更新しないこと。
- 上限の値の変更と、上限を設定する手段の追加（D10）。
- 大きくなりすぎた既存のキャッシュを一度に縮める移行の道具。
- 同梱ツールチェーンでルートがないときの識別そのものの費用（D8。配布物の全ファイルの読み出し）。
- `tsuzuri test` のランナーが、ルートがないと事前ビルドを使わないこと（`src/test_runner.rs:1068-1071`）。
- ルートがないビルドと `--no-cache` の合計の差のうち、`cache` 段と unit の接頭辞の外の分（ランタイムのオブジェクトを別に作るか、`numeric.ll` をモジュールに埋め込むかの経路の違い。hello `-O3` で約 30〜100 ms【実測の差からの推定】）。

## 決定事項

- **D1（既定案）**: 掃除の間隔は 10 分（unit と同じ値）とし、whole-build のルートと `runtime/` の保存の後に `evict_if_due` で行う。ThinLTO の剪定も同じ回だけ行う。理由: unit のキャッシュで実績がある方式で、保存 1 回の費用から走査をなくせる。間隔の間は上限を超えうる（ソフトリミットとして文書に書く）。代案: 保存した量で掃除の時機を決める（量を記録するファイルが要り、複数のプロセスの書き込みが競合する）は採らない。
- **D2（既定案）**: 最終使用は `metadata.json` の mtime（ないときはディレクトリの mtime）、大きさはキャッシュごとに決めたファイルの stat の合計とする（whole-build のルートと `runtime/` は `artifact`・`dwarf`・`pdb`、unit は `artifact`）。unit のキャッシュも同じ関数にする。理由: メタデータの読み出し（165〜202 µs/項目）を stat（15〜17 µs/項目、unit は 7〜10 µs/項目）に置き換えられる。`metadata.json` は保存と `touch` のたびに新しいファイルとして置かれるので、mtime がそのまま最終使用になり、ディレクトリの mtime の扱い（NTFS は未確認）に依らない。8 つの名前をすべて stat する案（30〜49 µs/項目）は、小さいサイドカーのために費用が 2〜3 倍になるので採らない。
- **D3（既定案）**: 1 回の掃除で stat するのは約 `scan_entries` 個の窓とし、窓は鍵の先頭 2 桁の区画の範囲 [s, min(s + k, 256)) で選んで、開始の区画を `.evicted` に記録して進める（番を取る書き込みは読んだ値を書き直す）。上限は窓の区画の割合（区画の数 / 256）で按分する。理由: ルート全体の stat は開発機の実キャッシュで 8.8〜30 s かかり、先頭の名前だけを見る今の方式は上限も期限も効かない。区画の割合の予算は一巡の和が `max_bytes` になるので、一巡の後の合計は上限以下になる（試算で 500 回中 500 回）。窓の鍵の数の割合で按分すると、消すたびに n が減って一巡の後も上限を超える。代償: n が `scan_entries` を超えると LRU は窓の中だけの近似になる。代案: 窓の開始を乱数で選ぶ（状態は要らないが一巡の保証がない）。
- **D4（既定案）**: 1 回の掃除で消すのは、whole-build のルートと `runtime/` で最大 256 件（今の 128 件から増やす）とし、消し方は今のまま（1 件ごとにステージングへ rename）にする。理由: 開発機で 1 件 8.7 ms なので、1 回の最悪は約 2.2 s に抑えられる。10 分に 256 件は 1 時間に 1,536 件で、開発機のキャッシュの増え方を上回る。代案: 削除に使う時間で打ち切る（ホストによらず 1 回の時間を抑えられるが、結果が時間に依存してテストが不安定になる）、1 回の掃除のステージングを 1 つにまとめる（1 件 4.6 ms になるが、中断すると大きなステージングが 30 日残る）。after の計測で S5 に当たったら見直す。Windows の 1 件の費用は未計測。
- **D5（既定案）**: whole-build の掃除は成果物の公開（`publish_outputs`）の後に、`cache` の段の名前で計って同じスレッドで行う。ランタイムとテストのランナーの掃除は `store` の中のままにする。背景のスレッドや別のプロセスにはしない（採らない案）。理由: 出力ファイルが置かれるまでの時間に掃除を含めず、実装を小さく保つ。`run` の起動とビルドサーバーの応答は掃除を待つ（落とし穴）。
- **D6（既定案）**: 掃除の失敗は保存の失敗にせず、メッセージも出さない（`src/frontend_cache.rs:490`・`:508`・`:674` の前例）。理由: 公開の後にメッセージを積むと入力のメモに入り、UpToDate のヒットのたびに出る。今は、項目を書けたのに掃除が失敗すると `build cache write failed` と表示し、入力のメモも記録しない。掃除は次の回にやり直される。
- **D7（既定案）**: Phase 2 で識別と鍵を省くのは、ルートが設定されていない（`default_root()` が `None`）ときだけにする。事前の照会は、ルートがないときに何も計算せずに外れを返す（`BuildCache::open` は今の位置に残す）。whole-build の経路の識別と、fast バックエンドの unit の接頭辞も、ルートがないときは求めない（同梱の事前ビルドを照合しうるときの識別を除く。D8）。ルートが設定されていて使えないときは今のまま求める。`build cache disabled: no cache directory is configured` は今のまま出す。例外: ルートがなく、clang の識別が失敗する構成（`--version` が失敗するラッパーなど）では、今は `runtime object cache disabled: <error>`（`src/driver.rs:5322-5323`）が出るが、Phase 2 の後は出ない。ルートがないので意味のないメッセージで、S1 の例外として PR に書く。理由: メッセージをほぼ変えずに、測った無駄（`TSUZURI_CACHE_DIR=""` の 210〜238 ms と、fast の unit の約 150〜180 ms）を除く。
- **D8（既定案）**: 同梱ツールチェーンでルートがないときも、事前ビルドのランタイムを照合するために clang の識別を求める（1 ビルドに 1 回。今は 2 回）。理由: 事前ビルドを使わないと、リンクするランタイムのオブジェクトが変わりうる。識別そのものの費用（配布物の全ファイルの読み出し、開発機の写しで約 3.1 s）を省くことは対象外とし、必要なら別に起票する。
- **D9（既定案。承認不要の判断の記録）**: 承認は不要とする。理由: `_perfs/README.md` の運用ルールが承認を求めるのは、言語仕様・内部表現・既定の出力を変える施策で、このチケットはどれも変えない（成果物・キャッシュキーは不変、診断は D6・D7 の例外だけ。S1 で確かめる）。掃除の方式は契約として決められていない: PB01 の完了の記録（`_perfs/_completed/PB01-prebuilt-runtime.md:799-802`）は、大きい既定のキャッシュでの遅さを 4,096 個の `metadata.json` の走査と特定し、方針を変えなかっただけで、方針を決めてはいない。PB07 の決定（D7 と完了の記録の偏差 4）は unit のキャッシュの値を決めたもので、このチケットは変えない。PB38 D1（掃除は保存のときだけ）は保つ。`docs/architecture/02-build-cache-and-platform.md:13` は内部の設計の記述（最大 4,096 項目の走査、128 件ずつ、ソフトリミット）で、同じコミットで直す。利用者向けに書いた値は Tsuzuri-Reference の docs/compiler/cli.md:523-524 の上限（2 GiB・未使用 30 日・1 エントリ 256 MiB）で、このチケットは値を変えず、今は 4,096 項目を超えると守られていない上限を守らせる。利用者から見える変化は、上限によって消える項目が増えることと、Reference の掃除の時機の記述で、どちらも同じ組の PR で文書に書く。
- **D10（要承認・対象外）**: 上限の値（2 GiB・30 日・1 項目 256 MiB）を変えることと、上限を設定する環境変数やオプションを足すことは、CLI の公開仕様を変えるので、このチケットでは行わない。必要なら別のチケットで承認を得る。
- **D11（既定案）**: Phase 1 と Phase 2 を 1 つのコミットにする（G70 の 1 チケット 1 コミット）。Phase 2 が S4 に当たったら、Phase 2 をこのコミットから外して Phase 1 だけを入れ、Phase 2 は別のチケットに分ける。

## 実装と検証（2026-12-15）

### 実装（Phase 1 + Phase 2）

- `src/cache.rs`:
  - `pub const EVICT_INTERVAL_MS: u64 = 10 * 60 * 1000` を公開（PB47 向け契約、`UNIT_EVICT_INTERVAL_MS` も同じ値）。
  - `BuildCache` の `file_system_stats: bool` を `size_files: &'static [&'static str]`（`open`: `&["artifact", "dwarf", "pdb"]`、`for_units`: `&["artifact"]`）と `prune_thinlto: bool`（`open`: `true`、`for_units`: `false`）へ置換し、`open` の `remove_entries` を `256` に更新（D2・D4）。
  - `BuildCache::store` を `store_entry` 成功時に `let _ = self.evict_if_due(EVICT_INTERVAL_MS)` を呼ぶ形へ変更（D1・D6）。`BuildCache::evict` は `#[cfg(test)]` 限定とし、ビルド経路からの直接呼び出しを型レベルで禁止。
  - 掃除本体 `BuildCache::evict_at(now_ms, start)` を実装: 全エントリ名を stat なしで列挙し、`n <= scan_entries` なら全 256 区画、`n > scan_entries` なら先頭 2 桁の区画窓 `[s, min(s + k, 256))`（`k = ceil(256 * scan_entries / n)`）のみ `metadata.json` の mtime（欠損時はディレクトリ mtime）と `size_files` の stat で集計。予算は `max_bytes * window_buckets / 256`（`u128` 計算）で按分（D3）。`.evicted` の本文に 2 桁 16 進カーソルを保持し、`evict_if_due` の番取り書き込みでもカーソルを初期化せず維持。GA18 の `STALE_LOCK_MS`（10 分）による `.lock-<key>` 回収と 30 日超過ステージング回収を、窓とは独立して毎回の GC で全件検査する段へ統合。
  - 単体テスト追加: `evict_interval_skips_when_fresh_and_runs_when_due`、`evict_uses_stat_for_mtime_and_configured_size_files`、`evict_window_proration_and_cursor_sweep`、および `cache_checks_content_partial_entries_races_and_eviction` への並行 `remove` + `evict` 競合検証。
- `src/driver.rs`・`src/runtime_cache.rs`:
  - whole-build 保存を `cache.store_entry` に変更し、`publish_outputs` 完了後に `written == true` の場合のみ `Phase::start("cache")` 内で `let _ = cache.evict_if_due(EVICT_INTERVAL_MS)` を実行（D5・D6）。
  - Phase 2: `lookup_pre_analysis_cache` で `default_root()` の確認を `options.cache` 確認直後へ移動（D7）。`runtime_cache::prebuilt_possible()` を切り出し、whole-build の Clang 識別条件を `has_cache_root || runtime_cache::prebuilt_possible()` に、fast バックエンド unit の `cache_enabled` を `options.cache && has_cache_root` に変更（D7・D8）。
- `src/frontend_cache.rs`: `:49` のコメントを frontend 固有値（4,096・128）へ修正。
- `tests/cache.mjs`・`scripts/toolchain/smoke.mjs`: PB51 間隔・`touch` 生存・Phase 2（`TSUZURI_CACHE_DIR=""` で `--version` 0 回・警告維持・出力バイト一致）の E2E、および同梱ツールチェーンの空 `TSUZURI_CACHE_DIR` 事前ビルド消費 smoke 検査を追加。
- `docs/architecture/02-build-cache-and-platform.md`: `:8` にルートなしビルドの識別／キー省略、`:13` に PB51 の間隔・stat・窓按分・256 件上限（GA18 の残存ロック回収を保持）を反映（`docs/architecture.md` 再合成と Tsuzuri-Reference `docs/compiler/cli.md` 更新は G70 に従い統合トレイン／対となる Reference PR で実施）。

### 計測と不変性検証（S1〜S5）

- 基準コミット（main）: `ba36102e`
- Before コンパイラ（PW00 release）: `tsuzuri 2026.12.14+stable.1`、SHA-256 `461ed61237125200d08a014e71bacae8d42afadb4f00ecc057b87abf98294c78`（`/Users/tmidorikawa/Documents/git/Tsuzuri/target/perf/PW00-compiler/tsuzuri`）
- After コンパイラ（PB51 release）: `tsuzuri 2026.12.14+stable.1`、SHA-256 `6c2d23a90ce5faa27433eec4b88750b15c6fe32796e2e4e3b6d879a88d470507`（`target/release/tsuzuri`）
- ツールチェーン: `/usr/bin/clang`（Apple clang 21.0.0）、`/opt/homebrew/bin/wasm-ld`、Node.js v20.19.6
- 生データ保存先: `target/perf/PB51-before`・`target/perf/PB51-after`（各 9 標本、`mode=benchmark`）
- 負荷平均（`uptime`）:
  - Before: 開始 `load averages: 103.44 149.14 198.60` → 終了 `load averages: 348.21 239.91 224.84`
  - After: 開始 `load averages: 350.12 249.16 228.62` → 終了 `load averages: 517.93 328.27 261.07`

#### `cache-evict` Before / After（`node benchmarks/metrics.mjs report target/perf/PB51-after --baseline target/perf/PB51-before`）

| 種目 | 言語 | variant | target | opt | 指標 | before 中央値 | after 中央値 | after/before | 広がり | 判定 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| cache-evict/hello-cold-store (0) | tsuzuri | default | native | O3 | phase_time [cache] (ms) | 137.012 | 122.688 | 0.895 | 1945.760 | 差なし |
| cache-evict/hello-cold-store (0) | tsuzuri | default | native | O3 | phase_time [total] (ms) | 770.267 | 727.044 | 0.944 | 4688.574 | 差なし |
| cache-evict/hello-cold-store (1000) | tsuzuri | default | native | O3 | phase_time [cache] (ms) | 1053.926 | 128.233 | 0.122 | 7486.146 | 差なし |
| cache-evict/hello-cold-store (1000) | tsuzuri | default | native | O3 | phase_time [total] (ms) | 1759.827 | 744.059 | 0.423 | 12786.229 | 差なし |
| cache-evict/hello-cold-store (4000) | tsuzuri | default | native | O3 | phase_time [cache] (ms) | 3297.811 | 86.594 | 0.026 | 23322.181 | 差なし |
| cache-evict/hello-cold-store (4000) | tsuzuri | default | native | O3 | phase_time [total] (ms) | 3952.044 | 743.367 | 0.188 | 28280.305 | 差なし |
| cache-evict/hello-cold-store-due (0) | tsuzuri | default | native | O3 | phase_time [cache] (ms) | 257.406 | 123.974 | 0.482 | 3405.065 | 差なし |
| cache-evict/hello-cold-store-due (0) | tsuzuri | default | native | O3 | phase_time [total] (ms) | 720.183 | 794.748 | 1.104 | 10674.491 | 差なし |
| cache-evict/hello-cold-store-due (1000) | tsuzuri | default | native | O3 | phase_time [cache] (ms) | 843.195 | 112.256 | 0.133 | 8294.169 | 差なし |
| cache-evict/hello-cold-store-due (1000) | tsuzuri | default | native | O3 | phase_time [total] (ms) | 1508.367 | 696.949 | 0.462 | 16705.776 | 差なし |
| cache-evict/hello-cold-store-due (4000) | tsuzuri | default | native | O3 | phase_time [cache] (ms) | 2904.656 | 195.112 | 0.067 | 7478.455 | 差なし |
| cache-evict/hello-cold-store-due (4000) | tsuzuri | default | native | O3 | phase_time [total] (ms) | 3450.294 | 874.338 | 0.253 | 12756.896 | 差なし |

- 注: 並列レーン稼働下の高負荷（load average 103〜518）で広がりが大きく `metrics.mjs` の自動判定は「差なし」と出るが、中央値は `hello-cold-store (4000)` の `cache` 段で `3297.8 ms → 86.6 ms`（0.026x、S3 確認: `N=0` `[41.49..404.31] ms` に収まる）、`hello-cold-store-due (4000)` でも `2904.7 ms → 195.1 ms`（0.067x、S5 達成）。
- **S1 `cmp` 成果物不変性**: `hello`・`io`・浮動小数書式プログラム × `-O0`・`-O3` × `native`・`wasm32` の全 12 ビルドで before（PW00）と after（PB51）の出力がバイト単位で完全一致。
- **2 GiB 上限収束**: 6,000 項目 × 400,000 B（初期 6,001 項目・2.235 GiB）が、期限到来保存 **4 回** で `1.999 GiB`（5,371 項目、カーソル `af → 00 → be → 00`）へ収束（before は 0 件回収）。
- **Phase 2 補助計測**:
  - `examples/hello` `-O3` の `cache` 段（3 標本）: `TSUZURI_CACHE_DIR=""` before `400.7, 426.8, 414.1 ms` → after `0.5, 0.1, 0.3 ms`（`--no-cache`: `0.0, 0.0, 0.0 ms`）。
  - `TSUZURI_CODEGEN_UNITS=split` 合成 20 モジュール `-O0` の `tool.backend.fast` 段（3 標本）: `TSUZURI_CACHE_DIR=""` before `232.7, 308.2, 413.1 ms` → after `31.2, 122.5, 67.2 ms`（`--no-cache`: `64.9, 76.0, 110.6 ms`）。
- **補足**: PB38 の UpToDate ヒットは `load`（`touch`）を呼ばないため最終使用時刻を更新しない仕様のまま（対象外）。上限が実効化されることで、変更せずにビルドし直すだけの項目は先に回収対象となりうるが、次の 1 回で再保存される。

### テスト検証結果

- `cargo fmt --all -- --check`: 通過。
- `cargo clippy --workspace --all-targets -- -D warnings`: 通過（警告 0）。
- `cargo nextest run --locked --lib -E 'test(cache::tests) | test(server::tests::every_environment_variable)'`: 44 passed, 0 failed。
- `cargo nextest run --locked --test suite_tooling`: 576 passed, 2 skipped, 0 failed。
- `cargo build --locked` & `node tests/cache.mjs target/debug/tsuzuri`: 通過（GA17・GA18・PB51 Phase 1/2 E2E 含む）。
- `node tests/frontend_cache.mjs target/debug/tsuzuri`: 通過。
- `node tests/bundle_identity.mjs target/debug/tsuzuri`: 通過。
- `node tests/prebuilt_runtime.mjs target/debug/tsuzuri`: 通過。
- `node tests/benchmark_report.mjs`: 通過。
- `node scripts/check-cli-docs.mjs`: 4 checks, 0 failed。
- `PATH="$HOME/.cargo/bin:$PATH" cargo check --all-targets --target x86_64-pc-windows-msvc`: 通過（警告 0）。

