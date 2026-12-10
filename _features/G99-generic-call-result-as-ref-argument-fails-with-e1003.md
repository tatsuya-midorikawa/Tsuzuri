# G99: 借用の仮引数（`Debug.print` など）の実引数に、総称関数の呼び出しを直接書くと `E1003` になる

| 項目 | 内容 |
| --- | --- |
| ID | G99 |
| 優先度 | P2（結果を `let` で束縛してから渡せば通る。直接書く形だけが、原因と関係の薄い位置と文言の型エラーになる） |
| 規模 | S（型検査の、実引数への期待型（ヒント）の伝播の 1 経路の見込み。原因の特定を含む） |
| 依存 | – |
| 後続 | – |
| 関連 | [A59](_completed/A59-pipe-topic-borrows-immutable-place.md)（検査のプログラムを書く際に発見） |
| 状態 | todo |
| 起票 | 2026-12-10（バッチトレイン 13 の A59 の実装で発見。A59 と無関係の既存の動作なので、分離して起票） |
| 承認 | 不要（受理されるべきプログラムを受理する。仕様どおりの動作だった場合は、手順 1 で記録して閉じる） |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/frontend.rs` |

## 現状

- 再現（2026-12-10、win32-x64、`main` の `c7720c40` に G86・A59 を載せたコンパイラ）:

```text
def main :: unit -> i32 = \() ->
    let m = Maybe.Some 5
    Debug.print (Maybe.default_value 0 m)
    0
```

```text
Main.tz:3:40: error[E1003]: expected an integer, found ref i32
  3 |     Debug.print (Maybe.default_value 0 m)
    |                                        ^
  note: required by this integer literal
    --> Main.tz:2:24
  2 |     let m = Maybe.Some 5
    |                        ^
```

- 次の形は通り、`5` と `6` を出力する: `let shown = Maybe.default_value 0 m` の後の `Debug.print shown` と `Debug.print (shown + 1)`。
- 原因の見立て（A59 の実装者の報告による。確かめていない）: 借用の仮引数（`ref 'a`）の期待型が、実引数の総称関数の呼び出しの中へそのまま伝わり、型変数が `ref i32` に決まる。`src/check/checker_expr.rs` の `argument_hint`・`defers_argument_hint` の周辺。

## 進め方

1. `docs/language.md` の、借用の仮引数への実引数（値の式を渡したときの一時の借用）の規則を確かめ、上の形が受理されるべきかを決める。受理されるべきでない場合は、理由を記録し、診断の位置と文言だけを直す。
2. 上のプログラムと、通る形を検査として書く。総称でない関数の呼び出し、演算子の式、ほかの借用の仮引数を持つ関数（利用者の定義）の場合も並べる。
3. 期待型の伝播を直す。

## 受け入れ条件

- [ ] 上のプログラムが通り `5` を出力する（または、手順 1 の決定のとおりの診断になる）。
- [ ] `cargo nextest run --locked --test suite_frontend --test suite_types` が通過する。

## 対象外

- `Debug.print` の出力の形式。
