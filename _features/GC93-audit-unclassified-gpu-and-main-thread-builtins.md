# GC93: `Gpu.map2`・`Gpu.reduce`・`Gpu.matmul` と `MainThread.after` に権限の分類がなく、`tsuzuri audit` が `used: none` と報告する。ジェネリック関数が解析されなかったことも表示されない

| 項目 | 内容 |
| --- | --- |
| ID | GC93 |
| 分類 | 不具合（権限の監査の漏れ。分類の表の更新漏れ） |
| 優先度 | P3（権限は静的な監査で、サンドボックスではない。GPU のバックエンドを選ぶプログラム全体では正しく拒否される。漏れるのは、ライブラリだけの報告と、時計を読まないタイマーである） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | E15・F09・NC13・M09・PR49 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（コンパイラのすべての組み込み関数の表の比較と、権限の使い方の列挙で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`Gpu.map2`・`Gpu.reduce`・`Gpu.matmul` と `_relaxed` に `gpu`、`MainThread.after` に `time` の権限を求める |
| 影響 | `tsuzuri audit`、権限の検査（`check`・`build`・`run`・`test`・`bench` の `E1036`）。最適化レベルには関係しない |
| 主な影響ファイル | `src/capabilities.rs`（`explicit`・`primitive`・`analyze`・`Declared`・`render_text`・`render_json`、単体テスト `every_private_builtin_is_classified`）, `src/polymorph/specializer.rs`（`generic_declarations`）, `src/gpu_devices.rs`（`DEVICE_FORMS`）, `tests/fixtures/capabilities/std-table.txt`, `tests/capabilities.rs`, `tests/audit.rs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。どのディレクトリにも `[package]`（`name`・`version`・`namespace`）だけの `Tsuzuri.toml` を置きます。

### A. `Gpu.map2`・`Gpu.reduce`・`Gpu.matmul`

- 再現プログラム（`greduce/K.tz`）:

```text
namespace Greduce

def total :: ref Gpu.Device -> ref Gpu.Buffer<i32> -> i32 = \d b -> Gpu.reduce d 0 (\x y -> x + y) b

def add :: ref Gpu.Device -> ref Gpu.Buffer<i32> -> Gpu.Buffer<i32> = \d b -> Gpu.map2 d (\x y -> x + y) b b

def product :: ref Gpu.Device -> ref Gpu.Buffer<f32> -> Gpu.Buffer<f32> = \d b -> Gpu.matmul d 1 1 1 b b
```

- 実際の結果: `tsuzuri audit greduce` は `used: none` です。同じ形の `Gpu.map` だけのライブラリは `used: gpu` になります。`greduce` を `capabilities = []` で依存にし、`Gpu.request Gpu.Backend.Metal` を呼ぶアプリケーションを `tsuzuri check` すると、3 つとも `E1036`（`package 'greduce' may not use capability 'gpu'`）になります。依存に入れる前に監査した人は、GPU を使わないライブラリだと判断します。
- 期待する結果と根拠: `used: gpu` と 3 つの地点が出るはずです。`tsuzuri-docs/docs/modules/packages.md` は、`gpu` の対象を「`Gpu.request`・`Gpu.init`・`Gpu.map` などのデバイス操作」と定めています。
- 原因: std の `Gpu.reduce` などの本体は CPU で計算する関数なので、参照をたどっても私的な組み込み関数に届きません。そのため `src/capabilities.rs` の `explicit`（683〜692 行）が、権限を名前で与えます。この一覧は `request`・`init`・`map`・`init_relaxed`・`map_relaxed` の 5 つのままで、後から足された `map2`・`reduce`・`matmul` と、それぞれの `_relaxed` がありません。同じ操作の一覧は `src/gpu_devices.rs` の `DEVICE_FORMS`（178 行）にもあり、そちらには 11 個全部があります。

### B. `MainThread.after`

- 再現プログラム（`tick/K.tz`）:

```text
namespace Tick

def later :: i64 -> unit = \ns -> MainThread.after ns (Owned.function (\() -> ()))

def other :: i64 -> unit = \ns ->
    let _t = Time.after_func ns (Owned.function (\() -> ()))
    ()
