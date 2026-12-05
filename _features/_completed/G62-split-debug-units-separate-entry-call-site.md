# G62: codegen unit に分けた `-g` のビルドで、入口の呼び出しの位置と呼ばれる関数の本体が別の compile unit に入り、LLDB の列を指定した breakpoint が入口に置かれる

| 項目 | 内容 |
| --- | --- |
| ID | G62 |
| 優先度 | P2（2026-12-05 に P3 から上げた。利用者の判断（PB26 の Phase 2 の見送りを承認し、G62 を先に直してから Phase 2 を実装する案 A）。起票時の理由: 行だけの breakpoint とステップ実行は正しい。本体を宣言と同じ行に書いた `main` と、1 行で書いたテストの行に、列を指定した breakpoint（VS Code のインラインの breakpoint、LLDB の `breakpoint set -l N -u M`）を置いたときだけ、LLDB が本体でなく入口の呼び出しで止まる。PB26 で VS Code 拡張の Debug Project が macOS で `--debug-map`（分けたビルド）になったので、拡張の利用者にも見える） |
| 規模 | S〜M（`src/llvm_split.rs` の `place` と、その単体テスト・`tests/codegen_units.mjs`・`tests/debugger.mjs`） |
| 依存 | [PB07](../../_perfs/_completed/PB07-incremental-codegen.md), [PB23](../../_perfs/_completed/PB23-macos-debug-map-lazy-dwarf.md) |
| 後続 | [PB31](../../_perfs/_completed/PB31-debug-map-for-the-debug-test-runner.md)（[PB26](../../_perfs/_completed/PB26-debug-map-for-vscode-test-runner-and-run.md) の Phase 2。`test --index N -g -o PATH --debug-map`） |
| 状態 | done（2026-12-05。入口 `@main`・`@tsuzuri_main`・`@tsuzuri_test_run` は、呼ぶモジュールの関数がすべて 1 つの unit にあるとき、その unit に入る） |
| 起票 | 2026-12-05（PB26 の実装中に、VS Code の統合テストの Debug のテストプロファイルが `Timed out: test body breakpoint` で落ちたことから調べて見つけた。`main` の `385b46f5`、macOS arm64、CodeLLDB 1.12.3 の LLDB 22.1.8） |
| 承認 | 不要（unit への関数の置き場の変更。プログラムの意味・既定の分けないビルドの出力は変えない） |
| 主な影響ファイル | `src/llvm_split.rs` |

## 観測

- 入口の C の `main`（`@main`）と、デバッグ用のテストランナーの `@tsuzuri_test_run` は、artificial な `DISubprogram` を持ち、呼び出す関数の宣言の行と列に呼び出しの位置を付ける（G16。`-O1` 以上で inline されても行を残すため）。分けないビルドでは 1 つの compile unit に入る。
- codegen unit に分けると（`--debug-map`、macOS の `run -g -O0`、`TSUZURI_CODEGEN_UNITS=split|auto` の `-g`）、`@main` と `@tsuzuri_test_run` はどのモジュールにも属さないので名前のハッシュの bucket（`g.<hex>`）に入り、呼ばれる関数（`Main.main`、テストの本体）はそのモジュールの unit に入る。
- 次のプログラムを `build -O0 -g --debug-map` でビルドし、CodeLLDB の LLDB で `breakpoint set -f Main.tz -l 3 -u 34`（`(answer 40)` の位置）を置くと、`main + 8 at Main.tz:3:5`（入口）に置かれて、そこで止まる。分けないビルド（`build -O0 -g` と `.dwarf`）では `Main.main + 36 at Main.tz:3:34` に置かれる。

  ```tsuzuri
  def answer :: i64 -> i64 = \x -> x + 2

  def main :: unit -> i32 = \() -> (answer 40) as i32 - 42
  ```

- 同じことが、1 行で書いたテスト（`test "same" = assert true`）のランナーを unit に分けたときにも起きる（PB26 の Phase 2 の試作）。`dsymutil` で `.dwarf` を作った分けたランナーでも同じで、debug map の問題ではない。`settings set target.inline-breakpoint-strategy always` でも変わらない。

## 進め方

1. `place` で、`@main` と `@tsuzuri_test_run` を、それらが呼ぶモジュールの関数が 1 つのモジュールにだけあるとき、そのモジュールの unit に置く（ランナーが複数のテストを持ち、テストが複数のモジュールにあるときは今の bucket のまま）。名前の安定な関数の置き場を、呼ぶ関数から決める初めての規則になるので、既存の規則（呼ぶ側に従う生成関数）との順序を確かめる。
2. 上の例とテストの例で、列を指定した breakpoint が本体に置かれることを `tests/debugger.mjs` に足す（macOS で `.dwarf` と `--debug-map` の両方）。
3. PB26 の Phase 2（デバッグ用のランナーの `--debug-map`）を見直す。PB26 の試作では、1,000 モジュールの 1 モジュール編集後のランナーのビルドが 13,069 → 7,123 ms になった。2026-12-05 に [PB31](../../_perfs/_completed/PB31-debug-map-for-the-debug-test-runner.md) として分けた（決定事項 D3）。

