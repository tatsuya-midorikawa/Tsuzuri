# PB23: macOS ローカル `-g` デバッグビルドにおける debug map（`LC_OSO`）活用と `dsymutil` の遅延・省略

| 項目 | 内容 |
| --- | --- |
| ID | PB23 |
| 分類 | ビルド速度（macOS 上の `-g` デバッグビルド・テストランナー生成の高速化） |
| 優先度 | P2 |
| 規模 | M（オブジェクト永続配置時の debug map 直接デバッグ経路と、配布／明示時のみの `dsymutil` 実行の分離） |
| 依存 | [G16](../../_features/_completed/G16-debugger-experience.md), [PB07](PB07-incremental-codegen.md) |
| 後続 | [PB26](../PB26-debug-map-for-vscode-test-runner-and-run.md)（VS Code のデバッグ起動、`test --index N -g -o`、`run -g`） |
| 関連 | [M15](../../_features/_completed/M15-macos-app-bundle.md), [PB09](PB09-fast-backend-unit-cache.md), [PB12](PB12-test-bench-runner-incremental-cache.md) |
| 状態 | done（2026-12-03。`build` の opt-in の `--debug-map` を実装。既定の `.dwarf` の出力は変えていない。計測と検証は「実装結果（2026-12-03）」） |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | D1 は委任による決定で承認済み（2026-12-03。利用者の「設計判断は最善の選択肢を自律的に採用してよい」という依頼による。案 A を、環境変数ではなく `build` の旗 `--debug-map` として採用した。理由は決定事項の D1）。起票時の記載: 要承認: D1（macOS の `-g` ビルドで `<output>.dwarf` サイドカーを常に毎回生成するか、ローカル開発向けオプション／`run -g`／`test -g` で debug map 方式を許すかの利用者向け仕様。D-55 への登録有無を含む） |
| 改善する劣位 | `src/driver.rs:6400-6476` において、macOS の `-g`（`--debug-info`）ビルドは毎回リンク後に外部ツール `dsymutil --flat` を起動し、全オブジェクトの全 DWARF セクションを解析・重複除去・再リンクして単一の `<output>.dwarf` を書き出している。PB07 / PB09 でコード生成とリンク（Apple `ld` で約 80 ms）を高速化しても、大規模プロジェクトの `-g` 周回では **`dsymutil` が毎回全 unit の DWARF を読み直す処理が数秒かかり、リンク段階の新たな支配要因** になる |
| 手本にする既存実装 | macOS の DWARF sidecar 生成と LLDB 検証: `src/driver.rs`（`dwarf_sidecar`・`staged_dwarf`）、`tests/debug_info.mjs`、`tests/debugger.mjs`（`scripts/lldb/tsuzuri_lldb.py`）。macOS `.app` バンドルの dSYM 扱い: `src/app_bundle.rs`（M15）。unit キャッシュ: `src/driver/units.rs`（PB07） |
| 主な影響ファイル | `src/driver.rs`, `src/driver/units.rs`, `src/cache.rs`, `src/main.rs`, `tests/debug_info.mjs`, `tests/debugger.mjs`, `docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | macOS 上の合成 200・1,000 モジュールおよび `examples/` における `build -O0 -g`（初回および 1 モジュール編集後の再ビルド、`PB07` / `PB09` 併用時を含む）の `tool.clang`・`tool.dsymutil`・全体壁時計時間、ならびに LLDB のブレークポイント停止・変数表示応答時間 |

## 実装者向け早見

- 背景（macOS Mach-O のデバッグアーキテクチャ）:
  - Linux（ELF）ではリンカーが DWARF セクションを実行ファイルへ連結するが、macOS の Apple `ld` は **DWARF を一切コピーせず、各 `.o` ファイルの絶対パスとタイムスタンプだけを Mach-O シンボルテーブルの `N_OSO`（debug map）エントリとして一瞬で記録する**。
  - LLDB は実行ファイルに `.dwarf` / `.dSYM` が無くても、この `N_OSO` が指す `.o` ファイルがディスク上に残っていれば、**ブレークポイントやフレーム検査で必要になったモジュールの `.o` だけからオンデマンドで DWARF を直接読み取る**（macOS 上の Clang・Rust・Swift・Go のローカルデバッグビルドが速い最大の理由）。
  - 現行 Tsuzuri が毎回 `dsymutil --flat` を必須にしていた理由は、`module.o` や `u00000.o` を **ビルド完了と同時に消える一時ディレクトリ（`TemporaryDirectory`）** に書いていたため、そのままではビルド後に `.o` が消えて LLDB が DWARF を見つけられなかったからである！
- 解決の核心:
  - オブジェクトを消えないキャッシュ領域（`<cache>/units/` または単一モジュール用の `<cache>/debug-objects/`）の固定パスからリンクすれば、`dsymutil` を 1 度も走らせなくても LLDB（および VS Code の CodeLLDB / lldb-dap + `tsuzuri_lldb.py`）がそのまま完全な型・変数・行情報でデバッグできる！
  - 一方、他マシンへバイナリを持ち出す配布ビルドや `--emit app`、あるいは `<output>.dwarf` を明示的に求める用途では従来どおり `dsymutil` が必要になるため、モード選択（D1）を明確に設計する。
- 最初に読む: ① `src/driver.rs:5312-5345`・`6400-6476`（`dwarf_sidecar` と `dsymutil` 呼び出し） ② `src/app_bundle.rs`（`.app` バンドルと dSYM） ③ `tests/debugger.mjs`・`scripts/lldb/tsuzuri_lldb.py`。

## 着手時の再検討（2026-12-03）

`main` の `8b1be958` のコードと実測で照合し、次の食い違いと事実を確認して、仕様を下の「決定事項」のとおりに改めた。

1. **行番号**: 早見と「現状と計測」の `src/driver.rs:5312-5345`・`6400-6476`・`6414-6475` は古い。現行の `dwarf_sidecar` は `build_complete`（`src/driver.rs` の 4533 行付近）と PB17 の `finish_pre_analysis_build`（3346 行付近）にあり、`dsymutil --flat` の実行は 5770〜5865 行付近（共有ライブラリと実行ファイルの 2 か所）にある。
2. **DWARF を持つ object は unit の object だけ**: C ランタイム（`runtime.o`）、スタックガード、backtrace、報告先（`oslog-darwin.c`）、数値ランタイムの object は、`-g` のビルドでもデバッグ情報なしでコンパイルされる（G16。`src/driver.rs` の「The runtime has no debug information」）。Apple のリンカーは DWARF のない object を debug map（`N_OSO`）に載せないので、消えない場所に置く必要があるのは、プログラムの IR から作る object だけである。
3. **unit の object の置き場と D2**: `<cache>/units/<鍵>/artifact` は項目を書くとき（`BuildCache::store_files`）の 1 回だけ書かれる。最終使用時刻の更新（`UNIT_TOUCH_MS`、`BuildCache::touch`）は `metadata.json` を rename で置き換えるだけで、`artifact` の `mtime` は変えない。掃除（`evict`）は項目のディレクトリを rename して消す。よって D2（`.o` の `mtime` を変えない）は現行のコードで成り立っていて、変更は要らない。ただし、掃除された unit は同じ鍵で書き直されると `mtime` が変わるので、whole-build cache の実行ファイルを復元する前の生存確認には、パスだけでなく `mtime` の一致が要る。
4. **現行は hit した unit の object を一時ディレクトリへ複写してからリンクしている**（`compile_split_units` の `restored`）。debug map にはその一時パスが入るので、`dsymutil` がビルドの中で必須になっている（早見の説明どおり）。
5. **`.dwarf` を読む側が 3 つある**: ① 公開済みの VS Code 拡張（`vsc/src/core.ts` の `lldbLaunch` が macOS で `target symbols add <program>.dwarf` を無条件に足し、`testRunnerFiles` が `<runner>.dwarf` を数える）。② `tsuzuri run`（トラップの呼び出し履歴を `llvm-symbolizer --obj=<実行ファイル>.dwarf` で解決する。`docs/language.md` の記載どおり）。③ `--emit app`（`src/app_bundle.rs` が `.dwarf` から `Name.app.dSYM` を作る）。既定を変える案 B は、①〜③ をすべて同時に直さないと壊れ、①は公開済みの版には届かない。
6. **計測（手順 1。S3 の判定）**: 下の「実装結果」の表のとおり、`dsymutil` が全体の 10% を超えるのは codegen unit に分割したビルドだけである（1 モジュール編集後の再ビルドで 200 モジュール 21.6%、1,000 モジュール 14.8%）。分割しないビルド（既定の `TSUZURI_CODEGEN_UNITS=single`）は、Clang が全モジュールをコンパイルし直す時間が支配し、`dsymutil` は 2.4〜7.1% で、S3 に当たる。したがって、分割しないビルドの object を消えない場所へ置く経路（早見の `<cache>/debug-objects/`）は作らず、対象を「unit の cache にある object からリンクするビルド」に絞った。
7. **`--no-cache` のテスト計画**: `--debug-map --no-cache` は、キャッシュを使えないほかの場合（キャッシュのディレクトリを開けない、警告のある unit など）と同じく、従来の `dsymutil` と `.dwarf` に戻る（S2）。誤りにはしない。

## 目的

macOS 上でのデバッグ情報付きビルド（`-g`）から毎回の全量 `dsymutil` DWARF リンク待ちを取り除き、1,000 モジュール規模の `-g` 編集〜デバッグ再開ループを `-g` なしビルドと同等の速度（リンク数十 ms のみ）に引き上げる。

## 着手条件と停止条件

### 着手条件

- `G16` と `PB07` が `done` であること。
- D1（既定の挙動とフラグ／環境変数設計）の承認を得ていること（手順 1 の `dsymutil` 所要時間の定量計測と LLDB 動作確認は承認前に行ってよい）。

### 停止条件

- **S1**: `dsymutil` を省いた debug map バイナリに対して、`tests/debugger.mjs`（ブレークポイント・ステップ実行・record の並べ替えフィールド表示・union / niche / list / closure の `tsuzuri_lldb.py` フォーマッタ表示）のどれか 1 つでも失敗する。
- **S2**: キャッシュ GC（`BuildCache::evict`）が、直近ビルドされた実行ファイルが参照している `.o` を即座に消してしまう設計になっている（通常の 30 日・2 GiB LRU で十分保持されるが、`--no-cache` 指定時はキャッシュ先がないため必ず従来どおり `dsymutil` を走らせて自己完結した `.dwarf` を出すこと！）。
- **S3**: 手順 1 の計測で、1,000 モジュールでも `dsymutil --flat` が全体の 10% 未満（例: 50 ms 以下）しかかかっていないと判明した場合（その場合は複雑さを増やす価値がないため、計測結果だけを記録して見送る）。

## 現状と計測

- `src/driver.rs:6414-6475` では、macOS の `-g` 実行ファイルは ① `clang -c`（または `units::build`）で `.o` を生成、② `clang -g` で実行ファイルをリンク、③ `dsymutil --flat <artifact> -o <staged_dwarf>` を実行、の 3 段を毎回直列に通している。
- 合成 200・1,000 モジュールで `-g` を付けたとき、PB07 / PB09 により ① は変更 1 unit のみになるが、③ の `dsymutil` は全 1,019 個の `.o` をすべて開いて全 DWARF DIE をマージするため、モジュール数に比例して増大する。

## 変えてはいけない意味

- LLDB（`tsuzuri_lldb.py` を含む）から見える関数名・ファイル・行番号・ローカル変数・型の DWARF 表現。
- `--no-cache` 指定時および `--emit app`（バンドル配布物）における自己完結したデバッグ情報の生成。
- Linux / Windows / WASM の `-g` 挙動（Mach-O ターゲット以外は一切変わらない）。

## 仕様

### 前提とする他チケットのインターフェース

- `G16`: DWARF 4 出力と `scripts/lldb/tsuzuri_lldb.py`・VS Code デバッグ連携。
- `PB07` / `PB09`: `<cache>/units/` に保持される unit オブジェクト。

### 後続に提供するインターフェース

- macOS における高速デバッグリンク経路（`PB12` の `test --index N -g -o` とも共有可能）。

### モード設計案（D1）

- **案 A（互換性最優先・明示切り替え）**: `build -g` は既存の `<output>.dwarf` 期待テスト・外部ツールとの互換性のため既定で従来どおり `.dwarf` を生成し、`run -g` / VS Code デバッグ起動 / `--split-dwarf`（または環境変数 `TSUZURI_MACOS_DSYM=lazy|always`）で debug map（`dsymutil` 省略）を使う。
- **案 B（開発速度最優先）**: `-O0 -g`（キャッシュ有効かつ `--emit exe`）では永続オブジェクトへの debug map を既定にし、`--emit app`・`--emit shared`・`-O1` 以上・`--no-cache` では `dsymutil` で `.dwarf` / `.dSYM` を生成する。
- 手順 1 の実測と既存テスト（`tests/debug_info.mjs` が `.dwarf` ファイルの存在を直接検査している箇所）の影響範囲を確認したうえで D1 を確定する。

## 設計

1. **永続オブジェクトパスでのリンク**:
   - Apple `ld` はリンカーに渡された `.o` のファイルパス文字列をそのまま実行ファイルの `LC_SYMTAB`（`N_OSO`）に埋め込む。一時ディレクトリの `u00042.o` を渡すと `TemporaryDirectory` 削除後にリンク切れになるため、`<cache>/units/<key>/artifact`（または `<cache>/debug-objs/<hash>.o`）のパスを直接 `objects.rsp` に書いてリンクする。
   - キャッシュの読み取り専用性を守るため、リンカーは `.o` を読むだけで書き換えないことを確認し、パーミッションも保持する。
2. **Whole-build cache との整合**:
   - debug map 方式の実行ファイルは内部に `<cache>/...` のパスを含み、参照先 `.o` の生存に依存する。もし参照先 `.o` のいずれかが GC で消えていた場合は `BuildCache` 復元時に存在確認を行い、欠けていればキャッシュミスとして再生成する。

## 実装手順

1. **変更**: なし（`dsymutil` 時間の計測）。**内容**: 合成 10・200・1,000 モジュールの `build -O0 -g`（単一モジュールおよび `TSUZURI_CODEGEN_UNITS=split`）で `TSUZURI_TIME_PASSES=1` を取り、`tool.clang`（compile / link）と `tool.dsymutil` の時間を `target/perf/PB23-before/` に記録する。**確認**: 停止条件 S3 に該当しない（`dsymutil` が有意な割合を占める）ことを確認し、D1 の案を確定する。
2. **変更**: `src/driver.rs`・`src/driver/units.rs`・`src/cache.rs`。**内容**: 永続キャッシュパス上の `.o` を直接リンクして `dsymutil` を省略する経路（および `--no-cache` 時の自動 `dsymutil` フォールバック、キャッシュ復元時の参照 `.o` 生存確認）を実装する。**確認**: T0・T1 通過。
3. **変更**: `tests/debugger.mjs`・`tests/debug_info.mjs`。**内容**: debug map 経路でビルドした実行ファイルに対し、LLDB バッチでブレークポイント・ステップ実行・`frame variable`（`tsuzuri_lldb.py` による record / union / list / string / closure 表示）が `.dwarf` サイドカー時と完全一致することを検証する。**確認**: `tests/debugger.mjs`・`tests/debug_info.mjs` 通過。
4. **変更**: `docs/language.md`・`Tsuzuri-Reference`（D1 で利用者向け仕様が変わる場合）・`docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: 仕様と計測結果を記録する。**確認**: T2 の全チェック通過。

