# GA63: ストリーム融合（`src/fusion_law.rs`）の 3 件の健全性欠陥（可変長の誤置換、非ループ P1＋`continue` の ICE・外側ループの反復の打ち切り、`if` 内ループ P1＋`continue` の副作用スキップ）

| 項目 | 内容 |
| --- | --- |
| ID | GA63 |
| 分類 | 不具合（最適化による誤コンパイルおよびコンパイラ panic / ICE） |
| 優先度 | P0（診断なしで誤った計算結果を返し、一部パターンではコンパイラが panic する） |
| 規模 | M |
| 依存 | [PW07](../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 関連 | [PR71](../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md)（単一法則ストリーム融合。本件はその副作用・制御フロー条件の抜け漏れ） |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `D6_FusionAndPasses.lean`・`D6_FusionAndPasses.fst` で発見し、HEAD `bcec3845` のコンパイラで 3 件すべてを実証済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（誤コンパイルおよび ICE の修正。融合できないケースで正しい非融合コードへフォールバックする） |
| 影響 | `PR71` の融合対象となる配列生成（`new [T](n, ...)`）や P1 ビルダー（`Vec.push_mut` ベース）と、`for ... in` 消費ループ（特に `t.length` 参照や `continue` を含む消費側）を組み合わせたコード |
| 主な影響ファイル | `src/fusion_law.rs`（`is_simple_atom`、`replace_length_of`、`builder_allows_continue`、`try_execute_fusion`）, `tests/fusion_law.rs` |
| 再現 | 「現状」を参照 |

## 現状

[PR71](../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) で導入された `src/fusion_law.rs` の事前条件検査に 3 件の抜け漏れがあり、Lean 4（`D6_FusionAndPasses.lean`）および F*（`D6_FusionAndPasses.fst`）の形式モデルから構成した反例が HEAD `bcec3845` のコンパイラですべて再現しました。3 件とも症状が出るのは `-O1` 以上（既定の `-O3` を含む）で、`-O0` では再現プログラム 4 本がすべて正しい値（`25`・`10`・`330`・`604`）を返します。

### 欠陥 1: 可変変数 `n` の `t.length` 置換による誤コンパイル（`src/fusion_law.rs:2052, 2072, 2086-2092, 3193, 3344`）

- `is_simple_atom`（`:3193`）は `TypedExprKind::Local(_)` であれば可変性（`mut`）を問わず `true` を返します。
- `try_execute_fusion`（`:2052, 2072, 2086-2092`）は `count` が `is_simple_atom` ならスナップショット変数を立てずに `count` 式そのものを `len_replacement` として `replace_length_of`（`:3344`）で `tail_bindings` と `result` 内の `t.length` を置き換えます。しかし `tail_bindings` や `result` が `n` を書き換える場合が除外されていません。
- 再現:

```text
@inline(never)
def bug1_mut_len :: i64 -> i64
fn bug1_mut_len init =
    let mut n = init
    let t = new [i64](n, \i -> i * 2)
    let mut sum = 0
    for x in t do sum = sum + x
    n = 999
    sum + t.length
```

  `bug1_mut_len 5` の正しい値は `0 + 2 + 4 + 6 + 8 + 5 = 25` ですが、融合後の実行結果は **`1019`**（`20 + 999`）になります。

### 欠陥 2: ループを含まない P1 ビルダー＋消費側 `continue` によるコンパイラ ICE および外側ループの反復の打ち切り（`src/fusion_law.rs:1834, 3060-3076`）

- `builder_allows_continue`（`:3060-3076`）は `body_bindings` のトップレベル要素のうち `ForEach` / `ForRange` / `While` だけを検査して最後に `true` を返します。
- そのため、ループを持たず直接 `Vec.push_mut` を並べる P1 ビルダーに対して `builder_allows_continue` が誤って `true` を返し、消費側の `continue` がループ外または外側の無関係なループ内に展開されます。
- 再現 2a（単体実行 → コンパイラ ICE）:

```text
@inline(never)
def bug2_ice :: i64 -> i64
fn bug2_ice flag =
    let t = {
        let mut b = Vec.empty();
        Vec.push_mut flag (ref mut b);
        Vec.push_mut 10 (ref mut b);
        Vec.to_array b
    }
    let mut total = 0
    for x in t do {
        if x == 0 then continue;
        total = total + x
    }
    total
```

  `-O1` 以上でビルドすると `thread 'main' panicked at src/llvm_control.rs:94:14: loop context checked before lowering` でコンパイラが異常終了（exit 101）します。

- 再現 2b（外側ループ内 → 診断なしの誤コンパイル）:

```text
@inline(never)
def bug2_hijack :: i64 -> i64
fn bug2_hijack flag =
    let mut total = 0
    for _outer in 0 ..< 3 do {
        let t = {
            let mut b = Vec.empty();
            Vec.push_mut flag (ref mut b);
            Vec.push_mut 10 (ref mut b);
            Vec.to_array b
        };
        let mut inner = 0;
        for x in t do {
            if x == 0 then continue;
            inner = inner + x
        };
        total = total + inner + 100
    }
    total
```

  `bug2_hijack 0` の正しい値は `(10 + 100) * 3 = 330` ですが、消費側の `continue` が外側の `for _outer` ループへ飛び、`Vec.push_mut 10` と `total = total + inner + 100` をどちらも実行せずに **`0`** を返します。

### 欠陥 3: `if`/`match`/`block` 内にネストしたループを持つ P1 ビルダー＋消費側 `continue` による副作用スキップ（`src/fusion_law.rs:3060-3076`）

- `builder_allows_continue`（`:3060-3076`）は `body_bindings` のトップレベル直下のループしか検査しないため、`if`・`match`・`block` の内側にあるループ本体内で `Vec.push_mut` の後に後続文がある場合を見落とします。
- 再現:

```text
@inline(never)
def bug3_if_loop :: bool -> i64 -> i64
fn bug3_if_loop flag limit =
    let mut skipped = 0
    let t = {
        let mut b = Vec.empty();
        if flag then
            for i in 0 ..< limit do {
                Vec.push_mut i (ref mut b);
                skipped = skipped + 1
            };
        Vec.to_array b
    }
    let mut sum = 0
    for x in t do {
        if x == 0 then continue;
        sum = sum + x
    }
    sum * 100 + skipped
```

  `bug3_if_loop true 4` の正しい値は `sum = 1 + 2 + 3 = 6`, `skipped = 4` より **`604`** ですが、`i == 0` で消費側の `continue` がビルダーのループ本体末尾の `skipped = skipped + 1` をスキップし、**`603`** を返します。

## 進め方

1. **欠陥 1 の修正（`src/fusion_law.rs:2052, 2072, 3193`）**:
   - `is_simple_atom` を不変値（リテラル、あるいはブロック内で再代入・排他借用されない不変 `Local`）に限定するか、あるいは `count` が `TypedExprKind::Local(id)` であっても `tail_bindings`/`result` 内で変更され得る場合（または常に可変ローカルの場合）は不変スナップショット `let $fuse_n = count` を先頭に束縛して `len_replacement` とする。
   - `len_replacement` 以外の他の式置換（`replace_indexed_access` 等）でも可変ローカルが後続で書き換わらないか併せて確認する。
2. **欠陥 2・欠陥 3 の修正（`src/fusion_law.rs:3060-3076`）**:
   - `builder_allows_continue` をトップレベル走査から再帰的な構文木検査へ改め、以下の両方を厳密に満たす場合に限り `true` を返すようにする:
     1. すべての `Vec.push_mut` / `Vec.__push_within` が、ビルダー自身が所有するループ（`ForEach` / `ForRange` / `While`）の直下（他のネストループを跨がない位置）の**末尾位置**に存在すること（ループ外の `push` を 1 つでも含めば `false`）。
     2. `If` / `Match` / `Block` などの制御構造の内部にあるループも含め、どのビルダー内ループでも `push` の後に評価される文（副作用や状態更新、別の `push` 等）が存在しないこと。
3. **回帰テストの追加（`tests/fusion_law.rs`）**:
   - 欠陥 1・欠陥 2a（ICE）・欠陥 2b（外側ループの反復の打ち切り）・欠陥 3（`if`/`match`/`block` 内ループの後続文）の 4 ケースを回帰テストとして追加し、`TSUZURI_SIMPLIFY=off`（非簡約・非融合の比較対象）との出力一致を `-O0`・`-O3`（Native・WASM）で検証する。
   - 正常な融合ケース（不変長、単純ループ末尾 `push`＋消費側 `continue`）が引き続き融合されることを IR / 既存テストで確認する。

## 受け入れ条件

- [ ] `bug1_mut_len 5` が `25` を返す（`-O0`・`-O3`、Native・WASM）。
- [ ] `bug2_ice 0` がコンパイラ panic せずビルドでき、`10` を返す。
- [ ] `bug2_hijack 0` が `330` を返す。
- [ ] `bug3_if_loop true 4` が `604` を返す（`match`・`block` 内ループの変種も同様）。
- [ ] 既存の `tests/fusion_law.rs` および `benchmarks/styles` の融合対象ワークロードがすべて通過し、正当な融合が維持される。

## 対象外

- ストリーム融合の対象範囲を新規拡大すること（本件は既存 `PR71` の健全性修正に限定する）。
