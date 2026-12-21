# GA46: 部分適用を入れ子にしてコールバックに直接書くと `E1003` になる（`Array.map (twice (add 3)) xs`。`let t = twice (add 3)` と束縛すると通る）

| 項目 | 内容 |
| --- | --- |
| ID | GA46 |
| 分類 | 不具合（型検査。受理するべきプログラムを拒否する） |
| 優先度 | P2（GA31 が直した直接の部分適用の、1 段深い形。`let` で束縛すれば通る） |
| 規模 | S |
| 依存 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA31](_completed/GA31-inline-partial-application-as-read-callback-fails-with-e1003.md)（実装中に見つけた。同じ仕組みの 1 段深い形）, [GA29](_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md) |
| 親 | [PW10](../../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | done |
| 起票 | 2026-12-18（Wave 8（PW08）の実装とレビューの中で見つけた問題。`train/all`（Wave 8 の 8 件を統合したコンパイラ）と、Wave 8 の前のコンパイラ（`tsuzuri 2026.12.14+stable.1`）で再現を確かめた。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する） |
| 影響 | 要素を借用で読むコールバックの位置に、総称関数の部分適用の引数として別の部分適用を書く形 |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/parameter_conventions.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-18、macOS Arm64。Wave 8 の前のコンパイラと、Wave 8 を統合したコンパイラの両方で同じ結果）:

```text
def add :: i64 -> i64 -> i64 = \a b -> a + b
def twice :: own ('a -> 'a) -> own 'a -> 'a = \f x -> f (f x)
let xs = [1, 2, 3]
Array.sum (ref (Array.map (twice (add 3)) (ref xs)))
// 4:34: error[E1003]: expected ref an undetermined type, found i64
```

- `let t = twice (add 3)` と束縛してから `Array.map t` に渡すと通ります（GA31 の調査の結果）。
- 見込みの原因（GA31 の調査による）: 外側の呼び出し `twice …` の結果の型と期待型の早い単一化が、制約がないので成功し、内側の `add 3` を検査する前に `'a` が `ref T` に決まります。GA31 の `leaves_hint_to_adapter`（`call_expression_with_soft`）は、外側の呼び出しの結果だけを見ています。

## 進め方

1. 原因を確かめる。
2. 内側の実引数が外側の型変数を値の型に決める場合も、`let` に束縛した形と同じ型に決める。確認: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership parameter_conventions::`。
3. 再現をテストに足す。期待値は `let` に束縛した形の結果（`7 + 8 + 9 = 24`）。

## 受け入れ条件

- [x] 「現状」のプログラムが受理され、`24` を返す。
- [x] GA29・GA31 のテストが変わらず通る。

## 対象外

- 部分適用の性能（[PR70](../../_perfs/_completed/PR70-typed-ir-simplifier-inlining-and-case-of-known-constructor.md)）。

## 実装と検証（2026-12-21）

- **原因**: `src/check/checker_expr.rs` の `call_expression_with_soft` で、`leaves_hint_to_adapter` が外側の呼び出し結果と期待型への早い単一化が成功するか・制約候補を保てるかだけを見ていた。そのため `twice` のように型変数にクラス制約がない場合、`add 3` や `\x -> x + 1` を検査する前に `'a := ref ?e` へ単一化されて `E1003` / `E1005` になっていた。一方、静的に早い単一化を省略すると `wrap () (\u -> u.tag)` や `twice (\u -> { let _ = u.tag; u })` のようなフィールドアクセスや非 `Copy`（`string`）ラムダが文脈型 `ref T` を失い `E1007` / `E1012` で失敗する（Copilot Round 1 指摘）。
- **変更**:
  - `leaves_hint_to_adapter` は GA31 の契約（3 引数・早期単一化可否と制約候補維持）に維持し、呼び出し末尾をプライベート構造体 `CallTail` と `check_call_tail` へ抽出した。
  - `retries_hint_with_adapter` を追加し、`!self.in_callback_retry` かつ `result` の未確定型変数（`Type::Infer(_)`）が `hint` の `Type::Reference(_, false)` に対応して実引数がある場合、ウォーターマーク（`begin_watermark` / `commit_watermark` / `rollback_watermark`）で次の 2 段階試行を行うようにした（診断リプレイ中のみ `in_callback_retry = true` にしてネストした不正コールバックの指数的リトライを防ぎつつ、文脈型付きラムダやフォールバック内の独立したコールバック再試行を維持: Copilot Round 2・3 指摘）。
    1. 早期ヒントありで `check_call_tail` を実行し、エラー・新規リカバリ・`has_failing_ref_constraint`（充足不能な参照クラス制約）がいずれもなければ確定する（`wrap () (\u -> u.tag)`、`twice (\u -> { let _ = u.tag; u })`、`string` コールバック、およびラムダ内 `Array.map (twice (add 3)) (ref xs)` の文脈型を保持）。
    2. 失敗したらロールバックし、早期ヒントなしで再試行して `callback_adapter` に委ねる（`twice (add 3)`、`twice (twice (add 3))`、`twice (\x -> x + 1)`、`wrap_unit () (add 3)`、`twice (Int.max 2)` を受理）。
    3. 両試行が失敗したら `in_callback_retry = true` を設定して元の `recovering` / `quiet` 状態で診断・リカバリ経路を実行する。
  - `tests/parameter_conventions.rs` の `nested_partial_applications_pass_read_callbacks_like_their_let_forms` に `wrap_unit () (\u -> u.tag)`、`wrap_unit () (add 3)`、`twice (\u -> { let _ = u.tag; u })`、`string` コールバック 2 件、`twice (Int.max 2)`、複合ネスト 2 件、および 16 段ネストの不正コールバック（`missing`）を追加した。
- **検証**:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership -E 'test(parameter_conventions)'`: 通過
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend`: 通過
  - `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-pr-ready.mjs --base origin/main`: 通過
- **変更ファイル**: `src/check/checker_expr.rs`, `tests/parameter_conventions.rs`, `_features/_completed/GA46-nested-partial-application-as-read-callback-fails-with-e1003.md`
- **注記**: 遅延されるホットスポット文書（`docs/language.md`, `docs/architecture.md`, `_features/README.md`, `_perfs/README.md`）および `gen-docs` / `repo-kb build` はバッチ統合時にまとめて更新する。なお `Array.map (wrap (\u -> u.tag)) (ref items)` は `wrap` 呼び出しが第 2 引数の `ref items` より先に検査される既存の順序制約のため、保存ケースはパイプライン形 `ref items |> Array.map (wrap (\u -> u.tag))` で検証した。
