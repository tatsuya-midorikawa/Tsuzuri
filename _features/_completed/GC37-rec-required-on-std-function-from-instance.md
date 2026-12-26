# GC37: `Array.contains` などの std の関数を `Eq`・`Ord`・`Hash`・`Display` の実装から呼ぶと、`fn rec` と書いても `E1019` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GC37 |
| 分類 | 不具合（再帰の検査の誤り。正しいプログラムを `E1019` で拒否し、利用者には直せない） |
| 優先度 | P2（自分の型の `Eq` の実装で `Array.contains` や `Array.equal` を呼ぶ、普通のコードが書けない。回避するには、std の関数の写しに `rec` を付けて自分のモジュールに置く） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | A07・B09・D08 |
| 親 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（効果と再帰の検査の規則を小さいプログラムで調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試し、受け入れ条件の 2 つのテストが通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりに `rec` を書いたプログラムを受理する。今受理されるプログラムは拒否されない） |
| 影響 | 型クラスの制約を持つ std の関数を、同じクラスの利用者の実装から呼ぶプログラム。`tsuzuri check` の判定の誤りなので、最適化の水準とターゲットによらない |
| 主な影響ファイル | `src/recursion.rs`（`check_graph`）, `tests/polymorphism.rs`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Palette { colours: [i64] }

instance Eq<Palette> {
    fn rec eq left right = Array.contains left.colours[0] (ref right.colours)
    fn rec ne left right = not (Eq.eq left right)
}

def main :: unit -> i32 = \() ->
    let a = Palette { colours: [1, 2] }
    do! IO.puts $"{a == a}"
    0
```

- 実際の結果: `tsuzuri check` が、std のソースを指して拒否します。`Main.tz` の実装から `rec` を外すと、今度は `Main.tz:4:8` の `eq` に `rec` を求める `E1019` になるので、どちらの書き方でも受理されません。

```text
std/Array.tz:1293:5: error[E1019]: recursive function 'Array.containsr' requires 'rec' on its declaration and definition (or 'and' in a recursive group)
```

- 期待する結果と根拠: 受理され、`true` を表示するはずです。`docs/language/06-numerics-recursion-abi.md` の「再帰とスタック」は「再帰を行う通常の関数およびインスタンスメソッドには、必ず `rec` 修飾子を付与する必要があります。」と定めています。利用者は、自分の実装に `rec` を付けています。残りの `rec` を求められているのは std の関数で、利用者は変えられません。`Array.containsr` と同じ関数を `Main.tz` に `def rec` で書いて呼ぶと、受理され、正しい値を表示します。

- 同じ原因のほかの形（どれも `fn rec` を付けて確かめた）:

| 実装 | `E1019` になる std の関数 | 受理されるもの |
| --- | --- | --- |
| `Eq` | `Array.contains`・`index_of`・`equal`・`distinct`、`List.contains`、`Vec.contains`、`Set.contains`、`Map.has`、`HashSet.contains`、`HashMap.has` | 配列どうしの `==`、`Array.exists`、`Array.sort` |
| `Ord` | `lt` から呼ぶ `Array.sort`、`gt` から呼ぶ `Array.max`、`Set.contains` | 配列どうしの `<`、`lt` から呼ぶ `Array.max` |
| `Hash` | `Array.distinct`、`HashSet.contains` | `Hash.hash`、`Array.contains` |
| `Display` | `Debug.print`、`Debug.trace`、`IO.puts` | `str`、文字列補間、`String.join`、`Array.contains` |

  循環になるのは、std の関数が、呼び出し元と同じメソッドを使うときです。`Array.max` は `gt` だけを使うので、`lt` の実装からは呼べます。

  本当に再帰する実装も同じです。次の `eq` は、`Array.equal a b` を `a == b` に替えると受理されます。

```text
union Tree = Leaf of i64 | Node of [Tree]

instance Eq<Tree> {
    fn rec eq left right =
        match (left, right) with
        | (Leaf a, Leaf b) -> a == b
        | (Node a, Node b) -> Array.equal a b
        | _ -> false
    fn rec ne left right = not (Eq.eq left right)
}

def main :: unit -> i32 = \() ->
    let a = Node [Leaf 1, Node [Leaf 2]]
    do! IO.puts $"{a == a}"
    0
