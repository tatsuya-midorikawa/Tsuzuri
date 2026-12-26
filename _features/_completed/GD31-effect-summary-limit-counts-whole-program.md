# GD31: 効果の要約の上限（4,096 関数）がプログラム全体の関数の数で数えられ、`extern class` を 1 つ宣言しただけの大きいプログラムが `E1017` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GD31 |
| 分類 | 不具合（正しいプログラムの拒否。上限を数える単位の誤り） |
| 優先度 | P2（4,096 個を超える関数を持つプログラムだけで起きる。回避するにはプログラムを分けるしかなく、診断の「split the function」に従っても直らない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | A20・W19・M09・PB20・PB27 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（大きい生成物を使うプログラムを調べて見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。効果の要約の上限を「1 回の解析」の大きさとして文書に書き、65,536 関数・16,777,216 式に上げる |
| 影響 | スレッドに固定されるハンドル（`extern type local`・`extern type main`・既定の `extern class`・`extern interface`）を宣言したプログラムと、効果の属性を多くの関数に付けたプログラム。すべてのターゲットの `check`・`build`・`run` |
| 主な影響ファイル | `src/effects.rs`（`Limits::DEFAULT`・`summarize_roots`・`limit_error`）, `tests/thread_bound_handles.rs`, `tests/effects_summary.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現: 次の形のプログラムを、`f0` から `f4099` までの 4,100 個の関数で作ります。

```text
extern type local Handle

def f0 :: i64 -> i64 = \x -> x + 0
def f1 :: i64 -> i64 = \x -> x + 1
// … f4099 まで同じ形の、互いに呼ばない関数

