# A48: 明示的共有借用 `ref <rvalue>` に対する文末寿命一時スロットへの自動昇格

| 項目 | 内容 |
| --- | --- |
| ID | A48 |
| 優先度 | P2（`Eq.eq (ref s) (ref "lit")` や `build (ref (Vec.to_array v))` で強制される使い捨て `let` 変数をなくし、SLOC と記述摩擦を減らす） |
| 規模 | S |
| 依存 | [A27](A27-call-argument-reference-hint.md), [D13](D13-interpolation-hole-temporaries.md), [A37](A37-index-base-place-borrow.md) |
| 後続 | – |
| 関連 | [A40](A40-reference-operands.md), [A44](../A44-byte-string-and-slice-rest-patterns.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-regex` を参考にした正規表現実装 16 モジュール中で頻発した `E1013: borrow requires a local place` から起票） |
| 承認 | 承認済み（実装時、委任で確定: 共有借用 `ref <rvalue>` の一時寿命範囲を包含する最小の文／分岐評価単位の終端とし、排他借用 `ref mut <rvalue>` は引き続き拒否） |
| 改善する劣位 | 暗黙借用は一時値を受け取れる一方、明示的に `ref "std"` や `ref (Vec.to_array v)`・`ref [1, 2]` と書いた瞬間に `E1013`（`borrow requires a local place; bind the temporary with 'let' first`）で拒否され、1 回限りのダミー `let` が多発する |
| 主な影響ファイル | `src/check.rs`, `src/ownership.rs`, `src/ownership/checker_body.rs`, `src/llvm/emitter_expr.rs`, `tests/borrow_syntax.rs`, `spec/rules/OWN.md`, `docs/language.md`, `docs/architecture.md` |

## 目的

共有借用式 `ref <expr>`（記号形式 `&<expr>`）において、`<expr>` がプレースでない値式（文字列／配列／レコードリテラル、関数呼び出し結果、算術・構築式など）である場合にも、現在の文（または包含する最外式）の終端まで生存して逆順解放される匿名一時スロットへ自動的に束縛し、`E1013` なしで安全に借りられるようにする。

## 現状

- Tsuzuri では関数呼び出しの暗黙借用（`BorrowOperand`）や文字列補間の穴（[D13](D13-interpolation-hole-temporaries.md)）では一時値を借用して文末で破棄する機構がすでに稼働している。
- ところがユーザーが明示的に `ref` を書いた途端（Edition 2026 コードや、ジェネリック関数 `Eq.eq (ref suite) (ref "std")`、パイプラインやタプル／構造体コンストラクタ引数、スライス構築 `Bset.build (ref (Vec.to_array col_bytes))` 等）、`Checker` が「`ref` のオペランドは既存のローカル場所（place）でなければならない」として `E1013` を出す。
- 今回の `tz-regex` 実装でも、`let s_std = "std"` や `let arr = Vec.to_array v; Bset.build (ref arr)` のような 1 回しか読まない一時 `let` を全モジュール合計で数十箇所書く必要があった。

## 仕様（案）

- **1. 共有借用 `ref <rvalue>` の受理と寿命**:
  - `<expr>` がプレース（ローカル、フィールド、参照外し、添字）である場合は現行から **1 byte も変えない**（そのプレース自体の loan を取る）。
  - `<expr>` がプレースでない値式（rvalue）である場合、コンパイラ内部の合成不変ローカル `$tmp`（`BorrowOperand` と同じ一時寿命枠）に `<expr>` の評価結果を格納し、その共有借用 `ref $tmp` として扱う。
  - **寿命境界（ダングリング完全防止！）**:
    - `$tmp` の寿命は **それを含む文（`let` 初期化文・式文・条件式評価単位）の終わり** までとする（**Rust の constant/rvalue static promotion のような暗黙のスコープ延長は行わない**か、静的リテラル以外は文末で厳格に閉じる！これにより `let r = ref (Vec.to_array v)` のようにローカル変数 `r` に束縛して次行へ持ち越そうとした場合や、関数の戻り値として `ref (make_string ())` を返そうとした場合は、`$tmp` が文末／関数末で破棄されるため既存の借用検査が **`E1013` で 100% 確実に拒否**する！）。
    - なお `let r = ref "hello"` のような純粋不変リテラルを許可するか否かは既存の文字列リテラル寿命規則と揃え、ヒープ所有を伴う一般の呼び出し結果 `let r = ref (f ())` は文末破棄により確実に `E1013` とする。
- **2. 排他借用 `ref mut <rvalue>` は引き続き禁止**:
  - `modify (ref mut (make_state ()))` のように直後に捨てられる一時値を排他借用して書き換えるコードは大半がバグ（元の変数を書き換えたつもりのミス）であるため、`ref mut <rvalue>` は従来どおりエラーで拒否し、必要なら明示的な `let mut` 束縛を要求する。
- **3. 破棄順序と効果**:
  - 同一文内に複数の `ref <rvalue>` がある場合、左から右へ評価し、文の終端で逆順に `Drop`／解放する（既存の `BorrowOperand` 一時フレームと同一規則）。

## 設計

1. `src/check.rs` の明示的 `Borrow(expr, false)` 検査で、`expr` がプレースでない場合に `BorrowOperand`（または合成一時スロット）へ降ろす。
2. `src/ownership/` で合成一時スロットにスコープ終端の解放と loan 寿命検査（文外・関数外への脱出を `E1013` で拒否、A31 の格納検査を含む）を適用する。
3. `src/llvm/emitter_expr.rs` で一時値を `temporaries` フレームへ登録し、文末／スコープ末で確実に `release_operand` / `drop_framed` する（メモリリークゼロ）。
4. `spec/rules/OWN.md`・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- `Eq.eq (ref suite) (ref "std")`、`Bset.build (ref (Vec.to_array v))`、`consume_ref (ref (a + b))` が受理され、文の終了時に一時文字列・一時配列が漏れなく解放されること（ASan および `Alloc` 統計でリーク 0 件、native / WASM の `-O0`・`-O3`）を検証する。
- **安全性・負例テスト（必須）**:
  - 関数から `ref (Vec.to_array v)` を直接返すと `E1013` で拒否されること。
  - `let r = ref (Vec.to_array v); r[0]` や外側 `Vec` への `Vec.push_mut (ref (make_str ())) (ref mut out)`（A31 格納脱出）が `E1013` で確実に拒否されること。
  - `ref mut (Vec.to_array v)` が引き続き拒否されること。
  - ユーザー `Drop` を持つ一時値の `ref (make_droppable ())` が呼び出し完了後に正しい逆順で 1 回だけ `drop` されること。

## 受け入れ条件

- [x] 式の位置の `ref <rvalue>` が一時 `let` なしで受理され、一時値が文末で漏れなく解放される（リーク・二重解放ゼロ）。
- [x] 文外・関数外・外部コンテナへの借用脱出（A31 含む）および `ref mut <rvalue>` が確実に拒否される。
- [x] 既存のプレースに対する `ref place` の型・診断・生成 IR が 1 byte も変わらない。
- [x] `spec/rules/OWN.md`・`docs/language.md`・`Tsuzuri-Reference` が更新されている（本レーンで `spec/rules/OWN.md`・`tests/conformance/OWN/OWN-034-*`・分割章 `docs/language/03-types-and-memory.md`・`docs/architecture/04-ownership-and-lowering.md` を更新済み。統合ブランチで `node scripts/gen-docs.mjs` により `docs/language.md` を再合成する）。

## 対象外

- `ref mut <rvalue>` の自動一時変数化（バグ防止のため対象外）。

## 決定事項（実装時、委任で確定）

- **D1（一時スロットの寿命境界と既存経路との整合）**: 明示的共有借用 `ref <rvalue>`（Edition 2026 の `&<rvalue>` を含む）は、`const_static`（静的 `.rodata`）および既存の単段階・非借用返却呼び出しの `temporary_borrows`（`BorrowOperand`）をそのまま維持しつつ、残る非プレース被演算子を `CompoundOwnershipMeta.explicit_rvalue_borrows` に記録する。プレースに対する `ref place` の型・診断・LLVM IR は 1 byte も変化しない。
- **D2（文末寿命検査と逆順破棄）**: 所有権検査では合成不変ローカル `$tmp` を `let` 初期化式・ブロック末尾・分岐アーム・短絡論理演算・ループ反復・関数本体の各評価単位（`stmt_temps`）に登録し、境界終了時の参照脱出・A31 外部格納脱出・複数一時値間の逆順 `Drop` 整合性を `E1013` で検査する。文字列リテラルもヒープ所有値と同一の文末寿命規則に従わせ、静的昇格は行わない。LLVM 下降では対応する `scopes` フレームに一時スロットを登録し、通常終了・分岐・`break`／`continue`・例外送出の全経路で逆順に `drop_framed` する。
- **D3（排他借用 `ref mut <rvalue>` の維持）**: `ref mut <rvalue>` は従来どおり `E1013`（`borrow_of_temporary`）で拒否する。

## 検証結果

- `cargo fmt --all -- --check`: PASS
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: PASS
- `node scripts/check-spec.mjs`: PASS（`OWN-034` 追加）
- `node scripts/slot.mjs -- node scripts/conformance.mjs target/debug/tsuzuri.exe --rule OWN-034`: 2/2 PASS（native / wasm32 × `-O0` / `-O3`）
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend -E "test(/borrow_syntax|constants/)"`: PASS（`Alloc` 統計によるリーク 0 件および利用者 `Drop` 逆順実行検証を含む）
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership --test suite_types -E "test(/text_class|user_drop|types_ownership|an_early_exit_before_the_call/)"`: PASS

