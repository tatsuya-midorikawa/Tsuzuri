# GC32: `[ubyte; 1000]` のような値を関数値に渡すと、WebAssembly の build は成功するのに、引数が 1,000 個を超える関数ができて、モジュールをロードできない

| 項目 | 内容 |
| --- | --- |
| ID | GC32 |
| 分類 | 不具合（ロードできないモジュールの生成。WebAssembly の関数の引数の上限） |
| 優先度 | P2（1 KB の固定長配列を、関数値か `dyn` のメソッドに渡すだけで起きる。build は警告なしに成功する。ただし、ロードの時点で必ず失敗するので、誤った値は返さない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | A45・A02・A14・PM02・PM09・PR20・PR57・PB54 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（渡す値の大きさを変えたプログラムを native と WebAssembly で実行して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Node.js 26.15.1。「進め方」1 の規則は、コンパイラーが出した LLVM IR の複製に当てて試した。コンパイラーのソースは変えておらず、リポジトリのテストも実行していない） |
| 承認 | 不要（仕様が受理すると決めているプログラムを、動くモジュールにする修正。言語の意味も公開の ABI も変わらない） |
| 影響 | wasm32 と wasm64 の `build` と `test`。wasm32 の `build -O0` だけは、`--backend llvm` を付けなければ正しく動く。native は影響を受けない |
| 主な影響ファイル | `src/llvm_wide_params.rs`（新規）, `src/llvm.rs`（`emit_program_tracked_with_reachability_stats`・`emit_program_sections_direct`）, `tests/fixed_arrays.rs`, `tests/features.mjs`, `tests/fixtures/dyn_dispatch/Main.tz`, `tests/fixtures/dyn_dispatch/Shapes.tt`, `tests/stack.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
def first :: [ubyte; 1000] -> i64 = \bytes -> bytes[0] as i64
def last :: [ubyte; 1000] -> i64 = \bytes -> bytes[999] as i64

export def pick :: i64 -> i64 = \n ->
    let bytes: [ubyte; 1000] = FixedArray.init (\i -> (i % 200) as ubyte)
    let read = if n > 5 then last else first
    read bytes

test "pick" = assert (pick 7 == 199 && pick 3 == 0)
```

- 実際の結果: native の `tsuzuri test Main.tz` は通ります。`tsuzuri test Main.tz --target wasm32` は、テストを始める前に失敗します（スタックトレースは省略）。

```text
not ok 1 - Main pick
  failure: trapped or exited with code 1
  CompileError: WebAssembly.Module(): param count of 1002 exceeds internal limit of 1000 @+13
```

| ビルド | 終了コード | Node.js 26.15.1 でロードした結果 |
| --- | --- | --- |
| wasm32 の `-O0`（`-O0 --backend fast` と同じファイル） | 0 | `tz_pick(7)` は 199、`tz_pick(3)` は 0 |
| wasm32 の `-O3`（既定）・`-O2`・`-O1`・`-Os`・`-Oz`・`-O0 --backend llvm` | 0 | 上と同じ `CompileError` |
| wasm64 の `-O0`〜`-O3` | 0 | 上と同じ `CompileError` |

- 期待する結果と根拠: どのビルドでも 199 と 0 を返します。`docs/language/05-control-and-expressions.md` の「固定長配列 `[T; N]`」は、型の大きさの上限を「65,536（`MAX_FIXED_ARRAY_LENGTH`）を超える要素数または値レイアウト上限（`MAX_VALUE_BYTES` = 64 KiB）を超える型は `E1010` です。」と決めていて、WebAssembly だけの小さい上限は書いていません。
- 原因（行番号は HEAD `53d32133` のもの）:
  - LLVM は、WebAssembly の関数の集約型の引数を、スカラー 1 個につき 1 個の引数に分けます。V8 は、引数が 1,000 個を超える関数を含むモジュールを拒否します（ほかのエンジンでは確かめていません）。
  - 名前で呼ぶ関数は、32 バイトを超える `Copy` の値をポインターで受け取ります（`src/llvm_facts.rs` の `promoted_byval_param`、43〜63 行）。関数値を通す呼び出しは、値の大きさを見ずに、値のまま渡します。呼ぶ側は `src/llvm/emitter_expr.rs` の `apply_value`（5603〜5620 行）、受ける側は `src/llvm.rs` の `closure_wrappers`（6878〜6884 行と 7016〜7031 行）です。上のプログラムの LLVM IR は次のとおりです。

