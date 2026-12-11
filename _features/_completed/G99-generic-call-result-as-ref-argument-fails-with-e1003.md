# G99: 借用の仮引数（`Debug.print` など）の実引数に、総称関数の呼び出しを直接書くと `E1003` になる

| 項目 | 内容 |
| --- | --- |
| ID | G99 |
| 優先度 | P2（結果を `let` で束縛してから渡せば通る。直接書く形だけが、原因と関係の薄い位置と文言の型エラーになる） |
| 規模 | S（型検査の、実引数への期待型（ヒント）の伝播の 1 経路の見込み。原因の特定を含む） |
| 依存 | – |
| 後続 | – |
| 関連 | [A59](A59-pipe-topic-borrows-immutable-place.md)（検査のプログラムを書く際に発見） |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 13 の A59 の実装で発見。A59 と無関係の既存の動作なので、分離して起票） |
| 承認 | 不要（受理されるべきプログラムを受理する。仕様どおりの動作だった場合は、手順 1 で記録して閉じる） |
| 主な影響ファイル | `src/check/checker_expr.rs`, `tests/frontend.rs`, `tests/parameter_conventions.rs`, `docs/language/03-types-and-memory.md`, `Tsuzuri-Reference` の `docs/stdlib/text/text.md` |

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

- [x] 上のプログラムが通り `5` を出力する（または、手順 1 の決定のとおりの診断になる）。
- [x] `cargo nextest run --locked --test suite_frontend --test suite_types` が通過する。

## 対象外

- `Debug.print` の出力の形式。

## 調査・実装・検証（2026-12-11）

- **仕様の確認**: `docs/language/03-types-and-memory.md` の一時値借用規則では、借用仮引数（`ref T`・`ref 'a`）に値の式（関数呼び出し結果、演算子式、リテラル等）を渡した場合は一時値を生成して共有借用する。したがって `Debug.print (Maybe.default_value 0 m)` は `let` 束縛経由と同一に受理されて `5` を出力すべきである。
- **原因と修正**: `src/check/checker_expr.rs` の `settle_argument_hint`・`argument_sees_result` において、外側の借用仮引数からの期待型ヒント `ref 'b` が、内側の総称関数呼び出しの実引数（`0` と `m`）が値型として型変数を確定する前に適用されていたため、`Maybe.default_value` の型変数 `'a` が `ref 'b` と単一化されて `E1003` となっていた。値式の実引数ではそのまま `ref` への確定を行わず、プレース実引数では実引数の値型が参照を保持しているか・型クラス制約が参照型を許容するかを `settle_place_argument_hint` で確認してからヒントを適用するよう修正した（実際に参照を返す総称関数 `pick_ref true (ref x) (ref y)` 等も維持）。
- **検証**: `tests/frontend.rs` に `Debug.print (Maybe.default_value 0 m)`、`let` 束縛経由、単相関数呼び出し、演算子式、利用者定義の単相・多相借用仮引数関数、および参照を返す総称関数の検査を追加し、`tests/parameter_conventions.rs` の `pass_through_calls_keep_their_types`（A27 当時に将来の規則待ちとしていた `id (id input)`・`id (id 41)` の一時借用 IR 一致検査）と `docs/language/03-types-and-memory.md`・`Tsuzuri-Reference`（`docs/stdlib/text/text.md`）の旧制限記述を更新した上で、`suite_frontend`・`suite_types`・`suite_ownership` 全件通過を確認した。
