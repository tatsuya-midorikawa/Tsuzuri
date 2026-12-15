# PM24: リテラル・整数・`bool` を出力する `IO.puts` などの呼び出しを、コンパイル時の UTF-8 で `tsuzuri_io_write` へ直接下降する（PM17 の設計項目 2。旧名 `IO.writeln`）

| 項目 | 内容 |
| --- | --- |
| ID | PM24 |
| 分類 | 成果物サイズ |
| 優先度 | P2（hello の `__text` と WebAssembly のモジュールが縮む。native のファイルは既に C と同じページ数で、ほぼ変わらない） |
| 規模 | M（変更前の 2 点の計測と、差があるときの bisect を含む） |
| 依存 | [PW01](PW01-wave1-approval-free-p0-measures.md), [PM17](PM17-elide-unused-blocking-hooks-and-const-writeln-binary-size.md) |
| 後続 | [PM26](../PM26-wasm-write-only-module-allocator-exports.md), [PW02](../PW02-wave2-runtime-and-formatter-measures.md) |
| 関連 | [PM15](PM15-default-compact-strings-and-small-allocator-on-native-exe.md), [PB43](PB43-embedded-ir-runtime-reachability-pruning-and-auto-thinlto-release.md) |
| 親 | [PW02](../PW02-wave2-runtime-and-formatter-measures.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に、独立したレビュアーのレビューと、それに基づく修正を受けた |
| 承認 | 不要（`tsuzuri_io_write` を経由するのでバイト・flush・エラー種別が同一。既定の生成 IR が変わるので判断を記録する） |
| 改善する劣位 | `examples/hello`（`do! IO.puts (answer())`）の native `-O3` の `__text` が 9,552 B ある（C の `printf("%d\n", 5050)` 版は 48 B。ただし C の書式化と stdio は libSystem 側にあるので同じ仕事ではない）。整数 1 つを書くだけで、文字列の生成・結合・UTF-8 変換と小サイズアロケータをリンクしている。wasm32 `-O3` のモジュールも 8,146 B（CODE 7,663 B）ある |
| 手本にする既存実装 | std の関数の呼び出しを認識して直接下降する `std_array_fold_target`（`src/llvm/emitter_expr.rs:5131-5151`）と、その呼び出し元（`src/llvm/emitter_expr.rs:4501-4512`）。パイプラインを同じ呼び出しとして下降する箇所（`src/llvm/emitter_expr.rs:2235-2238`）。整数の数字列は `integer_text`（`src/llvm/emitter_builtins.rs:1001-1023`）。バイト列の定数は `byte_string_constant`（`src/llvm/emitter_expr.rs:1728-1738`）。`tsuzuri_io_write` の宣言は `io_builtin`（`src/llvm_io.rs:39-58`） |
| 主な影響ファイル | `src/llvm_io.rs`, `src/llvm/emitter_expr.rs`, `src/llvm/emitter_builtins.rs`, `tests/io.mjs`, `tests/size.mjs`, `tests/trap_locations.rs`, `docs/architecture/02-build-cache-and-platform.md` |
| 計測対象 | `benchmarks/size.mjs`（`node benchmarks/metrics.mjs size`。`examples/hello`・`examples/io` の native の `executable_bytes`・`text_bytes` と wasm32 の `wasm_bytes`・`wasm_code_bytes`）、`size -m`・`nm -n -m`、WebAssembly のエクスポートと関数の数 |

## 実装者向け早見

- 範囲: IO を直接実行する本体（`def main :: … -> i32` の本体など）の `do!`・`let!` は、`IO.run (IO.puts x)` の形になる（`src/computation.rs:634-645`・`:1738-1760`）。この形と、パイプラインの形 `IO.run (x |> IO.puts)` で、出力関数（`IO.puts`・`IO.print`・`IO.eputs`・`IO.eprint` と `try_` 版）の引数が (a) 文字列リテラル、(b) 整数型か `bool`（変数や呼び出しの結果を含む）のとき、`tsuzuri_io_write` を 1 回呼ぶ IR に直接下降する。それ以外は今の経路のまま。トップレベルのコードの最初の `do!`・`let!` は、ビルダーを決めるために隠れた局所変数を経るので対象外である（D1）。
- 題名の `IO.writeln` は E17 の名前で、KS06 で `IO.puts` に改名された（今は `E1040` の `renamed_io_function`）。PM17 の設計項目 2 との対応のために題名に残した。
- Wave: Wave 2（親 PW02）の子チケット。Wave 2 は 1 つのバッチトレインの PR（AGENTS.md の G70）にまとめ、子チケットごとに 1 つの自己完結したコミットを置き、最後に PW02 の締めくくりのコミットを置く。Wave 2 の子チケットは Wave 1 の親 PW01 に依存するので、`node scripts/repo-kb.mjs train` は PW01 の完了後にこのチケットを選ぶ。`src/llvm/emitter_builtins.rs` と `tests/size.mjs` を PM25 と、`docs/architecture/02-build-cache-and-platform.md` を PB47 と共有するので、`repo-kb train` はこれらと同じレーンに入れる（順に実装する。Wave 2 は 1 つのレーンになる見込み）。
- 最初に読む: ① `std/IO.tc:102-185`（`try_output` と出力関数） ② `src/llvm_io.rs:39-58` ③ `src/llvm/emitter_expr.rs:4444-4512`・`:5131-5151`・`:2235-2238` ④ `src/llvm/emitter_builtins.rs:1001-1023` ⑤ `src/runtime/io.c:195-229`（`tsuzuri_io_write`） ⑥ `src/computation.rs:2435-2500`（トップレベルの最初の文） ⑦ `tests/io.mjs:24-55`・`:495-560`。
- 効果は `__text` と WebAssembly に出る。native のファイルは `__TEXT` 1 ページ＋ `__DATA_CONST` 1 ページ＋ `__LINKEDIT` で、すでに C と同じページ数である。

## 目的

リテラルと整数・`bool` だけを出力するプログラムから、文字列の生成・結合・UTF-8 変換と小サイズアロケータのリンクをなくし、native の `__text` と wasm32 のモジュールを小さくする。出力のバイト列、呼び出しごとの flush、エラー種別、トラップとその報告は変えない。

## 着手条件と停止条件

### 着手条件

- PW01 が `done` で、Wave 1 の after（`target/perf/PW01-after`）が記録されていること。
- 変更前の計測を `target/perf/PM24-before` に保存していること（実装手順 1）。
- PM17 の完了時と HEAD の hello の `__text` の 2 点の計測（実装手順 2）を記録していること。PM17 の後の退行が見つかった場合は、その修正を別の不具合チケットに分け、このチケットは今の値を基準に進める（D7）。

### 停止条件

- **S1**: 直接の経路の出力のバイト列が、今の経路と 1 バイトでも異なる場合（native・WASM、`-O0`・`-O3`、高速バックエンドと LLVM）。
- **S2**: 失敗時のエラー種別（`WriteFailed`・`Unavailable`・`InvalidEncoding`）、トラップとその報告の 1 行（種別と位置）、終了状態、`run --json` の `E2005` が変わる場合。
- **S3**: 直接の経路にしても `Utf8String.of_str`・`tz_small_*` がリンクされ続け、`__text` が減らない場合。原因を記録して判断を仰ぐ（`_perfs/README.md` の運用ルール）。

## 現状と計測

起票時の調査（2026-12-14、HEAD `81f331fe`）。リリースビルド `tsuzuri 2026.12.14+stable.1`、Apple clang 21、Apple の `ld`、`-O3 --cpu generic --no-kg`。サイズはバイト単位で再現した【実測】。時間は測っていない。

### hello の内訳【実測】

`examples/hello/Main.tz` は `export def answer :: i64 = sum 100 0` と `do! IO.puts (answer())` である。native `-O3` は 34,776 B（`__TEXT` 16,384 ＋ `__DATA_CONST` 16,384 ＋ `__LINKEDIT` 2,008）で、`__text` 9,552 B の内訳は次のとおり（`nm -n -m` の番地の差）。

| 要素 | 大きさ |
| --- | ---: |
| `Utf8String.of_str` | 3,628 B |
| `tz.utf8string.from_string.bulk` | 1,412 B |
| `heap-small`（`tz_small_*`） | 1,016 B |
| ラムダ（`$lambda.2.3`） | 856 B |
| `_main` | 704 B |
| i64 の `Display.display` | 692 B |
| `tz.string.concat_into` | 512 B |
| `tsuzuri_io_write` | 328 B |
| OUTLINED | 280 B |
| `_tz_answer`（`sum 100 0` は畳み込み済み） | 8 B |

- `--allocator system` では `__text` 6,420 B、ファイル 34,104 B。小サイズアロケータが約 3.1 KB、UTF-8 変換が約 4.6 KB を占める。
- `do! IO.puts "5050"` は `__text` 9,988 B（`Utf8String.of_str` 3,628 B、`tz.string.new` 796 B ほか）。`do! IO.puts 5050` は 9,536 B。リテラルも定数の整数も、今は一般の経路を通る。
- `def main :: own unit -> i32 = \() -> 7`（確保なし）は、ファイル 16,840 B、`__text` 8 B で、`tz_small_*` も `__DATA_CONST` もない。確保がなくなれば `heap-small` は自動で消える（PB43 の到達可能性の剪定とリンカーの dead strip）。
- C の hello は 33,432 B（16,384 ＋ 16,384 ＋ `__LINKEDIT` 664）。Tsuzuri との差は `__LINKEDIT` だけである。
- wasm32 `-O3` は 8,146 B（CODE 7,663 B、関数 19 個、最大 2,950 B）。import は `tsuzuri_io.write`、export は `memory`・`tz_answer`・`tsuzuri_main`・`tsuzuri_alloc`・`tsuzuri_free`。`do! IO.puts 5050` だけのモジュールは 8,092 B で、やはり `tsuzuri_alloc`・`tsuzuri_free` を export する。`main = 7` は 61 B。

### 今の経路

hello の `-O0` の IR（`--emit llvm`）では、1 回の `IO.puts` が次のように下降する。

1. `main` が `IO.puts.$mono` を呼んで `IO` の値を作り、`IO.run.$mono` で実行する。
2. `IO.puts` は `map Result.get (try_puts value)`（`std/IO.tc:167`）で、`try_output 1i32 true value`（`std/IO.tc:102-111`）の結果を包む。`try_output` と `map` は、それぞれ環境をヒープに確保したクロージャを作る。
3. 実行時の本体は、`Display.display`（40 B のスタックに数字を書いてから `tz.string.from_ascii` でヒープの文字列を作る）、`String.is_well_formed`、`text + "\n"`（`tz.string.concat_into`）、`Utf8String.of_str`（UTF-8 のヒープの複写）、`IO.__write`（`tsuzuri_io_write`）の順に呼び、状態を `0 → Ok`・`2 → Error Unavailable`・それ以外 `→ Error WriteFailed` に写して、確保したものを解放する。
4. `Result.get` が `Error` で `unreachable ()`（`std/Result.tc:43-46`）を呼び、トラップする。

`tsuzuri_io_write`（`src/runtime/io.c:195-229`）は、宛先の検査、Windows の `_setmode`、長さ 0 で宛先がないときの 2、`fwrite` のループと `ferror`、呼び出しごとの `fflush`、状態 0・1・2 を持つ。直接の経路もこれを呼ぶので、出力の意味は変わらない。

起票後の確認（2026-12-15、同じコンパイラ）:

- **トップレベルの最初の文**: トップレベルのコードでは、最初の `do!`・`let!` の値を、ビルダーを決めるために先に検査して隠れた局所変数（`$implicit.source`）に束縛し、`IO.run` にはその局所変数を渡す（`src/computation.rs:2435-2500`。W31）。`do! IO.puts 5`・`do! IO.puts 7`・`0` の 3 行の `-O0` の IR では、1 文目は `IO.puts.$mono.1(i32 5)` の結果を `alloca` に置いてから読み直して `IO.run.$mono.2` に渡し、2 文目は `IO.puts.$mono.1(i32 7)` の結果をそのまま `IO.run.$mono.2` に渡す。
- **トラップの報告**: `--trap-info` は、std の関数の中のトラップを、呼び出し元の利用者の位置に継承する（`src/llvm_traps.rs:12-26`）。hello を `--trap-info` でビルドし、標準出力を閉じて（`sh -c 'exec "$1" >&-'`）実行すると、`-O0`・`-O3` とも `trap: non-exhaustive match at …/Main.tz:11:9`（`do! IO.puts (answer())` の行）を出して状態 133 で終わる。種別は `builtin.unreachable` から `TrapKind::MatchFailure`（`src/llvm_traps.rs:176-177`）。emitter は呼び出しの命令に `self.current_span` の `!tz.site` を付ける（`src/llvm/emitter_expr.rs:509-513`）。

### 履歴と、確かめていないこと

- PM17 の起票時の値（`__text` 3,020 B、ファイル 50,648 B）は、PM15 で既定が compact 文字列と小サイズアロケータに変わる前の構成のものである。PM15 が記録した +832 B はファイル全体の増分（50,648 → 51,480 B）で、`__text` の増分は 16 KiB の 1 ページに収まったのでファイルに現れなかった。
- `--allocator system` で 6,420 B なので、9,552 B の大部分は PM15 の設計による増分と考えられる。ただし PM17 の完了時（`c157eb31`、2026-12-13）の `__text` は記録がなく、PM17 の後の退行でないことは確かめていない。`c157eb31..81f331fe` は 38 コミットで、KS06（`5da4e9d6`）が `IO.writeln` を `IO.puts` に改名し、hello のソースも変えた。性能のチケットでは PM20（`48f48b65`）、PR39（`57ad9bea`）、PB44（`7ebec3c1`）、PR46（`acccffbc`）、PR44（`ecfb14f9`）が間にある。

### 期待効果【推定】

| 指標 | 今 | 見込み |
| --- | ---: | --- |
| hello native `-O3` の `__text` | 9,552 B | 約 0.5〜1.0 KB（`main`、数字列のルーチン、`tsuzuri_io_write` 328 B） |
| hello native `-O3` のファイル | 34,776 B | 約 33.9〜34.3 KB（`__LINKEDIT` だけが縮む。Apple ld の構成。VSIX の同梱ツールチェーンでは [GA16](../../_features/_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) の `__DATA` のページが加わる） |
| hello wasm32 `-O3` | 8,146 B（CODE 7,663 B） | モジュール約 1.5〜2.5 KB（CODE 約 1〜2 KB。残りの多くは、`tsuzuri_alloc` のエクスポートが生かすヒープ。PM26 で約 150〜250 B） |
| hello native `-O0` | 70,360 B（`__TEXT` 2 ページ） | 【未計測】 |
| deflate・regex・dijkstra | ― | 0（動的な文字列を出力する。たとえば deflate の `benchmarks/algorithm/deflate/tsuzuri/Main.tz:144` の `$"…"`） |

### 採らない見込みと理由

- `__text` を約 64 B（149 分の 1）にする見込みは採らない。`tsuzuri_io_write` だけで 328 B あり、宛先の検査・`fwrite` のループ・`ferror`・呼び出しごとの `fflush`・エラー種別を保つ必要がある。
- 確保のない IR で `heap-small` を剪定する作業は要らない。上の `main = 7` のとおり、確保がなくなれば自動で消える。
- WASM を約 140 B にする見込みは、このチケットだけでは届かない。アロケータのエクスポートを外す PM26（要承認）が前提になる。
- 対象を「全バイトが 0x7F 以下と確定した式」に限る制限は採らない。コンパイラはリテラルの Unicode のテキストを持つので、どのリテラルも正確な UTF-8 にできる。整数と `bool` の `Display` は構造上 ASCII である。

## 変えてはいけない意味

- 出力のバイト列（UTF-8、`puts`・`eputs` の末尾の LF、途中の NUL）と、1 回の出力関数の呼び出しが 1 回の `tsuzuri_io_write`（＝ 1 回の `fflush`）になること（`docs/language/02-io-trap-debug-test.md:16-21`・`:42`）。
- エラー種別: 状態 0 は `Ok`、2 は `Unavailable`、それ以外は `WriteFailed`。孤立サロゲートを含むリテラルは `InvalidEncoding`。`try_` のない関数は、`try_` 版が `Error` を返すところでトラップする。トラップの前に書いた出力は残る（`tests/io.mjs:501-535`）。
- トラップの報告の 1 行（`--trap-info` の種別と位置。今は `non-exhaustive match` と利用者の呼び出しの位置）と終了状態。
- 評価の順序: 引数はアクションを作るときに評価され、整数の文字列化はアクションの実行時に行う（`docs/language/02-io-trap-debug-test.md:18`）。直接実行の形では作ってすぐ実行するので、順序は同じである。
- 長さ 0 の出力も `tsuzuri_io_write` を呼ぶ（宛先がないことを `Unavailable` で返す。`src/runtime/io.c:196-200`、`tests/io.mjs:440-445`）。
- 生成 IR の決定性と、宣言の重複のなさ。
- 同じ意味の形が別の性能の経路を選ばないこと（AGENTS.md）: 呼び出しの形とパイプラインの形は同じ経路を通る。

## 仕様

### 前提とする他チケットのインターフェース

- PM17: 単一スレッドの実行ファイルの `__DATA` の除去（hello のファイルが C と同じページ数であること）。
- PB43: 埋め込みランタイムの到達可能性の剪定（使われなくなった UTF 変換と `heap-small` が自動で外れる）。
- PW01: Wave 1 の after の基準値。

### 後続に提供するインターフェース

- PM26: `-O1` 以上の書き出しだけのモジュールでは、剪定（PB43）の後の IR とリンクの結果で、出力の経路が文字列の変換とヒープを参照しない。ヒープに届くのは `tsuzuri_alloc`・`tsuzuri_free` の定義とエクスポートからだけになる（PM26 はエクスポートを外す。IR の weak の定義は残り、エクスポートしなければ `wasm-ld` が外す）。`--emit llvm` と `-O0` の IR には、型付きの木で到達する単相化の定義（`IO.puts.$mono` など）が、呼ばれないまま残る。
- 直接の下降の入口 `try_emit_direct_output`（仮称）。今後、変数束縛経由のアクション・`let! … and! …`・明示的な `IO.bind`/`IO.map`・トップレベルの最初の文へ広げるときの足場になる（なお `IO { … }` 内の `do!`・`let!`・`return!`・`match!` は B12 の `io_direct_thunk` により既に `IO.run` へ展開されるため直接経路を通る）。

## 設計

### 対象の形

- 呼び出し: `IO.run` の引数が `TypedExprKind::Call(IO.<出力関数>, [x])` か、パイプラインの `TypedExprKind::Binary(BinaryOp::Pipe, x, IO.<出力関数>)` のとき（`do! (x |> IO.puts)`・`let! r = x |> IO.try_puts`。emitter は `src/llvm/emitter_expr.rs:2235-2238` でパイプラインを同じ呼び出しとして下降する）。`IO.run` は std の `IO` の非公開の関数 `run`（`std/IO.tc:32`）で、直接実行の本体の `do!`・`let!` が作る（`src/computation.rs:634-645` の `io_direct_run`、`:1738-1760` の `direct_block`）。
- トップレベルのコードの最初の `do!`・`let!` は、`IO.run` に隠れた局所変数を渡す形になる（現状と計測）。この形は対象外とし（D1）、2 つ目以降の文だけを直接の経路にする。
- 出力関数: `print`・`puts`・`eprint`・`eputs` と `try_print`・`try_puts`・`try_eprint`・`try_eputs`（`std/IO.tc:122-185`）。宛先は `print`・`puts` が 1、`eprint`・`eputs` が 2。LF を付けるのは `puts`・`eputs`・`try_puts`・`try_eputs`。
- 認識: `std_array_fold_target` と同じく、呼び出し先の関数の `origin` が std、`module` が `IO`、名前の `.$mono.` より前が対象の名前であることで判定する（`src/llvm_escape.rs:17-32` の `is_std_array_fold` と同じ形）。
- 引数:

  | 引数 | 条件 | 下降 |
  | --- | --- | --- |
  | 文字列リテラル（`TypedExprKind::String`、`src/check.rs:3968`） | `StringLiteral::Utf8` はそのまま。`Utf16` は `String::from_utf16` が成功するときだけ（`src/syntax.rs:228-231`） | UTF-8 のバイト列に LF を足した定数（`byte_string_constant`）を作り、`tsuzuri_io_write(宛先, @tz.literal.N, n)` を 1 回呼ぶ |
  | 整数型（`Type::Integer`、8〜128 bit、符号あり・なし） | なし（変数や呼び出しの結果も含む） | 形ごとに 1 つの内部関数（`@tz.io.write_integer.<bits><s\|u>`、LF の有無で 2 つ）を出す。41 B のスタックの末尾に LF を置き、`integer_text` と同じく `@tz.integer.format`・`format128` で数字を書き、`tsuzuri_io_write` を 1 回呼ぶ |
  | `bool` | なし（変数や呼び出しの結果も含む） | `"true"`・`"false"`（LF 付きと LF なし）の定数を `select` で選び、`tsuzuri_io_write` を 1 回呼ぶ |

- それ以外（文字列の変数とリテラル以外の文字列の式、補間、浮動小数、`char`、利用者の `Display`、孤立サロゲートを含むリテラル、直接実行でない形）は `None` を返して、今の経路に任せる。整数・`bool` は、変数や呼び出しの結果でも直接の経路を通る。

### 結果とトラップ

- `try_` 版: 状態から `Result<unit, IO.Error>` を、`try_output` と同じ写像（0 → `Ok`、2 → `Error Unavailable`、それ以外 → `Error WriteFailed`）で作る。union の型と case の番号は、手で書かず、型検査の結果（`self.ty`、`IO.Error` の case）から取る。
- `try_` のない関数: 同じ `Result` を作り、`IO.puts` などの単相化が参照する `Result.get` のインスタンス（`std/Result.tc:43-46`）を呼ぶ（D4）。emitter は呼び出しに `self.current_span` を付ける（`src/llvm/emitter_expr.rs:509-513`）ので、`IO.run` の下降の中で呼べば、`--trap-info` の報告（種別 `non-exhaustive match` と利用者の位置）は今と同じになる。インスタンスを引けない場合は、種別を `MatchFailure` にしたトラップを同じ位置で出す。どちらの場合も、報告の 1 行と終了状態が一般の経路と同じであることをテストで確かめる。

### 置き場所

- 認識と下降の本体は `src/llvm_io.rs` に置き（`impl FunctionEmitter`）、`src/llvm/emitter_expr.rs` の `call`（`:4444`）に、`std_array_fold_target` の前で呼ぶ 1 か所のフックを足す。パイプラインは `:2237` でこの `call` を通るので、同じフックで扱える。
- `tsuzuri_io_write` の宣言は、`io_builtin` と同じ文字列（WebAssembly では `"wasm-import-module"="tsuzuri_io" "wasm-import-name"="write"` を含む。`src/llvm_io.rs:46-52`）で `self.intrinsics` に入れ、重複させない。文字列を 1 文字も変えない理由: `intrinsics` は文字列の集合で重複を除くことと、`--wasm-host wasi` の書き換え（`with_wasi_host_in_place`、`src/llvm.rs:821-830`）がこの文字列の完全一致で import の属性を外し、`os-wasi.c` が関数を定義するためである。文字列が違うと、宣言が 2 つになるか、WASI のモジュールに満たせない `tsuzuri_io.write` の import が残る。
- 定数の名前は `define_numbered`（`src/llvm.rs:5886`）の連番で、出す順序は生成の順序に従うので決定的である（並列の emit では `deferred` の番号付けが同じ順序を保つ。PB10）。
- 内部関数（`@tz.io.write_integer.*`）の定義は、並列の emit（関数が 64 個以上。`MIN_PARALLEL_EMIT_FUNCTIONS`、`src/llvm.rs:5288`。worker ごとの `deferred`、`:5831-5894`）でも 1 回だけ、決まった順序で出る仕組みを通す。既定案は、本文を呼び出し側によらない固定の文字列にして `self.intrinsics` に入れること（worker ごとの集合を `src/llvm.rs:5708` で併合し、`:3967` で文字列の順に 1 回だけ出す）。`Globals` などに新しい集合を足す場合は、`src/llvm.rs` を主な影響ファイルに足す。

### 採らない案

- std の `try_output` を型ごとに特殊化する: 整数は扱えるが、単相化した関数の中では引数が実行時の `%tz.string` になり、リテラルであることが失われる。リテラルの UTF 変換を外せない（D2）。
- 全バイトが 0x7F 以下の文字列だけを対象にする: 不要な制限である（設計の表のとおり、どのリテラルも UTF-8 にできる）。
- トップレベルの最初の文の隠れた局所変数を認識する: emitter が、直前の `let`（`IO.puts.$mono` の呼び出しと局所変数への格納）と、`IO.run` の後のその局所変数の解放を省く必要があり、評価と解放の順序の扱いが広がる。このチケットの後に、この形だけが一般の経路に残るプログラムを測ってから判断する（D1）。

### 効果が出る条件と、残る懸念

- プログラムの出力がすべて直接の経路を通るときだけ、UTF 変換と `heap-small` がリンクされなくなる。動的な文字列を 1 つでも出力すれば、`__text` の削減はその分だけ小さくなる（出力は正しい）。
- 変数束縛経由の遅延アクション（`let a = IO.puts x; do! a`）、`let! … and! …`、明示的な `IO.bind`/`IO.map` 合成は対象外で一般経路を通る（D1）。一方、`IO { … }` 内の `do!`・`let!`・`return!`・`match!` は B12 の `io_direct_thunk` が `IO.thunk` の遅延クロージャ内部で `IO.run` に展開するため、サンク実行時に直接経路を通る。
- トップレベルのコードでは、最初の `do!`・`let!` が今の経路を通る。最初の文が出力なら、UTF 変換と `heap-small` はリンクされたままになる。`def main` の本体（hello）には当たらない。

## 実装手順

1. **変更**: なし。**内容**: 変更前の計測を保存する。**確認**: `node benchmarks/metrics.mjs size target/release/tsuzuri --out target/perf/PM24-before`（既定の対象に hello・io を含む）。hello の `nm -n -m` と wasm32 のエクスポートの一覧も `target/perf/PM24-before/` に保存する。
2. **変更**: なし。**内容**: PM17 の完了時（`c157eb31`）と HEAD で、同じ意味の hello の `__text` を比べる。`5da4e9d6`（KS06）より前は `IO.writeln`、後は `IO.puts` を使う（`c157eb31` の hello は、HEAD の hello と `IO.writeln` の 1 か所だけが違う）。コンパイラは永続の作業ツリー（このブランチのものとは別）で `git checkout --detach <コミット>` してビルドする（AGENTS.md）。差が 1 KB 程度を超えて説明できなければ、`git bisect run` で原因のコミットを探す。bisect のスクリプトは、`5da4e9d6` より前なら `IO.writeln`、後なら `IO.puts` の hello を作ってビルドし、`__text` が上限（`c157eb31` の値 ＋ 1,024 B）を超えたら 1 を返す。**確認**: 次のコマンドの結果（2 点の `__text`、`--allocator system` の `__text`、差があれば原因のコミット）を記録する。

   ```sh
   W=<永続の作業ツリーの絶対パス>; S=$PWD/target/scratch/PM24; export S
   mkdir -p $S/old $S/new
   cp examples/hello/Main.tz $S/new/
   git show c157eb31:examples/hello/Main.tz > $S/old/Main.tz
   (cd $W && git checkout --detach c157eb31 && node scripts/slot.mjs -- cargo build --release)
   for a in small system; do
     TSUZURI_CACHE_DIR=$S/cache-old $W/target/release/tsuzuri build $S/old -O3 --cpu generic --no-kg --allocator $a -o $S/hello-c157-$a
     TSUZURI_CACHE_DIR=$S/cache-new target/release/tsuzuri build $S/new -O3 --cpu generic --no-kg --allocator $a -o $S/hello-head-$a
   done
   for f in $S/hello-c157-small $S/hello-head-small $S/hello-c157-system $S/hello-head-system; do
     printf '%s ' $f; size -m $f | awk '/Section __text/ {print $3}'
   done
   ```

   bisect（差があるときだけ。`W` で `git bisect start <悪いコミット> c157eb31` の後に `git bisect run sh $S/bisect.sh <上限>`）:

   ```sh
   cat > $S/bisect.sh <<'EOF'
   limit=$1
   if git merge-base --is-ancestor 5da4e9d6 HEAD; then name=puts; else name=writeln; fi
   mkdir -p "$S/bisect" && sed "s/IO\.puts/IO.$name/" "$S/new/Main.tz" > "$S/bisect/Main.tz"
   node scripts/slot.mjs -- cargo build --release || exit 125
   rm -rf "$S/cache-bisect"
   TSUZURI_CACHE_DIR="$S/cache-bisect" target/release/tsuzuri build "$S/bisect" -O3 --cpu generic --no-kg -o "$S/hello-bisect" || exit 125
   text=$(size -m "$S/hello-bisect" | awk '/Section __text/ {print $3}')
   [ "$text" -le "$limit" ]
   EOF
   ```

3. **変更**: `src/llvm_io.rs`、`src/llvm/emitter_expr.rs`、`src/llvm/emitter_builtins.rs`。**内容**: 設計の認識と下降を足す。`integer_text` は値の名前が固定（`%buffer`・`%end` など）なので、内部関数の本体として使うか、名前を引数にとる形に分ける。**確認**: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`。hello の `--emit llvm` で、`@tz.fn.Main.main` が `IO.puts.$mono`・`IO.run.$mono` を呼ばず、整数の内部関数（`@tz.io.write_integer.64s` など）を呼び、その中で `tsuzuri_io_write` を 1 回呼ぶこと。`--emit llvm` と `-O0` の IR には、型付きの木で到達する単相化の定義（`IO.puts.$mono`・`Utf8String.of_str` など）が、呼ばれないまま残る（`src/llvm.rs:7223-7232`。PB43 の剪定は `-O1` 以上の native の実行ファイルと WebAssembly のモジュールだけ。`src/driver.rs:4744-4753`）。リンクされないことは、`-O3` の実行ファイルの `nm` で確かめる。
4. **変更**: `tests/io.mjs`、`tests/size.mjs`、`tests/trap_locations.rs`。**内容**: テスト計画の直接の経路の節と、CI で走る構造と出力の検査を足す。**確認**: `node tests/io.mjs target/debug/tsuzuri`、`node tests/size.mjs target/debug/tsuzuri`、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen -E 'test(/trap_locations/)'`。
5. **変更**: なし。**内容**: 関係するスイートを通す。**確認**: `node tests/integer_format.mjs`（コンパイラを使わず、`integer.ll` の数字列のルーチンを Python の参照と照合する）、`node tests/compact_strings.mjs target/debug/tsuzuri`、`node tests/size.mjs target/debug/tsuzuri`、`node tests/fast_backend.mjs target/debug/tsuzuri`、`node tests/wasm64.mjs target/debug/tsuzuri`、`node tests/tzroutine.mjs target/debug/tsuzuri`、`node tests/examples.mjs target/debug/tsuzuri`、`node tests/os.mjs target/debug/tsuzuri`（第 18 段で `--wasm-host wasi` のモジュールを Node の WASI で走らせる）、`node scripts/slot.mjs -- target/debug/tsuzuri test --doc std -O0` と `-O3`（std の例の多くは `IO.puts` を使うトップレベルのコードである）、`node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen`。
6. **変更**: `docs/architecture/02-build-cache-and-platform.md`（章の原稿だけ）。**内容**: ドキュメントの節のとおり直す。`node scripts/gen-docs.mjs` の再生成は、PW02 の締めくくりで統合したブランチに 1 回だけ行う（G70）。**確認**: 章の原稿の差分を読む。`node scripts/gen-docs.mjs --check` と `node scripts/check-pr-ready.mjs` は、PW02 の締めくくりの後に統合したブランチで通す。
7. **変更**: なし。**内容**: リリースビルドで変更後を測り、比較の表を完了報告に添える。**確認**: `node scripts/slot.mjs -- cargo build --release`、`node benchmarks/metrics.mjs size target/release/tsuzuri --out target/perf/PM24-after`、`node benchmarks/metrics.mjs report target/perf/PM24-after --baseline target/perf/PM24-before`。

## テスト計画

- `tests/io.mjs` に、直接実行の本体の節を足す。本体は `def main :: unit -> i32` と、2 つ以上の `do!` を持ち式で終わるトップレベルのコード（最初の文は一般の経路、2 つ目以降は直接の経路になる）。native と WebAssembly、`-O0`・`-O3`、`-O0` は既定の高速バックエンドと `--backend llvm` の両方で確かめる（AGENTS.md: 数値の意味と共通の下降の変更）。
  - リテラル: ASCII、非 ASCII（`"こんにちは"`、4 バイトの文字）、途中の `\0`、空の `""`（`print` で長さ 0）、`"\uD800"`（孤立サロゲート。今の経路に残り、`IO.puts` はトラップ、`IO.try_puts` は `Error InvalidEncoding`）。
  - 整数: `i8` の −128、`u8` の 255、`i64` の最小・最大、`u64` の最大、`i128` の最小・最大、`u128` の最大、0、負数。整数を束縛した変数と、整数を返す関数の呼び出しの結果。`bool` の両方。
  - 関数: `print`・`puts`・`eprint`・`eputs` と `try_` 版（`try_` は結果の `Result` を `match` して出力する）。パイプラインの形（`do! (x |> IO.puts)`・`let! r = x |> IO.try_puts`）も、呼び出しの形と同じ IR と出力になること（AGENTS.md: 同じ意味の形が別の性能の経路を選ばない）。
  - 一般の経路との一致: 同じ出力を一般の経路で行う形（`let action = IO.puts x` のように `IO` の値を変数へ束縛してから `do! action`／`let! r = action` で実行する形。`--emit llvm` に `@tz.io.write_integer.` が含まれず `@tz.fn.IO.puts`・`@tz.fn.IO.run` を呼ぶことも検証）と、標準出力・標準エラーのバイト列が一致すること。
  - 失敗: 閉じた標準出力（`stdio` に読み取り専用のファイル、`sh -c 'exec "$1" >&-'`）で、終了状態・標準エラーが一般の経路と同じこと。`--trap-info` でビルドしたときの報告の 1 行（`trap: non-exhaustive match at …:行:列`）が、一般の経路と同じ文字列であること（hello は今 `Main.tz:11:9`、状態 133）。WebAssembly のホストの `writeFailure`・`writeUnavailable`（`tests/io.mjs:24-55`）で、`try_` 版の結果とトラップ（`WebAssembly.RuntimeError`）が同じこと。`tsuzuri run --json` の `E2005` が同じこと。
  - WASI: `--wasm-host wasi` の wasm32 のビルド（`-O0`・`-O3`）で、モジュールの import に `tsuzuri_io` がないこと（`WebAssembly.Module.imports`）と、`tests/os-wasi-host.mjs` で実行した標準出力が一般の経路と同じこと。
  - 構造: 直接の経路だけのプログラムの native の `nm` に `Utf8String.of_str`・`tz.utf8string.from_string.bulk`・`tz.string.concat_into`・`tz_small_` がないこと。wasm32 のモジュールが、同じ出力を上の一般の経路の形で行うモジュールより小さいこと（大小の関係だけで、閾値は置かない）。
  - 決定性: 同じソースの `--emit llvm` を 2 回出して一致し、`declare i32 @tsuzuri_io_write` が 1 つだけであること。直接の経路の出力を持つ関数を 64 個以上（`src/llvm.rs:5288`）持つプログラムを、`TSUZURI_THREADS=1` と `8` で `--emit llvm` して一致し、`declare i32 @tsuzuri_io_write` と各 `@tz.io.write_integer.*` の定義が 1 つずつであること。
- CI での検査: `tests/io.mjs` は `targets.yml` の `strings-tools` の組で、`tests/compact_strings_modes.mjs` の `quick` から走る（darwin-arm64・linux-x64・linux-arm64。`ci.yml` と `windows.yml` にはない）。`tests/size.mjs` は `targets.yml` と `windows.yml` で走る。`targets.yml` は PR では `ci:targets` か `ci:full` のラベルがあるときだけ走り、Wave 2 の PR には PW02 の設計どおり `ci:full` を付ける（PB47 などが `windows.yml` も要る）ので、この 2 つのスイートは Wave 2 の PR の CI で走る。ラベルのない後の PR でも退行を捉えるため、次の検査を `ci.yml` の `rust` のスライスで毎回走る Rust の統合テスト `tests/trap_locations.rs`（`suite_codegen`。native の実行ファイルを作って実行する前例がある、`:302-381`）にも置く。
  - 呼び出しの形とパイプラインの形の IR が、どちらも整数の内部関数を通って `tsuzuri_io_write` を呼び、`declare i32 @tsuzuri_io_write` が 1 つだけであること。
  - native の `-O0`・`-O3` で、整数の境界値（`i128` の最小、`u128` の最大、`i64` の最小。LF の有無）と `print ""` の出力のバイト列。
  - 閉じた標準出力での終了状態と、`--trap-info` の報告の 1 行（Unix だけ）。
- 既存のスイート: `tests/integer_format.mjs`（直接の経路が再利用する `@tz.integer.format`・`format128` の照合）、`tests/compact_strings.mjs`、`tests/size.mjs`、`tests/fast_backend.mjs`、`tests/wasm64.mjs`、`tests/tzroutine.mjs`（PM13 のスタックの解析は `@tsuzuri_io_write` の上限を知っている。`src/llvm_tzroutine_stack.rs:466`）、`tests/examples.mjs`、`tests/os.mjs`（WASI の段。`ci.yml` で走る）。std の例（`tsuzuri test --doc std`）は `targets.yml` の Documentation examples の段で native の `-O0`・`-O3` で走る。
- T2 の全体（AGENTS.md）。`src/runtime/` は変えない。

## ドキュメント

- `docs/architecture/02-build-cache-and-platform.md:373-384`（標準入出力）に、直接実行の形のリテラル・整数・`bool` の出力を `tsuzuri_io_write` の 1 回の呼び出しへ下降することと、その条件（パイプラインの形を含む）、一般の経路に残る形（トップレベルの最初の文を含む）を足す。章の原稿だけを直し、`docs/architecture.md` の再生成は PW02 の締めくくりで統合したブランチに 1 回だけ行う（G70）。
- `docs/language/02-io-trap-debug-test.md` の記述（出力のバイト列、呼び出しごとの flush、評価の時点、エラー種別）は変わらないので直さない。
- `docs/benchmarks.md` の hello のサイズは共有のホットスポットなので、PW02 の締めくくりのコミットで更新する（Apple ld の構成の値であることを書く）。
- 利用者に見える挙動は変わらないので、Tsuzuri-Reference は更新しない。PR の説明にそう書く。

## 受け入れ条件

- [x] 実装手順 2 の 2 点の計測（と、差があれば原因のコミット）を記録していること。
- [x] 直接実行の形（呼び出しの形とパイプラインの形）の対象の呼び出しが `tsuzuri_io_write` を 1 回呼ぶ IR になり、出力のバイト列・flush・エラー種別・トラップとその報告の 1 行・終了状態が一般の経路と同じであること（native と WebAssembly、`-O0`・`-O3`、高速バックエンドと LLVM、`--wasm-host wasi`）。
- [x] hello の native `-O3` に `Utf8String.of_str`・`tz.utf8string.from_string.bulk`・`tz.string.concat_into`・`tz_small_*` がリンクされないこと（`nm`）。
- [x] hello の native の `__text` とファイル、wasm32 のモジュールと CODE の大きさを、before／after の表（`node benchmarks/metrics.mjs report target/perf/PM24-after --baseline target/perf/PM24-before`）に記録していること（見込みは約 0.5〜1.0 KB と約 1.5〜2.5 KB。閾値にはしない）。
- [x] 生成 IR が決定的で（64 個以上の関数の並列の emit を含む）、宣言と内部関数の定義が重複しないこと。
- [x] `tests/trap_locations.rs` の新しい検査が `ci.yml` で、`tests/io.mjs`・`tests/size.mjs` の新しい節が `ci:full` の `targets.yml` で通ること。
- [x] T2 が通ること。

## 落とし穴

- **トラップの報告**: 今の `--trap-info` は、std の関数の中のトラップを、呼び出し元の利用者の位置に継承する（`src/llvm_traps.rs:12-26`）。hello の標準出力を閉じると `trap: non-exhaustive match at …/Main.tz:11:9` になる（種別は `builtin.unreachable` から `TrapKind::MatchFailure`、`:176-177`）。`IO.run` の下降の中で `Result.get` のインスタンスを呼べば、報告は同じになる（D4）。独自に `llvm.trap` を出すなら、種別を `MatchFailure` にする。トラップの番号の採番は変わることがあるので、番号ではなく種別と位置を比べる。
- **長さ 0 の出力**: 空のリテラルの `print` でも `tsuzuri_io_write` を呼ぶ。呼ばないと、閉じた標準出力で `Unavailable` を返さなくなる（`tests/io.mjs:440-445`）。
- **LF と 1 回の書き込み**: LF を別の呼び出しで書くと、行の間に flush が入り、失敗時に途中の出力が残る位置も変わる。LF は同じ定数・同じバッファに入れる。
- **リテラルの表現**: 文字列リテラルは多くが `StringLiteral::Utf16` で持たれる（compact 文字列の下降は Latin-1 に収まる UTF-16 を別に扱う。`src/llvm_strings.rs:770-787`）。UTF-8 へは `String::from_utf16` で変換し、失敗したら今の経路に残す。
- **整数の幅**: 64 bit 未満の型は符号の有無に応じて `sext`・`zext` してから `@tz.integer.format` を呼ぶ（`integer_text` と同じ）。`i64` の最小値、`u64`、128 bit は既存のルーチンに任せ、独自の数字列の処理を書かない。
- **宣言の文字列**: `tsuzuri_io_write` の宣言を `io_builtin` と 1 文字でも違えると、宣言が 2 つになるか、`--wasm-host wasi` のモジュールに `tsuzuri_io.write` の import が残る（設計の置き場所）。
- **環境の確保**: 直接実行の形ではアクションもクロージャも作らない。作ってしまうと、環境の確保のために `heap-small` が残る。
- **IR に残る定義**: `--emit llvm` と `-O0` の IR には、`IO.puts.$mono` などの定義が呼ばれないまま残る（実装手順 3）。到達可能性を変えてこれを消そうとすると、D4 が使う `Result.get` のインスタンスも消える。
- **効果の条件**: 一般の経路の出力が 1 つでも残れば、UTF 変換はリンクされたままになる。`__text` が減らないときは、残っている出力の形を IR で確かめる（トップレベルの最初の文を含む）。

## 対象外

- 変数束縛経由の遅延アクション（`let a = IO.puts x; do! a`）、`let! … and! …`、`IO.bind`/`IO.map` の明示的合成（なお `IO { … }` 内の `do!`・`let!`・`return!`・`match!` は B12 の `io_direct_thunk` により `IO.thunk` 内の `IO.run` へ展開されるため遅延サンク実行時に直接経路を通る）。リテラルは環境なしのクロージャにできるが、整数は環境の確保が要る。このチケットの後に、その形だけが一般の経路に残るプログラムを測ってから別のチケットにする。
- トップレベルのコードの最初の `do!`・`let!`（隠れた局所変数を経る形。D1）。
- 文字列の変数とリテラル以外の文字列の式、補間（`$"…"`）、浮動小数、`char`（UTF-16 の単位なので孤立サロゲートがありうる）、利用者の `Display`。
- WebAssembly のアロケータのエクスポートの削除（PM26。要承認）。
- deflate・regex・dijkstra のサイズ（動的な文字列を出力するので効果がない）。

## 決定事項

- **D1（既定案）**: 対象は直接実行の形（`IO.run (IO.<出力関数> <引数>)` と、パイプラインの形 `IO.run (<引数> |> IO.<出力関数>)`）だけにする。トップレベルのコードの最初の `do!`・`let!` は、ビルダーを決めるために隠れた局所変数を経る（`src/computation.rs:2435-2500`）ので対象外とする。理由: hello と `main` の本体の `do!` はこの形で、アクションとクロージャを作らずに済むので確保が残らない。組み立てたアクションは、整数のとき環境の確保が残り、効果を確かめられない。隠れた局所変数を認識するには、emitter が束縛と解放を省く必要があり、範囲が広がる。
- **D2（既定案）**: 認識は呼び出し側（emitter）で行う。std の `try_output` の型ごとの特殊化は採らない（リテラルであることが単相化の中で失われる）。
- **D3（既定案）**: リテラルはコンパイル時に正確な UTF-8 にし、LF を同じ定数に含める。孤立サロゲートを含む `Utf16` のリテラルは今の経路に残す。
- **D4（既定案）**: 失敗時のトラップは、今と同じ `Result.get` のインスタンスを、`IO.run` の下降の中で呼んで起こす。インスタンスを引けない場合は、種別 `MatchFailure` のトラップを同じ位置で出す。どちらも、報告の 1 行（種別と位置）と終了状態が一般の経路と同じであることをテストで確かめる（閉じた標準出力と `--trap-info`）。
- **D5（既定案）**: 整数は既存の `@tz.integer.format`・`format128`（`integer_text`）で 41 B のスタックの領域に書き、形ごとの内部関数にまとめる。
- **D6（既定案。承認不要の判断の記録）**: 既定の生成 IR（`IO.puts` などの下降）が変わるが、出力のバイト・flush・エラー種別・トラップとその報告・評価の順序を変えない内部の下降なので、PR13・PR17 の前例に倣い承認不要とする。PB15・PB16 は既定の生成 IR の変更を要承認としたが、どちらも委任で承認済みで、このチケットはそれより範囲が狭い（std の出力関数の特定の形だけ）。
- **D7（既定案）**: 実装手順 2 で PM17 の後の退行が見つかった場合は、別の不具合チケット（`_features` の GA）に分け、このチケットの効果は今の値を基準に測る。

## 実装と検証（2026-12-15）

### 実装の要約

- `src/llvm_io.rs` に `FunctionEmitter::try_emit_direct_output`・`declare_io_write`・`io_output_result_layout`・`find_result_get`・`emit_output_result`・`define_io_write_integer` を追加し、`src/llvm/emitter_expr.rs` の `FunctionEmitter::call`（`std_array_fold_target` の直前）から呼び出した。`src/llvm/emitter_builtins.rs` の既存 `integer_text_in_buffer` をそのまま再利用し、他チケット（PM25）との競合を回避した。
- 対象は `IO.run (IO.<writer> value)` およびパイプライン形式 `IO.run (value |> IO.<writer>)`（`print`・`puts`・`eprint`・`eputs` および `try_` 版）で、引数が (a) 正当な UTF-16／UTF-8 文字列リテラル（孤立サロゲートは一般経路へフォールバック。空の `print ""` も長さ 0 で `tsuzuri_io_write` を呼ぶ）、(b) 整数型（8〜128 bit、符号付き／符号なし。変数・関数呼び出し結果を含む）、(c) `bool` の場合とした（D1–D5）。`IO { … }` 内の `do!`・`let!`・`return!`・`match!` も B12 の `io_direct_thunk` が `IO.thunk` の遅延クロージャ内部で `IO.run` へ展開するためサンク実行時に直接経路を通る一方、`let! … and! …`、変数束縛経由のアクション（`let a = IO.puts x; do! a`）、明示的な `IO.bind`／`IO.map` 合成、およびトップレベル最初の文（`$implicit.source` 経由）は一般経路に残る。`tests/io.mjs` の一般経路オラクル（`generalMainFile`・`wasiGeneralFile`）は変数束縛経由で構成し、`--emit llvm` で `@tz.io.write_integer.` 不在かつ `@tz.fn.IO.run`／`@tz.fn.IO.puts` 呼び出しを検証した。
- `tsuzuri_io_write` の宣言は `io_builtin` と共通の `declare_io_write` 経由で `self.intrinsics` に登録し、宣言の重複排除および `--wasm-host wasi` の属性除去（`with_wasi_host_in_place`）との完全一致を保証した。整数出力ヘルパー `@tz.io.write_integer.<bits><s|u>[.ln]` も固定本文で `self.intrinsics` へ登録するため、64 関数以上の並列 emit（`MIN_PARALLEL_EMIT_FUNCTIONS`）でも単一定義かつ決定的順序になる。
- 非 `try_` 出力関数は、`IO.puts` 等の単相化本体が参照する `Result.get` インスタンスを `IO.run` 下降時の `self.current_span` で呼び出し（取得不可時は `TrapKind::MatchFailure` ガードへフォールバック）、`--trap-info` の 1 行レポートおよび終了ステータスを一般経路と完全一致させた（D4）。
- 承認不要判断（D6）: 既定の生成 IR は変化するが、`tsuzuri_io_write` の呼び出し回数・出力バイト列・flush・エラー種別・トラップレポート・評価順序を一切変更しない std 出力関数の内部下降最適化であるため、PR13・PR17 の前例に従い承認不要と判断した。
- `docs/architecture/02-build-cache-and-platform.md` の標準入出力節を更新した（`docs/architecture.md` の再生成・公開値更新は PW02 統合コミットで一括実行）。ユーザー可視挙動の変更はないため `Tsuzuri-Reference` は更新しない。

### 手順 2: PM17 完了時（`c157eb31`）と HEAD（`df74416d`）の 2 点計測（D7）

同じ意味の `examples/hello`（`c157eb31` は `IO.writeln`、HEAD は `IO.puts`）を `-O3 --cpu generic --no-kg` で計測した。

| コミット | `--allocator small` `__text` | `--allocator system` `__text` |
| --- | ---: | ---: |
| `c157eb31`（PM17 完了時） | 9,552 B | 6,420 B |
| `df74416d`（PM24 着手前 HEAD） | 9,552 B | 6,420 B |
| 差分 | 0 B | 0 B |

PM17 以降の退行は一切存在せず（差分 0 B）、bisect および別不具合チケットの起票は不要であった。

### 変更前／変更後のサイズ計測（`benchmarks/metrics.mjs size`）

- 計測ホスト: `darwin` `arm64`（Apple M1 Max、Apple clang 21.0.0、`rustc 1.98.1`、Node `v20.19.6`）
- ベースライン（`target/perf/PM24-before`、`df74416d`）リリースコンパイラ SHA-256: `7c910d0af1e8f4f898fbae6e2598605fd41021407882fd805bae51d9ef1879c8`（`uptime`: `0:11 up 7 days, 5:44, 2 users, load averages: 17.53 19.02 19.78`）
- 変更後（`target/perf/PM24-after`）リリースコンパイラ SHA-256: `90faafee9311dd5a4041c9e470d0338b8cb5ea6316b8b1fd995720527c75de1c`（`uptime`: `1:25 up 7 days, 6:59, 2 users, load averages: 21.78 57.58 91.78`）

#### `examples/hello`

| variant | target | opt | metric | before | after | 比 |
| --- | --- | --- | --- | ---: | ---: | ---: |
| default | native | O0 | `executable_bytes` | 53,848 B | 34,328 B | 0.637 |
| default | native | O0 | `text_bytes` | 17,476 B | 2,096 B | 0.120 |
| default | native | O3 | `executable_bytes` | 34,776 B | 33,768 B | 0.971 |
| default | native | O3 | `text_bytes` | 9,552 B | 404 B | 0.042 |
| default | native | O3 | `rodata_bytes` | 400 B | 0 B | 0.000 |
| default | native | Os | `executable_bytes` | 34,680 B | 33,800 B | 0.975 |
| default | native | Os | `text_bytes` | 6,680 B | 380 B | 0.057 |
| default | native | Oz | `executable_bytes` | 34,904 B | 33,800 B | 0.968 |
| default | native | Oz | `text_bytes` | 5,448 B | 380 B | 0.070 |
| strip | native | O3 | `executable_bytes` | 33,944 B | 33,736 B | 0.994 |
| strip | native | Oz | `executable_bytes` | 33,896 B | 33,736 B | 0.995 |
| object | native | O3 | `object_bytes` | 10,592 B | 3,328 B | 0.314 |
| default | wasm32 | O0 | `wasm_bytes` (`wasm_code_bytes`) | 16,104 B (15,439 B) | 7,986 B (7,518 B) | 0.496 |
| default | wasm32 | O3 | `wasm_bytes` (`wasm_code_bytes`) | 8,146 B (7,663 B) | 4,547 B (4,357 B) | 0.558 |
| default | wasm32 | Os | `wasm_bytes` (`wasm_code_bytes`) | 7,223 B (6,726 B) | 3,482 B (3,284 B) | 0.482 |
| default | wasm32 | Oz | `wasm_bytes` (`wasm_code_bytes`) | 6,651 B (6,139 B) | 3,455 B (3,256 B) | 0.519 |

- `examples/hello` native `-O3` の `nm -n -m` 出力シンボルは `_tz_answer`（8 B）・`_main`（68 B）・`_tsuzuri_io_write`（328 B）の 3 関数のみ（合計 `__text` 404 B）。`Utf8String.of_str`・`tz.utf8string.from_string.bulk`・`tz.string.concat_into`・`tz_small_*` および `__DATA`（133 KB `__bss`）が完全に除去された。
- `examples/hello` wasm32 `-O3` の逆アセンブルでは、`tz_answer`（6 B）・`tsuzuri_main`（75 B）のみが出力経路を構成し、文字列変換およびヒープへの参照は皆無。残余の CODE（4,274 B）はエクスポートされている `tsuzuri_alloc`／`tsuzuri_free` から到達する PM20 スラブ＋WASM ヒープのみであり、Wave 3 の PM26 へのインターフェース条件を満たす。

#### `examples/io` およびその他の改善ワークロード（`default`）

| workload | target | opt | metric | before | after | 比 |
| --- | --- | --- | --- | ---: | ---: | ---: |
| `examples/io` | native | O3 | `text_bytes` | 28,228 B | 27,588 B | 0.977 |
| `examples/io` | native | Oz | `executable_bytes` (`text_bytes`) | 54,824 B (18,272 B) | 54,584 B (17,888 B) | 0.996 |
| `examples/io` | wasm32 | O3 | `wasm_bytes` (`wasm_code_bytes`) | 11,797 B (11,423 B) | 11,618 B (11,244 B) | 0.985 |
| `examples/io` | wasm32 | Oz | `wasm_bytes` (`wasm_code_bytes`) | 10,157 B (9,725 B) | 9,796 B (9,400 B) | 0.964 |
| `examples/currying` | native | O3 | `text_bytes` | 9,536 B | 392 B | 0.041 |
| `examples/currying` | wasm32 | O3 | `wasm_bytes` | 8,090 B | 4,522 B | 0.559 |
| `examples/functional` | native | O3 | `text_bytes` | 12,100 B | 4,668 B | 0.386 |
| `examples/functional` | wasm32 | O3 | `wasm_bytes` | 8,977 B | 6,078 B | 0.677 |

### 実行した検証

- `cargo fmt --all -- --check`: 通過
- `cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過
- `cargo nextest run --locked --test suite_codegen`: 245 passed（新設 `trap_locations::direct_io_output_lowers_call_and_pipe_identically_and_preserves_bytes_and_traps` を含む）
- `cargo nextest run --locked --test suite_stdlib -E 'test(io) | test(display)'`: 112 passed
- `cargo check --locked --all-targets --target x86_64-pc-windows-msvc`: 通過
- `node tests/io.mjs target/debug/tsuzuri`: 通過（PM24 直接実行セクション含む）
- `node tests/size.mjs target/debug/tsuzuri`: 通過（PM24 サイズ・シンボル検証セクション含む）
- `node tests/integer_format.mjs`: 通過
- `node tests/fast_backend.mjs target/debug/tsuzuri`: 通過
- `node tests/compact_strings.mjs target/debug/tsuzuri`: 通過
- `node tests/tzroutine.mjs target/debug/tsuzuri`: 通過（188 runs）
- `node tests/examples.mjs target/debug/tsuzuri`: 通過
- `node tests/os.mjs target/debug/tsuzuri`: 通過（WASI 含む）
- `target/debug/tsuzuri test --doc std -O0` / `-O3`: 各 1,875 passed
- `--target wasm64`（`-O0`・`-O3` ビルド）および `tsuzuri test --coverage`: 通過（5/5 行・100% 計測確認）

