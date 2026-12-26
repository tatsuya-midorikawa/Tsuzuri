# GC43: MCP の `tz_check` は、`[capabilities]` で許可していない権限を使うプロジェクトに「OK: 0 errors」と答える（`tsuzuri check` は `E1036` で拒否する）

| 項目 | 内容 |
| --- | --- |
| ID | GC43 |
| 分類 | 不具合（診断の抜け。MCP サーバーが権限の検査を呼ばない） |
| 優先度 | P2（`[capabilities]` を書いたプロジェクトだけで起きる。`build`・`run` は拒否するので、誤ったプログラムは作られない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | G29・E15 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（`tz_check` と `tsuzuri check --json` の比較とソースの読解で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様どおり `check` と同じ答えに直す） |
| 影響 | `tsuzuri mcp` の `tz_check`（`path` の指定の有無によらない）。ルート自身の `[capabilities]` と、依存の項目の `capabilities` の両方 |
| 主な影響ファイル | `src/mcp/check.rs`（`run`）, `tests/mcp.rs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム: 次の 2 つのファイルを 1 つのディレクトリに置きます。

`Tsuzuri.toml`:

```toml
[package]
name = "app"
version = "0.1.0"

[capabilities]
allow = ["stdio"]
```

`Main.tz`:

```text
def main :: unit -> i32 = \() ->
    let! _t = File.reads "notes.txt"
    0
```

- 実際の結果: `tsuzuri check .`・`build`・`run`・`test` は、どれも次の `E1036` を出して終了コード 1 で終わります（`note` と `help` は省きました）。

```text
Main.tz:2:15: error[E1036]: the root package may not use capability 'fs' ('File.reads'); add "fs" to allow in [capabilities]
```

同じディレクトリで `tz_check` を呼ぶと、エラーなしと答えます。

```text
$ printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}' \
    '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"tz_check","arguments":{}}}' | tsuzuri mcp | tail -n 1
{"id":2,"jsonrpc":"2.0","result":{"content":[{"text":"OK: 0 errors, 0 warnings in 1 file","type":"text"}],"structuredContent":{"diagnostics":[],"errors":0,"files":1,"ok":true,"omitted":0,"truncated":false,"warnings":0}}}
```

- 依存の権限でも同じです。アプリケーションの `Tsuzuri.toml` に `geometry = { path = "../lib", capabilities = ["stdio"] }` と書き、依存の `Shapes.tz` で `File.reads` を使うと、`tsuzuri check` は `package 'geometry' may not use capability 'fs' ('File.reads')` の `E1036` で終わり、`tz_check` は `OK: 0 errors, 0 warnings in 2 files` と答えます。
- 期待する結果と根拠: `"ok": false` と、`tsuzuri check --json` と同じ `E1036` です。`docs/language/01-overview-and-declarations.md` は次のように書いています。
  - 「知識グラフ（kg）」: 「標準入出力の MCP サーバーで、`check`・`guide`・`explain`・知識グラフの照会・`kg find`・`kg impact`・`fix --dry-run`・`kg diagram` と同じ答えを 12 の読み取り専用のツールで返します」
  - 「ローカルパッケージ」の「権限（E15）」: 検査しないものとして挙げるのは `doc` と LSP だけで、MCP は挙げていません。

  サーバーは、`initialize` の応答の指示（`src/mcp/session.rs` の 19 行）で、編集のたびに `tz_check` を呼んでエラーをすべて直すようにクライアントに求めます。許可のない呼び出しを足したクライアントは、「OK」を見て作業を終えます。
- 原因（行番号は HEAD `53d32133` のもの）: `src/mcp/check.rs` の `run`（95〜104 行）は、`project.analyze_all()` が成功すると、そのまま `ok` を `true` にします。CLI は、解析の後で `project.check_capabilities(&module)` を呼び、返った診断があれば終了コード 1 で終わります（`src/main.rs` の 5207〜5222 行）。`src/mcp/` には、この関数の呼び出しがありません。
- 見つけ方: `examples/` と `tests/fixtures/` の 250 個のプロジェクトで `tz_check` と `tsuzuri check --json` を比べると、答えはすべて同じでした。この中に、許可のない権限を使うものはありません。そこで、CLI が解析の後に呼ぶ検査を `src/main.rs` で 1 つずつ確かめて見つけました。オプションのない `check` を失敗させる検査で、MCP が呼ばないものはこれだけです。モデルは関わらないので、付録はありません。

## 進め方

1. `src/mcp/check.rs` の `run` の `Ok(module)` の枝で、最初に `project.check_capabilities(&module)` を呼びます。`Err(error)` は、CLI と同じく `error` だけの列として扱います。
   - 列が空なら、今と同じく警告を集めて `ok` を `true` にします。
   - 列が空でなければ、`(DiagnosticSet::from_diagnostics(denied, 0), false)` にします。CLI はこのとき警告を出さないので、`tz_check` も警告を足しません。

   表示パス・JSON・件数は、今の後続のコードがそのまま作ります。`[capabilities]` のポリシーがないプロジェクトでは、`check_capabilities` は解析せずに空の列を返すので（`src/driver/project.rs` の 3038 行）、時間も答えも変わりません【推定】。答えのキャッシュのキーはマニフェストの内容を含むので、`allow` を書き換えれば検査し直されます。
2. `tests/mcp.rs` に次のテストを足します。比べる相手は `tsuzuri check . --json` の `severity` が `error` の行です（`tz_check_matches_check_json` と同じ書き方）。
   - 上の再現プログラム。`{}` と `{"path": "Main.tz"}` の両方。
   - 依存が許可のない権限を使う形。`related` の `std/File.tz` のパスも確かめる。
   - `allow = ["fs", "stdio"]` にした対照。
3. `docs/language/01-overview-and-declarations.md` の「権限（E15）」の、`E1036` を出すコマンドの一覧に MCP の `tz_check` を足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/compiler/mcp.md` のツールの表でも、`tz_check` の返却内容に権限の検査を足します。

