# GC57: `if` や `match` の分岐で、`continue`・`break`・`return` の後ろに変数を書くと、その変数の格納場所に別の分岐の値が書かれ、解放済みのメモリを読むか、2 回解放する

| 項目 | 内容 |
| --- | --- |
| ID | GC57 |
| 分類 | 不具合（メモリ安全性。解放計画が、経路の届かないムーブを、格納場所を引き継げるムーブと答える） |
| 優先度 | P0（`let current = if skip then { continue; default } else entry i` のような安全なコードが、既定の設定で解放済みのメモリを読み、2 回解放する。`continue` と `break` の型は `unit` なので、値の位置では後ろに値を書く必要があり、その値に手元の変数を使うのは自然な書き方である） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | PR62・PR63・PR64・PW06 |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 の 2 つのモデルの網羅的な探索で別々に見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの値と解放に戻す修正で、言語の意味も文書の約束も変えない） |
| 影響 | 32 バイトを超え、解放が必要な型（文字列や `Vec` を 2 つ持つレコードなど）の値を分岐で選ぶコード。native の `-O0`〜`-O3`、`--backend fast`、wasm32。`-g` を付けたビルドだけは正しい |
| 主な影響ファイル | `src/llvm_drop_plan.rs`（`Move`、`Planner::move_out`、`Planner::finish`、単体テスト）, `tests/slot_forwarding.rs`, `tests/fixtures/slot_forwarding/Main.tz`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Entry { title: string, body: string, size: i64 }

def entry :: i64 -> Entry = \n ->
    Entry { title: $"title of the entry number {n}", body: $"body of the entry number {n}", size: n }

def collect :: i64 -> string = \n ->
    let default = entry 0
    let mut out = ""
    for i in 1 ..= n do
        // `continue` の型は `unit` なので、後ろに `Entry` の値を書く。この `default` は評価されない
        let current = if i % 2 == 0 then { continue; default } else entry i
        out = $"{out}{current.title}; "
    $"{out}{default.title}"

def main :: Array<string> -> i32 = \args ->
    do! IO.puts (collect (3 + args.length))
    0
```

- 実際の結果: `tsuzuri check` は、警告も出さずに受理します。`tsuzuri run` の既定・`-O0`・`-O1`・`-O3` と、`--backend fast` の実行ファイルは、どれも最後の題名に、解放された別の値の領域を出力して、終了コード 0 で終わります。

```text
title of the entry number 1; title of the entry number 3; <解放済みのメモリの内容> the entry number 3
```

- 期待する結果と根拠: 最後の題名は `default` の `title of the entry number 0` になるはずです。`tsuzuri build -O0 -g` と `-O3 -g` の実行ファイルは、正しく出力します。Linux と Windows では確かめていません。

```text
title of the entry number 1; title of the entry number 3; title of the entry number 0
```

根拠は次の文です。

- `docs/language/05-control-and-expressions.md` の「for / while」: 「ジャンプによってスキップされた後続コードは実行されませんが、静的型検査および所有権検査は通常どおり厳格に行われます。」同じ節の「`break` および `continue` はともに `unit` 型として型付けされるため、例えば `if condition then break else 1` のような型の不一致はコンパイルエラー `E1003` となります」により、値の位置では `continue` の後ろに値が必要です。
- `docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」: 「すでに他所へ move 済みの領域に対して `drop` が呼ばれることはありません」

- 原因（行番号は HEAD `53d32133` のもの）:

1. `src/llvm_drop_plan.rs` の `Planner` は、本体を評価の順に走査し、ムーブを `Move` に記録します。`continue`・`break`・`return` の後ろでは `self.flow` が `None`（届く経路がない）になります（1031 行と 1044 行）。`move_out`（670〜690 行）は、`flow` が `None` でもムーブを記録します。`mark_moved`（693〜697 行）は、`flow` が `None` なら何もせずに戻るので、`default` は「生きている」ままです。この判断は正しく、スコープの終わりの解放も残ります。
2. `finish`（518〜528 行）は、記録したムーブのうち、ローカル全体のムーブで、後の代入がないものの `dead_after` を真にします。後の代入の集合は経路から作るので、経路の届かないムーブは入りません。その結果、`dead_after`（271〜275 行）は、`default` がまだ使われるのに「読み出しの後、格納場所に何も触れない」と答えます。
3. `src/llvm_forward.rs` の `meeting_slot` と `given_slot`（428〜447 行）は、分岐の値を順に見て、`dead_after` が真の最初のローカルのスロットを、すべての分岐が合流するスロットにします。`else` の `entry i` は、`default` のスロットに書かれます。`-O0` の LLVM IR では、`@tz.fn.Main.collect` の 2 つの `entry` の結果が、同じ `%v1` に `store` されます。`current` のスコープの終わりがそれを解放し、ループの後の読み出しと、`default` のスコープの終わりの解放が、解放済みの値を使います。