## テスト計画

- **LLDB 実機デバッグテスト**: `tests/debugger.mjs` を `.dwarf` あり／debug map の双方で走らせ、全出力が一致すること。
- **GC 耐性テスト**: 参照先 `.o` の 1 つを手動削除した後に同じビルドを実行した際、壊れた debug map バイナリを返さず再生成すること。
- **`--no-cache` テスト**: `--no-cache -g` では必ず `<output>.dwarf` サイドカーが作られ、一時ディレクトリ削除後もデバッグ可能であること。

## ドキュメント

- `docs/architecture.md`: 「デバッグ情報」の節に macOS の debug map 経路と `.dwarf` 生成条件を記載する。
- `docs/benchmarks.md`: 200・1,000 モジュールの `-O0 -g` 再ビルド時間の前後比較を記録する。

## 受け入れ条件

- 合成 1,000 モジュールで 1 モジュール編集後の macOS `-O0 -g` 再ビルドにおいて、`dsymutil` 実行時間が消え、再ビルド時間が大幅に短縮されること。
- LLDB デバッグ機能（ブレークポイント・行移動・型／値フォーマッタ）に一切の劣化がないこと。
- T1・T2 がすべて通ること。

## 落とし穴

- **Apple `ld` のオブジェクト mtime 検証**: Apple `ld` は `N_OSO` に `.o` のパスだけでなく **リンク時点の `.o` の `mtime`** も記録し、LLDB は `.o` の現在の `mtime` が記録値と一致しないと「object file time mismatch」警告を出して DWARF を無視する！したがって **unit キャッシュの使用時刻更新（`UNIT_TOUCH_MS`）で `.o` ファイル自体の `mtime` を書き換えてはならない**（使用時刻はメタデータ JSON 側だけで管理し、`.o` 本体ファイルの `mtime` は生成時から不変に保つこと！現在の `BuildCache` が `meta.json` を更新しているか `.o` を touch しているか必ず確認する）。

