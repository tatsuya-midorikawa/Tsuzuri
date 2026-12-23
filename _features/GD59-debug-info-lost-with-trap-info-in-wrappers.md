# GD59: `-g` と `--trap-info` を一緒に使うと、入口が `IO` のプログラムや、配列・文字列を受け渡す `export def` のデバッグ情報が LLVM にすべて捨てられ、ブレークポイントを設定できない

| 項目 | 内容 |
| --- | --- |
| ID | GD59 |
| 分類 | 不具合（デバッグ情報。ソース位置とトラップの目印を行に書く順序の誤り） |
| 優先度 | P2（`IO.puts …` で終わる普通のプログラムを `tsuzuri run -g` や VS Code 拡張のデバッグで動かすと、LLVM の警告が表示され、ソースの行にブレークポイントを設定できない。計算の結果は変わらず、`--trap-info` を付けずに `tsuzuri build -g` でビルドすると避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | G04・G08・G16 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（入口が `IO` のプログラムを `-g` で動かして見つけ、別の担当が別のプログラムで再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 と 2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書が約束しているデバッグ情報を出す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 既定の LLVM バックエンドで `-g` と `--trap-info` を一緒に使うビルド。`tsuzuri run -g` と、VS Code 拡張のデバッグ用のビルド（`vsc/src/core.ts` 927〜929 行）は、いつも両方を使う。入口の型が `IO<unit>` か `IO<i32>` のプログラム、スカラー以外を受け取るか返す `export def`、ホストへ渡すコールバックで起きる。native の `-O0`・`-O3` と wasm32 の `-O0` で確かめた。値で終わる入口、`def main :: unit -> i32`、`--backend fast` では起きない。Linux と Windows では確かめていない |
| 主な影響ファイル | `src/llvm_debug.rs`（`wrapper`）, `src/llvm_traps.rs`（`marked`）, `tests/debug_info.rs`, `tests/debug_info.mjs`, `tests/debugger.mjs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
@inline(never)
def half :: i64 -> i64 = \n ->
    let m = n / 2
    m

IO.puts (str (half 84))
```

- 実際の結果: 標準出力は `42` で正しいのですが、標準エラーに次のメッセージが出ます（ファイルのパスは省きました）。

```text
$ tsuzuri run Main.tz -g
42
inlinable function call in a function with debug info must have a !dbg location
  %v0 = call fastcc %"tz.record.IO.IO[unit]" @"tz.fn.Main.$entry"(i32 61)
warning: ignoring invalid debug info
warning: no debug symbols in executable (-arch arm64)
```

`tsuzuri build Main.tz <オプション> -o app` の出力にある関数の数（`llvm-dwarfdump --debug-info app.dwarf` の `DW_TAG_subprogram`）と、LLDB のブレークポイント（`target symbols add app.dwarf` の後の `breakpoint set -f Main.tz -l 3`）は次のとおりです。

| 最後の行 | オプション | DWARF の関数 | 3 行目のブレークポイント |
| --- | --- | --- | --- |
| `IO.puts (str (half 84))` | `-O0 -g --trap-info` | 0 個 | 設定できない（`no locations (pending)`） |
| 同じ | `-O0 -g --trap-info --debug-map`（macOS の VS Code 拡張） | – | 設定できない（同じ） |
| 同じ | `-O0 -g` | 13 個 | `Main.tz:3:13` |
| 同じ | `-O0 -g --trap-info --backend fast` | 13 個 | `Main.tz:3:13` |
| 同じ | `-O3 -g --trap-info` と `-O3 -g` | 0 個と 10 個 | – |
| 同じ | `--target wasm32 -O0 -g --trap-info` と `--target wasm32 -O0 -g` | 0 個と 12 個 | – |
| `half 84`（対照） | `-O0 -g --trap-info` | 3 個（`-g` だけのときと同じ） | `Main.tz:3:13` |
| 同じ | `-O0 -g --trap-info --debug-map` | – | `Main.tz:3:13` |

