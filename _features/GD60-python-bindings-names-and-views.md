# GD60: `--emit bindings-py` が、テンソルのビューとハンドルを一緒に受け取る `export def` でインポートできないモジュールを、フィールド `__x` と `tz__x` を持つレコードで属性が 1 つ足りないクラスを出力する

| 項目 | 内容 |
| --- | --- |
| ID | GD60 |
| 分類 | 不具合（生成コード。インデントの誤りと、名前の衝突） |
| 優先度 | P2（A: モデルのハンドルとテンソルを受け取るごく普通のシグネチャが 1 つあると、モジュール全体をインポートできない。B: 名前の組が不自然なので、単独では P3） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | E13・NC14・NS02 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（1 つの export の引数の型の組と、レコードのフィールド名を列挙して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Python 3.9。「進め方」1・2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（生成されたモジュールを、文書のとおりに使えるようにする） |
| 影響 | `--emit bindings-py`（`--trap-mode return` の有無によらない）。C ヘッダー、共有ライブラリ、ほかの言語のバインディングは正しい |
| 主な影響ファイル | `src/bindings_native.rs`（`python_export`、`python`、`python_name`）, `tests/bindings.rs`, `tests/host_bindings.mjs` |
| 再現 | 「現状」を参照 |

## 現状

行番号は HEAD `53d32133` のものです。

### A. テンソルのビューとハンドルを一緒に受け取ると、`IndentationError` になる

- 再現プログラム（`Main.tz`）:

```text
extern type Model

export def scale :: i64 -> i64 = \n -> n * 2

export def score :: ref Model -> ref Tensor.View<f32> -> f32 = \_model view -> view[0]
```

- 実際の結果: ビルドは警告なしで成功しますが、モジュールをインポートできません。`score` と関係のない `scale` も使えません。

```text
$ tsuzuri build Main.tz --emit bindings-py -o kernel.py
$ python3 -c 'import kernel'
    raise TypeError(f"argument 0 of 'score' must be a tz_handle_4Main_5Model")
    ^
IndentationError: expected an indented block
```

  生成された `score` は次のとおりです。`if` の本体と、2 つ目の `if` のインデントが足りません。

```text
        try:
            if not isinstance(arg0, tz_handle_4Main_5Model):
            raise TypeError(f"argument 0 of 'score' must be a tz_handle_4Main_5Model")
        if type(arg0.value) is not int or not 1 <= arg0.value <= _POINTER_MAX:
            raise ValueError(f"argument 0 of 'score' cannot be a null handle")
            tview1, _keep1, _clean1 = _tensor_view(arg1, "f32", "argument 1 of 'score'")
```

- 期待する結果と根拠: インポートでき、`score` を呼べるはずです。`docs/language/06-numerics-recursion-abi.md` の「生成バインディング」は、`bindings-py` について「`Maybe` は `Handle | None`・`R | None`、`ref Tensor.View<T>` は NumPy `ndarray`・`memoryview`・DLPack 0.8／1.0 CPU テンソルの任意ストライド／転置／負ストライドをゼロコピー借用し」と書いていて、組み合わせの制限はありません。
- 起きる形: `ref Tensor.View<T>` と、`H`・`ref H`・`Maybe<H>`・`Maybe<ref H>` のどれかを、同じ `export def` が受け取るとき。引数の順序と `--trap-mode return` の有無によらず、8 通りの組の 16 個のモジュールがすべて `IndentationError` になりました。ビューと、`ref R`・`Maybe<ref R>`・`ref [i64]`・`ref string`・`i64` の組は正しく動きます。ハンドルを結果として返す形も正しく動きます。
- 原因: `src/bindings_native.rs` の `python_export` は、引数を準備する Python の行を `prepare` に集めます。`Shape::Handle`（2084〜2090 行）と `Shape::NullableHandle`（2091〜2099 行）は、改行を含む 1 つの文字列を入れ、その 2 行目以降に、メソッドの本体に置くときのインデント（8 文字以上の空白）を書き込んでいます。ビューがある export では、`prepare` は `try:` の中に 12 文字の空白を付けて出力されます。空白は各文字列の先頭にしか付かないので、2 行目以降が 4 文字足りなくなります。

### B. フィールド `__x` と `tz__x` が、1 つの Python の属性になる

- 再現プログラム（`Main.tz`）:

```text
record Span { __len: i64, tz__len: i64 }

export def difference :: ref Span -> i64 = \s -> s.__len - s.tz__len

export def span :: i64 -> i64 -> Span = \a b -> Span { __len: a, tz__len: b }
```

