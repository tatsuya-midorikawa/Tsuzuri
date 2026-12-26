# GA88: 言語仕様・設計文書・`README.md`・Tsuzuri-Reference の 3 種類の記述（`TSUZURI_RANGE_FLAGS` の既定、ジェネリック関数と部分適用の例、`const def` から呼べる文字列関数の一覧）が現在のコンパイラと食い違い、既定のビルドが `nsw`／`nuw` を書かないと読め、例のプログラムと一覧の関数名が `E1005`・`E1013`・`E1026`・`E1002` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GA88 |
| 分類 | 文書（言語仕様・設計文書・`README.md`・Tsuzuri-Reference の記述が、コンパイラの動作と決定済みの仕様に合っていない。コンパイラは変えない） |
| 優先度 | P3（文書だけの食い違いで、コンパイラが出す値と診断は決定済みの仕様のとおり） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 関連 | [PB44](../_perfs/_completed/PB44-retire-legacy-utf16-string-mode-and-enable-proven-range-flags.md)（`TSUZURI_RANGE_FLAGS` の既定を `proven` に変えたチケット）, [PR02](../_perfs/_completed/PR02-integer-ranges.md)（整数の範囲証明とフラグ）, [A18](_completed/A18-parameter-conventions.md)（無修飾の型変数の引数を共有借用にしたチケット）, [D27](_completed/D27-regex-hybrid-dfa-and-simd-prefilters.md)・[PR30](../_perfs/_completed/PR30-validated-utf8string-fast-decode-and-single-pass-io.md)（非公開の組み込み `String.__find_from`・`String.__rfind`・`String.__try_from_utf8_slice` を足したチケット）, [GA21](_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md)（既定の記述が古い文書を直した前例）, [GA22](_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md)（Tsuzuri-Reference の同期の前例） |
| 親 | [PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（3 件とも、文書を現在のコンパイラの動作と決定済みの記述にそろえる修正。決定済みの記述は、[PB44](../_perfs/_completed/PB44-retire-legacy-utf16-string-mode-and-enable-proven-range-flags.md) の決定と `docs/language.md:115-118`・`:2628`・`:2805`・`:1212`。コンパイラの動作と言語仕様は変えない。`String.find`・`String.rfind` を `const def` から呼べるようにする案は言語の機能追加なので採らない） |
| 影響 | プログラムの結果は変わらない。影響を受けるのは文書の読み手: (1) 既定のビルドの IR に `nsw`／`nuw`（その向きでオーバーフローすると結果が poison になるフラグ）が付くかを、数値仕様の章・設計文書・ベンチマークの文書で調べる人、(2) 言語仕様の「多相関数と型クラス」「匿名関数と捕捉」と `README.md` の「関数の宣言と型シグネチャ」の例を書き写す人（`E1005`・`E1013` になる）、(3) Tsuzuri-Reference の一覧を見て `const def` に `String.rfind` などを書く人（`E1026`・`E1002` になる） |
| 主な影響ファイル | `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/benchmarks.md`, `docs/language/01-overview-and-declarations.md`, `docs/language/03-types-and-memory.md`（規則のマーカー）, `README.md`, `spec/rules/OWN.md`, `tests/conformance/OWN/`, `scripts/check-cli-docs.mjs`, `tests/check_cli_docs.mjs`, 生成される `docs/language.md`・`docs/architecture.md`, `tsuzuri-docs` の `docs/expressions/bindings-and-values.md` |
| 再現 | 「現状」を参照 |

## 現状

3 件とも文書の欠陥です。コンパイラの動作は、決定の記録（[PB44](../_perfs/_completed/PB44-retire-legacy-utf16-string-mode-and-enable-proven-range-flags.md)）、規則の文（`docs/language.md:2628`・`:2805`）、言語仕様の表（`docs/language.md:1212`）のとおりで、プログラムの値は変わりません。起票時、`node scripts/gen-docs.mjs --check`、`node tests/check_cli_docs.mjs`、`node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri --reference-dir ../tsuzuri-docs` は、3 件のどれも検出せずに通ります。

再現は、HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）で、プログラムを 1 個ずつ別のディレクトリに `Main.tz` として置き、そのディレクトリで実行した結果です。コマンドの `tsuzuri` は、この `target/debug/tsuzuri` を絶対パスで指定したものです。コンパイルサーバーを使わないように `TSUZURI_SERVER_DIR=`（空）を設定し、`build` と `run` には `--no-cache` を付けました。`--backend fast` では実行していません。WebAssembly については、欠陥 2 に書いた `check --target wasm32` の 1 回だけを実行しました。

### 欠陥 1: `TSUZURI_RANGE_FLAGS` の既定を `off` と書く文が 5 か所に残っている

- 実装の既定は `proven` です。`src/llvm_ranges.rs:29-30` は `pub const DEFAULT: Self = Self::Proven;`（コメントは「PB44: proven range flags enabled by default」）で、`from_environment`（`:48-62`）は変数が空のとき（`:57`）と未設定のとき（`:59`）に `DEFAULT` を返します。`flag_text`（`:73-78`）がフラグの語を返すのは `Proven` のときだけです。
- `tsuzuri --help`（`src/main.rs:464`）は `TSUZURI_RANGE_FLAGS    off, proven, or audit (default: proven).` と表示します。`tests/integer_ranges.rs:784-790` は、未設定と空でフラグが付き、`off` で付かないことを検査しています。
- 既定を `proven` と書いている文書は、`docs/language.md:115-118`（「`proven`（既定）」「空は既定（`proven`）」）、`docs/architecture.md:1902`（「`RangeFlags::DEFAULT` は `RangeFlags::Proven`（PR02/PB44）であり、…既定で `nsw`／`nuw` を付与します」）、`README.md:1060`、`tsuzuri-docs` の `docs/compiler/options.md:238`・`:263-267` と `docs/overview/design-philosophy.md:31` です。
- 次の 5 文は、PB44 より前の既定（`off`）を書いたままです。`docs/language.md` と `docs/architecture.md` は章の原稿から生成されるので、直す場所は右の列です。

| 生成されたファイルの行 | 直す原稿の行 | 文 |
| --- | --- | --- |
| `docs/language.md:6115`（数値仕様） | `docs/language/06-numerics-recursion-abi.md:37` | 「コンパイラは、オーバーフローしないと範囲から証明できた演算にだけ LLVM の `nsw`／`nuw` を書けますが（`TSUZURI_RANGE_FLAGS=proven`、既定は書かない）、値は変わりません。」 |
| `docs/architecture.md:1496`（境界検査の省略） | `docs/architecture/03-frontend-and-types.md:628` | 「区間はモードによらず、この走査専用の 2^20 ステップの予算で求めるので、`TSUZURI_RANGE_FLAGS=off`（既定）でも同じ検査が消えます。」 |
| `docs/architecture.md:1507`（整数の範囲証明（PR02）） | `docs/architecture/03-frontend-and-types.md:639` | 「`off`（既定）はフラグを書かず、PR02 より前と byte 単位で同じ IR です。」 |
| `docs/architecture.md:2170`（LLVM） | `docs/architecture/05-llvm-wasm-and-abi.md:3` | 「既定の `off` と `audit` は 1 つも書きません（「整数の範囲証明」）。」 |
| –（手で書く文書） | `docs/benchmarks.md:156`（制御構文の比較。生成ブロックの外） | 「一方、汎用的な整数範囲証明による算術 `nsw` / `nuw` フラグ付与（PR02）は実測上の有意な改善が見られなかったためデフォルト無効としています。」 |

- `docs/language.md` は `:116` と `:6115` で、`docs/architecture.md` は `:1902` と `:1507`・`:2170` で、同じ文書の中の記述が食い違っています。
- 5 文はどれも、PB44 のコミット `7ebec3c1`（2026-12-14）より前に入りました（2026-10-16 の `d7a1d28b` から 2026-12-11 の `3fe7d852` まで。`git log -S` で確認）。`7ebec3c1` が `docs/` で変えたのは `docs/architecture/04-ownership-and-lowering.md` と `docs/language/03-types-and-memory.md` だけで、同じ日のコミット `c601456a` が `docs/language/01-overview-and-declarations.md` の既定の記述を直しました。5 文は、どちらのコミットでも変わっていません。
- `_perfs/README.md:664`（「そのため旗は既定で出さず（`off`）」）は PR02 の完了時点の記録なので、対象にしません。

再現 1:

```text
def sum_to :: i64 -> i64 = \n ->
    let mut total = 0
    for i in 0 ..< n do
        total = total + (i &&& 255) + 1
    total

def main :: unit -> i32 = \() ->
    let xs: [i64] = [1000]
    do! IO.puts (str (sum_to xs[0]))
    0
```

コマンド:

```text
env -u TSUZURI_RANGE_FLAGS tsuzuri build Main.tz --no-cache --emit llvm -o default.ll
TSUZURI_RANGE_FLAGS=       tsuzuri build Main.tz --no-cache --emit llvm -o empty.ll
TSUZURI_RANGE_FLAGS=off    tsuzuri build Main.tz --no-cache --emit llvm -o off.ll
TSUZURI_RANGE_FLAGS=proven tsuzuri build Main.tz --no-cache --emit llvm -o proven.ll
TSUZURI_RANGE_FLAGS=audit  tsuzuri build Main.tz --no-cache --emit llvm -o audit.ll
grep -c -E " (nsw|nuw) " default.ll empty.ll off.ll proven.ll audit.ll
grep -n -E " (nsw|nuw) " default.ll
cmp default.ll proven.ll; cmp default.ll empty.ll; cmp default.ll off.ll
diff off.ll default.ll
```

観測した結果: 5 回の `build` は終了コード 0 です。`cmp default.ll proven.ll` と `cmp default.ll empty.ll` は何も出力せず、終了コード 0 です。残りの出力は次のとおりです。

```text
default.ll:1
empty.ll:1
off.ll:0
proven.ll:1
audit.ll:0
39:  %v4 = add nsw i64 %v3, 1
default.ll off.ll differ: char 532, line 17
17c17
< define internal fastcc noundef i64 @tz.fn.Main.sum_to(i64 noundef %arg0) nounwind {
---
> define internal fastcc i64 @tz.fn.Main.sum_to(i64 noundef %arg0) nounwind {
39c39
<   %v4 = add i64 %v3, 1
---
>   %v4 = add nsw i64 %v3, 1
```

変数が未設定のビルドと空のビルドは、`proven` のビルドと 1 byte も違わず、ループのカウンターに `add nsw` が付きます。`off` のビルドとは 2 行が違います（フラグと、フラグのある関数の戻り値の `noundef`。`docs/architecture.md:1511` が書いている差です）。

表の `docs/language.md:6115`・`docs/architecture.md:1507`・`:2170` の文のとおりなら、`default.ll` のフラグは 0 個で、`off.ll` と同じ内容になります。正しいのは実装の側です。[PB44](../_perfs/_completed/PB44-retire-legacy-utf16-string-mode-and-enable-proven-range-flags.md) の決定（チケットの `:22`、`:61-62`、受け入れ条件の `:81`「既定ビルドで証明済み整数演算に `nsw` / `nuw` が付与され」）、`docs/language.md:115-118`、`docs/architecture.md:1902`、`tests/integer_ranges.rs:784-790`、`tsuzuri --help` が `proven` を既定としています。`AGENTS.md` の「Language reference」は、利用者から見える動作を変える変更が同じプルリクエストで仕様を更新することを求めています。

起きる条件と起きない条件:

- 値はモードで変わりません。`tsuzuri run Main.tz --no-cache` は、未設定・`off`・`proven`・`audit` の 4 通りと `-O0`・`-O3` の 8 回とも `125716` を出力します。
- 範囲の証明が付く演算のないプログラムでは、既定と `off` の IR は同じです。再現 1 の `for` を `let mut i = 0` と `while i < n do`（本体の最後に `i = i + 1`）に替えると、未設定・`off`・`proven` の 3 つの IR はフラグが 0 個で、互いに同一です。
- 区間から証明する演算にも既定でフラグが付きます。`def bump :: i64 -> i64 = \x ->` の本体を `let low = x &&& 255` と `low + 1` にしたプログラムは、未設定と `proven` で `%v1 = add nuw nsw i64 %v0, 1`、`off` でフラグなしです。
- `TSUZURI_RANGE_FLAGS=bogus` は `error[E2000]: TSUZURI_RANGE_FLAGS must be off, proven or audit, not 'bogus'` です。

### 欠陥 2: 言語仕様と `README.md` の例が `E1005`・`E1013` で拒否される

- [A18](_completed/A18-parameter-conventions.md) から、通常の `def` の無修飾の型変数の引数は共有借用です。`read_by_default`（`src/check.rs:3571-3579`）は、解放が必要な型と、型変数か関数型に届く型を対象にします。`src/check.rs:7690-7703` が、`own`・`mut`・region のない対象の引数の型を `Type::Reference` で包み、`:8510-8520` が `ParameterConvention::Read` を付けます。`src/check/checker_expr.rs:257-274` は、参照先が型変数か関数型に届く引数を値の view（`read_value_parameters`）にします。
- view を値として返す関数には `Copy<'a>` の制約が付きます。`identity "owned"` は `'a` を `string` にするので、`Copy<string>` の instance がなく `E1005` です。部分適用 `add 20` は、一時値 `20` の借用を持つ関数値を返すので `E1013` です。
- 規則の文は次のとおりです。
  - `docs/language.md:2614-2615`: 「通常の `def` は、無修飾のヒープを所有する具体的な引数（`string`、配列・リスト・`Vec`、解放が必要な record・union・tuple など）、無修飾の型変数、関数型を `ref T` として受け取ります。」
  - `docs/language.md:2628`: 「型変数の値を所有値として返すときは Copy が必要で、消費する場合は `own 'a` とします。」
  - `docs/language.md:2805`: 「関数の戻り値がその借用参照を保持して外部へ返却するシグネチャになっている場合は、寿命切れ参照の脱出を防ぐため一時値を直接渡すことはできません。その場合は事前に `let` で明示的にローカル変数へ束縛してください」。
- `tests/parameter_conventions.rs:204-212` は、`def identity :: 'a -> 'a = \x -> x` と `(identity "moved").length` が `E1005` で、メッセージに `Copy<string>` を含むことを検査しています。`tests/conformance/TYP/TYP-007-generic-function-must-be.tz` と、`tsuzuri-docs` の `docs/types/generics.md:19-22`・`docs/expressions/functions.md:182` は `own 'a -> 'a` と書いています。
- 次の 4 か所の例は、A18 より前の書き方のままです。`README.md` と `docs/language/*.md` の `identity` と `add` の部分適用の例を検索した結果、該当するのはこの 4 か所でした。`docs/language.md:3144-3147`（`choose` が `i64` の `identity` を返す例）は受理されます。

| 場所（章の原稿は `docs/language/01-overview-and-declarations.md` の同じ行） | 行 | 診断 |
| --- | --- | --- |
| `docs/language.md:1434`・`:1442`（多相関数と型クラス） | `def identity :: 'a -> 'a = \x -> x` と `let text = identity "owned"` | `E1005`（`no instance for Copy<string>`） |
| `README.md:194`・`:199`（関数の宣言と型シグネチャ） | `def identity :: 'a -> 'a = \x -> x` と `let text = identity "こんにちは"` | `E1005`（同じ） |
| `docs/language.md:1376`（匿名関数と捕捉） | `let increment = add 1i32` | `E1013`（`borrow requires a local place`） |
| `README.md:196`（関数の宣言と型シグネチャ） | `let add20 = add 20` | `E1013`（同じ） |

- 4 か所の例は `text` のコードブロック（`docs/language.md:1370`・`:1433`、`README.md:191` で始まる 3 個）にあります。このリポジトリの `scripts/check-docs.mjs`（`:69`）と `tsuzuri-docs` の `scripts/check-docs.mjs`（`:109`）がコンパイルするのは `tsuzuri` のコードブロックだけなので、この 3 個は検査されません。`scripts/` と `tests/` を `text` のコードブロックと `language.md` で検索した範囲では、`docs/language.md` と `README.md` の `text` のコードブロックをコンパイルする検査は見つかりませんでした。A18 の文書の手順（`_features/_completed/A18-parameter-conventions.md:324`）は「Ownership / Borrowing」「呼び出し引数の暗黙の借用」と `README.md` の該当する説明を挙げ、これらの例を挙げていません。

再現 2a（`docs/language.md:1434-1443` のブロックそのまま）:

```text
def identity :: 'a -> 'a = \x -> x

def add :: Add<'a> -> 'a -> 'a = \x y ->
    x + y

def apply :: ('a -> 'b) -> 'a -> 'b = \f x -> f x

let n: i32 = add 20 22
let text = identity "owned"
apply identity n
```

コマンド:

```text
tsuzuri check Main.tz
tsuzuri run Main.tz --no-cache -O0
tsuzuri run Main.tz --no-cache -O3
```

観測した結果: 3 つのコマンドとも終了コード 1 で、次を出力します。

```text
./Main.tz:9:12: error[E1005]: no instance for Copy<string>; define an instance or use a supported type
  9 | let text = identity "owned"
    |            ^
```

文書はこのブロックを誤りの例としてではなく、ジェネリック関数の例として示しています。読み手が期待する結果は、`check` が終了コード 0 で、`run` が `42` を出力することです。同じ文書の `:2628` の規則では 9 行目は拒否されるので、直すのは例の側です。

再現 2a を変えたプログラムの結果です（`check`、`run -O0`、`run -O3`）。

| 再現 2a からの変更 | `check` | `run -O0`・`-O3` の出力 |
| --- | --- | --- |
| 9 行目（`let text = identity "owned"`）を除く | 終了コード 0 | `42` |
| 1 行目を `def identity :: own 'a -> 'a = \x -> x` に替える | 終了コード 0（未使用の `text` に警告 `W1001`） | `42` |
| 上の変更に加えて、10 行目を `$"{apply identity n} {text}"` に替える | 終了コード 0 | `42 owned` |
| プログラムを `def identity :: 'a -> 'a`、`fn identity x = x`、空行、`let text = identity "owned"`、`text` の 5 行にする | `E1005`（4:12、`Copy<string>`） | – |
| プログラムを 1 行目、空行、`let a = identity 42`、`let b = identity (1, 2.5)`、`$"{a} {b}"` の 5 行にする | 終了コード 0 | `42 (1, 2.5)` |

実行した範囲では、無修飾の `identity` は Copy の実引数（`42`、`(1, 2.5)`）で受理され、Copy でない `string` で拒否されます。1 行目、空行、`let text = identity "owned"`、`text.length` の 4 行のプログラムは、`tsuzuri check Main.tz --target wasm32` でも同じ `E1005`（3:12）です。

再現 2b（`README.md:192-200` のブロックそのまま）:

```text
def add :: Add<'a> -> 'a -> 'a = \x -> \y -> x + y

def identity :: 'a -> 'a = \x -> x

let add20 = add 20
let integer = add20 22
let decimal: d128 = add 0.1 0.2
let text = identity "こんにちは"
integer
```

コマンドは再現 2a と同じです。観測した結果: 3 つのコマンドとも終了コード 1 で、次を出力します。

```text
./Main.tz:5:17: error[E1013]: borrow requires a local place; bind the temporary with 'let' first
  5 | let add20 = add 20
    |                 ^
```

読み手が期待する結果は、`check` が終了コード 0 で、`run` が `42` を出力することです。`docs/language.md:2805` の規則では 5 行目は拒否されます。

再現 2b を変えたプログラムの結果です。

| 再現 2b からの変更 | `check` | `run -O0`・`-O3` の出力 |
| --- | --- | --- |
| 5 行目を `let twenty = 20` と `let add20 = add twenty` の 2 行に替える | `E1005`（9:12、`Copy<string>`。`README.md:199` の行） | – |
| 3 行目を `def identity :: own 'a -> 'a = \x -> x` に替える | `E1013`（5:17） | – |
| 上の 2 つの変更を両方する | 終了コード 0（未使用の `decimal`・`text` に `W1001`） | `42` |
| 1 行目を `def add :: Add<'a> => own 'a -> own 'a -> 'a = \x -> \y -> x + y` に、3 行目を `own 'a` の形に替える（5 行目はそのまま） | 終了コード 0（同じ警告） | `42` |
| 上の行の 1 行目の `=>` を `->` に替える（`def add :: Add<'a> -> own 'a -> own 'a -> 'a = \x -> \y -> x + y`） | `E1005`（1:33、`'own' is only valid on the type of a parameter in a 'def' signature`） | – |
| プログラムを 1 行目、空行、`let decimal: d128 = add 0.1 0.2`、`let integer = add 20 22`、`integer` の 5 行にする（完全適用だけにする） | 終了コード 0（`decimal` に `W1001`） | `42` |

`docs/language.md:1371-1377` のブロックも同じ規則で拒否されます。`def answer :: i32 = …` は引数のない関数で、`answer()` と呼びます（`docs/language.md:1388`）。ブロックの末尾に空行と `answer()` を足して実行しました。

```text
def add :: Add<'a> -> 'a -> 'a = \x -> \y -> x + y

def answer :: i32 =
    let offset: i32 = 20
    let shift = \x -> x + offset
    let increment = add 1i32
    increment (shift 21)

answer()
```

`check`・`run -O0`・`run -O3` とも終了コード 1 で、`./Main.tz:6:25: error[E1013]: borrow requires a local place; bind the temporary with 'let' first` を出力します。6 行目を `let one = 1i32` と `let increment = add one` の 2 行に替えると、`check` は終了コード 0 で、`run -O0`・`-O3` は `42` を出力します。

### 欠陥 3: Tsuzuri-Reference の「`const def` から呼べる関数」の一覧に、呼べない 3 つの名前がある

- `tsuzuri-docs` の `docs/expressions/bindings-and-values.md:322` は、`const def` の本体で呼べる「`String`／`Utf8String` の読み取り・変換関数」に 25 個の名前を挙げ、その中に `find_from`、`rfind`、`try_from_utf8_slice` があります。
- 言語仕様の `docs/language.md:1212`（表「呼び出し」の行。章の原稿は `docs/language/01-overview-and-declarations.md:1212`）は 22 個の名前を挙げ、この 3 つを含みません。同じ行の「使えないもの（`E1026`）」の列は「上記以外の `const def` でない関数・std／組み込み関数（`Array.sum`、`str` など）、型クラスメソッド、`extern`」で、`docs/language.md:1241` は `E1026` を「本体に使えない式、`const def` でない関数の呼び出し、部分適用・関数値としての使用」と定めています。2 つの一覧の名前の集合を比べると、違いはこの 3 つです。
- コンパイラは言語仕様の側と一致します。`qualified_const_callee`（`src/constants.rs:57-127`）の `String`・`Utf8String` の行（`:64-91`）と `const_std_op`（`src/const_rules.rs:144-163`）に、`find`・`rfind`・`find_from`・`try_from_utf8_slice` の行はありません。そのほかの std の `def` の呼び出しは `src/const_rules.rs:356` の `E1026`（`'{name}' is not a const def; …`）になります。
- `find_from` と `try_from_utf8_slice` は、`String` と `Utf8String` の公開関数ではありません。非公開の組み込み `String.__find_from`・`String.__try_from_utf8_slice`（`src/check/builtins.rs:1028`、`:1024`）の名前から `__` を除いたものです。利用者のコードが `__` の付いた名前を呼ぶと `E1022` です。
- 3 つの名前は、`tsuzuri-docs` のコミット `82ceda4`（2026-12-09）で一覧に入りました。`is_const_builtin`（`src/const_rules.rs:165-268`）が `StringFindFrom`・`StringRfind`・`StringSplitSingle`・`StringReplaceSingle`（`:224-227`）と `StringTryFromUtf8Slice`（`:238`）を挙げているので、この一覧を書き写したと考えられます。`AGENTS.md` の「Language reference」は、`docs/language.md` を言語仕様とし、`tsuzuri-docs` をそれと同期することを求めています。
- この 5 つの組み込みを評価する `src/const_machine.rs` の arm（`:4030-4056`、`:4147-4192`、`:4193-4231`、`:4232-4266`、`:4267-4302`）を呼ぶ経路は、ソースを読んだ範囲では見つかりません。`std/` でこの 5 つを呼ぶファイルは `String.tz`・`Regex.tz`・`Iter.tz`・`Os.tz`・`Cbor.tz`・`IO.tc` の 6 つで（`rg` で検索）、`const def` を持つ `std/Unicode.tz`（9 個）と `std/Utf8Char.tz`（6 個）は呼びません。たとえば `std/String.tz:34` の `find`（`String.__find_from` を呼ぶ）と `:43` の `rfind`（`String.__rfind` を呼ぶ）は、`const def` でない `def` です。これは形式モデルの定理ではなく、ソースの読み取りと下の実行結果による判断です。

再現 3a（`rfind`）:

```text
const def f :: i64 -> i64
fn f n =
    match String.rfind "a" "banana" with
    | Maybe.Some i -> i
    | Maybe.None -> -1

const C: i64 = f 3
Debug.print C
```

再現 3b（`find_from`）:

```text
const def f :: i64 -> i64
fn f n =
    match String.find_from 3 "n" "banana" with
    | Maybe.Some i -> i
    | Maybe.None -> -1

const C: i64 = f 3
Debug.print C
```

再現 3c（`try_from_utf8_slice`）:

```text
const def f :: i64 -> i64
fn f n =
    let b = Utf8String.to_bytes u8"aa"
    match String.try_from_utf8_slice (ref b) with
    | Maybe.Some s -> s.length
    | Maybe.None -> -1

const C: i64 = f 3
Debug.print C
```

コマンド（3 つとも同じ）:

```text
tsuzuri run Main.tz --no-cache -O0
```

観測した結果: 3 つとも終了コード 1 です。診断の 1 行目は順に次のとおりで、`-O3` も同じです。

```text
./Main.tz:3:11: error[E1026]: 'rfind' is not a const def; mark it 'const def' or compute the value at runtime
./Main.tz:3:18: error[E1002]: module 'String' has no function or union case 'find_from'
./Main.tz:4:18: error[E1002]: module 'String' has no function or union case 'try_from_utf8_slice'
```

Tsuzuri-Reference の一覧のとおりなら、3 つとも受理され、再現 3a は `5` を出力します。`docs/language.md:1212`・`:1241` では再現 3a の `E1026` が定められた動作なので、直すのは Tsuzuri-Reference の側です。

`const def f` の本体で次の呼び出しをするプログラムを、`run -O0` と `-O3` で実行した結果です。本体は、再現 3a〜3c と同じく `match` で結果を `i64` にするか、呼び出しの結果をそのまま使います。再現 3a〜3c と表の上から 6 行のプログラムは、`const C: … = f 3` と `Debug.print C` の 2 行を `Debug.print (f 3)` の 1 行に替えて定数から呼ばない形にしても、診断は同じです（`docs/language.md:1218`:「`const def` の本体は、どの定数からも呼ばれなくても、シグネチャと本体が検査されます」）。

| 呼び出し | 結果 |
| --- | --- |
| `String.find "n" "banana"` | `E1026`（`'find' is not a const def; …`） |
| `Utf8String.rfind u8"a" u8"banana"` | `E1026`（`'rfind' is not a const def; …`） |
| `Utf8String.find_from 3 u8"n" u8"banana"` | `E1002`（`module 'Utf8String' has no function or union case 'find_from'`） |
| `Utf8String.try_from_utf8_slice (ref b)` | `E1002`（`module 'Utf8String' has no function or union case 'try_from_utf8_slice'`） |
| `String.__find_from 3 "n" "banana"`、`String.__rfind "a" "banana"` | `E1022`（`string search primitives are private to the standard String and Regex modules; …`） |
| `String.__try_from_utf8_slice (ref b)` | `E1022`（`String.__try_from_utf8_slice is private to the standard library; …`） |
| `"banana" \|> String.rfind "a"` | `E1026`（`'rfind' is not a const def; …`） |
| `String.contains "an" "banana"`、`String.split "," "a,b,c"`、`String.replace "a" "o" "banana"` | `E1026`（`'contains'`・`'split'`・`'replace'` `is not a const def; …`） |
| `const C: Maybe<i64> = String.rfind "a" "banana"`（定数の初期化式に直接書く） | `E1026`（`this expression is not allowed in a phase-1 const; …`） |
| `String.compare "a" "b"`、`String.len "banana"`、`Utf8Char.is_alpha u8'a'`（一覧にあり、言語仕様にもある関数） | 受理。定数と実行時の値が同じ（`-1`、`6`、`true`） |
| `const def` でない `def` の中の `String.rfind "a" "banana"` と `String.find "n" "banana"`（実行時） | `5` と `2` |

### 形式モデルでの反例

モデルは、文書の記述を手で書き写した定数と、実装の該当箇所の書き写しを比べます。欠陥 1 は `IntArith2.lean`・`IntArithSpec2.fst`、欠陥 2 は `TypeInferencePass2.lean`・`ConventionsAndRollback.fst`、欠陥 3 は `ConstEval2.lean`・`ConstEvalF2.fst` です。上のブロックが Lean 4、下のブロックが F* で、どちらも欠陥 1、2、3 の順です。

```text
theorem cex_default_writes_flags :
    RangeFlags.default.writesFlags ≠ Doc.numericsChapterDefaultWritesFlags
theorem cex_architecture_default : RangeFlags.default ≠ Doc.architectureDefault
theorem cex_spec_example_rejected :
    ruleAccepts exampleMode exampleArgumentIsCopy ≠ exampleClaimsAccepted ∧
    implAccepts exampleMode exampleArgumentIsCopy = false
theorem cex_user_reference_names_not_accepted :
    userReferenceText.filter (fun n => !acceptedText.contains n) =
      ["find_from", "rfind", "try_from_utf8_slice"]
```

```text
let lemma_cex_default_writes_flags ()
  : Lemma (writes_flags impl_default <> doc_numerics_default_writes_flags)
let cex_spec_example_rejected (claim: claimed_valid)
  : Lemma (rule_accepts Unqualified false <> claim /\ impl_accepts Unqualified false == false)
let witness_const_eval_4 ()
  : Lemma (rejected_names user_reference_text == ["find_from"; "rfind"; "try_from_utf8_slice"])
```

欠陥 1 では、`docs/language.md:116` の記述が実装の既定と一致すること（`default_matches_cli_chapter`）と、既定のモードが書くフラグが健全であること（Lean の `interval_flags_sound` は 3 bit の型の区間と値の組の全部、`unit_loop_ok` は 5 bit の型の始点と終点の組の全部、`narrow_loop_ok` は 8 bit の型の中の 4 bit のカウンターの始点と終点の組の全部。F* の `lemma_flag_add`・`lemma_flag_sub`・`lemma_flag_mul` は幅を限定しない整数）が証明されています。欠陥 2 では実装の受理の判定が `docs/language.md:2614-2628` の規則と一致すること（`impl_refines_ownership_rule`）と `own 'a` の形が受理されること（`own_identity_accepted`）、欠陥 3 では `docs/language.md:1212` の 22 個の名前がどれも `qualified_const_callee` の行にあること（`language_spec_text_is_accepted`）が証明されています。6 つのファイルは、起票時に Lean 4.37.1 と F* で検査し直して通りました。コンパイラが実際に拒否することの証拠は、モデルではなく上の実行結果です。

## 進め方

1. **欠陥 1 の 5 文を直す**。`docs/language.md` と `docs/architecture.md` は直接編集せず、章の原稿を直して `node scripts/gen-docs.mjs` で作り直す。文面の例:
   - `docs/language/06-numerics-recursion-abi.md:37`: 「コンパイラは、オーバーフローしないと範囲から証明できた演算にだけ LLVM の `nsw`／`nuw` を書きますが（既定の `TSUZURI_RANGE_FLAGS=proven`。`off` と `audit` は書きません）、値は変わりません。」行末の `<!-- rule: NUM-002 -->` から `<!-- rule: NUM-005 -->` までのマーカーは残す。
   - `docs/architecture/03-frontend-and-types.md:628`: 「`TSUZURI_RANGE_FLAGS=off`（既定）でも」を「`TSUZURI_RANGE_FLAGS=off` でも」にする。
   - `docs/architecture/03-frontend-and-types.md:639`: 「`proven`（既定。PB44）は証明のある命令にフラグを書きます。`off` はフラグを書かず、PR02 より前と byte 単位で同じ IR です。」の順にする。「PR02 より前と byte 単位で同じ」は `off` についての記述として残す（起票時には、PR02 より前のコンパイラと比べていない）。
   - `docs/architecture/05-llvm-wasm-and-abi.md:3`: 「既定の `proven` がその命令に書き、`off` と `audit` は 1 つも書きません（「整数の範囲証明」）。」
   - `docs/benchmarks.md:156`: 「一方、汎用的な整数範囲証明による算術 `nsw` / `nuw` フラグ付与（PR02）は、PB44 から既定（`TSUZURI_RANGE_FLAGS=proven`）で有効です。」PB44 のチケットに、既定を変えたことによる速度の計測値はない。新しい計測をしないかぎり、速くなったとは書かない（`AGENTS.md` の Development policy）。
2. **欠陥 2 の 4 か所の例を直す**（置き換えた後のブロックは、起票時に受理されることを確認済み。結果は「現状」の欠陥 2 の表）:
   - `docs/language/01-overview-and-declarations.md:1434` を `def identity :: own 'a -> 'a = \x -> x` にする。ブロックの後（`:1444` の次）に、理由を 1 文で足す。例:「無修飾の `'a` の引数は共有借用（`ref 'a`）として渡されるので、受け取った値をそのまま返す `identity` は引数を `own 'a` と書きます。」文の末尾には、同じ章の `:1266` と同じ「Ownership / Borrowing」の節へのリンク（`#ownership--borrowing`）を付ける。同じ章の `:1481` の `let f: i32 -> i32 = identity;` は、`own 'a` の形でも受理される（起票時に `f 42` が `42` を出力することを確認）。
   - `docs/language/01-overview-and-declarations.md:1376` の `let increment = add 1i32` を、`let one = 1i32` と `let increment = add one` の 2 行にする。
   - `README.md:194` を `def identity :: own 'a -> 'a = \x -> x` にし、`README.md:196` の `let add20 = add 20` を `let twenty = 20` と `let add20 = add twenty` の 2 行にする。
   - 一時値を `let` で束縛する形にするのは、`docs/language.md:2805` が勧める書き方で、`:1451` が説明する `def add :: Add<'a> -> 'a -> 'a` のシグネチャを変えずに済むためである。`add` を `own` で受ける形にするときは `def add :: Add<'a> => own 'a -> own 'a -> 'a` と書く（`=>` を使わない形は `E1005` になる。欠陥 2 の表）。
3. **`docs/language.md:2628` の規則に ID を付け、適合性テストを足す**（`spec/README.md` の「To add a rule」の手順）。この文には今日 `spec/rules/` の規則がなく、例が規則に反しても検出できない。
   - `spec/rules/OWN.md` の末尾に、OWN の次の番号の行を足す（起票時の最後は OWN-037。[GA83](GA83-destructuring-let-ref-rvalue-and-own-034-wording.md) など同じ時期のチケットが先に番号を使ったら、その次）。文の例（200 文字）: ``A `def` that returns an unqualified type-variable parameter by value MUST require `Copy` of the argument type at each call (E1005 otherwise), and an `own 'a` parameter MUST accept a non-Copy argument.`` Doc の列は、ほかの OWN の行と同じ「Ownership / Borrowing」へのリンクにする（`node scripts/check-spec.mjs --link docs/language.md "Ownership / Borrowing"` が出力する）。
   - `tests/conformance/OWN/` に次の 4 個を足す（ファイル名は `<ID>-<語>.tz`。例: `<ID>-type-variable-returned-by-value-needs-copy.tz`）。起票時に、4 個を別の作業ディレクトリに置いて `node scripts/conformance.mjs target/debug/tsuzuri --root <作業ディレクトリ>` を実行し、4 個とも通ることを確認した（`stdout` の期待は native で実行される）。末尾の 2 行は `// rule: <ID>` と下の `// expect:` の行である。
     - 1 行目が `def identity :: 'a -> 'a = \x -> x`、空行、`let text = identity "owned"`、`text.length` のプログラム。`// expect: check-error E1005 line=3 kind=no_instance message "Copy<string>"`
     - 1 行目が同じで、空行、`let a = identity 42`、`let b = identity (1, 2.5)`、`$"{a} {b}"` のプログラム。`// expect: stdout "42 (1, 2.5)\n"`
     - 再現 2a の 1 行目を `own 'a` の形に、10 行目を `$"{apply identity n} {text}"` に替えたプログラム（手順 2 で直した言語仕様のブロックと同じ定義）。`// expect: stdout "42 owned\n"`
     - 再現 2b を手順 2 のとおりに直し、最後の行を `$"{integer} {decimal} {text}"` に替えたプログラム（直した `README.md` のブロックと同じ定義）。`// expect: stdout "42 0.3 こんにちは\n"`
   - `docs/language/03-types-and-memory.md:120` のマーカーの行（`docs/language.md:2612`）に `<!-- rule: <ID> -->` を足す。`node scripts/check-spec.mjs --write` で Tests の列と `spec/README.md` の表を更新し、`node scripts/gen-docs.mjs` で `docs/language.md` を作り直す。
4. **Tsuzuri-Reference の一覧から 3 つの名前を削る**（`tsuzuri-docs` のプルリクエスト）。`docs/expressions/bindings-and-values.md:322` の「`String`／`Utf8String` の読み取り・変換関数（…）」から `find_from`、`rfind`、`try_from_utf8_slice` を除き、名前の集合を `docs/language.md:1212` の 22 個と同じにする。`TSUZURI_BIN=<tsuzuri> TSUZURI_REPO=<tsuzuri-lang> node scripts/check-docs.mjs docs/expressions/bindings-and-values.md` で確かめる。`docs/language.md` のこの行は変えない。
5. **一覧の食い違いを検出する検査を `scripts/check-cli-docs.mjs` に足し、単体のケースを `tests/check_cli_docs.mjs` に足す**:
   - 文章から「`` `String`／`Utf8String` の読み取り・変換関数（ ``」に続くかっこの中の、バッククォートで囲んだ名前を取り出す関数を export する。句が見つからないときは `null` を返す。起票時に、正規表現 ``/`String`／`Utf8String` の読み取り・変換関数（([^）]*)）/`` と ``/`([a-z0-9_]+)`/g`` で、言語仕様の行から 22 個、Tsuzuri-Reference の行から 25 個が取れ、差が上の 3 つになることを確認した。
   - `--reference-dir` があるとき、`std` の検査（`runChecks` の最後の分岐、`scripts/check-cli-docs.mjs:253-260`）で、`docs/language/01-overview-and-declarations.md` の名前の集合にない名前が `<reference>/docs/expressions/bindings-and-values.md` にあれば、名前ごとに 1 件のメッセージを出す。どちらかの文章で句が見つからないときも 1 件のメッセージを出す（文面を変えたときに、検査が動かなくなったことが分かるようにする）。
   - `tests/check_cli_docs.mjs` に、偽の 2 つの文章で次の 3 ケースを足す: 同じ一覧ならメッセージなし、Reference に `rfind` を足すと `rfind` を名指しするメッセージが 1 件、句のない文章ではメッセージが 1 件。
   - 手順 4 より前の `tsuzuri-docs` に対して `node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri --only std --reference-dir ../tsuzuri-docs` が 3 件（`find_from`、`rfind`、`try_from_utf8_slice`）で失敗し、手順 4 の後で通ることを確かめる。
6. **検証する**: `node scripts/gen-docs.mjs --check`、`node scripts/check-spec.mjs`、`node scripts/check-spec.mjs --require-markers`、`node scripts/conformance.mjs target/debug/tsuzuri --rule <ID>`、`node tests/check_cli_docs.mjs`、`node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri --reference-dir ../tsuzuri-docs`、`node scripts/check-pr-ready.mjs` を実行する。`src/` と `std/` は変えないので、Rust のテストの結果は変わらない。プルリクエストの説明に、`tsuzuri-docs` のプルリクエストへのリンクを書く。

## 受け入れ条件

- [ ] ``rg -n '既定は書かない|off`（既定）|既定の `off`|フラグ付与（PR02）.*デフォルト無効' docs/ README.md`` が何も出力しない（起票時は 9 行: 5 文と、生成されたファイルの 4 行）。
- [ ] 手順 1 の文面を使った場合、``rg -n '既定の `TSUZURI_RANGE_FLAGS=proven`' docs/language.md``、``rg -n '`proven`（既定。PB44）|既定の `proven`' docs/architecture.md``、`rg -n 'TSUZURI_RANGE_FLAGS=proven' docs/benchmarks.md` がそれぞれ 1 行以上を出力する（起票時は 3 つとも 0 行）。文面を変えた場合は、欠陥 1 の表の 5 か所が既定を `proven`（`tsuzuri --help` の `(default: proven)` と同じ）と書いていることを確かめる。
- [ ] 直した後の `docs/language.md` の「多相関数と型クラス」のブロック（起票時の `:1434-1443`）を `Main.tz` にすると、`tsuzuri check Main.tz` が終了コード 0 で、`tsuzuri run Main.tz -O0` と `-O3` が `42` を出力する。
- [ ] 直した後の `docs/language.md` の「匿名関数と捕捉」のブロック（起票時の `:1371-1377`）に空行と `answer()` を足した `Main.tz` で、`tsuzuri check Main.tz` が終了コード 0 で、`tsuzuri run Main.tz -O0` と `-O3` が `42` を出力する。
- [ ] 直した後の `README.md` の「関数の宣言と型シグネチャ」のブロック（起票時の `:192-200`）を `Main.tz` にすると、`tsuzuri check Main.tz` が終了コード 0 で、`tsuzuri run Main.tz -O0` と `-O3` が `42` を出力する。
- [ ] `node scripts/conformance.mjs target/debug/tsuzuri --rule <ID>` が手順 3 の 4 個のテストで通り、`node scripts/check-spec.mjs` と `node scripts/check-spec.mjs --require-markers` が通る。
- [ ] `tsuzuri-docs` で `rg -n 'find_from|rfind|try_from_utf8_slice' docs/expressions/bindings-and-values.md` が何も出力せず（起票時は 322 行目の 3 個）、`TSUZURI_BIN=<tsuzuri> TSUZURI_REPO=<tsuzuri-lang> node scripts/check-docs.mjs docs/expressions/bindings-and-values.md` が通る。
- [ ] `node tests/check_cli_docs.mjs` が手順 5 の 3 ケースを含めて通る。`node scripts/check-cli-docs.mjs --bin target/debug/tsuzuri --reference-dir ../tsuzuri-docs` が、手順 4 の前の `tsuzuri-docs` では 3 件で失敗し、手順 4 の後では通る。
- [ ] `node scripts/gen-docs.mjs --check` と `node scripts/check-pr-ready.mjs` が通る。
- [ ] `git diff --stat origin/main -- src std` が何も出力しない（コンパイラと std を変えていない）。再現 1 の `default.ll` は `proven.ll` と同一のままで、再現 3a は `E1026` のままである。

## 対象外

- `RangeFlags::DEFAULT` と、フラグを付ける規則の変更。既定を `proven` にしたのは [PB44](../_perfs/_completed/PB44-retire-legacy-utf16-string-mode-and-enable-proven-range-flags.md) の決定で、既定のモードが書くフラグの健全性は「形式モデルでの反例」に書いたとおり証明されています。範囲の事実による境界検査の省略の欠陥は [GA62](_completed/GA62-ranges-flow-cfg-soundness.md) と [GA68](_completed/GA68-ranges-flow-facts-after-own-assignment.md) が扱います。
- `Int.checked_lcm` の `i128`・`i128u` が `--backend fast` で `E2002` になる問題（[GA87](GA87-checked-lcm-i128-fast-backend-e2002.md)）。
- サフィックスのない数値リテラルの型が記述順で決まる問題（[GA82](_completed/GA82-unsuffixed-literal-group-typing-order.md)）。
- `ref <rvalue>` の一時値の寿命と OWN-034 の文の食い違い（[GA83](GA83-destructuring-let-ref-rvalue-and-own-034-wording.md)）。このチケットが扱う一時値の規則は、`docs/language.md:2805` の部分適用の例の書き方だけです。
- `String.find`・`String.rfind`・`String.split`・`String.replace` を `const def` から呼べるようにする変更。言語の機能追加で、`docs/language.md:1212` の変更と承認が要ります。
- 呼ぶ経路が見つからない `src/const_machine.rs` の 5 つの arm と、`is_const_builtin`・`builtin_arg_position` の対応する行の削除。誤った結果を出さず、上の機能追加をするなら使うコードなので、その判断と一緒に扱います。`Utf8String.__from_valid_slice`（`:4057`）と `Utf8String.__from_valid_bytes`（`:4001`。公開の `from_bytes`・`from_slice` と共有）の arm も同じ状態に見えますが、起票時にはプログラムで確かめていません。
- コンパイル時評価のほかの欠陥（[GA78](_completed/GA78-const-utf8string-of-str-lone-surrogate.md)、[GA79](_completed/GA79-const-eval-vec-holding-locals-false-e1026.md)）。
- `docs/language.md` と `README.md` の `text` のコードブロックをコンパイルして検査する仕組み。`docs/language.md` には断片のブロックが多く、対象の選び方を決める必要があるので、別のチケットで扱います。
- `TSUZURI_DROP_PLAN` などほかの環境変数の既定を、文書と `tsuzuri --help` で照合する検査。欠陥 1 の 5 文は 5 通りの書き方で既定を述べていて、決まった表記の照合では見つけられません。
- `_perfs/README.md:664` など、過去の時点の記録として書かれた台帳の文。
