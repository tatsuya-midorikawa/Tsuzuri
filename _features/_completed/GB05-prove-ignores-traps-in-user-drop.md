# GB05: 値の破棄で実行される利用者の `Drop.drop` がトラップする関数を、`tsuzuri prove` が `proved` と報告する

| 項目 | 内容 |
| --- | --- |
| ID | GB05 |
| 分類 | 不具合（誤った証明。値の破棄で実行されるコードの変換の漏れ） |
| 優先度 | P1（`assert` か除算を含む `Drop` を持つ値を作るだけの関数が、実際にはトラップする引数があるのに `proved`、終了コード 0 になる。実行の結果と、`run`・`test` の契約の検査は正しい） |
| 規模 | S |
| 依存 | [GA66](GA66-prove-smt-contract-div-and-pattern-bind.md)（欠陥 2 の修正を先にマージする。理由は「進め方」1） |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | A21・B07・A20 |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、z3 5.5.0。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（`trap_free` は「本体がトラップしない」という仕様の文のとおりに答えさせる修正で、言語の意味も文書の約束も変えない。証明できない形は、仕様にある `unsupported` で答える） |
| 影響 | `tsuzuri prove` と `--contracts prove`（`check`・`build`・`run`・`test`）。契約を持つ関数か、そこから呼ぶ関数が、利用者の `Drop` を持つ値を作るか `own` で受け取るとき。生成するコードには影響しない |
| 主な影響ファイル | `src/prove_smt.rs`（`Value`・`parameters`・`ite`・`translate`・`call`）, `src/prove.rs`（`prove_function`・`render`）, `tests/prove.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Meter { used: i32 }
instance Drop<Meter> { fn drop m = assert (m.used <= 100) }

def charge :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let m = Meter { used: n }
    m.used

def main :: Array<string> -> i32 = \args -> charge (500 + args.length as i32)
```

- 実際の結果: `prove` は終了コード 0 で `proved` と報告しますが、実行すると `drop` の `assert` でトラップします（`run` の出力は 1 行目だけを示します）。

```text
$ tsuzuri prove Main.tz
proved Main.charge
$ tsuzuri run Main.tz
trap: assertion failed at ./Main.tz:2:36
```

`run` は既定・`-O0`・`-O3`・`--backend fast` のどれでも同じ位置でトラップします。`tsuzuri check --contracts prove Main.tz` も `proved Main.charge` を出し、終了コード 0 です。
`@no_trap` の検査は正しく判定します。`@ensures` の行を消して `charge` の前に `@no_trap` を書くと、`tsuzuri check` は `drop` の中の `assert` を示して `E1031` にします。

- 期待する結果と根拠: `n` が 101 以上のときにトラップするので、`counterexample Main.charge` と `E1034`、終了コード 1 になるはずです。
  - `docs/language/05-control-and-expressions.md` の「契約（`@requires`・`@ensures`）」: 「関数ごとに `trap_free`（`@requires` のもとで本体がトラップしない）と各 `@ensures` を、`QF_BV` のスクリプトに変換して外部ソルバー（`TSUZURI_SMT`、`z3`、`cvc5`。同梱しない）に問います」
  - `docs/language/03-types-and-memory.md` の「利用者定義の解放（Drop）」: 「`drop` メソッドの内部でトラップが発生した場合は通常の言語トラップとして処理され」
  - 同じ章の「関数の結果が持つ借用」: 「値の破棄は、本文に呼び出しを書かずに、その値が持つ利用者の `Drop` 型の値の `Drop.drop` を実行します（スコープの終わり、再代入、使わない・ムーブしない引数、一時値、コンテナの要素、`Owned.drop`、末尾呼び出しの前、値を受け取った関数の中）」

- 原因（行番号は HEAD `53d32133` のもの）:

`src/prove_smt.rs` の `Translator` は、型検査の済んだ式を順にたどり、トラップしうる場所ごとに「そこへ到達し、かつトラップする条件」を `obligation`（169〜179 行）で集めます。`src/prove.rs` の `prove_function` は、集めた条件のどれかが成り立つかをソルバーへ問い、条件が 1 つもなければ、問わずに `trap_free` を `proved` とします（518〜548 行）。

値の破棄は、式の中に呼び出しとして書かれていません。`Translator` は、破棄が起きる次の場所で何も変換しないので、`Drop.drop` の中のトラップが条件に入りません。

