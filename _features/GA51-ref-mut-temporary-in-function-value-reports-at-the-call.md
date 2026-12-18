# GA51: 関数値の本体で `ref mut` の仮引数へ一時値を渡すと、ラムダ式の本体の位置ではなく、関数値を呼ぶ位置で `E1003`（expected ref mut …, found i32）になる

| 項目 | 内容 |
| --- | --- |
| ID | GA51 |
| 分類 | 不具合（診断の位置と文言） |
| 優先度 | P3（拒否されるプログラムで、エラーの位置と文言が原因を指さない。受理するべきプログラムを拒否してはいない） |
| 規模 | S |
| 依存 | [PW08](../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA32](_completed/GA32-two-parameter-lambda-calling-debug-print-fails-with-e1015.md)（実装中に見つけた。共有参照の `ref 'a` の仮引数を直した） |
| 親 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | todo |
| 起票 | 2026-12-18（Wave 8（PW08）の実装とレビューの中で見つけた問題。`train/all`（Wave 8 の 9 件を統合したコンパイラ）と、Wave 8 の前のコンパイラ（`tsuzuri 2026.12.14+stable.1`）で再現を確かめた。独立レビューは未実施） |
| 承認 | 不要（診断の位置と文言を直す。受理するプログラムは変えない） |
| 影響 | 型を書かない `let` のラムダ式の本体で、`ref mut 'a` の仮引数に演算の結果などの一時値を渡す形 |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/parameter_conventions.rs` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-18、macOS Arm64。Wave 8 を統合したコンパイラ）:

```text
def bump :: ref mut 'a -> unit = \_x -> ()
let f = \a b -> bump (a + b)
f 1 2
// 3:3: error[E1003]: expected ref mut an undetermined type, found i32
// 3:5: error[E1003]: expected ref mut an undetermined type, found i32
```

- 一時値 `a + b` は排他借用の場所にならないので、プログラムを拒否するのは正しい動作です。ただし、エラーは呼び出し `f 1 2` の実引数の位置に出て、原因の `bump (a + b)` を指しません。
- GA32 は、共有参照の `ref 'a` の仮引数への同じ形（`Debug.print (a + b)`）を直しました。`ref mut 'a` の場合は、型変数が `ref mut` の型に決まり、呼び出しの位置で整数と合わずにエラーになります。

## 進め方

1. 原因を確かめる（GA32 の `coerce_argument` の変更が、`ref mut` を対象にしていない理由と、型変数が決まる時点）。
2. `bump (a + b)` の位置で、一時値を排他借用できないことを示す診断にする。確認: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership parameter_conventions::`。
3. 再現のプログラムで、エラーの位置が `a + b` を指すことを確かめるテストを足す。

## 受け入れ条件

- [ ] 「現状」のプログラムのエラーが、`bump (a + b)` の `a + b` の位置に出て、一時値を排他借用できないことを示す。
- [ ] GA32 のテストが変わらず通る。

## 対象外

- 一時値を `ref mut` の仮引数へ渡せるようにすること（言語の規則の変更）。
