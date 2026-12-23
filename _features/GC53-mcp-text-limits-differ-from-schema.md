# GC53: MCP のツールの本文が、宣言した上限に従わない（`tz_callers` は `limit` を上げると行が減り、`tz_search` は件数を切ったことを書かず、`tz_brief` の既定の `budget` は 6000 ではない）

| 項目 | 内容 |
| --- | --- |
| ID | GC53 |
| 分類 | 不具合（ツールの出力と、スキーマ・文書の数値の誤り） |
| 優先度 | P3（`structuredContent` の行は正しい。件数の多い宣言でだけ、本文が短くなる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | G28・G29 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（スキーマと答えを比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`tz_brief` のスキーマの既定値を、実装に合わせて直す |
| 影響 | `tsuzuri mcp` の `tz_callers`・`tz_search`・`tz_path`・`tz_symbol`・`tz_brief`。プロトコル `2024-11-05` と `2025-03-26` のクライアントは、本文だけを受け取る |
| 主な影響ファイル | `src/mcp/knowledge.rs`（`callers`・`limited_text`・`search`・`path`・`symbol`・`brief`）, `src/mcp/tools.json`, `tests/mcp_knowledge.rs`, `tests/mcp.rs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

### A. 本文の行数と「切った」という表示

- 再現プログラム: `Main.tz` を次のコマンドで作ります。`base_function` を呼ぶ関数が 60 個あります。`Tsuzuri.toml` は `name = "app"`、`version = "0.1.0"` だけです。

```sh
{ printf '%s\n' 'def base_function :: i64 -> i64 = \n -> n + 1'
  for i in $(seq 0 59); do printf 'def caller_number_%02d :: i64 -> i64 = \\n -> base_function n + %d\n' $i $i; done
  printf '%s\n' 'def main :: unit -> i32 = \() -> 0'; } > Main.tz
```

- 実際の結果:

| 呼び出し | 本文の行 | 本文の最後 | `structuredContent` |
| --- | --- | --- | --- |
| `tz_callers {"id":"base_function"}`（`limit` は 50） | 50 | `…10 more; raise limit` | 50 行、`truncated: true` |
| `tz_callers {"id":"base_function","limit":200}` | **35** | `…25 more` | 60 行、`truncated: false` |
| `tz_search {"query":"caller"}`（`limit` は 20） | 20 | `summary: 20 matches`。残りの件数はない | 20 行、`truncated: true` |
| `tz_search {"query":"caller","limit":50}`（呼び出し元が 40 個のプログラム） | **27** | `…13 more` と `summary: 40 matches` | 40 行、`truncated: false` |
| `tz_brief {"id":"Main"}` | 39 | `…22 more` | `truncated: false` |
| `tz_brief {"id":"Main","budget":6000}` | 60（全部） | – | `truncated: false` |

`limit` を 200 に上げると、本文の行は 50 から 35 に減ります。呼び出し元が 40 個のプログラムでは、既定の `limit`（50）でも 35 行と `…5 more` になります。`limit` で切った答えの行には、切らない答えにある引数の渡し方（`args copy`）もありません。`tz_symbol {"id":"base_function"}` も、呼び出し元を `…9 more` で切って `truncated: false` を返します。

`tz_path` も経路の途中を省きます。次のプログラムで、`_16` から `_00` までを `"depth":16` で尋ねると、`structuredContent` の `steps` は 16 個、`truncated` は `false` ですが、本文は 9 段と `…7 more` と `summary: 16 steps` です。

```sh
{ L=long_function_name_to_fill_the_text_of_the_answer_of_the_tool_number
  printf 'def %s_00 :: i64 -> i64 = \\n -> n + 1\n' $L
  for i in $(seq 1 16); do printf 'def %s_%02d :: i64 -> i64 = \\n -> %s_%02d n\n' $L $i $L $((i-1)); done
  printf '%s\n' 'def main :: unit -> i32 = \() -> 0'; } > Main.tz
