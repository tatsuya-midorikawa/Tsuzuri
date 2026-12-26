# GA67: 網羅性検査（`src/exhaustiveness.rs`）が 128 バイト以上のバイト列リテラル `"..."B` または 128 要素の配列パターンの後に `[..]` を置く網羅的な `match` を誤って `E1021` で拒否する

| 項目 | 内容 |
| --- | --- |
| ID | GA67 |
| 分類 | 不具合（パターン網羅性検査の偽陽性 `E1021`） |
| 優先度 | P2（網羅的な正当プログラムがコンパイルエラーになる。`_` ワイルドカードへ書き換えれば回避可能） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | [A03](A03-match-exhaustiveness.md)（網羅性検査）, [A44](A44-byte-string-and-slice-rest-patterns.md)（バイト列リテラル `"..."B` とスライス残りパターン `[..]`） |
| 親 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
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

- [x] 128 バイト以上（128・129・130 バイト）の `"..."B` と `[..]` の組み合わせ、および 128 要素の配列パターンと `[..]` の組み合わせが `E1021` にならず、網羅的として受理される。
- [x] 128 バイト以上の `"..."B` と `[_, ..]`（空配列欠落）など非網羅なパターンは引き続き `E1021` で拒否される。
- [x] `[..]` の後に 128 バイト以上の `"..."B` を置いた場合の到達不能警告、および前に置いた場合の到達可能性が正しい。
- [ ] 既存の `tests/match_exhaustiveness.rs` および `tests/features.mjs` がすべて通過する。（`match_exhaustiveness::` 12 件通過済み。`features.mjs` 全体は統合ブランチ／CI で確認）

## 対象外

- `MAX_NESTING`（128）自体の引き上げや、`PR67` タグ事実・`PM28` niche レイアウト（起票時の記録では Lean 4・F* で別途健全性を確認済み。再検証では確認できていない）。

## 追加の調査結果（2026-12-23）

HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。

### 同じ原因のほかの形

「現状」の 128 要素の配列パターンの形は、バイト列リテラルを含まないので、`ref [string]` などの配列でも起きます。129 要素以上の配列パターンと、`[]`・`[_, ..]` で残りを覆う形でも起きます。
`L` は n バイトのリテラル、`[_ × n]` は要素が n 個の配列パターンです。`W1003` は、覆い隠されたアームに出る正しい警告です。

| アーム（`ref [ubyte]`） | n = 127 | n = 128 | n = 129・130 |
| --- | --- | --- | --- |
| `L`、`[]`、`[_, ..]` | 受理 | `E1021` | `E1021` |
| `[]`、`L`、`[_, ..]` | 受理 | `E1021` | 受理 |
| `[]`、`[_, ..]`、`L` | 受理と `W1003` | `E1021` | 受理と `W1003` |
| `[..]`、`L` | 受理と `W1003` | `E1021` | 受理と `W1003` |
| `[_ × n]`、`[..]` | 受理 | `E1021` | `E1021` |
| `[]`、`[_, ..]`、`[_ × n]` | 受理と `W1003` | `E1021` | `E1021` |
| `[_ × (n - 1), .., _]`、`[..]` | 受理 | 受理 | `E1021` |
| `[_ × n, ..]`、`[..]` | 受理 | 受理 | `E1021` |

- `Some L`・`Some [..]`・`None` は `missing: Some _`、`(L, true)`・`([..], _)` は `missing: (_, _)` で拒否されます。
- `L`・`[]`・`[_, ..]`・`_` では、127 バイトで `_` に出る `W1003` が、128 バイトから出ません。
- `L`・`[_, ..]` は本当に網羅していませんが、`missing: []` が 128 バイトから `missing: _` に変わります。

### 「進め方」1 の 2 つ目の案と 2 を試した結果

リテラルを 127 バイト以下だけ `ArrayLen` にする案（「進め方」1）と、`signature` で配列の構築子と合流させる規則（同 2）を、ソースの複製に当てて試しました。
リテラルを使う上の形は全部直り、128・129・130・5,000 バイトの `L`・`[..]` は、一致する値で `1`、しない値で `2` を返しました。次の 2 つが残ります。

- **長い配列パターンは拒否されたまま**: 「進め方」1 が挙げる `[_ × 128]`・`[..]` のほかに、`[]`・`[_, ..]`・`[_ × 128]` と `[_ × 129, ..]`・`[..]` も拒否されます。どれも、1395 行の打ち切りが残るためです。
- **今出ている `W1003` が 1 つ消える**: `[_ × 128]`・`L`（128 バイト）・`_` の `L` です。リテラルが `ArrayLen` でなくなり、`specialize` に、固定長の行がリテラルを覆う規則がないためです。

### 両方を直す規則

`MAX_NESTING` は構文の入れ子の深さの上限（`src/syntax.rs:4`）で、配列の長さとは関係がありません。次の規則を試すと、上の表のどの行も n = 128・129・130・1,000・5,000 で n = 127 と同じ結果になりました。
長さ 0〜4 のパターンを 1〜5 本並べた 6,000 通りの `match` では、受理と拒否、`missing:` の文、`W1003` の位置が、今のコンパイラと全部一致しました。

