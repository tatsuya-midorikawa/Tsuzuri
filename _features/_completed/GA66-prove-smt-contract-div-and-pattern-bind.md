# GA66: `tsuzuri prove`（`src/prove_smt.rs`）が契約内ヘルパー呼び出しで `in_contract` を消してゼロ除算契約を誤って `proved` にする問題と、`PatternStep::Bind` が `test_path` を無視して偽の反例を出す問題

| 項目 | 内容 |
| --- | --- |
| ID | GA66 |
| 分類 | 不具合（契約証明器 `tsuzuri prove` の健全性欠陥および完全性欠陥） |
| 優先度 | P1（ゼロ除算でトラップする契約を誤って `proved` と報告する健全性違反と、到達不能なアクティブパターンに対して誤った `counterexample` を報告する欠陥） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | [A21](A21-contracts-requires-ensures.md)（`@requires`/`@ensures` と `tsuzuri prove`） |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `D2_ProveSMT.lean`・`D2_ProveSMT.fst` で発見し、HEAD `bcec3845` の `tsuzuri prove` で双方を実証済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（契約証明器の誤証明と偽反例の修正） |
| 影響 | `tsuzuri prove` で `@requires`/`@ensures` から純粋ヘルパー関数を呼ぶプログラム、および `match` のパターン内にアクティブパターン等の `PatternStep::Bind`・束縛を持つ関数 |
| 主な影響ファイル | `src/prove_smt.rs`（`Translator::call`、`translate` の `Match` 腕処理）, `tests/prove.rs` |
| 再現 | 「現状」を参照 |

## 現状

Lean 4（`D2_ProveSMT.lean`）および F*（`D2_ProveSMT.fst`）で `src/prove_smt.rs` の SMT-LIB `QF_BV` 変換と実行時意味論をモデル化した結果、2 件の欠陥を発見し、HEAD `bcec3845` の `tsuzuri prove` で再現を確認しました。

### 欠陥 1: 契約内ヘルパー関数インライン展開時の `in_contract` リセットによる健全性違反（`src/prove_smt.rs:697, 787`）

- `src/prove_smt.rs:697` は、`@requires`/`@ensures` 契約内に除算・剰余があると `if self.in_contract { return Err(unsupported("a division in a contract", span)); }` で安全に `unsupported` へ落とします。SMT-LIB 2 `QF_BV` では `(bvsdiv a 0)` が全域関数（非負の `a` に対して `-1`）として定義されている一方、Tsuzuri 実行時はゼロ除算でトラップするためです。
- ところが `Translator::call`（`:787`）が関数本体をインライン展開する際に `let outer = std::mem::replace(&mut self.in_contract, false);` と `in_contract` を `false` にするため、契約からヘルパー関数経由で除算を呼ぶと、ヘルパー内の除算は `:697` の検査で `unsupported` にならず、`:701` でゼロ除算の義務が発行されます。
- `src/prove.rs:487-551` は、この義務を同じ契約から作った前提つきでソルバーに問います。SMT では `bvsdiv 10 0 = -1` なので、前提 `div10 x != -1` が `x = 0` を除外し、義務は `unsat` になります。その結果、**実行時には `x = 0` で契約自体がゼロ除算トラップする関数を `proved` と誤判定**します。
- 誤って `proved` になるのは、SMT の全域値（`bvsdiv 10 0 = -1`、`bvsrem 10 0 = 10`）で前提が偽になる契約に限られます。下の再現の契約を `@requires div10 x != 5` に変えると、現状でも `counterexample`（`Main.helper_div 0 traps: integer division by zero`）になります。
- 再現:

```text
pure def div10 :: i64 -> i64 = \x -> 10 / x

def helper_div :: i64 -> i64 = \x ->
    @requires div10 x != -1
    10 / x
```

  直接 `@requires 10 / x != -1` と書いた場合は正しく `unsupported` になりますが、上記 `helper_div` に `tsuzuri prove` を実行すると **`proved Main.helper_div`** と誤報告されます。

### 欠陥 2: `PatternStep::Bind` と `alternative.bindings` の到達パス漏れによる偽の反例（`src/prove_smt.rs:424-458`）