```llvm
define internal fastcc i64 @tz.fn.Main.first(ptr readonly nocapture noundef nonnull align 1 dereferenceable(1000) %arg0)
define internal i64 @tz.apply.Main.first.0([1000 x i8] %argument, ptr %env, i1 %borrow)
```

  - 引数の個数は、値のスカラーの数に、環境のポインターと `%borrow` の 2 個を足した数です。結果が集約型なら、結果を書く場所のポインターの 1 個も足します。上のプログラムは、`[ubyte; 998]` なら動き、`[ubyte; 999]` なら失敗します。
- 同じ原因のほかの形（wasm32 の、`-O3` と `-O0 --backend llvm` のモジュールの引数の数。native では、どれも正しい値を返します）:

| 値を渡す所 | 形 | 値のまま受け取る関数 | `-O3` | `-O0` |
| --- | --- | --- | --- | --- |
| レコードのフィールドの関数値 | `record Codec { read: [ubyte; 1000] -> i64 }` の `codec.read bytes` | `@tz.apply.*` | 1,002 | 1,002 |
| `dyn` のメソッド | クラスのメソッド `def step :: ref 'a -> own [ubyte; 1000] -> i64` を、`[dyn Step]` の要素で呼ぶ | `@"tz.dyn.slot.*"` | 1,001 | 1,001 |
| 名前で呼ぶ関数に、借用を持つレコード | `record View { bytes: [ubyte; 1000], source: ref [i64] }` と `def at :: own View -> i64 -> i64` | `@tz.fn.*` | 1,002 | 1,003 |
| 名前で呼ぶ関数に、512 バイト以下のユニオンを 2 つ | `def both :: own Maybe<[ubyte; 500]> -> own Maybe<[ubyte; 500]> -> i64 -> i64` | `@tz.fn.*` | 1,002 | 1,003 |
| 要素を受け取る組み込み | `Vec<[ubyte; 1000]>` への `Vec.push` | `@tz.builtin.*` | 動く | 1,001 |

  名前で呼ぶ 2 つの関数には、大きくてインライン化されない関数の代わりに、`@inline(never)` を付けました。この 2 つが値のまま渡るのは、`src/llvm_facts.rs` の `promoted_param`（119〜126 行）が、借用を持つ型（57 行と 85 行）と、解放の要らない 512 バイト以下のユニオン（14 行の `PROMOTED_OWNED_THRESHOLD`）に `None` を返すためです。
- 見つけ方: 値の大きさを変えて実行し、引数の数を数えました。モデルは使っていないので、付録はありません。A02 の完了記録にも、4,095 フィールドの値が `-O0` の WebAssembly で同じ上限を超えるという記述があります（仕様には書かれていません）。

## 進め方

1. WebAssembly の LLVM IR のテキストを走査するパスを、`src/llvm_wide_params.rs`（新規）に作ります。規則は「WebAssembly の引数が 1,000 個を超える関数型では、スカラーが 16 個を超える集約型の引数を、値ではなくポインターで渡す」です（16 個は、`--backend fast` の `FLATTEN_LEAVES` と同じ値）。
   - 引数の個数は、LLVM の型だけから数えます。引数のスカラーの合計（`i128` は 2 個）に、結果のスカラーが 2 個以上なら 1 を足した数です。
   - 受ける側（`define`）は、`T %x` を `ptr %x.at` に変え、`entry:` の直後で `%x` に読み出します。呼ぶ側（`call`）は、呼び出し元の関数の先頭に作った `alloca` に値を置き、そのアドレスを渡します。受ける側は最初に読み出すだけなので、同じ型の値は、別の呼び出しと同じ `alloca` を使い回せます。使い回さないと、呼び出しの数だけフレームが大きくなります。
   - 4,096 バイトを超える値は、集約型の `load` と `store` ではなく `llvm.memcpy` で写します（A45 の `rewrite_large_aggregates` と同じ大きさ。`src/llvm_return_slot.rs`）。受ける側では、`%x` を使うのが `store T %x, ptr %slot` の 1 か所だけのときに、`%x.at` から `%slot` へ写します。呼ぶ側では、呼び出しの直前に並ぶ `load` の値だけを渡すときに、`load` の元のアドレスから写します。`load` と `store` のままにすると、`[ubyte; 20000]` は `-O3` のコンパイルが 55 秒で終わらず、`[ubyte; 50000]` は `-O0 --backend llvm` のモジュールを V8 が `local count too large` で拒否します。
   - 定義、`declare`、直接の呼び出し、間接呼び出し、別の codegen unit のどれも、同じ関数型から同じ結果になります。片側だけが変わると、間接呼び出しが実行時に `function signature mismatch` で失敗します。`--backend fast` の `plan`（`crates/tsuzuri-fast-backend/src/wasm/abi.rs` の 111 行から）も、LLVM の型だけで決めています。
   - `--wasm-feature tail-call` の `musttail` の呼び出しでは、自分のフレームの `alloca` を渡せません。代わりに、自分が受け取ったポインターの先へ値を書いて、それを渡します。`guaranteed_tail` は、両方の関数の引数の型が同じときだけ `musttail` にするので、必ず書けます。
