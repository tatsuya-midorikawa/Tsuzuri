# GA04: 2 つの検査が、実行のたびに `target/scratch/<名前>-<プロセス ID>` を残す

| 項目 | 内容 |
| --- | --- |
| ID | GA04 |
| 優先度 | P3（`cargo nextest run` を 1 回実行するたびに、約 0.7〜0.9 MB のディレクトリが 2 個増える。検査の結果には影響しない。`cargo clean` まで消えない） |
| 規模 | S（`tests/borrow_syntax.rs` と `tests/ownership.rs` の、作業ディレクトリの後始末の 2 か所） |
| 依存 | – |
| 後続 | – |
| 関連 | A48・A52（残るディレクトリを作る検査を追加したチケット） |
| 状態 | todo |
| 起票 | 2026-12-10（バッチトレイン 13 の後始末で発見。トレインの変更とは無関係の既存の動作なので、分離して起票） |
| 承認 | 不要（検査の後始末だけを直す） |
| 主な影響ファイル | `tests/borrow_syntax.rs`, `tests/ownership.rs` |

## 現状

- 観測（2026-12-10、win32-x64、バッチトレイン 13 の統合の worktree）: 全体の nextest と対象スイートを数回実行した後、`target/scratch/` に `a48-<プロセス ID>` が 10 個以上、`a52-<プロセス ID>` が 14 個残っていた。1 個は 0.7〜0.9 MB で、中身は `Main.tz`、`cache/`、`target/` である。nextest は検査ごとに別のプロセスで実行するので、実行のたびに新しい名前になる。
- `tests/borrow_syntax.rs` の `explicit_ref_rvalue_promotes_to_statement_temporary`（`a48-<プロセス ID>`）: 作業ディレクトリを、作る前に `fs::remove_dir_all` で消すが、検査の終わりには消さない（コードの読解による）。
- `tests/ownership.rs` の `scoped_callbacks_capture_exclusive_borrows_zero_alloc_native_and_wasm`（`a52-<プロセス ID>`）: 検査の終わりに `let _ = fs::remove_dir_all(&root);` があるが、ディレクトリは残っていた。削除が失敗する原因は確かめていない（結果を捨てているので、失敗は表に出ない）。同じ形の `a47-<プロセス ID>` は残っていなかった。
- 固定の名前のディレクトリ（`target/scratch/fft`、`linalg` など）は、実行のたびに上書きされるので増えない。
- Linux と macOS で残るかは確かめていない。

## 進め方

1. `tests/ownership.rs` の検査の終わりの削除が失敗する原因を確かめる（開いたままのハンドル、子プロセス、読み取り専用のファイルなど）。
2. 2 つの検査を、終わりに作業ディレクトリが残らない形にする。プロセス ID を含む名前をやめて固定の名前にする方法（ほかの検査と同じ形）と、削除を確実にする方法のどちらかを選ぶ。固定の名前にする場合は、同じ名前を使う検査が並行に走らないことを確かめる。

## 受け入れ条件

- [ ] Windows ホストで `cargo nextest run --locked --test suite_ownership --test suite_frontend` を 2 回実行した後、`target/scratch/` に、プロセス ID を含む名前のディレクトリが増えていない。
- [ ] 2 つの検査の結果が変わらない。

## 対象外

- 検査が見ている動作（A48 の一時値の昇格、A52 の参照のオペランド）。