- 期待する結果と根拠: `tsuzuri run Main.tz -g` は `42` だけを表示し、`--trap-info` を付けても、`-g` だけのビルドと同じ関数がデバッグ情報に残るはずです。次の文は、`--trap-info` も `IO` の入口も除いていません。
  - `README.md` の「デバッグ情報と出力仕様」: 「`build` や `run` に `-g`（`--debug-info`）を付与することで、関数・行番号・変数・型の DWARF 情報を埋め込めます。」
  - `docs/architecture/02-build-cache-and-platform.md` の「デバッグ情報」: 「公開 ABI やコンソール用ラッパー関数にも適切なスコープ情報が付与され、`-O3` 最適化によって内部関数がインライン展開された場合でも元のソース位置情報が確実に保持されます。」

- 原因（行番号は HEAD `53d32133` のもの）: LLVM は、デバッグ情報を持つ関数どうしの `call` に位置（`!dbg`）がないと、モジュールのデバッグ情報をすべて捨てます。コンパイラーが生成するラッパーの `call` は、次の順に処理されて `!dbg` を失います。
  1. ラッパーの本体は、デバッグ情報のスコープを持たない `FunctionEmitter` で作られます（入口は `src/llvm_io.rs` の `entry` 3〜36 行、エクスポートとコールバックは `src/llvm_abi.rs` の `wrapper` 1148 行）。そのため `FunctionEmitter::instruction`（`src/llvm/emitter_expr.rs` 808〜829 行）は、`!dbg` を書かず、トラップの目印 `, !tz.site !N` だけを `call` の行末に書きます。
  2. `src/llvm_debug.rs` の `wrapper`（137〜179 行）が、後から位置を足します。169 行は必ず行末に書くので、`call …, !tz.site !N, !dbg !L` の順になります。
  3. `--trap-info` の処理では、`src/llvm_traps.rs` の `marked`（149〜161 行）が、行を `, !tz.site !` の前後に分け、後ろを番号として読みます。`N, !dbg !L` は番号として読めないので、`!dbg` と、目印が指すトラップの種別の両方が捨てられます。

  目印を最後に置く規則は、`src/llvm_facts.rs` 2303 行のコメントに「Keep `, !tz.site !N` last so `llvm_traps::marked` strips it cleanly.」と書かれています。`-g` だけのビルドには目印がなく、`--trap-info` だけのビルドでは位置を足さないので、どちらも正しく動きます。

- 同じ原因のほかの形: 目印のある本体を `src/llvm_debug.rs` の `wrapper` に渡す場所は、入口（`src/llvm.rs` 4380 行）のほかに 4 つあります。変換の要るエクスポート（5978 行）、コールバック（4168 行）、Objective-C のブロック（4198 行）とメソッド（`src/llvm_objc.rs` 1349 行）です。Objective-C の 2 つは実行して確かめていません。

次の `first` を `--emit object -O0 -g --trap-info` でビルドすると、DWARF の関数は 0 個です（`-g` だけなら 2 個）。引数が `ref string` のときと、結果が `[i64]` のときも同じ警告が出ます。引数と結果がスカラーだけなら出ません。

```text
export def first :: ref [i64] -> i64 = \values -> values[0]
```

`first` では、報告されるトラップの種別も `-g` で変わります。C のホストが NULL と長さ 1 を渡すと（`tz_first(0, 1)`）、`--trap-info` だけのときは `trap: index out of bounds at ./Main.tz:1:12`、`-g --trap-info` のときは `trap: numeric runtime trap at ./Main.tz:1:12` と表示されます。`docs/language/02-io-trap-debug-test.md` の「トラップ位置」は、添字の範囲外アクセスなどの種別を「明確に区別して報告します」と書いています。

関数 `twice` をホストへ渡す次のプログラムも、`--emit object -O0 -g --trap-info` で 0 個になります（`-g` だけなら 4 個）。

```text
extern def host_apply :: (i64 -> i64) -> i64 -> i64
def twice :: i64 -> i64 = \n -> n * 2
export def run :: i64 -> i64 = \n -> host_apply twice n
```

デバッグ情報がなくなるので、トラップの呼び出し履歴にも位置が付きません。再現プログラムの 3 行目を `let m = 84 / n`、最後の行を `IO.puts (str (half 0))` にすると、`tsuzuri run -g -O0` の履歴は `  at Main.$entry` で終わります。最後の行が `half 0` なら、`half` を呼んだ位置が付いて `  at Main.$entry (./Main.tz:6:1)` になります。

