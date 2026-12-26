# GB47: `Iterator` を実装したレコードが 43 個あるか、`dyn` 型を使うプログラムに数百のインスタンスがあると、重なり得ないインスタンスまで重複検査の上限に数えられ、`E1017` で拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GB47 |
| 分類 | 不具合（正しいプログラムの拒否。インスタンスの重複検査の数え方の誤り） |
| 優先度 | P2（`Iter`・`Map`・`Set` を使うプログラムでは、自作のイテレーターが 17 個で拒否される。診断は `std/Vec.tz` を指すので、利用者は原因を見つけられない。上限に届かない大きさでは起きない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 関連 | D08・C19・A14・NC19・PB08 |
| 親 | [PW19](../../_perfs/_completed/PW19-wave19-p2-syntax-patterns-computations-types-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルと照合するプログラムの列挙で B を見つけ、別の担当が最初から再現した。A は、その担当が B を確かめる途中で見つけ、起草のときに再現し直した。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。修正は試していない） |
| 承認 | 不要（仕様に書かれた数え方に合わせる修正で、上限の 1024 は変えない） |
| 影響 | 利用者のインスタンスが多いプログラム。型検査の誤りなので、最適化レベルとターゲットによらない |
| 主な影響ファイル | `src/polymorph.rs`（`head_constructor` の隣に足す関数）, `src/polymorph/classes.rs`（`register_iterator_instance`、`Classes::instances`）, `tests/json.rs`, `docs/architecture/03-frontend-and-types.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラムは、次の Python のスクリプトで作ります。

```python
import os

MAIN = "def main :: unit -> i32 = \\() ->\n"

def write(name, main, tags=None):
    os.makedirs(name, exist_ok=True)
    open(f"{name}/Main.tz", "w").write(main)
    if tags:
        open(f"{name}/Tags.tt", "w").write(tags)

# A: n 個のレコードが、それぞれ Iterator を実装する
def iterators(name, n, std=""):
    text = "".join(f"record C{i} {{ n: i64 }}\ninstance Iterator<C{i}, i64> {{ fn next _c = None }}\n" for i in range(n))
    write(name, text + MAIN + std + "    for _x in (C0 { n: 3 }) do ()\n    0\n")

# B: n 個のレコードが deriving Display を持ち、dyn 型が 4 種類ある
def dyns(name, n):
    text = "".join(f"record P{i} {{ v: i64 }} deriving (Display)\n" for i in range(n))
    for k, ty in enumerate(["Display", "(Display, Send)", "(Display, Copy)", "(Display, Copy, Send)"]):
        text += f"def show{k} :: ref (dyn {ty}) -> string = \\x -> Display.display x\n"
    write(name, text + MAIN + "    let p: dyn Display = Dyn.of (P0 { v: 22 })\n    do! IO.puts (show0 (ref p))\n    0\n")

# B: n 個のレコード R と、それぞれを包む型の両方にインスタンスがある
def heads(name, n, wrapped):
    text = "".join(f"record R{i} {{ v: i64 }}\ninstance Tags.Tag<R{i}> {{ fn tag _x = {i} }}\n"
                   f"instance Tags.Tag<{wrapped.replace('T', f'R{i}')}> {{ fn tag _x = {i} }}\n" for i in range(n))
    write(name, text + MAIN + "    do! IO.puts (Tags.Tag.tag (ref (R1 { v: 1 })))\n    0\n",
          "class Tag<'a> { def tag :: ref 'a -> i64 }\n")

# B: 型構築子のクラスに、n 個のレコードのインスタンスがある
def kinds(name, n):
    text = "".join(f"record H{i}<'a> {{ v: 'a }}\ninstance Tags.Kind<H{i}> {{ fn tag _x = {i} }}\n" for i in range(n))
    write(name, text + MAIN + "    do! IO.puts (Tags.Kind.tag (ref (H1 { v: 1i64 })))\n    0\n",
          "class Kind<'f: * -> *> { def tag :: ref 'f<i64> -> i64 }\n")

USE = ("    let m: Map<i64, i64> = Map.empty()\n    let s: Set<i64> = Set.empty()\n"
       "    do! IO.puts (Map.len (ref m) + Set.len (ref s) + (Iter.range 0 4 |> Iter.fold (\\a x -> a + x) 0))\n")
for n in (42, 43):
    iterators(f"iter-{n}", n)
for n in (16, 17):
    iterators(f"iter-std-{n}", n, USE)
for n in (250, 251):
    dyns(f"dyn-{n}", n)
for n in (26, 27):
    heads(f"rc-{n}", n, "Rc<T>")
for n in (45, 46):
    kinds(f"kind-{n}", n)
for name, wrapped in (("arc", "Arc<T>"), ("function", "(T -> i64)"), ("fixed", "[T; 3]"), ("ref", "ref T"), ("maybe", "Maybe<T>")):
    heads(f"{name}-27", 27, wrapped)
```

- 期待する結果と根拠: どのプログラムも受理されるはずです。`docs/language/01-overview-and-declarations.md` の「多相関数と型クラス」は「最外の型構築子が異なるインスタンスヘッドの組（例: `Encode<i64>` と `Encode<['a]>`、別々のレコード）は単一化せずに重複なしと判定できるため、この 1024 組には数えません。」、`docs/architecture/03-frontend-and-types.md` は「別々の record に導出したインスタンスが何百あっても予算を消費しません。」と書いています。

### A. `Iterator` のインスタンスは、すべての組が数えられる

- 実際の結果: `iter-42` と `iter-std-16` は受理され、1 つ多い `iter-43` と `iter-std-17` は拒否されます。`iter-43` は `-O0`・`-O3`・`--backend fast` でも同じです。

```text
$ tsuzuri run iter-43/Main.tz
std/Vec.tz:18:10: error[E1017]: instance overlap checking exceeds 1024 pairs
```

- 原因（行番号は HEAD `53d32133` のもの）: `register_iterator_instance`（`src/polymorph/classes.rs` の 2600〜2608 行）は、`self.iterator_instances` の全部と新しいインスタンスを比べ、1 組ごとに `overlap_pairs` を 1 増やします。ほかのクラスの検査（1772〜1795 行）と違い、`head_constructor` で候補を絞りません。いつも読み込まれる標準ライブラリのイテレーターは 3 個（`HashMap`・`HashSet`・`Vec`）なので、組の数は `iter-42` で 45 × 44 / 2 = 990、`iter-43` で 46 × 45 / 2 = 1035 になります。`Iter` などを使うと標準ライブラリの個数が増え、上限に早く届きます。

### B. `dyn`・`Rc`・関数・型構築子などのヘッドは、クラスのすべてのインスタンスと組にして数えられる

- 実際の結果: 上限の直前の `dyn-250`・`rc-26`・`kind-45` と、対照の `maybe-27` は受理されます。

| プログラム | 結果 |
| --- | --- |
| `dyn-251` | `std/Vec.tz:18:10` の `E1017` |
| `rc-27`・`arc-27`・`function-27`・`fixed-27`・`ref-27` | `Main.tz` の最後のインスタンス（`Tags.Tag<R26>` とそれを包む型）と、`std/HashSet.tz:241:10` などの `E1017` |
| `kind-46` | `Main.tz` の最後のインスタンス（`Tags.Kind<H45>`）と、`std/HashSet.tz:241:10` などの `E1017` |

- 原因: `head_constructor`（`src/polymorph.rs` の 1400〜1423 行）は、最後の `_ => return None`（1421 行）で、`Type::Dyn`・`Shared`（`Rc`・`Arc` と弱参照）・`Function`・`FixedArray`・`Simd`・`Handle`・`Reference` と、型構築子のクラスのヘッド `Partial` に `None` を返します。`None` は「どのヘッドとも単一化し得る」の意味なので、`Classes::instances`（`src/polymorph/classes.rs` の 1772〜1795 行）は、そのインスタンスをクラスのすべてのインスタンスと比べて数えます。`dyn` 型のインスタンスは、クラスと `dyn` 型の組ごとに 1 個、最初に作られます（1610 行）。そのため、レコードのインスタンス 1 個が、`dyn` 型の数だけ数えられます。`Inference::unify`（`src/polymorph.rs` の 685 行から）は、これらの型を、同じ種類の型か型変数としか単一化しません。`Partial` どうしは、同じ型構築子のときだけ単一化します（698〜706 行）。

上限の計数は、プログラムのすべてのクラスで 1 つです（1626 行）。A と B が使った分は、ほかのクラスの分から減ります。

- 見つけ方: スーパークラスの関係と `dyn` 型の組み合わせを列挙したプログラムの一部が、Lean 4 のモデルでは受理なのに `E1017` で拒否されました。原因はソースの数え方だけで説明できるので、付録はありません。

## 進め方

1. `src/polymorph.rs` に、重複検査だけで使う鍵の関数 `overlap_head`（新規）を足します。`head_constructor` が鍵を返す型には、その鍵を返します。残りの型は次のとおりです。
   - `Dyn`・`Function`・`FixedArray`・`Handle` は、種類ごとに 1 つの鍵にします。`Shared` は `SharedKind`、`Reference` は排他かどうか、`Simd` は `SimdType` の 3 つのフィールドを鍵に含めます。`Partial` は、中の型構築子（レコードと共用体は ID も）を鍵にし、値の型の `Record`・`Union` などとは別の番号を使います。
   - `None` に残すのは `Variable`・`Infer`・`Application`・`Error` と、値の型にならない `Length`・`ArrayView` です。`_ =>` を使わずに全部の種類を書き、型を足したときにコンパイルエラーで気付けるようにします。
   - 鍵を種類より細かくする必要はありません。粗い鍵で起きるのは、余分な比較と計数だけです。反対に、単一化し得る 2 つの型へ別の鍵を付けると、重複（`E1016`）を見逃します。
   - `head_constructor` 自体には鍵を足しません。この関数は、演算子の拡張インスタンスの検索（`candidate_indices_for_operator`、3473 行から）と、リテラルの型の推論（`head_in_oei_lr`・`head_in_oei_lro`、3423〜3439 行）でも使われ、`None` の型の扱いが変わると、選ばれるインスタンスや推論される型が変わる可能性があるからです。
2. B: `Classes::instances` の表 `heads`（1630〜1636 行で作り、1772 行からの検査で引き、最後に登録する表）の鍵を `overlap_head` に変えます。同じ変数 `key` から作る `lookup`（1950 行）には、今までどおり `head_constructor` の鍵を使います。
3. A: `Classes` に、`Iterator` のインスタンスの番号を `overlap_head(&self_ty)` で引く表 `iterator_heads: BTreeMap<Option<HeadKey>, Vec<usize>>` を足します。`register_iterator_instance` は、`Some(key)` なら `key` と `None` の下のものだけ、`None` なら全部と比べて数えます。複合代入のクラスの検査（2923〜2938 行）と同じ考え方です。引数の `heads` は、鍵が `Self` と要素の型の組（タプル）なので使えません（2746〜2747 行）。
4. `docs/architecture/03-frontend-and-types.md` の「インスタンスの重複判定」の段落を、重複検査の鍵と、インスタンスを探す索引の鍵に分けて書き直し、`Iterator` も同じ数え方であることを足して、`node scripts/gen-docs.mjs` を実行します。言語仕様は変えません。
5. `tests/json.rs` の `overlap_budget_counts_only_unifiable_heads` に、`iter-43`・`dyn-251`・`kind-46` と `heads` の 5 つの形を足します。`Tags.Tag<Rc<'a>>` と `Tags.Tag<Rc<i64>>`、同じレコードの 2 つの `Iterator` が `E1016` のままであることも確かめます。

## 受け入れ条件

- [x] スクリプトが作るすべてのプログラムを、`tsuzuri check` が受理する。`iter-43` と `dyn-251` は `tsuzuri run` で実行でき、`dyn-251` は `P0 { v: 22 }` と出力する。
- [x] `iterators("iter-300", 300)`・`dyns("dyn-1000", 1000)`・`kinds("kind-200", 200)`（今はどれも `E1017`）を、`tsuzuri check` が受理する。
- [x] 今と同じように、`Tags.Tag<Rc<'a>>` と `Tags.Tag<Rc<i64>>`、`Tags.Tag<'a>` と `Tags.Tag<(i64 -> i64)>`、同じレコードの 2 つの `Iterator` は、どれも `E1016` になる。
- [x] `tests/json.rs` の今のテストのとおり、同じ構築子の 47 個のヘッド（`Box<S0>`〜`Box<S46>`）は `E1017` になる。
- [x] `cargo nextest run --locked --test suite_stdlib json::` と `cargo nextest run --locked --test suite_types operator_extension:: dyn_dispatch:: higher_kinds::` が通る。

## 対象外

- 上限の 1024 を変えること。
- 同じ構築子のヘッド（`Rc<R0>` と `Rc<R1>` など）を引数の型まで見て分けること。仕様は、最外の型構築子が異なる組だけを除くと書いている。
- 演算子の拡張インスタンスと複合代入のクラスの検査（`check_operator_table_overlap`、`register_assign_instance`）。すでに鍵で候補を絞っている。`Rc` や SIMD のヘッドは絞られないが、上の形では使われない。

## 実装と検証（2026-12-26）

- 実装:
  - `src/polymorph.rs`: 重複検査専用の鍵関数 `overlap_head` を追加し、`head_constructor` が返す鍵に加えて `Dyn`・`Function`・`FixedArray`・`Handle`・`Shared`（`SharedKind` 別）・`Reference`（可変性別）・`Simd`（`width`・`bits`・`kind` 別）・`Partial`（値の型の構築子とは別番号）に鍵を割り当てた（`Variable`・`Infer`・`Application`・`Error`・`Length`・`ArrayView` のみ `None`）。`Classes` に `iterator_heads: BTreeMap<Option<HeadKey>, Vec<usize>>` を追加した。
  - `src/polymorph/classes.rs`: `Classes::instances` の `heads` を `overlap_head` で索引し、`lookup` は従来どおり `head_constructor` を使うよう分離した。`register_iterator_instance` では `self_ty` の `overlap_head` で引く `iterator_heads` により重複検査の候補を絞るようにした。
  - `tests/json.rs`: `overlap_budget_counts_only_unifiable_heads` に `Iterator`（300 個と標準ライブラリ併用 17 個）、`dyn`（1000 個）、`Rc`・`Arc`・関数・固定長配列・`ref`・`Maybe` の各 27 組、高階種 `Kind`（200 個）、および `Rc<'a>`/`Rc<i64>`・`'a`/`(i64 -> i64)`・同一レコードの `Iterator` が `E1016` のままである検証を追加した。
  - `docs/architecture/03-frontend-and-types.md`: 重複検査の鍵（`overlap_head`）とインスタンス探索索引の鍵（`head_constructor`）、および `iterator_heads` の記述を更新した（集約ファイル `docs/architecture.md` の再生成はバッチ統合時に実施）。
- 検証:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 通過（警告 0 件）
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_stdlib -E 'test(json::)'`: `23 passed, 376 skipped`
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_types -E 'test(operator_extension::) | test(dyn_dispatch::) | test(higher_kinds::)'`: `41 passed, 599 skipped`
  - 再現スクリプトの全 18 ケース（`iter-42/43/300`、`iter-std-16/17`、`dyn-250/251/1000`、`rc-26/27`、`kind-45/46/200`、`arc/function/fixed/ref/maybe-27`）を `target/debug/tsuzuri check` で確認（すべて終了コード 0）、`iter-43`（終了コード 0、出力空）と `dyn-251`（終了コード 0、出力 `P0 { v: 22 }`）を `tsuzuri run` で確認済み。
- `tsuzuri-docs` 同期対象: なし（上限 1024 や言語仕様は不変）。
- 変更ファイル: `src/polymorph.rs`, `src/polymorph/classes.rs`, `tests/json.rs`, `docs/architecture/03-frontend-and-types.md`, `_features/_completed/GB47-instance-overlap-budget-counts-disjoint-heads.md`。