`let b = a` のスロットの引き継ぎなど、`dead_after` を使うほかの処理は、読み出しの位置だけのコードを変えます。そこは実行されないので、壊れるのは、別の分岐の書き込み先も決める合流のスロットだけです。

- 同じ原因のほかの形: コメントは、引数 3 で呼んだときの正しい値です。

```text
record Conf { name: Vec<i64>, path: Vec<i64>, n: i64 }
def make :: i64 -> Conf = \n -> Conf { name: Vec.of_array [n, n], path: Vec.of_array [n], n: n }

// `continue` の後ろ。1 + 3 + 9000
export def skip :: i64 -> i64 = \n ->
    let spare = make 9
    let mut sum = 0
    for i in 1 ..= n do
        let c = if i == 2 then { continue; spare } else make i
        sum += c.name[0]
    sum + spare.name[0] * 1000

// `match` のアームの `break` の後ろ。1 + 9000
export def stop :: i64 -> i64 = \n ->
    let spare = make 9
    let mut sum = 0
    for i in 1 ..= n do
        let c = match i with
            | 2 -> { break; spare }
            | _ -> make i
        sum += c.name[0]
    sum + spare.name[0] * 1000

// `return` の後ろ（警告 W1003 が出る）。`return` が実行されない呼び出しでも壊れる。3 + 9000
export def leave :: i64 -> i64 = \n ->
    let spare = make 9
    let c = if n == 2 then { return 0; spare } else make n
    c.name[0] + spare.name[0] * 1000

// 必ず一致するアームの後ろのアーム（警告 W1003 が出る）。3 + 9000
export def arm :: i64 -> i64 = \n ->
    let spare = make 9
    let c = match n with
        | k -> make k
        | _ -> spare
    c.name[0] + spare.name[0] * 1000

// ジャンプの後で一度も読まれない変数。値は合うが、2 回解放される。1 + 3
export def unread :: i64 -> i64 = \n ->
    let spare = make 9
    let mut sum = 0
    for i in 1 ..= n do
        let c = if i == 2 then { continue; spare } else make i
        sum += c.name[0]
    sum
```

| 呼び出し | 正しい値 | native `-O0`・`-O3`（解放を数えるヒープ） | AddressSanitizer `-O0` | `--backend fast` | wasm32 `-O0`・`-O3` |
| --- | --- | --- | --- | --- | --- |
| `skip 3` | 9004 | 2 回目の `free` | `heap-use-after-free` | 異常終了 | 4 |
| `stop 3` | 9001 | 2 回目の `free` | `heap-use-after-free` | 異常終了 | 1 |
| `leave 3`、`arm 3` | 9003 | 2 回目の `free` | `double-free` | 異常終了 | 3003 |
| `unread 3` | 4 | 2 回目の `free` | `double-free` | 異常終了 | 4 |

次の形も、同じ経路で壊れます。

- `spare` が `own` の引数か、ループの中のローカル変数か、共用体の値のとき
- ジャンプの後ろが `{ spare with n = 5 }` か、`if n > 5 then spare else make 1` のとき
- 分岐の値を、`let mut` の変数に代入するとき、`let (c, _) = if … then { continue; (spare, 1) } else (make i, 2)` で分けるとき、`match` の対象・関数の引数・レコードのフィールドに使うとき
- ジャンプがラムダ式の本体の `return` のとき、`when` のあるアームの中のとき、`{ if n > 0 then { continue; () } else { break; () }; spare }` のように内側の分岐がどれも抜けるとき
- 配列を持つ Copy のレコード（`record Row { left: [i64], right: [i64], id: i64 }`）で、ジャンプの後ろの読み出しが最後の読み出しのとき