- 見つけ方: 入口が `IO` のプログラムを `-g` で動かしたときの警告から見つけました。`tests/debug_info.mjs` はこの警告を検査しますが、フィクスチャの入口が値（`answer 40`、`show 40`）なので見つかりません。`tests/debugger.mjs` は `--trap-info` を付けずにビルドします。モデルが関わらない不具合なので、付録はありません。

## 進め方

1. `src/llvm_debug.rs` の `wrapper` の 169 行を、トラップの目印がある行では目印の前に、ない行では今と同じ行末に位置を書くように変えます。

   ```rust
   let at = line.rfind(", !tz.site !").unwrap_or(line.len());
   let _ = writeln!(output, "{}, !dbg !{location}{}", &line[..at], &line[at..]);
   ```

   5 つの呼び出し元がまとめて直るので、ラッパーを作る側は変えません。この変更を当てたコンパイラーでは、再現プログラム・`first`・`run` の警告が消え、DWARF の関数の名前が `-g` だけのビルドと一致しました（native の `-O0`・`-O3` と wasm32 の `-O0`）。
2. `src/llvm_traps.rs` の `marked` に、目印の後ろを番号として読めることを確かめる `debug_assert!` を足します。`src/` で目印の後ろに文字列を書く場所は、今は 1 で直す行だけです。同じ誤りがまた入ると、開発用のビルドのテストが失敗します。
3. 回帰テスト:
   - `tests/debug_info.rs`: `debug_ir`（74〜99 行）は `emit_with_debug_info` の `trap_info` に `false` を渡すので、値を選べるようにします。再現プログラム（`Entry::Console`）と、`first`・`run`（`Entry::Library`）を、`trap_info = true` で native と WASM の両方に出力します。`define` の行に `!dbg` がある関数の中で、`@tz.fn.` か `@"tz.fn.` で始まる関数を呼ぶ行のすべてに `, !dbg !` があることを確かめます。
   - `tests/debug_info.mjs`: 再現プログラムを `-g --trap-info` と `-O0`・`-O3` で、native と wasm32 にビルドします。`execute`（14〜20 行）が、上の警告が出ると失敗させます。CI はこのスイートを実行しないので、手元で実行します。
   - `tests/debugger.mjs`（`ci.yml` が Linux で実行する）: `session`（30〜35 行）で `--trap-info` を選べるようにし、再現プログラムが 3 行目のブレークポイントで止まることを確かめます。macOS では `--debug-map` を付けた形でも実行されます。

## 受け入れ条件

- [ ] 再現プログラムの `tsuzuri run Main.tz -g` と `tsuzuri run Main.tz -g -O0` が `42` だけを表示し、標準エラーに何も書かない。
- [ ] 再現プログラムを `-O0 -g --trap-info` でビルドすると、`breakpoint set -f Main.tz -l 3` が `Main.tz:3:13` に設定される。macOS で `--debug-map` を足しても同じになる。
- [ ] native の `-O0`・`-O3` と wasm32 の `-O0` で、再現プログラムの `-g --trap-info` の DWARF にある関数の名前が、`-g` だけのビルドと一致する。`first` と `run` の object でも一致する。
- [ ] `tz_first(0, 1)` の報告が、`-g --trap-info` でも `trap: index out of bounds at ./Main.tz:1:12` になる。
- [ ] `IO.puts (str (half 0))` に変えたプログラムの呼び出し履歴が、`half` を呼んだ位置の付いた `  at Main.$entry (./Main.tz:6:14)` で終わる。
- [ ] 今まで正しく動いていた形が変わらない: 上のプログラムの `--emit llvm` の出力が、`-g` だけのときと `--trap-info` だけのときは、修正の前後で 1 バイトも変わらない。`cargo nextest run --locked --test suite_codegen`、`node tests/debug_info.mjs target/debug/tsuzuri`、`node tests/debugger.mjs target/debug/tsuzuri` が通る。

## 対象外

- トラップを起こした関数のフレーム（`  at Main.half`）に位置が付かないこと。値で終わる入口でも同じで、その位置は `E2005` の見出しに出ます。
- 文書の変更。直した後の動きは、`docs/language`・`docs/architecture` に書かれているとおりです。
