# GA13: 知識グラフのステージング置換が `next → output` の失敗で試行をやり直した後に失敗すると、退避した公開中のグラフを戻さずに削除する

| 項目 | 内容 |
| --- | --- |
| ID | GA13 |
| 優先度 | P3（起きる条件は Windows で `next` の下のファイルを別のプロセスが開き続ける場合などに限られ稀だが、起きると公開中の知識グラフが消え、次の公開まで読み手は `Missing` になる） |
| 規模 | S（`src/kg/write.rs` の `publish_staged` の失敗経路と、失敗を注入できる回帰テスト） |
| 依存 | – |
| 後続 | – |
| 関連 | [GA12](GA12-kg-windows-concurrent-publish-rename-access-denied.md)（`rename_with_retry` の Windows の再試行。実装中にこの経路を見つけた）, [PB35](../../_perfs/_completed/PB35-kg-differential-publish-and-memory-decoupling.md)（`PublishLock` とステージング置換） |
| 状態 | done（2026-12-13。`publish_staged` は、`next → output` の失敗で次の試行を始める前に、その試行で退避した公開中の知識グラフを `output` へ復元する。試行が尽きたときも後の試行で失敗したときも公開中の知識グラフが残り、別のプロセスが置いた知識グラフは上書きしない。`next → output` の `rename` を単体テストで失敗させるフック（`SWAP_HOOK`）と、回帰テスト 3 件を追加） |
| 起票 | 2026-12-13（GA12 の実装中に `publish_staged` の失敗経路を読んで発見。HEAD `0e2256d1` + GA12） |
| 承認 | 不要（失敗時に公開中の知識グラフを残す、既存の失敗経路と同じ扱いへの修正） |
| 主な影響ファイル | `src/kg/write.rs`, `tests/kg.rs` |

## 現状

- `src/kg/write.rs` の `publish_staged`（`for attempt in 0..ATTEMPTS` のループ）は、各試行で公開中の `output` を一時ディレクトリの `previous-{attempt}` へ退避し（`moved_away = true`）、続けて `next` を `output` へ `rename_with_retry` で置く。
- `next → output` が `AlreadyExists`・`DirectoryNotEmpty`・`PermissionDenied` で失敗すると、「別のプロセスが先に置いた」とみなして `continue` するが、退避した `previous-{attempt}` は戻さない。次の試行は `output` がない（`NotFound`）ので退避せずに `next → output` をやり直す。
- `moved_away` は試行ごとに求め直すので、`continue` の後の試行では `false` になる。そのため、その後の失敗の出口はどれも、先の試行で退避した `previous-*` を戻さない。
  - `ATTEMPTS`（3）回とも失敗したときの `another process keeps replacing '...'`。
  - `next → output` がほかの種類のエラー（たとえば std が `Uncategorized` に分類する `ERROR_SHARING_VIOLATION`）で失敗したときの `cannot replace`。
  - ハードリンクしたファイルの書き直しの失敗。この書き直しは、`moved_away` が `false` の試行でこそ走る。
- どの出口も `E2001` を返し、関数を抜けるときに `TemporaryDirectory` が `previous-*` ごと削除する。このとき別のプロセスが `output` を置いていなければ、公開中だった知識グラフは失われる。退避した試行の中で起きた失敗（`next → output` がほかの種類のエラーで失敗したとき、ハードリンクしたファイルの書き直しが失敗したとき）だけは、`previous` を `output` へ戻してから返す。
- 公開ロック（PB35）を持ったまま置換するので、協調する tsuzuri のプロセスがこの間に `output` を置くことはない。Windows で `PermissionDenied` が続くのは、`next` の下のファイルを別のプロセス（ウイルス対策ソフトなど）が開き続けた場合などである。GA12 で `rename_with_retry` が共有違反を最長 2 秒再試行するようになったので、この経路に入るには、`next → output` の拒否が 2 秒以上続く必要がある。

## 進め方

1. `continue` の前に退避した知識グラフを戻すか、退避した先を試行をまたいで持ち、このライタが退避した後のどの失敗の出口でも、`output` が空いていれば `previous-*` を `output` へ戻してから `E2001` を返す（退避した試行の中の失敗経路と同じ扱い）。別のプロセスが置いた `output` は上書きしない。
2. `next → output` だけが失敗し続ける条件を決定的に作れる回帰テストを足す（例: Windows で `next` の下のファイルを開き続ける。条件を外から作れない場合は、試行の失敗を注入できる最小の分離を検討する）。

## 受け入れ条件

- [x] このライタが公開中の知識グラフを退避した後に `publish_staged` が失敗するとき（試行が尽きたとき、後の試行でのほかの種類のエラー、ハードリンクしたファイルの書き直しの失敗を含む）、別のプロセスが `output` を置いていなければ、公開中だった知識グラフが `output` に残る。
- [x] 別のプロセスが置いた `output` は上書きしない。

## 対象外

