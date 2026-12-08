# C19: スタック値ベースのゼロアロケーション反復プロトコル（値型 `Iterator` と `for ... in` のインライン単相化展開）

| 項目 | 内容 |
| --- | --- |
| ID | C19 |
| 優先度 | P2（`Seq.defer` の毎要素ヒープクロージャ確保をなくし、`Regex.find_iter`・`split`・トークナイザを Rust `Iterator` と同じく確保ゼロ・インラインループ化する） |
| 規模 | XL |
| 依存 | [C07](C07-iteration-protocol.md), [A06](A06-typeclass-extensions.md), [A13](A13-exclusive-borrow-fields.md), ([A46](A46-union-named-regions.md)) |
| 後続 | – |
| 関連 | [B17](../B17-while-let-conditional-loop.md), [PR03](../../_perfs/_completed/PR03-zero-cost-abstractions.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-regex` / Rust `regex::Regex::find_iter` との短文 256B ベンチマーク比較と `std/Seq.tz` の確保構造分析から起票） |
| 承認 | 承認済み（2026-12-08、組み込み 2 引数型クラス `Iterator<Self, Item>`＋関数従属解決、オプトイン `std/Iter.tz` および `Regex.*_iter` を実装） |
| 改善する劣位 | 既存の反復型 `Seq<'a>`（C07）は `Seq.defer (\() -> ...)` により **1 要素進むごとに次の `Seq` のヒープクロージャを確保**するため、短文の正規表現検索や行分割で `Vec` 返却よりむしろ遅くなり、`*_into (ref mut buf)` のような出力バッファ引き回し API を強いられる |
| 主な影響ファイル | `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/formatter.rs`, `src/docgen.rs`, `src/api_diff.rs`, `src/semantic_api.rs`, `src/guide_std.rs`, `src/derive.rs`, `src/check.rs`, `src/check/checker_expr.rs`, `src/exceptions.rs`, `src/polymorph.rs`, `src/polymorph/classes.rs`, `src/control.rs`, `src/ownership/checker_body.rs`, `src/stdlib.rs`, `crates/tsuzuri-stdlib/src/lib.rs`, `std/Iter.tz`, `std/Regex.tz`, `vsc/src/core.ts`, `scripts/check-cli-docs.mjs`, `tests/iteration_protocol.rs`, `tests/borrowed_records.rs`, `tests/std_argument_order.rs`, `tests/std_examples.rs`, `docs/language/05-control-and-expressions.md`, `docs/architecture/04-ownership-and-lowering.md` |

## 目的

[C07](C07-iteration-protocol.md) が「現行の型クラスでは associated element type を表現できないため Phase 1 として `Seq<'a>` を導入する」と記録していた次の段階として、**スタック上の状態レコード `S` を `ref mut S` でインプレース更新するゼロアロケーション反復プロトコル**を導入し、`for x in source do ...` をヒープ確保 **0 回**・単相化インライン `while` ループへ直接展開できるようにする。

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
- **2. `for pattern in iter do body` の下降と所有権（[A46](A46-union-named-regions.md) 連携）**:
  - 配列・スライス・リスト・文字列・整数範囲・`Channel`・`Seq` に対する既存の直接 `for` 下降は **1 byte も変えない**。
  - それ以外の型 `I` が `Iterator` を実装するとき、以下と等価な単相化ループに展開する：
    ```tsuzuri
    let mut $it = iter
    while let Maybe.Some pattern = Iterator.next (ref mut $it) do
        body
    ```
  - 入力スライスを借用するイテレータ（例: `record Matches {r} { re: ref {r} Regex, hay: ref {r} [ubyte], pos: i64 }`）も既存の借用レコード（A09 / A12）および [A46](A46-union-named-regions.md) の規則でそのまま型安全に表現でき、ループ終了時に借用が自動で解放される！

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

- [x] ユーザー定義のスタック値イテレータを `for ... in` で回した際にヒープ確保 0 回・直接呼び出し（インライン展開可能）へ下降する。
- [x] 借用を持つイテレータの寿命検査（`E1013` / `E1014`）および `Drop` 解放が完全に健全である（ASan 通過）。
- [x] 既存の `Seq<'a>` および組み込み型の `for` ループと 100% 互換であり、未使用コードの IR を変えない。
- [x] `docs/language.md`・`Tsuzuri-Reference` が更新されている（バッチトレイン規約に従い分割章ソース `docs/language/05-control-and-expressions.md`・`docs/architecture/04-ownership-and-lowering.md` を更新）。

## 実装と検証（2026-12-08）

- **実装概要**:
  - **組み込み型クラス `Iterator<Self, Item>` と関数従属単相化**: `Index<Self, Key, Output>`・`Neg<Self, Output>` と一貫する 2 型引数組み込みクラス `Iterator<Self, Item>`（メソッド `Iterator.next :: ref mut Self -> Maybe<Item>`、`dispatch_positions("Iterator", 2) == &[0]`）を導入し、`ConstraintExpr.extra_args`（`FRONTEND_FORMAT = 46`）によって関数シグネチャ・条件付きインスタンスでの `Iterator<'it, 'a> => ...` および `@'it : Iterator<'a>` 制約記述に対応。`FamilyKind::IteratorItem` と `Classes::extend_determined_variables` により `Self` から `Item` を一意決定し、`Specializer` で具象型の `$instance.N.next` への直接静的呼び出しへ単相化した（重複 `Self` ヘッダ・組み込み反復型上書き・オーファン実装は `E1016`、`dyn Iterator` は `E1028`）。
  - **`for ... in` 下降と借用分離**: `src/control.rs` の `iterator_loop` で配列・リスト・`Vec`・文字列・整数範囲・`Seq`・`Channel`／`ReceiveOnly` の既存下降を維持したまま、`Iterator` 実装型（値渡しおよび `ref mut Self` によるインプレース部分消費）をスタック局所 `$iterator_owner` に対する `$class.Iterator.next`（`::Maybe.Maybe` 完全修飾照合）のループへ下降。共有借用フィールドを持つ単一 region 反復子に対して生成メソッドへ `{ a r }`（`ref mut { a } Self { r } -> Maybe<Item { r }>`）を付与し、`src/ownership/checker_body.rs` の `E::Slice` で参照外し内容の `through` 伝播を追加することで、ステップごとの排他借用 `{ a }` と内部スライス／[A46](A46-union-named-regions.md) 共用体の共有借用 `{ r }` を分離しつつ lending 反復子のステップ外漏出も `E1013`／`E1014` で防止した。
  - **標準ライブラリ `std/Iter.tz`（37 公開関数）と `Regex.*_iter`（3 公開関数）**: オプトイン `std/Iter.tz`（生成子 `empty`・`once`・`repeat_n`・`range`・`slice`・`drain_back`・`unfold`、ゼロコピー走査 `lines_bytes`・`split_byte`・`split_bytes`・`lines_utf8`・`split_utf8`・`chars_utf8`・`chars`・`lines_ranges`・`split_ranges`、コンビネータ `take`・`skip`・`step_by`・`enumerate`・`map`・`filter`・`filter_map`・`chain`・`zip`、終端消費 `next`・`count`・`fold`・`for_each`・`any`・`all`・`find`・`nth`・`last`・`collect_into`・`to_vec`・`to_array`）および `Regex.find_iter`・`find_utf8_iter`・`find_bytes_iter` を D-59 準拠で実装した。
- **検証結果**:
  - `cargo fmt --all -- --check` および `cargo clippy --locked --workspace --lib --bins -- -D warnings` 成功。
  - `tsuzuri test --doc std --filter Iter`（37/37 パス）および `--filter _iter`（3/3 パス）。
  - `suite_stdlib`（`iteration_protocol::c19_*` での Native / Wasm32 × `-O0` / `-O3` 実行、`@no_alloc` 静的検証、`Alloc.since` による `allocs == 0 && bytes == 0` 検証、A46 `Token` ゼロコピー字句解析器、`Drop` 1 回解放、`std_argument_order`・`std_examples` 全件）および `suite_ownership`（`borrowed_records::c19_*` 寿命脱出・競合変更・lending 反復子境界を含む全件）パスを確認。

## 対象外

- `Seq<'a>` の削除（無限遅延列や型消去用途のため維持する）。
