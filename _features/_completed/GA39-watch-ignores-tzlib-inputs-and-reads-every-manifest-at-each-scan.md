# GA39: `tsuzuri watch` が `.tzlib` の入力と依存を監視せず、ファイルを差し替えても再実行しない（1 秒ごとの走査は、すべてのパッケージのマニフェストを毎回開いて解析する）

| 項目 | 内容 |
| --- | --- |
| ID | GA39 |
| 分類 | 不具合（`tsuzuri watch`。E28・E31 の残り） |
| 優先度 | P3（`watch` が再実行しないだけで、誤った結果は出さない。回避は `watch` の再起動か、ソースの保存。走査の費用は、ディレクトリの一覧に比べて小さい） |
| 規模 | M（`src/watch.rs` の監視の項目にバイト列の比較を足す、`Observation` に `[sources]` を持たせる、テスト、設計文書） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md), ([GA36](GA36-watch-runs-twice-for-a-manifest-project-given-by-a-relative-path.md)) |
| 後続 | [GA40](GA40-standalone-tzlib-cannot-get-a-lockfile-and-input-messages.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E28](_completed/E28-tzlib-portable-package-archive.md)（「残した制約」の 1 つ目）, [E31](_completed/E31-manifest-target-sources-and-check-target.md)（レビュー指摘への対応の 8）, [PB06](../_perfs/_completed/PB06-build-server.md)（`watch` の監視の仕組み）, [GA36](GA36-watch-runs-twice-for-a-manifest-project-given-by-a-relative-path.md)・[GA37](GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md)（同じ `observe` を変える） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 1 の 5 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン） |
| 承認 | 不要（監視の対象を足し、走査で開くファイルを減らす。各実行の出力は変えない） |
| 影響 | `[dependencies]` に `.tzlib`（`path = "vendor/x.tzlib"`）を持つプロジェクトの `watch`、`.tzlib` を入力にした `watch check`。走査の費用は、マニフェストを持つすべてのプロジェクトの `watch` |
| 主な影響ファイル | `src/watch.rs`, `tests/watch.mjs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 1 の 5 番目のコミットにする（`GA41` → `GA37` → `E38` → `GA36` → `GA39` → `GA40` → `GA38` → `GA43` → `GA42`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- 2 つの直し方は独立しています。(1) `.tzlib` のファイルを監視の項目に足す。(2) 走査が使う `[sources]` を、読み込みが読んだマニフェストから取る。

## 現状

- 再現（2026-12-17、macOS Arm64、Wave 5 のトレインの E31 の dev ビルド）:
  1. `app/Tsuzuri.toml` に `geometry = { path = "vendor/geometry.tzlib" }`。`watch check <app の実パス>` を始め、2 秒後に `vendor/geometry.tzlib` を、`area` の結果の型を `string` にした版へ置き換えた（一時ファイルからの rename）。6.5 秒のあいだ、`watch: run 1 finished with exit code 0` の 1 行だけだった。置き換えの後の `tsuzuri check app` は `E1003`（`expected i64, found string`）を出す。
  2. `watch check w.tzlib` を始め、2 秒後に `w.tzlib` を壊れたバイト列へ置き換えた。再実行はなく、置き換えの後の `tsuzuri check w.tzlib` は `E2007`（`the .tzlib is not valid: the file is shorter than its header`）を出す。
- 原因（1・2）: `observe`（`src/watch.rs`）は、`.tzlib` のパッケージのソースとマニフェスト（`project.file_of(source) != source.path` のもの）を監視の項目から外し、そのルートを走査から外します（E28。実在しないパスなので）。`.tzlib` のファイルそのもの（`Project::archive_files`）は、監視の項目にも走査にも入りません。走査の `discover` が集めるのは `collect_sources` の `.tz`・`.tt`・`.tc` だけです。監視の項目（`Entry`）は本文の文字列を持ち、`poll_with` は読んだバイト列をその本文と比べるので、バイナリのファイルを項目にできません。
- 走査の費用: E31 から、`discover` は 1 秒ごとの走査のたびに、すべてのルートの `Tsuzuri.toml` を `fs::read_to_string` で開き、`package::sources_of` で解析します。`[sources]` のないマニフェストも同じです（E31 のレビューの 8 で、変えずに残した）。

## 修正方針

1. 監視の項目に、`Project::archive_files` のすべての `.tzlib`（依存と、入力の `.tzlib`）を足す。本文の代わりに、読んだバイト列の SHA-256（`cache::Sha256`）と長さを覚え、stamp が変わったときにハッシュで比べる（最大 64 MiB のファイルの本文を持たない）。`Watcher::after_run` の比較も同じハッシュで行う（`resident` は `.tzlib` を覚えないので、今の `unsure` の扱いになる）。`.tzlib` を消したときは stamp が `None` になり、変更として実行する（読み込みの診断が出る）。
2. `Observation` に、読み込みが読んだマニフェストのルートごとの `[sources]`（`project.manifests` の本文から `sources_of` で取る）を持たせ、`discover` はそれを使う。ファイルを開くのは、最初の観測（`previous` が `None`）と、読み込みに失敗した後の観測だけにする。マニフェストの変更は、監視の項目の stamp の比較で見つかり、次の観測で `[sources]` を取り直す。
3. `docs/architecture/02-build-cache-and-platform.md` の「watch」の節と `.tzlib` の段落（`watch` は `.tzlib` のパッケージのファイルを監視対象と走査対象から外す）、`[sources]` の段落（`discover` は各ルートのマニフェストで走査する）を、1・2 に合わせる。

## 変えてはいけない意味

- `.tzlib` のパッケージのソース（実在しないパス）を監視しないこと（E28。`a_tzlib_that_is_read_in_memory_is_not_watched` の前提のうち、ソースの部分）。
- ソースとマニフェストの比較の規則（本文、stamp、racily clean の再読）と、1 秒ごとの追加・削除の検出。
- 各実行の出力と終了コード。

## テスト計画

- `src/watch.rs` の単体テスト:
  - 依存の `.tzlib` を別の内容へ置き換えると `poll` が変更を返し、同じバイト列を書き直したときは返さないこと。
  - 入力の `.tzlib` でも同じであること。
  - `--no-cache`（`tzlib::InMemoryScope`）のときも `.tzlib` のファイルは監視され、そのソースは監視されないこと（既存の `a_tzlib_that_is_read_in_memory_is_not_watched` を、この規則に合わせて直す）。
  - 読み込みに成功した後の走査が、マニフェストを開かないこと（Unix で、読み込みの後にマニフェストを読めない権限にしても、走査が失敗しない）。マニフェストの保存の後は、新しい `[sources]` で走査すること。
- `tests/watch.mjs`: 依存の `.tzlib` の置き換えで 2 回目の実行が始まり、その診断が出ること。`watch check x.tzlib` の置き換えでも同じであること。

## 受け入れ条件

- [x] 「現状」の再現の 2 つで、置き換えの後に再実行され、単独の `check` と同じ診断が出る。
- [x] 読み込みに成功した後の走査が、マニフェストを開かない。
- [x] `node tests/watch.mjs target/debug/tsuzuri` と `src/watch.rs` の単体テストが通る。
- [x] `docs/architecture/02-build-cache-and-platform.md` が新しい動作を書いている。

## 落とし穴

- `.tzlib` のハッシュは、stamp が変わったときだけ計算する。1 秒ごとの走査で全ファイルを読み直す Unix 以外のホスト（`read_all`）では、`.tzlib` も読み直すことになるので、64 MiB のファイルの読み直しの費用を確かめる（必要なら、長さと更新時刻の比較だけにする理由を書く）。
- [GA36](GA36-watch-runs-twice-for-a-manifest-project-given-by-a-relative-path.md) の後は、最初の観測のルートが実パスになる。`.tzlib` のパスも、読み込みが返す綴り（`archive_files`）で項目にする。

## 対象外

- `.tzlib` の URL 依存と registry の `.tzlib`（ストアにあり、プロジェクトのファイルではない。`tsuzuri fetch` で変わる）。

## 実装と検証

- `src/watch.rs`: `Entry` を `EntryContent::Text(String)` / `EntryContent::Archive { len: u64, sha256: [u8; 32] }` に変更し、`observe` で `Project::archive_files`（入力と path 依存の `.tzlib`）を `cache::Sha256`（64 MiB 上限のストリーミング読み込み）で stamp・hash する。`after_run` と `poll_with` で長さと SHA-256 を比較する。Windows 等の `read_all` 環境では毎秒最大 64 MiB のディスク I/O を避けるため `EntryContent::Archive` の無条件再読をスキップ（stamp 変化・非通常ファイル・`verify_after` では検証）。仮想ソースは引き続き監視しない。`Observation::sources` に読み込み済みマニフェストの `[sources]` を保持し、`discover` は初回と失敗後のみ `Tsuzuri.toml` を開く。
- テスト: `src/watch.rs` の `a_tzlib_that_is_read_in_memory_is_not_watched` を更新し、`replacing_an_input_tzlib_triggers_a_change_but_identical_rewrite_does_not` と `discover_after_successful_load_does_not_open_manifest_and_observe_refreshes_sources`（Unix）を追加。`tests/watch.mjs` に依存 `.tzlib` と入力 `.tzlib` 差し替えの E2E テストを追加。
- 文書: `docs/architecture/02-build-cache-and-platform.md` の 3 か所を更新。
- 検証: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --lib -E 'test(/^watch::/)'`（20/20）、`cargo build --locked --bin tsuzuri && node tests/watch.mjs target/debug/tsuzuri` 通過。
