# GD76: LLVM 23 の Clang では、`-Os` と `-Oz` を付けてもコードサイズ優先の最適化が働かず、`tests/size.mjs` が失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GD76 |
| 分類 | 不具合（最適化レベルの指定が Clang に効かない。LLVM のバージョンへの追従） |
| 優先度 | P2（README の手順 `brew install llvm lld` で入る LLVM 23 では、`-Os` と `-Oz` を付けても、エラーも警告もなく Clang が `-O2` と同じ最適化をする。実行結果は正しい） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | PM08・PM02・PR08・GA61 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（`tests/size.mjs` を LLVM 23.1.8 で実行して見つけ、変更のないコンパイラで再現して原因を確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 承認済み（2026-12-24、D-75）: D1。`-Os` では `optsize`、`-Oz` では `optsize` と `minsize` を、Clang に渡す直前の IR に付ける。`-O0`〜`-O3` は変わらない |
| 影響 | `build` と `run` の `-Os`・`-Oz`。native と wasm32 の、LLVM IR から Clang がコンパイルする部分（プログラム本体と `numeric.ll`・`math.ll`）。C のランタイムは影響を受けない。Apple clang 21.0.0 では、レベルの指定が今も効く。同梱ツールチェーンと CI の LLVM 21 でも同じだと考えられる【推定】。LLVM 22 は確かめていない |
| 主な影響ファイル | `src/driver.rs`（`build_complete_keyed`、`build_runtime_job_specs`）, `src/driver/lto.rs`, `tests/lto.rs`, `tests/size.mjs`, `README.md`, `docs/language/02-io-trap-debug-test.md`, `docs/architecture/02-build-cache-and-platform.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
export def shown :: f64 -> i64 = \x -> (str x).length
```

- 実際の結果: LLVM 23.1.8 では、`-Os` と `-Oz` の成果物が `-O2` の成果物と 1 バイトも違いません。`-O3` より 33 バイト大きくなります。

```text
$ export TSUZURI_CLANG=/opt/homebrew/opt/llvm/bin/clang
$ for l in O2 O3 Os Oz; do tsuzuri build Main.tz --target wasm32 -$l -o $l.wasm; done
$ wc -c O2.wasm O3.wasm Os.wasm Oz.wasm
   32958 O2.wasm
   32925 O3.wasm
   32958 Os.wasm
   32958 Oz.wasm
$ cmp O2.wasm Os.wasm && cmp Os.wasm Oz.wasm && echo same
same
```

`TSUZURI_CLANG=/usr/bin/clang`（Apple clang 21.0.0）では、順に 33,458・33,421・32,288・32,263 バイトです。

- テストの失敗: `TSUZURI_TEST_SECTION="WASM modules at" node tests/size.mjs target/release/tsuzuri` が、LLVM 23.1.8 では `AssertionError [ERR_ASSERTION]: -Os is smaller than -O3`（`tests/size.mjs:245`）で失敗し、Apple clang 21.0.0 では通ります。このテストは不具合を正しく検出しているので、条件を緩めません。
- 期待する結果と根拠: `-Os` と `-Oz` が、コードサイズを優先する最適化を選びます。`tsuzuri --help` は「Optimize for size (LLVM -Os or -Oz) with build and run」、`docs/language/02-io-trap-debug-test.md` は「`-Os`・`-Oz`（サイズ重視の最適化。」と書いています。「`-Os` は必ず `-O3` より小さい」という約束は、README にも仕様にもありません。
- 原因: LLVM 23 は、最適化パイプラインのレベル `Os` と `Oz` を廃止しました。コードサイズの優先は、関数の属性 `optsize` と `minsize` だけで伝わります。`tsuzuri build Main.tz --target wasm32 -Os --emit llvm -o m.ll` の IR を `opt` に渡すと、LLVM がそう答えます。

```text
$ /opt/homebrew/opt/llvm/bin/opt -passes='default<Os>' -S m.ll -o /dev/null
LLVM ERROR: The optimization level "Os" is no longer supported. Use O2 in conjunction with the optsize attribute instead.
```

  Clang は、C のソースには `-Os` で `optsize`、`-Oz` で `optsize` と `minsize` を付けますが、入力が LLVM IR のときは付けません。`clang -x ir` に `-O2`・`-Os`・`-Oz` を渡した出力は、LLVM 23.1.8 では同一で、Apple clang 21.0.0 では 3 つとも違います。
  `src/driver.rs` は、`OptLevel::flag`（870 行付近）の `-Os`・`-Oz` を Clang に渡すだけで、IR の関数に属性を付けません（`build_complete_keyed` の 6042・6292・6341 行、`build_runtime_job_specs` の 9393 行。行番号は HEAD `53d32133`）。
  PM08 は、当時の Clang では「`-Oz` だけで足りた」ので、属性を付けないと決めました（D3）。LLVM 23 では、この前提が成り立ちません。

