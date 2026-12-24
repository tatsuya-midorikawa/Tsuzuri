# GA63: ストリーム融合（`src/fusion_law.rs`）の 3 件の健全性欠陥（可変長の誤置換、非ループ P1＋`continue` の ICE・外側ループの反復の打ち切り、`if` 内ループ P1＋`continue` の副作用スキップ）

| 項目 | 内容 |
| --- | --- |
| ID | GA63 |
| 分類 | 不具合（最適化による誤コンパイルおよびコンパイラ panic / ICE） |
| 優先度 | P0（診断なしで誤った計算結果を返し、一部パターンではコンパイラが panic する） |
| 規模 | M |
| 依存 | [PW07](../../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md) |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | [PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md)（単一法則ストリーム融合。本件はその副作用・制御フロー条件の抜け漏れ） |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証 `D6_FusionAndPasses.lean`・`D6_FusionAndPasses.fst` で発見し、HEAD `bcec3845` のコンパイラで 3 件すべてを実証済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（誤コンパイルおよび ICE の修正。融合できないケースで正しい非融合コードへフォールバックする） |
| 影響 | `PR71` の融合対象となる配列生成（`new [T](n, ...)`）や P1 ビルダー（`Vec.push_mut` ベース）と、`for ... in` 消費ループ（特に `t.length` 参照や `continue` を含む消費側）を組み合わせたコード |
| 主な影響ファイル | `src/fusion_law.rs`（`is_simple_atom`、`replace_length_of`、`builder_allows_continue`、`try_execute_fusion`）, `tests/fusion_law.rs` |
| 再現 | 「現状」を参照 |

## 現状

[PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) で導入された `src/fusion_law.rs` の事前条件検査に 3 件の抜け漏れがあり、Lean 4（`D6_FusionAndPasses.lean`）および F*（`D6_FusionAndPasses.fst`）の形式モデルから構成した反例が HEAD `bcec3845` のコンパイラですべて再現しました。3 件とも症状が出るのは `-O1` 以上（既定の `-O3` を含む）で、`-O0` では再現プログラム 4 本がすべて正しい値（`25`・`10`・`330`・`604`）を返します。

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

- [x] `bug1_mut_len 5` が `25` を返す（`-O0`・`-O3`、Native・WASM）。
- [x] `bug2_ice 0` がコンパイラ panic せずビルドでき、`10` を返す。
- [x] `bug2_hijack 0` が `330` を返す。
- [x] `bug3_if_loop true 4` が `604` を返す（`match`・`block` 内ループの変種も同様）。
- [x] 既存の `tests/fusion_law.rs` および `benchmarks/styles` の融合対象ワークロードがすべて通過し、正当な融合が維持される（`suite_stdlib` 47 件通過・IR で `@tz.alloc(` 不在を確認。`benchmarks/styles` の CLI 実行は Phase 2 / CI で実施）。

## 対象外

- ストリーム融合の対象範囲を新規拡大すること（本件は既存 `PR71` の健全性修正に限定する）。

## 追加の調査結果（2026-12-23）

HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。最初に欠陥 2・3、最後に欠陥 1 の結果を書きます。

### 欠陥 2 と同じ原因の形: `Array.scan` で作った配列

`Array.scan` は、最初の値をループの前で push するので、欠陥 2 と同じパニックになります。

```text
def main :: Array<string> -> i32 = \args ->
    let xs = new [i64] (5 + args.length, \i -> i + 1)
    let sums = xs |> Array.scan (\a x -> a + x) 0
    let mut s = 0
    for y in sums do
        if y % 2 == 1 then continue
        s = s + y
    do! IO.puts $"{s}"
    0
```

`tsuzuri build` は、既定と `-O3` で `src/llvm_control.rs:94:14` の `loop context checked before lowering` でパニックし、`-O0` で作った実行ファイルは `16` を出力します。計算を `export def` にすると、`--target wasm32 -O3` でも同じパニックになります。`tsuzuri run` は std の関数を展開しないので、既定でも `16` です。

### 「進め方」2 の規則だけでは直らない形

最初の形は GA73 の「進め方」1 で、残りの 2 つは GD68 で直します。

- **K の `continue` が、内側の `for` の範囲の端にある形**: `for _j in 0 ..< { if y % 2 == 1 then continue; 1 } do`。`expr_has_outer_continue`（3589 行）が範囲の端を調べないので、`builder_allows_continue` は呼ばれません。push の後に `pos = pos + 1` を書いたビルダーで、66 のはずが 36 になります。
- **push がループの見出しにある形**: `while { Vec.push_mut i (ref mut b); i = i + 1; i < n } do ()`。「進め方」2 は、見出し（`while` の条件、範囲の端、`for` の配列の式）の push を認めるかどうかを書いていません。見出しはループの外で評価されるので、ループの外の push と同じに扱う必要があります。K が `continue` でも `break` でもパニックになる形があり、`break` は `builder_allows_early_exit` を直さないと防げません。
- **push がアクティブパターンの引数にある形**: `| Is (2 + { Vec.push_mut x (ref mut b); 0 }) -> Vec.push_mut 100 (ref mut b)`。枝の本体だけを調べる規則では、引数の push に置かれた `continue` が本体の push を飛ばすことを見つけられません。909 のはずが 709 になります。

### 残す必要がある融合

「push を含む文がループでなければ `false`」とする短い規則は、次の関数の融合をやめてしまいます。今は `@tz.alloc(` のない 1 つのループになり、値も正しい形です（`tail_in_if 5 1` は 18）。

