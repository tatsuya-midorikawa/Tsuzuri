# GC45: 高速バックエンドの wasm32 が、大きい aggregate の phi に `select` の結果を渡す LLVM IR を、誤った値を返すコードに翻訳する

| 項目 | 内容 |
| --- | --- |
| ID | GC45 |
| 分類 | 不具合（高速バックエンドの wasm32。phi の同時代入の誤り） |
| 優先度 | P3（今の emitter はこの形の LLVM IR を出さないので、Tsuzuri のプログラムでは起きない。emitter が利用者の大きい型の `if` を `select` にするようになると、エラーなしで誤った値になる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 関連 | PB05・PB37・PB42 |
| 親 | [PW15](../_perfs/PW15-wave15-minor-defects-and-documentation-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正と 2 のケースは、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書に書かれた規則に実装を合わせる修正で、今のプログラムの object は変わらない） |
| 影響 | `wasm32` の高速バックエンド（`--backend fast` と、`--backend` を付けない `-O0` で自動で選ばれるとき）。native の高速バックエンドと Clang は正しい |
| 主な影響ファイル | `crates/tsuzuri-fast-backend/src/wasm/lower.rs`（`edge`）, `tests/fast_backend_ops.rs`（`value_cases`） |
| 再現 | 「現状」を参照 |

## 現状

- 再現（`select.ll`。Tsuzuri のプログラムからは出ない形なので、LLVM IR で示す）: ループを 1 回まわる間に、`%x` は 9 になり、`%y` は `%c` が真なら前の `%x`、偽なら前の `%y` になります。

```llvm
define i64 @f(i64 %a, i64 %b) {
entry:
  %x0 = insertvalue [17 x i64] zeroinitializer, i64 %a, 0
  %y0 = insertvalue [17 x i64] zeroinitializer, i64 %b, 0
  %nine = insertvalue [17 x i64] zeroinitializer, i64 9, 0
  %c = icmp slt i64 %a, %b
  br label %head
head:
  %i = phi i64 [ 0, %entry ], [ %next, %head ]
  %x = phi [17 x i64] [ %x0, %entry ], [ %nine, %head ]
  %y = phi [17 x i64] [ %y0, %entry ], [ %s, %head ]
  %s = select i1 %c, [17 x i64] %x, [17 x i64] %y
  %next = add i64 %i, 1
  %more = icmp slt i64 %next, 2
  br i1 %more, label %head, label %done
done:
  %r = extractvalue [17 x i64] %y, 0
  ret i64 %r
}
```

`run.mjs`:

```js
import { readFileSync } from "node:fs";
const { instance } = await WebAssembly.instantiate(readFileSync(process.argv[2]), {});
console.log(instance.exports.f(1n, 5n), instance.exports.f(5n, 1n));
```

```text
$ cargo build --bin tz-fast-cc
$ target/debug/tz-fast-cc select.ll -o select.o --target wasm32
$ wasm-ld --no-entry --export-all select.o -o select.wasm
$ node run.mjs select.wasm
9n 1n
```

- 実際の結果: `f(1, 5)` は、前の `%x` の 1 ではなく、新しい `%x` の 9 になります。

| 経路 | `f(1, 5)` | `f(5, 1)` |
| --- | --- | --- |
| Clang（native と wasm32 の `-O0`・`-O2`）、高速バックエンドの native | 1 | 1 |
| 高速バックエンドの wasm32 | 9 | 1 |

`[16 x i64]` に変えると、高速バックエンドの wasm32 でも `1n 1n` です。16 個以下のスカラーの aggregate は、メモリではなく local に置かれるからです。`%y` が `%s` ではなく `%x` を直接受け取る形も、正しい値（`1n 5n`）になります。

- 期待する結果と根拠: どちらも 1 です。`docs/architecture/02-build-cache-and-platform.md` の「高速デバッグバックエンド（PB05）」の wasm32 の項は、「phi は辺で一斉に代入します（大きい aggregate の phi は先にコピーします）」と書いています。同じ節の読み取りの項には、「知らない命令・intrinsic・属性・型は `E2002`（構成要素と関数の名前つき）で、別の意味のコードにはしません」とあります。

- 原因（行番号は HEAD `53d32133` のもの）:
  - 17 個以上のスカラーの aggregate の値は、frame の slot のアドレスです。`crates/tsuzuri-fast-backend/src/wasm/ops.rs` の `select`（876〜884 行）は、2 つのアドレスのどちらかを wasm の `select` で選び、新しい local に置いて返します。値はコピーしないので、この local は phi の slot そのものを指すことがあります。
  - `crates/tsuzuri-fast-backend/src/wasm/lower.rs` の `edge`（1156 行）は、大きい phi の値を、ふだんは 1 つずつ直接コピーします。先に全部を一時領域へコピーするのは、`overlapping`（1208〜1210 行）が真のときだけです。この判定は「取得元の `Atom` が、ほかの phi の slot と等しいか」しか見ないので、`Atom::Local` に入ったアドレスを見落とします。
  - 上の例では、`%x` の slot に `%nine` をコピーした後で、`%s`（中身は `%x` の slot のアドレス）から `%y` の slot にコピーします。
  - native の `edge_args`（`crates/tsuzuri-fast-backend/src/lower.rs` の 728 行）は、大きい phi が 2 つ以上あれば必ず一時領域を通すので、正しく動きます。
- 今のプログラムで起きない理由: phi の slot を指す local を作るのは `select` だけです（`load`・`extractvalue`・`insertvalue`・呼び出しは、結果を新しい slot に置きます）。emitter が aggregate の `select` を書くのは、`src/llvm_sync.rs` の 210 行、`src/llvm_abi.rs` の 2622 行、`src/llvm_anchor.rs` の 292〜298 行、`src/llvm/emitter_expr.rs` の 10335 行だけで、どれもスカラー 1〜2 個の型です。`tests/fixtures`・`benchmarks`・`examples` から作った 543 個の module の `select` 130,902 個にも、大きい aggregate はありませんでした。
- 見つけ方: native と wasm32 のコピーの規則を Lean 4 に写し、native の規則は phi の数によらず正しいことを証明し、wasm32 の規則の誤りを phi 3 つまで列挙しました。同じ形の LLVM IR を実際に翻訳して実行すると、大きい phi 2 つの組の 81 通りのうち 20 通り、3 つの組の 512 通りのうち 120 通りで、Clang と違う値になります。原因は 1 つの条件式なので、モデルの付録はありません。

## 進め方

1. `edge` の `overlapping` を、次の規則に変えます。大きい phi が 2 つ以上あり、取得元のどれかが、ほかの phi の slot か、local に入ったアドレスなら、全部を先に一時領域へコピーします。

   ```rust
   let overlapping = large.len() > 1
       && large.iter().any(|(slot, source, ..)| {
           source != slot && (matches!(source, Atom::Local(_)) || slots.contains(source))
       });
   ```

   `select` がどちらを選ぶかは実行時に決まるので、翻訳のときは、local のアドレスを phi の slot とみなします。メモリで渡された引数も `Atom::Local` なので、引数を大きい phi の最初の値にする関数では、入口の辺のコピーが 1 回増えます。結果は変わりません。大きい phi が 1 つだけなら、取得元と slot が重なっても `memory.copy` が正しくコピーするので、一時領域は要りません。

   ほかの案は採りません。`select` の結果を毎回 slot にコピーする案は、phi に渡さない `select` にもコピーが増えます。native と同じく常に一時領域を通す案は、`select` を使わない関数でも、大きい phi が 2 つ以上あればコピーと frame が増えます。

2. 回帰テストとして、`tests/fast_backend_ops.rs` の `value_cases` の「select of large values」（1415 行）の次に、ケースを 1 つ足します。本体は次のとおりで、`{x}`・`{y}` は同じ関数の `large_value` の結果です。このファイルのテストは、足したケースを native と wasm32 の両方で Clang と比べます。HEAD では、11 個の値の組 121 通りのうち 55 通りで wasm32 が Clang と違います（例: `(0, 1)` で 7 ではなく 8）。

   ```llvm
   entry:
   {x}{y}  %c = icmp slt i64 %a, %b
     br label %loop
   loop:
     %X = phi [20 x i64] [ %xv19, %entry ], [ %yv19, %loop ]
     %Y = phi [20 x i64] [ %yv19, %entry ], [ %s, %loop ]
     %i = phi i64 [ 0, %entry ], [ %i2, %loop ]
     %s = select i1 %c, [20 x i64] %X, [20 x i64] %Y
     %i2 = add i64 %i, 1
     %m = icmp ult i64 %i2, 2
     br i1 %m, label %loop, label %done
   done:
     %o = extractvalue [20 x i64] %Y, 7
     ret i64 %o
   ```

3. 文書は変えません。今の文が、直した後の動作を正しく説明しています。

## 受け入れ条件

- [ ] 上の `select.ll` を `tz-fast-cc --target wasm32` で翻訳して実行すると、`1n 1n` になる。
- [ ] 2 で足したケースが、1 の修正の前は `wasm_operations_agree_with_clang` で失敗し、修正の後は `cargo nextest run --locked --test fast_backend_ops` の全部のテストが通る（`wasm-ld` と `node` がないと、wasm32 のテストは何も比べずに通るので、両方がある環境で実行する）。
- [ ] `examples` と `tests/fixtures` のプログラムを `--target wasm32 -O0 --backend fast --emit object` でビルドした object が、修正の前後で 1 バイトも変わらない（修正を試したときは、翻訳できる 228 個の module のすべてで同じだった）。

## 対象外

- native の高速バックエンドの phi の処理。
- emitter が大きい型の `if` を `select` にする変更。その変更をする前に、このチケットを終える必要がある。
