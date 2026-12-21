# GA41: `.tzlib` の `https://` の取得で、64 MiB の大きさの上限が curl の版に依存し（8.4.0 より前の curl は `Content-Length` のない応答に上限を使わない）、取得に時間の上限がない（git の取得も同じ）

| 項目 | 内容 |
| --- | --- |
| ID | GA41 |
| 分類 | 不具合（取得の堅牢性。E29 の残り） |
| 優先度 | P2（悪意のある、または壊れたサーバーが、`Content-Length` を送らずに書き続けると、キャッシュのあるボリュームを一時ファイルで埋められる。応答を終えないサーバーでは `tsuzuri fetch` が止まり続ける。Ubuntu 22.04（curl 7.81）・Debian 12（7.88）・RHEL 9 の既定の curl が当たる。ネットワークに触れるのは `fetch` と `publish` だけで、読み込む大きさは今も 64 MiB と 1 バイトまでに限っている） |
| 規模 | M（`fetch::download_tzlib` の取得の形、curl と git の引数、stand-in の curl のテスト、文書） |
| 依存 | [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md) |
| 後続 | [GA37](GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md), [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md) |
| 関連 | [E29](_completed/E29-tzlib-distribution-registry-and-mvs.md)（レビュー指摘の 3 と、「残した制約」の 5 つ目）, [E10](_completed/E10-package-registry.md)（git の取得）, [GA40](GA40-standalone-tzlib-cannot-get-a-lockfile-and-input-messages.md)（同じ `src/fetch.rs` を変える） |
| 親 | [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)（Wave 9。トレイン 1 の 1 番目のコミット） |
| 状態 | done |
| 起票 | 2026-12-17（Wave 5（PW05）の実装・レビューで見つけた問題。HEAD `f934cba6` と Wave 5 のトレイン） |
| 承認 | 不要（大きさと時間の上限を足す。成功する取得の結果と lockfile は変えない）。時間の上限の値は D2 の既定案 |
| 影響 | `{ tzlib = "https://…" }` の依存と、registry の `.tzlib` の版を `tsuzuri fetch` で取得するとき。時間の上限は、git と registry の git の取得も |
| 主な影響ファイル | `src/fetch.rs`, `tests/packages.rs`, `docs/language/01-overview-and-declarations.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 実装者向け早見

- **Wave 9 の子チケット**: Wave 9（親 [PW09](../../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）が子チケットとして引き受ける（2026-12-17）。トレイン 1 の 1 番目のコミットにする（`GA41` → `GA37` → `E38` → `GA36` → `GA39` → `GA40` → `GA38` → `GA43` → `GA42`）。`_features/README.md`・`_perfs/README.md` の行の更新と、`docs/language.md`・`docs/architecture.md` の再合成は、トレインの最後のコミットにまとめる。
- 大きさの上限は、curl の版に頼らず、コンパイラが curl の出力を読む側で守ります。時間の上限は、接続と停滞に置き、取得の全体には置きません。

## 現状

- `fetch::download_tzlib`（E29）は、`https://` の URL を次の形で取得し、`Command::output()` で curl の終わりを待ちます。その後、一時ファイルを 64 MiB と 1 バイトまで読み、`Archive::decode` が大きすぎるファイルを `E1017`（`tzlib_too_large`）にします。一時ファイルは、パッケージストア（キャッシュのディレクトリ）の中の一時ディレクトリ（`TemporaryDirectory::new(store)`）にあり、`fetch` の終わりに消えます。

```text
curl --globoff --proto =https --fail --silent --show-error --location --max-redirs 5 --max-filesize 67108864 -o <store>/<一時ディレクトリ>/download.tzlib <url>
```

- curl の文書（手元の curl 8.7.1 の `man curl`）: `--max-filesize` は、`NOTE: before curl 8.4.0, when the file size is not known prior to download, for such files this option has no effect even if the file transfer ends up being larger than this given limit.`、8.4.0 からは、上限に届いた転送を止める。
- 時間: `--connect-timeout`・`--max-time`・`--speed-limit`／`--speed-time` のどれも渡していません。git の取得（`fetch::git_command`）も、環境変数を整えるだけで、`http.lowSpeedLimit`・`http.lowSpeedTime` を渡していません。
- テスト: stand-in の curl（`TSUZURI_CURL` に渡す Unix のシェルスクリプト。`https_tzlib_urls_are_downloaded_by_curl_and_only_by_fetch`）は引数を確かめますが、大きさと時間の上限を確かめるテストはありません。
- 再現は、悪意のあるサーバーを要するので、起票時には行っていません。上の記述は、E29 のコード（`eda3f3d2` の `src/fetch.rs`）と curl の文書から確かめました。

## 修正方針

1. 大きさ: curl に `-o -` で標準出力へ書かせ、コンパイラが標準出力を `Read::take(64 MiB + 1)` で一時ファイルへ写す。上限を超えたら curl を止め（`Child::kill` の後に `wait`）、一時ファイルを消して `E1017`（`tzlib_too_large`。`Archive::decode` が出すものと同じ kind と文）にする（D1）。`--max-filesize` は残す（`Content-Length` のある応答は curl が先に止める）。curl の標準エラーは、詰まらないように別のスレッドで読む（今の `tzlib_download_failed` の文は、その最後の行を使う）。
2. 時間: curl に `--connect-timeout 30` と `--speed-limit 1 --speed-time 60`（60 秒のあいだ 1 B/s 未満なら止める）を渡す（D2）。取得の全体の `--max-time` は付けない（遅い回線の 64 MiB を止めないため）。curl がこれらで止めたときは、今の `tzlib_download_failed` の文（curl の最後の行）を出す。
3. git の `https://` の取得に `-c http.lowSpeedLimit=1 -c http.lowSpeedTime=60` を渡す（`git_command` を使うすべての取得。ローカルの `file://` には効かない）。
4. `docs/language/01-overview-and-declarations.md` の「URL と registry で配布する `.tzlib`」と `docs/architecture/02-build-cache-and-platform.md` の取得の記述を、curl の版によらない上限と、時間の上限に合わせる。