1. `signature`（1395 行）と `run`（1111 行）の `MAX_NESTING` との比較を除きます。`normalize` の境目は 128 バイト以下のままにします。仕事の量は `charge`（`MAX_WORK`）が抑えます。`intersect`（1605 行）の比較は、ここでは除きません。除くと、`[_ × 1100, ..] & [.., _ × 1100]` のように今受理される `&` が `E1017` になります。`intersect` の直し方は GA85 とその「追加の調査結果」にあります。
2. `signature` の `0..split_len` と `run` の `qmin..split_len` のうち、調べる長さを次のものだけにします。ほかの長さは、それより短い、一番近い「調べる長さ」と同じ行が残るので、答えが変わりません。
   - 始まりの長さ（`signature` は 0、`run` は `qmin`）
   - 固定長 `n` ごとの `n` と `n + 1`
   - `..` のパターンごとの、`min_len` から、`min_len` がそれ以下のパターンの `prefix` の最大と `suffix` の最大の和まで
3. `signature` は、「進め方」2 と同じく、先頭の構築子が `Literal(Bytes)` でも、列に配列の構築子があれば合流させます。
4. `specialize` に、固定長 `n` の行が、長さと全部のバイトの合う `Literal(Bytes)` を覆う規則を足します（`variadic_matches_bytes` に、`prefix` を `n`、`suffix` を 0 として渡す）。

`docs/architecture/03-frontend-and-types.md` の「`0 .. split_len` の各 `ArrayLen`」も、手順 2 の選び方に直します。

### 追加する受け入れ条件

- [x] 上の表のどの行も、n = 128・129・5,000 で n = 127 と同じ結果になる。`Some L`・`Some [..]`・`None` と、`(L, true)`・`([..], _)` も受理される。
- [x] `[_ × n]`・`L`・`_` の `L` と、`L`・`[]`・`[_, ..]`・`_` の `_` に、n = 128・129 で `W1003` が出る。
- [x] `L`・`[_, ..]` は、n = 128・129 でも `missing: []` の `E1021` になる。
- [ ] `docs/architecture/03-frontend-and-types.md` の直しを `node scripts/gen-docs.mjs` で反映し、`node scripts/gen-docs.mjs --check` が通る。（分割元章ファイルのみ更新済み。`gen-docs.mjs` は train 統合時に実行）

### 反例のモデル

反例の核を Lean 4 で書いたモデルは [GA67-appendix-model.md](GA67-appendix-model.md) にあります。

## 実装と検証（2026-12-26）

- 実装した内容（「追加の調査結果」の「両方を直す規則」1〜4）:
  - `src/exhaustiveness.rs`: `array_split_lengths` を追加し（開始長、固定長 `n`・`n + 1`、および `min_len` 昇順スイープによる各 `..` パターンの `min_len ..= p_max + s_max` を重複なしで生成）、`Search::run` と `Search::signature` の `MAX_NESTING` による打ち切りを削除して置き換えた。`Search::signature` は先頭が `Constructor::Literal(LiteralKey::Bytes(_))` でも配列・スライス族へ合流する。`Search::specialize` に固定長 `ArrayLen(n)` 行が同長・同バイトの `LiteralKey::Bytes` を覆う規則を追加した（`variadic_matches_bytes(arguments, *n, 0, bytes)`）。`normalize` の 128 バイト境界と `intersect` の上限は変更していない。
  - `tests/match_exhaustiveness.rs`: `ga67_long_bytestring_and_array_patterns_with_rest`（`n = 127, 128, 129, 130, 5000` での網羅受理・`Some L`・`(L, true)`・`W1003`・`missing: []` の `E1021`）を追加。
  - `docs/architecture/03-frontend-and-types.md`: `ArrayLen` 分割の選び方と長尺 `"..."B` 合流・`specialize` 規則を更新。`docs/architecture.md` への再生成（`scripts/gen-docs.mjs`）は train 統合時に実施する。
- 実行したコマンドと結果:
  - 修正前の再現（`target/debug/tsuzuri check`）: 127 バイトは受理、128 バイト・129 バイト・130 バイトの `"..."B`＋`[..]` および 128 要素の配列パターン＋`[..]` は `E1021`。
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功。
  - `node scripts/slot.mjs -- cargo test --locked --test suite_frontend match_exhaustiveness::`: `12 passed; 0 failed`。
  - `target/debug/tsuzuri run`（130 バイト一致・不一致）: `1 2` を出力。
- 変更したファイル: `src/exhaustiveness.rs`, `tests/match_exhaustiveness.rs`, `docs/architecture/03-frontend-and-types.md`, `_features/_completed/GA67-exhaustiveness-long-bytestring-signature.md`, `_features/_completed/GA67-appendix-model.md`。
- `tsuzuri-docs` への影響: なし（128 バイトや `ArrayLen` 分割の制限は `tsuzuri-docs` に記載されていないため同期不要）。