1. `K::Block`（398〜404 行）は、束縛と結果を変換して終わります。スコープの終わりの破棄を扱いません。一時値の破棄を扱う場所もありません。
2. `call`（760〜793 行）は、呼び出し先の本体を展開して終わります。`own` で渡した値の、呼び出し先での破棄を扱いません。
3. `shape`（182〜241 行）は、`Drop` を持つレコードと union を、持たない型と同じに受け付けます。`shape` を呼ぶのは引数と整数リテラルの変換だけなので、ローカル変数と一時値の型は調べません。

`src/prove.rs` と `src/prove_smt.rs` に、`Drop` を調べるコードはありません。型ごとの `Drop.drop` の関数は、`CheckedModule` の `user_drops`（`src/check.rs` の 3174 行）にあります。`@no_trap` の検査（`src/effects.rs` の `drop_functions`、1439 行）は、これを使って破棄を数えています。

- 同じ原因のほかの形: 次の 9 個の関数も、すべて `proved` になります。どれも、コメントの引数で呼ぶと、native の `-O0`・`-O3`、`--backend fast`、wasm32 の `-O0`・`-O3` でトラップします。

```text
record Meter { used: i32 }
instance Drop<Meter> { fn drop m = assert (m.used <= 100) }
record Room { meter: Meter, number: i32 }
record Rate { by: i32 }
instance Drop<Rate> { fn drop r = assert (100 / r.by < 1000) }
union Mode = Idle | Busy
instance Drop<Mode> { fn drop _m = assert false }
def eat :: own Meter -> i32 = \m -> m.used
def (|Used|) :: i32 -> Meter = \n -> Meter { used: n }

// 使わない `own` の引数: owned (Meter { used: 101 })
def owned :: own Meter -> i32 = \_m ->
    @ensures \r -> r == 1
    1

// 呼び出し先へムーブした値: callee 101
export def callee :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    eat (Meter { used: n })

// 一時値: temporary 101
export def temporary :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    (Meter { used: n }).used

// 組の要素と、`Drop` のないレコードのフィールド: field 101
export def field :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let _pair = (Room { meter: Meter { used: n }, number: 1 }, 2)
    n

// 片方のブランチだけで作る値: branch 101 true
export def branch :: i32 -> bool -> i32 = \n b ->
    @ensures \r -> r == n
    if b then
        let _m = Meter { used: n }
        n
    else n

// アクティブパターンの結果: pattern 101
export def pattern :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    match n with
    | Used m -> m.used

// `drop` の中の除算: division 0
export def division :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let _r = Rate { by: n }
    n

// ペイロードのない union: tag 0
export def tag :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let _m = Mode.Idle
    n

// 結果に返さなかった値: lost 101 false
def lost :: i32 -> bool -> Meter = \n b ->
    @requires n > 0
    let m = Meter { used: n }
    if b then m else Meter { used: 1 }
```

- 見つけ方: `src/prove_smt.rs` の変換と、仕様から書いたインタプリターを Lean 4 で書き、小さいプログラムを列挙して、変換が集めた条件と実行を、すべての引数（4 ビットの整数 2 個の 256 通り）で比べました。`Drop` を持つ値を作る 24,948 個のうち、14,428 個でトラップする条件が欠け、9,126 個が誤って `proved` になります。破棄を変換する規則では、どちらも 0 個です。`Drop` も `match` も含まない 463,284 個に差はありませんでした。反例の核だけを取り出したモデルと、直した規則がモデルのすべてのコードで実行と一致することの証明は、[GB05-appendix-model.md](GB05-appendix-model.md) にあります。

## 進め方