```text
export def tail_in_if :: i64 -> i64 -> i64 = \n on ->
    let mut b = Vec.empty()
    if on > 0 then
        for x in 0 ..< n do
            Vec.push_mut (x * 3) (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do
        if y % 2 == 1 then continue
        s = s + y
    s
```

### 試した修正

次の規則を、GD68 の修正と、GA73 の不具合を防ぐ修正と一緒にソースの複製に当てて試しました。push を含む文は、次のどちらかでなければなりません。

1. 見出しに push がなく、本体が `pushes_only_at_tail` を満たすループ
2. `if`・`match`・ブロックで、その中の push が、どれも 1 のループの中にあるもの

再現 2a は `10`、2b は `330`、欠陥 3 は `604`、`Array.scan` のプログラムは `16` になり、上の `tail_in_if` は融合されたままでした。`suite_stdlib` の 380 件のテストは通りました。リポジトリのテスト全体は実行していません。

### 追加する受け入れ条件

- [x] `Array.scan` のプログラムを `tsuzuri build` の既定・`-O0`・`-O3` でビルドでき、実行ファイルが `16` を出力する（`tests/fusion_law.rs` の `scan_continue` で Native・WASM `-O0`・`-O3` を検証済み。CLI 実行は Phase 2 / CI で実施）。
- [x] `tail_in_if` を `tsuzuri build --emit llvm` でビルドすると、その関数の IR に `@tz.alloc(` がない（HEAD `53d32133` でもない）（`emit_test_ir` で検証済み）。

### 欠陥 1 の範囲と、試した修正

native の既定と wasm32 の `-O3` で、`grown 2` は 13 ではなく 19、`indexed 5` は 20 ではなく 115 を返します。`-O0` と `--backend fast` の値は正しいです。`indexed` のように、代入ではなく `ref mut` を通した書き込みでも起きます。

```text
// ループの中の配列: grown 2 は (0 + 1) + 2 + (0 + 1 + 2 + 3) + 4 = 13
export def grown :: i64 -> i64 = \first ->
    let mut size = first
    let mut total = 0
    while size <= 4 do
        let buf = new [i64] (size, \i -> i)
        let mut s = 0
        for x in buf do s = s + x
        size = size * 2
        total = total + s + buf.length
    total

def bump :: ref mut i64 -> unit = \r -> deref r = deref r + 95

// 代入がなく、`ref mut` を通して書き込む: indexed 5 は 20
export def indexed :: i64 -> i64 = \k ->
    let mut n = k
    let t = new [i64] (n, \i -> i + 1)
    let mut s = 0
    for i in 0 ..< t.length do s = s + t[i]
    bump (ref mut n)
    s + t.length
```

`is_simple_atom` が真になる変数を、`fn_mutated`（関数の中で代入されるか、`ref mut` で借用される変数）にないものだけにして試しました。2 つの関数は native と wasm32 の `-O0`・`-O3` で正しい値を返し、`tests/fusion_law.rs` と `tests/arrays.rs` の今の 46 個のテストは通りました。

次の 2 つは、この修正では直りません。GC26 で直します。

- `ref t.length` と `$"{t.length}"` では、借用ごと要素数の値に置き換わるので、SIGSEGV かコンパイラのパニックになる。
- 初期化関数の捕捉が、要素数の式（`$fuse_n` の値）より先に評価される。

- [x] 追加する受け入れ条件: `grown 2` が 13、`indexed 5` が 20 を、native と wasm32 の `-O0`・`-O3` で返し、2 つの関数の IR（`-O3`）に `@tz.alloc(` がない（HEAD `53d32133` でもない）。

## 実装と検証（2026-12-24）

- **欠陥 1**: `src/fusion_law.rs` の `is_simple_atom` を `is_simple_atom(expr, &self.fn_mutated)` に変更し、`Local(id)` は `!fn_mutated.contains(&id)` の場合のみ不変アトムとして扱い、可変・排他借用されるローカルには `$fuse_n` スナップショットを導入するように修正。`try_execute_fusion` の 2 箇所から `&self.fn_mutated` を渡す。
- **欠陥 2・3**: `builder_allows_continue` を再帰検査 `expr_allows_continue` に書き換え、`Vec.push_mut` / `Vec.__push_within` を含む式は (1) 見出しに push がなく本体が `pushes_only_at_tail` を満たすループ、または (2) 条件・被検査値・ガード・アクティブパターンのステップおよび束縛に push がなく子式が再帰的に条件を満たす `If` / `Match` / `Block` に限定。`tail_in_if` の融合は維持。
- **テスト**: `tests/fusion_law.rs` に `ga63_fusion_soundness_mut_len_and_continue` を追加（`bug1_mut_len`, `grown`, `indexed`, `bug2_ice`, `bug2_hijack`, `bug3_if_loop`, `bug3_match_loop`, `bug3_block_loop`, `scan_continue`, `tail_in_if` の値検証を Native・Wasm32 `-O0`/`-O3` および fast `-O0` で実施、IR 上で `bug1_mut_len` / `grown` / `indexed` / `tail_in_if` に `@tz.alloc(` がないことを検証）。
- **検証コマンドと結果**:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功（警告 0）
  - `cargo nextest run --locked --test suite_stdlib -E 'test(/fusion_law::|arrays::/)'`: 47 passed, 334 skipped
- **変更ファイル**: `src/fusion_law.rs`, `tests/fusion_law.rs`, `_features/_completed/GA63-fusion-law-soundness.md`（`_features/` から移動）。
- **備考**: CLI `benchmarks/styles` および `tsuzuri build` による追加確認は Phase 2 / CI で実施。`gen-docs.mjs` およびレジャー更新は Phase 2 でまとめて実施。
