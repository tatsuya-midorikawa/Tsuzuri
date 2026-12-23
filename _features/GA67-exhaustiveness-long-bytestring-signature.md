# GA67: 網羅性検査（`src/exhaustiveness.rs`）が 128 バイト以上のバイト列リテラル `"..."B` または 128 要素の配列パターンの後に `[..]` を置く網羅的な `match` を誤って `E1021` で拒否する

| 項目 | 内容 |
| --- | --- |
| ID | GA67 |
| 分類 | 不具合（パターン網羅性検査の偽陽性 `E1021`） |
| 優先度 | P2（網羅的な正当プログラムがコンパイルエラーになる。`_` ワイルドカードへ書き換えれば回避可能） |
| 規模 | S |
| 依存 | – |
| 関連 | [A03](_completed/A03-match-exhaustiveness.md)（網羅性検査）, [A44](_completed/A44-byte-string-and-slice-rest-patterns.md)（バイト列リテラル `"..."B` とスライス残りパターン `[..]`） |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `D5_ExhaustivenessAndLayout.lean`・`D5_TagFactsLayout.fst` で発見し、HEAD `bcec3845` のコンパイラで実証済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（正当な網羅的 `match` を受理する完全性の修正。非網羅パターンの検出は維持する） |
| 影響 | 128 バイト以上のバイト列リテラル `"..."B`、または 128 要素の配列パターンと、`[..]`（または `[a, ..]` 等のスライス残りパターン）を同一の `match` で組み合わせるプログラム |
| 主な影響ファイル | `src/exhaustiveness.rs`（`normalize`、`Search::signature`、`Search::specialize`）, `tests/match_exhaustiveness.rs` |
| 再現 | 「現状」を参照 |

## 現状

- `src/exhaustiveness.rs:988-1008` は、`ByteString` パターン `"..."B` の長さが `MAX_NESTING`（128 バイト）以下なら `Constructor::ArrayLen(len)` に展開する一方、129 バイト以上では `Constructor::Literal(LiteralKey::Bytes(bytes))` として正規化します。
- 一方、`Search::signature`（`src/exhaustiveness.rs:1347-1431`）には境界の食い違いが 2 箇所あります:
  1. **128 バイトちょうど**: `ArrayLen(128)` が `:1380` で `split_len = 128 + 1 = 129` を作るため、`:1395` の `split_len > MAX_NESTING`（`129 > 128`）が成り立ち、`Search::signature` は `Signature::Missing(Witness::Wild)` を返します。
  2. **129 バイト以上**: 列の先頭の非ワイルドカードコンストラクタ `first` だけで分岐しており、`first` が `Constructor::Literal(_)` のとき後続行を一切見ずに `Signature::Missing(Witness::Wild)` を返します（`:1406-1408`）。
- そのため、128 バイト以上の `"..."B` パターンが最初の腕にあり、後続の腕に全バイト列へ合致する `[..]`（`Constructor::ArrayAtLeast { prefix: 0, suffix: 0, min_len: 0 }`）があっても、網羅性検査が誤って `E1021` を出します（なお 127 バイト以下の `"..."B` や、後続が `_` の場合は正常に受理されます）。128 バイトの `"..."B` は、`[..]` の後の腕に置いても `E1021` になります。130 バイトの `"..."B` を `[..]` の後の腕に置いた場合は、`W1003` の警告だけが出て受理されます。128 要素の配列パターン（`_` を 128 個並べた `[_, _, …]`）の後に `[..]` を置いた `match` も、1. と同じ `split_len` の判定で `E1021` になります。127 要素の配列パターンは受理されます。
- Lean 4（`D5_ExhaustivenessAndLayout.lean::ga67_long_bytestring_false_e1021`）および F*（`D5_TagFactsLayout.fst::ga67_long_bytestring_counterexample`）で反例を構成し、HEAD `bcec3845` のコンパイラで 128 バイト・130 バイトの双方で再現を確認しました（127 バイトは通過）:

```text
def classify :: [i8u] -> i64
fn classify bs =
    match bs with
    | "0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789"B -> 1
    | [..] -> 2
```

  出力は次のとおりです。