1. `src/prove_smt.rs` の変換で、`Drop` を持つ値に、作った順の番号を付けます。番号ごとに、値の項・型・作った条件（`path`）を `Translator` のリストに覚えます。スコープの終わりで、外へ渡す値が持つ番号を調べ、渡さない値の `Drop.drop`（`user_drops` の関数）の本体を、覚えた `path` で 1 回だけ展開します。

   | 場所 | 足す処理 |
   | --- | --- |
   | `Value`（21 行） | 中の値と番号の項を持つ、`Drop` を持つ値の種類を足す。`equal`・`K::Field`・`K::UnionTag`・`constants` と、`src/prove.rs` の `render` は、中の値を読む |
   | `parameters`（275 行） | 所有する引数の中の、`has_user_drop` が真の値に、`path` を `true` として番号を付ける。組とレコードの中もたどり、参照の先はたどらない |
   | `translate` の `K::Record` と、ペイロードのない `K::Construct` | 式の型の `has_user_drop` が真なら、値に番号を付ける |
   | `ite`（306 行） | 両方の枝が番号を持つ値なら、番号も `ite` の項で選ぶ |
   | `K::Block` の各束縛の後と終わり、`call` の展開の終わり | その中で作った値のうち、外へ渡す値が持たないものを、新しい順に展開する。外へ渡す値の番号に `ite` の項があれば、ここでは展開せず、外側のスコープに任せる |
   | `prove_function` の、本体と `@ensures` の変換の後 | 残りを展開する。結果の番号に `ite` の項があれば、「その項がこの値の番号と等しくない」を `path` に加える |

   - 値がどこへムーブされ、どこで破棄されるかを調べる必要はありません。`prove` が対応する範囲には代入がないので、値は変わりません。`Drop` を持つ型は Copy ではなく、`{ m with … }`（`E1012`）と `deriving (Clone)`（`E1025`）も使えないので、値は増えません。そのため、作った値は、作った条件のもとで、1 回だけ破棄されるか、関数の結果になるかのどちらかです（付録の `exact`）。
   - 展開は、`call` の再帰と深さの検査（762〜770 行）と本体の展開（778〜792 行）を 1 つの関数に分けて、`call` と共有します。GD03 も `call` を同じように分けるので、先にマージしたほうの関数を使います。`Drop.drop` の展開も、深さ 8 までの呼び出しの 1 段に数えます。
   - 契約の条件の変換は変えません。`Drop` を持つ値を扱う条件は、条件から呼ぶ関数の中で作る形も含めて、型検査が `E1033` で拒否します。
   - [GA66](GA66-prove-smt-contract-div-and-pattern-bind.md) の欠陥 2 の修正を先にマージします。今の `match` の変換は、`(true, Used m)` の `Used` を、`true` のテストが失敗する引数でも実行されるものとして扱います。このチケットだけを直すと、`Used` が作る値の破棄にもその条件が付き、今は正しく `proved` になる関数（受け入れ条件の `guarded`）が `counterexample` になります。OR パターンの 2 つ目以降の候補に書いた認識関数（`either`）でも同じことが起きるので、GA66 の「追加の調査結果」にある、候補どうしの順番の規則も要ります。

   今は `proved` で、直した後に `unsupported` になる正しい関数は、破棄する値の `Drop.drop` が、対応外の式（`Debug.print`、`extern` の関数など）を含むもの、同じ型の値を作るもの（`a recursive call`）、深さ 8 を超えて展開するもの（`a call deeper than 8`）です。値を作って結果に返すだけの関数は `proved` のままです。

   次の案は選びません。
   - 番号を付けず、結果の型が `Drop` を持つ値を含む関数では、残った値の `Drop.drop` がトラップしうれば `unsupported` にする案: 値を作って返すだけの正しい関数も証明できなくなります。手順 4 の 1,034 個では、正しい `proved` 387 個のうち 272 個が `unsupported` に変わりました。
   - `Drop` を持つ値を作るか所有する関数をすべて `unsupported` にする案: 受け入れ条件の `small` と `quiet` も証明できなくなります。`shape` だけで断る形にすると、原因の 3 のとおり、`charge` のようなローカル変数の誤りが残ります。

2. `tests/prove.rs` に回帰テストを足します。
   - z3 を使うテスト: `charge` と上の 9 個の関数が `counterexample` に、受け入れ条件の 8 個の関数が `proved` に、`logged` と `closed` が `unsupported` になる。反例の引数はソルバーの版で変わりうるので、標準エラーは `'the body' of 'Main.callee' can fail: Main.callee ` と ` traps: assertion failed`（`division` は `integer division by zero`）を含むことだけを確かめる。
   - z3 を使わないテスト: 必ず `sat` と答える `fake` のソルバーで `charge` を `--json` で調べ、`{"kind":"trap_free","result":"counterexample"}` を確かめる。今は、問う条件がないので `proved` になる。CI の設定（`.github/`）には z3 を入れる手順がなく、z3 を使うテストは z3 がなければ `skipped` と表示して通るので、このテストも要る。