- 属性の効果: 「進め方」1〜3 の修正を当てたコンパイラで、`.wasm` のバイト数を測りました（右の 2 列）。「テスト」は `tests/size.mjs` の `wasmProject` です。このコンパイラでは、LLVM 23.1.8 と Apple clang 21.0.0 の両方で `tests/size.mjs` の全 24 節が通りました。

| プログラム | Clang | `-O2` | `-O3` | 今の `-Os` | 今の `-Oz` | 修正後の `-Os` | 修正後の `-Oz` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| テスト | LLVM 23.1.8 | 33,781 | 33,748 | 33,781 | 33,781 | 26,523 | 26,423 |
| テスト | Apple 21.0.0 | 34,315 | 34,278 | 33,145 | 33,038 | 27,000 | 26,855 |
| `examples/io` | LLVM 23.1.8 | 11,533 | 11,385 | 11,533 | 11,533 | 8,778 | 9,147 |
| `examples/io` | Apple 21.0.0 | 11,666 | 11,512 | 10,754 | 9,258 | 8,813 | 9,153 |

  native の実行ファイルの `__text`（LLVM 23.1.8）は、`benchmarks/algorithm/deflate/tsuzuri` の `-Os` が 55,616 から 45,120 バイトに、`-Oz` が 55,104 から 42,048 バイトに減ります。小さい `examples/functional` の `-Os` は、396 から 2,336 バイトに増えます（`-O2` は 2,168 バイト）。Apple clang 21.0.0 では、今の `-Os` でも 2,524 バイトです。小さい native のプログラムが `-Os` で増えることは、PM08 の D4 に記録があります。
  `-Os`・`-Oz` では、コンパイラが型付き AST の簡約（PR70）を省き、native では `alwaysinline` も外します。そのため、これらが IR を変えるプログラムでは、LLVM 23 でも成果物が `-O2` と同じにはなりません。同じになるのは、Clang の最適化だけです。

- 見つけ方: 既存のテストの実行で見つけました。モデルは使っていないので、付録はありません。

## 決定事項

- **D1**（既定案）: `-Os` では `optsize`、`-Oz` では `optsize` と `minsize` を、Clang に渡す直前の IR の関数定義に付ける。`--emit llvm` の出力は変えない（`tests/size.mjs` の 2 つの節が、レベルの違いが IR に出ないことと、`optsize`・`minsize` がないことを確かめている）。
  - 採らない案 1: Clang に `-mllvm -force-attribute=…` を渡す。変更は小さいが、LLVM の内部のオプションで、対応する最も古い Clang 17 で使えるかを確かめていない。
  - 採らない案 2: テストを緩め、LLVM 23 では `-Os`・`-Oz` が `-O2` と同じだと文書に書く。上の表の 2 割前後の削減を失う。

## 進め方

1. `src/driver/lto.rs` に、IR の `define` の行へ属性を付ける関数（例: `stamp_size_attributes(ir, minsize)`）を足します。行の読み方と挿入位置は、同じファイルの `definition_start`・`definition_end`・`group_insertion` を使います。
   - `optsize`・`minsize` の語を、定義の行に直接書きます。新しい属性グループ（`#N`）を作って全関数から参照させる形は使いません。`--emit bitcode` と native の `--lto thin` では、この後に `stamp_target_attributes` が走り、1 つでも `"target-features"` を持つ関数（`@cpu` の版）が参照するグループには、機能の一覧を足しません。グループを共有すると、`--cpu native` のほかの全関数が機能の一覧を失います（短い IR に両方の形を当てて確かめた）。
   - `optnone` を持つ関数には付けません。付けると、LLVM が `Attributes 'optsize and optnone' are incompatible!` で IR を拒否します。今の IR で当たるのは、`src/runtime/wasm.ll` の `__multi3` と `tz.runtime.shift` で、どちらも定義の行に直接書いてあります。参照する属性グループにある場合も調べます。
   - `declare` には付けません。既存の属性グループの中身は、ほかの関数と共有されるので書き換えません。
