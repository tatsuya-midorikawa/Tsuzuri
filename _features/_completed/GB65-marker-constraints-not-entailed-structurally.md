# GB65: インスタンスの文脈に `Copy<'a>` を書いても、`'a` のレコードやタプルが `Copy` だと認められず、`E1027` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GB65 |
| 分類 | 不具合（正しいプログラムの拒否。型クラスの制約の含意の判定の漏れ） |
| 優先度 | P2（`Copy<'a>` を要求する std の関数を、ジェネリックなインスタンスのメソッドから呼ぶだけで起きる。多くは制約を書き足せば避けられるが、避けられない形もある。コンパイル時に拒否されるので、誤った結果にはならない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | A06・F10 |
| 親 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（ジェネリクスの特殊化を Lean 4 のモデルと比べる途中で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（文脈の制約から必ず成り立つ制約を認める修正で、受理するプログラムが増えるだけである） |
| 影響 | 組み込みのマーカークラス `Copy`・`Send`・`Sync` を、型変数を含む型（レコード・タプル・配列・リスト・共用体）に要求する、インスタンスのスーパークラス、インスタンスのメソッド、演算子のインスタンス、デフォルトメソッド、関数へ伝わる制約。最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/polymorph/classes.rs`（`entails`）, `src/check.rs`（`is_copy`、`can_send`、`can_sync`）, `src/polymorph/specializer.rs`（`specialize_saving`）, `tests/polymorphism.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム A（`Main.tz`）: std の関数を、公開されている制約 `List.indexed :: Copy<'a> => …` のとおりに呼びます。

```text
record Ranking<'p> { names: [|'p|] }

instance (Copy<'p>, Display<'p>) => Display<Ranking<'p>> {
    fn display r =
        let mut out = ""
        for (i, name) in List.indexed r.names do
            out = out + $"{i + 1}. {name}; "
        out
}

def main :: unit -> i32 = \() ->
    do! IO.puts $"{Ranking { names: [|10, 20|] }}"
    0
```

```text
$ tsuzuri run Main.tz
./Main.tz:3:37: error[E1027]: instance method requires an undeclared constraint; add it to the instance context
```

- 再現プログラム B（`Token.tt` と `Main.tz`）: スーパークラスが `Copy` のクラスです。

```text
class Copy<'t> => Token<'t> {
    def weight :: ref 't -> i64
}
```

```text
record Span<'p> { first: 'p, last: 'p }

instance Copy<'p> => Token.Token<Span<'p>> {
    fn weight _s = 2
}

def main :: unit -> i32 = \() ->
    let s = Span { first: 3, last: 9 }
    do! IO.puts (Token.Token.weight (ref s))
    0
```

```text
$ tsuzuri run Main.tz
./Main.tz:3:22: error[E1027]: instance context does not entail its superclass; add the required constraint or instance
```

- 期待する結果と根拠: A は `1. 10; 2. 20; `、B は `2` を表示するはずです。A の `display` の本体を、同じ制約のふつうの関数に書くと、今も `1. 10; 2. 20; ` を表示します。`docs/language/01-overview-and-declarations.md` の「関数のコンパイル時定数パラメーターと明示特殊化」の節は次のように書いています。
  - 「ある型 `T` に対して `C<T>` が成立する場合、宣言されたすべてのスーパークラスも同様に成立している必要があります」
  - 組み込みクラスの表の `Copy` の行: 「構造的に Copy 可能な型」

  `Span<'p>` の 2 つのフィールドはどちらも `'p` なので、`Copy<'p>` があれば `Copy<Span<'p>>` は必ず成り立ちます。同じ形の `instance Eq<'p> => Token.Token<('p * 'p)>`（スーパークラスは `Eq`）は受理されます。

- 原因（行番号は HEAD `53d32133` のもの）:
  1. マーカークラスの制約は、`Classes::reduce` の中で `intrinsic`（`src/polymorph/classes.rs` の 6025〜6028 行）だけが解きます。`intrinsic` は `Type::is_copy`・`can_send`・`can_sync` を呼びます。これらは文脈を受け取らず、型変数を含む型には偽を返すので、`Copy<Span<'p>>` は分解されずに残ります（5650 行）。
  2. `Classes::entails`（5712〜5726 行）は、文脈の制約と、クラスと型が等しいかどうかだけを比べます。`Copy<'p>` と `Copy<Span<'p>>` は等しくないので、偽になります。

  `Eq` では、組み込みの構造（`structural`）か利用者のインスタンスが、部分の制約に分解します。`Copy` のインスタンスは利用者が書けない（`instance Copy<'p> => Copy<Span<'p>> {}` は `E1016`）ので、コンパイラが判定するしかありません。