## 対象外

- Linux の Split DWARF（`-gsplit-dwarf` / `.dwo`）。必要になった場合のみ別途計測して検討する。

## 決定事項

- **D1（委任による決定で承認済み。2026-12-03）**: 案 A（既定は `.dwarf` のまま、明示したときだけ debug map）を、`build` の旗 **`--debug-map`** として採用した（[GUIDE D-55](../../_features/GUIDE.md) に登録）。
  - 既定を変えない理由: 「着手時の再検討」の 5 のとおり、公開済みの VS Code 拡張・`run` のトラップの解決・`--emit app` が `.dwarf` を読む。既定で省くと、コンパイラだけを更新した利用者のデバッグ起動が壊れる。`_perfs/README.md` の原則「既定の出力は、チケットが承認を得て変える場合を除いて変えない」にも合う。
  - 環境変数（`TSUZURI_MACOS_DSYM` など）ではなく旗にした理由: このオプションは成果物の集合（`.dwarf` の有無）を変える。環境変数は、`.dwarf` を前提にするコマンド（`run`・`test --index`）や、引数を自分で決める道具（VS Code 拡張）のビルドにも届いてしまう。旗なら、呼び出す側が `.dwarf` を読まないと決めたビルドにだけ付く。`TSUZURI_CODEGEN_UNITS` のような「同じ成果物の作り方」を選ぶ変数とは性質が違う。
  - 旗は codegen unit への分割を含意する（`TSUZURI_CODEGEN_UNITS` の値によらない）。消えない場所にある object は unit の cache の項目だけで、再検討の 6 のとおり分割しないビルドには利得がないためである。
  - 満たせないときは誤りにせず `.dwarf` に戻る（S2）。対象は、`-O0` 以外、`--no-cache`、キャッシュを開けない環境、codegen unit の対象外の構成、cache に入らなかった unit（Clang の警告、ほかのプロセスとの競合、書き込みの失敗）を含むビルド。どちらになったかは `.dwarf` の有無で分かる。意味を成さない指定（`-g` なし、`--emit exe` 以外、Mach-O 以外のターゲット、`build` 以外のコマンド）だけを `E2000` にする（AGENTS.md の「明示的に要求された使えない経路は誤りにする」）。
  - 同じ出力先に残った以前の `.dwarf` は、debug map のビルドが出力を公開した後で削除する（別の実行ファイルの DWARF で、`target symbols add` が UUID の不一致で拒否するため）。