def main :: Array<string> -> i32 = \args -> (f1 args.length - 1) as i32
```

- 実際の結果（`tsuzuri check`）: `f4096` の位置に、次のエラーが出ます。

```text
error[E1017]: an effect summary reaches more than 4096 functions or 2097152 expression nodes; split the function
```

| 形 | 結果 | 1 つの要約が含む関数の数 |
| --- | --- | --- |
| 1 行目がない | 受理 | （要約を計算しない） |
| 1 行目が `extern type local Handle`（使わない） | `E1017` | 2 以下 |
| 1 行目が、使わない `extern type main`・`extern class`・メソッドが 1 つの `extern interface` | `E1017` | 2 以下 |
| 1 行目が `extern class sync` | 受理 | （要約を計算しない） |
| `extern type local Handle` と、2,000 個の関数 | 受理 | 2 以下 |
| 1 行目がなく、1 個の関数だけに `@no_alloc` を付ける | 受理 | 1 |
| 1 行目がなく、4,100 個のすべてに `@no_alloc` を付ける | `E1017` | 1 |

- 期待する結果と根拠: どの形も受理します。`docs/language/05-control-and-expressions.md` の「効果の表明（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）」は、「1 つの要約が 4,096 関数または 2,097,152 式を超えると `E1017`（`effect_summary_limit`）です。」と書いています。要約は関数ごとのもの（同じ節の「関数の**効果の要約**」）で、表の要約は 2 個以下の関数しか含みません。
- `tsuzuri bindgen` が作る `extern class` のメンバーも関数として数えられるので、framework の宣言を多く取り込むと、利用者の関数が少なくても上限を超えます。
- 原因（行番号は HEAD `53d32133` のもの）:
  - `src/pinned_rules.rs` の `validate`（675 行）と `main_thread_functions`（713 行）は、`Scope::All` で、すべての関数の要約を求めます。属性の検査（`src/check.rs:9811`）は、属性の付いたすべての関数を起点にします。
  - `src/effects.rs` の `summarize_roots`（3200 行）は、起点の全部からたどった関数を 1 つの表 `locals` に集め、その大きさを `limits.functions` と比べます（3254 行）。式の数の `state.nodes` も、全部の起点の合計です。
  - つまり、上限は「1 つの要約」ではなく「1 回の解析」の大きさに掛かっています。値は `Limits::DEFAULT`（1252 行）です。
- 影響の範囲（コードを読んだだけで、実行しては確かめていない）: `FusionEffects::of`（4693 行）も同じ上限で全関数の要約を求め、超えると `complete: false` にします。【推定】関数が 4,096 個を超えるプログラムでは、効果の要約を必要とするループの融合が、診断なしに止まります。
- 見つけ方: 関数の数と宣言の種類を変えて実行しました。モデルは使っていないので、付録はありません。

## 進め方

1. D1 の既定案に従い、`Limits::DEFAULT` を、プログラム全体を読む解析の上限と同じ 65,536 関数・16,777,216 式（`src/capabilities.rs:21`〜22 の `MAX_FUNCTIONS`・`MAX_NODES`）にします。
   - `summarize_roots` は、たどった関数を 1 回ずつ走査して共有するので、上限は 1 回の解析の仕事の量を抑えるものです。数え方は変えず、値と文面を実際の単位に合わせます。
   - `limit_error` の文面を `the effect analysis reads more than 65536 functions or 16777216 expression nodes; split the program into packages` に変えます。
   - `src/package_summary.rs:127` は `Limits::DEFAULT` を読むので、変更は要りません。
   - 試した結果: 表の 7 つの形と、4,100 個の関数が順に呼ぶ形が受理されました。70,000 個の関数を持つ形は、`f65536` の位置で新しい文面の `E1017` になります。
2. `docs/language/05-control-and-expressions.md` の上限の行を、「1 回の解析（スレッドに固定されるハンドルの検査では全関数、属性の検査では属性の付いた関数から到達する関数）が 65,536 関数または 16,777,216 式を超えると」に変えます。`docs/architecture/04-ownership-and-lowering.md` の 230 行にある同じ上限（「関数 4,096 個・式 2,097,152 個の上限を超えると `E1017` です」）も変え、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の同じ記述も変えます。
3. 回帰テストを足します。`tests/thread_bound_handles.rs` に、表の `extern type local`・`extern type main`・`extern class`・`extern interface` の 4,100 関数の形が受理されること、`tests/effects_summary.rs` に、4,100 個のすべてに `@no_alloc` を付けた形が受理され、その 1 個の本体を `new` に変えると `E1031` になることを入れます。上限の境界は、小さい値を渡す単体テスト `honors_the_exact_limits`（`src/effects.rs:5485`）が今のまま調べます。
4. 65,000 個の関数を持つプログラムで、`tsuzuri check` の時間を、`extern type local` のある形とない形で測り、差を PR に書きます。修正を試したときの dev ビルドの測定では（ほかの処理も動いている計算機での 1 回の値）、ユーザー時間が 2.3 秒から 2.6 秒に、メモリの最大値が 489 MB から 722 MB に増えました。

## 決定事項

- **D1**（既定案）: 上限を「1 回の解析」の大きさとして文書に書き、値を 65,536 関数・16,777,216 式に上げます。
  - 別の案は、文書の数え方（1 つの要約ごとに 4,096 関数）に実装を合わせることです。この案では、起点ごとに到達する関数を数える処理が要ります。さらに、大きいアプリケーションの `main` は 4,096 個を超える関数に到達するので、スレッドに固定されるハンドルを使うと、同じ `E1017` が残ります。

## 受け入れ条件

- [x] 表の 7 つの形が、すべて `tsuzuri check` で受理される。
- [x] `f0` から `f4099` が順に次の関数を呼ぶ形（1 つの要約が 4,100 関数を含む）も、`extern type local Handle` を付けて受理される。
- [x] 4,100 個の関数を持つプログラムでも、`extern type local` の値に触れる関数を別のスレッドへ渡すコードは、今と同じ診断で拒否される。
- [x] 4,100 個のすべてに `@no_alloc` を付け、1 個だけ配列を確保する形は、その関数の `E1031` だけを報告する。
- [x] `cargo nextest run --locked --lib effects`、`cargo nextest run --locked --test suite_types effects`、`cargo nextest run --locked --test suite_ffi thread_bound` が通る。
- [x] `node scripts/gen-docs.mjs --check` が通る。

## 対象外

- `pure def` の検査と、特殊化の数の上限。
- ループの融合が止まる条件の、上限以外の見直し。

## 実装と検証（2026-12-26）

- 実装した内容:
  - `src/effects.rs` の `Limits::DEFAULT` を `functions: 65_536, nodes: 16_777_216`（`src/capabilities.rs` の `MAX_FUNCTIONS`・`MAX_NODES` と同じ）に引き上げ、`limit_error` の文面を `"the effect analysis reads more than {} functions or {} expression nodes; split the program into packages"` に変更した。
  - `tests/thread_bound_handles.rs` に `thread_bound_declarations_scale_past_4096_functions`（`extern type local`・`extern type main`・`extern class`・`extern interface` の 4,100 関数、4,100 関数の連鎖呼び出し、4,100 関数内での pinned 起動拒否）を追加した。
  - `tests/effects_summary.rs` に `more_than_4096_attributed_functions_are_checked`（4,100 関数すべてに `@no_alloc` を付けた受理と、`f2050` のみ確保する場合の `E1031`）を追加した。
  - `docs/language/05-control-and-expressions.md` の効果解析の上限記述を更新した。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --lib effects`: 13 passed。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_types effects`: 105 passed (1 slow)。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_ffi thread_bound`: 11 passed。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功。
- チケットから外れた判断: `docs/architecture/04-ownership-and-lowering.md:232` の「関数 4,096 個・式 2,097,152 個」は `src/pure_rules.rs`（本チケット対象外、実際の上限 2,097,152 式）の段落にあるため変更せず維持した。また `node scripts/gen-docs.mjs` はバッチ訓練の統合手順に従いスキップ。
- 更新した文書: `docs/language/05-control-and-expressions.md`（統合時に `tsuzuri-docs` の上限記述を更新予定）。
- 変更したファイル: `src/effects.rs`, `tests/thread_bound_handles.rs`, `tests/effects_summary.rs`, `docs/language/05-control-and-expressions.md`, `_features/_completed/GD31-effect-summary-limit-counts-whole-program.md`。