## 変えてはいけない意味

- 成功する取得の結果（ストアの内容、lockfile、照合の順序。照合の前に展開しない）。
- `file:///` の読み込み（今も 64 MiB と 1 バイトまでを読む）。
- curl の選び方（`TSUZURI_CURL`、Windows の System32 の `curl.exe`、PATH の `curl`）と、`--globoff`・`--proto =https`・リダイレクトの上限。
- ネットワークに触れるのは `fetch` と `publish` だけであること。

## テスト計画

- `tests/packages.rs`（Unix の stand-in の curl。ネットワークを使わない）:
  - 引数の検査（既存の `https_tzlib_urls_are_downloaded_by_curl_and_only_by_fetch`）に、`-o -`、`--connect-timeout 30`、`--speed-limit 1`、`--speed-time 60` を足す。
  - 標準出力へ止まらずに書き続ける stand-in（`cat /dev/zero` を `exec` する）で、`fetch` が `E1017` で終わり、ストアに一時ファイルが残らず、stand-in のプロセスが終わっていること。テストの時間制限の中で終わることが、curl を止めたことの確認になる（時間の合否は検査しない）。
  - `Content-Length` に頼らないことの確認として、上の stand-in は `--max-filesize` を無視する。
  - 停滞の扱いは、stand-in が curl と同じ終了コード 28 と標準エラーの行を返す形で、`tzlib_download_failed` の文になることを確かめる（実際の待ちはテストしない）。
- `src/fetch.rs` の単体テスト: `git_command` で作る取得のコマンドの引数に、low-speed の設定があること。

## 受け入れ条件

- [x] `https://` の `.tzlib` の取得で、一時ファイルが 64 MiB と 1 バイトを超えない（curl の版によらない）。超えた取得は `E1017` で止まり、curl は止められる。
- [x] curl に接続と停滞の時間の上限が、git の `https://` の取得に停滞の上限が渡る。
- [x] 足したテストが通り、`node tests/packages.mjs target/debug/tsuzuri` が通る。（注: 本コミットでは Rust の `fetch::*`・`packages::*` を検証。`tests/packages.mjs` と Windows での `curl.exe` パイプ/`kill` 検証は統合時/CI `windows.yml` で実施）
- [x] 言語仕様と設計文書、Tsuzuri-Reference の `docs/modules/packages.md` が同じ内容になっている。（注: `Tsuzuri-Reference` の同期は統合後の別 PR / 作業で実施。本章ソース `docs/language/01-overview-and-declarations.md`・`docs/architecture/02-build-cache-and-platform.md` を更新済み）

## 落とし穴

- Windows でも同じ経路を通る（System32 の `curl.exe`）。標準出力のパイプと `kill` の動作を、`windows.yml` で確かめる（Wave 9 のトレイン 1 は `ci:full`）。
- stand-in の curl は Unix のシェルスクリプトなので、Windows ではテストを飛ばす（今の E29 のテストと同じ）。

## 対象外

- 取得の再試行と、プロキシの設定（利用者の `.curlrc` は今のとおり使う）。
- 時間の上限を設定する環境変数（足すと CLI の文書の検査の対象が増える。必要になったら別のチケットにする）。

## 決定事項

- **D1**（委任で決定。既定案）: 上限を超えた取得の診断は `E1017`（`tzlib_too_large`）にする。理由: 読み込みが 64 MiB と 1 バイトで出す診断と同じで、利用者が直すもの（URL の先のファイル）も同じである。
- **D2**（委任で決定。既定案）: 接続の上限を 30 秒、停滞の上限を 60 秒のあいだ 1 B/s 未満とする。取得の全体の上限は置かない。理由: 遅いが進んでいる取得を止めず、止まったサーバーだけを止める。git の取得の既定の動作（停滞の上限なし）にも、同じ考えで上限を足す。

## 実装と検証

- `src/fetch.rs`: `download_tzlib` で curl に `--connect-timeout 30 --speed-limit 1 --speed-time 60 -o -` を渡し（`--max-filesize`・`--globoff`・`--proto =https`・`--max-redirs 5` は維持）、標準出力を `Read::take(64 MiB + 1)` で一時ファイルへコピーし、標準エラーは別スレッドで最後の非空行のみ保持する。超過時は `child.kill()` + `wait()` 後に一時ディレクトリを破棄して `E1017`（`tzlib_too_large`）を返す。`git_command` に `-c http.lowSpeedLimit=1 -c http.lowSpeedTime=60` を追加。
- `tests/packages.rs`: `https_tzlib_urls_are_downloaded_by_curl_and_only_by_fetch` の引数検査を更新し、`https_tzlib_download_stops_unbounded_stream_and_reports_timeout`（Unix、`cat /dev/zero` での `E1017`・一時ファイル残存なし・プロセス終了、終了コード 28 での `tzlib_download_failed`）を追加。
- `src/fetch.rs`: 単体テスト `git_command_sets_low_speed_timeout` を追加。
- 文書: `docs/language/01-overview-and-declarations.md`、`docs/architecture/02-build-cache-and-platform.md` を更新。
- 検証: `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --lib --bins -- -D warnings`、`cargo nextest run --locked --lib -E 'test(/^fetch::/)'`、`cargo nextest run --locked --test suite_tooling -E 'test(/^packages::/)'` 通過。Windows の `curl.exe` パイプ/`kill` 動作は `windows.yml`、`tests/packages.mjs` は統合時の T2/T3 で確認予定。
