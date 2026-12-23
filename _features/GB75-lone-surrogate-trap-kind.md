# GB75: 孤立サロゲートを含む文字列を `Debug.print` や `Utf8String.of_str` に渡すと、トラップの理由が `invalid Unicode encoding` ではなく `numeric runtime trap` になる

| 項目 | 内容 |
| --- | --- |
| ID | GB75 |
| 分類 | 不具合（診断。トラップの種別の誤り） |
| 優先度 | P3（トラップすることは正しい。理由の文と、ホストが受け取る種別の番号だけが違う） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | B10 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（仕様のトラップの記述を 1 つずつ実行して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文書が約束する種別に合わせる） |
| 影響 | UTF-16 の文字列を UTF-8 に変換するトラップ（`Debug.print`、`Utf8String.of_str`、`u8$"..."`、トップレベルの結果の表示）の理由の文、`E2005`、`.trap.json` の `kind`、`tsuzuri_trap_info.kind`、`Domain.Failure.kind`。すべての最適化レベル |
| 主な影響ファイル | `src/llvm_traps.rs`（`runtime_kind`）, `tests/trap_locations.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
let text = "caf\uD83D"
Debug.print text
```

- 実際の結果（`-O0`・`-O3`・`-O0 --backend fast` と、wasm32 の `-O0`・`-O3` で同じ。`E2005` の診断は省きました）:

```text
$ tsuzuri run Main.tz
trap: numeric runtime trap at ./Main.tz:2:1
```

`Domain.run` で受け取る番号も同じ誤りです。次のプログラムは、`-O0` でも `-O3` でも、2 行とも `kind 10: numeric runtime trap at ...` を表示します。

```text
def reason :: Result<i64, Domain.Failure> -> string = \r -> match r with
    | Ok n -> $"ok {n}"
    | Error f -> $"kind {f.kind}: {f.message}"

do! IO.puts (reason (Domain.run (\() -> { let t = Utf8String.of_str "a\uD800"; t.length })))
do! IO.puts (reason (Domain.run (\() -> { let s = "a\uD800"; let t = u8$"<{s}>"; t.length })))
```

文字列の代わりに文字 `'\uD83D'` を結果として表示するプログラムは、正しく `trap: invalid Unicode encoding` になります。

- 期待する結果と根拠: 理由は `invalid Unicode encoding`、番号は 12 になるはずです。
  - `tsuzuri-docs/docs/stdlib/core/debug.md`: 「出力対象の `string` に孤立サロゲートが含まれており UTF-8 へ変換できない場合、`invalid Unicode encoding` でトラップします。」
  - `docs/language/02-io-trap-debug-test.md` の「トラップ隔離（`Domain`）」にある `TrapKind` の番号の一覧: 「10 `numeric runtime trap`」「12 `invalid Unicode encoding`」

- 原因（行番号は HEAD `53d32133` のもの）: ランタイムの関数の中のトラップの種別は、`src/llvm_traps.rs` の `runtime_kind`（163〜209 行）が関数名から決めます。`Encoding` になるのは、名前に `decode`・`character`・`Utf8Char` のどれかを含む関数だけです（197〜201 行）。UTF-16 から UTF-8 への変換は `@tz.utf8string.from_string` と、その別版（`.short`・`.bulk`・`.portable`・`.utf16`）なので、どれにも当たらず、最後の `else` の `NumericRuntime` になります。
- 見つけ方: モデルは使わず、仕様の文を実行して比べました。付録はありません。

## 進め方

1. `runtime_kind` の `Encoding` の条件に、`function.starts_with("@tz.utf8string.from_string")` を足します。接頭辞で比べるのは、別版も同じ種別にするためです。これらの関数がトラップするのは、孤立サロゲートがあるときと、長さが 2^53 − 1 を超えるときだけで、`string` の長さの上限は 2^53 − 1 なので、後者は起きません。
   `from_string` を持たない `@tz.string.from_utf8` などは変えません。`src/runtime/string_compact.ll` のものは、長さの上限を超えたときにトラップし、符号の誤りではないからです。
2. `tests/trap_locations.rs` に、`Debug.print`、`Utf8String.of_str`、`u8$"<{s}>"`、トップレベルの結果の 4 つについて、`-O0` と `-O3` の理由の文と位置を確かめるテストを足します。
3. `tsuzuri-docs/docs/stdlib/core/domain.md` の種別 12 の説明「不正な符号列のデコード失敗」を、「不正な符号列のデコードか、孤立サロゲートを含む文字列の UTF-8 への変換の失敗」に変えます。

## 受け入れ条件

- [ ] `Main.tz` が、`-O0` と `-O3` で `trap: invalid Unicode encoding at ./Main.tz:2:1` で終わる。
- [ ] `Domain.run` のプログラムの 2 行が、`kind 12: invalid Unicode encoding at ./Main.tz:5:51` と `kind 12: invalid Unicode encoding at ./Main.tz:6:70` になる。
- [ ] `let text = "caf\uD83D"` と `text` の 2 行のプログラムも、理由が `invalid Unicode encoding` になる。
- [ ] `cargo nextest run --locked --test suite_codegen trap_locations::` と `cargo nextest run --locked --test suite_concurrency domain::` が通る。

## 対象外

- `IO.puts`・`IO.print`・`IO.eputs`・`IO.eprint` に同じ文字列を渡したときの理由 `non-exhaustive match`。`std/IO.tc` のこれらの関数は、`try_` の付く関数の `Error` を `Result.get` に渡し、`Result.get` は `unreachable ()` を呼ぶ。`unreachable ()` が種別 7 になることは文書どおりで、`tests/io.mjs` と `tests/trap_locations.rs` が、書き込みの失敗でこの文を確かめている。理由を区別したいプログラムは、`IO.try_puts` で `IO.InvalidEncoding` を受け取れる。
