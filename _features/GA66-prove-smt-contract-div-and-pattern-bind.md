# GA66: `tsuzuri prove`（`src/prove_smt.rs`）が契約内ヘルパー呼び出しで `in_contract` を消してゼロ除算契約を誤って `proved` にする問題と、`PatternStep::Bind` が `test_path` を無視して偽の反例を出す問題

| 項目 | 内容 |
| --- | --- |
| ID | GA66 |
| 分類 | 不具合（契約証明器 `tsuzuri prove` の健全性欠陥および完全性欠陥） |
| 優先度 | P1（ゼロ除算でトラップする契約を誤って `proved` と報告する健全性違反と、到達不能なアクティブパターンに対して誤った `counterexample` を報告する欠陥） |
| 規模 | S |
| 依存 | – |
| 関連 | [A21](_completed/A21-contracts-requires-ensures.md)（`@requires`/`@ensures` と `tsuzuri prove`） |
| 状態 | todo |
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

- [ ] `helper_div`（契約内ヘルパー経由の除算・剰余）に対して `tsuzuri prove` が `proved` ではなく `unsupported` を返す。
- [ ] 除算を含まない純粋ヘルパーを契約内で呼ぶ既存の証明ケースは引き続き `proved` になる。
- [ ] `pat_bind_bug` に対して `tsuzuri prove` が `proved` を返し、実際にゼロ除算へ到達するケースでは引き続き `counterexample` を返す。
- [ ] 既存の契約証明テスト（`tests/prove.rs`・`tests/contracts.rs` および `tests/features.mjs` の契約関連ケース）がすべて通過する。

## 対象外

- 契約内でのゼロ除算に対する新規トラップ義務導入による `proved` 対応（現状方針どおり契約内除算は `unsupported` とする）。
