# GA59: 32 バイトを超える `Copy` の値を引数に持つ相互再帰が、引数が新しい値のとき保証された末尾呼び出しにならず、深さ 1,000,000 でスタックを使い切る

| 項目 | 内容 |
| --- | --- |
| ID | GA59 |
| 分類 | 不具合（保証された末尾呼び出しの条件の漏れ。言語リファレンスが `-O0` を含むすべての最適化レベルで約束する定数スタックを満たさない） |
| 優先度 | P3（引数に 32 バイトを超える `Copy` の record・タプル・固定長配列を持つ相互再帰に限る。結果の値は正しく、深い再帰がスタックを使い切って終了する。`main` でも同じである） |
| 規模 | M |
| 依存 | [PW06](../../_perfs/_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 後続 | [PW11](../../_perfs/_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 関連 | [PM09](../../_perfs/_completed/PM09-stack-and-tail-calls.md)（保証された末尾呼び出し）, [PR20](../../_perfs/_completed/PR20-large-byvalue-readonly-pointer-promotion.md)（32 バイトを超える `Copy` の値を、読み取り専用のポインタで渡す）, [PR64](../../_perfs/_completed/PR64-in-place-owned-parameter-result-abi.md)（解放が要る値で同じ形を、呼び出し元から受け取った仮引数のメモリへ新しい値を書く方式で直した） |
| 親 | [PW11](../../_perfs/_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) |
| 状態 | done |
| 起票 | 2026-12-19（PR64 の実装と、その独立レビューの 2 回目で見つけた。`main` のコンパイラ `f74e03dd` と、Wave 6 を統合したコンパイラの両方で、最小のプログラムが同じ結果になることを確かめた。独立レビューは未実施） |
| 承認 | 不要（実装を言語リファレンスの約束に合わせる修正。観測できる結果は変えない。直さずに文書へ例外を書く場合は、承認が要る） |
| 影響 | 保証された末尾呼び出しの判定。`Copy` の集約値を相互再帰で受け渡す関数 |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`（`guaranteed_tail`、`guaranteed_call`、`promoted_safe`）, `src/llvm_facts.rs`, `tests/tail_recursion.rs`, `docs/language/06-numerics-recursion-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
record Flat { pad: [i64; 10], n: i64 }

def flat :: own i64 -> Flat = \n -> Flat { pad: FixedArray.init (\i -> i), n }

def rec flat_a :: i64 -> own Flat -> i64
def and flat_b :: i64 -> own Flat -> i64
fn rec flat_a n f = if n == 0 then f.n + f.pad[9] else flat_b (n - 1) ({ f with n = f.n + 1 })
and flat_b n f = if n == 0 then f.n else flat_a (n - 1) ({ f with n = f.n + 3 })

IO {
    do! IO.puts $"flat {flat_a 1000000 (flat 0)}"
}
```

- `Flat` は 88 バイトの `Copy` の record です。`tsuzuri run . -O0` と `-O3` は、どちらも `E2005`（`SIGABRT`、`stack overflow`）で終了します。`main` の `f74e03dd` と、Wave 6 を統合したコンパイラの結果は同じです。深さを 1,000 にすると `flat 2009` を出力するので、結果の計算は正しく、スタックだけが問題です。深さ 1,000,000 で正しく動けば、`flat 2000009` を出力します。
- `docs/language/06-numerics-recursion-abi.md` の「保証された末尾呼び出し」は、2 つの関数の引数の機械表現が同じで、呼び出し元のフレームを指し得る借用（`ref T`、`ref mut T`、借用を保持し得る関数値）がなければ、`-O0` を含むどの最適化レベルでも定数スタックと書いています。`own Flat` は借用ではないので、この条件を満たします。
- 原因は、`guaranteed_tail`（`src/llvm/emitter_expr.rs`）が、PR20 で読み取り専用のポインタに昇格した引数を、静的な定数か、この関数が呼び出し元から受け取った変更のない仮引数だけに限っていることです（同じ関数のコメント）。`{ f with n = f.n + 1 }` が作る新しい値は、この関数のフレームに置かれます。`musttail` はフレームを先になくすので、そのポインタは渡せず、通常の呼び出しになります。PR64 は、解放が要り 64 バイトを超える値について、呼び出し元から受け取った仮引数のメモリへ新しい値を書いて、そのポインタを渡す方式で同じ形を直しました。`Copy` の値には、その方式を使っていません。

## 進め方

1. 読み取り専用のポインタの仮引数に、PR64 の `guaranteed_call` と同じ方式（呼び出し元から受け取った仮引数のメモリへ新しい値を書き、そのポインタを `musttail` へ渡す）を使えるかを、`src/llvm/emitter_expr.rs` と `src/llvm_facts.rs` で調べる。仮引数に `readonly` が付いていると、その中へ書くと未定義の動作になるので、付けない関数の範囲（同じ再帰グループで、同じ型を同じ位置に受け取る関数）を決める。呼び出し先で `readonly` を失うことによる、最適化への影響を、IR の差で確かめる。
2. 使えるときは実装する。使えないときは、保証の対象外とする条件を、言語リファレンス（`docs/language/06-numerics-recursion-abi.md`）の条件の一覧に書く（この場合は承認が要る）。
3. 回帰テストを足す。上の再現プログラムを、深さ 1,000,000 で `-O0`・`-O3` の Native と、`--backend fast`、`--wasm-feature tail-call` の WebAssembly で実行し、`flat 2000009` を確かめる。型が違う位置や、同じ型でも別の位置に渡す呼び出しは、今までどおり通常の呼び出しになることを、IR の検査で確かめる。
4. `x86_64`・`aarch64` の Linux、`x86_64`・`aarch64` の Windows（MSVC）、`x86_64` の Windows（GNU）、`aarch64` の macOS の IR を出力し、`clang` が受理する（`musttail` の検証に通る）ことを確かめる。

## 受け入れ条件

- [x] 上の再現プログラムが、`-O0`・`-O3` の Native で、深さ 1,000,000 でもスタックを使い切らず、`flat 2000009` を出力する（文書に例外を書く場合は、この条件を外し、文書の記述を確かめる）。
- [x] 型が違う位置への受け渡しは、通常の呼び出しのままである（呼び出し元のフレームを指すポインタを `musttail` に渡さない）。
- [x] 保証された末尾呼び出しの対象でない関数の IR は、変わらない。
- [x] 6 つのターゲットの IR が、`clang` の検証に通る。

## 対象外

- 解放が要る値の相互再帰（PR64 が直した）。
- 32 バイト以下の `Copy` の値（PR20 の昇格の対象でなく、値で渡す）。

## 完了の記録（2026-12-21）

- 実装:
  - `src/llvm.rs` / `src/llvm_facts.rs`: `tail_groups` と同時に、`tail_reusable_byval`（`facts::tail_reusable_byval_params`）を決定的に計算した。同じ直接呼び出しグループ・同じ LLVM シグネチャ（全パラメータおよびリターン型）・同じ位置に同一の言語型を持つ適格関数（`capture_count == 0`、`!is_once`、非マルチバージョニング対象、`!carries_loans`、`escape::guaranteed_result`）が 2 つ以上あり、かつその組の末尾直接呼び出しの少なくとも 1 つが静的定数・未変更の昇格仮引数以外の実引数を渡す（不動点計算で転送経由にも伝播する）場合に限り、非特殊化（`@tz.fn.*`）の PR20 パラメータを `noalias noundef nonnull align A dereferenceable(S)`（`readonly nocapture` なし）に切り替え、`provenance`・`has_roots`・`memory` 要約から除外した（転送のみの相互再帰は PR25 の `!noalias` スコープと `readonly nocapture` を維持。`tail_calls == false` の既定 WebAssembly、自己再帰、非相互再帰、型不一致の組、特殊化ワーカー `@tz.specialized.*` も不変）。
  - `src/llvm/emitter_expr.rs` / `src/llvm.rs`: 5 つの直接コールサイトおよびクロージャ適用ワーカー（`worker` が `@tz.fn.*` の場合）が `tail_reusable_byval` パラメータへ渡す前に新しいアライメント付き書き込み可能スタック領域へスピルする経路（`eval_tail_reusable_byval_argument`）を追加し、`.rodata` の静的定数・生存中の呼び出し元ローカル・重複引数・クロージャ環境の破壊を防いだ。`guaranteed_tail` では対象位置の完全型一致（および非対象位置へ再利用可能パラメータを別名渡ししない検査）を追加し、`guaranteed_call` では全引数の評価と `drop_all()` の後に `%arg{index}` へ `store` してから `musttail call` を発行する（`!has_loop_prologue && !mutable` で同一仮引数をそのまま渡す場合はゼロコピー転送）。
  - `docs/architecture/05-llvm-wasm-and-abi.md`: 保証された末尾呼び出しの節に GA59 の挙動を追記した。`docs/language/06-numerics-recursion-abi.md` は既存の約束と一致するため変更不要。
- 検証:
  - `cargo fmt --all -- --check` / `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
  - `node scripts/slot.mjs -- cargo test --locked --test suite_codegen tail_recursion`: 28 passed（IR 検査・`noalias` 非 `readonly`・`memory(argmem: read)`／`memory(none)` 非付与・静的定数／生存ローカル／同一引数 2 回渡し／スワップ／転送／自己再帰混在／`mut` パラメータ／非末尾再帰／部分適用・非一致／3 関数 SCC／非対称別名防止・深さ 1,000,000 実行・既定 WebAssembly の `readonly` 維持・6 ターゲット `clang` 検証を含む）。
  - `node scripts/slot.mjs -- cargo test --locked --lib llvm::facts`: 13 passed。
  - CLI 再現（`target/debug/tsuzuri`、深さ 1,000,000）: Native `-O0`・`-O3`・`--backend fast` すべて `flat 2000009`、WebAssembly `--target wasm32 --wasm-feature tail-call`（`-O0`・`-O3`、Node v24.24.0 実行）ともに終了コード 0・`flat 2000009`。
  - 6 ターゲット `clang` 検証（`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、`x86_64-pc-windows-msvc`、`aarch64-pc-windows-msvc`、`x86_64-pc-windows-gnu`、`aarch64-apple-darwin`）: すべて通過。