```

- 実際の結果: `tsuzuri audit tick` の `time` の地点は、6 行目の `Time.after_func` だけです。`capabilities = []` の依存にすると、`E1036` も 6 行目だけに出ます。
- 期待する結果と根拠: 3 行目にも `time` が要ります。`docs/language/04-computation-and-concurrency.md` の `MainThread.after` は「少なくとも `d` ナノ秒後に同じことをする」タイマーで、`tsuzuri-docs/docs/stdlib/sys/time.md` は「時計の読み取りやタイマー・スリープにはパッケージ権限 `time` が必要」と書いています。`MainThread` の文書（仕様のこの項目と `tsuzuri-docs/docs/stdlib/sync/mainthread.md`）は、権限について何も書いていません。
- 原因: `primitive`（479〜534 行）は、名前のない組み込み関数に `None` を返します。`time` の行には、ほかのタイマー（`Time.after_func`・`Timer.__create`・`Context.__with_timeout` など）がすべてあります。表の漏れを見つける単体テスト `every_private_builtin_is_classified`（2559 行）は、名前に `__` があるか `Bench.` で始まるものだけを調べるので、M09 が公開の `MainThread.after` を足したときに失敗しませんでした。

### C. 解析されなかったジェネリック関数

- 再現プログラム（`lib/K.tz`）:

```text
namespace Lib

def log :: ref 'a -> unit = \_ -> Debug.print "x"