- `Match` 腕の変換（`:424-458`）で、`PatternStep::Test` は直前までのテスト結果を加えた `test_path = (and reached tests...)` を使って変換されます（`:428-441`）。
- しかし `PatternStep::Bind(local, value)`（`:443-446`）および `alternative.bindings`（`:449-452`）は `test_path` ではなく外側の `&reached` を渡して `self.translate(value, &reached)` を呼んでいます。
- そのため、先行する `PatternStep::Test` が偽となり実際には到達しないアクティブパターン束縛に対してもゼロ除算等のトラップ義務が `&reached` 下で発行され、偽の `counterexample` が報告されます。
- 再現:

```text
pure def (|DivTen|) :: i64 -> i64 = \y -> 10 / y

def pat_bind_bug :: i64 -> i64 -> i64 = \x y ->
    @requires x == 0 || y != 0
    match (x, y) with
    | (1, DivTen q) -> q
    | _ -> 0
```

  `x == 0` のとき第 1 腕の `x == 1` が偽になるため `DivTen` は一切実行されませんが、`tsuzuri prove` は **`counterexample Main.pat_bind_bug`** と `error[E1034]: 'the body' of 'Main.pat_bind_bug' can fail: Main.pat_bind_bug 0 0 traps: integer division by zero` の 2 行で誤った反例を報告します。

## 進め方

1. **欠陥 1 の修正（`src/prove_smt.rs:787`）**:
   - `Translator::call` での `let outer = std::mem::replace(&mut self.in_contract, false);` を廃止し、呼び出し元の `self.in_contract` をそのまま維持する（契約評価中のインライン展開では、ネストした任意の深さのヘルパー呼び出しでも `in_contract == true` が保たれるようにする）。
   - `in_contract` を読むのが `:697` の除算・剰余の検査だけ（出現は `:112, 137, 297, 299, 697, 787, 789`）であることを確認する。現状で `counterexample` になる契約（例: `@requires div10 x != 5`）も、この修正で `unsupported` に変わる。
2. **欠陥 2 の修正（`src/prove_smt.rs:424-458`）**:
   - `PatternStep::Test` と同じヘルパー（現在の `reached` と蓄積済み `tests` の論理積 `current_path`）を `PatternStep::Bind`（`:444`）および `alternative.bindings`（`:450`）でも使用して `self.translate(value, &current_path)` を呼ぶ。
3. **回帰テストの追加（`tests/prove.rs`）**:
   - 欠陥 1: 契約から 1 段および 2 段のヘルパー関数経由で `/`・`%` を呼ぶ `@requires`/`@ensures` が `proved` にならず `unsupported` になることを検証する（あわせて除算を含まない通常の契約内ヘルパーは引き続き `proved` になることを確認する）。
   - 欠陥 2: 上記 `pat_bind_bug` が偽反例を出さず `proved` になること、および実際に到達する `(1, 0)` を許す前提（例: `@requires x == 1 || y != 0`）では引き続き正しく `counterexample` を報告することを検証する。

## 受け入れ条件

- [x] `helper_div`（契約内ヘルパー経由の除算・剰余）に対して `tsuzuri prove` が `proved` ではなく `unsupported` を返す（`追加の調査結果` の規則により `@ensures` から除算を呼ぶ場合は `counterexample`）。
- [x] 除算を含まない純粋ヘルパーを契約内で呼ぶ既存の証明ケースは引き続き `proved` になる。
- [x] `pat_bind_bug` に対して `tsuzuri prove` が `proved` を返し、実際にゼロ除算へ到達するケースでは引き続き `counterexample` を返す。
- [x] 既存の契約証明テスト（`tests/prove.rs`・`tests/contracts.rs`）がすべて通過する（`tests/features.mjs` 含むワークスペース全体 T2 は統合 Phase 2 で実行）。

## 対象外

- 契約内でのゼロ除算に対する新規トラップ義務導入による `proved` 対応（現状方針どおり契約内除算は `unsupported` とする）。

## 追加の調査結果（2026-12-23）

