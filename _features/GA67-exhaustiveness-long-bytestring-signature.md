# GA67: 網羅性検査（`src/exhaustiveness.rs`）が 128 バイト超のバイト列リテラル `"..."B` の後に `[..]` を置く網羅的な `match` を誤って `E1021` で拒否する

| 項目 | 内容 |
| --- | --- |
| ID | GA67 |
| 分類 | 不具合（パターン網羅性検査の偽陽性 `E1021`） |
| 優先度 | P2（網羅的な正当プログラムがコンパイルエラーになる。`_` ワイルドカードへ書き換えれば回避可能） |
| 規模 | S |
| 依存 | – |
| 関連 | [A03](_completed/A03-match-exhaustiveness.md)（網羅性検査）, [A44](_completed/A44-byte-string-and-slice-rest-patterns.md)（バイト列リテラル `"..."B` とスライス残りパターン `[..]`） |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `D5_ExhaustivenessAndLayout.lean`・`D5_TagFactsLayout.fst` で発見し、HEAD `eaa1f001` のコンパイラで実証済み） |
| 承認 | 不要（正当な網羅的 `match` を受理する完全性の修正。非網羅パターンの検出は維持する） |
| 影響 | 129 バイト以上のバイト列リテラル `"..."B` と `[..]`（または `[a, ..]` 等のスライス残りパターン）を同一の `match` で組み合わせるプログラム |
| 主な影響ファイル | `src/exhaustiveness.rs`（`Search::signature`、`specialize_row`）, `tests/match_exhaustiveness.rs` |
| 再現 | 「現状」を参照 |

## 現状

- `src/exhaustiveness.rs:988-1008` は、`ByteString` パターン `"..."B` の長さが `MAX_NESTING`（128 バイト）以下なら `Constructor::ArrayLen(len)` に展開する一方、129 バイト以上では `Constructor::Literal(LiteralKey::Bytes(bytes))` として正規化します。
- 一方、`Search::signature`（`src/exhaustiveness.rs:1347-1404`）は列の先頭の非ワイルドカードコンストラクタ `first` だけで分岐しており、`first` が `Constructor::Literal(_)` のとき後続行を一切見ずに `Signature::Missing(Witness::Wild)` を返します（`:1402-1404`）。
- そのため、129 バイト以上の `"..."B` パターンが最初の腕にあり、後続の腕に全バイト列へ合致する `[..]`（`Constructor::ArrayAtLeast { prefix: 0, suffix: 0, min_len: 0 }`）があっても、網羅性検査が `[..]` を見落として誤って `E1021` を出します（なお 128 バイト以下の `"..."B` や、後続が `_` の場合は正常に受理されます）。
- Lean 4（`D5_ExhaustivenessAndLayout.lean::ga67_long_bytestring_false_e1021`）および F*（`D5_TagFactsLayout.fst::ga67_long_bytestring_counterexample`）で反例を構成し、HEAD `eaa1f001` のコンパイラで再現を確認しました:

```text
def classify :: [i8u] -> i64
fn classify bs =
    match bs with
    | "0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789"B -> 1
    | [..] -> 2
```

  出力:

```text
error[E1021]: match is not exhaustive; missing: _
```

## 進め方

1. **`Search::signature`（`src/exhaustiveness.rs:1347-1404`）の修正**:
   - `first` が `Constructor::Literal(LiteralKey::Bytes(_))` の場合でも、同じ列に `Constructor::ArrayLen(_)` または `Constructor::ArrayAtLeast { .. }` が含まれるなら配列・スライス族の分岐へ合流し、`has_variadic` および `split_len` を計算する。
   - 長さ 129 以上の `LiteralKey::Bytes` は特定バイト列 1 点にのみ合致するため、`ArrayLen` 側へ加える必要はなく（`split_len` を膨らませず `MAX_NESTING` 制限も回避できる）、`ArrayAtLeast { prefix: 0, suffix: 0, min_len: 0 }` 等の完全シグネチャ判定を妨げないようにする。
2. **`specialize_row`（`src/exhaustiveness.rs:1559-1580`）との整合確認**:
   - `Signature::Complete` が `ArrayLen(k)` や `ArrayAtLeast { prefix, suffix, min_len }` を展開するとき、`Constructor::Literal(LiteralKey::Bytes(bytes))` の行が正しく特殊化（長さ不一致なら脱落、一致または `ArrayAtLeast` 側では非網羅の個別パターンとして安全に保持・あるいは到達不能誤判定を起こさないこと）されることを確認する。
   - 特に、`"<130 bytes>"B` の後ろに `[..]` を置いたときに `[..]` が誤って到達不能（`W1002`）にならないこと、逆に `[..]` の後ろに `"<130 bytes>"B` を置いたときは正しく到達不能になることも確認する。
3. **回帰テストの追加（`tests/match_exhaustiveness.rs`）**:
   - 128 バイト・129 バイト・130 バイトの `"..."B`＋`[..]` が網羅的と判定されること。
   - 130 バイトの `"..."B` のみ（`[..]` なし）や、`"<130 bytes>"B`＋`[_, ..]`（空配列 `[]` が欠落）が引き続き正しく `E1021` で拒否されること。
   - `match` 実行時に 130 バイト一致時 `1`・不一致時 `2` を返すこと。

## 受け入れ条件

- [ ] 129 バイト以上の `"..."B` と `[..]` の組み合わせが `E1021` にならず、網羅的として受理される。
- [ ] 129 バイト以上の `"..."B` と `[_, ..]`（空配列欠落）など非網羅なパターンは引き続き `E1021` で拒否される。
- [ ] `[..]` の後に 129 バイト以上の `"..."B` を置いた場合の到達不能警告、および前に置いた場合の到達可能性が正しい。
- [ ] 既存の `tests/match_exhaustiveness.rs` および `tests/features.mjs` がすべて通過する。

## 対象外

- `MAX_NESTING`（128）自体の引き上げや、`PR67` タグ事実・`PM28` niche レイアウト（Lean 4・F* で別途健全性を確認済み）。