def plain :: i64 -> i64 = \n -> n
```

- 実際の結果: `tsuzuri audit lib` は、注記なしに `used: none` と報告します。`tsuzuri build lib --emit tzlib` で作った `.tzlib` を渡しても同じです。`log` を呼ぶアプリケーションは、正しく `stdio` の `E1036` になります。どの instance も使わない class の既定のメソッド（`def tell :: ref 'a -> unit = \_ -> Debug.print "x"`）と、型引数を持つ instance のメソッド（`instance Tell<Box<'a>> { fn tell _ = Debug.print "x" }`）も同じです。
- 期待する結果と根拠: 解析しないこと自体は仕様です。`docs/language/01-overview-and-declarations.md` の「権限（E15）」は、検査の対象を「特殊化の後の型付き IR」の「インスタンス化したジェネリック関数」と定めています。プログラム全体では、実行されない関数を数えないので正しい結果になります。しかしライブラリを入力にしたときは、公開のジェネリック関数はすべて、利用者が呼ぶ関数です。`used: none` が「使わない」と「調べていない」のどちらなのかを、出力が示すべきです。
- 原因: `analyze` は、特殊化されなかった関数があったことを数えません。JSON の `"effects":{"declared":2` には、`module.generic_declarations`（1583 行）を使って `log` も入っています。メソッドは `generic_declarations` にも入りません（`src/polymorph/specializer.rs` の 337 行が、名前の `provenance` が `User` の関数だけを残す）。

- 見つけ方: A・B は、すべての組み込み関数について、効果の表（`src/effects.rs` の `builtin_facts`）と権限の表を突き合わせ、std の公開関数との対応を調べて見つけました。時計に届いて権限のないものは `MainThread.after` だけでした。依存パッケージの中で権限を使う形を 252 個（受理されたのは 248 個、266 地点）試し、報告の漏れはほかにありませんでした。Lean のモデルは使っていません。

## 決定事項

- **D1**（既定案）: `Gpu.map2`・`Gpu.reduce`・`Gpu.matmul` と `_relaxed` に `gpu`、`MainThread.after` に `time` を必ず求める。`Gpu.init`・`Gpu.map` と `Time.after_func` に合わせる。`Gpu.request Gpu.CpuReference` しか使わないプログラムの依存も、`Gpu.reduce` を使えば `gpu` が要るようになる（今は `Gpu.init` だけが `E1036` になり、`Gpu.reduce` は受理される）。
- D1 の代わりに `audit` の報告だけを直すと、`audit` と `check` の答えが食い違う。

## 進め方

1. A: `explicit` の `Gpu` の行を、`DEVICE_FORMS` の `public_name` から判定する形に変えます（`Gpu.` に続く名前が、一覧のどれかと同じなら `Gpu`）。操作を足したときに 2 つの一覧を直す必要がなくなります。`File.stdin`・`stdout`・`stderr` の行は残します。
2. B: `primitive` の `Time` の行に `MainThread.after` を足します。`MainThread.post` と `is_current` は時計に関係しないので、足しません。
3. B の再発を防ぐため、`every_private_builtin_is_classified` の対象を、`__` と `Bench.` の名前に加えて、`builtin_facts` の `effect` が `None` でないすべての組み込み関数に広げます。権限の要らない公開の組み込み関数は、モジュール名の一覧（`Anchor`・`Arc`・`Atomic`・`Channel`・`Com`・`Cond`・`DataChannel`・`Mutex`・`ObjC`・`Once`・`OnceValue`・`Parallel`・`Rc`・`ReceiveOnly`・`Routine`・`RwMutex`・`Semaphore`・`SendOnly`・`WaitGroup` の 19 個）と、個別の名前の一覧（`MainThread.post`・`MainThread.is_current`）で宣言します。手順 2 の後では、この 2 つの一覧と権限の表で、すべてが分類されます。`Time`・`Timer`・`Ticker`・`Context`・`MainThread`・`Os`・`Net`・`Gpu` は、モジュール名の一覧に入れません。`ObjC`・`Com` は、`extern` の宣言から `ffi` が決まるので、その理由を付けて入れます。
4. C: `generic_declarations` を作る条件を `origin.user_written_body` に変え、利用者が書いた既定のメソッドと instance のメソッドも残します。`analyze` で、そのうち特殊化された関数（`declared_name_key` で比べる）が 1 つもないものを、パッケージごとに数えます。1 つ以上のときだけ、テキストの `denied:` の行の前に `  not analysed: 1 generic function without an instance`（2 つ以上は `functions`）を、JSON の `package` の行の最後に `"not_analysed":1` を出します。`used:` の行の直後に出すと、その下に続く地点の一覧と分かれてしまいます。メソッドは `effects` の `declared` に今まで入っていないので、数えないままにします。権限の検査と終了コードは変えません。
5. テストを足します。`tests/fixtures/capabilities/std-table.txt` は、`Gpu` の 6 行が増えて 164 行になります（`std_table_file_lists_the_88_functions` の行数も直す）。`tests/capabilities.rs` に A と B、`tests/audit.rs` に C の 3 つの形（関数・既定のメソッド・instance のメソッド）のテキストと JSON を書きます。
6. `docs/language/01-overview-and-declarations.md` の「権限（E15）」の「`Gpu.request` などの明示の 5 つ」は、`File.stdin` などの 3 つが足された時点で古くなっています。数ではなく、`Gpu` のデバイス操作と `File` の標準ストリームと書きます。同じ節に C の表示を書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/modules/packages.md` の表と `audit` の説明、`tsuzuri-docs/docs/stdlib/sync/mainthread.md` の `MainThread.after` の説明も直します。

## 受け入れ条件

- [ ] `tsuzuri audit greduce` が `used: gpu` と 3 つの地点（`K.tz` の 3・5・7 行目）を報告する。`capabilities = []` の依存にすると、`Gpu.Backend.Metal` でも `Gpu.CpuReference` でも `E1036` が 3 つ出る。
- [ ] `tsuzuri audit tick` が `time: 2 sites`（3 行目の `MainThread.after` と 6 行目の `Time.after_func`）を報告し、`capabilities = []` の依存では両方が `E1036` になる。`MainThread.post` だけのパッケージは `used: none` のままである。
- [ ] `tsuzuri audit lib` とその `.tzlib` が、`not analysed: 1 generic function without an instance` を表示する。`log` を呼ぶアプリケーションの `tsuzuri audit app` では、`lib` にこの行が出ない。
- [ ] 使われない既定のメソッドだけのパッケージと、型引数を持つ instance のメソッドだけのパッケージでも、同じ行が出る。どちらでも、JSON の `"declared"` の数は今と同じである。
- [ ] `primitive` から `MainThread.after` の行を消すと、手順 3 の単体テストが失敗する。
- [ ] `cargo test --locked --lib capabilities::` と、`cargo nextest run --locked` で `capabilities` と `audit` の統合テストが通る。

## 対象外

- 特殊化されていないジェネリック関数の権限を調べること。型引数で決まる instance の呼び出し先が分からないので、数だけを表示する。
- `ObjC`・`Com` の組み込み関数の分類。`ffi` は、それらが使う `extern` の宣言から決まる。