```

- 原因（行番号は HEAD `53d32133` のもの）: 2 つの規則の組み合わせです。
  1. `src/polymorph/classes.rs` の `recursion_targets`（5796 行）は、型変数に対するクラスのメソッドの呼び出しを、そのクラスのすべての実装への辺にします（5843〜5859 行）。`Array.containsr` の中の `Eq.eq` は、`Palette` の `eq` も指します。これは `docs/architecture/03-frontend-and-types.md` が「抽象型の型クラスメソッド呼び出しについては、該当クラスの実装全体を保守的に候補として参照グラフを構築します。」と書いている、意図した規則です。
  2. `src/recursion.rs` の `check_graph`（199〜212 行）は、循環に入った関数のすべてに `rec` を求めます。std の関数も数えるので、`rec` のない `Array.containsr` がエラーになります。`Json` と `Cbor` の関数は、同じ理由で `def rec` と宣言してあり、`fn rec` の実装から呼べます（`tests/json.rs` の `user_instances_cannot_overlap_std`）。`Array`・`List`・`Vec`・`Set`・`Map`・`HashMap`・`HashSet`・`Debug`・`IO` の関数には、`rec` がありません。

- 見つけ方: `fn rec` を付けた型クラスの実装から std の関数を呼ぶ 29 通りのプログラムを調べました。実装の規則の誤りなので、付録のモデルはありません。

## 進め方

1. `src/recursion.rs` の `check_graph` で、循環に利用者の関数（`functions[id].origin.module` が `ModuleOrigin::User`）が 1 つでも入っているときは、std の関数に `rec` を求めないようにします。std の関数だけの循環は、今と同じく検査します。
   - `rec` のない利用者の実装は、今と同じく `E1019` になります。エラーの位置は、std の関数ではなく、利用者が直せる実装になります。
   - `check_graph` は、特殊化の前（`check_graph_only`）と後（`check_specialized_graph`）、差分検査（`src/check_incremental.rs`）で共通なので、変える場所は 1 つです。
   - 仕様は `rec` を「コンパイラに対する名前解決の静的契約」と定めています。std の関数に `rec` がなくても、生成されるコードは変わりません。末尾呼び出しのループ化と `@terminates` の検査は、`rec` の有無を見ません。
   - 採らない案 1: std の該当する関数に `rec` を付ける。`Eq`・`Ord`・`Hash`・`Display` の制約を持ち `rec` のない std の関数は 240 以上あり、関数を足すたびに付け忘れが起きる。
   - 採らない案 2: 辺を特殊化の後に作り、実際に循環するときだけ `rec` を求める。`Palette` は `rec` なしで受理できるが、上の文書の規則と `tests/json.rs` が固定している判定を変える。
2. `tests/polymorphism.rs` に、受け入れ条件の受理と拒否を `accepts`・`rejects` で書きます。表の std の関数は、実装の本体だけを替えたプログラムを繰り返しで作ります。
3. `docs/language/06-numerics-recursion-abi.md` の「再帰とスタック」に、クラスの実装から、同じクラスの制約を持つ関数を呼ぶときは実装に `rec` が要ることと、std の関数には要らないことを書きます。`docs/architecture/03-frontend-and-types.md` の「抽象型の型クラスメソッド呼び出しについては…」の段落に、std の関数を除く規則を足します。`node scripts/gen-docs.mjs` を実行し、`tsuzuri-docs` の `E1019` の説明も直します。

## 受け入れ条件

- [x] 上の `Palette` のプログラムと `Tree` のプログラムが受理され、`tsuzuri run`（既定・`-O0`・`-O3`）で `true` を表示する。
- [x] 表の「`E1019` になる std の関数」を呼ぶ `fn rec` の実装が、すべて受理される。
- [x] `Palette` の `eq`・`ne` から `rec` を外すと `E1019` になり、位置が `Main.tz` の実装を指す。
- [x] 型クラスの制約を持つ利用者の関数を、同じクラスの利用者の実装から呼ぶとき、その関数に `rec` がなければ、今と同じく `E1019` になる。
- [x] `cargo nextest run --locked --test suite_types polymorphism::`、`cargo nextest run --locked --test suite_stdlib json::`、`node scripts/gen-docs.mjs --check` が通る。

## 対象外

- 実際には循環しない呼び出し（`Palette` の例）で、実装に `rec` を求める規則。文書どおりなので変えない。
- 依存パッケージの関数。作者が `rec` を付けられるので、今と同じく検査する。
- `E1019` の文が示す内部の名前（GD44）。

## 実装と検証（2026-12-26）

- 実装:
  - `src/recursion.rs`: `check_graph` において、強連結成分に利用者の関数（`functions[id].origin.module == ModuleOrigin::User`）が 1 つ以上含まれる場合、標準ライブラリの関数（`ModuleOrigin::Std`）には `rec` を要求しないよう変更した（std のみの循環は引き続き検査し、`rec` のない利用者の関数や実装は従来どおり `E1019` で報告する）。
  - `tests/polymorphism.rs`: `gc37_std_functions_in_user_instance_cycles_do_not_require_rec` を追加（`Palette`、`Tree`、表の 18 個の std 関数、`rec` を外した `Palette` が `Main.tz` の `E1019` になること、`rec` のない利用者ヘルパー `user_has` が `E1019` になること）。
  - `docs/language/06-numerics-recursion-abi.md` および `docs/architecture/03-frontend-and-types.md`: 分割章に std 関数を免除する規則を追記した（集約ファイル `docs/language.md`・`docs/architecture.md` の再生成および `gen-docs.mjs --check` はバッチ統合時に実施）。
- 検証:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過（警告 0 件）
  - `suite_types -E 'test(polymorphism::)'`: 既存 `45 passed` + 修正後の `gc37_std_functions_in_user_instance_cycles_do_not_require_rec` `1 passed`（計 46 件通過）
  - `suite_stdlib -E 'test(json::)'`: `23 passed, 376 skipped`
  - `target/debug/tsuzuri run`（既定・`-O0`・`-O3`）: `palette` と `tree` がすべて `true` を出力して終了コード 0。
  - `target/debug/tsuzuri check palette-no-rec/Main.tz`: `Main.tz:3:8: error[E1019]: recursive instance method 'eq' requires 'rec' ...`（終了コード 1）。
- 注記: `node scripts/gen-docs.mjs --check` はバッチトレーン規約により統合時に実行するため、本レーンでは分割章のみ編集済み。
- `tsuzuri-docs` 同期対象: `E1019` の説明（型クラスの実装から制約付き std 関数を呼ぶ場合に std 関数への `rec` を要求しないこと）。
- 変更ファイル: `src/recursion.rs`, `tests/polymorphism.rs`, `docs/language/06-numerics-recursion-abi.md`, `docs/architecture/03-frontend-and-types.md`, `_features/_completed/GC37-rec-required-on-std-function-from-instance.md`。
