# GA13: 知識グラフのステージング置換が `next → output` の失敗で試行をやり直した後に失敗すると、退避した公開中のグラフを戻さずに削除する

| 項目 | 内容 |
| --- | --- |
| ID | GA13 |
| 優先度 | P3（起きる条件は Windows で `next` の下のファイルを別のプロセスが開き続ける場合などに限られ稀だが、起きると公開中の知識グラフが消え、次の公開まで読み手は `Missing` になる） |
| 規模 | S（`src/kg/write.rs` の `publish_staged` の失敗経路と、失敗を注入できる回帰テスト） |
| 依存 | – |
| 後続 | – |
| 関連 | [GA12](_completed/GA12-kg-windows-concurrent-publish-rename-access-denied.md)（`rename_with_retry` の Windows の再試行。実装中にこの経路を見つけた）, [PB35](../_perfs/_completed/PB35-kg-differential-publish-and-memory-decoupling.md)（`PublishLock` とステージング置換） |
| 状態 | todo |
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

- [ ] このライタが公開中の知識グラフを退避した後に `publish_staged` が失敗するとき（試行が尽きたとき、後の試行でのほかの種類のエラー、ハードリンクしたファイルの書き直しの失敗を含む）、別のプロセスが `output` を置いていなければ、公開中だった知識グラフが `output` に残る。
- [ ] 別のプロセスが置いた `output` は上書きしない。

## 対象外

- 公開ロックの順番待ち（FIFO 化）やロック待ちの上限（`LOCK_WAIT_LIMIT`）の変更。
- `rename_with_retry` の再試行の条件と上限（GA12）。
