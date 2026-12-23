# GC54: `tsuzuri mcp` の検査と読み込みの間に、ルートの下のファイルがシンボリックリンクに置き換わると、ルートの外のファイルの内容が答えに現れる

| 項目 | 内容 |
| --- | --- |
| ID | GC54 |
| 分類 | 不具合（検査と使用の間の競合。ルートの外のファイルの読み込み） |
| 優先度 | P3（ルートの中を書き換えられるプロセスが、ツールの実行中に動いている必要がある。変化しないツリーでは起きない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G29・PB19 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。最後の要素の置き換えを防ぎ、途中のディレクトリの置き換えからは守らないことを文書に書く |
| 影響 | `tsuzuri mcp` の、プロジェクトのソース・マニフェスト・`Tsuzuri.lock` を読むツール。Linux と Windows では確かめていない |
| 主な影響ファイル | `src/driver.rs`（`read_source_text`・`read_source_uncached`・`read_open_source`）, `src/driver/project.rs`（`SourceFile::read_uncached`・`read_manifest`・`read_lockfile`・`load_with_options`・`SourceError::located_text`）, `src/tzlib.rs`（`Archive::read`）, `src/resident.rs`（単体テスト）, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム: `root/Main.tz` を `def main :: unit -> i32 = \() -> 0`、`secret.tz` を `OUTSIDE_TEXT = 1` にし、次の `swap.mjs` を `node swap.mjs "$PWD/root" "$PWD/secret.tz" 20` で実行します。別のプロセスが `root/Main.tz` を外へのリンクと元のファイルとに `rename` で入れ替え続け、その間に `tz_check` を繰り返し呼びます。

```js
import fs from 'node:fs'; import { spawn } from 'node:child_process';
const [root, outside, seconds] = process.argv.slice(2);
const swapper = `const fs = require('fs'), main = ${JSON.stringify(root + '/Main.tz')}, good = fs.readFileSync(main);
for (const end = Date.now() + ${seconds} * 1000; Date.now() < end;) {
  fs.symlinkSync(${JSON.stringify(outside)}, main + '.l'); fs.renameSync(main + '.l', main);
  fs.writeFileSync(main + '.g', good); fs.renameSync(main + '.g', main);
}`;
const server = spawn('tsuzuri', ['mcp', '--root', root], { stdio: ['pipe', 'pipe', 'inherit'] });
const swap = spawn(process.execPath, ['-e', swapper], { stdio: 'inherit' });
const send = message => server.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n');
const count = { ok: 0, refused: 0, outside: 0 }; let left = '', id = 0, done = false;
swap.on('close', () => { done = true; });
send({ id: 0, method: 'initialize', params: { protocolVersion: '2025-06-18' } });
server.stdout.on('data', data => {
  const lines = (left + data).split('\n'); left = lines.pop();
  for (const line of lines) {
    if (id) count[line.includes('OUTSIDE_TEXT') ? 'outside' : line.includes('OK: 0 errors') ? 'ok' : 'refused']++;
    if (done) { console.log(count); server.stdin.end(); return; }
    send({ id: ++id, method: 'tools/call', params: { name: 'tz_check', arguments: { path: 'Main.tz' } } });
  }
});
```

- 実際の結果: 答えの一部が、ルートの外のファイルの行を含みます。回数は実行ごとに変わります。

| 実行（各 20 秒） | `ok` | `refused` | `outside` |
| --- | --- | --- | --- |
| 1 回目 | 2,626 | 31,124 | **86** |
| 2 回目 | 3,723 | 35,220 | **391** |
| 3 回目 | 3,512 | 47,067 | **238** |

- 期待する結果と根拠: 元のファイルの答えか、拒否のどちらかです。`tsuzuri-docs/docs/compiler/mcp.md` は「`..` による親ディレクトリ参照、絶対パス、シンボリックリンク経由のアクセスはすべて拒否されます」と書いています。`root/Main.tz` を最初からリンクにしておくと、`tz_check` は `path goes through a symbolic link: 'Main.tz'` と正しく拒否します。
- 原因（行番号は HEAD `53d32133` のもの）: リンクの検査と読み込みが、同じ名前を別々に引きます。検査は、`src/mcp/path.rs` の `resolve_path`（38〜48 行）と `src/driver/project.rs` の `collect_sources`（133 行）・`read_manifest`（466 行）・`load_with_options`（2564 行）が、`symlink_metadata` かディレクトリの項目の種類で行います。その後、`src/driver.rs` の `read_source_text`・`read_source_uncached`・`read_open_source`（3100〜3165 行）が、`fs::metadata` と `fs::File::open` で名前を引き直します。この 2 つはリンクをたどります。`src/driver/project.rs` の `read_lockfile`（1284 行）と `src/tzlib.rs` の `Archive::read`（557 行）も、`symlink_metadata` で確かめたファイルを、名前で開き直します。
- 同じ原因のほかの形:
  - `Tsuzuri.lock` の置き換え。registry の依存があり、`Tsuzuri.lock` の内容が誤っているプロジェクトで、`Tsuzuri.lock` を外のファイルへのリンクと 20 秒間入れ替え続けると、7,465 回の `tz_check` のうち 389 回が、`E2007` の診断に外のファイルの行を含みました。
  - 途中のディレクトリの置き換え。10 個のモジュールがある `root/Sub` を、外のディレクトリへのリンクと 25 秒間入れ替え続けると、11,754 回の `tz_check` のうち 4 回が外のファイルの行を含みました。