3. `docs/language/05-control-and-expressions.md` の「契約」の `tsuzuri prove` の段落に、破棄で実行される `Drop.drop` も本体の一部として変換すること、結果に返す値の破棄は含めないこと、破棄する値の `Drop.drop` が対応外の式を含む関数は `unsupported` になることを書き、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` は、「契約と属性」のページ（`contracts-and-attributes.md`）の「SMT ソルバーによる静的証明」に同じ内容を足します。

4. 手順 1 の修正を当てたソースの複製で、受け入れ条件の結果を確かめました。さらに、`Drop` を持つ値を作る・渡す・貸す・返す・入れ子にする、乱数で作った関数 1,034 個（引数は `i8` 2 個と `bool`）の答えを、引数の全部の組 131,072 通りの実行と比べました（GA66 の欠陥 2 と、その「追加の調査結果」の規則も同時に当てた）。

   | 答え | 今 | 直した後 |
   | --- | --- | --- |
   | トラップする引数か `@ensures` を破る引数があるのに `proved` | 440 | 0 |
   | どちらの引数もなく `proved` | 387 | 387 |
   | `counterexample` で、示した引数が実際に契約を破る | 143 | 629 |
   | `counterexample` で、示した引数の 1 つが契約を破らない | 46 | 0 |
   | `unsupported`（どちらも同じ関数。候補が値を束縛する OR パターン） | 18 | 18 |

   今ある `prove::` の 10 個のテストは通り、契約を持つ `tests/fixtures/contracts/Main.tz` の `prove` の出力は変わりません。

## 受け入れ条件

- [x] `tsuzuri prove Main.tz` の標準出力が `counterexample Main.charge`、終了コードが 1 になり、標準エラーの `E1034` が `'the body' of 'Main.charge' can fail: Main.charge <101 以上の整数> traps: assertion failed` を含む。`tsuzuri check --contracts prove Main.tz` も同じ結果になる（`tests/prove.rs` の z3 テストと fake ソルバーテストで確認）。
- [x] 「同じ原因のほかの形」の 9 個の関数がすべて `counterexample` になり、`E1034` が示す引数で呼ぶと実際にトラップする（`tests/prove.rs` で全 10 関数とトラップ種別を確認）。
- [x] 次の 8 個の関数が、今と同じように `proved`、終了コード 0 になる。

```text
record Meter { used: i32 }
instance Drop<Meter> { fn drop m = assert (m.used <= 100) }
record Quiet { id: i32 }
instance Drop<Quiet> { fn drop _q = () }
extern def close_fd :: i32 -> unit
record Handle { fd: i32 }
instance Drop<Handle> { fn drop h = close_fd h.fd }
def (|Used|) :: i32 -> Meter = \n -> Meter { used: n }

// `@requires` が、`drop` のトラップする値を除く
def small :: i32 -> i32 = \n ->
    @requires n <= 100
    @ensures \r -> r == n
    let m = Meter { used: n }
    m.used

// 借用した値は、この関数では破棄されない
def peek :: ref Meter -> i32 -> i32 = \m n ->
    @requires n > 0
    @ensures \r -> r != 0
    if m.used > 0 then m.used else n

// `drop` がトラップしない
def quiet :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let q = Quiet { id: n }
    q.id

// 結果に返す値は、この関数では破棄されない
def make :: i32 -> Meter = \n ->
    @requires n != 0
    Meter { used: 100 / n }

def wrap :: i32 -> Handle = \fd ->
    @requires fd >= 0
    Handle { fd: fd }

// `m` を返さないときは、`m` の `drop` がトラップしない
def pick :: i32 -> bool -> Meter = \n b ->
    @requires b || n <= 100
    let m = Meter { used: n }
    if b then m else Meter { used: 1 }

// `n` が 101 以上なら `ok` が偽で、`Used` は実行されない
def guarded :: bool -> i32 -> i32 = \ok n ->
    @requires ok == (n <= 100)
    match (ok, n) with
    | (true, Used m) -> m.used
    | _ -> 0

// `n` が 101 なら左側の `101` に一致し、`Below` は実行されない
def (|Below|_|) :: i32 -> bool = \n -> (Meter { used: n }).used < 0
def either :: i32 -> bool = \n ->
    @requires n <= 101
    match n with
    | 101 | Below -> true
    | _ -> false