- 実際の結果: ビルドは成功しますが、`tz_record_4Main_4Span` のコンストラクターは `(tz__len: int) -> None` です。`difference(Span(9))` は、2 つのフィールドの両方に 9 を渡して 0 を返します。`span(7, 2)` は `TypeError: __init__() takes 2 positional arguments but 3 were given` になります。
- 期待する結果と根拠: クラスは 2 つの属性を持つはずです。C ヘッダーと C# は 2 つのフィールドを区別します。`python_name` のコメント（`src/bindings_native.rs` の 1003〜1004 行）も「so no two names meet」と書いています。
- 原因: `python_name`（1005〜1015 行）は、`__` で始まる名前の前に `tz` を付けますが、`tz__` で始まる名前はそのまま返します。メソッドの名前は `unique` で重複を避けます（1985 行）。レコードのフィールドは `python_name` の結果をそのまま使います（1905 行と 1960 行）。
- 起きる形: 1 つのレコードに `__x` と `tz__x` の両方があるときだけです。予約語と、`_` で終わる名前は衝突しません。

- 見つけ方: A は引数の型の組を、B は 1,401 個のフィールド名を列挙して、生成されたモジュールを調べました。どちらも生成する文字列の誤りなので、モデルの付録はありません。

## 進め方

1. A: `prepare` の文字列には、先頭の行からの相対的なインデントだけを書くようにします（`if` の本体は 4 文字、入れ子は 8 文字）。出力するときは、文字列を行に分け、すべての行に同じ空白（通常は 8 文字、`try:` の中は 12 文字）を付けます。2 つの出力の繰り返しは、空白の幅を引数にした 1 つの関数にまとめます。`finally:` の後に置く `finish` は、いつも 8 文字の位置なので変えません。
2. B: `python` がレコードを出力するとき、属性の名前の一覧を 1 回だけ作り、クラスの宣言（1905 行）と `_to_…`（1960 行）で使います。
   - `python_name` で変わらない名前のフィールドは、その名前を必ず使う。先にすべて `taken` に入れておく。
   - `python_name` で変わる名前のフィールドは、フィールドの順に `unique(python_name(field), &taken, "_")` で決める。

   上の例では、`__len` が `tz__len_`、`tz__len` が `tz__len` になります。コンストラクターの引数の順は変わりません。
   フィールドの順に `unique` を呼ぶだけの案は採りません。属性 `tz__len` がフィールド `__len` を指し、フィールド `tz__len` は `tz__len_` になるので、属性を名前で読む利用者が、黙って別のフィールドの値を受け取るからです。
   `tz__` で始まる名前にも `tz` を付ける案も、`tz__len` だけを持つ今のレコードの属性の名前まで変わるので採りません。
   `python_name` のコメントの「so no two names meet」は、重複を避けるのはこの一覧だと分かるように直します。
3. テストを足します。
   - `tests/bindings.rs`: ビューと 4 種類のハンドルの組（引数の順序を入れ替えたものも）と、B のレコードについて、`bindings::python` の出力の行とインデントを確かめる。
   - `tests/host_bindings.mjs` の NC14 の部分: ハンドルとビューを一緒に受け取る export を足し、`python3` でインポートして呼ぶ。B のレコードも足し、2 つの値が往復することを確かめる。

## 受け入れ条件

- [ ] A の `kernel.py` をインポートでき、`library.scale(21)` が 42、`library.score(kernel.tz_handle_4Main_5Model(1), array.array("f", [1.5, 2.5]))` が 1.5 を返す。`score` の 1 つ目の引数に整数 `1` を渡すと、`TypeError: argument 0 of 'score' must be a tz_handle_4Main_5Model` になる。
- [ ] `ref Tensor.View<f32>` と `Model`・`ref Model`・`Maybe<Model>`・`Maybe<ref Model>` の 8 通りの組（引数の順序を含む）のモジュールを、`--trap-mode return` の有無の両方でインポートできる。
- [ ] B の `kernel.py` で、`Span = kernel.tz_record_4Main_4Span` とすると、`library.difference(Span(9, 4))` と `library.difference(Span(tz__len_=9, tz__len=4))` が 5 を返し、`library.span(7, 2) == Span(7, 2)` が真になる。`library.span(7, 2).tz__len` は 2 になる。
- [ ] テンソルのビューを受け取らず、フィールドの名前も衝突しないモジュール（`tests/fixtures/bindings_native` など）の `.py` の出力が、修正の前後で 1 バイトも変わらない。
- [ ] `cargo nextest run --locked --test suite_ffi` と `node tests/host_bindings.mjs target/debug/tsuzuri` が通る。

## 対象外

- C ヘッダーのマクロや typedef と同じ名前のフィールド（`NULL` など）で、C と C++ のコンパイルが失敗すること。黙って値が変わることはないので、ここでは扱わない。