2 件とも HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64、z3 5.5.0）で再現し、「進め方」1・2 をソースの複製にそのまま当てて試しました。`helper_div` は `unsupported`、`pat_bind_bug` は `proved` になりますが、次の問題が残ります。

### 欠陥 2: 「進め方」2 だけでは、OR パターンの 2 つ目以降の候補が直らない

```text
def (|Few|_|) :: i32 -> bool = \people -> 1000 / people > 100

// `people` が 0 のときは左側の `0` に一致し、`Few` は実行されない
def small :: i32 -> bool = \people ->
    @ensures \r -> r || people != 0
    match people with
    | 0 | Few -> true
    | _ -> false

def main :: unit -> i32 = \() -> if small 0 then 0 else 1
```

`tsuzuri run` はトラップしませんが、`tsuzuri prove` は、今も「進め方」2 の後も `'the body' of 'Main.small' can fail: Main.small 0 traps: integer division by zero` を出します。各候補が `reached` から始まり（424〜458 行）、前の候補が一致しなかったことを条件に加えないためです。仕様は「`p1 | p2` は左辺のマッチを優先」と定めています（`docs/language/05-control-and-expressions.md` の「match と分解」）。

直す規則: 候補の始まりの条件を、1 つ目は `reached`、2 つ目以降は「前の候補の始まりの条件が成り立ち、前の候補が一致しない」にし、テスト・`PatternStep::Bind`・`alternative.bindings` の条件をそこから作ります。この規則を当てた複製では、`small` も `proved` になりました。さらに、認識関数を組・レコード・OR パターン・入れ子・ガードの中に置いた、乱数で作った関数 1,774 個（引数は `i8` 2 個と `bool`）の答えを、引数の全部の組の実行と比べました。このうち 395 個では、「進め方」2 だけだと、誤った反例が 9 個残ります。

| 答え | 今 | 直した後 |
| --- | --- | --- |
| トラップする引数も `@ensures` を破る引数もないのに `counterexample` | 47 | 0 |
| 反例が示す引数の 1 つで、実際にはその誤りが起きない | 108 | 0 |
| `@ensures` を破る引数があるのに、その行の結果が `proved` | 8 | 0 |

### 欠陥 2 は、誤った `@ensures` の行を `proved` にもする

```text
def (|Share|) :: i32 -> i32 = \people -> 1000 / people

def shared :: bool -> i32 -> i32 = \open people ->
    @requires open == (people != 0)
    @ensures \r -> r != 9
    match (open, people) with
    | (true, Share s) -> if s == 9 then 8 else s
    | _ -> 9

def main :: unit -> i32 = \() -> shared false 0
```

`shared false 0` は 9 を返して `@ensures` を破りますが、`tsuzuri prove --json` はこの行を `{"kind":"ensures","index":0,"result":"proved"}` と報告します（関数全体の結果は `counterexample`）。`@ensures` は「トラップしない」を前提にして問うので（`src/prove.rs` の 590〜593 行）、広すぎるトラップの条件が `false 0` を除くためです。「進め方」2 で直ります。

### 反例の引数が、トラップしない引数になることもある

```text
def (|Share|) :: i32 -> i32 = \people -> 1000 / people

// `true 0` では、`Share` が実際にトラップする
def unguarded :: bool -> i32 -> i32 = \open people ->
    @requires people >= 0
    match (open, people) with
    | (true, Share s) -> s
    | _ -> 0

def main :: unit -> i32 = \() -> unguarded false 0
```

`counterexample` は正しい答えですが、示される引数は、トラップしない `false 0` です。「進め方」2 の後は `true 0` になります。

### 欠陥 1: 「進め方」1 は、正しい証明を失い、除算以外のトラップを見逃す

次のプログラムの 3 つの関数は、今どれも `proved` です。

```text
pure def middle :: i32 -> i32 -> i32 = \a b -> a + (b - a) / 2
pure def per :: i32 -> i32 = \n -> 100 / n
pure def checked :: i32 -> i32 = \n -> { assert (n != 0); n }

def halfway :: i32 -> i32 = \n ->
    @requires n >= 0 && n < 1000
    @ensures \r -> r == middle 0 n
    n / 2

def guarded :: i32 -> i32 = \n ->
    @requires n != 0 && per n < 50
    @ensures \r -> r != 0
    n

// `with_assert 0` は、`@requires` の中の `assert` でトラップする
def with_assert :: i32 -> i32 = \n ->
    @requires checked n != 0
    10 / n
```

