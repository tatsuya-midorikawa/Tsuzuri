# GB22: 具体的な型の `instance` に書いたメソッドが、`tsuzuri test` の折り返しの報告にもカバレッジにも入らない

| 項目 | 内容 |
| --- | --- |
| ID | GB22 |
| 分類 | 不具合（テストの報告の漏れ。利用者が書いた関数を選ぶ条件の誤り） |
| 優先度 | P2（`instance Add<Money>` のような普通のコードで、折り返しを見つける既定の検査が働かずにテストが合格し、実行していない行があるカバレッジが 100% になる。計算の値は変わらない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | A23・G18・NS05 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（カバレッジの報告と実際に実行した行を、生成したプログラムで比べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様が書いている対象に含める修正で、文書の約束を変えない） |
| 影響 | `tsuzuri test`（native の `-O0`・`-O3`、`--backend fast`、wasm32）、`build`・`run` の `--overflow-report`、`tsuzuri test --coverage` |
| 主な影響ファイル | `src/llvm_overflow.rs`（`Report::covers`）, `src/coverage.rs`（`counted`）, `tests/overflow_report.rs`, `tests/coverage.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Money { cents: i64 }

instance Add<Money> {
    fn add p q =
        Money { cents: p.cents + q.cents }
}

instance Eq<Money> {
    fn eq p q =
        if p.cents == q.cents then
            true
        else
            false
    fn ne p q =
        p.cents != q.cents
}

def plus :: Money -> Money -> Money = \p q ->
    Money { cents: p.cents + q.cents }

const MAX: i64 = 9223372036854775807

test "def" = assert ((plus (Money { cents: MAX }) (Money { cents: 1 })).cents < 0)
test "instance" = assert ((Money { cents: MAX } + Money { cents: 1 }).cents < 0)
test "equal" = assert (plus (Money { cents: 1 }) (Money { cents: 2 }) == Money { cents: 3 })
```

- 実際の結果 1（折り返しの報告）: 19 行目の `plus` の折り返しは報告され、テストは失敗します。同じ式を持つ 5 行目の `add` は報告されず、テストは合格します。`-O3`・`--backend fast`・`--target wasm32` でも同じです。

```text
$ tsuzuri test Main.tz
not ok 1 - Main def
  failure: integer overflow wrapped at ./Main.tz:19:28 (i64 add)
ok 2 - Main instance
ok 3 - Main equal
（同じ折り返しの `warning:` の行と、要約は省略）
```

- 実際の結果 2（カバレッジ）: テストは `add` と `eq` を実行しますが、報告にあるのは 19 行目だけです。実行していない 13 行目（`eq` の `else`）と 15 行目（`ne`）も出ないまま、100% になります。

```text
$ tsuzuri test Main.tz --allow-overflow --coverage out.lcov
（テストの行は省略）
coverage: 1/1 lines (100.0%), 1/1 functions
$ grep '^DA' out.lcov
DA:19,2
```

- 期待する結果: 1 では、テスト `instance` も `integer overflow wrapped at ./Main.tz:5:32 (i64 add)` で失敗します。2 では、5・10・11 行目が 1 回、13・15 行目が 0 回、19 行目が 2 回で、`4/6 lines` になります。
- 根拠: `docs/language/02-io-trap-debug-test.md` の次の文です。どちらの除外の一覧にも、利用者が書いた `instance` のメソッドはありません。
  - 「整数の折り返しの報告」: 「対象はルートパッケージのソースの関数・ラムダ・テストとファイルのトップレベルのコードの演算と `Add.add` などの直接の呼び出しで」
  - 「言語内テスト」: 「`--coverage PATH`（ネイティブのみ）は、成功したテストが実行した利用者コードの行と関数のカバレッジを lcov 形式で `PATH` へ書き出し」

