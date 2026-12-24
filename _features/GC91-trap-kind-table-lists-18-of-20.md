# GC91: `TrapKind` の番号の表が 18 種類のままで、書いてある式で `site` から種類を求めると、20 種類を使う実際の番号と合わない

| 項目 | 内容 |
| --- | --- |
| ID | GC91 |
| 分類 | 文書の誤り（トラップの番号の表と式） |
| 優先度 | P3（文書だけの誤り。`kind` を直接読むホストは影響を受けない。式で `site` を解読するホストは、違う理由を表示する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | B10・NS01・D16・E14 |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（`--trap-mode return` のモデルを作るために仕様と実装を照合して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2・4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書を実装に合わせる修正） |
| 影響 | `Domain.Failure`、`tsuzuri_trap_info`、`.trap.json` の番号を読む利用者。実行結果は変わらない |
| 主な影響ファイル | `docs/language/02-io-trap-debug-test.md`, `docs/architecture/02-build-cache-and-platform.md`, `src/llvm_traps.rs`（テストを足す）。ほかに `tsuzuri-docs` の `domain.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def show :: Result<i64, Domain.Failure> -> IO<unit> = \result ->
    match result with
    | Result.Ok value -> IO.puts $"{value}"
    | Result.Error failure -> IO.puts $"kind {failure.kind}, site {failure.site}: {failure.message}"

def main :: unit -> i32 = \() ->
    let zero = 0
    let xs = [1, 2, 3]
    let big = Rational.make 9223372036854775807 1
    let index = Domain.run (\() -> xs[zero + 5])
    do! show index
    let rational = Domain.run (\() -> Rational.num (big + big))
    do! show rational
    0
```

- 実際の結果（`tsuzuri run Main.tz`。`-O0` でも同じ）:

```text
kind 3, site 264: index out of bounds at ./Main.tz:10:36
kind 19, site 320: rational overflow at ./Main.tz:12:52
```

- 文書: `docs/language/02-io-trap-debug-test.md` の「トラップ隔離（`Domain`）」は「`TrapKind` の番号（`Failure.kind`、`tsuzuri_trap_info.kind`。site は `1 + n × 18 + kind`）」と書き、0 から 17 までの理由を並べています。この式で `site` から求めた種類は、実際の種類と合いません。

| `site` | 文書の式 `(site - 1) % 18` | 実際の `(site - 1) % 20` |
| --- | --- | --- |
| 264 | 11 `wasm runtime trap` | 3 `index out of bounds` |
| 320 | 13 `debug output failed` | 19 `rational overflow` |

- 期待する結果: 表に 18 `null extern handle` と 19 `rational overflow` があり、式の係数が 20 です。
- 原因（行番号は HEAD `53d32133` のもの）: 実装の係数は `TrapKind::ALL.len()`（`src/llvm_traps.rs` の 308 行と 353 行、`src/driver.rs` の 8424 行）で、`TrapKind::ALL` は 20 個です（`crates/tsuzuri-diagnostics/src/trap.rs` の 34 行）。文は B10 が 18 個のときに書きました。NS01 が `NullHandle` を、D16 が `RationalOverflow` を足したときに、文は直されませんでした。文と `TrapKind::ALL` を比べるテストはありません。
- 同じ原因のほかの形:
  - `docs/architecture/02-build-cache-and-platform.md` の 40 行は、`--trap-info` で分けるビルドの番号について、「種類の数は `TrapKind::ALL` の 19」、「19 種類で 6,898」と書いています。実際の種類の数は 20 で、ファイルの数の上限 `i32::MAX / (20 * 2^14)` は 6,553 です（`src/llvm_traps.rs` の 233 行）。同じ段落の「範囲の数が 6,898 ファイルか」も違います。
  - `tsuzuri-docs/docs/stdlib/core/domain.md` の `kind` の表も、0 から 17 までです。
  - `rational overflow` は、`docs/language/` にも `tsuzuri-docs` にも書かれていません。
- 見つけ方: 仕様の表と `TrapKind::ALL` を見比べて見つけました。モデルは使っていません。

## 進め方

1. `docs/language/02-io-trap-debug-test.md` の文に、18 `null extern handle` と 19 `rational overflow` を足し、式を `1 + n × 20 + kind` にします。種類を足すと係数が変わるので、ホストは `site` を割り算で解読せず、`kind` か `.trap.json` を読むように書きます。`node scripts/gen-docs.mjs` で `docs/language.md` を作り直します。
2. `docs/architecture/02-build-cache-and-platform.md` の 40 行の 19 を 20 に、2 か所の 6,898 を 6,553 に変えます。
3. `tsuzuri-docs/docs/stdlib/core/domain.md` の表に 2 行を足します。18 は `Failure` には現れません。`Domain.run` の本体から `extern` の関数を呼ぶと、`E1038` で拒否されるためです。
4. `src/llvm_traps.rs` のテストで、手順 1 の文を読み、並んでいる番号と理由が `TrapKind::ALL` と `description()` に一致し、係数が `TrapKind::ALL.len()` に等しいことを確かめます。手順 2 の段落の種類の数と、ファイルの数の上限（`STABLE_SOURCES`）も同じテストで確かめます。

## 受け入れ条件

- [ ] 文と `domain.md` の表が 0 から 19 までの 20 個を持ち、理由が `TrapKind::description()` と一致する。
- [ ] 文の式で 264 から 3、320 から 19 が求まる。
- [ ] 手順 4 のテストが通り、手順 1 の文から 19 を消すか、係数を 18 に戻すか、手順 2 の種類の数を 19 に戻すと失敗する。
- [ ] `node scripts/gen-docs.mjs --check` が通る。

## 対象外

- `TrapKind` の番号と `site` の決め方の変更。