- `halfway` と `guarded` の `proved` は正しい答えです。`in_contract` を呼び出し先でも保つと、0 で割らない除算まで断られ、どちらも `unsupported (a division in a contract)` になりました。
- `with_assert` は `helper_div` と同じ形ですが、除算ではなく `assert` なので、「進め方」1 の後も `proved` のままです。

`@requires` の条件のトラップが、その `@requires` が真になる引数だけで問われることが原因です。次の規則も試しました。`in_contract` は変えず、`src/prove.rs` の `prove_function` で、`@requires` の行ごとに「それより前の行がすべて真で、この行の評価がトラップする」引数があるかをソルバーに問い、あれば `unsupported (a contract condition that can trap)` にします。`helper_div` と `with_assert` は `unsupported` になり、`halfway` と `guarded` は `proved` のままでした。今ある `prove::` の 10 個のテストも通りました。`@ensures` の中のトラップは、今も `trap_free` の問いに入り、`counterexample` になります。「進め方」1 の代わりに、この規則をお勧めします。その場合、「進め方」3 の欠陥 1 のテストのうち、`@ensures` から除算を呼ぶものの期待値は、`unsupported` ではなく `counterexample` です。

GD09 の B も、同じ規則を使います。先にマージしたほうが規則を実装し、もう一方は回帰テストだけを足します。今 `proved` になる、`assert` で引数を確かめる関数は、`unsupported` に変わります。

### 追加する受け入れ条件

- [x] `small` が `proved` になり、`shared` の `E1034` が `'@ensures \r -> r != 9' of 'Main.shared' can fail: Main.shared false 0 returns 9` になる。`shared` の `--json` の `clauses` は、`trap_free` が `proved`、`ensures` が `counterexample` になる。
- [x] `unguarded` は `counterexample` のままで、`E1034` が `Main.unguarded true 0 traps: integer division by zero` になる。
- [x] `halfway` と `guarded` が `proved` のままで、`with_assert` が `proved` にならない（`unsupported (a contract condition that can trap)`）。

## 実装と検証（2026-12-24）

- **変更内容（`追加の調査結果` の推奨設計を採用）**:
  - `src/prove.rs`: `in_contract` の既存挙動（`halfway`・`guarded` を `proved` に保つ）を維持し、`prove_function` で各 `@requires` 行の変換中に追加されたトラップ義務を「それより前の `@requires` がすべて真かつこの義務が真」の条件下でソルバーに問い、`Sat` なら `unsupported (a contract condition that can trap)` を返す（`Unknown`/`Error` もそれぞれ伝播）。`helper_div`・`helper_rem`・`helper_two_hop`・`with_assert` を修正。
  - `src/prove_smt.rs`: `match` の各候補の開始条件 `alt_start` を、先頭候補は `reached`、2 つ目以降は `prev_alt_start && !prev_alt_matched` とし、`PatternStep::Test`・`PatternStep::Bind`・`alternative.bindings` のすべてへ `current_path`（`alt_start && 蓄積済み tests`）を渡す。
  - テスト追加: `tests/prove.rs`（`ga66_contract_traps_and_pattern_reachability`）。
- **検証結果（T0/T1、z3 5.5.0）**:
  - 再現確認（修正前 HEAD）: `ga66_contract_traps_and_pattern_reachability` が `Main.helper_div` の誤った `proved`（終了コード 0）で失敗することを確認。
  - `cargo fmt --all -- --check`: OK
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: OK
  - `cargo test --locked --test suite_types prove`: 14 passed; 0 failed
  - `cargo test --locked --test suite_types contracts`: 46 passed; 0 failed
  - ワークスペース全体 T2 は統合 Phase 2 で実行予定。
- **変更ファイル**: `src/prove.rs`, `src/prove_smt.rs`, `tests/prove.rs`, `_features/_completed/GA66-prove-smt-contract-div-and-pattern-bind.md`