2. パスは、`src/llvm.rs` の `emit_program_tracked_with_reachability_stats` の、`wasm` のときの後処理（3182 行）で呼びます。テキストを作らずに codegen unit に分ける `emit_program_sections_direct` は、対象の関数型があれば `Ok(None)` を返して、テキストを直す経路に戻します（5734 行の `has_wide_vectors` と同じ）。
3. 回帰テストを足します。
   - 再現プログラムと、「同じ原因のほかの形」の 5 つが、native と同じ値を返すこと。`dyn` のメソッドは、`tests/fixtures/dyn_dispatch` と `tests/features.mjs` の `dyn_dispatch` に足します。ほかは `tests/fixed_arrays.rs` に、`run_tests` を `Target::Wasm32` と `Target::Wasm64` の `-O0` と `-O3` で呼ぶテストとして足します。
   - `Maybe<[ubyte; 500]>` を 2 つ受け取る相互再帰が、`--wasm-feature tail-call` で 1,000,000 回まで進むこと（`tests/stack.mjs`）。
   - パスの単体テストとして、引数が 1,000 個の関数型は変わらず、1,001 個なら変わること。
4. `docs/architecture/05-llvm-wasm-and-abi.md` の「WASM」に規則を足し、`node scripts/gen-docs.mjs` を実行します。

この規則を LLVM IR の複製に当てると、再現プログラムと「ほかの形」の 5 つは、wasm32 と wasm64 の `-O0` と `-O3` で正しい値を返しました。`[ubyte; 999]` と `[ubyte; 4000]` の値、結果が集約型の関数値、上の相互再帰も、wasm32 の `-O0` と `-O3` で正しい値でした。`llvm.memcpy` で写すと、`[ubyte; 20000]` と `[ubyte; 50000]` の再現プログラムも、`-O0` と `-O3` の両方が 1 秒以内にコンパイルされ、正しい値を返しました。`[ubyte; 998]` と、リポジトリの fixture の `dyn_dispatch`・`vec`・`fixed_arrays`・`unions` の IR は変わりません。

`promoted_param` と同じように、一定の大きさを超える値をいつでもポインターで渡す案は採りません。今動いているモジュールが遅くなるためです。同じ実験で `[i64; 64]` をポインターで渡すと、関数値の呼び出し 1 回が約 7.5 ns から約 23 ns になりました（wasm32 の `-O3`。呼び出しのたびに値を複写するため）。

## 受け入れ条件

- [ ] `tsuzuri test Main.tz --target wasm32` と `--target wasm64` が、`-O0` と `-O3` で通る。
- [ ] 「現状」のビルドの表の全部で、`tz_pick(7)` が 199、`tz_pick(3)` が 0 を返す。
- [ ] 「同じ原因のほかの形」の 5 つが、wasm32 と wasm64 の `-O0 --backend llvm` と `-O3` で、native と同じ値を返す。
- [ ] 「現状」のプログラムの 1000 を 20000 と 50000 に変えたもの（`bytes[999]` は最後の要素にする）が、wasm32 の `-O0 --backend llvm` と `-O3` でビルドでき、native と同じ値を返す。
- [ ] 引数が 1,000 個以下の関数だけのモジュールは変わらない: `tests/fixtures` の `dyn_dispatch`・`vec`・`fixed_arrays` と、`[ubyte; 998]` に変えた「現状」のプログラムの `--emit llvm --target wasm32` の出力が、HEAD と同じである。native の出力も HEAD と同じである。
- [ ] `cargo nextest run --locked --test suite_codegen --test suite_stdlib`、`node tests/features.mjs target/debug/tsuzuri fixed_arrays dyn_dispatch unions`（`TSUZURI_TEST_WASM_TARGET=wasm64` でも）、`node tests/stack.mjs target/release/tsuzuri` が通る。

## 対象外

- native で、大きい値の引数のためにコンパイルが遅い問題（PB54）。
- スカラーが 16 個以下の引数だけで、合計が 1,000 個を超える関数。