- **D2（既定案。変更なしで成立）**: キャッシュ内の `artifact` の `mtime` は初回の書き込みの後に変わらない（再検討の 3）。`BuildCache::artifact_path` の文書コメントと `cache::tests::sidecars_round_trip_and_unknown_names_are_refused` に、この性質への依存を記録した。
- **D3（実装で決めた）**: whole-build cache の項目は、`dwarf` の代わりに `objects`（リンクした object ごとの `mtime`（秒とナノ秒）とパスの JSON）を持つ。`build_complete` と PB17 の `lookup_pre_analysis_cache` は、全 object が記録どおりである間だけその項目を使う。そうでなくなった項目は `build_complete` が `BuildCache::remove` で外してからビルドし直す（外さないと `store_files` が「既にある」として新しい項目を書かず、無変更のビルドが毎回リンクし直しになる）。実行ファイルの `N_OSO` を読む案は、Mach-O のシンボル表の解析が要るので採らなかった。
- **D4（対象外にした）**: `run -g`・`test --index N -g -o`・VS Code 拡張のデバッグ起動は変えていない（[PB26](../PB26-debug-map-for-vscode-test-runner-and-run.md) に起票）。`--backend fast` との組み合わせは、同じ経路（unit の cache）を通るが、この機械の開発用ビルドに fast backend がなく、実機の検査は行っていない。