```

- [x] 次の 2 つの関数が、`unsupported Main.logged (a call of 'str')` と `unsupported Main.closed (an extern call)`、終了コード 1 になる（今は `proved`）。

```text
record Log { id: i32 }
instance Drop<Log> { fn drop l = Debug.print (ref (str l.id)) }
extern def close_fd :: i32 -> unit
record Handle { fd: i32 }
instance Drop<Handle> { fn drop h = close_fd h.fd }

def logged :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let l = Log { id: n }
    l.id

def closed :: i32 -> i32 = \fd ->
    @ensures \r -> r == fd
    let h = Handle { fd: fd }
    h.fd
```

- [x] `tests/fixtures/contracts/Main.tz` を `tsuzuri prove` で調べた標準出力と標準エラーが、修正の前後で変わらない（`clamp`・`at_least`・`wrap_add` が `proved`、`abs_diff` が `counterexample`、残りが既存の理由で `unsupported`）。
- [x] z3 のある環境で `cargo test --locked --test suite_types prove` が通る（16 passed; 0 failed）。

## 対象外

- `prove` が対応しない破棄（代入、配列などの要素、`Owned.drop`）。今も `unsupported` で、誤った答えは出ない。
- `match` のパターンの認識関数で、到達しない条件までトラップの条件に入る誤り。[GA66](GA66-prove-smt-contract-div-and-pattern-bind.md) で直す。
- ジェネリック関数の契約が調べられない誤り。GB06 で直す。

## 実装と検証（2026-12-24）

- **変更内容**:
  - `src/prove_smt.rs`: `DropId`（`Known(usize)` / `Choice(String)`）と `Value::Tracked(Box<Value>, DropId)` を追加し、`equal`・`K::Field`・`K::UnionTag`・`K::RecordUpdate`・`constants` が内側の値を読むよう変更。`parameters`（`ref` の先はたどらず、所有するタプル・レコードを再帰走査）・`K::Record`・ペイロードのない `K::Construct` で `has_user_drop` かつ `module.user_drops` に存在する値に作成 ID と作成時 `path` を付与し、`ite` では ID を `(ite cond id_a id_b)` で選択。
  - `src/prove_smt.rs`: `call` の再帰・深さ 8 検査と本体展開を `inline_call` へ抽出し、`expand_drop` と共有。`K::Block` 終了時・`call` 終了時（返却値に `Choice` が含まれる場合は外側スコープへ遅延）および `drop_remaining`（`prove_function` で本体と `@ensures` の後に実行し、`Choice` があれば `choice != id` を `path` に追加）で、外へ渡さない値を逆作成順で 1 回だけ展開。
  - `src/prove.rs`: `render` で `Value::Tracked` を剥がし、`prove_function` の本体・`@ensures` 変換後に `translator.drop_remaining` を呼び出す。
  - `docs/language/05-control-and-expressions.md`: 「契約」の `tsuzuri prove` 段落のみに、破棄で実行される `Drop.drop` の扱いを追記。
  - テスト追加: `tests/prove.rs`（`gb05_prove_translates_user_drop_traps_with_z3`、`gb05_fake_solver_queries_drop_obligation_for_charge`）。
- **検証結果（T0/T1、z3 5.5.0）**:
  - 再現確認（修正前 HEAD）: `gb05_prove_translates_user_drop_traps_with_z3`（`Main.charge` が誤って `proved`）および `gb05_fake_solver_queries_drop_obligation_for_charge`（`trap_free` が誤って `proved`）の失敗を確認。
  - `cargo fmt --all -- --check`: OK
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: OK
  - `cargo test --locked --test suite_types prove`: 16 passed; 0 failed
  - `./target/debug/tsuzuri prove tests/fixtures/contracts/Main.tz`: 期待どおり（`clamp`・`at_least`・`wrap_add` `proved`、`abs_diff` `counterexample`、その他 `unsupported`）。
  - ワークスペース全体 T2 は統合 Phase 2 で実行予定。
- **変更ファイル**: `src/prove_smt.rs`, `src/prove.rs`, `tests/prove.rs`, `docs/language/05-control-and-expressions.md`, `_features/_completed/GB05-prove-ignores-traps-in-user-drop.md`, `_features/_completed/GB05-appendix-model.md`
