# PR86: 型の性質を調べる処理が、同じ型を経路の数だけ調べ直し、型が 1 段深くなるごとに `tsuzuri check` の時間が 2 倍近くになる

| 項目 | 内容 |
| --- | --- |
| ID | PR86 |
| 分類 | 性能（コンパイル時間。型の走査の結果を記憶していない） |
| 優先度 | P2（ふつうの API の型では関数 1 個あたり 1〜2 ミリ秒の無駄で、同じ型を 2 回使う段が 20 を超えると秒単位になる。検査の結果は正しい） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A04・A28・PB04・PB08 |
| 親 | [PW18](PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（型の形と深さを変えて `check` の時間を測って見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、LLVM 23.1.8。修正は試していない） |
| 承認 | 不要（判定の結果は変わらない） |
| 影響 | `check`・`build`・`run`・`test` と、エディターの診断。型の入れ子が深いレコードとユニオンを読む関数 |
| 主な影響ファイル | `src/check.rs`（`Type::is_copy`、`needs_drop`、`carries_loans`、`holds_wide_vector`、`can_capture`、`can_send`、`CheckedRecord`、`CheckedUnion`）, `src/ownership.rs`（`owned`）, `src/ownership/checker_body.rs`（`is_copy`）, `src/recursive.rs`（`Cache`） |
| 再現 | 「現状」を参照 |

## 現状

時間は、`/usr/bin/time -l tsuzuri check Main.tz` の CPU 時間と命令数です。最初の実行は `target` へのキャッシュの書き込みを含むので、2 回目の実行の値を書いています。ほかの処理が動いているマシンで測ったので、桁と増え方だけを見てください。

- 再現プログラム（`Main.tz`。23 個の型と、2 つの長さを読む関数が 1 つ）:

```text
record P0 { name: string }
record P1 { a: Vec<P0>, b: Vec<P0> }
record P2 { a: Vec<P1>, b: Vec<P1> }
record P3 { a: Vec<P2>, b: Vec<P2> }
record P4 { a: Vec<P3>, b: Vec<P3> }
record P5 { a: Vec<P4>, b: Vec<P4> }
record P6 { a: Vec<P5>, b: Vec<P5> }
record P7 { a: Vec<P6>, b: Vec<P6> }
record P8 { a: Vec<P7>, b: Vec<P7> }
record P9 { a: Vec<P8>, b: Vec<P8> }
record P10 { a: Vec<P9>, b: Vec<P9> }
record P11 { a: Vec<P10>, b: Vec<P10> }
record P12 { a: Vec<P11>, b: Vec<P11> }
record P13 { a: Vec<P12>, b: Vec<P12> }
record P14 { a: Vec<P13>, b: Vec<P13> }
record P15 { a: Vec<P14>, b: Vec<P14> }
record P16 { a: Vec<P15>, b: Vec<P15> }
record P17 { a: Vec<P16>, b: Vec<P16> }
record P18 { a: Vec<P17>, b: Vec<P17> }
record P19 { a: Vec<P18>, b: Vec<P18> }
record P20 { a: Vec<P19>, b: Vec<P19> }
record P21 { a: Vec<P20>, b: Vec<P20> }
record P22 { a: Vec<P21>, b: Vec<P21> }

def size :: ref P22 -> i64 = \p -> p.a.length + p.b.length

def main :: unit -> i32 = \() -> 0
```

- 実際の結果: 正しく受理されますが、段の数を n（上は 22）として、次のように増えます。

| n | 命令数 | CPU 時間 |
| --- | --- | --- |
| 18 | 0.75 G | 0.08 秒 |
| 20 | 1.76 G | 0.15 秒 |
| 22 | 5.72 G | 0.40 秒 |

関数 `size` を消した n = 22 のプログラムの 0.44 G を引くと、n = 20 から 22 の 2 段で約 4 倍です。関数が型の値を読むたびに、この時間が加わります。
ふつうの型でも差が出ます。コンテナーの配置を表す 16 個のレコード（`Cluster`、`Deployment`、`Job`、`Container` など。2 倍ずつ増える形ではない）と、`Cluster` のフィールドの長さを 3 つ読む関数 200 個のプログラムは 3.02 G 命令で 0.35 秒、`Cluster` を短いレコードに変え、同じ関数を書いたプログラムは 0.59 G 命令で 0.09 秒です。

- 期待する結果と根拠: 1 つの型は 1 回だけ調べれば足ります。上の型は、`docs/language/01-overview-and-declarations.md` の「型展開の最大深度 128、名前付き具象型の上限 4096 件の制限も厳格に維持されます。」の範囲内です。仕様は `check` の時間を約束していません。
  コンパイラーの中では、`src/check.rs` の `carries_loans_beside_owned_functions` のコメント（1113 行から）が、「The walk visits each type once (`stored_all_closed`), so types that share parts are not walked again for every path to a part」という規則を書いています。
- 原因（行番号は HEAD `53d32133` のもの）: 次の関数は、`record_fields_all`（1756 行）と `union_payloads_all`（1800 行）を通して、フィールドとペイロードの型ごとに自分自身を呼び、答えを記憶しません。そのため、呼び出しの数は型の数ではなく、型の木の経路の数になります。
  - `src/check.rs`: `is_copy`（768 行）、`needs_drop`（806 行）、`carries_loans`（1087 行）、`holds_wide_vector`（1155 行）、`can_capture`（1280 行）、`can_send`（1369 行）
  - `src/ownership.rs`: `owned`（1749 行。関数の結果が借用を持たないことを調べる `closed` が、式ごとに呼ぶ）
  - `src/ownership/checker_body.rs`: `Checker::is_copy`（476 行）と `require_copy`（503 行。どちらも、型引数のあるレコードとユニオンのフィールドをたどる）
  - `src/check/checker_expr.rs`: `is_known_copy` のレコードとユニオンのアーム（13384〜13389 行）
  - `src/self_tail.rs`: `is_function_carrier`（555 行）

  どれも、先頭の `types.recursive(self)`（`src/recursive.rs` の 305 行）で、再帰的な型だけを、型ごとに 1 回だけ調べる走査に回します。`recursive` 自身は宣言ごとの `Cache` に答えを持ちますが、経路の数だけ `Mutex` をロックして表を引くので、これも時間を増やします。
- 見つけ方: 型の形を 71 種類、深さを 4〜24 段で変えて測りました。原因はソースで直接確かめられるので、付録はありません。

## 進め方

1. `CheckedRecord` と `CheckedUnion` に、`recursive: recursive::Cache` と並べて、型引数をキーにした答えの表 `facts` を足します。値は、`src/check.rs` の 6 個の関数と `owned` のそれぞれについて「未計算・偽・真」を表すビットです。
   `TypeContext` に `remembered(ty, fact, compute)` を足し、レコードとユニオンでは、表に答えがあればそれを返し、なければ `compute` の結果を入れます。ほかの型（配列、タプルなど）は、今のとおりその場で計算します。`types.recursive(self)` の呼び出しは `compute` の中へ移します。
   - ロックは、表を読む間と書く間だけ持ちます。計算の間は持ちません（`Cache` のコメントの規則。同じ型を 2 つのスレッドが計算しても、答えは同じ）。
   - `Debug` の出力には `facts` を出しません。検査済みモジュールのダンプの比較（PB04）が、計算の順序で変わらないようにするためです。
2. **`user_drop` が決まる前の答えを残さないこと**: `is_copy`・`needs_drop`・`can_capture` は `user_drop` を読みます。この印は、`Drop` の `instance` を集めた後、`src/check.rs` の 7511〜7517 行で付きます。印を付けるループの直後に、すべての宣言の `facts` を空にします。空にしないと、それより前に聞かれた型が「`Drop` なし」のまま残り、値が複製されて `Drop.drop` が 2 回呼ばれます【推定】。
3. `Checker::is_copy`（所有権検査）と `is_known_copy` は、型変数の答えが関数の制約で変わるので、そのままでは記憶できません。型引数に型変数も推論変数も含まれないときだけ `Type::is_copy` へ回し、含むときは今の走査を残します。`require_copy` は、型引数に型変数が含まれなければ足す制約がないので、走査せずに `false` を返します。
4. `is_function_carrier` は、`carries_loans` が偽のフィールドで止まります。手順 1 で `carries_loans` が速くなった後も残るのは、関数値のフィールドを持つ型だけなので、変えません。
5. 別の案は、6 個の関数を `stored_all_closed` で書き直すことです。経路の数の問題はなくなりますが、変数を 1 つ読むたびに、到達できる型を全部たどります。上の 16 個のレコードのようなふつうの型で遅いままなので、表を既定案にします。
6. 回帰テストを `src/recursive.rs` の単体テストに足します。`P0`〜`P40` の型で 6 個の関数と `owned` を呼び、終わることと値を確かめます（今の規則では終わらない）。`Drop` の `instance` を持つレコードをフィールドに持つ型で、`is_copy` が偽、`needs_drop` が真になることも確かめます。

利用者から見える動作は変わらないので、仕様と `tsuzuri-docs` は変えません。

## 受け入れ条件

- [x] 段の数を 40 にしたプログラムの `tsuzuri check` が受理して終わり、命令数が、関数 `size` を消したプログラム（今は 0.87 G）の 2 倍以内である（手元で測る。CI の合否にはしない）。
- [x] `src/recursive.rs` の新しい単体テストが通る。
- [x] 次のプログラムは、今と同じく `let c = take a` の `a` で `E1012` になり、最後の 3 行（`instance`）を消すと受理される。`Handle` のフィールドは `i64` だけなので、`is_copy` の答えは `Drop` の `instance` だけで決まる。

```text
record Holder { h: Handle, n: i64 }
record Handle { id: i64 }
def take :: own Holder -> i64 = \h -> h.n
def main :: unit -> i32 = \() ->
    let a = Holder { h: Handle { id: 7 }, n: 1 }
    let b = take a
    let c = take a
    do! IO.puts (str (b + c))
    0
instance Drop<Handle> {
    fn drop h = ()
}
```

- [x] `examples/` と `benchmarks/` の `Main.tz` の `--emit llvm -O0` の出力が、修正の前後で変わらない。
- [ ] `cargo nextest run --locked --workspace` が通る（Lane B では T0/T1 の対象テストのみ実行し、全体は CI で実行）。

## 対象外

- 同じ型を破棄するコードが経路の数だけ出力されること（PR85）。
- 型の深さや名前付きの型の数の上限の変更。

## 実装と検証（2026-12-26）

### 実装内容

- `src/recursive.rs`: `TypeFact`（`IsCopy`、`NeedsDrop`、`CarriesLoans`、`HoldsWideVector`、`CanCapture`、`CanSend`、`Owned`）の 2-bit 状態（未計算・偽・真）を保持する `Facts`（引数なし宣言用の `AtomicU16` と、ジェネリック具象引数用の `Mutex<BTreeMap<Box<[Type]>, u16>>`）および `TypeContext::remembered` を追加した。ロックは読み書きの間だけ保持し、計算中は保持しない。`Debug` 出力はキャッシュ内容を含めず固定文字列 `"Facts"` にした。
- `src/check.rs`:
  - `pub(crate) mod recursive;` として `ownership.rs` から `TypeFact` を参照可能にした。
  - `CheckedRecord` と `CheckedUnion` に `pub(crate) facts: recursive::Facts` を追加し、`classes.drop_heads()` で `user_drop` を設定した直後に全レコード・ユニオンの `facts` を `clear()` する処理を追加した。
  - `Type::contains_var_or_infer`（クローンなしの読み取り専用判定）を追加した。
  - `is_copy`、`needs_drop`、`carries_loans`、`holds_wide_vector`、`can_capture`、`can_send` を `types.remembered` でメモ化し、`types.recursive(self)` の呼び出しを `compute` クロージャ内に移した。
- `src/ownership.rs`: `owned` を `pub(crate)` にし、`TypeFact::Owned` でメモ化した。
- `src/ownership/checker_body.rs`: `Checker::is_copy` で型引数に型変数・推論変数・`Partial`・`Application` を含まないレコード／ユニオンを `types.recursive` より前に `Type::is_copy` へ委譲した。`require_copy` では、同様の引数なし・具象引数のみのレコード／ユニオンを走査せずに `false` を返すようにした。
- `src/check/checker_expr.rs`: `is_known_copy` で、型引数に型変数・推論変数・`Partial`・`Application` を含まないレコード／ユニオンを `types.recursive` より前に `Type::is_copy` へ委譲した。
- `src/check/ffi_objc_com.rs`、`src/newtype.rs`、`src/soa.rs`: `CheckedRecord` 構築箇所に `facts: Default::default()` を追加した。
- `src/recursive.rs`（単体テスト）: `type_facts_memoize_deep_dags_and_respect_user_drop` を追加し、`P0`〜`P40` の 7 種の判定と `Debug` 出力不変性、および `Drop<Handle>` 有無での `Holder` の `is_copy`・`needs_drop`・`can_capture` を検証した。

### 計測結果（dev profile `opt-level = 1`、macOS arm64、`/usr/bin/time -l ./target/debug/tsuzuri check Main.tz` の 2 回目実行）

| 入力 | 修正前 命令数 | 修正前 real / user | 修正後 命令数 | 修正後 real / user |
| --- | ---: | ---: | ---: | ---: |
| `n18_size` | 929,272,715 | 0.08s / 0.10s | 513,995,560 | 0.05s / 0.07s |
| `n20_size` | 2,206,365,669 | 0.17s / 0.19s | 543,160,300 | 0.05s / 0.07s |
| `n22_size` | 7,230,716,305 | 0.81s / 0.57s | 576,724,855 | 0.06s / 0.07s |
| `n22_nosize` | 539,014,562 | 0.05s / 0.07s | 539,383,891 | 0.05s / 0.07s |
| `n40_size` | 未計測（指数時間） | – | 1,160,692,436 | 0.11s / 0.13s |
| `n40_nosize` | 1,052,861,904 | 0.10s / 0.11s | 1,051,535,080 | 0.10s / 0.12s |

`n40_size / n40_nosize` = `1.104x`（受け入れ基準 2.0x 以内）。

### 検証コマンドと結果

- `cargo fmt --all -- --check`: 成功
- `cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功
- `cargo test --locked --lib recursive::tests`: 5 passed; 0 failed
- `cargo build --locked`: 成功
- `Drop<Handle>` あり: `let c = take a` の `a` で `E1012`（終了コード 1）、なし: 終了コード 0
- `examples/` と `benchmarks/` の `Main.tz` 全 62 件（成功 55 件・`diag` コーパス意図的失敗 7 件）の `--emit llvm -O0` SHA-256 差分: 一致（`LLVM_IR_IDENTICAL`）
- `cargo nextest run --locked --test suite_ownership --no-fail-fast`: 505 passed; 0 failed; 1 skipped（371.37s、並列レーン競合下）

### チケットから外れた判断

- `Facts` に非ジェネリック宣言用の `AtomicU16` スロットを追加し、`P0`〜`P40` のような引数なしレコード／ユニオンで `Mutex` ロックとキー割り当てを避けた。
- `CheckedRecord` の構築箇所が `src/newtype.rs`（2 箇所）と `src/soa.rs`（1 箇所）にも存在したため `facts: Default::default()` を追加した。
- `Debug` 出力は `#[derive(Debug)]` を維持したまま `impl Debug for Facts` で固定文字列 `"Facts"` を出力し、クエリ順序や中身に依存しないようにした。
- 仕様および `tsuzuri-docs` は変更なし。

### 変更したファイル

- `src/recursive.rs`
- `src/check.rs`
- `src/check/checker_expr.rs`
- `src/check/ffi_objc_com.rs`
- `src/ownership.rs`
- `src/ownership/checker_body.rs`
- `src/newtype.rs`
- `src/soa.rs`
- `_perfs/_completed/PR86-type-walks-without-memo.md`（`_perfs/` から移動）