## 受け入れ条件

- [x] 再現プログラムで `tz_check` が `"ok": false`、`"errors": 1` と、`path` が `Main.tz`、`line` が 2、`column` が 15 の `E1036`（`kind` は `capability_denied`）を返し、本文の最後の行が `FAILED: 1 error, 0 warnings in 1 file` になる。`{"path": "Main.tz"}` でも同じ。
- [x] 依存の `Shapes.tz` が許可のない `File.reads` を使うプロジェクトで、`tz_check` が `"ok": false` と、`tsuzuri check --json` と同じ `message` の `E1036` を返す。
- [x] `allow = ["fs", "stdio"]` にすると、`tz_check` が今と同じ `OK: 0 errors, 0 warnings in 1 file` を返す。
- [x] `cargo nextest run --locked --test suite_tooling mcp::` と `cargo nextest run --locked --test suite_tooling mcp_knowledge::` が通る。

## 対象外

- `tz_fix_plan` の `remaining_errors` に `E1036` を数えること。CLI の `tsuzuri fix --dry-run` も数えず、仕様も `fix` を検査するコマンドに挙げていない。
- 言語サーバーで `E1036` を出すこと。仕様が「検査しない」と定めている。

## 実装と検証（2026-12-26）

- 実装した内容:
  1. `src/mcp/check.rs`: `run` の `Ok(module)` の枝で `project.check_capabilities(&module)` を呼び（`Err(error)` は `vec![error]`）、非空なら `(DiagnosticSet::from_diagnostics(denied, 0), false)` を返すようにしました。
  2. `tests/mcp.rs`: `tz_check_enforces_capabilities`（ルートの `{}` / `{"path": "Main.tz"}`、`allow = ["fs", "stdio"]` の対照、依存の `Shapes.tz` による `E1036` と `related` の `std/File.tz`）を追加しました。
  3. `docs/language/01-overview-and-declarations.md`: 「権限（E15）」の `E1036` を出すコマンドの一覧に MCP の `tz_check` を追加しました。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling mcp:: --status-level pass`: 成功（終了コード 0）
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling mcp_knowledge:: --status-level pass`: 成功（終了コード 0）
- チケットから外れた判断: バッチトレインの制約により `node scripts/gen-docs.mjs`（`docs/language.md` の再生成）および `../tsuzuri-docs` の更新は統合段階に繰り延べました。
- 更新した文書のページ: `docs/language/01-overview-and-declarations.md`（`tsuzuri-docs/docs/compiler/mcp.md` は同期対象）。
- 変更したファイルの一覧: `src/mcp/check.rs`, `tests/mcp.rs`, `docs/language/01-overview-and-declarations.md`, `_features/_completed/GC43-mcp-tz-check-ignores-capabilities.md`
