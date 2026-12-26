# GC44: MCP サーバーの答えのパスが誤る（`../app-lib` を `.-lib` と表示し、相対パスとソースの行からルートと同じ文字列を消し、ルートの外の依存は絶対パスか `.` で表示する）

| 項目 | 内容 |
| --- | --- |
| ID | GC44 |
| 分類 | 不具合（診断の表示。ルートのパスを消す範囲の誤り） |
| 優先度 | P2（`/app` や `/src` のような短いルートでは、`tz_check` が返す修正のパスが実在しないファイルを指す。隣のディレクトリの依存が壊れているときのメッセージは、普通のルートでも誤る） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | G29 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索と実行で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様と文書のとおりに直す） |
| 影響 | `tsuzuri mcp` の `tz_check`・`tz_fix_plan`・`tz_impact` と、知識グラフを読むツールのエラー |
| 主な影響ファイル | `src/mcp/path.rs`（`scrub`・`relative_text`）, `src/mcp/check.rs`（`run`・`fix_plan`）, `src/mcp/knowledge.rs`（`opened`・`built`・`graph_at`）, `tests/mcp.rs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

下の例は、ルートの絶対パスを `/work/app` と書きます。ツールは次の関数で呼びます。

```sh
ask() { printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}' \
  "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" | tsuzuri mcp --root /work/app | tail -n 1; }
```

### A. ルートと同じ文字列を、ルートでない場所からも消す

- 再現 1: `/work/app/Main.tz` は `def main :: unit -> i32 = \() -> 0`、`/work/app/Tsuzuri.toml` は次のとおりです。`/work/app-lib` はありません。

```toml
[package]
name = "app"
version = "0.1.0"

[dependencies]
geometry = { path = "../app-lib" }
```

| コマンド | メッセージ |
| --- | --- |
| `tsuzuri check /work/app` | `cannot inspect dependency directory '/work/app-lib': No such file or directory (os error 2)` |
| `ask tz_check '{}'` | `cannot inspect dependency directory '.-lib': No such file or directory (os error 2)` |

- 再現 2: ルートの下のパスに、ルートの絶対パスと同じ並びがもう一度現れる場合です。`/work/app/nested/work/app/Main.tz` を次の内容にします。ルートが `/app` のコンテナなら、`lib/app/Main.tz` が同じ形です。

```text
def main :: unit -> i32 = \() ->
    let unused = "https://example.com/work/app/doc"
    0
```

`ask tz_check '{"path":"nested/work/app"}'` の本文は次のとおりです。パスは `nested/work/app/Main.tz`、2 行目のリテラルは `"https://example.com/work/app/doc"` のはずです。

```text
nestedMain.tz:2:9: warning[W1001]: unused local 'unused'; prefix it with '_' to silence this warning
  2 |     let unused = "https://example.comdoc"