- 公開ロックの順番待ち（FIFO 化）やロック待ちの上限（`LOCK_WAIT_LIMIT`）の変更。
- `rename_with_retry` の再試行の条件と上限（GA12）。

## 実装と検証（2026-12-13）

- 実装（手順 1）: `src/kg/write.rs` の `publish_staged` は、試行のループで `next → output` が `AlreadyExists`・`DirectoryNotEmpty`・`PermissionDenied` で失敗して `continue` する前に、その試行で退避した `previous-{attempt}` を `std::fs::rename` で `output` へ復元する（チケットの 2 案のうち「`continue` の前に戻す」を採った）。退避した試行は公開するか復元するかのどちらかで終わるので、次の試行は、復元した知識グラフか別のプロセスが置いた知識グラフを退避し直し、`moved_away` が真になる。そのため、後の試行のほかの種類のエラーとハードリンクの書き直しの失敗は既存の復元で覆われ、ループを抜けた後の `another process keeps replacing` の出口は、最後の試行が復元を済ませているので追加の処理が要らない。退避した先を試行をまたいで持つもう 1 つの案と比べると、後の試行でも `moved_away` が正しいので既存の 2 か所の復元がそのまま働き、後の試行が退避した別のプロセスの知識グラフも、その試行の中で復元される。なお、どちらの案でも、`next → output` の拒否が続くあいだ（Windows では試行ごとに最長約 2 秒）は `output` がなく、読み手は `Missing` になる。
- 復元の `rename`: 既存の 2 か所の復元と同じ `std::fs::rename`（`rename_with_retry` ではない）。ディレクトリを空でないディレクトリへ `rename` すると、Linux と macOS は `ENOTEMPTY`（または `EEXIST`）で失敗する。Windows 11（Rust 1.98.1）も `DirectoryNotEmpty`（os error 145）で失敗し、置き換え先を変えない（小さな検査プログラムで確認。145 は `rename_with_retry` の再試行の対象でもない）。そのため、その間に別のプロセスが置いた知識グラフは上書きしない（受け入れ条件 2）。空のディレクトリへの `rename` はどの環境でも成功するが、失われる内容はない。
- 回帰テスト（手順 2）: 条件を外から作る案（Windows で `next` の下のファイルを開き続ける）は、テストが公開ロックを先に持って `next` の完成を待ち、その下のファイルを開いてからロックを放す手順なら、Windows では作れる。しかし、公開ロックの手順をテストで再現する必要があり、Windows でしか作れず、試行ごとに失敗の種類を選べない（後の試行でほかの種類のエラーにする場合を作れない）。そこでチケットの「試行の失敗を注入できる最小の分離」として、`next → output` の `rename` だけを関数 `swap` に分け、単体テストのときだけ `#[cfg(test)]` の `thread_local!`（`SWAP_HOOK`）に置いたクロージャを先に呼ぶようにした（前例: `src/warnings.rs` の `NAMES_PROBE`。`#[cfg(test)]` の `thread_local!` に置いたクロージャを、テストが `set` で差し替える同じ形）。リリースのビルドには入らない。`#[cfg(test)]` の項目は統合テストから見えないので、テストは起票時に挙げた `tests/kg.rs` ではなく `src/kg/write.rs` の単体テストにした。どの検査も公開 API の `publish_with(..., false)`（`reuse = false` なので in-place 更新を飛ばしてステージング置換に入る）で公開し、フックが呼ばれた回数も確かめる。
  - `kg::write::tests::publish_keeps_the_graph_when_every_swap_is_denied`: フックが 3 回とも `PermissionDenied` を返す。`E2001`（`another process keeps replacing`）、フック 3 回、マーカー（stamp `00`）と `nodes.jsonl` が元のままであること、親ディレクトリに `.tsuzuri-` で始まる残骸がないこと、フックを外した次の公開が成功することを確かめる。
  - `kg::write::tests::publish_keeps_the_graph_when_a_later_swap_fails_otherwise`: 1 回目は `PermissionDenied`、2 回目は `io::Error::other`。`E2001`（`cannot replace`）、フック 2 回、元のまま、残骸なし。
  - `kg::write::tests::publish_does_not_put_its_graph_back_over_another`（受け入れ条件 2）: 1 回目のフックが別のプロセスの知識グラフ（stamp `ff`）を `output` に置いてから `DirectoryNotEmpty` を返し、2・3 回目は `PermissionDenied`。`E2001`、フック 3 回、`output` が stamp `ff` とその `nodes.jsonl` のままであること、残骸なしを確かめる。
  - 変更前のループでは 3 件とも `output` がなくなって失敗した（`left: None`）。復元の前に `output` を削除して上書きする変異では、3 件目だけが `left: Some("00")`・`right: Some("ff")` で失敗した。
  - 手元の Windows 11（Microsoft Defender のリアルタイム保護が有効）で、この 3 件と `publish_replaces_only_a_marked_directory` を 200 回、同時 8 プロセスで計 200 回実行し、失敗は 0 回だった。受け入れ条件 2 の検査は約 0.1 秒で終わる（復元の失敗が再試行で待たされない）。