```text
error[E1021]: match is not exhaustive; missing: _
```

## 進め方

1. **128 バイト境界の整合（`src/exhaustiveness.rs:988-1008, 1380-1396`）**:
   - `bytes.len() == MAX_NESTING`（128）が `ArrayLen(128)` → `split_len = 129 > MAX_NESTING` で `Signature::Missing(Witness::Wild)` にならないよう、`split_len` の上限判定（`:1395`）と整合させ、128 バイトのバイト列リテラルでも 128 要素の配列パターンでも `Signature::Complete` になるようにする。バイト列リテラルの `ArrayLen` 展開上限を `bytes.len() < MAX_NESTING`（127 以下は `ArrayLen`、128 以上は `Constructor::Literal(LiteralKey::Bytes)`）へそろえる案は、バイト列リテラルだけを変えるので、128 要素の配列パターンと `[..]` の組み合わせは `E1021` のまま残る。
2. **`Search::signature`（`src/exhaustiveness.rs:1347-1431`）の修正**:
   - `first` が `Constructor::Literal(LiteralKey::Bytes(_))` の場合でも、同じ列に `Constructor::ArrayLen(_)` または `Constructor::ArrayAtLeast { .. }` が含まれるなら配列・スライス族の分岐へ合流し、`has_variadic` および `split_len` を計算する。
   - `LiteralKey::Bytes` は特定バイト列 1 点にのみ合致するため、`ArrayLen` 側へ加える必要はなく（`split_len` を膨らませず `MAX_NESTING` 制限も回避できる）、`ArrayAtLeast { prefix: 0, suffix: 0, min_len: 0 }` 等の完全シグネチャ判定を妨げないようにする。
3. **`Search::specialize`（`src/exhaustiveness.rs:1239-1325`）との整合確認**:
   - `Signature::Complete` が `ArrayLen(k)` や `ArrayAtLeast { prefix, suffix, min_len }` を展開するとき、`Constructor::Literal(LiteralKey::Bytes(bytes))` の行が正しく特殊化（長さ不一致なら脱落、一致または `ArrayAtLeast` 側では非網羅の個別パターンとして安全に保持・到達不能誤判定を起こさないこと）されることを確認する。
   - 特に、`"<128 bytes>"B` や `"<130 bytes>"B` の後ろに `[..]` を置いたときに `[..]` が誤って到達不能（`W1003`）にならないこと、逆に `[..]` の後ろに置いたときは正しく到達不能（`W1003`）になることも確認する。
4. **回帰テストの追加（`tests/match_exhaustiveness.rs`）**:
   - 127 バイト・128 バイト・129 バイト・130 バイトの `"..."B`＋`[..]` と、127 要素・128 要素の配列パターン＋`[..]` がすべて網羅的と判定されること。
   - 128 バイト・130 バイトの `"..."B` のみ（`[..]` なし）や、`"<130 bytes>"B`＋`[_, ..]`（空配列 `[]` が欠落）が引き続き正しく `E1021` で拒否されること。
   - `match` 実行時に 130 バイト一致時 `1`・不一致時 `2` を返すこと。

## 受け入れ条件

- [ ] 128 バイト以上（128・129・130 バイト）の `"..."B` と `[..]` の組み合わせ、および 128 要素の配列パターンと `[..]` の組み合わせが `E1021` にならず、網羅的として受理される。
- [ ] 128 バイト以上の `"..."B` と `[_, ..]`（空配列欠落）など非網羅なパターンは引き続き `E1021` で拒否される。
- [ ] `[..]` の後に 128 バイト以上の `"..."B` を置いた場合の到達不能警告、および前に置いた場合の到達可能性が正しい。
- [ ] 既存の `tests/match_exhaustiveness.rs` および `tests/features.mjs` がすべて通過する。

## 対象外

- `MAX_NESTING`（128）自体の引き上げや、`PR67` タグ事実・`PM28` niche レイアウト（起票時の記録では Lean 4・F* で別途健全性を確認済み。再検証では確認できていない）。
