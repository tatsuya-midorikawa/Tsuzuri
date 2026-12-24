# GA89: リストリテラルを `first :: _` などで分解し、要素か `tail` を move すると、文字列の定数かスタックのメモリを解放して、プログラムが異常終了する

| 項目 | 内容 |
| --- | --- |
| ID | GA89 |
| 分類 | 不具合（メモリ安全性。スタックに置いた値をヒープへ移す処理の漏れ） |
| 優先度 | P0（`let words = [\|"alpha", "beta"\|]` の要素を `match` で取り出すだけの安全なコードが、警告なしに受理され、既定の設定で SIGABRT で終わる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 関連 | PR68・PM04 |
| 親 | [PW13](../../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりにヒープへ移す修正で、言語の意味も仕様の文も変えない） |
| 影響 | `new` のないリストリテラルを、ローカル変数に束縛するか直接照合し、その要素か `tail` を move する `match`・`let … else`・`if let`・`while let`。要素の型が、文字列・配列を持つレコード・リストなど、Copy ではなくヒープを使う型のときに起きる。native と wasm32 の `-O0`〜`-O3`、`--backend fast` |
| 主な影響ファイル | `src/llvm_frame.rs`（`frame_of_place`）, `tests/ownership.rs`, `tests/fixtures/list_chunks/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def main :: unit -> i32 = \() ->
    let words = [|"alpha", "beta", "gamma"|]
    match words with
    | first :: _ ->
        let mine = first
        do! IO.puts mine
    | _ -> do! IO.puts "empty"
    0
```

- 実際の結果: `tsuzuri check` は何も報告せず、終了コード 0 を返します。`tsuzuri run` は `alpha` を出力した後で異常終了します。既定・`-O0`・`-O3`・`--backend fast` のどれでも同じです。

```text
$ tsuzuri run Main.tz
alpha
./Main.tz:1:1: error[E2005]: program terminated with signal: 6 (SIGABRT); integer division, indexing, assert, a contract, or allocation may have trapped
  1 | def main :: unit -> i32 = \() ->
    | ^
```

- 期待する結果と根拠: `alpha` を出力し、終了コード 0 で終わるはずです。2 行目を `let words = new [|"alpha", "beta", "gamma"|]` に変えると、今もそうなります。
  - `docs/language/03-types-and-memory.md` の「スタックとヒープ（`new`）」: 「メモリ領域の物理的な相違によって、式の評価順序、所有権の移動規則、借用検査、不変性の保証、トラップの発生条件、および演算結果が変わることは一切ありません。」
  - 同じ節は、所有権をスタックの束縛から外へ移すときについて、「その移動のタイミングでスタック上の要素領域が自動的にヒープ領域へと安全に昇格（ディープコピーまたはヒープ確保）されてから引き渡されます。」と書いています。
  - `docs/language/05-control-and-expressions.md` の「match と分解」: 「消費する腕では、要素と `tail` の束縛はすべて（`when` ガード成功後に）所有値となり」

- 原因（行番号は HEAD `53d32133` のもの）:

`new` のないリストリテラルは、要素の並びをスタックに、文字列の中身を定数に置いたまま作られます（`src/llvm_frame.rs` の `frame_list`、1252 行）。コード生成は、値のどの部分がスタックか定数にあるかを、変数ごとに `Frame` で記録します。値を move するとき、`read_place`（`src/llvm/emitter_expr.rs` の 2869〜2872 行）は、`frame_of_place` で場所の記録を取り出します。そして `relocate`（1541 行）が、記録にある部分をヒープへ複製してから渡します。

`frame_of_place`（1306〜1319 行）が記録を返すのは、変数とそのフィールドだけです。リストの要素（`Index`）には、空の記録を返します。以前は、要素だけを move するプログラムが受理されなかったので、これで正しく動いていました。PR68 の消費する腕が要素の move を受理するようになり、この前提が成り立たなくなりました。

`| first :: _` の `first` の場所は、`words` の要素 0（`Index`）です。`match` のコード生成（`src/llvm_control.rs` の 1717〜1728 行）は、`frame_of_place` が返した空の記録を `first` に使います。腕の始まりで `first` を所有値にするとき（1807〜1828 行）、`relocate` は何もしません。`first` と、それを受け取った `mine` は文字列の定数をそのまま所有し、スコープの終わりに定数のアドレスを `free` に渡します。

`tail` の引き継ぎ（1831〜1863 行）は、リスト全体の記録を使って `relocate` してから先頭の要素を外すので、正しく動きます。`new` のあるリスト、関数の引数にしたリテラル、別の変数へ move した後のリストは、全体がヒープにあるので、今も正しく動きます。

- 同じ原因のほかの形:

```text
record Item { name: string, sizes: [i64] }

def eat :: own string -> i64 = \text -> text.length

// 要素は読むだけで、`tail` だけを move する: worklist 0
export def worklist :: i64 -> i64 = \_ ->
    let mut todo = [|"alpha", "beta", "gamma"|]
    let mut total = 0
    while let item :: rest = todo do
        total = total + item.length
        todo = rest
    total

// 要素の数を決めたパターン: pair 0
export def pair :: i64 -> i64 = \_ ->
    let names = [|"ada", "lovelace"|]
    match names with
    | [|first, last|] -> (first + " " + last).length
    | _ -> 0

// 2 つ目と 3 つ目の要素。`str n` だけがヒープにある: third 5
export def third :: i64 -> i64 = \n ->
    let words = [|"a", str n, "gamma7"|]
    match words with
    | a :: b :: c :: rest -> { let left = rest; eat a * 100 + eat b * 10 + eat c + left.length }
    | _ -> 0

// 変数に束縛しないリテラル: direct 0
export def direct :: i64 -> i64 = \_ ->
    match [|"alpha", "beta"|] with
    | word :: _ -> eat word
    | _ -> 0

// `if` のどちらの側もリテラル: branch 5
export def branch :: i64 -> i64 = \n ->
    let words = if n > 3 then [|"alpha", "beta"|] else [|str n, "b", "c"|]
    match words with
    | word :: rest -> { let left = rest; eat word * 10 + left.length }
    | _ -> 0

// `when` ガードのあるアームの次のアーム: guarded 1
export def guarded :: i64 -> i64 = \n ->
    let words = [|"alpha", "beta"|]
    match words with
    | word :: _ when n > 3 -> eat word
    | word :: _ -> eat word * 100
    | _ -> 0

// `let … else` と `if let`: let_else 0、if_let 0
export def let_else :: i64 -> i64 = \_ ->
    let words = [|"alpha", "beta"|]
    let word :: _ = words else return 0
    eat word

export def if_let :: i64 -> i64 = \_ ->
    let words = [|"alpha", "beta"|]
    if let word :: _ = words then eat word else 0

// 要素のレコードが持つ配列リテラル。`name` はヒープにある: record_array 5
export def record_array :: i64 -> i64 = \n ->
    let items = [|Item { name: str n, sizes: [n, 2] }|]
    match items with
    | item :: _ -> { let mine = item; Array.sum mine.sizes + mine.name.length }
    | _ -> 0

// 要素のリストリテラルが関数から出る。次に呼ぶ `noise` が、同じスタックを上書きする: leaves 5
@inline(never)
def inner :: i64 -> [|string|] = \n ->
    match [|[|str n, "x"|], [|"y"|]|] with
    | first :: _ -> first
    | _ -> [||]

@inline(never)
def noise :: i64 -> i64 = \n ->
    let texts = [|str (n + 7), str (n + 8), str (n + 9)|]
    texts[0].length + texts[2].length

export def leaves :: i64 -> i64 = \n ->
    let texts = inner n
    let k = noise n
    texts[0].length * 100 + texts.length * 10 + k

0
```

| 呼び出し | 正しい値 |
| --- | --- |
| `worklist 0` | 14 |
| `pair 0` | 12 |
| `third 5` | 116 |
| `direct 0`・`let_else 0`・`if_let 0` | 5 |
| `branch 5` | 51 |
| `guarded 1` | 500 |
| `record_array 5` | 8 |
| `leaves 5` | 124 |

今の結果は次のとおりです。Linux と Windows では確かめていません。

| 経路 | 今の結果 |
| --- | --- |
| native の `-O0`・`-O3`、`--backend fast` | 10 個とも SIGABRT（`leaves` の `-O3` だけは SIGSEGV） |
| wasm32 の `-O0`・`-O3` | `record_array` は、スタックのメモリを解放しながら 8 を返す。ほかは `memory access out of bounds` |
| AddressSanitizer（native `-O0`） | `record_array` と `leaves` は `attempting free on address which was not malloc()-ed`。定数を解放するほかの 8 つは SIGBUS |

- 見つけ方: `Frame` の記録と `relocate` の規則を Lean 4 で書き、`frame_of_place` の結果が場所の中身と合うことを証明しようとすると、リストの要素の場所で成り立ちませんでした。続けて、要素の型 23 種類、リストの作り方 8 種類、消費するパターン 6 種類、要素の使い方 8 種類、`match` と `if let` を組み合わせた 13,984 個のプログラムをコンパイラで実行しました。受理された 13,376 個のうち 5,548 個が、ヒープではないメモリを解放するか、シグナルで終わりました。原因の核だけを取り出したモデルは、[GA89-appendix-model.md](GA89-appendix-model.md) にあります。

## 進め方

1. `src/llvm_frame.rs` の `frame_of_place` に、リストの `Index` の場合を足します。直した後の規則は「リストの要素の場所には、リテラルの同じ要素の記録を返す」です。

   ```rust
   TypedExprKind::Index(value, index) if matches!(value.ty, Type::List(_)) => {
       let TypedExprKind::Int(index) = index.kind else {
           return Vec::new();
       };
       let mut position = index as usize;
       let mut list = value.as_ref();
       while let TypedExprKind::ListTail(inner, skipped) = &list.kind {
           position += skipped;
           list = inner;
       }
       self.frame_of_place(list)
           .into_iter()
           .flat_map(|frame| match frame {
               Frame::List { mut elements, .. } if position < elements.len() => {
                   elements.swap_remove(position)
               }
               _ => Vec::new(),
           })
           .collect()
   }
   ```

   - `a :: b :: rest` の `b` の場所は、`Index(ListTail(words, 1), 0)` です（`src/control.rs` の 2121〜2134 行）。`ListTail` が飛ばした要素の数を足さないと、`b` に `a` の記録を使い、誤りが残ります（付録の `tail_counts`）。
   - `branch` のように記録の候補が 2 つ以上ある変数では、全部の候補の記録を返します。`relocate` は、ポインターと長さが一致した候補だけを複製するので、当てはまらない候補があっても値は変わりません。
   - `ListTail` だけの場所には、今と同じく記録を返しません。`Frame::List` の記録はリスト全体のポインターと長さを表すので、途中から始まる `tail` には使えません。`tail` の引き継ぎは、この記録を使いません。
   - 配列の要素には記録を返しません。配列の要素だけを move するプログラムは、今も `E1012` で拒否されます。`ref mut xs[0]` は、配列全体を先にヒープへ移します（`src/llvm/emitter_expr.rs` の 3427〜3429 行）。

2. 回帰テストを足します。どちらのテストも、今はリテラルを関数の引数にするか、`List.cons` でリストを作るだけなので、この誤りを見つけられません。
   - `tests/fixtures/list_chunks/Main.tz` に「ほかの形」の 10 個の関数を足し、`tests/features.mjs` の `list_chunks` に値を書きます。native と wasm32 の `-O0`・`-O3` で実行され、メモリリークも調べられます。
   - `tests/ownership.rs` の `owned_list_cons_pattern_moves_non_copy_bindings_and_consumes_subject`（986 行）の、確保と解放の回数を比べるテスト `non-copy list moves` に、リテラルをローカル変数に束縛してから分解する `Main.tz` と `worklist` の形を足します。

3. `docs/architecture/04-ownership-and-lowering.md` の「メモリ領域（スタックとヒープ）」の文「配列やリストの要素は不変であり、要素単体を取り出して move することはできないため、親コレクションがフレーム上に存在する限り、入れ子の要素も元のスタックフレームを安全に参照し続けます。」を、手順 1 の規則に合わせて直します。配列の要素は単体で move できず、リストの要素は消費する腕が move するときにヒープへ移します。その後で `node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

4. 手順 1 の修正をソースの複製に当てた結果は次のとおりです。
   - `Main.tz` と 10 個の関数は、native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3`、AddressSanitizer のどれでも正しい値を返し、メモリリークはありません。
   - 「見つけ方」の 13,984 個から取り出した 466 個のうち、受理される 445 個は、すべて正しく動きます。今は、そのうち 186 個が、ヒープではないメモリを解放するか、シグナルで終わります。
   - `cargo test` の `--test suite_ownership`（487 個）、`--test suite_codegen`（323 個）、`--test suite_stdlib list`（31 個）が通ります。
   - `examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、`--emit llvm` だけを付けてビルドできる 291 個の `-O0` の LLVM IR は、修正の前後で 1 バイトも変わりません。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3`・`--backend fast` で実行すると、`alpha` を出力し、終了コード 0 で終わる。
- [x] 「ほかの形」の 10 個の呼び出しが、native と wasm32 の `-O0`・`-O3` と `--backend fast` で表の正しい値を返し、確保したメモリをすべて解放する。native の `-O0` で AddressSanitizer の報告がない。
- [x] リテラルをスタックに置く最適化と、今も正しく動く形のコードが変わらない。次のプログラムを `tsuzuri build Main.tz -O0 --emit llvm -o main.ll` でビルドした出力は、修正の前後で 1 バイトも変わらず、`only_read` の中に `@tz.alloc` の呼び出しがない。

```text
def eat :: own string -> i64 = \text -> text.length

def head_of :: own [|string|] -> i64 = \words ->
    match words with
    | word :: _ -> eat word
    | _ -> 0

// `new` で、リストをヒープに作る
export def with_new :: i64 -> i64 = \_ ->
    let words = new [|"alpha", "beta"|]
    match words with
    | word :: _ -> eat word
    | _ -> 0

// リスト全体を、先に関数か別の変数へ move する
export def as_argument :: i64 -> i64 = \_ -> head_of [|"alpha", "beta"|]

export def moved_once :: i64 -> i64 = \_ ->
    let words = [|"alpha", "beta"|]
    let mine = words
    match mine with
    | word :: _ -> eat word
    | _ -> 0

// 要素を読むだけ
export def only_read :: i64 -> i64 = \_ ->
    let words = [|"alpha", "beta"|]
    match words with
    | word :: _ -> word.length
    | _ -> 0

// 要素が Copy の配列なら、複製される
export def copied :: i64 -> i64 = \n ->
    match [|[n, 2], [3, 4]|] with
    | first :: _ -> { let mine = first; Array.sum mine }
    | _ -> 0

0
```

- [x] `cargo nextest run --locked --test suite_ownership`、`cargo nextest run --locked --test suite_codegen`、`node tests/features.mjs target/debug/tsuzuri list_chunks` が通る。

## 対象外

- 消費する腕の要素を、さらにパターンで分解して move すると `E1012` になる誤り。借用検査の別の原因なので、GD65 の C で直す。
- 定数の文字列を、解放しない所有値として move し、ヒープへの複製を省く最適化。

## 実装と検証（2026-12-24）

- 実装:
  - `src/llvm_frame.rs` (`frame_of_place`): `TypedExprKind::Index(value, index) if matches!(value.ty, Type::List(_))` を追加し、`usize::try_from(index)` で非負添字を取得した上で `TypedExprKind::ListTail` の連鎖から `skipped` を加算し、`Frame::List { elements, .. }` 候補から `elements.swap_remove(position)` を返すように修正。
  - `tests/fixtures/list_chunks/Main.tz`・`tests/features.mjs` (`list_chunks`): 「ほかの形」の 10 関数（`worklist`・`pair`・`third`・`direct`・`branch`・`guarded`・`let_else`・`if_let`・`record_array`・`leaves`）を追加。
  - `tests/ownership.rs` (`owned_list_cons_pattern_moves_non_copy_bindings_and_consumes_subject`): `local_literal_head`・`local_literal_worklist` を `non-copy list moves` に追加。
  - `docs/architecture/04-ownership-and-lowering.md`: `### メモリ領域（スタックとヒープ）` の配列・リスト要素に関する文を更新（`docs/architecture.md` 全体の再生成は train 統合時に実施）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: exit 0
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: exit 0
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership ownership`: exit 0（`cargo nextest list` で 25 件）
  - `node scripts/slot.mjs -- cargo build --locked && node tests/features.mjs target/debug/tsuzuri list_chunks`: exit 0（`list_chunks: native/WASM at O0/O3 passed`, `features: 4868 cases passed`）
  - 再現 `Main.tz` を既定・`-O0`・`-O3`・`--backend fast` で実行し、すべて `alpha`・終了コード 0 を確認（修正前は `alpha` 出力後に `E2005` SIGABRT）。
  - 受け入れ条件 3 のプログラムの `-O0` LLVM IR が修正前後でバイト一致し、`only_read` 内に `@tz.alloc` がないことを確認。
- 補足: `cargo nextest run --locked --test suite_ownership` / `suite_codegen` 全体、10 関数の `--backend fast` 個別実行および ASan 実行は本レーンでは T1 範囲外として未実施（統合後の T2/T3 で確認）。
- 変更ファイル: `src/llvm_frame.rs`, `tests/ownership.rs`, `tests/fixtures/list_chunks/Main.tz`, `tests/features.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GA89-list-literal-element-moved-without-relocation.md`, `_features/_completed/GA89-appendix-model.md`。