- 同じ原因のほかの形（`entails` の呼び出し元は、`check_superclasses` の 5019 行と、`src/polymorph/specializer.rs` の 266・293・316 行）:

| 位置 | 形 | 結果 |
| --- | --- | --- |
| スーパークラス | B の `Span<'p>` を `('p * 'p)` にする。`Copy` を `Send` か `Sync` にする | `E1027` |
| 演算子のインスタンス | `instance Copy<'p> => Mul<Path<'p>, i64, i64>` のメソッドで `List.pairwise p.stops` を呼ぶ | `E1027` |
| デフォルトメソッド | スーパークラスが `Copy<'t>` のクラスで、`List.pairwise [\|deref x\|]` を呼ぶ | `E1027` |
| 制約の伝播（`specializer.rs` の 184〜237 行） | 下の `depth` と `deeper` | `E1017` |

```text
record Nest<'p> { inner: 'p, tag: bool }

def rec depth<'p, const N: i64> :: Copy<'p> => own 'p -> i64 = \x ->
    if N == 0 then 0 else 1 + deeper::<'p, N> x

and deeper<'p, const N: i64> :: Copy<'p> => own 'p -> i64 = \x ->
    depth::<Nest<'p>, (N - 1)> (Nest { inner: x, tag: true })

def main :: unit -> i32 = \() ->
    do! IO.puts (depth::<bool, 3> true)
    0
```

  `Copy<'p> =>` を 2 つとも消すと、`3` を表示します。制約があると、`Copy<Nest<'p>>`、`Copy<Nest<Nest<'p>>>`、… が `Copy<'p>` に含まれると認められずに増え続け、上限の 128 個を超えます。

- 避け方と限界: A は文脈に `Copy<(i64 * 'p)>` を、B は `Copy<Span<'p>>` を書き足すと動きます。ただし、メッセージはどの制約が足りないかを示しません。足りない制約の型が std の非公開の型のときは、書けません。`instance Copy<'p> => …` のメソッドから `PriorityQueue.grow_mut` を呼ぶと、`Copy<PriorityQueue.Entry<'p, i64>>` が要りますが、`Entry` は非公開なので、書くと `E1022` です。

- 見つけ方: 特殊化のモデルと、拒否されたプログラムを比べて見つけました。モデルに制約はないので、付録はありません。

## 進め方

1. `is_copy`・`can_send`・`can_sync` の判定を、「成り立つと仮定する（クラス、型）の組」を受け取る形に分けます。今の 3 つの関数は、仮定なしでそれを呼びます。仮定つきの判定は、型を部分へ分けて調べる途中で、文脈にある組と一致する部分を真とします。
2. `entails` は、等しい制約がないとき、`Copy`・`Send`・`Sync` に限り、文脈の制約（`normalize` の後のもの）を仮定にして、この判定を呼びます。
   - 仮定はクラスごとに区別します。`Arc<'p>` の `Send` には、`Send<'p>` と `Sync<'p>` の両方が要ります。型変数を `i64` に置き換えて `can_send` を呼ぶような近道は、`Send<'p>` だけで `Arc<'p>` を認めるので誤りです。
   - `Drop` を実装した型、`Vec`、再帰的な型、`Seq` などは、仮定があっても `Copy` ではありません。
   - 再帰的な型も `Send` にはなれます（`Tree<i64>` は今も `Send`）。`can_send` は再帰的な型を別の走査（`stored_all`）で調べるので、そこにも仮定を渡します。