- 原因（行番号は HEAD `53d32133` のもの）: `Report::covers`（`src/llvm_overflow.rs:50`）と `counted`（`src/coverage.rs:89`）は、どちらも `origin.provenance == Provenance::User` か `origin.parent` がある関数を、利用者のコードとして選びます。
  検査器は `instance` のメソッドに `$instance.N.add` という生成した名前を付けるので（`src/polymorph/classes.rs:1910`）、本体を利用者が書いていても `provenance` は `Generated` です。具体的な型の `instance` のメソッドは `parent` も持たないので、両方の条件から外れます。
  本体を利用者が書いたかどうかは `origin.user_written_body`（`src/check.rs:3049`。`deriving` と `dyn` の vtable を除く）にありますが、どちらの条件も見ていません。

- 同じ原因のほかの形: `Mul`・`Neg`・`Drop`・利用者のクラスのメソッドの本体でも、折り返しは報告されず、テストは合格します。ジェネリックな型の `instance`、クラスのデフォルトメソッド、メソッドの中のラムダは、特殊化やリフトで作った関数が `parent` を持つので、報告されます。
  `tsuzuri run --overflow-report` も、`plus` の警告だけを書き、`add` の警告を書きません。
- 見つけ方: 小さいプログラムを生成し、実行した行を `Debug.print` で記録して、カバレッジの報告と比べました。34 個を `-O0` と `-O3` で実行した 68 回のうち、16 回で `instance Add` のメソッドの行だけが欠けていました。実装の条件の抜けなので、モデルの付録はありません。

## 進め方

1. `Report::covers` と `counted` の `provenance == User || parent.is_some()` に、`|| function.origin.user_written_body` を足します。2 つの条件は同じ意味なので、`FunctionOrigin` のメソッドを 1 つ作り、両方から呼びます。`parent` の条件は、リフトしたラムダのために残します。
   `deriving` が作る具体的な型のメソッドは `user_written_body` が偽なので、今と同じく対象になりません【推定】。
2. `source_name`（`src/coverage.rs:98`）は変えません。メソッドは行だけが報告され、`FN`・`FNDA` と関数の数には入りません（「generated helpers and instance methods have none」というコメントのとおりです）。
3. 回帰テストを足します。
   - `tests/overflow_report.rs`: 上のプログラムと、`Neg`・`Drop`・利用者のクラスのメソッド。native の `-O0`・`-O3` と wasm32。
   - `tests/coverage.rs`: 上のプログラムの `DA` の行を、手で数えた値と比べる。`deriving (Eq)` だけを持つ具体的な型の宣言の行が、報告に入らないことも確かめる。

## 受け入れ条件

- [ ] `tsuzuri test Main.tz` が、既定・`-O3`・`--backend fast`・`--target wasm32` で `def` と `instance` の両方を失敗にし、`instance` の理由が `integer overflow wrapped at ./Main.tz:5:32 (i64 add)` になる。
- [ ] `tsuzuri test Main.tz --allow-overflow --coverage out.lcov` が `4/6 lines` と報告し、`DA` の行が `5,1`・`10,1`・`11,1`・`13,0`・`15,0`・`19,2` の 6 行になる。
- [ ] `Mul`・`Neg`・`Drop`・利用者のクラスの、具体的な型の `instance` のメソッドで折り返すテストが失敗する。
- [ ] 具体的な型の `deriving` のメソッドと標準ライブラリの関数は、どちらの報告にも入らない。
- [ ] `cargo nextest run --locked --test suite_numeric overflow_report::` と `cargo nextest run --locked --test suite_tooling coverage::` が通る。

## 対象外

- ジェネリックな型の `deriving` のメソッドが、特殊化した関数の `parent` のために数えられ、`record Pair<'a> { ... } deriving (Eq)` の宣言の行がカバレッジに出ること。余分な行が出る別の誤りで、このチケットの条件を足しても変わらない。
- インスタンス化されないジェネリック関数がカバレッジに出ないこと。G18 の D8 が決めた動作である。
