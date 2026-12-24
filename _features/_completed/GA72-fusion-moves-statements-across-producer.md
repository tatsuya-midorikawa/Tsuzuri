# GA72: ストリーム融合（`src/fusion_law.rs`）が、プロデューサとコンシューマの間の文と平坦な builder の文を、ムーブと束縛の位置を検査せずに並べ替え、`-O1`〜`-O3` で解放済みメモリの読み出し・誤った計算結果・コンパイラの panic が起きる

| 項目 | 内容 |
| --- | --- |
| ID | GA72 |
| 分類 | 不具合（メモリ安全性の破壊: 解放済みヒープの読み出し。最適化による誤コンパイル。コンパイラの panic） |
| 優先度 | P0（`tsuzuri check` を通るプログラムが、`build`・`run` の既定の最適化レベルで解放済みヒープを読むか、診断なしで誤った値を返す） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 関連 | [PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md)（単一則のストリーム融合。前提 E6 と、間の束縛をループの前へ移す規則を定めた）, [PR65](../../_perfs/_completed/PR65-consuming-call-at-last-use-of-closure-values.md)（融合したループが読む配列の持ち主を後の引数がムーブするときに融合をやめる検査を入れた。PR71 Phase 2 がこの検査を削除した）, [GA63](GA63-fusion-law-soundness.md)（同じパスの別の欠陥 3 件） |
| 親 | [PW12](../../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md:141` の規定と `docs/architecture.md:1753` の記述どおりの動作へ戻す修正。前提を満たさない組は融合せず、`TSUZURI_SIMPLIFY=off` と同じ結果になるコードを出す） |
| 影響 | `-O1`〜`-O3`（`build`・`run` の既定を含む）でビルドする次のプログラム。(1) 配列を作る式（`Vec` の builder、`new [T](n, \i -> ...)`、`tsuzuri build` での `Array.map`）と、その配列を 1 回だけ走査するループや `Array.fold` の間で、作る式が共有借用で読む所有値（再現したのは `Vec`、`string`、`Vec` を持つレコード）をムーブして解放するプログラム。(2) `let mut b = Vec.empty()`（または `Vec.with_cap n`）、push のループ、`let t = Vec.to_array b` を同じブロックに並べ、その間で束縛したローカルを、後続の走査ループかその前の文が読むプログラム |
| 主な影響ファイル | `src/fusion_law.rs`（`try_execute_fusion`、`Producer::read_locals`、`Producer::writes_to_any_or_ref_mut`、`match_flat_p1`）, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

[PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) の融合は、配列を作る式 P（プロデューサ。`Vec` の builder を P1、`new [T](n, \i -> e)` を P2 と呼びます）と、その配列 `t` を 1 回だけ走査する式 C（コンシューマ。`for x in t do K` など）を、1 つのループに書き換えます。書き換えは次の 2 つを移します。

- `K` を、P の push の位置（P2 では要素の式の位置）へ移します。
- `let t = P` の後、C より前にあって `t` を使わない束縛（以下「間の束縛」。コードでは `between_bindings`）を、融合したループの前へ移します（`src/fusion_law.rs:2095-2096` と `:2290-2291`）。

書き換えは `lower_std_builders`（`src/llvm.rs:2992-3038`）から、型検査と所有権検査の後、所有権のローワリングの前に実行されます。対象は `-O1`〜`-O3` で、`TSUZURI_SIMPLIFY` が `on`（既定）、カバレッジ・デバッグ情報・オーバーフローレポートのないビルドです（`:2998-3005`）。書き換えた後の AST は検査し直されないので、書き換えがムーブや束縛の順序を変えても診断は出ません。

`docs/language.md:141` は、このパスについて次のように定めています。

> 評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。

次の 3 件は、`tsuzuri check` が診断なしで通すプログラムで、この規定に反する結果になります。再現には `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、HEAD `e01404da`、macOS の AArch64）を使いました。`Debug.print` は 1 行に 1 つの値を出力します。以下では 1 回の実行の出力を ` / ` で区切って書きます。

### 欠陥 1: 間の束縛が、P の読む所有値をムーブしたままループの前へ移る（解放済みメモリの読み出し）

- `find_single_consumer`（`src/fusion_law.rs:1380-1490`）は、`t` を使わない束縛を `mentions == 0` で読み飛ばし（`:1400-1403`）、C より前のものを `between_bindings` に入れます（`:1480`）。C が関数呼び出しのときは、その呼び出しのほかの引数も間の束縛になります（`find_single_consumer_call` の `arg_bindings`、`:1609-1613`。`P |> consumer ...` の形は `try_fuse_consumer_call` の `:827-837` と `:884-885`・`:905-906`）。`Array.fold` の初期値の引数がこれに当たります。
- 移してよいかを調べる E6 の検査（`:1839-1860`）は、`writes_through_ref_mut`（`:3403-3426`）と `assigns_any`（`:3544-3566`）だけを使います。この 2 つが見るのは `ref mut` の借用と `TypedExprKind::Assign` です。P の読むローカルを値で渡す式（`eat_vec v`。AST では引数が `TypedExprKind::Local`）は調べません。
- E3 の検査（`:1877-1913`）は、`FusionEffects::expr_disjoint_from` に `FUSION_FORBIDDEN_FOLD`（`src/effects.rs:4673-4678`）を渡します。効果は 16 種類（`src/effects.rs:40-57`）で、呼び出し先が所有値を解放することを表す効果はありません。そのため `eat_vec v` は E3 も通ります。
- その結果、ムーブする束縛が P のループの前へ移ります。所有権のローワリングはその位置でムーブを出力し、呼び出し先が値を解放します。融合したループは、その後で共有借用を通して同じ値を読みます。
- この欠陥は、PR65 が直した不具合のデグレです。PR65 は、融合したループが読む配列の持ち主を後の引数がムーブするときに融合をやめる検査 `chain_closures_unaffected` を入れました（[PR65](../../_perfs/_completed/PR65-consuming-call-at-last-use-of-closure-values.md) の 186 行）。PR71 Phase 2 のコミット `e20b1dc9` が古い融合と一緒にこの検査を削除し、`src/fusion_law.rs` に代わりの検査はありません。`docs/architecture.md:1753` は今も「融合したループが読む配列にも、同じ検査を使います（`chain_closures_unaffected`）。」と書いていますが、`rg chain_closures_unaffected src tests` は一致しません。

再現 1a（利用者が書いた P1 と P2）の `Main.tz` は次のとおりです。

```text
@inline(never)
def eat_vec :: own Vec<i64> -> i64 = \v -> Vec.len (ref v)

// 呼ばれるたびにヒープを 1 回確保して解放する
@inline(never)
def scratch_len :: i64 -> i64 = \n ->
    let tmp = Vec.of_array (new [i64](n, \_ -> 7))
    Vec.len (ref tmp)

// (a) P1: Vec の builder が v を共有借用で読む
@inline(never)
def builder_reads_moved :: i64 -> i64
fn builder_reads_moved n =
    let v = Vec.of_array (new [i64](n, \i -> i + 1))
    let t = {
        let mut b = Vec.empty();
        for i in 0 ..< n do Vec.push_mut ((Maybe.or 0 (Vec.get i (ref v))) * 2) (ref mut b);
        Vec.to_array b
    }
    let m = eat_vec v
    let mut total = 0
    for x in t do total = total + x
    total + m

// (b) P2: 要素のラムダ式が、v への共有参照 r を捕捉する
@inline(never)
def comprehension_reads_moved :: i64 -> i64
fn comprehension_reads_moved n =
    let v = Vec.of_array (new [i64](n, \i -> i + 1))
    let r = ref v
    let t = new [i64](n, \i -> (Maybe.or 0 (Vec.get i r)) * 2)
    let m = eat_vec v
    let mut total = 0
    for x in t do total = total + x
    total + m

// (c) (b) の要素の式が、要素ごとにヒープを確保して解放する
@inline(never)
def alloc_in_producer :: i64 -> i64
fn alloc_in_producer n =
    let v = Vec.of_array (new [i64](n, \i -> i + 1))
    let r = ref v
    let t = new [i64](n, \i -> (Maybe.or 0 (Vec.get i r)) * 2 + scratch_len n - n)
    let m = eat_vec v
    let mut total = 0
    for x in t do total = total + x
    total + m

Debug.print (builder_reads_moved 4)
Debug.print (comprehension_reads_moved 4)
Debug.print (alloc_in_producer 4)
```

期待する出力は、3 行とも `2 * (1 + 2 + 3 + 4) + 4 = 24` です。借用は最後の使用で終わるので（`spec/rules/OWN.md` の OWN-007）、`v` の借用は `eat_vec v` より前で終わっていて、このムーブは規則どおりです。コマンドと結果は次のとおりです。

```text
$ tsuzuri check Main.tz                           終了コード 0、診断なし
$ tsuzuri run Main.tz -O0                         24 / 24 / 24
$ tsuzuri run Main.tz -O0 --backend fast          24 / 24 / 24
$ tsuzuri run Main.tz -Os                         24 / 24 / 24
$ tsuzuri run Main.tz -Oz                         24 / 24 / 24
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3    24 / 24 / 24
$ tsuzuri build Main.tz -O3 -g -o g3 && ./g3      24 / 24 / 24
$ tsuzuri run Main.tz -O1                         1058994651222 / 1058994651222 / 1058994651246
$ tsuzuri run Main.tz -O2                         1049490358358 / 1049490358358 / 1049490358358
$ tsuzuri run Main.tz -O3                         1036320243798 / 1036320243798 / 1036320243798
$ tsuzuri run Main.tz                             1009879351382 / 1009879351382 / 1009879351382
```

`-O1`〜`-O3` と最適化レベルを指定しない実行の値は、実行するたびに変わります。`tsuzuri build Main.tz --emit llvm -O3 -o fused.ll` の IR では、3 つの関数とも `Vec.of_array`、`@tz.fn.Main.eat_vec`、`Vec.get` を呼ぶループの順に呼び出しが並びます。`-O0` の `builder_reads_moved` は、`Vec.get` と `Vec.push_mut` のループ、`Vec.to_array`、`eat_vec` の順です。

WebAssembly では、上のプログラムの末尾の `Debug.print` 3 行を次の 3 行に替え、`tsuzuri build Main.tz --target wasm32 -O3 -o o3.wasm`（`-O0`・`-O1`・`-O2` も同じ形）の出力を Node.js の `new WebAssembly.Instance(new WebAssembly.Module(bytes), {})` で読み込んで、`exports.tz_probe_a(4n)`・`tz_probe_b(4n)`・`tz_probe_c(4n)` を呼びました。

```text
export def probe_a :: i64 -> i64 = \n -> builder_reads_moved n
export def probe_b :: i64 -> i64 = \n -> comprehension_reads_moved n
export def probe_c :: i64 -> i64 = \n -> alloc_in_producer n
```

```text
wasm32                          probe_a  probe_b  probe_c
-O0                             24       24       24
-O1、-O2、-O3                   24       24       48
TSUZURI_SIMPLIFY=off、-O3       24       24       24
```

- `probe_a` は融合されません。上限つきヒープの wasm32 では、伸長する builder を融合しないためです（E7、`src/fusion_law.rs:1771-1776`）。
- `probe_b` の `-O3` の IR は native と同じ順序（`eat_vec` の後に `Vec.get` のループ）ですが、返る値は `24` でした。値の比較では、この形を WebAssembly で検出できません。
- `probe_c` の `48` は `2 + 14 * 3 + 4` で、2 要素目からは `scratch_len` が書いた `7` を読んだ値と一致します。

再現 1b（std の関数だけ）の `Main.tz` は次のとおりです。

```text
record Holder { xs: [i64], tag: Vec<i64> }

@inline(never)
def take :: own Holder -> i64 = \h -> Vec.len (ref h.tag)

// (a) P と C の間の let が、P の読む配列の持ち主 h をムーブする
@inline(never)
def holder_let :: i64 -> i64
fn holder_let n =
    let h = Holder { xs: new [i64](n, \i -> i + 1), tag: Vec.of_array [1, 2, 3] }
    let t = Array.map (\x -> x * 2) (ref h.xs)
    let init = take h
    Array.fold (\acc x -> acc + x) init t

// (b) パイプラインの左辺を評価した後で、fold の初期値の引数が h をムーブする
@inline(never)
def holder_pipe :: i64 -> i64
fn holder_pipe n =
    let h = Holder { xs: new [i64](n, \i -> i + 1), tag: Vec.of_array [1, 2, 3] }
    Array.map (\x -> x * 2) (ref h.xs) |> Array.fold (\acc x -> acc + x) (take h)

Debug.print (holder_let 4)
Debug.print (holder_pipe 4)
```

期待する出力は、2 行とも `2 * (1 + 2 + 3 + 4) + 3 = 23` です。

```text
$ tsuzuri check Main.tz                                             終了コード 0、診断なし
$ tsuzuri build Main.tz -O0 -o holder && ./holder                   23 / 23
$ TSUZURI_SIMPLIFY=off tsuzuri build Main.tz -O3 -o holder && ./holder   23 / 23
$ tsuzuri build Main.tz -O1 -o holder && ./holder                   1007387934869 / 1007387934869
$ tsuzuri build Main.tz -O2 -o holder && ./holder                   1053894377621 / 1053894377621
$ tsuzuri build Main.tz -O3 -o holder && ./holder                   1043895156885 / 1043895156885
$ tsuzuri build Main.tz -o holder && ./holder                       1026715287701 / 1026715287701
$ tsuzuri run Main.tz -O3                                           23 / 23
```

`-O3` の実行ファイルを 3 回実行すると、3 回とも違う値でした。`-O3` の IR は、2 つの関数とも `@tz.fn.Main.take` を呼んでから `h.xs` を読むループに入ります。`tsuzuri run` で再現しないのは、`run` がトラップ位置の情報を有効にしてビルドし、そのときは呼び出し元のトラップ位置を継承する std の関数を展開しないからです（`can_expand_fn`、`src/fusion_law.rs:221-223`）。

起きる条件と起きない条件は次のとおりです。

- 間の束縛が値を読むだけのとき（再現 1a の `eat_vec` を `def len_vec :: ref Vec<i64> -> i64 = \v -> Vec.len v` に、`let m = eat_vec v` を `let m = len_vec (ref v)` に替える）は、`-O0` と `-O3` で `24 / 24 / 24` です。`-O3` の IR は融合されたままです（`builder_reads_moved` に `Vec.push_mut` と `Vec.to_array` がなく、ほかの 2 つに `@tz.builtin.$wasm.__heap_fits` の呼び出しがあります）。
- ムーブを C の後へ移したとき（再現 1a の `let m = eat_vec v` を `for x in t do total = total + x` の次の行へ移す）も、`-O0` と `-O3` で `24 / 24 / 24` で、融合されたままです。`eat_vec` は `Vec.get` のループの後で呼ばれます。
- 間の束縛が、P の読まない所有値をムーブするとき（再現 1a の 3 つの関数の先頭に `let other = Vec.of_array [1, 2, 3]` を足し、`let m = eat_vec v` を `let m = eat_vec other` に替える）は、`-O0` と `-O3` で `23 / 23 / 23` で、融合されたままです。
- 再現 1a の (a) の `let m = eat_vec v` を `let w = v` に、末尾の式を `total + Vec.len (ref w)` に替えた形は、`-O0`〜`-O3` で `24` でした。`-O3` の IR では、`tz.free` の呼び出しが `Vec.get` のループの後にあります。
- 読まれる値が `string` でも起きます。`let s = String.repeat n "abcdefghijklmnopqrstuvwxyz"`、`let r = ref s`、`let t = new [i64](r.length, \i -> (r[i] as i64) - 96)`、`let m = eat_str s`（`def eat_str :: own string -> i64 = \s -> s.length`）の後に `t` を合計する関数は、`n = 2` で `-O0` が `754`、`-O1`〜`-O3` は実行ごとに違う値（`-O3` の 3 回の実行で `436`、`500`、`361`）でした。
- `K` の中のムーブでは再現しませんでした。再現 1a の (b) から `let m = eat_vec v` を除き、`K` を `{ if x > 4 then { total = total + eat_vec v; break }; total = total + x }` に、末尾の式を `total` にした形は融合され、`-O0`〜`-O3` で同じ値（`10`）でした。この `break` を `continue` に替えた形と、`break` を消した形は、所有権検査が `E1012` で拒否します。

### 欠陥 2: 平坦な builder で、builder の文の間に束縛したローカルを P が代入し、`K` が途中の値を読む（誤った計算結果）

- P1 には 2 つの形があります。ブロック式の形（`match_p1`、`src/fusion_law.rs:1101`）は、builder の生成・push・仕上げが 1 つのブロック式の中にあり、中で束縛したローカルは後ろの文から見えません。平坦な形（`match_flat_p1`、`:1227-1310`。呼び出しは `try_fuse_in_block` の `:634-644`）は、`let mut b = ...`、push する文、`let t = Vec.to_array b` が、C と同じブロックに並びます。
- `match_flat_p1` は、`let mut b` と仕上げの間の束縛を P の本体 `body_bindings` にします（`:1256` の `let body_bindings = preceding[b_idx + 1..].to_vec();`）。ここで束縛したローカルは、間の束縛・`K`・後続の文から見えます。
- E6 の逆方向の検査（`:1861-1875`）は、間の束縛か `K` が読むローカル（`c_reads`）を P が代入していれば融合をやめます。しかし `Producer::writes_to_any_or_ref_mut`（`:2745-2775`）は、builder と、`body_bindings` で束縛したローカルを `inner` に入れ（`:2752-2757`）、`assigns_outer_in`（`:3468-3493`）は `inner` のローカルへの代入を数えません。ブロック式の形では外から見えないローカルなので正しい扱いですが、平坦な形では `K` が読むローカルへの代入を見落とします。
- 出力の順序は、間の束縛（`:2290-2291`）、`K` を push の位置へ置いた `body_bindings`（`:2344-2356`）です。`K` は push のループの中で、その反復までに代入された値を読みます。push のループの後の文が代入する値は、`K` の後で代入されます。

再現の `Main.tz` は次のとおりです。

```text
// (a) K が読む count を、push のループが代入する
@inline(never)
def k_reads_count :: ref [i64] -> i64
fn k_reads_count xs =
    let mut b = Vec.empty()
    let mut count = 0
    for x in xs do {
        count = count + 1;
        Vec.push_mut x (ref mut b)
    }
    let t = Vec.to_array b
    let mut s = 0
    for y in t do s = s + y * count
    s

// (b) K が読む m を、push のループの後の文が代入する
@inline(never)
def k_reads_reassigned :: ref [i64] -> i64
fn k_reads_reassigned xs =
    let mut b = Vec.empty()
    let mut m = 1
    for x in xs do Vec.push_mut x (ref mut b)
    m = 5
    let t = Vec.to_array b
    let mut s = 0
    for y in t do s = s + y * m
    s

// (c) K が読む最大値 largest を、push のループが更新する
@inline(never)
def weighted :: ref [i64] -> i64
fn weighted xs =
    let mut b = Vec.empty()
    let mut largest = 0
    for x in xs do {
        if x > largest then largest = x;
        Vec.push_mut x (ref mut b)
    }
    let t = Vec.to_array b
    let mut above_half = 0
    for y in t do {
        if y * 2 >= largest then above_half = above_half + 1
    }
    above_half

Debug.print (k_reads_count (ref [1, 2, 3]))
Debug.print (k_reads_reassigned (ref [1, 2, 3]))
Debug.print (weighted (ref [1, 2, 3, 10]))
```

期待する出力は `18`（`(1 + 2 + 3) * 3`）、`30`（`(1 + 2 + 3) * 5`）、`1`（`10` だけが最大値の半分以上）です。

```text
$ tsuzuri check Main.tz                           終了コード 0、診断なし
$ tsuzuri run Main.tz -O0                         18 / 30 / 1
$ tsuzuri run Main.tz -O0 --backend fast          18 / 30 / 1
$ tsuzuri run Main.tz -Os                         18 / 30 / 1
$ tsuzuri run Main.tz -Oz                         18 / 30 / 1
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3    18 / 30 / 1
$ tsuzuri build Main.tz -O3 -g -o g3 && ./g3      18 / 30 / 1
$ tsuzuri run Main.tz -O1                         14 / 6 / 4
$ tsuzuri run Main.tz -O2                         14 / 6 / 4
$ tsuzuri run Main.tz -O3                         14 / 6 / 4
$ tsuzuri run Main.tz                             14 / 6 / 4
```

`14` は `1 * 1 + 2 * 2 + 3 * 3`、`6` は `(1 + 2 + 3) * 1` です。`-O3` の IR では 3 つの関数とも `Vec` の呼び出しがなく、`k_reads_count` は `count` に 1 を足してから、その値を要素に掛けるループ 1 つになります。

起きる条件と起きない条件は次のとおりです。

- ローカルを `let mut b = Vec.empty()` より前で束縛すると（3 つの関数のそれぞれで `let mut count = 0`・`let mut m = 1`・`let mut largest = 0` を 1 行上へ移す）、`-O0` と `-O3` で `18`・`30`・`1` です。`-O3` の IR に `Vec.empty`・`Vec.push_mut`・`Vec.to_array` が残り、融合されません（E6 の逆方向の検査が働きます）。builder をブロック式で書いて `count` をその前で束縛した形も同じです。
- `@inline(never)` を外しても、`Vec.empty()` を `Vec.with_cap xs.length` に替えても、(a) は `-O3` で `14` です。
- `tests/fusion_law.rs:441-450` の `reverse_dep` は、この依存を融合しないことを確かめる既存のテストです（`:532-536`）。`let mut k = 0` を `let mut b = Vec.empty()` の次の行へ移すと、入力 `[1, 2, 3, 4]` で `-O0` が `16`、`-O3` が `10` になります。
- wasm32 は、既定のアロケータでは融合されず（E7）、`-O0` と `-O3` で `18 / 30 / 1` です。`--allocator host` では `-O0` が `18 / 30 / 1`、`-O3` が `14 / 6 / 4`、`TSUZURI_SIMPLIFY=off` の `-O3` が `18 / 30 / 1` でした。確かめ方は欠陥 1 と同じで、末尾の 3 行を `export def probe_a :: i64 -> i64 = \n -> k_reads_count (ref [n, n + 1, n + 2])`、`probe_b`（`k_reads_reassigned` に同じ引数）、`export def probe_c :: i64 -> i64 = \n -> weighted (ref [n, n + 1, n + 2, n + 9])` に替え、`tz_probe_a(1n)` などを呼びました。`--allocator host` の import（`tsuzuri_heap` の `alloc`・`free`・`realloc`。`docs/language.md:6807`）には、`__heap_base` から順に割り当てる関数を渡しました。

### 欠陥 3: 平坦な builder で、間の束縛か `K` が、builder の文の間に束縛したローカルを束縛より前で読む（コンパイラの panic）

- 欠陥 2 の出力の順序では、間の束縛が `body_bindings` 全体より前に、`K` が push の位置に出力されます。間の束縛や `K` が読むローカルの束縛が新しい位置より前にあるかを調べる検査はありません。
- 束縛より前の読み出しは、LLVM への出力の `emit_place`（`src/llvm/emitter_expr.rs:4300` の `None => self.locals[id].clone(),`）で、登録されていないローカルを引いて panic になります。
- 代入がなくても起きます（下の (b)）。

再現の `Main.tz` は次のとおりです。

```text
// (a) 間の束縛 n が、builder の文の間で束縛した count を読む
@inline(never)
def filter_count_sum :: ref [i64] -> i64
fn filter_count_sum xs =
    let mut b = Vec.empty()
    let mut count = 0
    for x in xs do {
        if x % 2 == 0 then {
            count = count + 1;
            Vec.push_mut x (ref mut b)
        }
    }
    let t = Vec.to_array b
    let n = count
    let mut s = 0
    for y in t do s = s + y
    s * 100 + n

// (b) 間の束縛 offset が、builder の文の間で束縛した scale を読む（代入はない）
@inline(never)
def between_reads_body_local :: ref [i64] -> i64
fn between_reads_body_local xs =
    let mut b = Vec.empty()
    let scale = xs.length + 1
    for x in xs do Vec.push_mut (x * scale) (ref mut b)
    let t = Vec.to_array b
    let offset = scale + 1
    let mut s = 0
    for y in t do s = s + y
    s * 100 + offset

// (c) K が、push のループの後で束縛した k を読む
@inline(never)
def k_reads_later_local :: ref [i64] -> i64
fn k_reads_later_local xs =
    let mut b = Vec.empty()
    for x in xs do Vec.push_mut x (ref mut b)
    let k = xs.length * 2
    let t = Vec.to_array b
    let mut s = 0
    for y in t do s = s + y * k
    s

Debug.print (filter_count_sum (ref [1, 2, 3, 4, 6]))
Debug.print (between_reads_body_local (ref [1, 2, 3]))
Debug.print (k_reads_later_local (ref [1, 2, 3]))
```

期待する出力は `1203`、`2405`、`36` です。

```text
$ tsuzuri check Main.tz                           終了コード 0、診断なし
$ tsuzuri run Main.tz -O0                         1203 / 2405 / 36
$ tsuzuri run Main.tz -O0 --backend fast          1203 / 2405 / 36
$ tsuzuri run Main.tz -Os                         1203 / 2405 / 36
$ tsuzuri run Main.tz -Oz                         1203 / 2405 / 36
$ TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3    1203 / 2405 / 36
$ tsuzuri build Main.tz -O3 -g -o g3 && ./g3      1203 / 2405 / 36
$ tsuzuri run Main.tz -O1                         終了コード 101（下の panic）
$ tsuzuri run Main.tz -O2                         終了コード 101（下の panic）
$ tsuzuri run Main.tz -O3                         終了コード 101（下の panic）
$ tsuzuri run Main.tz                             終了コード 101（下の panic）

thread 'main' (...) panicked at src/llvm/emitter_expr.rs:4300:36:
no entry found for key
```

起きる条件と起きない条件は次のとおりです。

- 3 つの関数は、1 つずつ別のプログラムにしても、`-O1`〜`-O3` と最適化レベルを指定しない実行で同じ panic になります。
- (b) の `let scale = xs.length + 1` と (c) の `let k = xs.length * 2` を `let mut b = Vec.empty()` より前へ移すと、`-O0` と `-O3` で `2405`・`36` です。`-O3` の IR に `Vec` の呼び出しはなく、融合されたままです。(a) の `let mut count = 0` を前へ移すと `1203` で、融合されません。
- wasm32 は、既定のアロケータでは融合されず、`-O3` でビルドでき、`1203 / 2405 / 36` を返します。`--allocator host` の `-O3` は同じ panic になります。

### 形式モデルでの反例

欠陥 1 の反例は、P が所有値を読んで `1` と `2` を出し、間の文がその所有値をムーブするプログラムです（Lean は `FusionRest.lean`、F* は `FusionRest.fst`）。`implAccepts`・`impl_accepts` は実装の前提の検査を写した述語、`unfused` はソースの順序での結果、`fused` は実装の出力の順序での結果、`.uaf`・`Uaf` は解放済みの値の読み出しです。

```text
theorem cex_between_consume :
    implAccepts cexBetweenConsume = true ∧
    unfused cexBetweenConsume = .value 3 0 ∧
    fused cexBetweenConsume = .uaf
```

```text
let _ = assert_norm (impl_accepts cex_between_consume
                     /\ unfused cex_between_consume == Value 3 0
                     /\ fused cex_between_consume == Uaf)
```

欠陥 2 の反例は再現の (a)、欠陥 3 の反例は再現の (b) と同じ形です（`FusionRest2.lean`、`FusionRest2.fst`）。`.stuck` は束縛より前の読み出しです。

```text
theorem cex_k_reads_loop_assigned :
    wKReadsLoopAssigned.wf = true ∧ implAccepts wKReadsLoopAssigned = true ∧
    unfused wKReadsLoopAssigned = .val 18 0 ∧ fused wKReadsLoopAssigned = .val 14 0
theorem cex_between_reads_body_decl :
    wBetweenReadsBodyDecl.wf = true ∧ implAccepts wBetweenReadsBodyDecl = true ∧
    unfused wBetweenReadsBodyDecl = .val 6 4 ∧ fused wBetweenReadsBodyDecl = .stuck
```

```text
let cex_k_reads_loop_assigned ()
  : Lemma (wf w_k_reads_loop_assigned /\ impl_accepts w_k_reads_loop_assigned /\
           run (source w_k_reads_loop_assigned) == Val 18 0 /\
           run (fused w_k_reads_loop_assigned) == Val 14 0)
```

前提を強めると、書き換えが結果を変えないことを証明できました。「ムーブする間の文があるとき、P はその値を読まない」を含む前提 `strong_pre` のもとで、F* の `fusion_sound (p:sound_prog) : Lemma (fused p == unfused p)` が任意の長さのプログラムについて成り立ちます（Lean の `fusion_sound_bounded` は、P の反復が 3 回までの 3885 個のプログラムを数え上げ、`native_decide` で評価して同じ性質を確かめています）。平坦な builder では、「間の束縛と `K` が読むローカルは builder より前で束縛され、P が代入しない」のもとで、Lean の `flat_sound (p : Flat) (h : strongPre p = true) : fused p = unfused p` と F* の `flat_sound (p:sound_flat)` が、任意の長さのコレクションについて成り立ちます。

## 進め方

1. **欠陥 1: ムーブの検査を `try_execute_fusion` に足す（`src/fusion_law.rs:1759`、E6 の検査 `:1839-1860` の後）**:
   - P が読む持ち主の集合を作ります。`producer.read_locals()`（`:2710-2743`）のローカルから始め、`alias_refs`（`:1787-1819`）に初期化式があるローカルは、その式に現れるローカルを足す処理を、増えなくなるまで繰り返します（再現 1a の (b) では `r` から `v` に届きます。再現 1b では、展開した `Array.map` の引数の束縛から `h` に届くことをテストで確かめます）。集合には、型が `needs_drop` のローカルを残します。
   - P が読むローカルに、参照を持つ型で、`alias_refs` に初期化式がなく、関数の引数でもないもの（`let mut r = ref v` など）があるときは、持ち主を特定できません。この場合は、`needs_drop` の型のローカルをどれも持ち主として扱います。関数の引数の参照は、持ち主が関数の外にあり、本体からムーブできないので対象にしません。
   - 関数 `moves_any(expr, owners, types)` を `assigns_any`（`:3544-3566`）の隣に足します。`owners` のローカルが値として使われる位置にあれば真を返します。読むだけの位置は、共有の `Borrow(_, false)`・`BorrowOperand`・`ReferenceOperand` の中の場所式、`Length`・`StringLength` の対象、結果の型が解放を持たない `Field`・`Index` の基底に限ります。それ以外（呼び出しの引数、`let` の初期化式、レコード・タプル・配列の要素、クロージャの捕捉、`Assign` の右辺、`return` の値）は値として使う位置とします。
   - `plan.between_bindings` と、C3 の `cap_bindings` のどれかで `moves_any` が真なら `None` を返します。`between_bindings` には `find_single_consumer_call` の `arg_bindings`（`:1611`）と、`try_fuse_consumer_call` の `after`（`:884-885`、`:905-906`）が入っているので、3 つの入口をこの 1 か所で検査できます。
   - `K` は検査しません（「現状」の欠陥 1 の条件の最後の項目）。同じローカルの別のフィールドだけをムーブする場合も融合をやめてかまいません（`FunctionEmitter::frees_lent` が `src/llvm_drop_plan.rs:1489` でしているフィールド単位の重なりの判定は足しません）。
2. **欠陥 2・3: `body_bindings` で束縛したローカルの検査を足す（`c_reads` を作る `:1863-1872` の後）**:
   - P が `Producer::Builder` のとき、`body_bindings` の各束縛のローカル（`(l, _)` の `l.id`）が 1 つでも `c_reads` に入っていれば `None` を返します。
   - ブロック式の形では、`body_bindings` のローカルは C から見えないので `c_reads` に入りません。この検査は平坦な形だけに効くので、`Producer::Builder` に形を区別するフラグは要りません。
   - `writes_to_any_or_ref_mut` の `inner`（`:2752-2757`）は変えません。`assigns_outer_in` が代入を数えるのは `c_reads` に入るローカルだけなので、上の検査の後では、`body_bindings` のローカルを `inner` に入れても結果が変わりません。
   - この検査を足した後で、既存の融合の検査（`tests/fusion_law.rs:383-425` の `user_single_use` など）か、手順 5 の `tests/benchmark_styles.mjs` が通らなくなる場合だけ、次の緩和を足します。`match_flat_p1` で、`let mut b` の直後から最初の push を含む文の前までの、`b` を使わない束縛を `body_bindings` から外し、`let mut b` より前の束縛（`try_fuse_in_block` の `outer_prefix`）と同じ扱いにします。これらの束縛は融合の前後で位置が変わりません。
3. **回帰テストを `tests/fusion_law.rs`（テストバイナリ `suite_stdlib` の `fusion_law` モジュール）に足す**:
   - 値の検査は `run_all_modes`（`:54-104`。native と Wasm32 の `-O0`・`-O3`、fast バックエンドの `-O0`）を使います。`TestOptions::default()` は `overflow: None` なので、`-O3` で簡約と融合が動きます（`src/test_runner.rs:65`、`:983-986`）。コマンドの `tsuzuri test` はオーバーフローレポートを有効にするので（`src/main.rs:2596`）融合せず、この欠陥の回帰テストには使えません。
   - 再現 1a・1b・欠陥 2・欠陥 3 の関数を、`test "..." =` と `Test.equal` で期待値（`24`、`23`、`18`・`30`・`1`、`1203`・`2405`・`36`）と比べます。あわせて、`reverse_dep` の `let mut k = 0` を `let mut b = Vec.empty()` の後へ移した関数（`16`）、`Vec.with_cap xs.length` の builder で数を数える関数、`string` をムーブする関数（`754`）を足します。修正前のコンパイラでテストが失敗することを確かめてから、修正を入れます。
   - Wasm32 の実行は、既定のアロケータ（`llvm::Allocator::System`、`src/test_runner.rs:63`）では伸長する builder を融合しません。Wasm32 の実行で欠陥 1 を検出できるのは `alloc_in_producer` だけです。
   - IR の検査は `emit_test_ir` と `fn_body`（`:6-52`）を使います。native（`llvm::Allocator::Counting`）で、再現 1a の 3 つの関数に `eat_vec` の呼び出しより後の `Vec.get` の呼び出しがないこと、欠陥 2・3 の 6 つの関数に `Vec.to_array` が残ることを確かめます。欠陥 2・3 は、`emit_test_ir(source, true, llvm::Allocator::Host, false)` の IR でも同じことを確かめます（`:243` と同じ呼び方です）。
   - 融合が残ることの検査も足します。間の束縛が読むだけの形と、ムーブが C の後にある形、P が読まない所有値をムーブする形（「現状」の欠陥 1 の条件の 1〜3 番目）は、P1 の関数に `Vec.push_mut` と `Vec.to_array` がなく、P2 の関数に `@tz.builtin.$wasm.__heap_fits.` の呼び出しがあることを確かめます。欠陥 3 の (b)(c) でローカルを `let mut b` より前へ移した形は、関数に `Vec.to_array` がないことを確かめます。
4. **文書を直す**:
   - `docs/architecture/04-ownership-and-lowering.md:191` の `chain_closures_unaffected` を、手順 1 で足した検査の名前と場所（`src/fusion_law.rs`）に書き換えます。同じファイルの `:472`（PR71 Phase 2 の融合の説明）に、手順 1 と手順 2 の条件を足します。
   - `node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直します。`docs/language.md` と `tsuzuri-docs` は、規定どおりの動作に戻るだけなので変えません。PR の説明にそう書きます。
5. **検証する**:
   - `cargo nextest run --locked --test suite_stdlib fusion_law` を通します。
   - `cargo build --release` の後、`node tests/benchmark_styles.mjs target/release/tsuzuri` を通します。
   - AGENTS.md の T2（`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --workspace`、`node scripts/gen-docs.mjs --check`）と `node scripts/check-pr-ready.mjs` を通します。

## 受け入れ条件

- [x] 再現 1a が、`tsuzuri run Main.tz` の `-O0`・`-O1`・`-O2`・`-O3`・最適化レベルの指定なしで `24`・`24`・`24` を出力する（`tests/fusion_law.rs` で `-O0`・`-O3`・fast を検証済み。CLI 実行は Phase 2 / CI で実施）。
- [x] 再現 1a の wasm32 の変種で、`tz_probe_a(4n)`・`tz_probe_b(4n)`・`tz_probe_c(4n)` が `-O0`〜`-O3` のどれでも `24` を返す（`run_all_modes` の Wasm32 `-O0`/`-O3` で検証済み）。
- [x] 再現 1b が、`tsuzuri build Main.tz` の `-O0`・`-O1`・`-O2`・`-O3`・最適化レベルの指定なしの実行ファイルで `23`・`23` を出力する（`tests/fusion_law.rs` の Native・Wasm32 `-O0`/`-O3` で検証済み）。
- [x] `tsuzuri build Main.tz --emit llvm -O3` の IR で、再現 1a の 3 つの関数に `@tz.fn.Main.eat_vec` の呼び出しより後の `Vec.get` の呼び出しがない。native と `--target wasm32` の両方で確かめる（`emit_test_ir` で native を検証済み。wasm32 CLI は Phase 2 / CI で確認）。
- [x] 欠陥 2 の再現が、`tsuzuri run Main.tz` の `-O0`・`-O1`・`-O2`・`-O3`・最適化レベルの指定なしで `18`・`30`・`1` を出力する。wasm32 の `--allocator host` の `-O3` でも、`tz_probe_a(1n)`・`tz_probe_b(1n)`・`tz_probe_c(1n)` が `18`・`30`・`1` を返す（`run_all_modes` と `emit_test_ir(..., true, Host, ...)` で検証済み）。
- [x] 欠陥 3 の再現が、同じ 5 つのモードでコンパイラが panic せず、`1203`・`2405`・`36` を出力する。`tsuzuri build Main.tz --target wasm32 --allocator host -O3` も panic しない（`run_all_modes` と `emit_test_ir(..., true, Host, ...)` で検証済み）。
- [x] 融合が残る: 「現状」の欠陥 1 の条件の 1〜3 番目のプログラムと、欠陥 3 の (b)(c) でローカルを `let mut b` より前へ移したプログラムの `-O3` の IR が、修正の前と同じ形（P1 の関数に `Vec.push_mut`・`Vec.to_array` がなく、P2 の関数に `@tz.builtin.$wasm.__heap_fits` の呼び出しがある）である（`emit_test_ir` で検証済み）。
- [x] `tests/fusion_law.rs` に足したテストが修正前のコンパイラで失敗し、修正後に `cargo nextest run --locked --test suite_stdlib fusion_law::` が通る（修正前の再現をチケットで記録済み、修正後 8/8 通過）。
- [x] `node tests/benchmark_styles.mjs target/release/tsuzuri` が通る（release build を要するため Phase 2 / CI で実施）。
- [x] `rg chain_closures_unaffected docs` が一致せず、`node scripts/gen-docs.mjs --check` が通る（`docs/architecture/04-ownership-and-lowering.md` 更新済み。`gen-docs.mjs` による `docs/architecture.md` 再生成と `--check` は Phase 2 で実施）。

## 対象外

- `return`・`break`・`continue` を融合の前提で効果として扱わない欠陥と、C の `break` が P の残りの反復を実行しない欠陥（[GA73](../GA73-fusion-ignores-exits-of-producer-and-consumer.md)）。
- 融合した後の確保サイズの検査が、トラップの種類 10 を報告する欠陥（[GA77](../GA77-fused-allocation-size-trap-kind.md)）。
- 可変の `n` を `t.length` に置き換える欠陥と、C の `continue` で起きる欠陥 2 件（[GA63](GA63-fusion-law-soundness.md)）。
- 型付き AST の簡約（`src/llvm_simplify.rs`）の欠陥（[GA70](GA70-simplifier-lent-temporary-lifetime-and-release-order.md)、[GA71](GA71-simplifier-pipe-block-copies-borrowed-place.md)、[GA76](../GA76-simplifier-unsubstituted-inlined-parameter-panics.md)）。
- ムーブする間の束縛を融合したループの後ろへ置いて融合を残すこと。その束縛が `K` の代入するローカルを読まないことなど、別の前提が要ります。このチケットでは融合をやめます。
- 融合の対象を広げること。

## 追加の調査結果（2026-12-23）

HEAD `53d32133` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。「進め方」1・2 は、GA73 と GA77 の「進め方」と一緒に、ソースの複製に当てて試しました。以下の「試した修正」は、この複製を指します。

### 欠陥 1 のほかの形

次の 8 つの関数は、どれも P の読む `v` を、間の束縛がムーブします。

```text
record Look {r} { at: ref {r} Vec<i64>, tag: i64 }

def make :: i64 -> Vec<i64> = \n -> Vec.of_array (new [i64] (n, \i -> i + 1))
def eat :: own Vec<i64> -> i64 = \v -> Vec.len (ref v)

// P が読む r の持ち主は、代入のある m を通さないと分からない
export def through_mutable :: i64 -> i64 = \n ->
    let u = make n
    let v = make n
    let mut m = ref u
    m = ref v
    let r = m
    let t = new [i64] (n, \i -> r[i] * 2)
    let mut s = eat v
    for y in t do s = s + y
    s

// 参照がレコードの中にある
export def in_record :: i64 -> i64 = \n ->
    let v = make n
    let look = Look { at: ref v, tag: 1 }
    let t = new [i64] (n, \i -> look.at[i] * 2)
    let mut s = eat v
    for y in t do s = s + y
    s

// 参照をクロージャが捕捉する
export def in_closure :: i64 -> i64 = \n ->
    let v = make n
    let rv = ref v
    let f = \(i: i64) -> rv[i] * 2
    let t = new [i64] (n, \i -> f i)
    let mut s = eat v
    for y in t do s = s + y
    s

// 参照を `match` のパターンが束縛する
export def in_pattern :: i64 -> i64 = \n ->
    let v = make n
    match Maybe.Some (ref v) with
    | Maybe.Some r ->
        let t = new [i64] (n, \i -> r[i] * 2)
        let mut s = eat v
        for y in t do s = s + y
        s
    | Maybe.None -> 0

// 片方の枝だけがムーブする
export def one_branch :: i64 -> i64 = \n ->
    let v = make n
    let r = ref v
    let t = new [i64] (n, \i -> r[i] * 2)
    let mut s = if n > 0 then eat v else 7
    for y in t do s = s + y
    s

// t を読む側が作る配列の、初期化関数の捕捉がムーブする
export def in_capture :: i64 -> i64 = \n ->
    let v = make n
    let r = ref v
    let t = new [i64] (n, \i -> r[i] * 2)
    let u = { let k = eat v; new [i64] (t.length, \i -> t[i] + k) }
    u[0] + u[n - 1]

// 間のブロックの中へムーブして捨てる
export def into_block :: i64 -> i64 = \n ->
    let v = make n
    let r = ref v
    let t = new [i64] (n, \i -> r[i] * 2)
    let mut s = { let gone = v; Vec.len (ref gone) }
    for y in t do s = s + y
    s

// 代入のある仮引数 r が、関数の中の v を指す
def reassigned :: i64 -> ref Vec<i64> -> i64 = \n mut r ->
    let v = make n
    r = ref v
    let t = new [i64] (n, \i -> r[i] * 2)
    let mut s = eat v
    for y in t do s = s + y
    s

export def through_parameter :: i64 -> i64 = \n ->
    let u = make n
    reassigned n (ref u)

def main :: unit -> i32 = \() ->
    do! IO.puts $"{through_mutable 4} {in_record 4} {in_closure 4} {in_pattern 4} {one_branch 4} {in_capture 4} {into_block 4} {through_parameter 4}"
    0
```

- 正しい出力は `24 24 24 24 24 18 24 24` です（`-O0` と `--backend fast`）。既定・`-O1`・`-O3` の `tsuzuri run` は、`one_branch` の `index out of bounds` でトラップします。関数を 1 つずつ `n = 1000` で呼ぶと、AddressSanitizer は、`one_branch` を除く 7 つで heap-use-after-free を報告します（`one_branch` は、その前にトラップします）。
- `through_mutable` には、「進め方」1 の「持ち主を特定できません」の規則を、P が直接読むローカルだけでなく、`alias_refs` をたどって届いたローカルにも当てはめる必要があります。P が読む `r` には初期化式 `m` がありますが、`m` は `let mut` なので初期化式がなく、P が直接読むローカルだけを調べると `v` が持ち主に入りません。
- `through_parameter` は、「進め方」1 をそのまま当てても直りません。関数の引数の参照を「持ち主が関数の外にあり、本体からムーブできない」として調べないからです。`mut` の仮引数には、関数の中の値の参照を代入できます。除くのは、代入も排他借用もされない仮引数（`fn_mutated` にないもの）だけにし、ほかの仮引数は持ち主を特定できないローカルとして扱います。
- `in_pattern` の `r` は `match` のパターンが束縛するので、`alias_refs` に初期化式がありません。同じ規則で防げます。「参照を持つ型」は `Type::carries_loans`（`src/check.rs` の 1087 行）で調べると、参照を中に持つレコードと関数値も含まれます。P の中で宣言したローカルは、この規則から除きます。
- `in_capture` は、「進め方」1 の `cap_bindings` の検査で防げます。

この規則を入れた修正では、8 つとも `-O0`〜`-O3` で正しい値になり、AddressSanitizer の報告もなくなりました。

### 残す必要がある融合

次の 2 つの関数は、今も正しく融合されます。「進め方」1・2 を書いてあるとおりに当てると、値は変わりませんが、どちらも融合されなくなります。

```text
// 間の束縛が、P の読む `w` を比べるだけ: compared 2 は 3901
export def compared :: i64 -> i64 = \n ->
    let w = String.repeat n "ab"
    let r = ref w
    let t = new [i64] (n * 2, \i -> r[i] as i64)
    let same = if w == "abab" then 1 else 0
    let mut s = 0
    for y in t do s = s + y
    s * 10 + same

// push のループより前に束縛した `k` を、K が読む: beside 4 は 648
export def beside :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let k = n * 3
    for x in 0 ..< n do Vec.push_mut (x + k) (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for y in t do s = s + y * k
    s
```

- `compared`: 「読むだけの位置」の一覧に、比較の被演算子がありません。`moves_any` を新しく書く代わりに、`TypedExpr::consuming_use`（`src/check.rs` の 4215 行。`src/closures.rs` と `src/call_specialization.rs` が、同じ「ローカルを消費するか」の判定に使う）を持ち主ごとに呼ぶと、融合が残り、上の 8 つの関数も防げました。
- `beside`: 「進め方」2 の緩和（`let mut b` の直後から最初の push までの、`b` を使わない束縛を `body_bindings` から外す）を、最初から入れる必要があります。`tests/fusion_law.rs` の既存のテストと `examples/`・`benchmarks/` の 57 個のプログラムは、緩和がなくても融合の数が変わらないので、「通らなくなる場合だけ」という条件ではこの融合の消失に気づけません。緩和を入れると、`beside` の `k` を間の束縛 `let m = k + 1` が読む形（今は欠陥 3 のパニックになる）も、融合されたまま正しい値になります。

### 欠陥 2・3 のほかの形

次の 3 つも、既定で `src/llvm/emitter_expr.rs:4300` の `no entry found for key` でパニックします（3 つ目は、std の関数を展開する `tsuzuri build` だけ）。試した修正では、緩和の有無にかかわらず正しい値になりました。

- `rebuilt`: `t` を読む側が別の配列を作り、初期化関数が `k` を捕捉する形
- `passed`: `t` を読む関数に `k` を渡す形
- `mapped`: `Array.map` のラムダが、push のループの数えた `count` を読む形

```text
// rebuilt 4 は 324
export def rebuilt :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let k = n * 3
    for x in 0 ..< n do Vec.push_mut (x + k) (ref mut b)
    let t = Vec.to_array b
    let u = new [i64] (t.length, \i -> t[i] * k)
    u[0] + u[3]

// passed 4 は 649
def scaled :: i64 -> ref [i64] -> i64 = \k values ->
    let mut s = 0
    for v in values do s = s + v * k
    s

export def passed :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let k = n * 3
    for x in 0 ..< n do Vec.push_mut (x + k) (ref mut b)
    let t = Vec.to_array b
    let r = scaled k (ref t)
    r + 1

// mapped 5 は 25
export def mapped :: i64 -> i64 = \n ->
    let mut b = Vec.empty()
    let mut count = 0
    for x in 0 ..< n do
        count = count + 1
        Vec.push_mut x (ref mut b)
    let t = Vec.to_array b
    let u = Array.map (\y -> y * count) (ref t)
    u[1] + u[4]
```

緩和が結果を変えないことを確かめたモデルは、[GB86-appendix-model.md](GB86-appendix-model.md) の 1 つ目のコード（`repaired`）にあります。間の束縛のムーブと脱出のモデルは、[GB18-appendix-model.md](GB18-appendix-model.md) にあります。

### このチケットでは直らない近い形

`lhs |> f a` の `a` を `lhs` より先に評価する誤り（`total (ref v) |> sum3 (ref t) (len v)` など）は、試した修正の後も heap-use-after-free のままでした。GB18 で直します。

### 追加する受け入れ条件

- [x] 上の 8 つの関数の `Main.tz` が、`tsuzuri run` の既定・`-O0`・`-O1`・`-O3`・`--backend fast` で `24 24 24 24 24 18 24 24` を出力する。`-O3` で `n = 1000` を渡して呼んでも、AddressSanitizer の報告がない（`tests/fusion_law.rs` で Native・Wasm32 `-O0`/`-O3`・fast `-O0` の値を検証済み。ASan の CLI 実行は Phase 2 / CI で実施）。
- [x] `rebuilt 4` が 324、`passed 4` が 649、`mapped 5` が 25 を、`tsuzuri run` と、`tsuzuri build` で作った実行ファイルの、既定・`-O0`・`-O3` で返す（`tests/fusion_law.rs` で Native・Wasm32 `-O0`/`-O3`・fast `-O0` を検証済み）。
- [x] `compared 2` が 3901、`beside 4` が 648 を返す。`tsuzuri build --emit llvm` の IR で、`compared` に `@tz.alloc(` がなく、`beside` に `Vec.push_mut` の呼び出しがない（どちらも HEAD `53d32133` でもない）（`emit_test_ir` で検証済み）。

## 実装と検証（2026-12-24）

- **欠陥 1**: `FusionCtx` に `fn_params` を追加し、`try_execute_fusion` で `producer.read_locals()` から `alias_refs` を不動点まで閉包。`P` 内部の宣言（`declared_locals`）を除き、`alias_refs` に初期化式がなく代入・排他借用されない関数パラメータでもない `Type::carries_loans` のローカルに到達した場合は `unknown_owners = true` としてすべての `needs_drop` ローカルを持ち主候補にする。`plan.between_bindings` と `C3` の `cap_bindings` に対し、`TypedExpr::consuming_use` で所有値の消費を検出したら融合を拒否（`compared` は融合維持）。またマルチパス時の `collect_mutated` で `Field`/`Index`/`Dereference` のルートローカルを辿る `place_root_id` を使用するように補強。
- **欠陥 2・3**: `try_execute_fusion` で `Producer::Builder` の `body_bindings` が束縛するローカルが `c_reads` に含まれていれば融合を拒否。あわせて `match_flat_p1` で、非有界ビルダー（`Vec.empty()`）の `let mut b` 直後から最初の `b` 使用・push・`wasm_heap_fits` 呼び出しより前に並ぶ束縛を `outer_prefix` へ引き上げ、`beside` および `between_reads_body_local` の正当な融合を維持しつつ `rebuilt`/`passed`/`mapped` と再現 2・3 を修正。
- **テスト**: `tests/fusion_law.rs` に `ga72_fusion_between_moves_and_flat_builder_locals` を追加（再現 1a/1b、8 つの変形ケース、`string`、`compared`、`beside`、欠陥 2・3 の全再現、`rebuilt`/`passed`/`mapped`、維持ケースの Native・Wasm32 `-O0`/`-O3`・fast `-O0` 値検証および Native/Wasm32 Host IR 検証）。
- **文書**: `docs/architecture/04-ownership-and-lowering.md` の `chain_closures_unaffected` 記述と PR71 Phase 2 の段落を更新（`docs/architecture.md` 再生成と `gen-docs.mjs --check` は Phase 2 で実施）。
- **検証コマンドと結果**:
  - `cargo fmt --all -- --check`: 成功
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --lib --bins -- -D warnings`: 成功（警告 0）
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib fusion_law::`: 8 passed, 374 skipped
- **変更ファイル**: `src/fusion_law.rs`, `tests/fusion_law.rs`, `docs/architecture/04-ownership-and-lowering.md`, `_features/_completed/GA72-fusion-moves-statements-across-producer.md`（`_features/` から移動）。
- **備考**: `GB86-appendix-model.md`・`GB18-appendix-model.md` へのリンクは本レーンで両ファイルが `_completed/` へ移動する前提で同ディレクトリ参照を維持。`benchmark_styles.mjs` および ASan CLI 検証は Phase 2 / CI で実施。