## 実装と検証（2026-12-05）

- `src/llvm_split.rs` の `place` の始めに `place_entries` を足した。入口の名前（`ENTRIES`: `tsuzuri_main`・`main`・`tsuzuri_test_run`。この順で決める）ごとに、定義のテキストが名指す関数のうち、モジュールを持つもの（`owners` が `Some`）と、先に置いた入口を集め、その置き場が 1 つなら入口をそこに置く。ランタイムなど、モジュールを持たない関数の置き場は数えない。置き場が複数か無いときは、今までどおり名前の hash の bucket に残す。`max_module_buckets` でモジュールを bucket にまとめたビルドでも、入口はそのモジュールの bucket に入る。
- 生成された関数の置き場（使う関数に従う規則）より前に入口を置くので、入口だけが使う生成関数は入口に付いていく。名前の安定な関数を呼ぶ先から置く規則はこれが初めてで、対象は名前で列挙した入口に限った（決定事項 D1）。
- 実行ファイルの `main` は `unit -> i32` か `Array<string> -> i32` に限られ（`E2004`）、`@main` は `tz.fn.<module>.main` を直接呼ぶ。`@main` が `@tsuzuri_main` を呼ぶのは、`console_main` の `IO` の入口の分岐だけである。`@tsuzuri_main` はライブラリの入口で、`debug::wrapper` が同じ人工の subprogram を付けるので対象に含めた。
- 単体テスト `llvm::split::tests::entries_are_in_the_unit_of_what_they_run`: 1 つのモジュールのテストを呼ぶランナー、ランタイムと `@tsuzuri_main` を呼ぶ `@main`、モジュールの bucket にまとめたビルド、2 つのモジュールのテストを呼ぶランナーとモジュールの関数を呼ばない `@main`（bucket に残る）。`place_entries` を外すと失敗する（`left: ["g.1"]`、`right: ["m.Main"]`）。
- `tests/debugger.mjs`: 上の例の 1 行の `main` を `TSUZURI_CODEGEN_UNITS=split` でビルドし、`breakpoint set -f Main.tz -l 3 -u 34` が `Main.main + N at Main.tz:3:34` に置かれ、`run` が本体で止まることを確かめる。macOS では `.dwarf` の回と `--debug-map` の回の両方で走り、Linux でも分けたビルドを確かめる。変更前のコンパイラでは `main + 8 at Main.tz:3:5` で失敗し、変更後は通過した（macOS arm64、Apple LLDB）。
- 手元の確認（macOS arm64、`/usr/bin/lldb`）: 変更前は `--debug-map` と `TSUZURI_CODEGEN_UNITS=split` の `.dwarf` のどちらでも `main + 8 at Main.tz:3:5`、変更後はどちらも分けないビルドと同じ `Main.main + 36 at Main.tz:3:34`。
- 分けたビルドの `--trap-info`（`TSUZURI_CODEGEN_UNITS=split`、0 での除算）は、変更の前後で `.trap.json` がバイト単位で同じで、トラップの報告と終了コードも同じだった。分けないビルドは `llvm_split` を通らないので出力は変わらない。
- テストのランナーの入口は、単体テストで置き場を確かめた。デバッグ用のランナー（`test --index N -g -o PATH`）は今は codegen unit に分けないので、1 行のテストの列の breakpoint を LLDB で確かめるのは PB31 で行う。

## 決定事項

- **D1（入口の範囲。委任で決定、2026-12-05）**: 置き場を呼ぶ先から決めるのは、`debug::wrapper` が人工の subprogram を付ける入口のうち、`@main`・`@tsuzuri_main`・`@tsuzuri_test_run` だけにした。ホストが呼ぶ `@tz.callback.*` と export の `@tz_<名前>` も同じ形だが、Debug Project とテストのデバッグは通らない。名前で列挙しない一般の規則（モジュールを持たない関数が呼ぶ先に付いていく）は、型の名前で付く補助関数の置き場まで変えるので採らなかった。
- **D2（優先度。利用者の判断、2026-12-05）**: P3 から P2 に上げた。PB26 の Phase 1 で、Debug Project の 1 行の `main` に同じ制約が出ていたため。
- **D3（PB26 の Phase 2。利用者の判断、2026-12-05）**: 進め方の 3 は、このチケットの PR に含めず、[PB31](../../_perfs/_completed/PB31-debug-map-for-the-debug-test-runner.md) として起票した（1 チケット 1 PR）。

## 受け入れ条件

- [x] 分けた `-g` のビルドで、本体を宣言と同じ行に書いた `main` の行に置いた列の breakpoint が、分けないビルドと同じ位置（本体）に置かれる（`tests/debugger.mjs`）。1 行のテストは、ランナーの入口がテストの unit に入ることを単体テストで確かめた。LLDB での確認は、デバッグ用のランナーを分ける PB31 で行う。
- [x] 分けないビルドの出力、プログラムの意味、`--trap-info` の位置表は変わらない。