3. `specializer.rs` の制約の伝播（184〜237 行）で、関数の制約がすでに含む `Copy`・`Send`・`Sync` の制約は足しません。
4. `reduce` で部分の制約に分解する方法は使いません。`tests/small_vec.rs` の `HolderSoa.get`（1221 行）は、関数型のフィールドにだけ現れる `'b` に `Copy` を要求しないことを確かめていて、型引数ごとの制約に分けると壊れます。
5. `tests/polymorphism.rs` に、A・B と表の形、受け入れ条件の拒否される形を足します。`docs/language/01-overview-and-declarations.md` のスーパークラスの説明に、「`Copy`・`Send`・`Sync` は、文脈にある型変数の制約から、その変数を含む型についても構造的に判定される」と書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs/docs/types/type-classes.md` の同じ説明を合わせます。

## 受け入れ条件

- [x] A が `1. 10; 2. 20; `、B が `2`、`depth` のプログラムが `3` を表示する（`tsuzuri run` の既定と `-O0`）。
- [x] B の `Span<'p>` を `('p * 'p)` に替えたもの（値は `(3, 9)`）と、`Copy` を 2 つとも `Send` に、または `Sync` に替えたものが受理される。
- [x] `instance Copy<'p> => …` のメソッドから `PriorityQueue.grow_mut` を呼ぶインスタンスが受理される。
- [x] スーパークラスが `Send` の `Token` で、`record Hold<'p> { v: Arc<'p> }` のインスタンスが、文脈 `(Send<'p>, Sync<'p>)` では受理され、`Send<'p>` だけでは `E1027` のままである。`v: Rc<'p>` は、どちらの文脈でも `E1027` のままである。
- [x] スーパークラスが `Send` の `Token` で、文脈が `Send<'p>` のとき、再帰する共用体 `Leaf | Node of 'p * Tree<'p>` のインスタンスが受理される。
- [x] スーパークラスが `Copy` の `Token` で、文脈が `Copy<'p>` のとき、次の型のインスタンスが `E1027` のままである: `Vec<'p>` を持つレコード、`Drop` を実装した `record Hold<'p> { v: 'p }`、`Leaf | Node of 'p * Tree<'p>` の再帰する共用体、`Copy<'q>` のない `record Hold<'p, 'q> { v: 'p, w: 'q }`。文脈のない `instance Token.Token<Span<'p>>` も `E1027` のままである。
- [x] `cargo nextest run --locked --test suite_types` と `cargo nextest run --locked -E 'test(small_vec)'` が通る。

## 対象外

- 自分自身を、型引数をラップした型で直接呼ぶ再帰（`E1017`）。制約がなくても拒否する、仕様に書かれた制限である。
- `E1027` のメッセージに、足りない制約の型を示すこと。

## 実装と検証（2026-12-26）

- 実装:
  - `src/check.rs`: `MarkerClass`（`Copy`・`Send`・`Sync`）と `MarkerPredicate<'a>` を追加し、`is_copy`・`can_send`・`can_sync` を仮定つきの `is_copy_assuming`・`can_send_assuming`・`can_sync_assuming` と共有する `*_with` ヘルパーに整理した（仮定なしの場合は従来どおり `types.remembered` を利用し、仮定ありの場合はメモ化をバイパス）。クラスごとに仮定を区別し、非 `Copy`（`Drop`・`Vec`・再帰型・`Seq` など）・非 `Send`（`Anchor`・参照・`Rc`・スレッド束縛ハンドルなど）・非 `Sync`（`Rc`・排他参照・非 `Copy` の `dyn` など）は仮定があっても拒否する。再帰型の `can_send_with` は `stored_all_closed` で仮定を伝播し、`Arc` の `Send` には `Send` と `Sync` の両方を要求する。
  - `src/polymorph/classes.rs`: `Classes::marker_class` を追加し、`Classes::entails` で等しい制約が見つからないときに限り、`Copy`・`Send`・`Sync` の要求を正規化済みの文脈仮定から構造的に判定するようにした。
  - `src/polymorph/specializer.rs`: 制約伝播の固定点ループで、既存の制約から `entails` が含意する `Copy`・`Send`・`Sync` 制約の重複追加を抑止した。
  - `docs/language/01-overview-and-declarations.md`: スーパークラスの説明に `Copy`・`Send`・`Sync` の構造的含意判定の記述を追加した（`docs/language.md` の再生成はバッチ統合時に実施）。
  - `tests/polymorphism.rs`: `gb65_marker_constraints_entailed_structurally` を追加（A、B の `Span<'p>`／`('p * 'p)`／`Send`／`Sync`、演算子インスタンス、デフォルトメソッド、`PriorityQueue.grow_mut`、`depth`/`deeper`、`Arc`/`Rc`/再帰 `Tree`、非 `Copy` と制約欠落の `E1027`）。
- 検証:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過（警告 0 件）
  - `suite_types`: 既存 `640 passed` + 修正後の `polymorphism::gb65_marker_constraints_entailed_structurally` `1 passed`（計 641 件通過）
  - `suite_stdlib -E 'test(small_vec)'`: `9 passed, 390 skipped`
  - `target/debug/tsuzuri run`（既定・`-O0`）: A（`1. 10; 2. 20; `）、B・B-tuple（`2`）、`depth`（`3`）すべて一致。
- `tsuzuri-docs` 同期対象: `docs/types/type-classes.md`（スーパークラスの節に `Copy`・`Send`・`Sync` の構造的含意判定を追記）。
- 変更ファイル: `src/check.rs`, `src/polymorph/classes.rs`, `src/polymorph/specializer.rs`, `docs/language/01-overview-and-declarations.md`, `tests/polymorphism.rs`, `_features/_completed/GB65-marker-constraints-not-entailed-structurally.md`。