```

- 期待する結果と根拠: `src/mcp/tools.json` は、`tz_callers` の `limit` を「Most rows to return.」、各行の内容を「Each row has the caller id, the position and the argument conventions.」、`tz_brief` の `budget` を `"default": 6000` と宣言し、`tools/list` でクライアントに渡します。`src/mcp/knowledge.rs` の `limited_text` のコメントも「what the model reads is what `structuredContent` holds」と書いています。
- 原因（行番号は HEAD `53d32133` のもの）:
  - `callers`（340 行）と `search`（289 行）は、`budget: None` で `src/kg/query.rs` の照会を呼びます。照会は、本文を CLI 用の `LIST_BUDGET`（2,000 文字。16 行）で切ります。行が `limit` を超えたときだけ、本文を行から作り直す（`limited_text`。392 行）ので、超えないときは 2,000 文字の上限が残ります。`limited_text` は `args` を書きません。
  - `path`（483 行）も `Options::default()` を渡すので、同じ 2,000 文字で切れます。
  - `truncated` は、行の数だけから計算されます。
  - `search` は、切った後の件数 `matches.len()` を `summary:` に書きます（323〜331 行）。
  - `brief`（266 行）は、`budget` がなければ `None` を渡し、`src/kg/brief.rs` の 12〜14 行の値（プロジェクト 2,400、モジュール 1,600、宣言 700 文字）が使われます。

### B. JSON の入れ子の上限の数値

- 実際の結果: 配列とオブジェクトを合わせて 127 段の `ping` には答え、128 段では `-32700`（`parse error: recursion limit exceeded at line 1 column 180`）を返します。

```sh
nest() { node -e 'const k = process.argv[1] - 2; console.log(`{"jsonrpc":"2.0","id":1,"method":"ping","params":{"x":${"[".repeat(k)}${"]".repeat(k)}}}`)' $1 | tsuzuri mcp; }
nest 127; nest 128
```

- 期待する結果と根拠: `tsuzuri-docs/docs/compiler/mcp.md` は「JSON ネスト深さ 128（超過時は `-32700`）」と書いているので、128 段は受理されるはずです。
- 原因: `src/mcp/rpc.rs` の `parse`（124 行）が使う `serde_json::from_str` は、残りの深さを 128 から数え、0 になると失敗します。受理されるのは 127 段までです。`tsuzuri lsp` も同じで、127 段の `initialize` に答え、128 段を拒否します。`docs/architecture/02-build-cache-and-platform.md` の「言語サーバー」は「JSON 再帰深度 128 を上限」と書いています。`tests/mcp.rs` は 129 段だけを試すので、違いを検出しません。

- 見つけ方: A は、`limit` と `budget` の値を変えて、本文と `structuredContent` の行を比べました。B は、126〜129 段のメッセージを送って確かめました。モデルは関わらないので、付録はありません。

## 進め方

1. `callers`・`search`・`path` は、照会に `budget: Some(usize::MAX)` を渡し、切られていない本文を受け取ります。`uses`（`relation` が `uses_type`）にも同じ値が渡ります。`tz_path` の段は `depth` の 16 が上限なので、ほかに切る処理は要りません。本文の全体は、今と同じく `cap_text` の 200,000 文字が上限です。
2. 本文は、行の数が `limit` を超えたときだけ、`limit` で切ります。
   - `tz_callers`: 作り直さずに、照会の本文の見出し、先頭の `limit` 行、`…N more; raise limit`、`summary:` の行（その前に `note:` の行があれば、それも）を使います。`args` と `+N sites` が残ります。`limit` がスキーマの最大値（200）のときは、上げられないので `…N more` にします。
   - `tz_search`: `kind` で選んだ後の全件数を `total` とし、`matches` の後に `…{total - limit} more; raise limit`（最大値の 50 では `…N more; narrow the query`）を足し、`summary:` に `total` を書きます。
3. `tz_symbol` と `tz_brief` は本文の文字数の上限を保ち、切ったときに `truncated` を `true` にします。同じ照会を `budget: Some(usize::MAX)` でもう一度呼び、本文が違えば切られたと判定します。宣言の `tz_brief` は、`budget` によらず呼び出し元を 5 個だけ書いて `…55 more` とするので、これは切られたと数えません。
4. `tz_brief` のスキーマは D1 のとおりに直します。`tools/list` の応答は 16,384 バイト未満に保ちます（`tools_list_stays_small`）。
5. B は文書の数値を直します。`docs/architecture/02-build-cache-and-platform.md` の「言語サーバー」と、`tsuzuri-docs/docs/compiler/mcp.md` の上限を 127 に変え、`node scripts/gen-docs.mjs` を実行します。`tests/mcp.rs` の `hostile_inputs_never_break_the_session` に、127 段の受理と 128 段の拒否を足します。
6. `tests/mcp_knowledge.rs` に、A の表の呼び出しと、名前の長い関数の 16 段の `tz_path` と、`base_function` の `tz_symbol` を足します。

## 決定事項

- **D1**（既定案）: `tz_brief` の `budget` のスキーマから `"default": 6000` を消し、説明に「Default: 2400 for the project, 1600 for a module, 700 for a declaration.」と書く。実装は変えない。仕様は MCP が CLI と「同じ答え」を返すと定めており、引数のない `tz_brief` は `tsuzuri kg brief` と同じ文字数で切れるままになる。
- **D1 の別案**: 引数がないときに 6,000 文字を使う。スキーマは今のままで正しくなるが、大きいモジュールの答えが `tsuzuri kg brief` と `tz://kg/brief/{id}` より長くなる。

## 受け入れ条件

- [ ] A のプログラムで、`tz_callers {"id":"base_function","limit":200}` の本文に 60 個の呼び出し元があり、`more` の行がない。`{"id":"base_function"}` の本文は 50 行と `…10 more; raise limit` と `summary: 60 callers, depth 1` で、各行が `args copy` を含む。
- [ ] `tz_search {"query":"caller"}` の本文が、20 行と `…40 more; raise limit` と `summary: 60 matches` になる。呼び出し元が 40 個のプログラムでは、`{"query":"caller","limit":50}` の本文に 40 行があり、`more` の行がない。
- [ ] `tz_path` のプログラムの 16 段の経路で、`tz_path` の本文に 16 段があり、`more` の行がない。
- [ ] `tz_symbol {"id":"base_function"}` と `tz_brief {"id":"Main"}` が `truncated: true` を返し、`tz_brief {"id":"Main","budget":6000}` が `truncated: false` を返す。
- [ ] `tools/list` の `tz_brief` の `budget` に `6000` がなく、説明に 2400・1600・700 がある。
- [ ] 127 段の `ping` に答え、128 段に `-32700` を返すテストが通る。
- [ ] 切られない答えは変わらず、`cargo nextest run --locked --test suite_tooling mcp_knowledge::`（`kg_tools_agree_with_the_cli`、`tz_callers_follows_depth_and_stops_on_cycles` を含む）と `cargo nextest run --locked --test suite_tooling mcp::` が通る。

## 対象外

- `tsuzuri kg` のコマンドの既定の文字数。CLI は `--budget` で変えられる。
- JSON の入れ子を 128 段まで受理すること。`serde_json` の上限は変えられず、上限をなくすとスタックを使い切る入力を受け付ける。