2. `build_complete_keyed` で、`text = bitcode_ir(…)`（5810 行）を囲む `if` の前に、`options.optimization` が `Os` か `Oz` なら `text` を手順 1 の関数に通します。`--lto thin` の unit、`--emit bitcode`、1 回の Clang の実行のどれも、この後の `text` を使います。`--emit llvm` は 5643 行で書き終わるので、変わりません。IR を分けて持つ `direct_sections` は `-O0` だけで使われるので、対象になりません。
3. `build_runtime_job_specs` で、`numeric`（族ごとに切り出したものも含む）と `math` の `source` を同じ関数に通します。ランタイムのキャッシュのキーは `source` の内容を含むので、古い object は使われません。事前ビルドした object は `-O0`〜`-O3` だけなので、変わりません。C のランタイムは Clang が属性を付けるので変えません。
4. テストを足します。
   - `tests/lto.rs`: `optnone` の関数（直接とグループ経由）と `declare` に付かないこと、`section`・`!dbg` などの前に入ること、`-Os` に `minsize` が付かないこと、続けて `stamp_target_attributes` に機能の一覧を渡しても、`"target-features"` を自分で持たない関数に一覧が付くこと。
   - `tests/size.mjs` の「WASM modules at -Os and -Oz behave like -O3 and are smaller」: `wasmProject` と `examples/io` を `-O2` でもビルドし、どちらも `-Os` が `-O2` の 90 % より小さいことを確かめる。`-O2` に対する `-Os` の比は次のとおりで、手順 2 と 3 のどちらを忘れても、1 つは 90 % を超える。`wasmProject` だけでは、手順 2 を忘れても通る。

   | プログラム | Clang | 今 | 手順 3 だけ | 手順 2 だけ | 両方 |
   | --- | --- | --- | --- | --- | --- |
   | `wasmProject` | LLVM 23.1.8 | 100 % | 82 % | 96 % | 79 % |
   | `wasmProject` | Apple 21.0.0 | 97 % | 79 % | 97 % | 79 % |
   | `examples/io` | LLVM 23.1.8 | 100 % | 100 % | 76 % | 76 % |
   | `examples/io` | Apple 21.0.0 | 92 % | 92 % | 76 % | 76 % |

   `tests/size.mjs` は `ci.yml` では実行されず、LLVM 21 を使う `targets.yml` と `windows.yml` で実行されるので、プルリクエストに `ci:targets` と `ci:windows` のラベルを付けます。
5. 文書を直し、`node scripts/gen-docs.mjs` を実行します。
   - README の `-Os`・`-Oz` の行（1013 行）の「Clang に渡すレベルだけが変わります」を、「Clang に渡すレベルと、関数に付けるサイズ優先の属性（`--emit llvm` には出ません）だけが変わります」に直す。`OptLevel` の説明のコメントも直す。
   - 同じ行の「生成する LLVM IR は `-O3` と同じで」と、`docs/language/02-io-trap-debug-test.md`（301 行）の「IR は `-O3` と同じで」に、型付き AST の簡約を省くことを足す。この 2 つの文は、修正の前から正しくない。`examples/functional` の wasm32 の `--emit llvm` は、`-O3` で 266,827 バイト、`-Os` で 273,069 バイトになる。
   - `docs/architecture/02-build-cache-and-platform.md`（61 行）の「プログラム全体のテキストをコピーする後処理はありません（PB22）」に、`-Os`・`-Oz` の属性の付加を例外として足す。
   - `tsuzuri-docs/docs/compiler/options.md`（成果物サイズを小さくするオプションの `-Os` / `-Oz` の項）に、属性を付けることを足す。
6. ほかの経路への影響は、手順 1〜3 の修正を当てたコンパイラと LLVM 23.1.8 で確かめました。`examples/` と `tests/fixtures/` の 205 個のプロジェクトは、`-Os` と `-Oz` のどちらでもビルドでき、ビルドの標準エラーの出力が `-O3` と同じです（41 個は実行ファイル、残りは `--emit object`）。41 個の実行ファイルの出力と終了コードも `-O3` と同じです。`-g`・`--trap-info`・`--trap-mode return`・`--emit shared`・`--emit bitcode`・`--profile-use`・`--freestanding`・wasm64・`--wasm-feature` の `simd128`・`threads`・`jspi`、Linux と Windows の `--emit object` もビルドできます。Linux と Windows での実行と、`-Os`・`-Oz` の実行速度の変化は確かめていません。

## 受け入れ条件

- [ ] LLVM 23 の Clang で、`Main.tz` の `-Os` と `-Oz` の `.wasm` が、どちらも `-O2` の 90 % より小さい。`tz_shown(-1.25)` は、どのレベルでも 5 を返す。
- [ ] `node tests/size.mjs target/release/tsuzuri` が、LLVM 21（`targets.yml`・`windows.yml`）と LLVM 23 の Clang の両方で全節成功する。手順 4 の新しい条件は、手順 2 と 3 のどちらか一方だけを外しても失敗する。
- [ ] `tsuzuri build Main.tz --target wasm32 --emit llvm` の出力が、`-Os`・`-Oz` のどちらでも修正の前後で 1 バイトも変わらない。`-O0`〜`-O3` の `.wasm` も変わらない。
- [ ] `echo abc | tsuzuri run examples/io -Oz` と、`tsuzuri build examples/io -Oz --lto thin -o io` で作った `io` に同じ入力を渡した実行が、`-O3` と同じ `Name: Hello, abc!` を出力する。
- [ ] `cargo nextest run --locked --test suite_codegen lto::` と `node scripts/gen-docs.mjs --check` が通る。

## 対象外

- CI に LLVM 23 のジョブを足すこと。
- `docs/benchmarks.md` の `Os` の表の測り直し。
