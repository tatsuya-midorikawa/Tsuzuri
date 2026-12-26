# GC42: 関数の型に書いた `Capture<'a>` が呼び出しで検査されず、`Rc` や `Drop` 型の値を渡しても受理される

| 項目 | 内容 |
| --- | --- |
| ID | GC42 |
| 分類 | 不具合（型検査。宣言した制約の検査の抜け） |
| 優先度 | P2（仕様が除く型の値を、警告なしに受理する。再利用可能な関数値への実際の捕捉は別に検査されるので、これだけでメモリ安全性は壊れない。例外は `Seq` で、GC79 が扱う） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | C10・PR71 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（`Seq` の状態の検査を調べる途中で見つけ、別の担当が反証を試みて、再現することを確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（宣言した制約を仕様どおりに検査する。`Capture` を満たす型の受理範囲は変えない） |
| 影響 | `Capture` を制約に書いた利用者の関数・`instance`・`class` と、std の `Seq.unfold`・`Seq.map`・`Seq.filter`・`TensorIO.with_mmap` など。検査はターゲットと最適化レベルによらない |
| 主な影響ファイル | `src/check.rs`（`CheckedFunction`、本体の検査）, `src/polymorph/specializer.rs`（`lower_node_with_sink`、`operator_call_with_sink`）, `src/check_std_template.rs`（`remap_function`）, `tests/concurrency.rs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Token { n: i64 }

instance Drop<Token> {
    fn drop self = Debug.print $"drop {self.n}"
}

def need :: Capture<'a> => own 'a -> i64 = \_ -> 1

def main :: unit -> i32 = \() ->
    do! IO.puts $"{need (Rc.new 1)} {need (Token { n: 7 })}"
    0
```

- 実際の結果: `tsuzuri check Main.tz` は何も報告しません。`tsuzuri run Main.tz` は、既定・`-O0`・`--backend fast` のどれでも `1 1` と `drop 7` を出力します。
  `Capture` を `Send` に書き換えると、`need (Rc.new 1)` の位置の `E1013` になります。`Token` の値をラムダで捕捉すると（`let f = \() -> t.n`）、`E1005` になります。

- 期待する結果と根拠: 2 つの `need` の呼び出しが、どちらも `E1005` で拒否されるはずです。
  - `docs/language/01-overview-and-declarations.md` の組み込みの型クラスの表は、`Capture` を満たす型を「排他参照、`copy` でない extern ハンドル、`Drop` 型、`Owned.Function`、`Atomic`、`Mutex` を含まない型」と定めています。表の後の文も「`Capture` 制約は、排他参照、`Drop` を実装した型、`Owned.Function`、extern ハンドル、`Copy` でない `dyn`、`Rc`、`Atomic`・`Mutex` およびそれらを含む集約値を、再利用可能な関数値へ捕捉することを静的に拒否します。」と書いています。
  - 同じ章の「多相関数と型クラス」: 「明示的にシグネチャへ記述した制約は、自動推論された制約集合へと安全に追加されます。」
  - `docs/language/05-control-and-expressions.md` の「Seq と明示的な反復」: 「（状態変数 `state` にはクロージャの通常の `Capture` 制約が適用されます）」

  宣言した `Capture` を呼び出しで検査しないと書いた文は、仕様にありません。

- 原因（行番号は HEAD `53d32133` のもの）:
  1. `Type::can_capture`（`src/check.rs` の 1280〜1346 行）には型変数の場合がなく、最後の `_ => true` が、型変数を `Capture` と判定します。
  2. `specialize_saving`（`src/polymorph/specializer.rs` の 114〜139 行）は、関数の制約を `Classes::normalize` で簡約します。`Capture<'a>` は 1 によって「満たされた」と判定され、関数の制約から消えます。その後の 184〜237 行のループは、残った制約だけを、呼び出しの位置を付けて呼び出し元へ伝えます。`Send<'a>` は、ここで `need (Rc.new 1)` の位置のエラーになります。
  3. ジェネリック関数の制約は、特殊化でもう一度検査されます（`instantiate_body` の 2891〜2900 行）。そのときには、`Capture<'a>` は残っていません。

  `Type::can_send` は、同じ理由で型変数を偽と判定します（`src/check.rs` の `Self::Variable(_)` の場合。コミット `12ebbb8e`）。`can_capture` には、この変更がありません。ラムダの捕捉と部分適用の引数は、`captures`（`src/polymorph.rs` の 4701 行）が、特殊化の後の具体的な型でもう一度検査します。

- 同じ原因のほかの形: どれも受理されます。