```

`structuredContent` の `path` と `fixes[].edits[].path` も `nestedMain.tz` です。同じ引数の `tz_fix_plan` は、差分も `edits` も正しいパスで返します。

- 期待する結果と根拠: `docs/language/01-overview-and-declarations.md` の「知識グラフ（kg）」は、MCP が `check` と「同じ答え」を返すと書いています。設計（G29 の `tz_check` の手順 5）は、パスを「根からの相対を `/` 区切りにしたもの」と定めています。
- 原因（行番号は HEAD `53d32133` のもの）: `src/mcp/path.rs` の `scrub`（83〜92 行）は、`{root}/`・`{root}\`・`{root}` を `str::replace` で順に置き換え、前後の文字を見ません。`src/mcp/check.rs` の `run` は、`shown_path` で相対にしたパスを含む本文と JSON の全体に、これを当てます（71〜80 行、123〜130 行）。このため、すでに正しいパス、ソースの行、`edits` まで書き換えられます。`tz_fix_plan` は、差分と `edits` の文字列を `scrub` から外してあります（230〜259 行）。

### B. ルートの外の依存を、絶対パスか `.` で表示する

- 再現: 再現 1 の `Tsuzuri.toml` の依存を `path = "../geometry"` に変えます。

| `/work/geometry` の状態 | `tz_check` | `tz_fix_plan`・`tz_symbol` |
| --- | --- | --- |
| ない | `Tsuzuri.toml:6:1: error[E2001]: cannot inspect dependency directory '/work/geometry': …` | `cannot inspect dependency directory '/work/geometry': …` |
| `Tsuzuri.toml` がない | `.:1:1: error[E2001]: cannot inspect package manifest '/work/geometry/Tsuzuri.toml': …` | `cannot inspect package manifest '/work/geometry/Tsuzuri.toml': …` |
| `Tsuzuri.toml` の 2 行目が `name = geometry` | `.:2:8: error[E0002]: expected '"'` | `expected '"'` |

3 行目では、どのファイルが誤りなのかが、どのツールの答えからも分かりません。`tsuzuri check` は `/work/geometry/Tsuzuri.toml:2:8` と表示します。ホームディレクトリの下なら、絶対パスは利用者名を含みます。

- 期待する結果と根拠: `../geometry` のような、ルートからの相対パスです。`tsuzuri-docs/docs/compiler/mcp.md` は「サーバー自身はコードを実行せず絶対パスも漏洩しません」と書いています。
- 原因: `scrub` はルートだけを消します。メッセージの中のパスは、`src/driver.rs` の `io_error`（11009 行）が絶対パスで埋め込んだものです（依存のディレクトリは `src/driver/project.rs` の 1135 行）。`relative_text`（`src/mcp/path.rs` の 69〜80 行）は、ルートの外のパスをすべて `.` にします。`tz_fix_plan`（196 行）と `src/mcp/knowledge.rs` の `opened`（56 行）は、エラーのメッセージだけを返し、`error.path` を捨てます。

- 見つけ方: A は、`scrub` を Lean 4 で書き写し、「前後が区切りのときだけルートとみなす」規則と比べました。ルートを `/a` とし、`/`・`a`・`b`・空白からなる 8 文字以下の 87,381 個の文字列のうち、25,866 個で結果が違い、相対パス 3,860 個のうち 1,892 個が書き換えられます（最短の例は `b/a` → `b.` と `/ab` → `.b`）。3 回の置き換えを読めば原因が分かるので、付録はありません。B は、依存が壊れたプロジェクトを CLI と比べて見つけました。

## 進め方

1. `src/mcp/path.rs` の `relative_text` は、ルートの外のパスに、共通の親までの `..` を付けた相対パス（`../geometry/Tsuzuri.toml`）を返します。共通の部分がないとき（Windows の別のドライブ）は、最後の要素だけを返します。ビルドキャッシュの保存先の下のパスは、`..` でつなぐとホームディレクトリの利用者名が残ることがあるので、`packages/` から後ろだけを返します【推定】。`path` 引数の検査（`resolve_path`）は変えません。
2. `scrub` を、パスの境界を見る規則に変えます。
   - 開始: 文字列の先頭か、直前が空白・`(`・引用符（`'`・`"`・`` ` ``）の位置だけを見ます。
   - 対象: ルートと、その親のディレクトリ。長いものから順に試します。ルートは今と同じく消し（単独なら `.`）、`k` 個上の親は `..` を `k` 個つないだものに置き換えます。`/work/app-lib` は `/work/app` に続く文字が `-` なので一致せず、`/work` で一致して `../app-lib` になります。
   - 終わり: 直後が `/`・`\`・文字列の終わりか、名前に使わない文字。直前が `'` なら、終わりも `'` か区切りだけにします（空白を含む名前 `'/work/app lib'` を途中で切らないため）。
   - 共通の親がファイルシステムのルートだけのとき（ルート `/app` と `/geometry`）は、直前が `'` で、`/` の直後が英数字・`_`・`.` の場合だけ `../geometry` にします。この条件がないと、`[sources]` の値の誤り（`E0002`）のメッセージ `… with '/' between its parts …` の `'/'` まで書き換えます。
   - 親のディレクトリの書き換えは、`Project::load` のエラーだけに使います。解析の診断では、メッセージの引用がパスとは限らないので、ルートだけを消します。
3. `src/mcp/check.rs` の `run` は、描画の後ではなく前に書き換えます。診断を複製し、`message`・`help`・`related[].message`・`fixes[].title` だけに `scrub` を当ててから、`render_with` と `json_with` に渡します。本文と JSON の全体への `scrub`・`scrub_value` は消します。パスは `shown_path` と `relative_text` が作り、ソースの行と `edits` は書き換えません。
4. `fix_plan` は、`title` と `reason` だけに `scrub` を当てます。`edit["path"]` は、`rebased` になければそのまま返します（255 行の `scrub` を消す）。
5. 読み込みのエラーを `ToolError` にする関数を 1 つ作り、`fix_plan` と `opened` で使います。`error.diagnostic.span.end` が 0 でないときは、先頭に `../geometry/Tsuzuri.toml:2:8: ` の形の位置を付けます。0 のときは、メッセージがパスを含むので、今と同じくメッセージだけにします。
6. テスト: `src/mcp/path.rs` の `scrub_removes_the_root` に、`'/r-lib'`・`x/r/Main.tz`・`https://h/r/doc`・`'/r lib'` と、外のパス（`relative_text` の `/elsewhere` は `../elsewhere` になる）を足します。`tests/mcp.rs` に、再現 1・2 と B の 3 行を足します。再現 2 は、一時ディレクトリをルートにし、その下に `nested` とルートの絶対パスをつないだディレクトリを作れば、短いルートがなくても書けます（Unix だけ）。ソースの行は 120 文字で切って表示されるので、リテラルはルートの絶対パスだけにし、行が 120 文字を超えないようにします。
7. `docs/architecture/02-build-cache-and-platform.md` の「MCP サーバー」に、書き換えるフィールドと外のパスの表し方を書き、`node scripts/gen-docs.mjs` を実行します。

Windows では確かめていません。メッセージの中の区切りは `\` のまま残ります（`..\geometry`）。

## 受け入れ条件

- [x] 再現 1 の `tz_check` のメッセージが `cannot inspect dependency directory '../app-lib': No such file or directory (os error 2)` になる。
- [x] 再現 2 の `tz_check` で、本文・`path`・`edits[].path` が `nested/work/app/Main.tz` になり、表示されるソースの行がファイルの行と同じになる。
- [x] B の 3 つの状態で、`tz_check` の位置が順に `Tsuzuri.toml:6:1`、`../geometry/Tsuzuri.toml:1:1`、`../geometry/Tsuzuri.toml:2:8` になる。どのツールの答えにも `/work/` が現れない。
- [x] B の 3 行目で、`tz_fix_plan` と `tz_symbol` のエラーが `../geometry/Tsuzuri.toml:2:8: expected '"'` になる。
- [x] ルートの `Tsuzuri.toml` に `[sources]` の `common = ["../x"]` を書いたときの `tz_check` のメッセージが、今と同じく `with '/' between its parts` を含む。
- [x] 今正しい答えが変わらない。`tests/mcp.rs` の `tz_check_never_shows_the_root_path`・`tz_check_matches_check_json` と、`tests/mcp_knowledge.rs` の `tz_fix_plan_keeps_source_lines_that_name_the_root` が、期待値を変えずに通る。
- [x] `cargo nextest run --locked --test suite_tooling mcp::`、`cargo nextest run --locked --test suite_tooling mcp_knowledge::`、`cargo test --locked --lib mcp::path` が通る。

## 対象外

- `tsuzuri check` の表示。CLI は、渡されたパスと絶対パスを今のまま使う。
- `tz_impact` が、依存の壊れたディレクトリに `neither a knowledge graph nor a project directory` と答えて原因を示さないこと（`src/mcp/knowledge.rs` の 580 行）。

## 実装と検証（2026-12-26）

- 実装した内容:
  1. `src/mcp/path.rs`: `relative_text` でビルドキャッシュ（`package_store()`）配下は `packages/...`、その他のルート外パスは共通の親からの `..` 相対パス（共通要素がなければ末尾要素）を返すようにしました。`scrub` をパス境界判定（開始: 先頭・空白・`(`・引用符、終了: `/`・`\`・終端・区切り文字、直前が `'` なら終端・`/`・`\`・`'` のみ）に変更し、`Project::load` 用の `scrub_load` で親ディレクトリの `..` 書き換え（FS ルートは `'/名前` のみ）を行うようにしました。読み込みエラーを整形する `load_error` を追加しました。
  2. `src/mcp/check.rs`: 描画後の `scrub` / `scrub_value` を廃止し、描画前に `message`・`help`・`related[].message`・`fixes[].title` のみを書き換える `scrub_diagnostic` を導入しました。`fix_plan` は `title`・`reason` のみを書き換え、`edits[].path` の `scrub` を除去しました。読み込みエラーは `load_error` を使います。
  3. `src/mcp/knowledge.rs`: `opened` の読み込みエラーに `load_error` を使うようにしました。
  4. `docs/architecture/02-build-cache-and-platform.md`: 「MCP サーバー」の記述を更新しました。
  5. `src/mcp/path.rs`（単体テスト）と `tests/mcp.rs`（`tz_check_scrubs_only_path_boundaries_and_shows_outside_dependencies`）に回帰テストを追加しました。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo test --locked --lib mcp::path`: 2 passed, 0 failed
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling mcp::`: 成功（51 tests）
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling mcp_knowledge::`: 成功（24 tests）
- チケットから外れた判断: バッチトレインの制約により `node scripts/gen-docs.mjs`（`docs/architecture.md` の再生成）は統合段階に繰り延べました。
- 更新した文書のページ: `docs/architecture/02-build-cache-and-platform.md`。
- 変更したファイルの一覧: `src/mcp/path.rs`, `src/mcp/check.rs`, `src/mcp/knowledge.rs`, `tests/mcp.rs`, `docs/architecture/02-build-cache-and-platform.md`, `_features/_completed/GC44-mcp-root-removed-from-wrong-paths.md`
