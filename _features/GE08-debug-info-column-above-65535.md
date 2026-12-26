# GE08: `-g` を付けたビルドで、行の 65,536 列目以降から始まる式があると、LLVM バックエンドが `!DILocation` に 16 ビットを超える列を書き、正しいプログラムが `E2002` でビルドできない

| 項目 | 内容 |
| --- | --- |
| ID | GE08 |
| 分類 | 不具合（デバッグ情報。LLVM IR の列の上限を超える値の出力） |
| 優先度 | P3（`-g` を付け、1 行が 65,535 列を超えるソースだけで起きる。`-g` を外すか、行を分けると避けられる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW25](../_perfs/PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md) |
| 関連 | [G08](_completed/G08-debug-info.md)（`-g` と `!DILocation` を追加したチケット）, [G16](_completed/G16-debugger-experience.md)（関数の表示名とトラップの呼び出し履歴に行と列を使うチケット）, [GD59](GD59-debug-info-lost-with-trap-info-in-wrappers.md)（同じ `src/llvm_debug.rs` の `wrapper` で、`!tz.site` と `!dbg` を書く順序を直す。`location` は変えないので、どちらを先に直してもよい）, [GD44](_completed/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md)（タプル代入の位置が 1 行 1 列になる不具合を、位置を作る側で直す）, [GE06](GE06-diagnostic-caret-column-shift.md)（テキスト形式の診断で、キャレットの列がずれる不具合を直す） |
| 親 | [PW25](../_perfs/PW25-wave25-p3-backend-runtime-os-net-and-platform-ffi.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`-g` の文書に行の長さの制限はなく、`-g` なしでビルドできるプログラムを `-g` でもビルドできるようにする修正） |
| 影響 | 生成したソース（計算する要素を 1 行に並べた長い配列リテラルなど）に `-g` を付けて `build`・`run`・`test --index` を実行する人。ネイティブと wasm32 の両方で起きる。`--backend fast` ではビルドは成功するが、macOS のデバッガーが別の列を表示する |
| 主な影響ファイル | `src/llvm_debug.rs`（`DebugContext::location`）, `tests/debug_info.rs`, `tests/debug_info.mjs`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

### 欠陥 1: LLVM バックエンドで、clang が IR を拒否する

- `src/llvm_debug.rs:261-272`（`DebugContext::source`）は、行の先頭から式の開始までの文字を数え、`usize` の列を返します。列に上限はありません。
- `:274-292`（`DebugContext::location`）は、その値を `:287` で `!DILocation(line: …, column: …, scope: …)` にそのまま書きます。命令の位置（`debug_location`、`:1393`）と変数の宣言の位置（`debug_variable`、`:1423`）は、どちらもこの関数を使います。
- LLVM IR の `column:` は 65,535 が上限です。clang は、それより大きい値を `value for 'column' too large, limit is 65535` で拒否します。

再現プログラムは 1 行が長いので、次の `gen.py` で作ります。引数は、式 `s + 1` が始まる列です。

```python
import sys
column = int(sys.argv[1])
head = "let mut s = 1;"
print(head + " " * (column - 5 - len(head)) + "s = s + 1\nDebug.print s")
```

作られる `Main.tz` は、次のプログラムの 1 行目の `;` と `s = s + 1` の間を空白で広げたものです。

```text
let mut s = 1; s = s + 1
Debug.print s
```

```sh
python3 gen.py 65536 > Main.tz
tsuzuri run Main.tz -O0 -g
```

実際の結果（引用されたソースの行は省きました）:

```text
./Main.tz:1:1: error[E2002]: 'clang' failed (exit status: 1):
u00016.ll:106:35: error: value for 'column' too large, limit is 65535
  106 | !3 = !DILocation(line: 1, column: 65536, scope: !0)
      |                                   ^
1 error generated.
install LLVM/Clang 17+ or set TSUZURI_CLANG to its executable
```

期待する結果: `-g` を付けないときと同じく、標準エラー（`Debug.print` の出力先）に `2` を出力し、終了コード 0 で終わります。診断が勧める LLVM の再インストールでは直りません。

期待する結果の根拠:

- `README.md` 885 行目: 「`build` や `run` に `-g`（`--debug-info`）を付与することで、関数・行番号・変数・型の DWARF 情報を埋め込めます。」 1025 行目が挙げる例外は、Windows と wasm32 の `--backend fast` の `E2000` だけです。
- `docs/language.md` 54 行目（`--backend fast` の説明）: 「IR・診断・終了コード、整数の折り返し・NaN・符号付きゼロ・トラップ・`E2005` の報告・`--trap-info` の位置表は `llvm` と同一で」。このプログラムの `-O0 -g` では、終了コードが 2 つのバックエンドで異なります。
- `docs/architecture.md` のデバッグ情報の節と、`tsuzuri-docs` の `docs/compiler/debugging.md` にも、行の長さや列の上限は書かれていません。

結果の一覧です。macOS Arm64、Apple clang 21.0.0 で実行しました。Linux と Windows では実行していません。`2` などの値は `Debug.print` の出力で、標準エラーに出ます。配列リテラルのプログラムは次のコマンドで作りました（1 行目は 120,924 文字）。

```sh
python3 -c 'print("def table :: i64 -> [i64] = \\k -> [" + ", ".join(f"{i} + k" for i in range(12000)) + "]\n\nDebug.print (table 1).length")' > Main.tz
```

| プログラム | コマンド | 結果 |
| --- | --- | --- |
| 式が 65,535 列目 | `run -g` の `-O0`・`-O3` | `2` |
| 式が 65,536 列目・70,000 列目 | `check`、`-g` なしの `run -O0` | 成功（`run` は `2`） |
| 同じ | `run -g` の `-O0`・`-O3` | `E2002` |
| 式が 65,536 列目 | `build -g`、`build -g --emit object`、`build -g -O0 --debug-map` | `E2002` |
| 式が 65,536 列目・70,000 列目 | `run -O0 -g --backend fast` | `2`（欠陥 2 を参照） |
| 空白 70,000 個の後で改行し、次の行に `s = s + 1` | `run -g` の `-O0`・`-O3` | `2` |
| 長い文字列リテラルやコメントが 65,535 列を超えるが、その後に式がない | `run -g` の `-O0`・`-O3` | 成功 |
| 配列リテラルの関数 `table`（要素は `0 + k` から `11999 + k` までの 12,000 個） | `run -g` の `-O0`・`-O3` | `E2002`。`-g` を外すと `12000` |
| 要素がすべて定数の配列リテラル（12,000 個、96,033 文字の行） | `run -g` の `-O0`・`-O3` | 成功（定数の要素を格納する命令には、配列リテラルの開始位置が付く） |
| 本体の `x + 1` が 70,037 列目の `export def` | `build --target wasm32 -g` の `-O0`・`-O3` | `E2002`。`-g` を外すと成功 |
| 本体の `assert` が 70,000 列を超える `test` | `test`（`-g` なし） | 成功 |
| 同じ | `test --index 0 -g -o …` | `E2002` |

### 欠陥 2: `--backend fast` で、LLDB が 65,536 を引いた列を表示する

`--backend fast` は同じ IR から列を読み、値を変えずに行表へ書きます（`crates/tsuzuri-fast-backend/src/debug.rs:290` と `:500`）。ビルドは成功しますが、macOS の LLDB と `dwarfdump` は列を 16 ビットで扱います。

```sh
python3 gen.py 70000 > Main.tz
tsuzuri build Main.tz -g -O0 --backend fast -o p
xcrun dwarfdump --debug-line p.dwarf
```

`s + 1` の行の表示は、1 行 4464 列です。4464 は 70000 - 65536 で、`let mut s = 1;` の後の空白の途中を指します。LLDB で `target symbols add p.dwarf` の後に実行した `image lookup -v -a <アドレス>` も `Main.tz:1:4464` を表示しました。式が 65,536 列目のプログラムでは 0 列、65,535 列目では正しい 65535 列です。Linux の `--backend fast` とほかのデバッガーは調べていません。

期待する結果: 表せない列は、別の列ではなく「列なし」（0）になります。

### 形式モデルでの反例

`columnOf`（F* では `column_of`）は `DebugContext::source` の列の計算、`implColumn`（F* では `impl_emit`）は `location` が書く値、`llvmAccepts`（F* では `read_column`）は LLVM IR を読む側の条件です。

Lean 4:

```text
theorem long_line_rejected (pad rest : List Char) (h : 65535 ≤ pad.length) :
    llvmAccepts (implColumn (columnOf (pad ++ rest) pad.length)) = false
theorem cex_first_rejected : llvmAccepts (implColumn 65535) = true ∧ llvmAccepts (implColumn 65536) = false
```

F*:

```text
let long_line_rejected (#a:Type) (pad rest:seq a)
  : Lemma (requires length pad >= 65535)
          (ensures read_column (impl_emit (column_of (append pad rest) (length pad))) == None)
```

IR が受理されるのは、式の前の文字が 65,534 個以下のときに限ることと、65,535 を超える列を 0 に変える規則では、すべての列が受理され、65,535 以下の列は変わらないことを証明しました。

## 進め方

1. **`src/llvm_debug.rs` の `DebugContext::location`（`:281-282`）で、65,535 を超える列を 0 にします。**

   ```rust
   let (_, line, column) = self.source(span)?;
   // LLVM IR and DWARF readers hold the column in 16 bits; 0 means that the column is unknown.
   let column = u16::try_from(column).unwrap_or(0);
   let key = (scope, line, usize::from(column));
   ```

   - 列 0 は、LLVM IR と DWARF で「列が分からない」を表します。行は正しいままなので、行のブレークポイントは設定できます。
   - `key` にも 0 にした列を使います。同じ行の列 0 の位置は、1 つの `!DILocation` を共有します。
   - `DebugContext::source` では変えません。`source` の列は、ラムダ式・`tzroutine`・`test` の表示名（`<外側関数>.lambda@<行>:<列>`、`:305`）にも使われ、文字列なので上限がありません。
   - `--trap-info` の位置表は `DebugContext` を使わないので、トラップの位置（`trap: … at Main.tz:2:70000`）は正しい列のままです。トラップの呼び出し履歴を読む処理（`crates/tsuzuri-diagnostics/src/trap.rs:385`）は、0 の列を「列なし」とみなし、`(Main.tz:2)` の形で表示します。
   - 列が 65,535 以下の `!DILocation` は変わりません。`-g` を付けない IR も変わりません。
   - 欠陥 2 も、この変更で直ります。`crates/tsuzuri-fast-backend` は変えません。2 つのバックエンドは同じ IR を読むので、列を直す場所を IR の出力に限ります。
   - 行番号に同じ上限はありません。`line:` は 32 ビットで、ソースの大きさの上限は 4 MiB です。

   この変更は、コンパイラには当てていません。`--emit llvm -g` の出力の列だけを同じ規則で書き換えて clang に渡し、配列リテラルの `table` のプログラム（`-O0`・`-O3`、書き換えた位置は 10,678 個）と 65,536 列目のプログラム（`-O0`）のオブジェクトが、`dwarfdump --verify` でエラーなしになることと、wasm32 の IR が clang に受理されることを確認しました。
2. **`tests/debug_info.rs`（`tests/suite_codegen.rs` のモジュール）に、IR を調べるテストを追加します。**
   - `export def answer :: i64 -> i64 = \x ->` の後を空白で広げ、`x + 1` が 65,535・65,536・70,000 列目から始まる 3 つのソースを作り、`debug_ir` を `wasm` が偽と真の両方で呼びます。
   - 65,535 列目では `!DILocation(line: 1, column: 65535, ` があり、65,536 列目と 70,000 列目では `!DILocation(line: 1, column: 0, ` があることを確認します。
   - 3 つとも、`!DILocation` の `column:` が 65,535 以下で、`line:` が 1 であることを確認します。
3. **`tests/debug_info.mjs` に、`gen.py` の 65,536 列目と同じプログラムを `build -g`（`-O0`・`-O3`）でビルドし、標準エラーが `2`、標準出力が空、終了コードが 0 になることと、`llvm-dwarfdump --verify` が通ることを足します。** このファイルの `execute` は標準出力だけを返すので、標準エラーは `spawnSync` の結果から調べます。出力を `IO.puts` に変えると、入口が `IO` のプログラムになります。そのプログラムの `run -g` では、[GD59](GD59-debug-info-lost-with-trap-info-in-wrappers.md) の不具合の警告が出ます。このテストは `llvm-dwarfdump` を必要とし、CI のワークフローは実行していないので、手元で実行します。
4. **`docs/architecture/02-build-cache-and-platform.md` のデバッグ情報の節（506 行目の段落）に、65,535 を超える列を 0（列なし）として書くことを足し、`node scripts/gen-docs.mjs` を実行します。** `tsuzuri-docs` の `docs/compiler/debugging.md` には、65,535 列を超える位置では、列を指定したブレークポイントを設定できず、行だけが表示されることを足します。

## 受け入れ条件

- [ ] `gen.py` で作った 65,535・65,536・70,000 列目のプログラムが、`tsuzuri run Main.tz -g` の `-O0` と `-O3` で、標準エラーに `2` だけを出力し、標準出力が空で、終了コード 0 で終わる。
- [ ] 配列リテラルの `table` のプログラムが、`run -g` の `-O0` と `-O3` で、標準出力・標準エラー（`12000`）・終了コードとも `-g` を付けないときと同じになる。
- [ ] 本体が 65,535 列を超える `export def` を `build --target wasm32 -g` でビルドでき、`export` した関数の結果が `-g` を付けないときと同じになる。
- [ ] 70,000 列目のプログラムを `--backend fast -g -O0` でビルドした `.dwarf` で、`s + 1` の行の列が 0 になる（macOS）。
- [ ] 65,535 列目のプログラムの `build --emit llvm -g` の出力が、修正の前と 1 バイトも変わらない。
- [ ] 手順 2 のテストが、修正前は失敗し、修正後に `cargo nextest run --locked --test suite_codegen debug_info::` で通る。
- [ ] `node tests/debug_info.mjs target/debug/tsuzuri` と `node scripts/gen-docs.mjs --check` が通る。

## 対象外

- `-g` と `--trap-info` を一緒に使ったときに、入口が `IO` のプログラムなどのデバッグ情報が捨てられる不具合（[GD59](GD59-debug-info-lost-with-trap-info-in-wrappers.md)）。
- macOS の `-g --lto thin` で `.dwarf` が空になる不具合（[GC04](GC04-macos-thin-lto-debug-info-lost.md)）。
- 1 行が長いソースで `tsuzuri fmt` が遅くなる不具合（[PR81](../_perfs/PR81-fmt-quadratic-in-line-length.md)）。
- 65,535 を超える列を、列の値を保ったままデバッガーへ渡すこと。LLVM IR の形式では表せません。
- `E2002` の診断が、IR の誤りのときにも LLVM のインストールを勧めること。