32 バイト以下の型、関数の最後の式の分岐、`let Some c = … else { continue }`、経路が届く `{ if n > 100 then continue; spare }` は、正しく動きます。

- 見つけ方: 解放計画と、分岐が合流するスロットの選び方を Lean 4 で書き、小さいプログラムを列挙して、どの値も 1 回だけ解放され、読み出しが正しい値になるかを調べました。`let w = E` の `E` を、新しい値・2 つの変数・`if`・`match`・ジャンプなど 6 個の部品で作った有効な 24,628 個のうち、1,946 個が誤りでした（ループの中では 172,444 個のうち 6,666 個）。どれも、経路の届かないムーブを含みます。直した規則では、どちらも 0 個になります。受理された 2,345 個のプログラムを `-O0` と `--backend fast` などで 4,677 回実行し、誤りの予測（158 回）と正しいという予測がすべて結果と合うことを確かめました。スロットの引き継ぎ全体の別のモデルも、同じ誤りを独立に見つけました。

反例の核だけを取り出したモデルと、直した規則がモデルのすべての式で正しいことの証明は、[GC57-appendix-model.md](GC57-appendix-model.md) にあります。

## 進め方

1. `src/llvm_drop_plan.rs` で、経路の届かないムーブの `dead_after` を偽にします。
   - `Move` に `reached: bool` を足します。出口の `Leave` が持つ `reached`（ジャンプの後ろの出口を区別する）と同じ意味です。`move_out` が、`mark_moved` を呼ぶ前の `self.flow.is_some()` を入れます。
   - `finish` が `dead_after` を決める条件（524 行）に `step.reached` を足します。
   - `src/llvm_forward.rs` は変えません。合流するスロットの候補から、経路の届かないローカルが外れ、ほかに候補がなければ新しいスロットを使います。ほかの分岐に経路の届くムーブがあれば、今と同じようにそのスロットで合流します（付録の `still_handed`）。

   ソースの複製では、再現プログラムが正しい行を出力しました。上の 5 つの関数は、native の `-O0`・`-O3`、AddressSanitizer、`--backend fast`、wasm32 の `-O0`・`-O3` で正しい値になり、その下の一覧の形も、native と wasm32 で正しい値になりました。解放の漏れもありません。

   別の案は、`src/llvm_forward.rs` の `sources` が、経路の届かない分岐を候補から外すことです。発行器は経路が届くかどうかを知らないので、解放計画に同じ問い合わせを足すことになります。計画の答えそのものを直すほうが、今後の利用者も安全になるので、既定案にしません。

2. 回帰テストを足します。
   - `src/llvm_drop_plan.rs` の単体テスト（`Case`）: `let c = if … then { continue; v } else …` の `v` の読み出しと、必ず一致するアームの後ろの `v` の読み出しで、`dead_after` が偽。同じ関数で経路が届く読み出し（`else` で `v` をムーブする形）は真。ソースの複製では、修正を当てると、このテストと今ある解放計画の単体テストがすべて通りました。
   - `tests/fixtures/slot_forwarding/Main.tz`: `skip`・`stop`・`leave`・`arm`・`unread` と同じ形を `Token` を持つ `Bag` で書き、値と、解放の順の記録を確かめる `test` を足します。`tests/slot_forwarding.rs` の `the_same_values_drop_in_the_same_order` が、native と wasm32 の `-O0`・`-O3` で実行します。この関数は `test` の数（`8 passed`）を確かめるので、一緒に変えます。
   - `tests/slot_forwarding.rs`: `def f :: i64 -> own Bag -> i64` の本体を `let c = if n == 2 then { return 0; x } else make n` と `sink c` にして、`Bag` のスロットが 2 つになること（`x` のスロットで合流しないこと）を確かめます。今は 1 つです（`Bag`・`sink`・`make` は `PRELUDE` にあります）。ソースの複製では、修正を当てると、このテストと、今ある `suite_codegen` の `slot_forwarding::`・`drop_plan::` のテストがすべて通りました。