- 見つけ方: `resolve_path` を Lean 4 で書き、ツリーが変わらなければ、受理したパスがルートの外に出ないことを証明しました。検査と読み込みの間に 1 か所を置き換えると、受理した 20,805 組（項目が 3 個以下のツリーと、要素が 2 個以下のパス）のうち 7,316 組が外のファイルを開きます。反例の核と、直した規則が防ぐ範囲は [GC54-appendix-model.md](GC54-appendix-model.md) にあります。

## 進め方

1. `src/driver.rs` の 3 つの読み込みの関数に、リンクをたどるかどうかの引数を足します。たどらない読み込みは、ファイルを開いた後で同じ名前の `symlink_metadata` を取り、次のどちらかなら `E1011`（`symlink_not_followed`）で拒否します。
   - リンクである。
   - 開いたファイルとデバイス番号・inode 番号（`MetadataExt` の `dev` と `ino`）が違う。

   検査は開いた後に置きます。開く前の検査は、今と同じ競合を残します。`unsafe` は要りません（`Cargo.toml` は `unsafe_code = "forbid"`）。常駐のキャッシュ（`src/resident.rs`）に入れるのは、検査を通った内容だけです。`tsuzuri mcp` もこのキャッシュを使います。今は、開く前に取ったメタデータを内容と一緒に記録するので、その間にファイルが置き換わると、外の内容が元のファイルのものとして残ることがあります【推定】。開いたファイルのメタデータを記録します。
2. たどらない読み込みを使うのは、`src/driver/project.rs` の `SourceFile::read_uncached`、`read_manifest`、`load_with_options` の `read_source`、`SourceError::located_text` です。`read_lockfile` と `Archive::read` は自分でファイルを開くので、手順 1 の検査を関数に分けて、開いた後に呼びます。`tsuzuri script`（`load_script`）と REPL の `:load` は、リンクを受け付ける仕様なので、今のままにします。
3. Windows には、標準ライブラリに inode 番号の安定した API がありません。`OpenOptionsExt::custom_flags` に `FILE_FLAG_OPEN_REPARSE_POINT` を渡してリンク自体を開き、`is_symlink` なら拒否します【推定】。
4. 書き換えと同時に読むと、エディターの保存（`rename` での置き換え）でも inode 番号が変わります。inode だけが違うときは、最大 3 回まで開き直してから拒否し、普通の保存で `E1011` が出ないようにします。
5. 単体テストは、開いた後の検査を、開いたファイルとパスを受け取る関数に分けて書きます。ファイルを開いてから、その名前を外へのリンクに置き換えると拒否、別の通常ファイルに置き換えると「開き直し」、何も変えなければ受理になることを確かめます。上の `swap.mjs` は時間に依存するので、CI には足しません。
6. `docs/architecture/02-build-cache-and-platform.md` の「MCP サーバー」と `tsuzuri-docs/docs/compiler/mcp.md` に、手順 1 の規則と D1 の制限を書き、`node scripts/gen-docs.mjs` を実行します。

## 決定事項

- **D1**（既定案）: 手順 1 で最後の要素の置き換えを防ぎ、途中のディレクトリの置き換えは防がずに、「ツールの実行中にルートの中のディレクトリを入れ替えるプロセスからは守らない」と文書に書く。途中のディレクトリを防ぐには、要素ごとに `openat` と `O_NOFOLLOW` で開く必要がある。Rust の標準ライブラリに `openat` はなく、`unsafe` のコードか新しい依存が要る。
- **D1 の別案**: コードを変えず、ルートの中を書き換えるプロセスから守らないことだけを文書に書く。

## 受け入れ条件

- [ ] `swap.mjs` を 20 秒ずつ 3 回実行して、`outside` が 0、`ok` が 1 以上である（修正前は、上の表のとおり `outside` が 0 でない）。`Main.tz` の代わりに、内容の誤った `Tsuzuri.lock` を入れ替えても `outside` が 0 である。
- [ ] 手順 5 の 3 つの単体テストが通る。
- [ ] `tsuzuri script` に、スクリプトへのシンボリックリンクを渡すと、今と同じく実行される。
- [ ] `cargo test --locked --lib resident::` と `cargo nextest run --locked --test suite_tooling mcp::` が通る。

## 対象外

- ルートの外のファイルへのハードリンク。リンクではない通常のファイルなので、検査できない。
- ルートの外を指す `path` の依存。マニフェストに書かれた依存の `.tz` を読むのは、仕様どおりの動作である。