- ハードリンクの書き直しの失敗（受け入れ条件 1 の出口の 1 つ）: 専用の検査は足していない。修正後は、後の試行が復元した知識グラフを退避し直すので `moved_away` が真になり、マーカーも `marker_before` と同じなので、書き直し自体が走らない。走るのは、別のプロセスの知識グラフを退避した試行（既存の復元がそのグラフを戻す）と、何も退避しなかった試行（残す知識グラフがない）だけである。また、`publish_with_deferred` を通る限り、`publish_staged` が `reuse = true` で呼ばれるのは `output` が実在するディレクトリでなく in-place 更新の分岐に入らなかったときだけで、そのとき `marker_before` は `None` なのでハードリンクは作られない（in-place 更新からのフォールバックは `reuse = false`）。協調するライタだけなら、この書き直しには到達しない。
- 残る制約:
  - 復元の `rename` 自体が失敗したとき（別のプロセスが `previous-*` の下のファイルを開いていた場合など）は、既存の 2 か所の復元と同じく、公開中だった知識グラフは一時ディレクトリとともに削除される（`TemporaryDirectory::keep` で残してエラーに示す対処は、このチケットの範囲外）。
  - 拒否が続くときは、各試行が復元した知識グラフを退避し直すので、1 回の公開が公開ロックを持つ時間の最悪は、変更前の約 8 秒（退避の 2 秒と置換の 2 秒 × 3）から約 12 秒（（退避の 2 秒 + 置換の 2 秒）× 3）に延びる。ロックを待つライタは `LOCK_WAIT_LIMIT`（10 秒）を過ぎると `E2001` を返しうるが、それは退避と置換の両方の拒否が試行ごとに上限近くまで続く場合だけである。`LOCK_WAIT_LIMIT` の変更はチケットの対象外で、設計文書の「解消しない拒否では、1 回の公開が再試行する `rename` ごとに上限まで待ちます」の範囲に収まる。
  - Windows の `rename` はディレクトリで通常ファイルを置き換える（セルフレビューの検査プログラムで確認。Linux と macOS の `rename(2)` は `ENOTDIR` で失敗する）。そのため、`next → output` の拒否が続くあいだに協調しないプロセスが `output` に通常ファイルを置くと、Windows では復元がそのファイルを置き換え、Linux と macOS ではそのファイルが残って次の試行が `E2009` を返す。同じ違いは、既存の `next → output` の置換と、ほかの種類のエラーの後の既存の復元にもある。協調しないプロセスが出力先に通常ファイルを置く場合はチケットの範囲外とした（受け入れ条件 2 が守る別のプロセスの知識グラフは空でないディレクトリで、どの環境でも置き換えない）。
- 検証（Windows 11 x64、MSVC、dev profile）:
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`: 通過（`SWAP_HOOK` の型は、`clippy::type_complexity` を避けるため `SwapHook` に分けた）。
  - `cargo nextest run --locked --lib kg::write::tests`: 7/7 通過。
  - `cargo nextest run --locked --test suite_tooling kg::`: 43/43 通過。
  - `cargo nextest run --locked --workspace --no-fail-fast`: 4,479 件すべて通過（4 件 skip。GA12 の時点の 4,476 件 + この 3 件）。
- 文書: `docs/architecture/02-build-cache-and-platform.md` の知識グラフの書き出しの段落に、退避した後の失敗と次の試行の前に復元すること、復元の `rename` が別のプロセスの知識グラフを上書きしないこと、検査の方法を書いた。利用者に見える仕様は変わらない（失敗時に公開中の知識グラフを残す既存の扱いを、試行をやり直した後の出口にも揃えた）ので、`docs/language.md` と Tsuzuri-Reference は変更していない（Tsuzuri-Reference にこの経路を説明するページがないことを検索で確かめた）。
- 自己レビュー（`.github/copilot-instructions.md` の観点を、失敗の出口・環境の違い・テスト・契約と文書の 4 つに分けた並列のレビューと、指摘ごとの反証）: 確定した指摘は 2 件。`swap` の説明の「ステージングが終わるとすぐに置換する」は、ロックが競合すると `next` が公開ロックを最長 10 秒待つので誤りで、試行ごとの失敗の種類を選べることを理由とする形に直した（この節の、外から条件を作る案の説明も同じく直した）。Windows で復元が通常ファイルを置き換える点は、上の「残る制約」に記録した。反証された指摘は 2 件で、復元が再試行しないこと（tsuzuri の読み手は `previous-*` の下を開けず、退避が成功した時点では下に開いたハンドルがない）と、設計文書が復元を無条件に書いていることである。後者は、設計文書に「復元の `rename` 自体が失敗しない限り」を足した。
- 変更したファイル: `src/kg/write.rs`、`docs/architecture/02-build-cache-and-platform.md`、このチケット（`_completed/` へ移動）、`_features/_completed/GA12-kg-windows-concurrent-publish-rename-access-denied.md`（このチケットへのリンク）。