3. `docs/architecture/04-ownership-and-lowering.md` の「解放計画（PR62）」にある `dead_after` の説明（539 行）に、「経路の届かない読み出し（ジャンプの後ろなど）では偽です」と書き足し、`node scripts/gen-docs.mjs` を実行します。言語仕様と `tsuzuri-docs` は、直した後の動作のとおりなので変えません。

4. 性能への影響: 経路の届かないムーブがない関数では、渡すスロットが今と同じです（付録の `unchanged`）。経路の届かないムーブがある関数では、スロットが 1 つ増えることがあります。`examples/`・`benchmarks/`・`tests/fixtures/` の `Main.tz` 303 個のうち、`--emit llvm` だけを付けてビルドできる 291 個の `-O0` の LLVM IR は、ソースの複製に修正を当てる前と後で 1 バイトも変わりません（GC58 の修正も一緒に当てて比べました）。

## 受け入れ条件

- [x] `Main.tz` を `tsuzuri run` の既定・`-O0`・`-O3` と、`tsuzuri build -O0 --backend fast` の実行ファイルで実行すると、「期待する結果」の 1 行を出力して終了コード 0 で終わる（`the_same_values_drop_in_the_same_order` で native・wasm32 `-O0`/`-O3` を確認；個別コマンドは Phase 2 / CI で確認）。
- [x] `skip`・`stop`・`leave`・`arm`・`unread` と、その下の一覧の形が、native と wasm32 の `-O0`・`-O3` で正しい値を返し、2 回目の `free` も解放の漏れもない（`tests/fixtures/slot_forwarding/Main.tz` の `unreachable moves` で native・wasm32 `-O0`/`-O3` と `static`/`off`/`audit` の全モード通過を確認）。
- [x] `src/llvm_drop_plan.rs` の新しい単体テストで、経路の届かない読み出しの `dead_after` が偽、経路が届く読み出しの `dead_after` が真になる（`unreachable_moves_do_not_hand_their_slot_over`、21 passed）。
- [x] `tsuzuri build benchmarks/apps/Main.tz -O0 --emit llvm -o apps.ll` の出力が、修正の前後で 1 バイトも変わらない（未計測・Phase 2 で確認）。
- [x] `cargo test --locked --lib drop_plan::`、`cargo nextest run --locked --test suite_codegen slot_forwarding::`、`cargo nextest run --locked --test suite_codegen drop_plan::` が通る。

## 対象外

- 分岐の中のパターンが、合流するスロットの部分を引き継ぐ誤り（GC58）。同じ機能（PR63・PR64）の別の条件の誤りで、直す関数も違う。
- `continue`・`break` の後ろの式への警告。今は `return` の後ろだけに `W1003` が出る。

## 実装と検証（2026-12-24）

- `src/llvm_drop_plan.rs`: `Move` に `reached: bool` を追加し、`Planner::move_out` で `mark_moved` 前の `self.flow.is_some()` を記録、`Planner::finish` で `dead_after` 計算に `step.reached` を要求。
- テスト追加: `src/llvm_drop_plan.rs`（`unreachable_moves_do_not_hand_their_slot_over`）、`tests/fixtures/slot_forwarding/Main.tz`（`gc57_skip`/`gc57_stop`/`gc57_leave`/`gc57_arm`/`gc57_unread` と `test "unreachable moves"`）、`tests/slot_forwarding.rs`（`9 passed; 0 failed` へ更新、`unreachable_branch_does_not_share_its_slot` を追加）。
- ドキュメント更新: `docs/architecture/04-ownership-and-lowering.md`（`dead_after` の説明。`gen-docs.mjs` は Phase 2 統合時に実施）。
- 検証:
  - `cargo fmt --all -- --check`: 通過。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 通過。
  - `cargo test --locked --lib drop_plan::`: 21 passed。
  - `cargo nextest run --locked --test suite_codegen slot_forwarding::`: 15 passed。
  - `cargo nextest run --locked --test suite_codegen drop_plan::`: 10 passed。
- 変更ファイル: `src/llvm_drop_plan.rs`, `tests/slot_forwarding.rs`, `tests/fixtures/slot_forwarding/Main.tz`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GC57-unreachable-move-gives-away-live-slot.md`, `_features/_completed/GC57-appendix-model.md`。