| コード | 渡した型 |
| --- | --- |
| `need (ref mut n)`、`need (Mutex.create 1i64)`、`need (Atomic.create 1i64)`、`need (Owned.function (\() -> 1i64))` | 排他参照、`Mutex`、`Atomic`、`Owned.Function` |
| `let f: Rc<i64> -> i64 = need`、`Rc.new 1i64 \|> need` | `Rc` |
| `outer (Rc.new 1)`（`def outer :: own 'a -> i64 = \x -> need x`） | `Rc` |
| `need (x, Rc.new 1i64)`（`x` は型変数 `'a` の値） | `Rc` を持つタプル |
| `Seq.unfold f (Rc.new 1, 3)`、`Seq.map f (Seq.once (Rc.new 1))`、`Seq.filter p (Seq.once (Rc.new 1))` | `Rc` を持つ状態と要素 |
| `need_box (Rc.new 1i64)`（`def need_box :: Capture<Box<'a>> => own 'a -> i64 = \_ -> 1`、`record Box<'a> { value: 'a }`） | `Rc` を持つレコード |

`instance` の文脈と `class` の superclass に書いた `Capture` も、ジェネリック関数を通すと検査されません。次のプログラムは受理され、`1` を出力します。`main` から `Keep.Keep.keep (Box { value: Rc.new 1i64 })` を直接呼ぶと、その位置の `E1005` になります。

```text
// Keep.tt
class Keep<'a> {
    def keep :: own 'a -> i64
}

// Main.tz
record Box<'a> { value: 'a }

instance Capture<'a> => Keep.Keep<Box<'a>> {
    fn keep _self = 1
}

def through :: own 'a -> i64 = \x -> Keep.Keep.keep (Box { value: x })

def main :: unit -> i32 = \() ->
    do! IO.puts $"{through (Rc.new 1i64)}"
    0
```

文脈の代わりに `class Capture<'a> => Keep<'a>` と書いた形と、`instance Capture<'a> => Eq<Box<'a>>` の `==` を `through` の中で使う形も、同じように受理されます。`through` の本体の制約 `Keep<Box<'a>>` は、`Capture<'a>` へ簡約されてから消え、特殊化でメソッドの実装を選ぶとき（`lower_node_with_sink` の 3437〜3492 行、`operator_call_with_sink` の 3759〜3768 行）には、文脈をもう一度検査しないためです。

`IO.pure (Rc.new 1)` は、`IO.pure` のラムダが値を捕捉するので、今も `E1005` です。ただし、位置は利用者の呼び出しではなく `std/IO.tc:11:68` になります。

- 見つけ方: `Seq` の状態の `Capture` の検査を仕様と照らし合わせ、制約を宣言した小さいプログラムを `Capture`・`Send`・`Sync`・`Copy`・利用者のクラスで比べました。受理されたのは `Capture` だけです。モデルの反例ではなく実行で見つけたので、付録はありません。

## 進め方

1. 宣言した `Capture` を、特殊化のときに、呼び出しの位置で検査します。
   - `CheckedFunction` にフィールド（例: `declared_captures: Vec<Constraint>`）を足し、本体の検査（`src/check.rs` の 10151 行で `scheme.constraints` を写す場所）で、クラスが `Capture` のものだけを入れます。`Classes::normalize` には通しません。ほかの `CheckedFunction` の作成箇所では空にします。
   - `src/polymorph/specializer.rs` の `GenericFunction(id, types)` の場合（3433 行）で、`sink.request` の前に、`templates()[id]` のこの制約へ `types` を代入し、`expression.span` を付けて `Classes::validate` を呼びます。関数を値として使う形とパイプラインも、このノードを通ります。
   - `Method` の場合と `operator_call_with_sink` では、`resolved_method` が選んだ `instance` の文脈か、クラスの superclass（間接のものを含む）に `Capture` があるときだけ、`Constraint { class, ty, span: expression.span }` を `Classes::validate` に渡します。具体的な型では、文脈と superclass の `Capture` まで検査されます（直接の呼び出しが `E1005` になるのと同じ処理です）【推定】。`GenericFunction` の検査だけでは、「現状」の `Keep` のプログラムは直りません。
   - 標準ライブラリの検査済みの関数は、別の解析で使い回されます。`src/check_std_template.rs` の `remap_function`（414〜434 行）で、`constraints` と同じく、新しいフィールドのクラスの番号・型・位置を置き換えます。忘れると、std の関数だけが別のクラスの制約を検査します。
   - ラムダの捕捉から推論された `Capture` は入れません。今の `captures` の検査で足ります。
2. `can_send` と同じく、`can_capture` が型変数に偽を返す案は採りません。制約が呼び出し元へ伝わり、`instance` のメソッドと既定の実装では、文脈に宣言のない制約として `E1027` になるからです。`tzroutine` で `self` を捕捉する `instance Later<Box<'a>>` は、`Send` について今もこの `E1027` になります。`Capture` で同じことをすると、次の正しいプログラムが拒否されます【推定】。

