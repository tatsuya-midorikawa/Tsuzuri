# C19: スタック値ベースのゼロアロケーション反復プロトコル（値型 `Iterator` と `for ... in` のインライン単相化展開）

| 項目 | 内容 |
| --- | --- |
| ID | C19 |
| 優先度 | P2（`Seq.defer` の毎要素ヒープクロージャ確保をなくし、`Regex.find_iter`・`split`・トークナイザを Rust `Iterator` と同じく確保ゼロ・インラインループ化する） |
| 規模 | XL |
| 依存 | [C07](_completed/C07-iteration-protocol.md), [A06](_completed/A06-typeclass-extensions.md), [A13](_completed/A13-exclusive-borrow-fields.md), ([A46](_completed/A46-union-named-regions.md)) |
| 後続 | – |
| 関連 | [B17](B17-while-let-conditional-loop.md), [PR03](../_perfs/_completed/PR03-zero-cost-abstractions.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-regex` / Rust `regex::Regex::find_iter` との短文 256B ベンチマーク比較と `std/Seq.tz` の確保構造分析から起票） |
| 承認 | 要確認（型クラス設計：関連型 `type Item` の導入か、単一パラメータ構造／組み込み反復規約か、および既存 `Seq<'a>` との共存方針の確定） |
| 改善する劣位 | 既存の反復型 `Seq<'a>`（C07）は `Seq.defer (\() -> ...)` により **1 要素進むごとに次の `Seq` のヒープクロージャを確保**するため、短文の正規表現検索や行分割で `Vec` 返却よりむしろ遅くなり、`*_into (ref mut buf)` のような出力バッファ引き回し API を強いられる |
| 主な影響ファイル | `src/syntax.rs`, `src/parser.rs`, `src/check.rs`, `src/polymorph.rs`, `src/control.rs`, `src/ownership_control.rs`, `src/llvm_control.rs`, `std/Seq.tz`（または新規 `std/Iter.tz`）, `tests/iteration_protocol.rs`, `docs/language.md`, `docs/architecture.md` |

## 目的

[C07](_completed/C07-iteration-protocol.md) が「現行の型クラスでは associated element type を表現できないため Phase 1 として `Seq<'a>` を導入する」と記録していた次の段階として、**スタック上の状態レコード `S` を `ref mut S` でインプレース更新するゼロアロケーション反復プロトコル**を導入し、`for x in source do ...` をヒープ確保 **0 回**・単相化インライン `while` ループへ直接展開できるようにする。

## 現状

- 256 B 短文に対する `Holmes`（3 ヒット）のベンチマーク実測値：
  - Rust `re.find_iter(hay)`（スタック値イテレータ、ヒープ確保 **0 回**）: **45 ns**
  - Tsuzuri 再利用バッファ版 `find_all_into (ref re) hay (ref mut buf)`: **39 ns**
  - Tsuzuri 都度確保版 `find_all (ref re) hay -> Vec<i64>`: **104 ns**（1 回の `malloc/free` が時間の 62% を占める！）
- もし Tsuzuri の既存の `Seq<(i64 * i64)>`（`std/Seq.tz`: `record Seq<'a> { head: Maybe<'a>, step: Maybe<unit -> (Seq<'a> * Maybe<'a>)> }`）で `find_iter` を実装すると、3 ヒットの反復で **3〜4 回のクロージャ環境ヒープ確保と間接関数呼び出し**が発生し、1 回だけ `Vec` を確保する `find_all` よりもさらに遅くなってしまう。
- その結果、高性能ライブラリを書くたびに `find_all` と `find_all_into` の 2 系統の API を用意するか、コールバック関数を渡す内部イテレータにするしかなかった。

## 仕様（案）

既存の `Seq<'a>`（遅延リスト・無限列・型消去ストリームとして有用）は 100% 互換のまま維持し、スタック値イテレータを `for ... in` で直接回せるようにする：

- **1. 反復型表現の選択肢（着手前に設計レビューで 1 つに確定）**:
  - **案 A（型クラスへの関連型 `type Item` または出力型パラメータの導入 — 本命）**:
    ```tsuzuri
    class Iterator<'it> {
        type Item
        def next :: ref mut 'it -> Maybe<Item>
    }
    ```
    （あるいは既存の単一型パラメータ型クラスの範囲内で書ける **パラメータ化カーソル型 `record Iter<'state, 'item>` / 構造プロトコル**、または `IntoIter` 相当の変換）。案 A の関連型（出力決定型）は他のコレクション抽象にも広く役立つ一方、単一化器（`src/polymorph.rs`）への影響が大きいため、より小さく入る案 B：
  - **案 B（ゼロアロケーション `Step<'s, 'a>` / `Cursor` 値型）**:
    ```tsuzuri
    record Iter<'s, 'a> {
        state: 's,
        step: pure (ref mut 's -> Maybe<'a>), // または関数ポインタ／単相化ラムダ
    }
    ```
    ただし関数値フィールド経由だと間接呼び出しが残るケースがあるため、`for x in expr do body` がコンパイル時に具象イテレータ型の `next :: ref mut IterState -> Maybe<Elem>` を**直接呼び出しに単相化**してインライン展開できる案 A（または組み込み認識型クラス `Iterator`）が性能面で最も優れる。
- **2. `for pattern in iter do body` の下降と所有権（[A46](_completed/A46-union-named-regions.md) 連携）**:
  - 配列・スライス・リスト・文字列・整数範囲・`Channel`・`Seq` に対する既存の直接 `for` 下降は **1 byte も変えない**。
  - それ以外の型 `I` が `Iterator` を実装するとき、以下と等価な単相化ループに展開する：
    ```tsuzuri
    let mut $it = iter
    while let Maybe.Some pattern = Iterator.next (ref mut $it) do
        body
    ```
  - 入力スライスを借用するイテレータ（例: `record Matches {r} { re: ref {r} Regex, hay: ref {r} [ubyte], pos: i64 }`）も既存の借用レコード（A09 / A12）および [A46](_completed/A46-union-named-regions.md) の規則でそのまま型安全に表現でき、ループ終了時に借用が自動で解放される！

## 設計

1. 案 A（出力関連型または機能従属を持つ `Iterator` クラス）と案 B のコンパイラ複雑度・生成アセンブリ（間接呼び出しゼロで完全インライン化されること！）を比較して仕様を確定する。
2. `src/control.rs`・`src/ownership_control.rs`・`src/llvm_control.rs` で `Iterator` 実装型の `for ... in`（`break` / `continue` / スコープ `Drop` / A20 `diverge` 効果を含む）を実装する。
3. 代表的なゼロ確保イテレータ（`String.split_iter` / `Utf8String.lines_iter` / `Regex.find_iter` 等）で `Alloc.count == 0` と手書き `while` ループ同等の機械語を確認する。
4. `docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- 借用レコード型イテレータ（例: バイト列の行分割・トークン走査）を `for span in split_lines hay do ...` で回した際、ヒープ確保回数（`Alloc.count`）が **0 回** であり、手書き `while` ループと同一のチェックサム・同等の実行速度になることを native / WASM（`-O0` / `-O3`）で検証する。
- ループ途中の `break` / `continue`、イテレータ自身が `Drop` リソースを持つ場合のループ脱出時 1 回解放、イテレータ生存中の元スライス書き換え拒否（`E1014`）を検証する。
- 既存の配列・リスト・文字列・範囲・`Seq` の `for` ループの IR が 1 byte も変わらないことを確認する。

## 受け入れ条件

- [ ] ユーザー定義のスタック値イテレータを `for ... in` で回した際にヒープ確保 0 回・直接呼び出し（インライン展開可能）へ下降する。
- [ ] 借用を持つイテレータの寿命検査（`E1013` / `E1014`）および `Drop` 解放が完全に健全である（ASan 通過）。
- [ ] 既存の `Seq<'a>` および組み込み型の `for` ループと 100% 互換であり、未使用コードの IR を変えない。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- `Seq<'a>` の削除（無限遅延列や型消去用途のため維持する）。