```text
// Show.tt
class Show<'a> {
    def show :: ref 'a -> IO<unit>
}

// Main.tz
record Box<'a> { value: 'a }

instance (Display<'a>, Copy<'a>) => Show.Show<Box<'a>> {
    fn show self = IO.puts self.value
}

def main :: unit -> i32 = \() ->
    do! Show.Show.show (ref (Box { value: 5i64 }))
    0
```

3. `tests/concurrency.rs` の、`Send<'a>` を宣言した関数のテストの隣に、受け入れ条件のプログラムを足します。`Keep.tt` を使うものは、複数のファイルを渡せるテストに置きます。
4. 仕様の `Sync` の文（「`Sync<'a>` を書いたジェネリック関数は、呼び出す型ごとに再検査されます。」）の隣に、`Capture<'a>` も同じであることを書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の型クラスのページも合わせます。
5. `Capture` を宣言した関数に、満たさない型を渡して動いていたプログラムは、`E1005` になります。`tests/`・`examples/`・`benchmarks/` に該当するものがないことを、T2 の検証で確かめます。

GC79 は、`Seq.__state` に渡す型を `captures` で検査します。`Seq.of_iter` には `Capture` の宣言がないので、このチケットだけでは直りません。どちらを先にマージしてもかまいません。【推定】両方を直すと、`Seq.unfold` などのエラーの位置は、std の中ではなく利用者の呼び出しになります。

## 受け入れ条件

- [x] `tsuzuri check Main.tz` が、`need (Rc.new 1)` の呼び出しの行（10 行目）を指す `E1005`（`capture_rc_in_function_value`）になる。その呼び出しを消すと、`need (Token { n: 7 })` の `E1005`（`capture_exclusive_in_reusable_function`）になる。
- [x] 「同じ原因のほかの形」の表のコードが、どれも `E1005` になる。
- [x] 「現状」の `Keep` のプログラムと、superclass に書いた形、`==` の形が、`through` の本体の呼び出しか演算子の位置の `E1005` になる。`through 5i64` に変えた `Keep` のプログラムは、今と同じく `1` を出力する。
- [x] `let! s = IO { let! n = IO.pure 2i64; return Rc.new n }` が、今と同じく受理される（`IO { … }` の `return` は値を捕捉しない）。
- [x] `need "text"`、`need 5i64`、`need (Arc.new 1i64)`、共有参照を渡す `need (ref cell)`（`cell` は `Rc`）が受理される。
- [x] 「進め方」2 の `Show` のプログラムが、今と同じく受理され、`5` を出力する。
- [x] `IO.pure (Rc.new 1)` の `E1005` が、利用者のファイルの位置を指す。
- [ ] `cargo nextest run --locked --workspace` と、`tests/io.mjs`・`tests/computations.mjs` が通る（`tests/io.mjs`・`tests/computations.mjs` は通過。`cargo nextest run --locked --workspace` はトレイン統合時に実行）。

## 対象外

- `Seq.of_iter` と、`Seq` が隠す値の検査（GC79）。
- `instance` のメソッドの本体が要求する `Capture` を、文脈に宣言させること（`E1027`）。今は求めておらず、求めると正しいプログラムが拒否される。

## 実装と検証（2026-12-25）

- 実装:
  - `CheckedFunction` に `declared_captures: Vec<Constraint>` を追加し、`BodyCheckContext::check_one` で `scheme.constraints` のうち `Capture` のみを保存（他の生成関数構築箇所では空）。
  - `src/check_std_template.rs` の `remap_function` で `declared_captures` のクラス番号・型・位置を付け替え。
  - `Classes::validate_if_capture_required` / `mentions_capture` を追加し、`src/polymorph/specializer.rs` の `GenericFunction`（`sink.request` の前）・`Method`・`DisplayQuoted`・`operator_call_with_sink` で呼び出し位置の `Capture` 制約を再検査。スーパークラスも制約もないインスタンスでは割り当てなしの早期リターンとした。
  - `docs/language/01-overview-and-declarations.md` を更新（`docs/language.md` の再生成はトレイン統合時）。
  - `tests/concurrency.rs` に `declared_capture_is_checked_at_call_sites` を追加。
- 検証:
  - `cargo fmt --all -- --check` 通過。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings` 通過。
  - `cargo test --locked --test suite_concurrency declared_capture`（1 passed）。
  - `node tests/io.mjs target/debug/tsuzuri` 通過。
  - `node tests/computations.mjs target/debug/tsuzuri` 通過。
- 注記: `tsuzuri-docs` の型クラスページ（`Capture<'a>` の再検査・`instance` 文脈/`class` スーパークラスの記述）は別リポジトリのため同期対象として記録。`cargo nextest run --locked --workspace` および `gen-docs.mjs` はトレイン統合時に実行。
