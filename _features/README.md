# Tsuzuri 機能実装チケット

Tsuzuri 0.1 の次に実装すべき言語機能・標準ライブラリ・ツールを、1 機能 = 1 ファイルのチケットにまとめています。
**全チケット共通の前提・コードマップ・テスト方法・設計決定は [GUIDE.md](GUIDE.md) にあります。着手前に必ず読んでください。**

- 調査時点: コミット `19d8cdd`（2026-09-23）
- 状態: `todo`（未着手）／`doing`（実装中）／`done`（完了）／`blocked`（依存待ち・要判断）／`rejected`（却下。実装せずに閉じ、`_completed/` に置く）
- 配置: `done` のチケットは [_completed/](_completed/) に移動し、それ以外はこのディレクトリ直下に置きます。起票時点の一覧や件数ではなく、以下の各表を現在の状態と配置の正とします。
- 優先度: **P0** 他機能の前提・早期に必要、**P1** 標準ライブラリと実用化に必要、**P2** 中期、**P3** 長期
- 規模: **S** 1〜2 日、**M** 3〜5 日、**L** 1〜3 週、**XL** 1 か月以上（分割前提）
- 「依存」は着手前に完了が必要なチケット。括弧付きは一部の機能だけが依存する弱い依存です。

## P1 実装・総合検証

P1の25件を実装し、すべて`done`へ更新しました。仕様上の選択は各チケットとGUIDEの設計決定台帳に記録しています。

- `check-runtime-includes.sh`（15ファイル）、`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、Rust全テストが成功。
- README記載の全E2Eがnative/WASM O0/O3で成功。追加feature 3721ケース、整数intrinsic 263182参照ケース、Math 771862参照ケース、Unicode全scalar・表示解析・所有heap・タスク・サンプルを検証。
- Mathは基本745486件と256-bit参照の超越26376件。非NaNのbit一致、NaN分類、heap非確保、trap-info、関数値と評価順を検証。
- C/C++・Rust・C#・JavaScriptの36種目を`run-managed.mjs --quick`で照合。Task／Parallelのquickと整数mixも成功。短縮実行の時間は性能の証拠として扱いません。
- ASan／TSan等の追加検証と性能の実測条件・退行は担当チケットと`docs/benchmarks.md`を参照。P2/P3の機能はこの完了範囲に含めません。

## P2 実装・総合検証

P2の14件を各チケットの実装範囲で完了し、すべて`done`へ更新しました。判断は各チケットとGUIDEに記録しています。

- runtime同梱チェック16ファイル、fmt/clippy、全Rustテストと最新release buildが成功。
- README記載の全E2Eがnative/WASM O0/O3で成功。featureは4911ケース、整数intrinsicは263182参照、型変換は1585参照を検証。
- MathはFMAを含む基本759675件と超越26376件の計786051参照が一致。CのFMA20513参照はASan/UBSanでも成功。
- SIMD有無・generic/native・CPU dispatch、host import、DWARF検証、doc golden/出力保護、LSP UTF8/UTF16実セッションが成功。
- Map/Set26、Seq26、借用record10ケースはASanでも成功。全featureで所有heap回収とWASMメモリ上限を確認。
- CE/SIMD/dispatchのquick比較と整数mix100000反復のチェックサムが一致。短縮時間は性能の根拠にしない。
- A09は完全指定の借用fieldと単一regionの名前付き契約まで。独立した複数record regionは第2期のA12で実装した。
- F05のx86経路はクロスコンパイル済みで、対応実機での実行・速度は未検証。ARM baselineは実行検証済み。P3には着手していません。

## P3 実装・総合検証

P3の全7件に実装を追加しました。各チケットの初期段階の範囲で6件を`done`とし、G10だけはWindows実行ゲート未確認のため`blocked`でした。G10は2026-10-13にWindows x64の実行ゲートを通して`done`になりました（[G10](_completed/G10-windows.md)）。

- E04: strict manifestとローカルpath依存、namespace/循環/出力保護。git/registry/lockfile解決は対象外。
- F06: Node Workerの共有メモリ・独立stack・atomic queue・thread-safe heap。既定WASMはimportなし。Browser本番glueは対象外。
- F07: kernel抽出・CPU参照・strict i32/i32u WGSL・WebGPU host試作。実Metal adapterで783参照が一致。float/64-bit GPU、通常言語runtimeへの自動接続は対象外。
- A10: 明示kind付きrank-1 HKT、部分適用、default/generic methodと通常単相化。HKT aliases/標準Functor導入は対象外。
- B06: Task.parallel_results、最小indexのerror、未開始停止・全開始済みjoin・所有値回収。ASan/UBSan/TSanも成功。
- G11: SHA-256のwhole-build cache、no-cache、破損/同時保存/eviction、tool/source/依存/sidecar検証。parse/check/IR cacheは対象外。
- G10: MSVC ABI・Win32 runtime・safe hardlink保護・専用CIを実装。実Windows SDKでO0/O3 COFF/PE linkとRust全targetのcross checkは成功。Windows上のcargo test・native実行・file置換は、2026-10-13にGitHubの`windows-2022`で確認した（[G10](_completed/G10-windows.md)）。
- runtime19ファイル、fmt/clippy、全Rustテスト、READMEの全ローカルE2Eが成功。feature4928、Task41結果/4trap、整数intrinsic263182、型変換1585、Math786051参照を検証。
- 36種目の多言語quick、Task/Parallel、CE/SIMD/dispatch、cache/GPU参照quickが成功。短縮時間は性能優位の根拠にしません。比較harnessのMix入力は独立したrootへ修正しました。

## 第2期: 他言語比較で見える劣位の改善計画

[なぜ Tsuzuri か（起票時の版）](https://github.com/tatsuya-midorikawa/tsuzuri-lang/blob/c82c13e1e3dd1f02f78694aa1d26d39b3f793504/_docs/learn/why-tsuzuri.md) が挙げる C/C++・Rust・C#/F# に対する劣位点と、同ページに記載のない劣位点を調べ、改善を機能ごとのチケット 38 件にまとめました（2026-09-29 起票）。現在の比較は、tsuzuri-docs の [他言語との比較と適用領域](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/overview/comparison.md) にあります。

- 対象: A12–A16、B07–B08、C08–C11、D07–D11、E08–E14、F08–F13、G12–G20。G12・G14・G20 は `done`（Phase 1）、A12 は `done`（Phase 1・2）、A13 は `done`（Phase 1・2）、A15 は `done`（Phase 1・2）、B07 は `done`（Phase 1・2）、B08 は `done`（Phase 1・2・3）、C09 は `done`（Phase 1・2）、D07 は `done`（Phase 1・2）、E08 は `done`（Phase 1 の段 A–C と Phase 2。Windows を除く）、E12 は `done`（Phase 1 の段 A–D）、E14 は `done`（Phase 1・2・3）、F11 は `done`（Phase 1・2）、F12 は `done`（Phase 0・1。Phase 2 は実測で不要と判断）、C08・A16・A14 は `done`（Phase 1・2）、F13・F08 は `done`（Phase 1・2・3）、C10・D08・D09・E11・E13・E10 は `done`（Phase 1・2）、G16・G18 は `done`（Phase 1・2・3）、G17 は `done`（Phase 1・3。Phase 2 は実測で見送り）、G13 は `done`（Phase 1・2。Phase 3 の JIT は再検討して採用しない）、E09・F09 は `done`（Phase 1・2・3）、F10・C11 は `done`（Phase 1・2）、D10・D11・G15・G19 は `done`（Phase 1・2。2026-10-11、D-45）、ほかは `todo` です。第2期の 38 件はすべて `done` になりました。
- 調査時点はコミット `9012e92`。各チケットの「現状」は同時点のコード・文書・生成コードで確認しています。
- 第2期のチケットは設計の方向性と第 1 段階を示す計画です。独立レビューは未実施で、着手前に GUIDE §0 の手順 2 に従ってレビューします。
- 予約語・診断コード・std モジュールの割り当ては [GUIDE の D-30](GUIDE.md#d-30-第2期計画の仮割り当て未承認) に仮登録しています（未承認）。
- 言語の意味や既存の設計決定を変える提案（C08 の D-13 変更、A16 の `[T; N]` 再導入、C10 Phase 2 の参照カウント、D11 Phase 2 の static データ）は、着手前に人間の承認が必要です。C08・A16 は D-39、C10 は D-40、D11 Phase 2 は D-45 で承認済みです。

### 改善の方針

- AGENTS.md の原則を変えない。数値・評価順序・トラップ・所有権の意味を保ち、ハードウェア依存の経路には能力確認と明示的なエラーを持たせる。
- 新しいホスト機能（WASI、乱数 seed、非同期、GPU）は明示的な opt-in とし、既定の WASM の import なしを保つ（D-18）。
- 劣位の解消を名目に GC、例外による巻き戻し、暗黙の fast-math、黙った fallback を導入しない。
- 性能の改善は計測と生成コードの確認を先に行い、実装済みと計画を区別して文書に書く。
- 既定の出力を変えない。新しい機能を使わないプログラムの IR・import・ABI が同一であることを各チケットの受け入れ条件に含める。

### why-tsuzuri に記載された劣位と対応

| 比較対象 | 劣位点 | 対応チケット |
|---|---|---|
| C/C++ | ポインター・メモリ配置・allocator・任意の外部 ABI の制御の自由度 | E12, F13, A16, E11 |
| C/C++ | OS・デバイス・既存ライブラリとの接続にホスト実装が必要 | E08, E09, E11, E12 |
| C/C++ | 既存の C/C++ コードをそのまま取り込めない | E11, E12 |
| C/C++ | 対応プラットフォーム・最適化済みライブラリ・デバッガー・長期運用の実績 | G15（実装済み。Windows の x64 は G10 の job が実行して確かめた）, C11, F08, G16, G19 |
| C/C++ | GPU が実験段階 | F09 |
| C/C++ | 安全検査・所有値の複製・ホスト境界の変換のコスト | F12, A15, A16, E13 |
| Rust | 排他スライス（C08）、排他借用フィールド（A13）、レコード内の独立した複数 region（A12）は実装済み。要素単位の排他借用と region 間の outlives はない | C08, A13, A12 |
| Rust | Copy のコストモデル（配列・捕捉の深い複製）。複製の可視化（A15）と、ヒープを使わない固定長配列 `[T; N]`（A16）は実装済み | A15, A16, C10 |
| Rust | Cargo／crates.io・非同期 I/O・低水準 API・開発ツールの成熟度 | E10, B08, E12, F13, G12, G14, G18 |
| C#/F# | .NET の標準ライブラリ・NuGet・GUI／Web／DB・ファイル／ネットワーク API | E08, E09, E10, E13, D08, D09, C09 |
| C#/F# | GC に任せられる共有データ・循環構造 | C10, A14 |
| C#/F# | async／await、対話環境、IDE 支援 | B08, G13, G12, G20 |

### why-tsuzuri に記載のない劣位と対応

| 劣位点 | 比較の基準 | 対応チケット |
|---|---|---|
| native ホストへ組み込んだ関数のトラップでホストのプロセス全体が終了し、スタック枯渇は理由なしに異常終了する | Rust の `catch_unwind`、C# の例外 | E14 |
| WASM の線形メモリが stack・data・heap 合計 16 MiB に固定 | Rust／C++ の wasm32（最大 4 GiB） | F11 |
| 実行時多相がなく、異種コレクションを作れず、単相化のコードサイズと特殊化上限を避けられない | C++ の仮想関数、Rust の `dyn`、C# のインターフェース | A14 |
| 長さを型に含む値型の配列がない | C/C++ の `T[N]`、Rust の `[T; N]` | A16 |
| メモリ以外の資源を所有値として解放できない | Rust の `Drop`、C++ の RAII、C# の `IDisposable` | B07 |
| ハッシュ表がなく、Map の挿入・削除が O(n) | C# の `Dictionary`、Rust の `HashMap` | C09 |
| 文字列補間・書式指定・直列化・正規表現がない | C#/F#、Rust | D07, D08, D09 |
| 既存の C 関数を直接呼べず（`tsuzuri_host_` 名の shim が必要）、実行ファイルへホストのライブラリをリンクする CLI がない | C/C++、Rust の FFI | E12 |
| 関数内のエラーから回復しないため、一度に得られる診断が少ない | rustc、C# コンパイラ | G20 |
| 毎回の全体コンパイルと固定上限（特殊化 1,024、ソース 1 MiB など） | C/C++ の分割コンパイル、Rust の増分コンパイル | G17 |
| VS Code 拡張以外では LLVM・Clang・LLD の導入が必要 | rustup、.NET SDK | G14 |
| 利用者コードのベンチマーク・カバレッジ・プロパティテストがない | cargo bench、BenchmarkDotNet、coverlet | G18 |
| f16 が常にソフトウェア演算 | C/C++ の `_Float16` | D10 |
| コンパイル時評価の範囲が狭い | C++ の `constexpr`、Rust の `const fn` | D11 |
| 共有状態・パイプラインの並行プリミティブがない | C++、Rust、C# | F10 |
| ホストバインディングの生成と、ブラウザー向けの WASM threads glue がない | wasm-bindgen、Emscripten | E13 |
| 言語版・非推奨の管理と公開 API の差分検査がない | Rust の edition、C# の言語版 | G19 |

### 採用しない改善

| 候補 | 理由 |
|---|---|
| GC・サイクルコレクター | 所有権による決定的な解放という設計目標と矛盾する。循環は C10 の Arena／Handle と Weak で扱う |
| 例外と巻き戻し、`?` 演算子 | D-10 の方針。ホスト境界の失敗は E14 の opt-in 境界で返し、言語内の失敗は Maybe／Result で表す。2026-11-26 の [D-67](GUIDE.md#d-67-tsuzuri-だけで-macos-のデスクトップアプリを書くm01m22) で、Objective-C の例外を `Result<R, ObjC.Exception>` と宣言した呼び出しの地点だけで値に変えることを、D-10 の狭い解釈として認めた（[M05](_completed/M05-objc-exception-boundary.md)、2026-11-29 に出荷。境界は呼び出しの形ごとの `noinline` の補助関数で、巻き戻しの表はそこにしかない）。Tsuzuri のフレームの巻き戻しは入れない |
| 暗黙の fast-math・再結合、GPU・SIMD での黙った精度変更 | 数値の意味を変える。緩い演算は名前で区別した別 API にする（F09、C11） |
| `unsafe` ブロック・生ポインター型 | 安全性の目標と矛盾する。低水準の処理はホストに置き、E12 の不透明ハンドルと、2026-11-22 の [D-63](GUIDE.md#d-63-tsuzuri-だけで-win32-のアプリを書くe12-d13-の狭い改訂w01w30) に基づく型付きの `extern view`（[W24](_completed/W24-extern-view.md)、完了）・`extern interface`（[W25](_completed/W25-extern-interface-com.md)、完了）に限って許可する。2026-11-26 の [D-67](GUIDE.md#d-67-tsuzuri-だけで-macos-のデスクトップアプリを書くm01m22) で、同じ原則の下で Objective-C のための型付きの `extern class` などを足すことを決めた（`extern class`・`extern category`・`ObjC` と型付きのメッセージ送信は M01・M02 で実装済み（2026-11-27）。autorelease pool・例外境界・物体の出力引数・弱い参照は M05・M10・M23 で実装済み（2026-11-29）。`extern class export`・`extern protocol` と `ObjC.Block` は M03・M04 で実装済み（2026-11-30））。生ポインター型と `unsafe` は引き続き入れない |
| 利用者が境界検査を無効にするオプション・unchecked API | 安全性を下げる。検査のコストは F12 の証明と計測で減らす |
| .NET／JVM ランタイム互換、クラス継承、型プロバイダー | 言語の対象外（[対応状況（旧版）](https://github.com/tatsuya-midorikawa/tsuzuri-lang/blob/c82c13e1e3dd1f02f78694aa1d26d39b3f793504/_docs/feature-status.md)）。.NET からの利用は E13 のバインディングで行う。[D-67](GUIDE.md#d-67-tsuzuri-だけで-macos-のデスクトップアプリを書くm01m22) の `extern class`（[M01](_completed/M01-objc-class-types.md)、実装済み）は、ホストの Objective-C のクラスの階層を型の検査に写すだけで、Tsuzuri の型に継承は入れない（基底への暗黙の変換はなく、`ObjC.upcast` を書く） |
| GUI・Web フレームワークの同梱 | ホストの責務。E13 の生成 glue で既存のフレームワークと接続する |

## 一覧

### A. 型システム

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| A01 | [型適用とジェネリックなレコード](_completed/A01-generic-records.md) | P0 | L | – | done |
| A02 | [判別共用体（union）と列挙型](_completed/A02-union-types.md) | P0 | XL | A01 | done |
| A03 | [match の網羅性・到達不能節の検査](_completed/A03-match-exhaustiveness.md) | P0 | M | A02 | done |
| A04 | [再帰的なヒープ型（木・AST）](_completed/A04-recursive-types.md) | P1 | L | A02 | done |
| A05 | [型別名](_completed/A05-type-aliases.md) | P1 | S | (A01) | done |
| A06 | [型クラスの拡張（条件付きインスタンス・スーパークラス・デフォルトメソッド）](_completed/A06-typeclass-extensions.md) | P1 | L | A11, (A01) | done |
| A07 | [deriving（Eq／Ord／Display／Hash／Default の自動導出）](_completed/A07-deriving.md) | P1 | M | A11, A06, A02, D01 | done |
| A08 | [char（UTF-16）型と utf8char（Unicode スカラー）型](_completed/A08-char-type.md) | P1 | M | E02, (B01) | done |
| A09 | [名前付きライフタイムと借用フィールド](_completed/A09-named-lifetimes.md) | P2 | XL | – | done |
| A10 | [高階型（HKT）](_completed/A10-higher-kinded-types.md) | P3 | XL | A01, A06 | done |
| A11 | [比較演算の非消費化（Eq／Ord の借用シグネチャ）](_completed/A11-borrowed-comparisons.md) | P1 | M | – | done |
| A12 | [レコード内の独立した複数 region と region 付き関数値型](_completed/A12-multiple-regions.md) | P2 | XL | A09 | done |
| A13 | [排他借用フィールドと参照経由の更新](_completed/A13-exclusive-borrow-fields.md) | P2 | L | A12 | done |
| A14 | [型クラスによる動的ディスパッチ（dyn 値）](_completed/A14-dynamic-dispatch.md) | P2 | L | A06, (B07) | done |
| A15 | [暗黙の深いコピーの可視化](_completed/A15-copy-cost-visibility.md) | P2 | M | G03, (G12) | done |
| A16 | [固定長配列と const ジェネリクス](_completed/A16-fixed-arrays.md) | P2 | XL | A01, D06, (F04) | done |
| A17 | [暗黙の複製の除去（最終使用の move と所有する scrutinee の match 束縛の move）](_completed/A17-last-use-move.md) | P1 | L | A15 | done |
| A18 | [引数規約: 読み取りを既定にする（`own`、edition 2027）](_completed/A18-parameter-conventions.md) | P2 | XL | A15, G19, (A17) | done（Phase 1〜4、2026-10-24。[PR48](https://github.com/tatsuya-midorikawa/tsuzuri-lang/pull/48)、未マージ） |
| A19 | [純粋関数 `pure def`（副作用のない関数を署名で保証。引数は共有借用か `own`）](_completed/A19-pure-functions.md) | P2 | L | D11, A15, B07, F10, C10, (A17) | done（全 Phase） |
| A20 | [効果の要約と検査付き関数属性（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）](_completed/A20-effect-summary-and-checked-attributes.md) | P1 | XL | (A19), (G22) | done（全 Phase） |
| A21 | [契約 `@requires`／`@ensures`（off／check／test／prove）](_completed/A21-contracts-requires-ensures.md) | P2 | XL | A19, (A20), (G22) | done（全 Phase） |
| A22 | [edition 2027 の正準形（`..<`／`..=`・接尾辞・借用の表記・旧ラムダ）と移行](_completed/A22-edition-2027-canonical-forms.md) | P1 | L | (G22), (G24) | done（全 Phase） |
| A23 | [整数の折り返しの意図（`Int.wrapping_*`・`--overflow-report`・`tsuzuri test` の既定）](_completed/A23-integer-overflow-intent.md) | P2 | L | PR02, (G22) | done（全 Phase） |
| A24 | [匿名共用体 `(A \| B)`（型で区別する共用体・期待型での注入・型テストのパターン `:?`）](_completed/A24-anonymous-unions.md) | P1 | L | A02, A03, A05 | done（宣言なしの `(i64 \| string)` を、edition 2026 と 2027 の両方で型を書ける位置に書ける。要素は平らにして正準順序に並べ、順序と入れ子は型を変えない（2〜32 個。型変数・区別できない要素・重複は `E1041`、借用は `E1013`、33 個以上は `E1017`）。期待型が匿名共用体の位置（注釈・結果・引数とパイプ・フィールド・ペイロード・リテラルの要素・腕）で、要素の型の値にタグを付けて包む（リテラル・ラムダ・`Dyn.of` は形で要素を選び、曖昧なら `E1041`、要素でなければ `E1003`）。`:? T as x` で取り出し、`match` は `missing: :? bool` と修正案で網羅性を検査する。表現は要素数ごとに合成した総称の union の具体化（`$anonymous.Union$n`）で、合成した名前は診断・hover・doc・kg・api-diff・find・デバッガーに出ない。共用体どうしの変換は A25 が、組み込みの `Eq`・`Ord`・`Hash`・`Display`・`Encode`・`Decode` は A26 が足した。利用者のインスタンスは書けない（`E1041`）。匿名共用体を書かないプログラムの IR・診断・kg・doc・api-diff の出力は変わらない） |
| A25 | [匿名共用体どうしの変換（部分集合からの拡大と `:? (A \| B)` の絞り込み）](_completed/A25-anonymous-union-conversions.md) | P2 | M | A24 | done（期待型が匿名共用体 `U` の位置（注入と同じ位置）で、要素がすべて `U` にあり要素の数が少ない匿名共用体 `V` の値を、タグを付け替えて `U` の値にする（拡大。`U` にない要素と、要素の多い値は `E1003` の `anonymous_union_not_subset`、2 つ以上の要素と合いうる要素は `E1041`。参照 `ref V`・入れ物や関数の中・演算子の被演算子は拡大しない）。型テストに匿名共用体を書ける（`:? (A \| B)`。網羅性は要素ごとの型テストの OR）。`as x` は `(A \| B)` の値を束縛し、所有する値からはペイロードを move する（要素がすべて Copy なら複製し、照合した値を残す）。借用した値とガードのある腕では、要素がすべて Copy のときだけ複製して作り、そうでなければ `E1041` の `type_test_narrow_borrowed`。すべての要素を並べた `:? U as x` は値そのものを束縛する。kind `type_test_union` は出なくなった。新しい型付き IR はなく、検査器が作るのと同じ形の `match` で作り、再帰しない匿名共用体では確保しない） |
| A26 | [匿名共用体の型クラス（`Eq`・`Ord`・`Hash`・`Display`）と JSON（`Encode`・`Decode`）](_completed/A26-anonymous-union-classes.md) | P2 | M | A24, A06, A07 | done（匿名共用体は、要素がすべてそのクラスを持てば、タプルと同じ組み込みの `Eq`・`Ord`・`Hash`・`Display` を持つ。`==` は同じ要素でペイロードが等しいとき、`<` などは要素の正準順序（表示の順。書いた順ではない）の次にペイロード、`Hash` は名前付きの union の導出と同じ列、`Display` はペイロードだけ（入れ物の中の文字列は引用符付き）。`HashMap`・`HashSet`・`Map`・`Set` のキー、`deriving` のある型のフィールド、`dyn Display`・`dyn Encode` に使える。JSON では `Encode` がペイロードの JSON をタグなしで書き、`Decode` は JSON の値の種類（boolean・number・string・array・object）で要素を選ぶ。要素が読む種類が重なる型（`(i64 \| f64)`、`(Map<i64, string> \| [i64])`）と、種類が決まらない要素（`Maybe`・名前付きの union・`Json.Value`・手書きの `Decode` を持つ型）を持つ型は `Decode` を持たず、理由を言う `E1025`（`anonymous_union_decode_overlap`）。どの要素も読まない JSON は `json: expected number or string` の形の `Json.Error`。`Default`・`Format`・`Arbitrary` と利用者のインスタンスはない。本体は Specializer が作る型付き IR の関数で、LLVM の生成・std・ランタイムは変えていない） |
| A27 | [結果の型が未定の呼び出しを `ref T` の引数へ直接渡すと、結果を `ref T` と推測して `E1003` になる（`id (Owned.call (ref next) input)`）](_completed/A27-call-argument-reference-hint.md) | P1 | M | A18, D14 | done（引数が結果を値に決める呼び出し（`Owned.call`・ラムダ・`Array.get 0 xs`・`Maybe.get m`）は `ref T` の引数へ一時値として貸す。推測は結果を見うる引数の直前か最後の引数の後まで待つ。`Parallel.map`・`map_ref`・`reduce` の入力の一時値も build できる。通り抜けの形（`Text.trim`・`id (id x)`）と、引数に呼び出しやリテラルを直接書く形（`id (Array.get 0 [a, b])`）は今までどおり） |
| A28 | [関数を含む型の呼び出し結果が `ref` 引数の借用をすべて持つとみなされる（`HashMap.remove` と、関数の `Arc` の `Arc.share` が誤って `E1013`）](_completed/A28-function-results-retain-ref-arguments.md) | P1 | M | C09, TZ02 | done（A28 の時点では、借用を持ちうる値を `Array.write`（とそれで書き込む std の関数）や `SyncMap.__replace` で格納する所がプログラムのどこにもないときだけ効いた（1 つでもあればプログラム全体で以前の規則。A31 がその格納を追跡し、この条件と、特殊化した本文での排他借用の除外を外した）。関数値など、借用を関数の環境にだけ持ちうる結果の直接の完全適用は、callee の本文が結果に入れうる引数の借用だけを持つ（特殊化ごとの最小不動点）。`Rc`/`Arc` の `share`・`downgrade`・`upgrade` は `shared` の借用ではなく中身の借用（の写し）を持つ（`shared` の値が呼び出し元の loan を持つ引数・捕捉から来たときは `shared` の借用のまま）。パイプラインで完成する呼び出しも同じ。参照を含む結果はシグネチャのまま。本体が書き込める場所（排他借用、借用を持ちうる値の `Mutex` などの共有セル、それらを引数・結果に持つ関数値）をほかのコードへ渡す関数と、借用を持ちうる値を本体の見えないコード（名前付き関数でない関数値の呼び出し、dyn のメソッド、`Owned.call`、コールバックを実行する組み込み関数、そうした呼び出しをする関数）へ渡す関数は事実も読み通しも使わず（その中で作るラムダも、そうしたラムダを作る関数も同じ）以前の規則のまま。追跡されない格納をしうる `Drop.drop` があるプログラムでは、破棄でコードを実行しうる値が持つ引数の借用を結果に残し、そうした値を破棄する本体は読み通さない（これらの局所の除外は、プログラム全体の条件に重ねて残す。`Array.write` や lock のコールバックの書き込みを追跡しない以前からの穴 A31 を広げないため）） |
| A29 | [印を持つ dyn 型を型引数にした組み込み関数の LLVM シンボルが不正になる（`Channel<dyn (C, Send)>` がビルドできない）](_completed/A29-dyn-marker-builtin-symbols.md) | P1 | S | A14, TZ03 | done（組み込み関数の引用符なしのシンボルは dyn 型の印の `+` を `$P` と綴る。`Channel<dyn (C, Send)>`・`Vec<dyn (C, Copy)>`・`dyn C {r}` の `Vec` が native と WebAssembly でビルドできる。型の綴りは純粋な関数型を `pure.fn[…]` と綴り、`Box<i64 -> i64>` と `Box<pure (i64 -> i64)>` の型名・組み込み関数の具体化が衝突しない。引数規約だけが違う関数型は生成コード上の 1 つの型（`codegen_identity`）で、型名・具体化・vtable・helper・ユーザーの drop を共有する。型引数に印も純粋な関数型も持たないプログラムの綴りは変わらず、引数規約を持つ関数型を型引数に持つプログラムでは定義の並びが変わることがある） |
| A30 | [借用を持つ関数値から `Owned.function` を作れてしまい、`Routine.go` などで解放後の読み出しになる](_completed/A30-owned-function-from-borrowing-value.md) | P0 | S | TZ02, TZ05, TZ06 | done（`Owned.function` は借用を持つ関数値（変数・部分適用・引数・借用を持つ関数値を捕捉したラムダ）を `E1013` で拒否する。パイプラインは同じ検査、関数値にすると `must_apply_directly`。`own Owned.Function` の引数は借用を持たず、所有のラムダや tzroutine で捕捉できる。`Owned.call` を 2 つの引数に直接適用した結果（`x \|> Owned.call (ref f)` を含む）は所有関数値を借用しない。`Owned.call` から作った関数値を通した結果は借用したまま） |
| A31 | [`Array.write` と、それで書き込む std の関数が、書き込んだ値の借用を書き込み先の持ち主に残さない（借用元の解放後に読める）](_completed/A31-in-place-writes-keep-stored-borrows.md) | P0 | L | A13, A28 | done（`Array.write`・`SyncMap.__replace`・`Vec.push_mut` と、それで書き込む std・利用者の関数（generic な関数の具体化、`MatrixView.write` などを含む）の呼び出しは、`arr[i] = v` と同じく、書き込んだ値の借用を書き込み先の持ち主（`MatrixView.Mut` の窓なら窓が借りる配列、lock のコールバックならロック）に残す。特殊化した本文から求めた書き込みの事実（引数の値か参照先の中身が、どの引数の書き込み先へ入りうるか、関数値の引数をどう呼ぶか）を A28 の事実と合同の最小不動点で求め、直接の呼び出し・パイプライン・部分適用・コールバック・関数値の引数（edition 2027 の読み取りの仮引数も）で当てはめる。本体の見えない関数値の呼び出しは、関数値と引数の借用を引数の書き込み先のすべてへ残し、環境へ書き込む関数値を作るプログラムでは、そうした関数値でありうる型の関数値の環境の先へも、その関数値がセルを所有するプログラムでは、そうした関数値を持ちうる型かセルに届く型のすべての局所値へも残す（第 1 回〜第 9 回のレビュー対応。不変な局所値に束縛したラムダ・部分適用とその配列・レコードのリテラル、dyn のメソッド（dyn 値の場所はメソッドが書き込みうるときだけ書き込み先）、演算子の instance、`Owned.call`、`Seq.next` が実行する step 関数、破棄される一時値にも事実を当てはめ、値の破棄が実行する `drop` がセルを所有する関数値へ渡すものも残す。値の出どころからセルを所有する関数値を持ちえないと分かる値は、型が同じでも数えない（`match` のパターンで取り出した値は照合した値の出どころ、`mut` の仮引数は追えない値））。局所値の借用を `ref mut` の引数や呼び出し元のセルへ書き込むと書き込みの位置で `E1013`（`store_local_borrow_through_reference`。`Drop.drop` が書き込む値を束縛する所も）。局所の `Rc`・`Arc` の共有を呼び出し元のデータやセルを所有する関数値へ渡した後でブロックのセルへ書き込む借用もそこへ書き込んだものとし、型注釈・パターンを書いたラムダの仮引数や仮引数のフィールドの呼び出しは呼び出し元の実引数のその部分で、共有参照の先を照合したパターンの変数の借用は照合した値の借用として検査する。書き込める仮引数の先の借用を呼び出し元へ書き込んだ後の、その仮引数を通した借用した場所に届く書き込みは `E1014`（別のフィールドへの書き込みは受理）、関数値の仮引数へ渡した後に書き込むなら、受け取った値を残す関数値を渡す呼び出しが `E1013`。借用を読みうる `drop` を実行する値が同じブロックで後に宣言した変数の借用を持つと `E1013`（破棄の順序、第 6 回。一部の経路でだけムーブした値と、`break`・`continue`・例外で抜ける位置も、第 7 回。後に宣言した仮引数の借用を持つ仮引数も、第 8 回。`match` の腕のパターンの変数、後に作った一時値（か自分自身）に借用を保持させる一時値、自分の部分の借用を持つ値（`self_referential_store`）も、第 9 回）。値で受け取った仮引数の中のセルは関数が所有するものとして扱う（第 9 回）。これらの破棄の順序の検査は、どの記憶域にも 1 つの規則（借用を読みうる `drop` を実行する値は、より後に破棄される値か、読みうる部分より後に破棄される自分の部分の借用しか持てない）で判定し、呼び出し先が関数値へ渡す値は呼び出し先から見た型で数える。`ref mut` の仮引数の先の部分の借用を同じ先へ書き込む関数は、どう呼んでも（`ref mut` の変数、中継する関数、関数値の仮引数、本体の見えない関数値も）呼び出し元の値に自分の部分の借用を残す（第 9 回の後）。持ち上げたラムダの捕捉は関数値の環境のもの（`Owned.function` のラムダが捕捉したセルへの書き込みは環境に残る）、呼び出し先が借用した部分だけを呼び出し元に残し、値全体の代入は古い値の自分の部分の借用とともに古い値を解放する、ビューの先は配列の要素、`Rc`・`Arc` のブロックの中は値の部分の順序、呼び出し先がそのまま渡す引数は呼び出し元の実引数、本体の見えない関数値は `ref T`・`ref mut T` でもプログラムの関数が同じ型へする書き込みだけをする（第 10 回）。借用を読みうる `drop` を実行する値は、借用する変数が後で持つ借用（ロックのコールバックがそのセルへ書き込んだもの）も読みうるものとして数え、値全体の代入・`deref p = v`・ほかの部分が借用を持ちえないフィールドの代入は古い値の自分の部分の借用を終わらせて変数を使えるままにし、`ref mut`・`ref` の変数やパイプラインを通した呼び出しは借用した部分の共有の借用だけを残し、`Rc.share (ref rc)` を束縛した変数を通した借用は同じブロックの部分、関数値へ渡した仮引数の先の部分は部分のまま（第 11 回）。参照が複数の値のどれかを指しうる呼び出し（`target (if c then ref a else ref b)`）は値ごとに自分の部分の借用だけを残し、`ref mut` で貸した共有はブロックの持ち主でなくなり、`deref p = v` は写し・共有のブロック・`Drop.drop` の書き込みに残りうる自己の借用を終わらせず（`E1014`）、`Rc` の代入は共有を通したブロックの自己の借用も終わらせる（第 12 回、最終。残る穴と保守的な制限は [A33](_completed/A33-remaining-store-soundness-holes.md)）。ロックのコールバックが中身の借用をコールバックの外へ残すと `E1013`（`mutex_result_retains_borrow`、第 8 回）。書き込んだ借用を返す closed の関数は closed を取り消す。A28 のプログラム全体の条件・パイプラインの closed の門・排他参照の lends を外し、セルを渡す本文の読み通しの禁止、見えないコードの除外、`drops_store`、推論の段で書き込みうる本文が書き込める場所を渡すときの以前の規則は残す） |
| A32 | [規約 `[Read]`・`[Mut]` の関数型が期待される位置へ、引数を `ref T`・`ref mut T` と注釈したラムダを直接書くと `E1003` になる（`if n > 0 then text_length else \(text: ref string) -> …`）](_completed/A32-annotated-reference-lambda-under-conventions.md) | P2 | S | A18 | done（規約 `[Read]`・`[Mut]` を持つ関数型（edition 2027 の既定の読み取りと `mut T`、2026 の `pure def` の読み取り）が期待される位置（`if`・`match` の枝、ジェネリックなレコード、`Vec.push` など）へ直接書いたラムダと、`def` の右辺のラムダは、引数のパターンの最上位が参照の型の注釈（`\(text: ref string)`、`\(counter: ref mut Counter)`、参照の型の別名、`(_: ref T)`、`((a, b): ref (A * B))`）なら、その引数を値 view にせず注釈のとおり参照として束縛する（`let` で束縛したラムダと同じ型と生成コード）。参照先の型が推論中の型・参照・型適用のとき（`def inspect :: 'a -> i64` の値と並べた `if` の `ref ?t`、要素型が先に `ref (ref T)` に決まった `Vec`）は従来どおり値 view と比べるので、今まで受理していたプログラムの型・診断・IR は変わらない（`tests/fixtures`・`examples` の IR は byte 単位で同じ）。注釈の無い引数・値の型の注釈・分解するパターンは従来どおり値 view。規約の無い値の引数への参照の注釈（`apply (\(text: ref string) -> …)`、外側のラムダの引数だけを `def` が受け取る `\(a: ref string) -> \(b: ref string) -> …` の内側）は `E1003` のまま） |
| A33 | [格納と破棄の順序の検査に残る穴と保守的な制限を、記憶域の寿命と破棄の順序の 1 つのモデルで直す](_completed/A33-remaining-store-soundness-holes.md) | P0 | XL | A31 | done（`E::Interpolated` の `Format` 補間引数伝播、`ref r2 |> Rc.share` のブロック共有追跡、`keep_for_drop` の重複排除、および A34 との合同検証を実装） |
| A34 | [`main` が受理する安全なプログラムを、A31 の格納と破棄の順序の検査が `E1013`・`E1014` で拒否する（フィールドや要素の `Rc.get` を束縛した変数、受け取った関数値を持つ値の破棄、書き込む部分の側の参照の変数、使い終えた共有の型の判定、`Rc.get (ref r)` の持ち主、参照の仮引数から作った共有、ループの中の置き換えの後の写し、セルへ書き込んだ複数 region のレコード）か、検査が収束せず `E1017` で打ち切る（参照の仮引数の先の借用をセルを所有する関数値へ渡すループ）](_completed/A34-store-check-safe-rejections.md) | P1 | L | A31 | done（9 項目すべて — `rcgetpart`・`fvdrop`・`refsrc`・`sharetype`・`rcgetowner`・`shareparam`・`replcopy`・`cellslots`・`loopplace` — の安全な形を受理しつつ対応する不安全な双子を引き続き拒否） |
| A35 | [実際のプログラムの収束するループの借用の増え方が A31 のループの打ち切り（`LoanGrowth`）の上限に近づいたら、テストを失敗させる（収束したループの増え方の統計をテストだけに見せ、`tests/` のプログラム・`examples/`・std の例の最大を、増え方の連続の上限の 1/2 と比べる。`LOOP_GROWING_LARGE` の借用の数は 1/8 で数える）](_completed/A35-loop-growth-margin-check.md) | P2 | M | A31 | done |
| A36 | [edition 2027 で、ペイロードを持つジェネリックな複数ケースのアクティブパターンを誤って拒否する](_completed/A36-active-result-default-reads.md) | P2 | S | G44 | done（関数本体の引数の準備を `bind_function_parameters` にまとめ、複数ケースのアクティブパターンの結果の推論でも使う。`pure def` の形も直った。非 Copy の入力をそのままペイロードにするときは、関数本体と同じく `Copy` か `ref 'a` が要る） |
| A37 | [`Index` が土台の場所を借りないため、一時値の土台の窓が解放後のメモリを読み、`Tensor.Mut` から取った窓が書き込み中も生きる不具合の修正](_completed/A37-index-base-place-borrow.md) | P0 | M | – | done（土台を借りる `Index` を場所の共有借用で下げ、一時値の土台は中身だけを返す `returns_contents` 以外 `E1013`。`Index`/`IndexMut`・1 引数算術クラスの orphan 規則 `E1016` `orphan_instance` と利用者位置での std 重なり報告を追加） |
| A38 | [添字の評価順を組み込みの添字にそろえる（土台、キーの成分を左から右。`IndexMut` の `=` は右辺が先）](_completed/A38-index-evaluation-order.md) | P0 | M | A37 | done（全 `Index` の評価順を「土台 → キー左から右」に統一し、キー評価中は土台に共有ガード（競合は `E1014`）、`IndexMut` の `=` は右辺先行に統一） |
| A39 | [レコードのフィールドの経路の排他借用（`ref mut b.f`・`ref mut b.data[a..b]`。edition 2027 以降）](_completed/A39-field-exclusive-borrow.md) | P1 | M | – | done（edition 2027+ で `Drop` 境界や共有参照を跨がない可変レコードのフィールド経路の排他借用・排他スライス・`IndexMut` を解禁） |
| A40 | [演算子の被演算子に参照 `ref T`・`ref mut T`（edition 2027 の読み取り引数を含む）を直接書けるようにする](_completed/A40-reference-operands.md) | P1 | M | – | done（参照先の頭が既知で既存経路が `E1003`/`E1005` のとき 1 段だけ参照を外し、借用演算子は再借用・値演算子は `deref`（`string` の `+` はゼロ追加確保のフレームスライス）で解決） |
| A41 | [固定長配列 `[T; N]` から排他スライス `ref mut [T..]` への変換](_completed/A41-fixed-array-mutable-slice.md) | P2 | M | A16, C08, A39 | done（2026-12-08。`let mut` / `ref mut` 固定長配列 `[T; N]` に対する `ref mut arr[a..b]` 範囲スライスおよび `ref mut [T..]` 引数位置での暗黙・明示スライス変換） |
| A42 | [`ref mut` 共用体（`union`）の `match` における可変ペイロード束縛](_completed/A42-mutable-union-match-binding.md) | P2 | M | A02, A13, A39 | done |
| A43 | [部分ムーブ済みレコードに対するレコード更新構文 `{ r with f = v }` の受理](_completed/A43-partial-move-record-update.md) | P2 | S | C05, A17, (B07) | done（2026-12-09。部分ムーブ済みフィールドをすべて上書きする `{ r with ... }` を受理し、未ムーブの上書き対象フィールドのみ旧値を解放） |
| A44 | [バイト列リテラル `"..."B` のパターン対応・静的定数化とスライス残りパターン `[head, ..rest]`](_completed/A44-byte-string-and-slice-rest-patterns.md) | P2 | M | A03, C03, (D06) | done（2026-12-09。`"..."B` バイト列リテラル（式・パターン・`.rodata` 静的定数化）および配列・スライスの残りパターン `[head, ..rest, tail]`・網羅性検査） |
| A45 | [固定長配列 `[T; N]` の長さへの定数式対応と `1,024` 要素上限のバイト基準化](_completed/A45-fixed-array-const-expr-length-and-byte-limit.md) | P2 | M | A16, D06, (D11) | done（2026-12-09。`[T; <const-expr>]` のコンパイル時定数式評価と固定長配列上限のバイト基準化（65,536 B / 65,536 要素）） |
| A46 | [共用体（`union`）宣言への名前付き region 対応によるゼロコピー値表現](_completed/A46-union-named-regions.md) | P1 | L | A02, A09, A12, A31 | done（2026-12-08。`union Name<'a, { r, s }>` の名前付きリージョン・排他リージョン・対象リージョン分割とゼロ確保・PM01 niche レイアウト維持） |
| A47 | [関数呼び出し引数における 2 段階借用（Two-Phase Borrows）](_completed/A47-two-phase-borrows-in-call-arguments.md) | P2 | L | A13, A31, A38 | done（2026-12-08。完全適用呼び出し実引数位置の `ref mut <place>` 予約→活性化 `OWN-035`、後続引数での一時共有読み取り解禁と生存競合・二重変更 `E1014` 拒否） |
| A48 | [明示的共有借用 `ref <rvalue>` に対する文末寿命一時スロットへの自動昇格](_completed/A48-explicit-ref-rvalue-temporary-lifetime.md) | P2 | S | A27, D13, A37 | done（2026-12-08。非プレース `ref <rvalue>` の文末寿命一時スロット自動昇格 `OWN-034`、逆順 `Drop` 解放と脱出 `E1013` 拒否） |
| A49 | [関数のコンパイル時定数パラメータ特殊化（Const Generics の関数・`bool` 対応）](_completed/A49-const-generic-function-specialization.md) | P2 | L | A16, D06, (A45) | done（2026-12-09。`def f<const N: i64, const B: bool>`・ターボフィッシュ `f::<4, true>`・単相化での定数置換と定数分岐刈り込み） |
| A50 | [整数基底の型安全なビットパック値型（`packed record`）](_completed/A50-bit-packed-integer-records.md) | P3 | M | D04, A07, (D23) | done（2026-12-09。`@packed(U)` スカラー表現レコード・LSB 算術ビット配置・符号付き 2 の補数抽出・`as U`／`as Packed` 変換・`const def`・LSP ホバー） |
| A51 | [配列・排他スライス・固定長配列の要素単位排他借用（`Array.at_mut`・`Array.try_at_mut` および `ref mut arr[i]`）](_completed/A51-array-element-exclusive-borrow-and-at-mut.md) | P1 | M | C08, A31, A39, (A41) | done（2026-12-09。`Array.at_mut`・`Array.try_at_mut` および配列・排他スライス・固定長配列に対する `ref mut arr[i]` 要素単位排他借用） |
| A52 | [同期・非エスケープコールバック引数（`Array.update`・`Mutex.with_lock` 等）における排他借用 `ref mut` 捕捉の解禁](_completed/A52-scoped-callback-exclusive-borrow-capture.md) | P2 | L | A13, A31, TZ06, (PR27) | done（2026-12-08。Phase 1 同期組み込み＋Phase 2 非エスケープ直列コールバック引数でのゼロ確保 `ref mut` / `let mut` 捕捉 `OWN-036`） |
| A53 | [入口のコード（トップレベル）で使い終えた排他スライスの借用が、結果の値まで生き続ける誤検出（`E1014`）](_completed/A53-top-level-view-borrow-outlives-last-use.md) | P2 | S〜M | A17, A31 | done |
| A54 | [`Rc` / `Arc` の後置読み取り自動参照外し（`autoderef`）と循環弱参照構築 `new_cyclic`](_completed/A54-rc-arc-autoderef-and-new-cyclic.md) | P1 | M | C10, C24 | done（2026-12-10。読み取り後置射影 `.field`・`.length`・`[index]`・共有スライスでの `Rc` / `Arc` ゼロ確保自動参照外し、および `Rc.new_cyclic`・`Arc.new_cyclic` を実装） |
| A55 | [`Maybe` オプショナル連鎖（`?.`・`?[`）と `Arena` 宣言的循環構築ブロック（`Arena.cyclic`）](_completed/A55-optional-chaining-and-arena-cyclic-sugar.md) | P1 | L | C24, A54 | done（2026-12-10。空白ゼロ隣接の後置オプショナル射影 `?.field`・オプショナル添字 `?[key]` および排他借用付き一括先行予約・格納の `Arena.cyclic` 構文糖衣を実装） |
| A56 | [後置ルックアップ演算子（`key@[container]`・`key?@[container]`）](_completed/A56-postfix-at-lookup-operators.md) | P1 | M | C10, NC18, NC20, C24, A55 | done（2026-12-10。空白ゼロ隣接の後置ルックアップ `key@[container]`・`key?@[container]`（キー先行の評価、プレース代入・借用、`None` 短絡）を実装。評価順を保てない、副作用を伴う非単純コンテナへの書き込み・借用は `E1005`（`postfix_at_place_order`）） |
| A57 | [オプショナルパイプライン演算子（`\|?>`）とパイプトピックプレースホルダー（`$`）](_completed/A57-optional-pipe-and-pipe-topic.md) | P1 | M | B01, B02, A31, A55 | done（2026-12-10。`Maybe` 短絡パイプライン `\|?>`（自動平坦化・行頭継続）と、`\|>`・`\|?>` の右辺のトピック `$`（左辺の 1 回評価、入れ子の遮蔽。パイプ外は `E1005` `pipe_topic_outside_pipeline`）を実装） |
| A58 | [パイプライン（`\|>` の `$` 段および `\|?>`）が、左辺の不変の場所をムーブせずにその場所として扱う](_completed/A58-pipe-topic-borrows-immutable-place.md) | P2 | S | A57 | done（2026-12-10。`\|>` の場所の段を `Rc`・`Arc`・不変 `ref mut` まで拡張し、`\|?>` の `borrowed` ビュー借用と所有不変 `Maybe<T>` ペイロード場所展開、および `ElidedExpr` による LSP ホバー・補完保全（GA02）を実装） |
| A59 | [パイプトピック `$` を使う段が、左辺の不変の場所をムーブせずに、その場所として扱う](_completed/A59-pipe-topic-borrows-immutable-place.md) | P2 | S | A57 | done（2026-12-10。A58 として起票した時点（PR #281）の仕様の実装。A58 の番号は別端末のチケットが使うので、実装の記録を A59 とした。右辺が `$` を含み、左辺が不変の場所で非 `Copy` の `|>` の段は、束縛せずに、`$` をその場所として検査する（`s |> f $ y` は `f s y` と同じ）。意味の変更は、破棄の時点と、フィールドの場所をラムダ式が捕捉する場合の根の変数の捕捉の 2 点。`|?>` と、より広い場所は A58） |
| A60 | [ゼロコスト・リファインメント型（篩型 `{ v: T \| P }`・`@newtype`）と静的篩契約（`@refines`／`@returns`）](_completed/A60-zero-cost-refinement-types-and-static-contracts.md) | P1 | XL | A20, A21, A45, A49 | done（2026-12-26。Phase 1〜4 完了: 透過リファインメント型 `{ v: T \| P }`・名目的 `@newtype` と随伴 4 関数・静的契約 `@refines`／`@returns`・内蔵決定論的ソルバー・単一単相化と 0 命令消去・`@no_trap` 免除・除算/`@checked` 分岐除去・`Maybe<@newtype>` 4B 整数ニッチ・`TSUZURI_RANGE_FLAGS=audit` 監査） |

### B. エラー処理・制御

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| B01 | [Maybe／Result 標準型](_completed/B01-option-result.md) | P0 | M | A02, E02 | done |
| B02 | [Maybe／Result ビルダーによる早期伝播](_completed/B02-result-propagation.md) | P1 | M | B01 | done |
| B03 | [break／continue](_completed/B03-break-continue.md) | P1 | M | – | done |
| B04 | [アクティブパターンの拡張（Maybe 返却・複数ケース）](_completed/B04-active-pattern-extensions.md) | P1 | M | B01, A02 | done |
| B05 | [コンピュテーション式の拡張（match!／and!／use／try）](_completed/B05-computation-expression-extensions.md) | P2 | M | (B01) | done |
| B06 | [タスクのキャンセルと失敗の伝播](_completed/B06-task-cancellation.md) | P3 | L | B01, F01 | done |
| B07 | [ユーザー定義の解放処理（Drop）とリソース型](_completed/B07-user-drop.md) | P1 | L | A06 | done |
| B08 | [非同期計算（Async）とホスト駆動の実行](_completed/B08-async.md) | P3 | XL | B05, B07, (E08), (E13) | done |
| B09 | [ローカルな再帰関数（let rec）](_completed/B09-local-let-rec.md) | P2 | L | – | done |
| B10 | [トラップのバックトレースとクラッシュレポート、純粋関数の失敗の閉じ込め（`Domain`）](_completed/B10-trap-backtrace-and-domains.md) | P2 | XL | E14, (A19) | done（全 Phase） |
| B11 | [通常関数での早期リターン（構造的な早期脱出）](_completed/B11-function-early-return.md) | P2 | M | B03, B07 | done（2026-12-09。通常関数・ラムダ内の語彙的早期リターン `return [expr]`、発散型推論・逆順 `Drop` 解放・`@ensures` 合流・コンピュテーション式境界分離） |
| B12 | [`IO { ... }` コンピュテーション式内の `while` / `for` における可変ローカル更新の解禁](_completed/B12-io-builder-mutable-loops.md) | P2 | M | B05, A31 | done（2026-12-07。標準 `std::IO` に一意解決される明示 `IO { ... }`／`std::IO { ... }` を単一サンク `IO.thunk (\_ -> ...)` 内の直接制御フローへ下降し、内部 `let mut` ローカルの `while`／`for` 更新・`ref mut` 借用・`break`／`continue` を解禁。複数回実行の独立フレーム状態と外側捕捉規則を保持） |
| B13 | [`Maybe<'a>` と `Result<'a, 'e>` の標準型クラスインスタンス（`Eq`・`Ord`・`Display`・`Hash`・`Default`）](_completed/B13-maybe-result-standard-instances.md) | P1 | S | B01, A06, A07, D01 | done（2026-12-07。std の `deriving` で `Eq`・`Ord`・`Display`・`Hash` と `Maybe` の `Default` を提供） |
| B14 | [既存の可変プレース群へのタプル一括代入 `(a, b) = expr`](_completed/B14-tuple-destructuring-assignment.md) | P2 | M | NS04, A38, B07 | done（2026-12-09。可変ローカル・フィールド・`deref`・`IndexMut`・ワイルドカード・ネストタプルへの一括代入 `(a, b) = expr`、右辺先行評価と重複プレース排他検査） |
| B15 | [発散 `else` を伴うガード束縛構文 `let <pattern> = <expr> else <diverging_expr>`](_completed/B15-let-else-diverging-guard-binding.md) | P1 | M | B11, NS04, NS06 | done（2026-12-09。ブロック内 `let <pattern> = <expr> else <diverging_expr>`・2 アーム `Match` 下降・発散性検証 `E1003`・反駁不可能パターン警告 `W1003`） |
| B16 | [引数を直接パターン照合する無名ケース関数糖衣（`\match \| ...`）](_completed/B16-shorthand-match-lambda.md) | P3 | S | A02, A03, (A32) | done |
| B17 | [条件付きパターン束縛ループ `while let <pattern> = <expr> [when <guard>] do <body>`](_completed/B17-while-let-conditional-loop.md) | P2 | M | NS06, B03, (G03) | done（2026-12-09。式・コンピュテーション式双方の `while let ... [when ...] do ...` と反駁不可能パターン・未更新条件 `W1003` 警告） |

### C. コレクション・データ

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| C01 | [所有権に基づく関数的更新（一意所有時は in-place）](_completed/C01-consuming-update.md) | P1 | M | E02 | done |
| C02 | [伸縮可能な配列 Vec](_completed/C02-growable-vec.md) | P1 | L | E02, C01, B01 | done |
| C03 | [スライス（`&xs[a..b]`）](_completed/C03-slices.md) | P1 | L | – | done |
| C04 | [配列の一括操作 API](_completed/C04-bulk-array-api.md) | P1 | M | A11, E02, C03, B01 | done |
| C05 | [レコードのコピーと更新 `{ p with x = … }`](_completed/C05-record-update-syntax.md) | P1 | S | (A01) | done |
| C06 | [Map／Set](_completed/C06-map-set.md) | P2 | L | A11, A02, A06, A07, C02, B01 | done |
| C07 | [ユーザー定義の反復プロトコル](_completed/C07-iteration-protocol.md) | P2 | L | B01, A06 | done |
| C08 | [可変スライスと要素のその場更新](_completed/C08-mutable-slices.md) | P2 | L | C03, (A13) | done |
| C09 | [HashMap／HashSet](_completed/C09-hash-map.md) | P1 | M | A07, C02, C06 | done |
| C10 | [共有所有と循環構造（Arena・Handle・Rc／Arc）](_completed/C10-shared-ownership.md) | P2 | XL | C02, (B07), (F10) | done |
| C11 | [多次元配列と数値カーネル](_completed/C11-multidimensional-arrays.md) | P3 | L | A16, F02, F04, (C08), (F08) | done（Phase 1・2） |
| C12 | [`Map`／`Set` の更新を対数時間に近づける（チャンク化したソート配列）](_completed/C12-ordered-map-set-chunked.md) | P1 | M | – | done（Phase 1・2、2026-10-23） |
| C13 | [`Array.blit`・`Array.fill` の `memcpy`/`memset` 直接下降と同一配列内コピー `Array.copy_within`](_completed/C13-array-bulk-memcpy-and-copy-within.md) | P1 | M | C04, C08 | done（2026-12-07。平たい `Copy` 型の `blit`・`copy_within`・`fill` を `llvm.memcpy`・`memmove`・`memset` へ直接下降、`Array.copy_within` を追加） |
| C14 | [`Vec` のゼロコピー一括追記とスライス・要素排他借用ビュー（`Vec.extend_slice`・`as_slice`・`as_mut_slice`・`at_mut`）](_completed/C14-vec-bulk-extend-and-slice-views.md) | P1 | M | C02, C08, A31, (C13) | done（2026-12-07。`Vec.extend_slice`・`as_slice`・`as_mut_slice`・`at_mut`、`add_range`・`insert_range` の一時配列の除去） |
| C15 | [レコード生成式・レコードパターンにおける同名フィールド省略記法（Field Punning）](_completed/C15-record-field-punning.md) | P2 | S | A01, C05, (NS04) | done |
| C16 | [`Vec` の自己履歴コピー `Vec.extend_from_within` と `Vec<ubyte>` へのワード直接追記](_completed/C16-vec-extend-from-within-and-word-push.md) | P1 | M | C02, C14, D18 | done（2026-12-07。`Vec.extend_from_within`（範囲の検査 1 回、再確保の後の番地から `memcpy`）と `Bytes.push_u{16,32,64}_{le,be}`（容量の比較 1 回＋非整列のストア＋長さのストア）） |
| C17 | [一括リセット可能なスコープ付き線形バンプアロケータ（`BumpArena`）](_completed/C17-bump-arena-scoped-allocator.md) | P1 | L | A09, C08, A31, (A46) | done（2026-12-07。スコープ付き線形バンプアロケータ `BumpArena`（O(1) インライン加算確保・O(1) `reset`・チャンク非移動・Send/!Sync・共有状態効果分類）） |
| C18 | [短バイト列・小要素列のインライン保持コンテナ（`SmallBytes`・`SmallVec`）](_completed/C18-small-bytes-and-small-vec.md) | P2 | M | A16, C02, C08, (A41), (A45) | done（2026-12-07。30 B インライン `SmallBytes` と汎用 `SmallVec<'a, const N: i64>`、閾値以下ゼロ確保・超過時自動ヒープ移行） |
| C19 | [スタック値ベースのゼロアロケーション反復プロトコル（値型 `Iterator` と `for ... in` のインライン単相化展開）](_completed/C19-zero-alloc-value-iterator-protocol.md) | P2 | XL | C07, A06, A13, (A46) | done（2026-12-09。値型クラス `Iterator<'it, 'a>`・`for ... in` 単相化展開・`std/Iter.tz`（37 関数）・`Regex.*_iter`（3 関数）、ヒープ確保 0 回） |
| C20 | [Structure-of-Arrays（SoA）コンテナの言語／コンパイラサポート（`@soa` / `MultiVec`）](_completed/C20-soa-multi-vec-container.md) | P3 | XL | C09, A07, (PR23) | done（2026-12-09。`@soa` による `<Name>Soa` 自動導出・単一容量検査 `push_mut`・ゼロコピー列スライス射影と `-O3` 境界検査統合） |
| C21 | [スライスからの固定長配列参照のゼロコピー切り出し（`Array.sub_fixed`・`Array.sub_fixed_mut`・`try_as_fixed`）](_completed/C21-slice-to-fixed-array-borrow-views.md) | P2 | M | A16, C03, C08, (A41) | done（2026-12-08。`Array.try_as_fixed`・`try_as_fixed_mut`・`sub_fixed`・`sub_fixed_mut`、ゼロコピー・トラップなし `Maybe<ref [mut] ['a; N]>`） |
| C22 | [4 分ヒープ（hole sifting）に基づく標準優先度付きキュー（`PriorityQueue`）](_completed/C22-priority-queue-four-ary-heap.md) | P2 | M | C02, C08, A11, B01, (C14) | done（2026-12-07。4 分 min-heap・hole sifting の `PriorityQueue<'element, 'priority>`、所有版/`ref mut` 版・Floyd O(n) 構築・単一 sift `dequeue_enqueue`/`enqueue_dequeue`） |
| C23 | [`Vec` の `ref mut` 変更操作の完結（`pop_mut`・`clear_mut`・`truncate_mut`・`reserve_mut`）と `HashMap`／`HashSet` の `ref mut` 更新・単一プローブ `get_or_insert` API](_completed/C23-vec-and-hashmap-in-place-mutation-apis.md) | P1 | M | C02, C09, C14, A13, A31 | done |
| C24 | [`Arena` のインプレース更新・スロット先行予約循環構築・プレース添字と多成分排他借用添字](_completed/C24-arena-inplace-cyclic-and-place-indexing.md) | P1 | L | C10, NC18, NC20 | done（2026-12-10。正準 `Arena.insert`・`remove`・`update` の `ref mut` インプレース化と `*_owned` 併設、`at_mut`・`get_mut`・`reserve`・`put`、単一ハンドルプレース添字 `g[h]` および 1〜4 要素ハンドル組の `Index`・`IndexBorrowMut` を実装） |

### D. 文字列・数値・組み込み関数

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| D01 | [表示・解析・書式化（Display／Parse／to_string）](_completed/D01-display-parse-format.md) | P0 | M | E02, B01 | done |
| D02 | [文字列ライブラリ](_completed/D02-string-library.md) | P1 | M | E02, A08, A11, C03, B01, (C02) | done |
| D03 | [数学関数の型汎用化と拡充](_completed/D03-generic-math.md) | P1 | M | E02 | done |
| D04 | [整数 intrinsic（min/max/popcount/rotate/checked など）](_completed/D04-integer-intrinsics.md) | P1 | M | E02, B01 | done |
| D05 | [明示 FMA と順序を定めた集計 API](_completed/D05-fma-ordered-reductions.md) | P2 | S | E02, C04 | done |
| D06 | [コンパイル時定数（const）](_completed/D06-compile-time-constants.md) | P2 | M | – | done |
| D07 | [文字列補間と書式指定](_completed/D07-string-interpolation.md) | P1 | M | D01 | done |
| D08 | [構造化データの直列化（JSON）と Encode／Decode の導出](_completed/D08-json-serialization.md) | P2 | L | A07, D02, (C09) | done |
| D09 | [正規表現と Unicode テキスト処理](_completed/D09-regex-unicode.md) | P2 | L | D02, A08 | done |
| D10 | [f16 のハードウェア演算経路](_completed/D10-f16-hardware.md) | P3 | M | D03 | done（Phase 1・2） |
| D11 | [コンパイル時評価の拡張（const 関数・表の生成）](_completed/D11-const-evaluation.md) | P3 | L | D06, (A16) | done（Phase 1・2） |
| D12 | [ランタイム IR と生成コードの intrinsic 宣言の重複の修正](_completed/D12-intrinsic-declaration-duplicates.md) | P1 | S | D04 | done |
| D13 | [補間の穴の一時値（`{s.length}` の `E1013` の解消）](_completed/D13-interpolation-hole-temporaries.md) | P1 | S | – | done（2026-10-23。全 Phase・検証済み） |
| D14 | [`Text` クラス（`String`／`Utf8String` の API の統一）](_completed/D14-text-class.md) | P2 | L | – | done（全 Phase。`Text` 21 メソッド、opt-in の `RegexText` と `Regex.*_text` 7 関数） |
| D15 | [10進固定小数点プリミティブ型（`fix64<S>`・`fix128<S>`）](_completed/D15-fixed-point-decimal-primitives.md) | P1 | XL | A16, A23, D01, NC19, NC20, (D16) | done（2026-11-30。Phase 1・2 完遂。`fix64<S>`／`fix128<S>`・`std/Fixed.tz`・27 組み込み関数・整数スカラー OEI・`const def`・`Json`・`Monoids`・`TensorElement`・SIMD 自動ベクトル化と 9 サンプル計測を確認） |
| D16 | [固定幅有理数プリミティブ型（`r64`・`r128` と遅延約分）](_completed/D16-rational-primitives.md) | P2 | XL | A23, D01, NC01, NC19, NC20, (D15) | done（2026-11-30。Phase 1・2 完遂。`r64`／`r128`・遅延約分インライン高速経路＋Stein 法 Binary GCD・`std/Rational.tz`・19 公開組み込み関数・整数スカラー OEI・D15 相互 `as` キャスト・`const def`・`Json`・`Monoids`・9 サンプル計測を確認） |
| D17 | [`d32`／`d64` の BID 10進浮動小数点専用ファストパス](_completed/D17-decimal-bid-fast-path.md) | P1 | L | D03, D05 | done（2026-11-30。Phase 1〜3 完遂。`@tz_bid32_*`・`@tz_bid64_*` 値渡し高速経路と同 quantum インライン展開、`tz_soft_*` と 500 万件超で 100% ビット一致、100 万要素同 quantum 総和 120.3x 高速化） |
| D18 | [バイト列の非整列ワード読み書き組み込み（`Bytes.load_u{16,32,64}_{le,be}`・`store_*`）](_completed/D18-unaligned-byte-word-load-store.md) | P1 | M | C08, D04 | done（2026-12-07。組み込みだけのモジュール `Bytes`。1 回の境界検査と `align 1` の 1 回の読み書き） |
| D19 | [`Utf8String` と `[ubyte]` のゼロコピー借用・非消費 UTF-8 検証（`as_bytes`・`is_valid`・`from_slice`）](_completed/D19-utf8string-zero-copy-bytes-and-validation.md) | P1 | M | D02, C03, (PR05) | done（2026-12-07。`Utf8String.as_bytes`・`is_valid`・`from_slice`、検証器を PR05 の 1 つに統一） |
| D20 | [バイトスライス直結のゼロ確保 ASCII 整数パース・フォーマット API（`[ubyte]` 版 `atoi` / `itoa`）](_completed/D20-ascii-integer-byte-parse-and-format.md) | P2 | M | D01, C08, (PR04) | done（2026-12-07。`std/Bytes.tz` のバイトスライス直結ゼロ確保 ASCII 整数パース・桁数取得・フォーマット 13 関数＋`integer.ll` 200B LUT） |
| D21 | [ハードウェア加速付きチェックサム（CRC-32・CRC-32C・Adler-32）](_completed/D21-hardware-checksums-crc32-adler32.md) | P2 | M | C03, D04, F05 | done（2026-12-08。`std/Checksum.tz`（CRC-32・CRC-32C・Adler-32 ワンショット／ストリーミング／結合 9 関数）＋x86-64/ARM64/WASM SIMD ハードウェア加速と Slice-by-8 可搬経路） |
| D22 | [`const def` における局所 `let mut` 配列・レコードの要素更新と純粋組み込み関数の解禁](_completed/D22-const-def-in-place-mutation-and-pure-builtins.md) | P2 | M | D06, D11, D04, (A16) | done（2026-12-07。`const def` 内の局所 `let mut` を根とする配列・固定長配列・レコードの要素／フィールド代入・複合代入、および `Int.*` 全 36 種・`not`・`FixedArray.init`・文字列スライス・共有スライス読み取り・`\|>` を解禁。6 経路差分等価性テストを追加） |
| D23 | [ビット・シフト複合代入演算子とシフト量の整数型柔軟化](_completed/D23-bitwise-shift-compound-assign-and-shift-rhs.md) | P2 | M | NC20, D04, A38 | done |
| D24 | [分岐なし条件選択組み込み `Int.select` と LZ77 短距離周期重複コピー `Bytes.copy_within_repeat`](_completed/D24-branchless-select-and-periodic-repeat-copy.md) | P2 | M | D04, C08, D18, (C13), (F20) | done（2026-12-08。分岐なし LLVM `select` 下降の `Int.select` と 16B 倍増周期コピー `Bytes.copy_within_repeat`・`Bytes.extend_repeat_within`） |
| D25 | [SIMD バイト・部分列検索標準 API（`Bytes.find_byte`・`find_byte2`・`find_byte3`・`find_slice` = `memchr` / `memmem` 族）](_completed/D25-simd-byte-search-memchr-memmem.md) | P1 | M | C03, F04, (D18), (F19) | done（2026-12-07。`Bytes.find_byte`・`find_byte_from`・`find_byte2`・`find_byte3`・`rfind_byte`・`find_slice`・`rfind_slice`（16 バイトのベクトルの走査、Two-Way 法で最悪 O(n + m)）。`Utf8String.find`・`rfind`・`split`・`replace` の内部の検索も置き換え） |
| D26 | [`const def` における一時 `Vec` 構築・文字列走査・`Unicode` 参照と静的 `.rodata` オートマトン／表の生成](_completed/D26-const-def-vec-string-and-static-automata.md) | P2 | L | D11, D22 | done（2026-12-07。`const def` 内の局所仮想 `Vec`・文字列走査・`Unicode`/`Utf8Char` 分類と静的 `.rodata` 不変定数昇格） |
| D27 | [`std/Regex` のハイブリッド派生 DFA＋SIMD プレフィルタ刷新・バイトスライス API・`String` UTF-16 SIMD 検索](_completed/D27-regex-hybrid-dfa-and-simd-prefilters.md) | P2 | XL | D25, (F23), (C19) | done（2026-12-08。`std/Regex.tz` に Tier 0 AST プレフィルタ＋Tier 1 UTF-8 バイト NFA/DFA＋`*_bytes` / `*_into` API を導入し、`String` UTF-16/compact SIMD 検索 `String.__find_from`・`__rfind` を実装） |
| D28 | [`std/Json` プルパーサのゼロ確保再利用（`Reader` インプレース更新・`[ubyte]` 直接入力）と重複キー検査の高速化](_completed/D28-json-zero-alloc-byte-pull-reader-and-dup-key-fastpath.md) | P1 | M | D08, C03, A13, (D19), (D20) | done（2026-12-07。確保 0 回のバイト列プル型パーサ `Json.SliceReader`（`slice_reader`・`next_token`・`skip_value`・`token_equals`・`unescape_into`）。`Json.parse` の重複キー検査は 16 キー以下で線形、それを超えると安定マージソート（最悪 O(k log k)）） |
| D29 | [`deriving (Encode, Decode)` の中間 `Json.Value` AST 廃止（UTF-8 バイトバッファ直結シリアライズ／プルデシリアライズ）](_completed/D29-direct-streaming-utf8-json-derive.md) | P1 | L | D08, D28, (C14), (D20) | done |
| D30 | [`Bytes` のゼロコピー分割・接頭辞／接尾辞・空白除去・SWAR/SIMD 大文字小文字無視 ASCII 比較 API](_completed/D30-bytes-zero-copy-split-trim-and-ascii-case-ops.md) | P2 | S | C03, D18, D25 | done（2026-12-08。`std/Bytes.tz` にゼロコピー分割・接頭辞／接尾辞・ASCII 空白トリム・16B SIMD ASCII 大文字小文字無視比較の 12 関数を追加、全関数 `@no_alloc @no_copy @no_trap @terminates pure`＋一時リテラル借用透過） |
| D31 | [ゼロ確保インメモリバイト書式ライタ（`ByteWriter`）と SIMD 高速エスケープ書き出し（HTML・JSON・URL）](_completed/D31-byte-writer-and-simd-escaping-primitives.md) | P2 | M | C08, C14, D20, (D25) | done（2026-12-07。`std/ByteWriter.tz`（`Vec<ubyte>` / `SliceWriter` 計 35 関数）＋128-bit SIMD HTML/JSON/URL 高速エスケープ） |
| D32 | [UTF-8 エラー位置特定・ゼロコピー借用検証・Lossy 置換（`U+FFFD`）・チャンク跨ぎストリーミングデコード API](_completed/D32-utf8-error-offset-lossy-and-streaming-decoder.md) | P2 | M | D02, C03, D19, (PR29) | done（2026-12-08。`Utf8String.Error`・`valid_up_to`・ゼロコピー借用 `validate`/`try_borrow`・WHATWG 準拠 `from_slice_lossy`/`String.from_utf8_lossy`・値型 `StreamDecoder`） |
| D33 | [符号なし多倍長算術プリミティブ（`Int.carrying_add`・`Int.borrowing_sub`・`Int.mul_wide`）の追加](D33-integer-carrying-add-borrowing-sub-and-mul-wide.md) | P2 | M | – | todo（承認済み: 2026-12-25、D-78 D1） |
| D34 | [`std/Regex` の 2-byte SIMD Teddy・単語境界多肢プレフィルタ・32B 開始状態スキップ・平坦 `i32` DFA・One-Pass キャプチャ DFA](D34-regex-simd-teddy-flat-dfa-and-onepass-captures.md) | P2 | L | GD17, PR89, (PR98) | todo |

### E. モジュール・ホスト連携

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| E01 | [可視性制御（private）](_completed/E01-visibility.md) | P0 | S | – | done |
| E02 | [標準ライブラリの同梱機構](_completed/E02-standard-library-infrastructure.md) | P0 | M | E01 | done |
| E03 | [階層モジュール・サブディレクトリ](_completed/E03-hierarchical-modules.md) | P2 | L | E02 | done |
| E04 | [パッケージと依存管理](_completed/E04-packages.md) | P3 | XL | E03 | done |
| E05 | [ホスト ABI の拡張（バッファ・スカラーレコード）](_completed/E05-host-abi-buffers.md) | P1 | L | C03 | done |
| E06 | [ホスト関数のインポート](_completed/E06-host-imports.md) | P2 | L | E02 | done |
| E07 | [デバッグ出力（Debug.print／trace）](_completed/E07-debug-output.md) | P1 | S | D01, E02 | done |
| E08 | [標準 OS API（ファイル・環境・時刻・乱数・プロセス）](_completed/E08-os-api.md) | P1 | XL | B07, E06 | done |
| E09 | [ネットワーク API](_completed/E09-network.md) | P3 | XL | E08, B08 | done |
| E10 | [git／registry 依存・lockfile・版解決](_completed/E10-package-registry.md) | P2 | XL | E04, G11 | done |
| E11 | [C ヘッダーからの extern 生成](_completed/E11-c-bindgen.md) | P2 | L | E12 | done |
| E12 | [FFI の拡張（リンク名・ホストのリンク指定・不透明ハンドル・コールバック）](_completed/E12-ffi-extensions.md) | P1 | L | E05, E06, (B07) | done |
| E13 | [ホスト言語バインディングと Web glue の生成](_completed/E13-host-bindings.md) | P2 | L | E05, E12, (F06), (F11) | done |
| E14 | [埋め込み時のトラップ境界とスタック枯渇の報告](_completed/E14-trap-boundary.md) | P1 | L | G04, E05, (B06) | done |
| E15 | [信頼境界と権限（`@trusted`・`tsuzuri audit`・`[capabilities]`）](_completed/E15-trust-boundary-and-capabilities.md) | P2 | L | (A20) | done（全 Phase） |
| E16 | [新しい Clang の AST で、bindgen が無名の struct の typedef を tag の struct と取り違える](_completed/E16-bindgen-unnamed-tags-new-clang.md) | P1 | S | E11 | done（無名の struct・union・enum を名付ける typedef を、名前のない `ownedTagDecl`（Clang 21）か、名前のない tag の `id` の集合にある `decl`（Clang 21 と 23）で見分け、Clang 21 と 23 で同じ出力にする。Clang 23 の `struct (unnamed at …)` の綴りも `struct (unnamed struct)` にそろえる） |
| E17 | [`IO` の入出力関数名の統一（`readln`／`writeln`／`write_err`／`write_errln` と `try_` 版）](_completed/E17-io-function-names.md) | P1 | M | E02, G23, G24, G34, G35 | done（`IO` の入出力関数を `readln`・`writeln`・`write_err`・`write_errln` と `try_` 版の 10 個にし、`write_line` と別名 `writeln` を `writeln` に統合。旧名 8 個は `E1040`（`renamed_io_function`）と、関数名だけを書き換える確かな修正案。プロジェクトの名前空間のモジュール `IO` は `E1002` のまま。リポジトリ全体の呼び出し・テスト・文書を移行） |
| E18 | [`E1040` の旧名の検出を std モジュールへの解決にそろえる（`Channel`・`Net`・`Task`・`Async`）](_completed/E18-removed-names-resolve-std-modules.md) | P3 | S | E17 | done（書いたモジュールが std のモジュールに解決するときだけ `E1040`、プロジェクトのモジュールにない名前は `E1002`・`E1004`。`std::` 付きも `E1040` で、メッセージと修正案は `std::` を保つ。置き換えのモジュールがプロジェクトのものなら `std::` を付ける。確かな改名の回復は関数を毒にしない） |
| E19 | [`DataChannel` の端に使った `Channel.send`・`Channel.recv` の書き換えも、置き換えの名前を確かめる](_completed/E19-data-channel-call-rewrite-spelling.md) | P3 | S | E18 | done（検査器が呼び出しの位置から `DataChannel` と `std::DataChannel` が std のモジュールを指すかを `detail.data_channel` に書き、`hints.rs` の書き換えはそれで裸・`std::`・修正案なしを選ぶ） |
| E20 | [利用者の共用体と同じ名前の std の組み込みモジュールの関数を、`std::` を付けて書いても共用体のケースとして探す](_completed/E20-std-qualified-builtin-beside-user-union.md) | P3 | S〜M | E19 | done（`case_path` が参照元の同名の共用体へ戻るのを裸の名前だけにし、`std::M.f` は std の組み込み関数に解決する。裸の名前の `E1002` に `std::` の案内、E18 D2・E19 の修正案は自前の共用体の隣で `std::` を付ける） |
| E21 | [自分の共用体と同じ名前のモジュールがサブディレクトリにあると、無修飾の `Union.Case` が自分の共用体のケースに戻らない](_completed/E21-own-union-beside-subdirectory-module.md) | P3 | S | E20 | done（`case_path` が、無修飾の `Module.name` かどうかをモジュールのキーの形より先に判定する。キーに `.` を含むモジュール（サブディレクトリ、既定の外の名前空間）の隣でも、モジュールのケース、自分の同名の共用体のケースの順序で解決し、キーの先頭部分をモジュールとして読まない。自分の共用体にないケースの名前がモジュールのアクティブパターンなら、そのパターンに届く） |
| E22 | [`Net` のバッファ再利用送受信（`Net.read_into`・`Net.write_slice`）と `TCP_NODELAY` 設定](_completed/E22-net-buffer-io-and-nodelay.md) | P1 | M | E09, C08 | done |
| E23 | [スキャッタ・ギャザー送信 `Net.write_vectored`（`writev` / `WSASend`）と Unix ドメインソケット（`AF_UNIX`）](_completed/E23-net-vectored-write-and-unix-sockets.md) | P2 | L | E09, (E22) | done（2026-12-08。`Net.write_vectored`/`write_vectored_ctx`（POSIX `sendmsg(MSG_NOSIGNAL)`・Windows `WSASend`）と全 5 ホスト対応 `UnixStream`/`UnixListener`） |
| E24 | [ストリーム共通のバッファ付き I/O 層（`BufReader`・`BufWriter`）](_completed/E24-buffered-io-reader-and-writer.md) | P2 | M | E08, E09, E22, C08, (D25) | done（2026-12-08。`std/ByteStream.tt`（`ByteRead`/`ByteWrite`）と `std/BufIo.tz`（`BufReader`・`BufWriter`・`Cursor`・`TcpTimeout` 計 35 関数）、定常状態追加確保 0 回） |
| E25 | [`Net` サーバー向けリスナー設定（`backlog`・`SO_REUSEPORT`）・TCP Keep-Alive・`Context` 連動キャンセル](_completed/E25-net-listen-options-keepalive-and-context-cancel.md) | P2 | M | E09, TZ07, TZ08, (E22) | done（2026-12-08。`Net.ListenOptions`/`bind_with`（Windows `SO_REUSEADDR` 非代替）・`Net.set_keepalive`・ソケット非破壊 `Context` キャンセル連動 `*_ctx`） |
| E26 | [カーネル内ゼロコピーファイル送信 `Net.send_file`（Linux/macOS `sendfile`・Windows `TransmitFile` と透過フォールバック）](_completed/E26-net-zero-copy-sendfile.md) | P3 | M | E08, E09, TZ08, (E22) | done（2026-12-09。`Net.send_file`・`send_file_unix`。`File.Handle` の位置を動かさない `offset` 明示、ヒープ確保 0 回、Linux・macOS は `sendfile`、Windows は `ReOpenFile` と `TransmitFile`、直接送れないファイルは `pread` と `send` へ自動で切り替え。wasm32 は `E2000`） |
| E27 | [`File` のバッファ再利用読み書き（`File.read_into`・`File.write_slice`）と 5 ホスト共通の標準ストリームハンドル（`File.stdin`・`stdout`・`stderr`）](_completed/E27-file-buffer-io-and-standard-streams.md) | P1 | M | E08, C08, (TZ08) | done（2026-12-07。`File.read_into`・`File.write_slice`（確保 0 回）と 5 ホスト＋WASI 共通の予約標準ストリーム `File.stdin`/`stdout`/`stderr`・クローズ保護） |
| E28 | [単一ファイルライブラリパッケージ `.tzlib`（Thin 正規化ソースアーカイブの出力・検証・ローカル参照・CLI 対応）](_completed/E28-tzlib-portable-package-archive.md) | P2 | M | PW04, E04, E10, E15 | done（2026-12-17。Wave 5（PW05）。`tsuzuri build --emit tzlib`、検証した `.tzlib` の path 依存、`check`・`doc`・`audit`・`api-diff` の `.tzlib` の入力） |
| E29 | [`.tzlib` のリモート配布・レジストリ統合と MVS 単一バージョン解決（URL 取得・`publish`・互換バージョン統合）](_completed/E29-tzlib-distribution-registry-and-mvs.md) | P2 | M | PW04, E28, E10 | done（2026-12-17。Wave 5（PW05）。`{ tzlib = "…", sha256 = "…" }` の URL 依存、registry の `.tzlib` の項目、`publish --tzlib-url`・`--tzlib`、環境変数 `TSUZURI_CURL`、`Tsuzuri.lock` の `format: 3`、互換の範囲の要求を 1 つの版にまとめる最小版選択） |
| E30 | [パッケージ系列別アイソレーションと直接依存スコープ解決（`(name, series)` 複数メジャーバージョン共存・名前空間分離・オーファン規則）](_completed/E30-package-series-isolation-and-scoped-deps.md) | P2 | L | PW04, E04, E10, E15, E28, E29 | done（2026-12-17。Wave 5（PW05）。互換の範囲が違う版の共存、依存の項目の `package`・`namespace`、直接依存だけを名指しできる名前解決、依存パッケージのインスタンスの規則（`E1016`）、依存パッケージの `export def` はホストのシンボルにならない） |
| E31 | [マニフェストのターゲット別ソース選択 `[sources]` と `check` / `audit` のターゲット対応](_completed/E31-manifest-target-sources-and-check-target.md) | P2 | M | PW04, E04, E15, G15, (E28), (E30) | done（2026-12-17。Wave 5（PW05）。`Tsuzuri.toml` の `[sources]`、`check`・`audit` の `--target`。ソースがターゲットで変わるプロジェクトだけ、解析のキャッシュをターゲットごとに分ける） |
| E32 | [トップレベル宣言の条件付きコンパイル属性 `@cfg(...)`](_completed/E32-cfg-conditional-compilation-attribute.md) | P2 | M | PW04, E31, G15 | done（2026-12-17。Wave 5（PW05）。トップレベル宣言の `@cfg(...)`（すべての分岐を構文解析し、型検査の前に除く）、`FRONTEND_FORMAT` 61） |
| E33 | [ソースの `namespace` 宣言が同じモジュールの名前を作る 2 つのパッケージ（系列）を、マニフェストの名前空間が違っても分離する（E30 の仕様 2 の「モジュールフルパス」の部分）](_completed/E33-isolate-packages-whose-source-namespaces-collide.md) | P3 | L | PW05, (E37) | done（2026-12-21。Wave 9（PW09）。マルチパッケージ時のみキー確定前に `lex_header` で全ターゲットの `namespace` ヘッダーを読み、衝突する非 root パッケージへ `instance_segment` を付与） |
| E34 | [registry の index の項目で、1 つのパッケージの複数の系列への依存を書けるようにする（今は、同じパッケージの 2 つの系列を要求するパッケージを `publish` できず、registry から取得もできない）](_completed/E34-registry-index-entry-with-several-series-of-one-package.md) | P3 | M | PW05, (E33) | done（2026-12-21。Wave 9（PW09）。D1 自律承認済み。`IndexEntry::dependencies` を複数系列配列形式 `["1.0.0", "2.0.0"]` へ拡張、単一版文字列形式は不変） |
| E35 | [`--emit tzlib`・`publish` と、`.tzlib` を入力にした `check`・`audit` で、依存パッケージのインスタンスの規則（E30 の `E1016`）を使う（今は、利用者が依存にしたときに初めて `E1016` になる）](_completed/E35-dependency-orphan-rule-when-packaging.md) | P2 | M | PW05, (PB52) | done（2026-12-21。Wave 9（PW09）。`orphan_as_dependency` を導入し、packaging コマンドと `.tzlib` 入力の `check`・`audit` で `E1016` を適用） |
| E36 | [パッケージの範囲（E30）の外の名前について、診断の候補と案内、言語サーバーの解決を型検査にそろえる（候補と修正案に範囲の外の名前が出る、`[dependencies]` に足す案内がない、言語サーバーが範囲の外のモジュールを解決する）](_completed/E36-diagnostics-and-editor-for-names-out-of-package-scope.md) | P3 | M | PW05, (E35) | done（2026-12-21。Wave 9（PW09）。`find.rs` の候補・typed hole 索引、`checker_expr.rs` の `[dependencies]` 案内、`lsp.rs` の解決・補完を `in_sight` に統一） |
| E37 | [`@cfg`（E32）の残り: 同じターゲットに残った同名の宣言の `E1001` に最初の宣言の位置がなく、ほかのターゲットの `@cfg` の下にある名前の `E1002` にヒントがない。除いた宣言の匿名共用体の印、`@cfg` の `def` の IR の順序](_completed/E37-cfg-residuals-duplicate-notes-hints-and-declaration-order.md) | P3 | M | PW05, (E36) | done（2026-12-21。Wave 9（PW09）。重複関連位置と `@cfg` 注記、除外宣言ヒント、匿名共用体フラグ再走査、ソース順配置と `FRONTEND_FORMAT` 62、`audit` の `using` 解決 D4） |
| E38 | [`tsuzuri api-diff` と `tsuzuri doc` が、コンパイラを動かしているマシンのターゲットの宣言だけを読み、`--target` も受け付けない（ほかのターゲットだけの宣言（`@cfg(os = "windows")`、`[sources]` の `windows` のディレクトリ）の破壊的な変更を「変更なし」・終了コード 0 と報告する）](_completed/E38-api-diff-and-doc-read-only-the-host-target.md) | P2 | M | PW05, (GA37) | done（2026-12-21。Wave 9（PW09）。`doc`・`api-diff` に `--target` を追加し、`api-diff` 既定時は全 7 `TargetProfile::ALL` を比較） |

### F. 並列・性能バックエンド

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| F01 | [常駐ワーカープール](_completed/F01-worker-pool.md) | P1 | M | – | done |
| F02 | [データ並列 API（Parallel.init／map／reduce）](_completed/F02-data-parallel-api.md) | P1 | M | F01, C03, C04 | done |
| F03 | [WASM SIMD128](_completed/F03-wasm-simd128.md) | P2 | M | – | done |
| F04 | [移植可能な SIMD ベクトル型](_completed/F04-portable-simd-types.md) | P2 | L | E02, (F03) | done |
| F05 | [実行時の CPU 命令セット判定と関数の複数版](_completed/F05-runtime-cpu-dispatch.md) | P2 | L | C04 | done |
| F06 | [WASM threads バックエンド](_completed/F06-wasm-threads.md) | P3 | L | F01 | done |
| F07 | [GPU バックエンド](_completed/F07-gpu-backend.md) | P3 | XL | F02, E05, B01 | done |
| F08 | [256／512-bit SIMD と関数単位の CPU 多版化](_completed/F08-wide-simd-multiversioning.md) | P2 | XL | F04, F05, (C08) | done |
| F09 | [GPU の浮動小数点・64-bit カーネルと実行時接続](_completed/F09-gpu-float-runtime.md) | P3 | XL | F07, (C11) | done（Phase 1・2・3） |
| F10 | [並行処理プリミティブ（Atomic・Mutex・Channel）](_completed/F10-concurrency-primitives.md) | P3 | XL | F01, B07, (A13), (C10) | done |
| F11 | [WASM メモリ上限の設定と拡張](_completed/F11-wasm-memory-limit.md) | P1 | M | – | done |
| F12 | [境界検査の除去と検査コストの計測](_completed/F12-bounds-check-elimination.md) | P2 | L | – | done |
| F13 | [アロケーターの差し替え・確保統計・freestanding 出力](_completed/F13-custom-allocators.md) | P2 | L | (F11), (E12), (E14) | done |
| F14 | [構造的な性能表明（確保数のテスト用 API と `bench` の確保数）](_completed/F14-structural-performance-assertions.md) | P1 | L | F13, G18 | done（Phase 1・2・3） |
| F15 | [逐次と同一の結果を保証するデータ並列（`Monoid` の還元・純粋性・提案だけの自動化）](_completed/F15-sequential-equivalent-data-parallel.md) | P3 | L | (A19), (G22), (G26) | done（全 Phase。`--report parallel` と KG の facts の `parallel`） |
| F16 | [LLVM が展開できないループに展開ヒント `llvm.loop.unroll.enable` が付き、`build`・`run` で Clang が `loop not unrolled` の警告を出す](_completed/F16-unroll-hint-on-loops-llvm-cannot-unroll.md) | P3 | M | – | done（計測の結果、ヒントを表引きの整数リダクションの `for` にだけ残した（D1 の (b)）。`while`・自己末尾呼び出し・配列を読む本体・算術だけのリダクションには付けない。LLVM が展開しない構成（`--overflow-report`、PGO、`--lto thin`、bitcode）でも付けず、インライン化の後にしか分からない残りにだけ Clang の `-Wno-pass-failed` を渡す。`match_dispatch` の時間は変わらない） |
| F17 | [配列キャッシュプリフェッチヒント組み込み（`Array.prefetch_read`・`Array.prefetch_write`）](_completed/F17-array-cache-prefetch-hints.md) | P1 | S | C03, C08 | done（2026-12-07。範囲内のときだけ `llvm.prefetch`。WASM と `--backend fast` では何も出力しない） |
| F18 | [インライン・コールド経路制御属性（`@inline`・`@inline(never)`・`@cold`）](_completed/F18-inline-and-cold-attributes.md) | P2 | S | A20 | done（2026-12-09。トップレベル `def` の `@inline`・`@inline(always)`・`@inline(never)`・`@cold` 属性、再帰・`@cpu`・`-g`・`--backend fast` 整合） |
| F19 | [`Simd` マスクのビットマスク抽出（`Simd.to_bitmask`）・`any`/`all` のベクトルリダクション下降・`Simd.load`/`store` 境界検査除去](_completed/F19-simd-bitmask-reduction-and-bounds.md) | P1 | M | F04, F12, (PR10) | done（2026-12-07。`Simd.to_bitmask`、`any`/`all` の `vector.reduce`、PR10 の解析による `Simd.load`/`store` の境界検査の除去） |
| F20 | [`Simd` の整数飽和加減算・レーン単位 `min`/`max`・16 バイトテーブル参照 `Simd.swizzle`](_completed/F20-simd-saturating-minmax-and-swizzle.md) | P2 | M | F04, F03, (F08), (F19) | done（2026-12-08。`Simd.saturating_add`/`saturating_sub`/`min`/`max`/`reduce_min`/`reduce_max` と 16B テーブル参照 `Simd.swizzle`） |
| F21 | [x86-64 `@cpu` マルチバージョニングへの `BMI1/BMI2/LZCNT/POPCNT` 追加と `win32-x64` ディスパッチ解禁](_completed/F21-x86-64-v3-bmi2-and-windows-cpu-dispatch.md) | P1 | M | F05, F08, G10 | done |
| F22 | [共有コンテキスト付きゼロコピー並列構築 `Parallel.init_with` とワーカー単位状態再利用 `Parallel.init_with_worker`](_completed/F22-parallel-init-with-shared-and-worker-state.md) | P2 | M | F01, F02, C03, A31 | done（2026-12-07。ゼロコピー共有参照並列構築 `Parallel.init_with` とワーカー単位状態再利用 `Parallel.init_with_worker`（5 ホスト＋WASM threads）） |
| F23 | [SIMD レーン連結バイトシフト `Simd.alignr` と 256-bit 16B 単位シャッフル `Simd.swizzle_lanes16`](_completed/F23-simd-alignr-and-256bit-lane-swizzle.md) | P2 | M | F08, D12, (F19), (F20) | done（2026-12-08。128-bit 連結シフト `Simd.alignr` と 256-bit 16B 独立シャッフル `Simd.swizzle_lanes16`） |
| F24 | [分岐予測ヒント組み込み `Bool.likely` / `Bool.unlikely`（`@llvm.expect.i1` 下降）](_completed/F24-branch-probability-hints-likely-unlikely.md) | P3 | S | D12, (PR18) | done（2026-12-07。分岐予測ヒント組み込み `Bool.likely` / `Bool.unlikely`（`@llvm.expect.i1` 下降・`const def`・高階位置対応）） |

### G. ツール・開発体験

G の番号は G99 で 2 桁を使い切った。チケットの ID は「英大文字 1〜2 字 + 数字 2 桁」なので（`scripts/repo-kb/` と `scripts/check-guide-lite.mjs` がこの形だけを読む）、続きは `GA01` から採番する。その後も 99 を使い切るたびに 2 文字目を進める（GA99 の次は `GB01`、GD99 の次は `GE01`）。

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| G01 | [ランタイム IR ファイルの Git 追跡漏れの修正](_completed/G01-runtime-ir-tracking.md) | P0 | S | – | done |
| G02 | [複数エラーの同時報告](_completed/G02-multiple-diagnostics.md) | P0 | M | – | done |
| G03 | [警告（未使用・到達不能・シャドーイング）](_completed/G03-warnings.md) | P1 | M | G02, (A03), (E01) | done |
| G04 | [トラップ発生位置の報告](_completed/G04-trap-locations.md) | P1 | M | – | done |
| G05 | [フォーマッター（tsuzuri fmt）](_completed/G05-formatter.md) | P1 | M | – | done |
| G06 | [言語内テスト（test 宣言と tsuzuri test）](_completed/G06-test-runner.md) | P1 | M | (D01) | done |
| G07 | [LSP（言語サーバー）](_completed/G07-lsp.md) | P2 | L | G02 | done |
| G08 | [デバッグ情報（DWARF／WASM）](_completed/G08-debug-info.md) | P2 | M | – | done |
| G09 | [ドキュメントコメントと API 文書生成](_completed/G09-doc-comments.md) | P2 | S | E01 | done |
| G10 | [Windows ネイティブ対応](_completed/G10-windows.md) | P3 | M | – | done |
| G11 | [増分ビルド・キャッシュ](_completed/G11-incremental-build.md) | P3 | L | (E03) | done |
| G12 | [LSP の拡張（補完・rename・参照・整形・inlay hints）](_completed/G12-lsp-extensions.md) | P1 | L | G07, G20 | done |
| G13 | [REPL とスクリプト実行](_completed/G13-repl.md) | P2 | L | G11, (G20), (G17) | done |
| G14 | [自己完結ツールチェーンの配布](_completed/G14-toolchain-distribution.md) | P1 | M | (G10) | done |
| G15 | [対応ターゲットの拡張とクロスコンパイル](_completed/G15-platform-targets.md) | P3 | XL | G10, G14, (F13) | done（Phase 1・2） |
| G16 | [デバッガー体験（型の表示・PDB）](_completed/G16-debugger-experience.md) | P2 | M | G08, (G10), (G14) | done |
| G17 | [モジュール単位の増分コンパイルと規模上限の見直し](_completed/G17-incremental-compilation.md) | P2 | XL | G11, E03, (G20) | done |
| G18 | [ベンチマーク・カバレッジ・プロパティテスト](_completed/G18-bench-coverage.md) | P2 | M | G06, (D07), (E08) | done |
| G19 | [言語版（edition）と互換性・非推奨の管理](_completed/G19-editions-compatibility.md) | P3 | M | E04, G09, (E10) | done（Phase 1・2） |
| G20 | [関数内の型・所有権エラーからの回復](_completed/G20-error-recovery.md) | P1 | L | G02 | done |
| G21 | [AI ガイドパック（`tsuzuri guide`、`tsuzuri new` の `AGENTS.md`・`llms.txt`）](_completed/G21-ai-guide-pack.md) | P1 | L | (G23) | done（Phase 1〜4、2026-10-27） |
| G22 | [診断 v2 の基盤（関連位置・help・fix・expected/found。所有権の移動元・借用元）](_completed/G22-diagnostic-v2.md) | P0 | L | G20, G12 | done（Phase 1〜4、2026-10-26） |
| G23 | [診断の kind・`tsuzuri explain`・ヒント DB](_completed/G23-diagnostic-kinds-explain-hints.md) | P1 | L | G22 | done（Phase 1〜4、2026-10-27） |
| G24 | [`tsuzuri fix`（機械的な修正の適用と edition の移行基盤）](_completed/G24-tsuzuri-fix.md) | P1 | L | G22 | done（Phase 1〜4、2026-10-27） |
| G25 | [型つき穴 `?` と `tsuzuri find`（型でのシグネチャ検索）、未解決名の候補](_completed/G25-typed-holes-and-find.md) | P2 | L | G22, (G24) | done（全 Phase。`find` は D-60 の `kg find` の照合） |
| G26 | [Facts モデル（コンパイラの事実の機械可読な定義と exporter）](_completed/G26-facts-model.md) | P1 | XL | (G22), (A20) | done（Phase 1〜6。D-60 の KG） |
| G27 | [ビルド時の KB（`target/tz/kb`、brief カード、増分、鮮度）](_completed/G27-build-time-kb.md) | P1 | L | G26 | done（Phase 1〜5。D-60 の KG） |
| G28 | [`tsuzuri kb` の照会と `impact`（facts の差分）](_completed/G28-kb-query-and-impact.md) | P1 | L | G27, G26, (G25) | done（Phase 1〜4。D-60 の KG） |
| G29 | [`tsuzuri mcp`（MCP サーバー）](_completed/G29-mcp-server.md) | P2 | L | (G21), (G23), (G26), (G27), (G28) | done（Phase 1〜4。D-60 の KG。12 ツール） |
| G30 | [図表の生成（Mermaid。モジュール・型・呼び出し・所有権・並行・レイアウト・状態遷移）](_completed/G30-diagrams.md) | P2 | L | G26, G27 | done（Phase 1〜5。D-60 の KG） |
| G31 | [AI 作業コスト指標（入力量と往復数を決定的に測る）](_completed/G31-ai-cost-metrics.md) | P1 | M | (G21), (G22), (G24), (G27), (G28), (G29) | done（Phase 1〜3） |
| G32 | [開発リポジトリの KB と `ticket-brief`（小さいモデルへ渡す文脈の自動生成）](_completed/G32-repo-kb-and-ticket-brief.md) | P0 | M | – | done（Phase 1〜3。2026-11-01 に G23 の kind・G33・G35 の文書の形へ追従） |
| G33 | [仕様の規則 ID と適合性スイート](_completed/G33-spec-rule-ids-conformance.md) | P2 | L | – | done（全 Phase。228 規則） |
| G34 | [doc-test（`///` の例を実行する）と std の例](_completed/G34-doc-tests.md) | P2 | M | – | done（全 Phase。std の公開関数 819 個に例） |
| G35 | [生成物による文書の単一情報源化（診断コード表・std 索引・benchmarks の JSON 化）](_completed/G35-generated-docs-single-source.md) | P2 | L | (G23) | done（全 Phase。std 8 モジュール 441 関数に `@complexity`） |
| G36 | [言語全体の差分ファズ（プログラム生成型。コンパイル時評価を参照実装に）](_completed/G36-language-differential-fuzz.md) | P2 | L | D11, (F14) | done（全 Phase。edition 2027 の正準形で生成） |
| G37 | [LSP のシグネチャヘルプが、閉じ括弧で終わる行の次の行の呼び出しで何も返さない](_completed/G37-lsp-signature-help-after-closer.md) | P2 | S | G07, G12 | done（前の行が `)`・`]`・`}`・`\|]`・補間の閉じで終わっても、カーソルの行の呼び出しのシグネチャヘルプを返す。前の行で開いた組・括弧・`name(` の中の行でも同じで、`name(` の中では、カーソルの行のカーソルの前が識別子で始まり、その頭が関数を指すのでなければ、その `name(` の呼び出しを返す（`-Steps.one (` のように前置の演算子やリテラルで始まる行は、外側の `name(` のまま）） |
| G38 | [`features.mjs` の `regex`・`unicode` の期待値が、テストを動かす Node の Unicode の版で変わる](_completed/G38-unicode-test-references-pinned.md) | P2 | S | D09 | done（V8 の期待値を std と同じ Unicode 17.0 の Node で `tests/unicode-v8.mjs`・`tests/regex-v8.mjs` に書き出して commit した。どの Node でも suite が通り、版が同じ Node は計算し直して比べる） |
| G39 | [VS Code で直した警告・エラーが消えない（拡張の `tsuzuri-build` とタスクの problem matcher が出す写しが残る。言語サーバーは前に送った URI を覚えていない）](_completed/G39-stale-editor-diagnostics.md) | P1 | L | G07, G12, G14, G16 | done（Phase 1〜3。Phase 1 は拡張 0.1.8、Phase 2・3 は PR #119） |
| G40 | [VS Code でプロジェクトでないフォルダーを開くと、その根のクライアントが中のパッケージのファイルまで受け持つ（消えない偽のエラー、診断・ホバーの重複、このリポジトリでの `E1017`）](_completed/G40-fallback-root-client.md) | P2 | M | G14, G16, (G39) | done |
| G41 | [VS Code で Tsuzuri 拡張機能が「Mac Silicon プラットフォームの Visual Studio Code では使用できません」となりインストールできない（Marketplace に残った 0.1.0・0.1.1 の `darwin-x64` が `IncludeLatestVersionOnly` に残り続け、クールダウン付きギャラリーで `allTargetPlatforms` が `["darwin-x64"]` だけになる）](_completed/G41-marketplace-orphaned-darwin-x64.md) | P1 | S | G14 | done（Marketplace から旧版 `0.1.0`・`0.1.1` を削除して孤立した `darwin-x64` を除去し、`verify-release.mjs` で全公開バージョンの `targetPlatform` と `IncludeLatestVersionOnly` の応答を検査するようにした） |
| G42 | [Windows x64 の VS Code で、テストの実行の結果が表示の直後に消えることがある（拡張の統合テストが Windows x64 でだけ時々落ちる）](_completed/G42-windows-run-results-cleared-early.md) | P2 | S〜M | G39, G40 | done（2026-12-02。ボリューム別ファイルシステムクロック同期・`win32` の `mtimeMs` 比較・実行開始境界スナップショットと遅延保存／削除通知の調停・`affectsPackage` 統一フィルタ・`TSUZURI_TRACE_WORKFLOW=1` トレースを実装し、全 5 ホストおよび Windows x64 連続 10 回通過を確認） |
| G43 | [VS Code で、開いているファイルのあるプロジェクトのフォルダーを中身から順に消すと、その上のフォルダーが Testing ビューの根として残ることがある](_completed/G43-reroot-during-recursive-delete.md) | P3 | S | G40 | done（直しの本体は PR #168 で `main` に入っていた: 未保存の変更がなくファイルがディスクにない文書はプロジェクトを持たず、使われず印もソースも持たない根は外す。このチケットで、決め直しの順序の単体テスト、削除の途中の状態を作る統合テスト、文書を足した） |
| G44 | [複数ケースのアクティブパターン（`-> 'T`）の本体が、最初のエラーしか報告しない](_completed/G44-active-pattern-body-recovery.md) | P3 | S | – | done（`infer_active_result` を回復ありで検査し、本体の型のエラーをすべて 1 回で報告する。毒の認識器の節の `E1002` の連鎖は G45、edition 2027 の誤った拒否は A36） |
| G45 | [毒になった認識器を使う節で、ペイロードの名前が `E1002` の連鎖になる](_completed/G45-poisoned-recognizer-payload-cascade.md) | P3 | S〜M | G44 | done（宣言の引数の数と、部分パターンの結果が `bool` かから決めたペイロードのパターンの名前を、字句から集めてエラー型の値に束縛する。`pattern_alternatives` は通さない） |
| G46 | [`tsuzuri fmt` が、`if`・`elif` の枝の最後が `else` のない `if` で、その後に `elif` が続くファイルを `E2000` で拒否する](_completed/G46-formatter-elif-after-else-less-if.md) | P2 | S | – | done（実在する `else`／`elif` を持つ `ExprKind::If`・`IfLet` のみを `else_owners` に登録し、コーパス全 423 ファイルの整形結果 0 byte 差分を維持したまま修正） |
| G47 | [Tsuzuri-Reference に `Linalg` のページがなく、`tensor.md` が `Tensor` の公開関数 140 個を挙げていない](_completed/G47-reference-linalg-page-and-tensor-functions.md) | P2 | M | NC07, NC08, NC20 | done |
| G48 | [`repo-kb` における不具合調査チケット見出しの役割分類拡張と `brief` 抽出対象への追加](_completed/G48-repo-kb-bug-ticket-roles.md) | P2 | S | G32 | done（`ROLES` の `current`・`spec`・`design`・`steps` に不具合調査チケットの見出し（`観測`・`仮説`・`進め方` など）を別名として足し、`brief` の既定に `current` を入れた。段階は従来の部分だけで決め、`current` は残りの予算に入るので、既存の節は短くならない） |
| G49 | [VS Code 拡張機能専用変更における CI ツールチェーンキャッシュとワークフロートリガーの最適化](_completed/G49-vscode-ci-toolchain-cache-and-fastpath.md) | P2 | M | G14 | done（`vscode.yml` が、ホスト・Rust ツールチェーン・ビルドの全入力のハッシュが完全に一致するキャッシュから release のコンパイラとランチャーを復元し、`TSUZURI_PREBUILT_TOOLCHAIN_BINS` で `npm run toolchain` に渡して `cargo build --release` とランチャーの `rustc` を省く（`restore-keys` なし。ハンドブック・ライセンス・同梱ランタイム・検証・全テストは毎回実行し、`vsc-v*` のタグは常にビルドする）。`ci.yml` のワークフローのパスは `.github/workflows/ci.yml` だけにした） |
| G50 | [Copilot PR レビュー反復の収束統制と PR 作成前ローカル静的検査ゲートの整備](_completed/G50-pr-review-convergence-and-local-gate.md) | P1 | S | – | done（`.github/copilot-instructions.md` にレビューで報告する不具合の種別と報告しない指摘を定め、`node scripts/check-pr-ready.mjs` が変更ファイルから選んだ静的検査を一括で実行し、`audit-velocity.mjs --with-github` が PR ごとの Copilot レビュー往復回数を数えて中央値 `> 3` を Watch、`> 5` を Trigger にする。`AGENTS.md` に PR 前のゲートと最大 3 往復の収束規則を足した） |
| G51 | [同梱ツールチェーンの C ランタイムのオブジェクトがステージングディレクトリの乱数名を埋め込み、バンドルの識別子がビルドごとに変わる](_completed/G51-bundle-runtime-objects-embed-stage-path.md) | P3 | S | G14 | done（2026-12-05。`zig cc` が `-g` 未指定時にも DWARF／CodeView デバッグ情報・Windows `S_OBJNAME` 一時パスを出力し、さらに Linux x64 `-O0` で UBSan が `.rodata.str1.1` に `<stage>/zig/lib/include/cpuid.h` を埋め込んでいたため、`scripts/toolchain/clang.rs` に `no_debug_info`／`NO_DEBUG_INFO`（`-g0 -s`）と `UBSAN_TRAP` への `-fsanitize-undefined-strip-path-components=-1` を追加。`driver.rs`・`runtime.mjs` の引数鍵を変えずに全 5 ホストで C ランタイムオブジェクトのバイト単位再現性を確保） |
| G52 | [`tests/features.mjs` の全スイート実行が Windows ホストで `debug_output` と `stdlib` の検査で失敗する](_completed/G52-features-suite-on-windows-host.md) | P3 | S | – | done（`tests/features.mjs` の `debugOutputChecks` 3 か所に `executableSuffix` を付与し、`stdlib` の `unreachable` 正規表現で `uwtable` を許容、一時ディレクトリ削除を `maxRetries: 10, retryDelay: 50` 付きの `removeDirectory` へ統一。Windows x64 で引数なし全スイート 28,058 ケース通過を確認） |
| G53 | [`llvm_handoff::pruning_keeps_the_ir_of_every_project_valid` が、プロジェクトのディレクトリの走査中に消えたディレクトリで落ちることがある](_completed/G53-llvm-handoff-project-walk-races-with-other-tests.md) | P3 | S | – | done（走査が、ほかのテストのコマンドが発行中の知識グラフ `target/tz/kg` とそのステージング `.tsuzuri-<pid>-<n>` を読んでいた。`.` で始まる名前と `target` を走査から除いた） |
| G54 | [squash マージのコミット本文に `[skip ci]` が残り、`main` のマージ後ワークフローが起動しない](_completed/G54-squash-merge-body-skips-main-workflows.md) | P1 | S | – | done（リポジトリ設定を `PR_TITLE`・`PR_BODY` に変更。`AGENTS.md` の CI 節に手順 5） |
| G55 | [VS Code 拡張の統合テストが、Windows x64 の runner で `Document has been closed` により落ちることがある](_completed/G55-vsc-integration-document-closed-on-windows.md) | P3 | S | G40, G42 | done（統合テストは `TextDocument` を保持せず、URI から取得する） |
| G56 | [`tests/fast_backend.mjs wasm` の一致検査が、`fixtures/overflow_report` の `tz_tail32` の 5 秒の上限で落ちることがある](_completed/G56-fast-wasm-parity-export-timeout.md) | P2 | S | PB05 | done（どちらか一方でも最初の上限内に終わらないエクスポートを、2 つのモジュールで同時に長い上限で測り直してから比べる。片方だけが終わらないときは、終わった側が 5 秒（上限の 6 分の 1）以内なら `DIFFER`、それより上限に近いときと、どちらも終わらないときは、一致に数えず `UNDECIDED` として出力する。終わった試行は、打ち切られたエクスポートでも結果と書き出しを比べる） |
| G57 | [`src/lib.rs` の解析の検査が、macOS arm64 の runner で標準エラーを残さずに SIGABRT で終了することがある](_completed/G57-analysis-determinism-test-aborts-without-stderr.md) | P2 | S | – | done（2026-12-05。`targets.yml` の macOS の job は、失敗した手順の後に cargo のテストバイナリの crash report をログに表示して artifact `crash-reports-<host>-<group>` に残し、darwin-arm64 の Rust のテストは `MallocDebugReport=crash` で libmalloc の誤りを標準エラーに書く。runner の libmalloc は、標準エラーが端末でなければ文を書かずに SIGABRT で終了する。原因の調査は G64） |
| G58 | [VS Code 拡張の統合テストが、Linux arm64 の runner で `Timed out: create notification of g42-delayed-1` により落ちることがある](_completed/G58-vsc-integration-create-notification-timeout-on-linux-arm64.md) | P3 | S | G42 | done（2026-12-05。Linux inotify（`@parcel/watcher`）の監視登録競合により `mkdir(g42-delayed-1)` 直後の `Main.tz` 作成通知が欠落していた。統合テストで `createWatched(delayedTransient)` によりフォルダー作成通知を待ってから `Main.tz` を書き込み、`awaitIndexedWrite` のタイムアウト診断へ `processedCount` 前後値・`lastProcessedSize`・`expectedBytes` を出力するよう修正） |
| G59 | [VS Code 拡張の統合テストが、Windows x64 の runner で `Test discovery failed.`（標準エラーが空のテスト発見の失敗）により落ちることがある](_completed/G59-vsc-integration-test-discovery-failed-without-stderr-on-windows.md) | P3 | S | – | done（2026-12-05。`runProcess` の `ProcessResult` へ終了シグナルを追加し、`DiscoveryError` および統合テストの `catch` ログへ対象ルート・終了コード／終了シグナル・出力バイト数を出力するよう拡充。ローカル Windows x64 1,300 回再現試行および観測後 `main` `vscode.yml` 30 実行で再発 0 回を確認） |
| G60 | [VS Code 拡張の統合テストが、手元の macOS arm64 で `Timed out: the roots after the marker was deleted` により落ちることがある](_completed/G60-vsc-integration-marker-deleted-roots-timeout-on-macos.md) | P3 | S | – | done（キーボードのフォーカスを持つエディターがないとき、VS Code は次に開いたファイルでプレビューのエディターを置き換え、`scratch/Try.tz` の文書が閉じていた。統合テストの `opened` は、ファイルをプレビューでないエディターで開く） |
| G61 | [VS Code 拡張の統合テストが、Linux の runner で `Timed out: the roots after the open file of a folder was deleted before the folder` により落ちることがある](_completed/G61-vsc-integration-nested-folder-watch-race-on-linux.md) | P3 | S | G43 | done（Linux の監視（`@parcel/watcher`、inotify）は、新しいフォルダーの中に先に作られたフォルダーを監視しない。統合テストは、入れ子のフォルダーを 1 段ずつ、監視が上の段の作成を報告してから作る） |
| G62 | [codegen unit に分けた `-g` のビルドで、入口の呼び出しの位置と呼ばれる関数の本体が別の compile unit に入り、LLDB の列を指定した breakpoint が入口に置かれる](_completed/G62-split-debug-units-separate-entry-call-site.md) | P2 | S〜M | PB07, PB23 | done（2026-12-05。入口 `@main`・`@tsuzuri_main`・`@tsuzuri_test_run` を、呼ぶモジュールの関数がすべて 1 つの unit にあるときその unit に置く。PB26 の Phase 2 は PB31 に分けた） |
| G63 | [通常の `extern class` に `with P` を書いても、プロトコルの必須メンバーの適合を検査しない](_completed/G63-plain-extern-class-protocol-conformance-unchecked.md) | P3 | S | M03 | done（2026-12-06。`extern class export` の適合の検査を関数に分け、通常の `extern class` にも当てた。`@returns_retained` の拒否は `export` だけに残した） |
| G64 | [macOS arm64 の runner で、フロントエンドの解析を実行するテストのプロセスが、メモリーの破損と見られる異常終了をする](G64-macos-test-process-heap-corruption-abort.md) | P2 | S | G57 | blocked（2026-12-06。手元の再現（libmalloc の検査を強めた 162 回）と AddressSanitizer・ThreadSanitizer では検出しなかった。2026-10-22（rustc 1.99.1、`cargo test`）の 4 回目の発生を見つけた。4 回が同じ原因なら、rustc 1.100 の退行と PB04 の作業スレッドに限る原因は除外される。次の発生の crash report か、150 回の完了を待つ。2026-12-17 の再集計では完了は 98 回で、テストのプロセスの signal による終了は 0 回、コンパイラの子プロセスが標準エラーに何も書かずに失敗した候補が 1 回（2026-12-11）。150 回は、終了ステータスと `tsuzuri` 本体の crash report を残す変更が入った `main` の run #863 から数え直す。2026-12-18 の再集計では完了は 1 回で、signal による終了と理由の分からない失敗は 0 回。2026-12-23 の再集計では完了は 26 回（成功 24、失敗 2。再実行の重複を除外）で、signal による終了と理由不明な失敗は 0 回、残り 124 回。Wave 5（PW05）の条件付きの子チケットだったが、経路 C で Wave から外した） |
| G65 | [`main` の `targets.yml` の実行が前の実行の終了を待ち、darwin-arm64 の最長のグループが 64〜80 分かかる](_completed/G65-main-runs-wait-and-targets-darwin-groups.md) | P2 | S | – | done（2026-12-05。`targets.yml`・`windows.yml`・`vscode.yml` の `main` への push はコミットごとの concurrency group で動き、前の実行を待たず、pending のまま取り消されない。`targets.yml` の「Documentation examples」を strings-tools へ、「Frontend output independent of the thread count」を suites へ移し、fast の release のビルドをなくした） |
| G66 | [`private extern class` のメンバーの型がそのクラスを書くと、合成した送信の関数の `E1022` になる](_completed/G66-private-extern-class-member-names-the-class-e1022.md) | P3 | S | M01, M02 | done（2026-12-07。合成送信補助関数 `$objc$...`・`$objc_super$...` の可視性を宣言クラス・カテゴリー・対象クラス・プロトコルの公開性に一致させ、公開クラスの生成 IR を変えずに `E1022` 誤検出を解消） |
| G67 | [GPU カーネルのラムダの引数に `_` を書くと、確保・借用などを挙げる `E1018` になる](_completed/G67-gpu-kernel-wildcard-parameter-e1018.md) | P3 | S | F07, NC13 | done（2026-12-06。無条件単一アーム `TypedExprKind::Match` を GPU カーネル抽出・WGSL・SPIR-V で処理し、`\_ -> c`・`Gpu.init`・`Gpu.map`・`Gpu.map2`・`Gpu.reduce` のワイルドカード引数と型注釈付きスカラー引数を受理。命名引数カーネルの出力は不変） |
| G68 | [`tests/tzroutine_runtime.c` の `preempt_async_values` が、darwin-arm64 の runner で非同期の停止を 1 回も観測せずに失敗する](_completed/G68-tzroutine-preempt-async-values-flaky-on-darwin.md) | P2 | S | TZ10 | done（2026-12-09。停止の観測が 0 回の場合に限り同一の計算を最大 8 回まで再試行し、値の一致は毎回検査する。`main` の 20 回の実行での確認はマージ後の観測事項） |
| G69 | [行頭継続演算子の拡充（`|||`・`&&&`・`^^^`・`<<<`・`>>>`）と改行跨ぎ関数適用の診断改善](_completed/G69-leading-bitwise-operators-and-multiline-call-help.md) | P2 | S | G22, G23, G05 | done |
| G70 | [バッチトレイン PR 計画基盤（`repo-kb train`）と `ci.yml` 並列シャード倍増による多チケット統合の高速化](_completed/G70-batch-train-workflow-and-ci-sharding.md) | P1 | S | – | done（2026-12-07。`ci.yml` の `rust` を 8 スライスに倍増し、`suites` を `build-tests` 生成 `tsuzuri` バイナリ共有の 2 スライスへ分離して重複ビルドを廃止。`node scripts/repo-kb.mjs train` による非競合連結成分レーン計画・CI ラベル推論を追加し、`AGENTS.md`・`.github/copilot-instructions.md` に 1 チケット＝1 コミットのバッチトレイン PR 規約を整備） |
| G71 | [`tests/gpu_spirv.rs` の `integer_kernels_match_the_reference_on_a_vulkan_device` が、G67 で増えた 32 bit のカーネル 3 件を数えずに失敗する](_completed/G71-gpu-spirv-integer-kernel-count-after-g67.md) | P2 | S | G67 | done（2026-12-07。`cases()` の整数カーネル期待件数を G67 追加の 32 bit カーネル 3 件を含む `12`／`8` 件へ更新） |
| G72 | [レコードフィールド・メンバ名・関数名位置における文脈キーワード（`to`・`downto`）の識別子許可](_completed/G72-contextual-keywords-in-member-and-field-names.md) | P2 | S | A22, G05, G22 | done |
| G73 | [WebAssembly simd128 の `mask8x32` の `Simd.any`・`Simd.all` が LLVM 21・22 の `-O1` 以上で誤った値を返す（F19）](_completed/G73-wasm-simd128-mask8x32-any-all-llvm21.md) | P1 | S | F19 | done |
| G74 | [CI が `tests/features.mjs` のスイートの約 7 割と WebAssembly simd128・wasm64 の実行を行わない](_completed/G74-features-suites-not-run-in-ci.md) | P2 | M | – | done（2026-12-08。`tests/features.mjs --shard K/N` による全スイート CI 4 分割網羅、WASM `simd128`・`wasm64` 実行、および `platforms.mjs` 未掲載自動検査） |
| G75 | [Windows MSVC ホストで `tests/features.mjs` の `bytes` スイートが `@llvm.trap()` シンボル不一致で失敗する](_completed/G75-windows-features-bytes-trap-symbol-mismatch.md) | P2 | S | G74 | done（2026-12-10。`tests/features.mjs` の `trapCall` が、Windows ネイティブでは `@tz.trap.fail` の呼び出しを、それ以外では従来どおり `@llvm.trap()` を照合する。`windows.yml` の `gate` で `bytes` を実行） |
| G76 | [`tsuzuri test --target wasm64 -O0` で `@tsuzuri_overflow_hit` の `i32` GEP が `memory64` 検証に失敗する](_completed/G76-wasm64-o0-overflow-hit-i32-gep.md) | P2 | S | G74 | done（2026-12-09。`wasm64` 時 `@tsuzuri_overflow_hit` GEP インデックス `i64` 拡張および `ci.yml` への `tests/wasm64.mjs` 追加） |
| G77 | [`tests/net.mjs` の `runtime` の PR11 計装ハーネスが、手元の darwin-arm64 で `tz_pr11_clock_calls == 0` の assert に不安定に失敗する](_completed/G77-net-pr11-harness-accept-clock-flaky-on-macos.md) | P3 | S | PR11 | done（2026-12-10。ハーネスが計数の前に、接続が accept のキューに入るまで期限なしの `poll` で待つ形に修正。clock 0 回の検査は維持） |
| G78 | [`tests/net.mjs` の `portable` の `e25-portable`（512 接続のバースト）が、手元の darwin-arm64 で signal による終了になる](_completed/G78-net-e25-portable-connect-burst-traps-on-macos.md) | P3 | S | E25 | done（2026-12-10。原因は macOS が backlog を `kern.ipc.somaxconn`（128）に切り詰めること。検査を、全クライアントが応答を読むまでつなぎ直す形に変更し、backlog の意味を文書化） |
| G79 | [`File.read`・`write`・`read_into`・`write_slice` が、並行する `File.close` と別の `File.open` の間に入ると、別のファイルを読み書きしうる](_completed/G79-file-handle-resolve-then-use-race-on-concurrent-close.md) | P2 | M | E08 | done（2026-12-10。ファイル表の項目に使用中の数を持たせ、進行中の読み書きがある間は、記述子の close を最後の使用の終わりまで遅延） |
| G80 | [`Net` の送受信が、待機を挟まないシステムコールの合間の `Net.close` と別の接続のオープンで、無関係な接続に送受信しうる](_completed/G80-net-socket-resolve-then-use-race-on-concurrent-close.md) | P2 | M | E09, TZ08, PR11 | done（2026-12-10。ソケット表の項目に使用中の数（pin）を持たせ、システムコールの間は記述子を閉じない。即時の経路のロックと時計は 0 回のまま。Windows での `runtime` の検査は未実行（G84）） |
| G81 | [Edition 制の廃止と日付バージョン（CalVer）管理への統一](_completed/G81-abolish-editions-and-calver.md) | P0 | L | NC17 | done（2026-12-10。`Tsuzuri.toml` の `edition` キー・CLI `--edition`／`--from`／`--warn canonical`・移行モジュールを廃止して単一言語仕様へ統一し、全クレートと仕様文書を日付バージョン `2026.12.10` に更新） |
| G82 | [`Net.close`・`File.close` が、進行中のシステムコールがある間は、OS の記述子を閉じる前に成功を返す](_completed/G82-close-returns-before-deferred-descriptor-close.md) | P3 | M | G79, G80 | done（2026-12-10。`Net.close` は、進行中のシステムコールと、起床させた `poll` の待機の終了を、P を手放して待ってから記述子を閉じ、OS の結果を返す。`File.close` は通常ファイルだけ待つ（パイプ・FIFO・端末・デバイスは待たない）。即時の経路のロックと時計は 0 回のまま） |
| G83 | [netpoller を使わない `Net` の待機（`poll`）が、`Net.close` で起床せず、再利用された記述子の番号を待ちうる](_completed/G83-net-poll-fallback-wait-not-woken-by-close.md) | P3 | M | G80, TZ08 | done（2026-12-10。`poll`・`WSAPoll` に回る待機を、項目の待機の一覧と、プロセスに 1 つの通知用の記述子で、`Net.close` から起こす。期限の無い待機も `InvalidInput` で終わる） |
| G84 | [`tests/net.mjs` の `runtime` のブロックが、Windows の CI で実行されない](_completed/G84-net-runtime-block-not-run-on-windows-ci.md) | P3 | S | G80, PR11 | done（2026-12-10。`vscode.yml` の Windows の 2 つの step が `runtime` を実行する。MSVC と MinGW の実機で、ハーネスとランタイムの変更なしで通過） |
| G85 | [`tests/windows.rs` の `cross_links_the_os_runtime_with_microsoft_sdk_when_requested` が、Homebrew の clang で `-Wunused-but-set-global` により失敗する](_completed/G85-windows-sdk-cross-link-test-unused-global-warning.md) | P3 | S | – | done（2026-12-12。`src/runtime/os-windows.h` の未参照グローバル `tz_os_arguments` を削除して `(void)arguments;` に置換し、`runtime.c` インライン展開時の `-Wunused-but-set-global` 失敗を解消） |
| G86 | [添字の複合代入 `t[k] op= e` が、付け替えできる参照越しのコンテナを、キーの後に読む](_completed/G86-compound-assign-index-reads-rebindable-base-after-key.md) | P2 | S | – | done（2026-12-10。キーが場所の参照を付け替えるときだけ、参照の再借用をキーの前に束縛する。同じ補助関数を使う単純代入（要素が `IndexMut`）・`Arena`・Tensor のウィンドウも修正。付け替えの後は、書き込みまで古いコンテナが排他で保持され、その間の直接のアクセスは `E1014`） |
| G87 | [`tests/net.mjs` の `tzroutine` の `pr26-keepalive` が、CI の linux-x64 で不安定に signal による終了になる](_completed/G87-net-pr26-keepalive-flaky-on-linux-x64-ci.md) | P3 | S | PR26 | done（2026-12-12。`tzr_uring_cancel_key` を `IORING_OP_POLL_REMOVE` から `IORING_OP_ASYNC_CANCEL`（opcode 14）へ置換して進行中 `task_work` 競合時の `struct file` 残留と FIN 未送信を解消し、失敗時再送キュー `cancel_retry` と Linux 200 ラウンド競合・失敗注入回帰テストを `tests/net.mjs` へ追加） |
| G88 | [レコードのフィールドが持つ排他参照の再借用が生きている間に、レコード全体を排他借用できる](_completed/G88-exclusive-reborrow-through-record-field-not-tracked.md) | P1 | M | – | done（2026-12-11。フィールド経由を含む排他参照の再借用生存中に保持場所の競合借用・後続オペランド評価中の競合・フィールド読み取り Drop を伴う上書きを `E1014` として検出。最終使用後は従来どおり受理） |
| G89 | [組み込みの型の複合代入 `xs[k] op= e` が、キーの評価中にベースを置き換えるプログラムを受理する](_completed/G89-compound-assign-key-evaluates-without-shared-guard-on-base.md) | P2 | S | – | done（2026-12-11。生成束縛 `$compound.idx.` の評価中に対象の添字ベースへ共有ガードを設定し、単純代入と同じく `E1014` で拒否） |
| G90 | [複合代入の右辺か、後のキーが、前の添字の局所や参照を変更すると、読み取りと書き込みの要素が食い違う](_completed/G90-compound-assign-rhs-or-later-key-changes-earlier-index.md) | P2 | M | – | done（2026-12-11。後続キーまたは右辺が変更する先行添字局所・排他参照のみをソース順の位置へ先行確定し、あわせて添字ベースのガード拡張で別名経由の付け替えも `E1014` 化。変更しない複合代入の `-O0` IR は不変） |
| G91 | [レコードが持つ排他参照越しの複合代入 `(deref h.items)[k] op= e` が、参照をレコードからムーブする](_completed/G91-compound-assign-through-record-held-reference-moves-the-reference.md) | P2 | S | G86 | done（2026-12-11。`hoist_compound_place` の `Dereference` 分岐で非局所の排他参照プレースをムーブせず `$compound.ref.` へ再借用） |
| G92 | [Linux の io_uring の netpoller に、発生条件が今は無い潜在的な欠陥が 3 つある](_completed/G92-io-uring-netpoller-latent-defects.md) | P3 | S | – | done（2026-12-12。`tzr_uring_submit_one` の非 `EINTR` 失敗時 SQE ロールバックと正確な `to_submit` 投入、`tzr_uring_handle_cqe` の一致 `seq` `-ECANCELED` 時再登録・失敗時 `tzr_pd_wake_close` 起床、`EPOLLET` コメント修正、および Linux 計装回帰テストを `tests/net.mjs` へ追加） |
| G93 | [`tests/net.mjs` の `execute` が、子プロセスの時間切れのときに標準出力と標準エラーを報告しない](_completed/G93-net-harness-timeout-drops-stderr.md) | P3 | S | – | done（2026-12-11。`result.error` 発生時もコマンド・`status`・`signal`・`error`・標準出力・標準エラーを失敗メッセージに含めて送出） |
| G94 | [Windows の MSVC の SDK で、`tsuzuri build` がランタイムの `getenv`・`strcat` に非推奨の警告を出す](_completed/G94-windows-msvc-runtime-deprecated-declarations-warnings.md) | P3 | S | – | done（2026-12-11。`driver.rs` が Windows のランタイムの単位の先頭に `_CRT_SECURE_NO_WARNINGS` の定義を置き、`tsuzuri test` が単独でコンパイルする `gpu.c` も自身の先頭で定義する。警告の箇所は `cpu.c` の 1 件と `tzroutine.c` の 5 件、WebGPU の `gpu.c` の 2 件。`tests/windows.rs` に回帰検査） |
| G95 | [tzroutine の節の netpoller の説明が、PR21・PR26 より前の実装（epoll・`WSAPoll` のスレッド）のままである](_completed/G95-netpoller-backend-description-outdated.md) | P3 | S | – | done（2026-12-11。5 ホストの実装（`kqueue`・`io_uring`／`epoll`・`IOCP`）に合わせて仕様文書と `Tsuzuri-Reference` を同期） |
| G96 | [`tests/os.mjs` の POSIX と WASI の部分を、どのワークフローも実行していない](_completed/G96-os-suite-posix-and-wasi-not-run-in-ci.md) | P3 | S | – | done（2026-12-11。`ci.yml` の `suites (2/4)` と `targets.yml` の `linux-arm64` に `tests/os.mjs` を追加し、`tests/platforms.mjs` の到達可能マトリクス網羅検査を追加） |
| G97 | [`File.close` が、読み取りが終わらない通常ファイル（`/proc/kmsg`、応答しない NFS など）で、戻らないことがある](_completed/G97-file-close-waits-forever-behind-unending-regular-file-read.md) | P3 | S | G82 | done（2026-12-11。OS が通常ファイルと判定する特殊ファイルや非応答ネットワーク共有等で読み書きが終了しない場合の `File.close` 待機制限を仕様文書と `Tsuzuri-Reference` に明記） |
| G98 | [macOS で、`Net` の通知用の pipe を作る `pipe` と `fcntl` の間に起動した子プロセスが、pipe の記述子を引き継ぎうる](_completed/G98-net-wake-pipe-close-on-exec-window-on-macos.md) | P3 | S | G83 | done（2026-12-11。macOS の `posix_spawnp` で `POSIX_SPAWN_CLOEXEC_DEFAULT` と同一 fd 時の `addinherit_np` を設定し、標準入出力以外の記述子継承窓を一括遮断） |
| G99 | [借用の仮引数（`Debug.print` など）の実引数に、総称関数の呼び出しを直接書くと `E1003` になる](_completed/G99-generic-call-result-as-ref-argument-fails-with-e1003.md) | P2 | S | – | done（2026-12-11。値式の実引数に対する外側借用ヒントの早期単一化を抑止し、`let` 束縛経由と同様に値型推論と一時借用を成立） |
| GA01 | [ラムダ式の本体がブロック `{ … }` で始まると、本体が `}` で終わり、続く演算子が本体に入らない](_completed/GA01-lambda-body-starting-with-block-ends-at-closing-brace.md) | P2 | S | – | done（2026-12-11。明示ラムダ本体の先頭波括弧ブロックを `expression_inner` 経由で解析し、後続の二項演算子・パイプラインをラムダ本体へ継続結合） |
| GA02 | [パイプトピック `$` の場所の段で、左辺が連鎖のとき、`$` のホバーが根の変数を表示する](_completed/GA02-pipe-topic-place-stage-hover-shows-root-variable.md) | P3 | S | – | done（2026-12-10。A58 の決定 D4 実装で `$` 自身の型ホバー・左辺フィールド型ホバー・ドット補完レシーバ保持を一括解消） |
| GA03 | [Windows ホストで `tests/bounds_checks.rs` の 2 件が、clang 22 の出力ファイルの改行（CRLF）で失敗する](_completed/GA03-bounds-checks-tests-fail-on-windows-host-crlf.md) | P3 | S | – | done（2026-12-11。`tests/bounds_checks.rs` の `optimized_symbols` と `tests/inline_attributes.rs` の `function_body` の入力で、clang の `-S` の出力ファイルの CRLF を LF に正規化する。照合は LF 前提のまま緩めない。clang 21.1.8・22.1.8 の両方で `bounds_checks` の 22 件が通過） |
| GA04 | [2 つの検査が、実行のたびに `target/scratch/<名前>-<プロセス ID>` を残す](_completed/GA04-tests-leave-per-process-scratch-directories.md) | P3 | S | – | done（2026-12-11。`a48`・`a52` の作業ディレクトリを固定名化し、`Drop` ガードによる終了時削除を追加） |
| GA05 | [`\|?>` のペイロードの場所の段で、`$` を通した組み込みの複合代入と `key@[$]` が拒否される](_completed/GA05-optional-pipe-payload-place-rejects-compound-assign-and-postfix-at.md) | P2 | S | – | done（2026-12-12。`is_simple_compound_place`・`hoist_compound_place`・`is_simple_index_place`・`is_immutable_ref_chain` で不変場所上の `UnionPayload` を受理し、非 `$`／束縛段の生成 IR 不変を確認） |
| GA06 | [場所の段の `$` からの定義への移動が、場所が単独の局所でないとき、何も返さない](_completed/GA06-pipe-topic-go-to-definition-returns-nothing-for-chain-places.md) | P3 | S | – | done（2026-12-11。検査器が挿入した同じ Span の節と、その下の長さ 0 の Span の節だけをたどって局所に達すると、`$` の定義への移動の行き先を場所の根の変数の宣言にする。`\|?>` のペイロードの場所の段の `$` も同じ規則） |
| GA07 | [`$` の複製の内側の節の長さ 0 の Span で、診断の範囲が空になり、`value borrowed here` の注記が落ちる](_completed/GA07-pipe-topic-copy-inner-nodes-have-empty-diagnostic-spans.md) | P3 | S | – | done（2026-12-12。`rewrite_pipe_topic_tree` で内側ノードにも `$` の Span を付与して診断範囲と `Rc`/`Arc` の `value borrowed here` 注記を復元し、`NameTarget::PipeTopic` でホバー・定義移動・リネーム・補完を保持） |
| GA08 | [ホバーが、書いた式の型ではなく、暗黙の参照外しの後の型を表示する箇所が増えた](_completed/GA08-hover-shows-auto-dereferenced-type-instead-of-written-expression.md) | P3 | S | – | done（2026-12-11。検査器が被演算子と同じ Span で挿入する `Dereference` と `Rc.get`・`Arc.get` の呼び出しの項目の優先度を下げ、ホバーはその位置に書いた式の型を表示する。`.` の補完の受け手は変えない。現状 (3) は原因が別なので GA10 に分離） |
| GA09 | [読み取り専用ビューの局所に対する `\|?>` で、ペイロードが `Copy` の段の生成 IR が変わった（A58 の仕様の中の矛盾）](_completed/GA09-optional-pipe-view-local-copy-payload-changes-ir.md) | P3 | S | – | done（2026-12-12。案 (a) を採用: `Copy` ペイロードのビュー局所を値渡し経路（`owned = true`）へ戻し分岐レス `select` IR を復元。50/50 ランダム `-O3` で native 5.73×・wasm32 7.13× 高速化） |
| GA10 | [`$` を省略した `\|?>` の左辺のホバーが、左辺の型ではなく、ペイロードの型を表示する](_completed/GA10-omitted-pipe-topic-hover-shadows-left-hand-side.md) | P3 | S | – | done（2026-12-12。`src/semantic.rs` で宣言 Span と一致する省略 `$` 使用と同一 Span の合成 `UnionPayload` をホバー項目から除外し、左辺の記述式の型を表示） |
| GA11 | [`tests/os.mjs` の WASI `timing` 検査が Linux CI で 50 ms 未満の早期起床により不安定に失敗する](_completed/GA11-os-wasi-timing-sleep-early-wakeup-flake.md) | P3 | S | – | done（2026-12-13。`src/runtime/os-wasi.c` の `tsuzuri_os_sleep` で開始時の単調クロックを記録し残余ナノ秒で `poll_oneoff` を再試行するループを導入、`EINTR`・早期起床の決定論的回帰テストを `tests/os.mjs` に追加） |
| GA12 | [Windows CI で `kg::concurrent_publish_stress_preserves_valid_graph` が並行読取中の `rename` 拒否（`os error 5`）で断続的に失敗する](_completed/GA12-kg-windows-concurrent-publish-rename-access-denied.md) | P3 | S | – | done（2026-12-13。`src/kg/write.rs` の `rename_with_retry` は、Windows で `ERROR_ACCESS_DENIED`（5）と `ERROR_SHARING_VIOLATION`（32）を 2 ms から倍々に最大 25 ms の間隔で最長 2 秒（`RENAME_RETRY_LIMIT`）再試行する。手元の Windows 11 での反復実行の失敗は 30 回中 24 回・同時 8 プロセスで 40 回中 40 回から 0 回になった。開いたままのハンドルに対して有界時間で `E2001` を返す回帰テストを追加。見つけた既存の不具合は GA13） |
| GA13 | [知識グラフのステージング置換が `next → output` の失敗で試行をやり直した後に失敗すると、退避した公開中のグラフを戻さずに削除する](_completed/GA13-kg-staged-publish-drops-previous-graph-after-failed-attempts.md) | P3 | S | – | done（2026-12-13。`publish_staged` は、`next → output` の失敗で次の試行を始める前に、その試行で退避した公開中の知識グラフを `output` へ復元する。試行が尽きたときも後の試行で失敗したときも公開中の知識グラフが残り、別のプロセスが置いた知識グラフは上書きしない。`next → output` の `rename` を単体テストで失敗させるフック（`SWAP_HOOK`）と回帰テスト 3 件を追加） |
| GA14 | [ベンチマーク文書が `--no-cache` のビルド時間を「初回」「コールド」と示し、`docs/benchmarks.md` の手書きのビルド比較表が `benchmarks/results.md` と食い違う](_completed/GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md) | P2 | S | – | done（2026-12-15。`docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html` で `--no-cache` 経路を明示し、基準不明倍率の削除と手書きビルド比較表のリンク置換を実施） |
| GA15 | [同梱ツールチェーン（zig cc）でリンクした macOS の実行ファイルで、再配置の要る定数（クロージャの記述子 `_tz.desc.*` など）が実行中ずっと書き込める `__DATA,__const` に残る](_completed/GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md) | P2 | M | PW00 | done（2026-12-15。Mach-O の再配置要定数（`@tz.desc.*`・vtable・ポインタ保持 `@tz.static.*`・ObjC ブロック記述子・`@tz.gpu.kernels`）と C ランタイム定数ポインタ表へ `, section "__DATA_CONST,__const"` を付与し、`fast-backend` の 255 超過統合・`driver::prune` 除外・`tests/macos_hardening.mjs` と `scripts/toolchain/smoke.mjs` の検査を追加） |
| GA16 | [macOS の同梱ツールチェーン（VSIX）で作る実行ファイルが、zig のリンカーのために 16 KiB の `__DATA` ページを余分に持ち、PM17 のサイズ削減が届かない](_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) | P3 | M | PW00 | done（2026-12-15。既定案 C を実装: `scripts/toolchain/clang.rs` で macOS Mach-O 最終リンクを同梱 LLD（`wasm-ld -flavor darwin -fixup_chains`）へ切替え、`src/cache.rs` に `TSUZURI_LLD`/`TSUZURI_WASM_LD` 識別を追加、`tests/size.mjs --bundle` と `targets.yml` darwin-arm64 ステップを追加。同梱 `examples/hello -O3` が `51,368 → 34,704 B`、`__DATA filesize=0`、`LC_DYLD_CHAINED_FIXUPS`） |
| GA17 | [macOS で xcrun のシム `/usr/bin/clang` のツール識別のメモがシムの stat だけで引かれ、`xcode-select -s` や Command Line Tools・Xcode の更新で走る Clang が変わっても古い識別でキャッシュを再利用する](_completed/GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md) | P2 | S | PW00 | done（2026-12-15。macOS の xcrun シム実体を `xcrun --find` で検証・署名化し、`TOOLCHAINS` を設定時のみキャッシュキーへ追加（`src/cache.rs`・`src/server.rs`・`tests/cache.mjs`）） |
| GA18 | [キャッシュの保存中にプロセスが終わると `.lock-<key>` が残り、そのキーは少なくとも 30 日保存されず、ビルドのたびにコンパイルし直される](_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md) | P3 | S | PW00 | done（2026-12-15。`STALE_LOCK_MS = 10 min` で古い `.lock-<key>` を回収・再試行し、`evict` でも 10 分超のロックを除去（`src/cache.rs`・`tests/cache.mjs`）） |
| GA19 | [`src/runtime/generate.py`・`generate_math.py` が clang の版を固定も検査もせず、別の版で `numeric.ll`・`math.ll` を作り直すとファイル全体が書き換わる](_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md) | P3 | M | PW00 | done（2026-12-15。Clang / `llvm-link` 22.1.8 を固定・`--check` / `--allow-clang-mismatch` を追加し、別コミットで `numeric.ll`（ident 1 行のみ）と `math.ll` を再生成して LLVM 21/22 および `tests/math.mjs` 786,051 ケースを通過） |
| GA20 | [言語仕様・設計文書・README・std とコードのコメントが、KS04〜KS06 で改名する前の関数名（`TensorIO.open_mmap_*`・`Fft.fft` など）を使っている](_completed/GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md) | P3 | M | KS04, KS05, KS06 | done（2026-12-15。KS04〜KS06 の旧名を言語仕様・設計文書・`README.md`・`std`・`src/` コメントから一掃し、`TensorCodec`/`TensorIO` の不要な形式サフィックスを廃止してアーカイブ API へ統合） |
| GA21 | [`docs/language.md` の PB15 の説明が `--lto full` を既定と書き、system clang の構成で 192 KiB 以上の IR を自動で thin にする現在の動作（PB43）と食い違う](_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md) | P3 | S | PB43 | done（2026-12-15。`docs/language/`・`docs/architecture/`・`README.md` の `--lto` 既定・自動 ThinLTO・PB15 記述を PB43 の実装に整合させ、`tatsuya-midorikawa/Tsuzuri-Reference#50` をマージ） |
| GA22 | [Tsuzuri-Reference が KS03〜KS06 の改名に追従しておらず、コード例 244 件が E1040 などで `tsuzuri check` に失敗し、本文にも改名前の名前が残る](_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md) | P1 | L | KS03, KS04, KS05, KS06 | done（2026-12-15。`tatsuya-midorikawa/Tsuzuri-Reference#49` で KS03〜KS06 の全 148 ページを同期・Linux `reference.yml` 全通過し、`scripts/check-cli-docs.mjs` の `STD_PAGES` に 5 モジュールを追加） |
| GA23 | [macOS で、INT_MAX（2 GiB − 1 B）以上のファイル全体の読み込みと 2 GiB 以上の書き込みが `InvalidInput`（os error 22）で失敗し、`File.write_all`・`File.writes` は既存の内容を失う（`src/runtime/os.c` が残り全部を 1 回の `read(2)`・`write(2)` で要求する）](_completed/GA23-macos-file-io-over-int-max-fails-with-einval.md) | P1 | S | E08, E27 | done（2026-12-15。`src/runtime/os.c` POSIX 部の `read(2)`/`write(2)` 要求上限を `TZ_OS_IO_CHUNK`（1 GiB）で分割し、macOS の 2 GiB 超ファイル入出力・`File.write_all` データ消失を解消。`tatsuya-midorikawa/Tsuzuri-Reference#51` をマージ） |
| GA24 | [CI が CPU カーネル・CPU dispatch・スタックオーバーフロー報告・JS バインディングの Node スイート（`cpu_kernels.mjs`・`cpu_dispatch.mjs`・`stack_overflow.mjs`・`bindings.mjs`）をどのワークフローでも実行しない](_completed/GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md) | P2 | S | G74 | done（2026-12-15。`ci.yml` に `cpu_kernels.mjs`・`cpu_dispatch.mjs`・`stack_overflow.mjs`・`bindings.mjs`（`TSUZURI_TSC` 指定）を追加し、`tests/platforms.mjs` で網羅を強制） |
| GA25 | [macOS（Arm64）の Apple clang 21 で、`Parallel.*` か spawn（`tzroutine { }` など）をどこか（呼ばれない `def` も含む）に持つプログラムのトップレベルのコードが、spawn に届かずに整数・文字・浮動小数点の値で終わると、`-O1` 以上の実行ファイルが SIGBUS（SP の整列違反）で落ちる（PR36 から、`@main` の表示用の `alloca` が入口の関数の呼び出しの後ろに残る）](_completed/GA25-parallel-top-level-value-crashes-with-sigbus-on-apple-clang.md) | P0 | S | PR36, TZ02 | done（2026-12-15。`@main` および未プローブ入口ブロックの `alloca` を呼び出し前へホイストし、Apple clang 21 `-O1` 以上の SP 整列違反 SIGBUS を解消） |
| GA26 | [`repo-kb` が「主な影響ファイル」の `.html`・`.part` などのパスを読まず、`benchmarks/results.html` や `std/tensor/*.part` を変えるチケットがレーンの計算と `files` の照会から漏れる](_completed/GA26-repo-kb-files-cell-ignores-html-and-part-paths.md) | P3 | S | – | done（2026-12-15。`scripts/repo-kb/repo.mjs` の `expandCell` で任意拡張子とルート直下の追跡ファイルを受理し、`.html`・`.part` 等の欠落を解消） |
| GA27 | [借用を持つ反復子（`Iter.slice` など）にアダプタを重ねると、std の行で `E1014`・`E1013` になる（`Iter.filter` は `Iter.count` でも通らない。region の契約の結果が、参照の仮引数越しでは排他の再借用のままになる）](_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md) | P1 | M〜L | PW04 | done（2026-12-18。Wave 8（PW08）。std の `Filter.next`・`FilterMap.next` は要素を見つけた直後に抜ける。`ref mut` の仮引数越しの region の契約の結果は参照先が保持する借用だけを持ち、`Iter.collect_into` は借用を持つ要素を格納する。std の具体化の中の所有権の診断は利用者の呼び出しの位置に出る） |
| GA28 | [macOS で、`Vec` などを再確保の 2 倍の伸長で約 6 MiB 以上にしてから解放すると、そのメモリがプロセスに残り続ける（libc の `realloc` がその場で伸ばした大きい領域は、`free` の後も返らず再利用もされない。`@tz.realloc` は libc の `realloc` をそのまま呼ぶ）](_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md) | P1 | M | PW04 | done（2026-12-18。Wave 8（PW08）。Mach-O の `@tz.realloc` と `src/runtime/os.c` の伸長は、1 MiB 以上の領域を確保・複写・解放で伸ばす。100 万要素の 25 回の `peak memory footprint` は 197.0 MiB から 19.1 MiB になった） |
| GA29 | [型を書かずに `let` で束縛したラムダなど、仮引数の型がまだ決まっていない関数値を `Array.map`・`List.map`・`fold` などのコールバックへ渡すと、その型が `ref T` に決まり、`E1003` になるか、結果の型に `ref` が入る（`callback_adapter` の最初の単一化の試しが class 制約を見ない）](_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md) | P1 | M | PW04 | done（2026-12-18。Wave 8（PW08）。仮引数の型が決まっていない関数値は、class 制約が候補を残すときとヒープを所有する `Copy` の要素のとき、読み取りのコールバックの adapter を通る。D2 は独立レビューの結果で外した） |
| GA30 | [捕捉を持つローカルな `let rec` を、定義した本体から呼ぶと、1 反復目のローカルだけが再帰の最後に解放される（`def rec` と、捕捉のない `let rec` は、反復ごとに解放する）](_completed/GA30-capturing-let-rec-first-round-drops-last.md) | P2 | S | PW04 | done（2026-12-18。Wave 8（PW08）。借用ワーカーの自己末尾呼び出しは、借りた仮引数をそのまま渡すか解放も借用もない型のとき、ループへのジャンプになる（PR69 の D2）。1 反復目のローカルも次の反復の前に解放される） |
| GA31 | [`Array.map`・`List.map` の引数に部分適用を直接書くと `E1003` になる（`Array.map (add 3) xs`。`let` に束縛するか、ラムダ式で包むと通る）](_completed/GA31-inline-partial-application-as-read-callback-fails-with-e1003.md) | P2 | S | PW04, (GA29) | done（2026-12-18。Wave 8（PW08）。引数に直接書いた部分適用は、`let` に束縛した形と同じく読み取りのコールバックの adapter を通る） |
| GA32 | [引数を 2 つ取るラムダ式の本体で `Debug.print` に式を渡すと、`let` の行で `E1015`（infinite inferred type）になる](_completed/GA32-two-parameter-lambda-calling-debug-print-fails-with-e1015.md) | P3 | S | PW04, (GA33) | done（2026-12-18。Wave 8（PW08）。型が参照先と同じ未確定の値は、参照の仮引数へ貸される。表の 2 行目の `E1013` は言語仕様どおりの拒否として残した） |
| GA33 | [`Iter.zip` を、`Iterator` の制約を持つ別の関数の引数に直接書くと、`E1005`（no Iterator instance）になる（第 1 引数が呼び出しの式のとき）](_completed/GA33-iter-zip-as-direct-argument-fails-with-e1005.md) | P2 | S〜M | PW04, (GA34) | done（2026-12-18。Wave 8（PW08）。`Iterator` の要素の型の族は、インスタンスの head が合う間、未確定の入力の解決を待つ） |
| GA34 | [パイプラインの右辺の関数に渡すラムダ式で、仮引数の型が左辺から決まらず、`deref` が `E1005` になる（`Iter.slice (ref xs) \|> Iter.fold (\acc v -> acc + deref v) 0`。直接の呼び出しの形は通る）](_completed/GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md) | P2 | S〜M | PW04, (GA31) | done（2026-12-18。Wave 8（PW08）。パイプラインの右辺のラムダ式の仮引数の型は、左辺を適用した後に型の族を解いてから決まる） |
| GA35 | [総称でない関数で、型クラスのメソッド（`Iterator.next`）を直接呼んだ結果が、すべての引数の借用を持つ（参照の要素を 2 つ同時に使うと `E1014`。`Iter.next` 経由と総称関数では通る）](_completed/GA35-class-method-call-result-holds-all-argument-borrows-before-specialization.md) | P2 | M | PW04, (GA27) | done（2026-12-18。Wave 8（PW08）。受け手の型でインスタンスが決まるメソッドの呼び出しは、特殊化の前の所有権検査でもそのインスタンスの関数の呼び出しとして扱う） |
| GA36 | [マニフェストのあるプロジェクトを相対パス（またはシンボリックリンクを含むパス。Windows では `\\?\` のない絶対パスでも）で `tsuzuri watch` に渡すと、起動の約 1 秒後に、ファイルを変えていないのに 2 回目の実行が始まる](_completed/GA36-watch-runs-twice-for-a-manifest-project-given-by-a-relative-path.md) | P3 | S | PW05, (E38) | done（2026-12-21。Wave 9（PW09）。マニフェスト付きプロジェクトの初回 scan 前と失敗時ルートを `canonicalize`） |
| GA37 | [`Main.tz` のないライブラリのディレクトリを `tsuzuri check`・`audit`・`fix` に渡すと、`E2001`（cannot inspect source '…/Main.tz'）になる（`test`・`doc`・`api-diff` と、同じパッケージの `.tzlib` は通る）](_completed/GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md) | P2 | S〜M | PW05, (GA41) | done（2026-12-21。Wave 9（PW09）。`Project::analysis_kind_for_check` を導入し `check`・`audit`・`fix`・`watch check`・`serve` で共有） |
| GA38 | [`[sources]` のあるパッケージの `tsuzuri fmt <dir>` が、中に置いた「path 依存の path 依存」のパッケージのファイルを整形する（`fetch::package_sha256` も、グラフのほかのパッケージのルートを見ずに走査する）](_completed/GA38-fmt-and-package-hash-walks-ignore-nested-package-roots.md) | P3 | S | PW05, (GA40) | done（2026-12-21。Wave 9（PW09）。`format_sources` で推移的 path 依存ルートを除外し、`package_sha256` の不変条件を文書化） |
| GA39 | [`tsuzuri watch` が `.tzlib` の入力と依存を監視せず、ファイルを差し替えても再実行しない（1 秒ごとの走査は、すべてのパッケージのマニフェストを毎回開いて解析する）](_completed/GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md) | P3 | M | PW05, (GA36) | done（2026-12-21。Wave 9（PW09）。`.tzlib` を SHA-256 で監視（非 Unix stamp ホストは 5 秒周期再検証）し、ロード済み `[sources]` をキャッシュ再利用・整合） |
| GA40 | [版の要求を持つ `.tzlib` を単体で検査するための `Tsuzuri.lock` を作る手段がない（`tsuzuri fetch pkg.tzlib` が `E2000`）。`lockfile_missing` の文は git の依存だけを挙げ、`.tzlib` の入力の `E2000` の文は `publish` を挙げない](_completed/GA40-standalone-tzlib-cannot-get-a-lockfile-and-input-messages.md) | P3 | M | PW05, (GA39) | done（2026-12-21。Wave 9（PW09）。単体 `.tzlib` の `fetch` 対応・D1 推移的/読取不能 preflight・`lockfile_missing` 文面と `publish` 表記改善） |
| GA41 | [`.tzlib` の `https://` の取得で、64 MiB の大きさの上限が curl の版に依存し（8.4.0 より前の curl は `Content-Length` のない応答に上限を使わない）、取得に時間の上限がない（git の取得も同じ）](_completed/GA41-tzlib-download-limit-depends-on-curl-and-fetch-has-no-time-limit.md) | P2 | M | PW05 | done（2026-12-21。Wave 9（PW09）。`Read::take(64 MiB + 1)` による上限強制・curl 終了コード 63 → `E1017`・curl/git の low-speed タイムアウト追加） |
| GA42 | [共存する系列（E30）の内部のセグメント（`1_2_0_common`）が、知識グラフ・`tsuzuri doc`・`-g` のデバッグ情報・MCP のパスに出て、知識グラフの brief は 2 つの系列の項目を 1 つのモジュールにまとめる。依存パッケージの `export def` は `"export": true` と記録され、`origin` に版がない](_completed/GA42-tool-outputs-show-instance-segments-of-coexisting-series.md) | P3 | M | PW05, (GA43) | done（2026-12-21。Wave 9（PW09）。KG・`doc`・`-g`・MCP からセグメントを除去、最終 ID 解決、`export: false`、複数版メッセージ整形） |
| GA43 | [ソースがターゲットで変わるプロジェクトで、ホストと違うターゲットの `build`・`test`（`-O0`）が、プロジェクトの知識グラフ（`target/tz/kg`）をそのターゲットのソースで書き換え、`manifest.json` にターゲットが残らない（`check --target` は E31 で書かなくなった）。そのグラフは `E2009` の理由が「sources changed」になり、`test --affected` の BASE にするとターゲットの違いを変更として数える](_completed/GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md) | P3 | M | PW05, (GA38) | done（2026-12-21。Wave 9（PW09）。非ホスト実行の既定 KG 書込を全コマンドで抑止、`Manifest::target` 追加、cross-target 比較を `E2000` 拒否、`select_affected` でホスト KG 保護） |
| GA44 | [関数を呼ぶ `Drop` を持つレコードなどの宣言があるモジュールで、関数値を一時のリストのパイプライン（`[\|n, n + 1\|] \|> List.map g \|> List.sum`）に渡すと `E1013` になる](_completed/GA44-pipeline-over-a-temporary-list-fails-with-e1013-in-some-modules.md) | P2 | S〜M | PW08 | done |
| GA45 | [`tests/allocator.mjs` をどのワークフローも実行せず、GA28 が足した macOS のメモリの検査も CI で走らない](_completed/GA45-allocator-suite-runs-in-no-workflow.md) | P2 | S | PW08 | done |
| GA46 | [部分適用を入れ子にしてコールバックに直接書くと `E1003` になる（`Array.map (twice (add 3)) xs`。`let t = twice (add 3)` と束縛すると通る）](_completed/GA46-nested-partial-application-as-read-callback-fails-with-e1003.md) | P2 | S | PW08 | done |
| GA47 | [要素の型がまだ決まっていない位置で `let` のラムダ式を渡すと、ヒープを持つ `Copy` 型の要素を 1 つずつコピーしながら受理する（`let m = Array.map eq_self` の後の `m (ref bags)`。Wave 8 の前は `E1005`）](_completed/GA47-open-element-type-callback-copies-heap-owning-copy-elements.md) | P3 | M | PW08 | done |
| GA48 | [関数が仮引数として受け取った `ref mut` の反復子を `Iterator.next it` で 2 回渡すと、反復子の種類によらず `E1014` になる（`pop_contents_value` のたどりが暗黙の再借用で止まる）](_completed/GA48-reference-parameter-iterator-next-twice-fails-with-e1014.md) | P2 | M | PW08 | done |
| GA49 | [パイプラインの形のメソッドの呼び出し（`ref mut it \|> Iterator.next`）は、GA35 の後も結果がすべての引数の借用を持つ](_completed/GA49-piped-method-call-keeps-all-argument-borrows.md) | P3 | S | PW08 | done |
| GA50 | [領域の引数を持つ反復子（`Iter.slice` など）の排他借用をパイプラインの左辺に書くと、`ref mut it \|> Iter.next` が `E1005`（no Iterator instance）になる](_completed/GA50-piped-explicit-borrow-of-iterator-fails-with-e1005.md) | P3 | S | PW08 | done |
| GA51 | [関数値の本体で `ref mut` の仮引数へ一時値を渡すと、ラムダ式の本体の位置ではなく、関数値を呼ぶ位置で `E1003`（expected ref mut …, found i32）になる](_completed/GA51-ref-mut-temporary-in-function-value-reports-at-the-call.md) | P3 | S | PW08 | done |
| GA52 | [受け手の型が型変数を含むメソッドの呼び出し（総称関数の本文で `xs: ref ['t]` から作った `Iter.slice xs` への `Iterator.next (ref mut it)`）は、GA35 の後も結果がすべての引数の借用を持つ](_completed/GA52-generic-receiver-method-call-keeps-all-argument-borrows.md) | P3 | S〜M | PW08 | done |
| GA53 | [`--trap-mode return` の Mach-O では、`Vec` などを再確保の 2 倍の伸長で大きくしてから解放すると、そのメモリがプロセスに残り続ける（GA28 の確保・複写・解放の経路を、追跡ヒープでは使えない）](_completed/GA53-trap-return-mach-o-realloc-retains-freed-large-blocks.md) | P3 | S〜M | PW08 | done |
| GA54 | [Windows（MSVC）の `tsuzuri run` が、リンカーの「Creating library … artifact.lib and object … artifact.exp」の行を標準エラーに出す](_completed/GA54-windows-run-prints-linker-import-library-line.md) | P3 | S | PW08 | done |
| GA55 | [テストランナーの起動が、並列に動くほかのテストの子プロセスと競合して ETXTBSY（Text file busy）で失敗し、`E2002` になる](_completed/GA55-test-runner-spawn-fails-with-text-file-busy.md) | P3 | S | PW08 | done |
| GA56 | [macOS の自動 ThinLTO のリンクが、一時ディレクトリ `thinlto-XXXXXX` を `$TMPDIR` に毎回残す](_completed/GA56-macos-thinlto-link-leaves-temporary-directory.md) | P3 | S | PW06 | done |
| GA57 | [コンパイル時評価で、`while` の条件の中の `break`・`continue` が、外側のループではなくその `while` に働き、実行時と違う値が定数になる](_completed/GA57-const-evaluation-jump-in-while-condition-targets-the-while.md) | P2 | S | PW06 | done |
| GA58 | [`match` の `when` ガードの中のラムダ式が、束縛した変数を捕捉して呼び出すと、暗黙の複製が `copies::sites` に載らず、dev ビルドのコンパイラが panic する](_completed/GA58-when-guard-lambda-capture-copy-missing-from-copy-inventory.md) | P3 | S | PW06 | done |
| GA59 | [32 バイトを超える `Copy` の値を引数に持つ相互再帰が、引数が新しい値のとき保証された末尾呼び出しにならず、深さ 1,000,000 でスタックを使い切る](_completed/GA59-mutual-tail-call-loses-guarantee-for-copy-aggregate-over-32-bytes.md) | P3 | M | PW06 | done |
| GA60 | [`src/runtime/generate_checksum.py` が Python 3.9 で `Path.write_text(..., newline="\n")` により `TypeError` を起こす](_completed/GA60-generate-checksum-python39-write-text-newline.md) | P3 | S | PW07 | done（2026-12-23。`write_lf` ヘルパー（`path.open("w", encoding="utf-8", newline="\n")`）へ置換し、Python 3.9.6 上で `tests/cpu_kernels.mjs` 通過） |
| GA61 | [`benchmarks/run-apps.mjs` の `assertStrictFloatIR` が Homebrew LLVM 23.1.7 の `<2 x double>` `fdiv` 出力で失敗する](_completed/GA61-run-apps-strict-float-ir-llvm23-vector-fdiv.md) | P3 | S | PW07 | done（2026-12-23。`assertStrictFloatIR` がスカラー／ベクトルの `[su]itofp` → `fdiv nnan`（分子 `1.0` のみ）を許容し、Apple clang 21.0.0・Homebrew clang 23.1.7 双方で `benchmarks/run-apps.mjs --quick` 通過） |
| GA62 | [`ranges_flow.rs` の CFG 走査が短絡評価 `&&`/`\|\|`・`match` ガード・`try`・`select` の未実行代入を伝播し、配列境界検査が誤除去されて領域外メモリアクセスになる](_completed/GA62-ranges-flow-cfg-soundness.md) | P0 | M | PW07 | done（2026-12-24。PW12 で短絡評価 `&&`/`\|\|`・`match` ガード/OR パターン・`try`・`select` の CFG 走査と代入無効化を修正） |
| GA63 | [ストリーム融合（`src/fusion_law.rs`）の 3 件の健全性欠陥（可変長の誤置換、非ループ P1＋`continue` の ICE・外側ループの反復の打ち切り、`if` 内ループ P1＋`continue` の副作用スキップ）](_completed/GA63-fusion-law-soundness.md) | P0 | M | PW07 | done（2026-12-24。PW12 で可変／排他借用ローカル長の `$fuse_n` スナップショット化とビルダー内 `continue` の再帰検査化を実装） |
| GA64 | [`pure_rules.rs` がパイプ演算子 `\|>`・`NewArray`・`NewList` の呼び出し先を検査せず、`pure def`・`pure` 関数値・`Domain.run`・`Parallel.*` の純粋性検査を迂回できる](_completed/GA64-pure-rules-pipe-and-comprehension-bypass.md) | P1 | S | – | done |
| GA65 | [コンパイル時評価（`src/const_machine.rs`）の `Task::Fill` が `return` 境界を積まず、実行時と異なる値に評価する・不正 LLVM IR を生成する問題と、`Utf8StringValidateDetail` の負値未マスク](_completed/GA65-const-machine-fill-return-and-utf8-mask.md) | P1 | S | – | done |
| GA66 | [`tsuzuri prove`（`src/prove_smt.rs`）が契約内ヘルパー呼び出しで `in_contract` を消してゼロ除算契約を誤って `proved` にする問題と、`PatternStep::Bind` が `test_path` を無視して偽の反例を出す問題](_completed/GA66-prove-smt-contract-div-and-pattern-bind.md) | P1 | S | – | done |
| GA67 | [網羅性検査（`src/exhaustiveness.rs`）が 128 バイト以上のバイト列リテラル `"..."B` または 128 要素の配列パターンの後に `[..]` を置く網羅的な `match` を誤って `E1021` で拒否する](_completed/GA67-exhaustiveness-long-bytestring-signature.md) | P2 | S | – | done |
| GA68 | [`ranges_flow.rs` が式の中の代入より後の `mut` ローカルの事実でその式を判定し、代入前に読んだオペランドの境界検査が消えて配列の領域外を読み書きする](_completed/GA68-ranges-flow-facts-after-own-assignment.md) | P0 | S | – | done（2026-12-24。PW12 で `Walk::reads` に読んだ時点の `mut_locals` と有効条件事実を記録し、`If` 分岐判定を分岐代入変数単位で無効化） |
| GA69 | [参照先のリージョンを書いた排他参照（`ref mut {r} T {s}`）へ入力を格納する関数に一時値を貸すと、`Checker::store_arguments` が格納される借用を書き込み先の所有者へ足さず、解放後の値を読み出すプログラムが `check` を通る](_completed/GA69-region-contract-stores-borrow-of-temporary.md) | P0 | S | – | done（2026-12-25。PW13 でリージョン契約格納時の一時値借用を拒否） |
| GA70 | [型付き AST 簡約パス（`src/llvm_simplify.rs`）が貸した一時値を `let` 束縛へ移して本体より先に解放し、`-O1`〜`-O3` で解放済みヒープの読み出し・誤った計算結果・コンパイラの panic・解放順の逆転が起きる](_completed/GA70-simplifier-lent-temporary-lifetime-and-release-order.md) | P0 | M | – | done（2026-12-24。PW12 で `owns_statement_temporary` による一時値寿命保護、kind 5 解放対象 2 個以上の展開拒否、`pipe_pre` 拒否を実装） |
| GA71 | [簡約パスの `stage_piped_before_hoist` が `場所 \|> { let ..; f }` の左辺の借用先を場所のコピーに置き換え、`-O1`〜`-O3` で `ref mut` の書き込みが失われ、所有者が空になり、解放済みのバッファを読み出す](_completed/GA71-simplifier-pipe-block-copies-borrowed-place.md) | P0 | S | – | done（2026-12-24。PW12 で `stage_piped_before_hoist` を `Option` 化し、一時値再借用を拒否したうえで場所参照を `head_hoist` 先頭へ束縛） |
| GA72 | [ストリーム融合（`src/fusion_law.rs`）が、プロデューサとコンシューマの間の文と平坦な builder の文を、ムーブと束縛の位置を検査せずに並べ替え、`-O1`〜`-O3` で解放済みメモリの読み出し・誤った計算結果・コンパイラの panic が起きる](_completed/GA72-fusion-moves-statements-across-producer.md) | P0 | M | – | done（2026-12-24。PW12 で `TypedExpr::consuming_use` による P 所有ローカル消費検出と平坦 P1 ビルダー `body_bindings` のスコープ検査を実装） |
| GA73 | [ストリーム融合（`src/fusion_law.rs`）が `return`・`break`・`continue` を前提の検査に入れておらず、`-O1`〜`-O3` でプロデューサのトラップが起きなくなるか、`-O0` と異なる値を返す](_completed/GA73-fusion-ignores-exits-of-producer-and-consumer.md) | P1 | S | – | done |
| GA74 | [直列コールバックの解析（`body_uses_callback_serially`）が `match` のパターンに書いたアクティブパターン認識関数の呼び出しを調べないため、認識関数が返したコールバックの複製による返却・重複渡し・再入でも排他借用の捕捉が `E1005` にならず、解放後のヒープ領域を読むプログラムが `check` を通る](_completed/GA74-serial-callback-analysis-skips-active-pattern-steps.md) | P0 | S | – | done（2026-12-25。PW13 で直列コールバック解析に `match` パターンステップ走査を追加） |
| GA75 | [`i128`・`i128u` の整数リテラルを並べた `match` が `switch i128` として出力され、AArch64 ネイティブの `-O0` では対象の下位 64 bit だけで節が選ばれて、どのリテラルとも等しくない値でリテラルの節が実行される](_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md) | P1 | S | – | done |

| GA76 | [型付き AST 簡約パス（`src/llvm_simplify.rs`）が、規則 H で残す腕と深さの上限に達したプレースでインライン展開した仮引数を置き換えず、`check` を通るプログラムが `-O1`〜`-O3` でコンパイラの panic（終了コード 101）になる](_completed/GA76-simplifier-unsubstituted-inlined-parameter-panics.md) | P1 | S | – | done |
| GA77 | [ストリーム融合が残す確保サイズの検査（`$wasm.__heap_fits`）のトラップに種別が付かず、`-O1`〜`-O3` で `allocation size overflow`（種別 4）が `numeric runtime trap`（種別 10）として報告される](_completed/GA77-fused-allocation-size-trap-kind.md) | P2 | S | – | done |
| GA78 | [コンパイル時評価（`src/const_machine.rs`）の `Utf8String.of_str` が孤立サロゲートを U+FFFD に置き換え、実行時にはトラップする呼び出しが `E1026` にならずに定数になる](_completed/GA78-const-utf8string-of-str-lone-surrogate.md) | P2 | S | – | done |
| GA79 | [コンパイル時評価（`src/const_machine.rs`）が、`Vec` を持つ局所変数を `match`・`if let`・`for` で読んだ後の再使用と、`Vec` を持たない値で作った局所変数のフィールド・要素への `Vec` を持つ値の代入を、実行時には動くのに `E1026` で拒否する](_completed/GA79-const-eval-vec-holding-locals-false-e1026.md) | P2 | S | – | done |
| GA80 | [丸括弧のパターンをアクティブパターンの引数の式かどうか判定する走査（`src/parse_control.rs` の `pattern_argument_expression`）が、括弧の先頭以外にある負の数値リテラルの `-` を演算子と読み、`((_, -1), _)` や `(Full -1)` などの有効なパターンが `E0002`・`E1020` で拒否される](_completed/GA80-parenthesized-pattern-nested-negative-literal.md) | P2 | M | – | done |
| GA81 | [`let mut` レコードのフィールドへの複合代入（`o.n += 1`、`report.title += "x"`）で、所有権検査がレコード全体をガードし、`string` フィールドの古い値をムーブ済みにするため、仕様が受理するプログラムが `E1014`・`E1012` で拒否される](_completed/GA81-compound-assignment-to-let-mut-record-field.md) | P2 | S | – | done |
| GA82 | [型検査でサフィックスなし数値リテラルだけのグループの型がメンバーの記述順で決まり、整数リテラルが先にある `1 + 2.5`・`[1, 2.5]`・`if c then 0 else 0.5` が `E1005`（`no instance for Float<i32>`）で拒否される](_completed/GA82-unsuffixed-literal-group-typing-order.md) | P2 | M | – | done |
| GA83 | [パターンで分解する `let` と `let ... else` の初期化式にある `ref <rvalue>` の一時値を所有権検査（`src/ownership_control.rs`）がブロックの終わりまで生かし、OWN-034 が `E1013` と定める次の文への借用の持ち越しが受理され、呼び出しへ直接渡した `ref <rvalue>` の解放時点と順序も OWN-034 の文と実装・ほかの文書で食い違う](GA83-destructuring-let-ref-rvalue-and-own-034-wording.md) | P3 | M | – | todo |
| GA84 | [タプル一括代入の重複検査が、境界付きの排他スライス（`ref mut xs[0..]`）を通る要素と、同じ代入で先に代入した変数を添字にする要素（`(i, xs[i], xs[i]) = ...`）を比較せず、同じ配列要素へ 2 回書く代入を `E1014` にしないで受理する](GA84-tuple-assignment-duplicate-element-targets.md) | P3 | S | – | todo |
| GA85 | [`match` の到達不能検査（`src/exhaustiveness.rs` の `intersect`）が、先頭側と末尾側の要素が合計 129 個以上になる残りパターン 2 つの AND と、129 バイト以上のバイト列リテラルと同じ長さの配列パターンの AND を「合致する値がない」と扱い、実行時に選ばれる OR パターンの節に誤った `W1003` を出す](GA85-false-w1003-rest-pattern-intersect-nesting-limit.md) | P3 | S | – | todo |
| GA86 | [匿名関数・`let rec`・`tzroutine` の本体から捕捉した `let mut` 変数全体へ書き込むと、`E1014` の note が `let mut` の宣言を指して「`mut` なしで宣言した」と表示し、help がすでに書いてある `let mut` を勧める](GA86-e1014-note-for-captured-let-mut.md) | P3 | S | – | todo |
| GA87 | [LLVM IR 生成（`src/llvm/emitter_builtins.rs`）の `Int.checked_lcm` が `i128`・`i128u` で `@llvm.umul.with.overflow.i128` を直接出力し、`--backend fast` を明示したビルドが `E2002` で失敗する](GA87-checked-lcm-i128-fast-backend-e2002.md) | P3 | S | – | todo |
| GA88 | [言語仕様・設計文書・`README.md`・Tsuzuri-Reference の 3 種類の記述（`TSUZURI_RANGE_FLAGS` の既定、ジェネリック関数と部分適用の例、`const def` から呼べる文字列関数の一覧）が現在のコンパイラと食い違い、既定のビルドが `nsw`／`nuw` を書かないと読め、例のプログラムと一覧の関数名が `E1005`・`E1013`・`E1026`・`E1002` で拒否される](GA88-docs-mismatches-range-flags-generics-example-const-callable.md) | P3 | S | – | todo |
| GA89 | [リストリテラルを `first :: _` などで分解し、要素か `tail` を move すると、文字列の定数かスタックのメモリを解放して、プログラムが異常終了する](_completed/GA89-list-literal-element-moved-without-relocation.md) | P0 | S | – | done（2026-12-25。PW13 でスタック配置リストリテラル要素の `ListTail` 再配置を追加） |
| GA90 | [作った配列を後の 1 つのループで読むとき、添字・長さ・関数の引数に書いた型変換が無視され、別の値になるか、ビルドが `E2002` で失敗する](_completed/GA90-fusion-ignores-casts-in-indexes-lengths-and-arguments.md) | P0 | S | – | done（2026-12-24。PW12 で `peel_shared_ref` から `Cast` を除外し、`expand_fn_for_fusion` で仮引数型の一致／共有借用化を検査） |
| GA91 | [`if` の両側からローカルな `let rec … and …` の別々の関数を呼ぶと、then 側で分かった値の範囲が else 側の値にも使われ、既定のビルドが誤った値を返すか配列の外を読み書きする](_completed/GA91-let-rec-group-entry-facts.md) | P1 | S | – | done |
| GA92 | [参照の配列を後の `for` で読むとアドレスが要素の値として使われ、作った配列の要素への参照を `new` で集めるとすべてが最後の要素を指す](_completed/GA92-fusion-misreads-reference-elements.md) | P0 | S | – | done（2026-12-24。PW12 で参照要素の余分な `Borrow` 包みを除去し、`NewArray` の `carries_loans` 要素型を融合対象外化） |
| GA93 | [コールバックを `own` なしで受け取る関数を 2 段重ね、内側が `Array.map` などへ渡すと、既定の設定で無効な LLVM IR になり `E2002` で失敗する](_completed/GA93-callback-through-two-wrappers-invalid-ir.md) | P1 | S | GB87 | done |
| GA94 | [値を返すブロックの中で `let … else { continue }` か `else { break }` を書くと、既定の設定で無効な LLVM IR になり `E2002` で失敗する](_completed/GA94-let-else-jump-in-value-block-invalid-ir.md) | P1 | S | – | done |
| GA95 | [`new [T] (n, f)` に引数が 1 つ多いラムダを渡すと、排他で捕捉した変数を持つ関数が配列に残り、要素の中で別の要素を呼ぶと解放した配列を読む](_completed/GA95-partial-callbacks-keep-exclusive-captures.md) | P1 | S | – | done |
| GA96 | [関数を返す関数の呼び出しを引数の中に重ねると、既定の設定のビルド時間が 1 段ごとに 2 倍になる](GA96-exponential-simplify-time-nested-over-application.md) | P3 | S | – | todo |
| GA97 | [`$"…"` や計算の結果を参照の引数に渡すと、呼び出し先がその参照を、値で受け取った `Rc`・`Arc` のセル、添字の結果、`Anchor` に残しても受理され、破棄済みの値を読む](_completed/GA97-callee-keeps-borrow-of-temporary-argument.md) | P1 | M | – | done |
| GA98 | [arm64 の Mac の `tsuzuri test`（`-O0`）で、レジスターに載らないレコードや配列の小さいフィールドが呼び出し先に正しく渡らず、別の値になるか SIGSEGV で終わる](_completed/GA98-arm64-o0-aggregate-argument-layout.md) | P0 | M | – | done（2026-12-24。PW12 で arm64 `-O0` 全経路に `-fno-global-isel` を付与し、4 バイト集約仮引数を `select i1 true` で保護） |
| GA99 | [末尾の呼び出しの引数の中で `return` すると、返した 64 バイト超のレコードが、空の文字列や null のポインターになって届く](_completed/GA99-tail-call-argument-early-return-clobbers-result.md) | P0 | S | – | done（2026-12-24。PW12 で後続引数にジャンプがある場合に `argument_in_place` の結果スロット再利用を抑止） |
| GB01 | [コールバックを入れたレコードを引数に渡し、後の引数が `return`・`break`・`continue`・例外で抜けると、渡した値が 2 回解放されるか漏れるか、スタックのメモリが解放されて、別の値になるか異常終了する](_completed/GB01-jump-after-record-wrapper-argument-double-free.md) | P0 | S | – | done（2026-12-24。PW12 で `eval_specialized_arg` が `active_paths` をゼロ化したレコードを一時値登録し、消費済み一時値を整理） |
| GB02 | [`a == b` や `sizes[key]` の `instance` が、片方のオペランドの借用をもう片方のオペランドのセルに保存しても記録されず、解放済みのメモリを読む](_completed/GB02-operand-store-target-loses-borrow.md) | P1 | S | – | done |
| GB03 | [macOS の arm64 で `tsuzuri bindgen` が生成した宣言を使って C の関数を呼ぶと、レジスターに載らない `bool` や 8・16 ビットの引数が、警告なしに別の値になって届く](_completed/GB03-bindgen-narrow-stack-arguments-apple-arm64.md) | P1 | S | – | done |

| GB04 | [`Seq.map` などのコールバックで起動した tzroutine を `main`・`export`・`test` が待たずに終わり、コールバックが呼ぶ関数のスタックの溢れも検出されない](_completed/GB04-seq-callback-missing-from-concurrency-callgraph.md) | P1 | S | – | done |
| GB05 | [値の破棄で実行される利用者の `Drop.drop` がトラップする関数を、`tsuzuri prove` が `proved` と報告する](_completed/GB05-prove-ignores-traps-in-user-drop.md) | P1 | S | GA66 | done |
| GB06 | [ジェネリック関数とアクティブパターンの契約を、`tsuzuri prove` が何も表示せずに調べないまま、終了コード 0 で成功にする](_completed/GB06-prove-skips-generic-and-active-pattern-contracts.md) | P1 | M | – | done |
| GB07 | [`ubyte` や `bool` の配列を値として渡す `tzroutine` が、スタックの見積もりが小さすぎるためにスタックオーバーフローで終わる](_completed/GB07-tzroutine-stack-bound-undercounts-aggregate-spills.md) | P1 | M | – | done |
| GB08 | [128 KiB のスタックで動く `tzroutine` が溢れた状態で `Net.read` を呼ぶと、エラーにならずに、受信したデータがほかの `tzroutine` のスタックに書き込まれる](_completed/GB08-net-read-frame-jumps-over-tzroutine-stack-guard.md) | P1 | S | – | done |
| GB09 | [大きいローカル配列を持つ関数を 2 段以上の関数から呼ぶ `tzroutine` が、既定の `-O3` でスタックオーバーフローになる](_completed/GB09-tzroutine-stack-bound-ignores-llvm-inlining.md) | P1 | M | – | done |
| GB10 | [`$"{price:.2} …"` のように `d128`・`f128` を小数の桁数付きで埋め込み、同じ補間の後のプレースホルダーで `return`・`break`・`continue`・例外が起きると、書式のバッファ（`d128` では約 6 KB）が毎回漏れる](_completed/GB10-jump-leaks-formatted-hole-buffer.md) | P1 | S | – | done |

| GB14 | [同じ共有参照をほかの場所でも借りていると、その参照を持つ値を move できず、`parts = Vec.add text parts` のような安全なコードが `E1014` になる](_completed/GB14-move-of-shared-reference-holder-rejected-while-reborrowed.md) | P2 | S | – | done |
| GB15 | [コールバックを `Array.iter` に渡すだけの関数と、`List.map`・`List.fold` に、外側の `let mut` を変えるラムダを渡すと拒否される](_completed/GB15-serial-callback-forwarding-and-list-fold-rejected.md) | P2 | S | – | done |
| GB16 | [関数の結果やリテラルに `?[k]`・`k?@[…]` を使うと、要素が `Copy` でも `E1013` になる](_completed/GB16-optional-index-of-temporary-rejected.md) | P2 | S | – | done |
| GB17 | [引数をセルに保存する関数の部分適用をレコードのフィールドに入れて `hold.set f` と呼ぶと、局所値の借用を渡していないのに `E1013` で拒否される](_completed/GB17-stored-callback-through-adapter-rejected-as-local-borrow.md) | P2 | M | – | done |
| GB18 | [`lhs \|> f a` の `a` が `lhs` より先に評価されて別の値になるか解放済みのメモリを読み、`Drop` を持つ値を中に持つ値がトラップより先に解放される](_completed/GB18-fusion-pipe-argument-order-and-nested-drops.md) | P0 | S | – | done（2026-12-24。PW12 でパート A のパイプ左辺先頭評価を 3 経路すべてで修正。パート B は D-75 に従い `GC35` へ委譲） |
| GB19 | [`pure def` の名前をコールバックに渡すと、GPU の操作が `E1018`、リージョン量化の引数が `E1013` で拒否され、小さい `Parallel.*` の逐次の経路も使われない](_completed/GB19-pure-def-callback-hidden-by-purity-cast.md) | P2 | S | – | done |
| GB20 | [`Context` のハンドルが drop された後は、親を取り消しても期限が来ても `done` のチャンネルが閉じず、待っている tzroutine が終わらない](GB20-context-done-outlives-last-handle.md) | P2 | M | – | todo |
| GB21 | [レコードのフィールドや配列に入れた関数を通る再帰がプリエンプトされず、`--backend fast` と `tsuzuri test` でほかの `tzroutine` が計算の終わりまで待たされる](GB21-recursion-through-data-has-no-preemption-check.md) | P2 | S | – | todo |
| GB22 | [具体的な型の `instance` に書いたメソッドが、`tsuzuri test` の折り返しの報告にもカバレッジにも入らない](GB22-overflow-report-and-coverage-skip-instance-methods.md) | P2 | S | – | todo |
| GB23 | [`tsuzuri bench` が、入力の変わらない計算をループの外へ移した後の時間を測り、数百マイクロ秒の処理を 0.3 ns と報告する](GB23-bench-hoists-work-out-of-measured-loop.md) | P2 | S | – | todo |
| GB24 | [`tsuzuri test --coverage` が、`return`・`break`・`continue`・`let!`・`@checked` の例外で飛ばした後ろの行を、実行した行として数える](GB24-coverage-counts-lines-after-early-exit.md) | P2 | M | – | todo |
| GB25 | [関数値の配列を `Parallel.map_ref` で呼ぶ関数が、同じモジュールに無関係な関数を足すと `E1013` になる](GB25-parallel-map-over-closures-rejected-by-unrelated-functions.md) | P3 | S | – | todo |
| GB26 | [`Routine.scope` に参照を持つレコード・タプル・`Tensor.View` を共有させると、関数値がなくても `E1013` で拒否される](GB26-routine-scope-rejects-shared-value-holding-references.md) | P3 | S | – | todo |
| GB27 | [末尾呼び出しにそのまま渡す 64 バイト超の仮引数が、後の引数の `return` で抜けると、最初ではなく最後に解放される](GB27-tail-jump-forwarded-parameter-drop-order.md) | P3 | S | – | todo |
| GB28 | [大きいローカル配列でメインスレッドのスタックが溢れると、`trap: stack overflow` を出さずに SIGSEGV で終わる](GB28-main-stack-overflow-without-report.md) | P3 | S | – | todo |
| GB29 | [`@link` のライブラリ名だけを変えて `tsuzuri test` か `bench` を実行すると、前の名前でリンクした古い実行ファイルがキャッシュから実行される](GB29-test-runner-cache-key-misses-link-attribute-names.md) | P3 | S | – | todo |
| GB30 | [`Gen.for_all` が反例を見つけても、縮小の途中で性質がトラップするか時間切れになると、反例・シード・ケース番号が何も出力されない](GB30-property-counterexample-lost-while-shrinking.md) | P3 | S | – | todo |
| GB31 | [`try` の中で、`@checked` を含むラムダや `Maybe { }` のブロックを実行してあふれると、トラップせずに呼び出し側のハンドラーへ進む](_completed/GB31-inlined-checked-body-caught-by-caller-try.md) | P0 | S | – | done（2026-12-24。PW12 で `llvm_ce_inline::raises` と `caught` 状態により `try` 内での `@checked` 本体のインライン展開を拒否） |
| GB32 | [参照を排他スライス `ref mut [ref T..]` に書き込む関数を呼ぶと、既定の `-O3` で呼び出し元の変数が初期化されず、スタックの未初期化のメモリを読む](_completed/GB32-nocapture-exclusive-slice-elements.md) | P0 | S | – | done（2026-12-24。PW12 で `TypeContext::reaches_with_views` を追加し、`nocapture`/`callbacks` 判定に排他スライス要素を算入） |
| GB33 | [後ろの引数の中で `return` などで抜けると、既定の最適化で、評価を終えた引数の解放の順が変わる](_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md) | P2 | S | – | done |
| GB34 | [既定の最適化で、捕捉のないローカルな `let rec` がループにならずスタックがあふれ、関数値を介した再帰呼び出しは逆にループになって `Drop` が早く動く](_completed/GB34-simplifier-keeps-tail-call-kinds.md) | P1 | S | – | done |
| GB35 | [`Math.floor_div 2.5 0.7` が 3 ではなく 2 を返し、`Math.ieee_remainder` が非正規化数に近い除数で、最も近い整数商ではない余りを返す](_completed/GB35-floor-div-and-ieee-remainder-wrong-integer-quotient.md) | P1 | S | – | done |
| GB36 | [ホストの関数の中で呼んだ `tsuzuri_try_<name>` がトラップすると、呼び出し元が持つ `Mutex` が解放され、tzroutine のワーカーではプロセスが SIGSEGV で終わる](_completed/GB36-trap-boundary-restores-caller-thread-state.md) | P1 | M | – | done |

| GB37 | [ホストのスレッドが共有の `Anchor` か `MainThread.post` を通して終わらせる待ちが、デッドロックと判定され、プロセスがトラップで終わる](_completed/GB37-false-deadlock-while-host-thread-will-wake.md) | P1 | M | – | done |
| GB38 | [`--wasm-feature threads` で、`DataChannel` で受け渡しをする 2 つのチャンクのほかに、Worker の数以上のチャンクがあると、デッドロックと判定されてトラップする](_completed/GB38-wasm-threads-false-deadlock-help-rule.md) | P1 | M | – | done |
| GB39 | [`@cpu ["avx2"]` の関数が `mask8x32` を関数に渡すか受け取ると、AVX2 のある x86-64 で値が壊れ、借りただけの配列が書き換わるか SIGSEGV で終わる](GB39-mask8x32-crosses-cpu-version-boundary.md) | P1 | S | – | done |

| GB40 | [行ごとに大きさが違う正則行列で、`Linalg.det` が 0、`Linalg.slogdet` が `-inf` を返し、`Linalg.solve`・`Linalg.inv` が `SingularMatrix` を返す](_completed/GB40-linalg-pivot-tolerance-false-singular.md) | P1 | S | – | done |
| GB41 | [`Linalg.svdvals [[4, 5], [2, 0], [6, 2]]` や、39 点を通る直線の `Polynomial.fit 1` が、収束しているのに `DidNotConverge` を返す](_completed/GB41-svd-rotation-threshold-never-settles.md) | P1 | S | – | done |
| GB42 | [`Linalg.cholesky_solve` に、因子のバッチとベクトルの右辺を渡すと、形も値も誤った結果か、誤った `ShapeMismatch` を返す](_completed/GB42-cholesky-solve-batched-factor-vector-rhs.md) | P1 | S | – | done |
| GB43 | [`Linalg.einsum "...i,...i->..."` に、`...` の軸の数が違うオペランドを渡すと、エラーではなくトラップになる](_completed/GB43-einsum-ellipsis-different-ranks-trap.md) | P1 | S | – | done |
| GB44 | [macOS で、Unix ソケットのクライアントが書き込んですぐ閉じると、`Net.accept_unix` がその接続を届いたデータごと捨て、次の接続を待ち続ける](_completed/GB44-net-accept-unix-drops-closed-client-on-macos.md) | P1 | S | – | done |
| GB45 | [`Maybe { }` と `Result { }` のブロックは、捕捉した `Arc` の所有者の数と `Drop` の動く時点が、同じ処理を `Maybe.map` や自作のビルダーで書いたときと違う](_completed/GB45-maybe-result-blocks-keep-arc-owners-and-drop-time.md) | P2 | S | – | done |
| GB46 | [自分で宣言したアクティブパターンのケース名（`Empty` など）が、ほかのモジュールの `private` な共用体のケース名と同じだと、パターンに書けず `E1022` になる](_completed/GB46-private-case-hides-own-active-pattern.md) | P2 | S | – | done |
| GB47 | [`Iterator` を実装したレコードが 43 個あるか、`dyn` 型を使うプログラムに数百のインスタンスがあると、重なり得ないインスタンスまで重複検査の上限に数えられ、`E1017` で拒否される](_completed/GB47-instance-overlap-budget-counts-disjoint-heads.md) | P2 | S | – | done |
| GB48 | [関数型の別名をシグネチャの結果に書いた `def` やメソッドは、別名の中の引数を名前で受け取ると `E1006` で拒否される](_completed/GB48-function-type-alias-parameter-count.md) | P2 | M | – | done |
| GB49 | [`f64` の `Math.sinh`・`cosh`・`tanh`・`asinh`・`acosh`・`atanh`・`sinc` と `f32` の `Math.atan2` の誤差が、文書の約束の 1 ulp を超え、`Math.logaddexp` は打ち消し合う引数で 1 桁も合わない](GB49-elementary-functions-exceed-one-ulp.md) | P2 | M | – | todo |
| GB50 | [`Complex.pow` で 0 を 2 乗すると NaN になり、`Complex.tanh`・`exp`・`sqrt`・`log` と複素除算も、途中の値がオーバーフローかアンダーフローすると、NaN・`inf`・桁を失った値を返す](GB50-complex-functions-nan-from-intermediate-overflow.md) | P2 | M | – | todo |
| GB51 | [`Mutex` などを使う `export` を 1 度呼んだホストのスレッドが残っていると、誰も起こせない待ちが報告されず、止まったままになる](GB51-idle-host-thread-silences-deadlock-report.md) | P2 | M | GB37, GB36 | todo |
| GB52 | [コレクションの 44 関数が、要素・値・優先度に関数や参照を入れると `E1013`・`E1014` で使えない](GB52-std-functions-reject-function-and-reference-elements.md) | P2 | M | – | todo |
| GB53 | [NaN を含むタプルやレコードをキーにすると、`PriorityQueue`・`sort_by`・`bsearch`・`SmallVec` の比較の順が狂う](GB53-nan-inside-keys-breaks-library-orders.md) | P2 | M | – | todo |
| GB54 | [`@no_trap`・`@no_alloc`・`@terminates` の検査が、排他スライス `ref mut [(T -> U)..]` で受け取った関数値を呼ぶ関数を受理する](_completed/GB54-effects-callbacks-in-exclusive-slices.md) | P2 | S | – | done（2026-12-26、PW20） |
| GB55 | [`check` が受理する `@cpu` 関数のビルドが、`-O0` の LLVM の内部エラーか、`-O` とターゲットで変わる `E1005` で失敗する](GB55-cpu-functions-accepted-by-check-fail-to-build.md) | P2 | M | – | todo |
| GB56 | [`Tensor.digitize` に単調減少の `bins` を渡すと、`right` の意味が逆になり、境界に等しい値が隣のビンに入る](GB56-tensor-digitize-decreasing-bins-right-flag.md) | P2 | S | – | todo |
| GB57 | [`Tensor.median` と分位点が、大きい `f16`・`f32` のテンソルで違う要素を選び、無限大や大きな値のデータで NaN や無限大を返す](GB57-tensor-quantile-positions-and-interpolation.md) | P2 | S | – | todo |
| GB58 | [wasm32（Node.js）で、ほかの `tzroutine` がソケットを閉じると、待っている `Net.read` は「相手の送信終了」を返し、待っている `Net.write` は終わらない](GB58-net-wasm-close-wakes-read-and-write.md) | P2 | S | – | todo |
| GB59 | [名前付き Region の型（`ref {r} T`）をフィールドに持つ型が 1 つあると、`tsuzuri kg diagram types` と `views/types.mmd` の図全体を Mermaid が読めない](_completed/GB59-diagram-types-escape-region-braces.md) | P2 | S | – | done（2026-12-26、PW20） |
| GB60 | [`tsuzuri kg diagram ownership` が、受理されたプログラムの変数を「移動か解放の後に借用した」と描き、100 件より後の出来事を知らせずに省く](_completed/GB60-diagram-ownership-false-transitions-and-lost-events.md) | P2 | M | – | done（2026-12-26、PW20） |
| GB61 | [`do! IO.puts cost` などにある名前を言語サーバーの名前の変更が書き換えず、変更後のプログラムが黙って別の値を返す](_completed/GB61-lsp-rename-misses-uses.md) | P2 | M | – | done（2026-12-26、PW20） |
| GB62 | [`do!` か `let!` のある本体の `let item: Item = …` の `Item` が参照として記録されず、レコードの名前の変更が拒否され、非推奨の型の警告 `W1005` も出ない](_completed/GB62-type-annotation-in-do-body-has-no-reference.md) | P2 | S | – | done（2026-12-26、PW20） |
| GB63 | [借用した `Maybe`・リスト・配列の中の `Owned.Function` を、パターンで変数に束縛すると `E1012` で拒否される](_completed/GB63-pattern-view-of-owned-function-rejected.md) | P2 | S | – | done |
| GB64 | [所有する `Owned.Function` のリストを `job :: rest` で分解すると、消費する腕にならず `E1012` で拒否される](_completed/GB64-consuming-list-arm-rejects-owned-functions.md) | P2 | S | GB63 | done |
| GB65 | [インスタンスの文脈に `Copy<'a>` を書いても、`'a` のレコードやタプルが `Copy` だと認められず、`E1027` で拒否される](_completed/GB65-marker-constraints-not-entailed-structurally.md) | P2 | M | – | done |
| GB66 | [`pure` の関数型が期待される場所に `\a -> \b -> 式` を書くと `E1003`、`pure` な関数を返す普通の `def` を `\k -> \a -> 式` と書くと `E1006` で拒否される](GB66-pure-function-type-nested-lambda-rejected.md) | P3 | S | – | todo |
| GB67 | [`Tensor.unique` などの集合の関数が、NaN を含むタプルやレコードをすべて同じ要素とみなして消す](GB67-tensor-set-functions-merge-elements-with-nan.md) | P3 | S | – | todo |
| GB68 | [`Tensor.correlate` の `Same` で、第 1 引数が短くて長さが偶数のとき、結果が 1 つずれた範囲になる](GB68-tensor-correlate-same-shorter-left-window.md) | P3 | S | – | todo |
| GB69 | [`Tensor` の `stack`・`cov`・`arange_f64` が、極端な引数で、エラーの代わりのトラップ、形とデータの合わないテンソル、空の結果になる](GB69-tensor-stack-cov-arange-edge-arguments.md) | P3 | S | – | todo |
| GB70 | [`tzroutine` が初めてソケットを待つときに記述子が足りないと、記述子が空いた後も、ソケットを待つ `tzroutine` が 1 つにつき OS スレッドを 1 本ずつ使い続ける](GB70-netpoller-retry-after-descriptor-exhaustion.md) | P3 | S | – | todo |
| GB71 | [`Net.ListenOptions` の `reuse_port` は macOS でも接続を負荷分散すると文書にあるが、実際は、最後に `bind` した listener がすべての接続を受け取る](GB71-net-reuse-port-macos-documentation.md) | P3 | S | – | todo |
| GB72 | [wasm32（Node.js）で、`Net.set_keepalive` が 1 秒未満の時間を設定せずに `Ok` を返し、`Net.bind_unix` と `Net.close_unix_listener` の結果も文書と違う](GB72-net-wasm-keepalive-and-unix-socket-results.md) | P3 | S | – | todo |
| GB73 | [`tsuzuri explain` のページが、廃止した edition への移行や `--edition`・`--warn canonical` を勧め、そのとおりにするとコンパイラが拒否する](GB73-explain-pages-describe-removed-editions.md) | P3 | S | – | todo |
| GB74 | [利用者向けリファレンスが、存在しない 7 つの標準ライブラリの名前（`Seq.init`・`Gen.map2`・`Once.do_` など）を使うように書いている](GB74-reference-names-missing-from-std.md) | P3 | S | – | todo |
| GB75 | [孤立サロゲートを含む文字列を `Debug.print` や `Utf8String.of_str` に渡すと、トラップの理由が `invalid Unicode encoding` ではなく `numeric runtime trap` になる](GB75-lone-surrogate-trap-kind.md) | P3 | S | – | todo |
| GB76 | [文書が、受理される補間 `$"{ref (f x)}"` を `E1013` と書き、`E1006` になる `Fft.options ()` を正しい呼び方として書いている](GB76-interpolated-ref-and-nullary-call-documents.md) | P3 | S | – | todo |
| GB77 | [`tsuzuri kg diagram` の `transitions` が関数のする遷移を省き、`calls` が確保・コピー・トラップの色を付けず、`layout` が `@packed` の位置を誤る](GB77-diagram-missing-transitions-effect-colors-packed-layout.md) | P3 | M | – | todo |
| GB78 | [パス依存のライブラリのファイルから名前を変えると、開いている利用側のプロジェクトの呼び出しが古い名前のまま残り、`E1002` になる](GB78-lsp-rename-across-path-dependents.md) | P3 | M | – | todo |
| GB79 | [`Array.map halve` の `halve` や `let! x = m` の `m` で「定義へ移動」が動かないか別の名前へ移動し、ホバーが違う型を表示する](GB79-lsp-definition-of-generated-locals.md) | P3 | S | – | todo |
| GB80 | [`.tzlib` の依存にある関数の名前を変えると、言語サーバーがビルドキャッシュの展開先を編集し、次のビルドで元に戻って `E1002` になる](GB80-lsp-rename-edits-tzlib-cache.md) | P3 | S | – | todo |
| GB81 | [`Vec.append a b` は `b` の後に `a` をつなぐが、仕様は `append` が F# の順（`a`、`b`）だと書いている](GB81-vec-append-order-contradicts-argument-rule.md) | P3 | S | – | todo |
| GB82 | [CRC-32・CRC-32C・Adler-32 の C の関数が、最初の呼び出しでメモリに書くのに、LLVM IR で `readonly` と宣言されている](GB82-checksum-runtime-functions-declared-readonly.md) | P3 | S | – | todo |
| GB83 | [`tsuzuri guide --level 1` が、早期リターンの `return` と `let (a, b) = pair` は使えないと説明している](GB83-guide-denies-early-return-and-let-patterns.md) | P3 | S | – | todo |
| GB84 | [`{ x }` や不変の `let` に写した値が、既定の最適化で元の変数そのものに戻り、`x` への代入の後に解放済みのメモリか別の値を読む](_completed/GB84-simplify-keep-value-when-place-replaces-it.md) | P0 | S | – | done（2026-12-24。PW12 で `is_live_place`/`as_value` を 6 箇所に適用し、ガードなし `!needs_drop` `match` 例外を維持） |
| GB85 | [`ref (値)` の一時値が、既定の最適化で、文の終わりを過ぎても解放されず、`Drop` が解放済みのメモリを読むか、デッドロックになる](_completed/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md) | P1 | S | – | done |
| GB86 | [ループで読む配列を作る関数か、配列を受け取って読む関数が持つ値の解放が、呼び出し元の残りの文の後まで遅れる](_completed/GB86-fusion-delays-drops-of-callee-locals.md) | P0 | M | – | done（2026-12-24。PW12 で解放影響 3 分類を導入し、観測可能解放と `wasm_limited_heap` 下の確保前解放遅延を防止。`slots 3` は `GB88` B 依存） |
| GB87 | [借りた関数 `ref f` をそのまま返す関数を呼ぶと、既定の最適化で、結果が解放済みのコピーを指し、呼び出すとクラッシュする](_completed/GB87-simplify-borrowed-callback-copy-dangles.md) | P1 | S | – | done |
| GB88 | [`Array.filter` の後に要素の型を変える `Array.map` と、作った配列を写して読み返す関数が、既定の設定でコンパイラのパニックになる](_completed/GB88-fusion-panics-on-new-element-type-and-lost-binding.md) | P1 | S | – | done |
| GB89 | [配列の融合を重ねると、負の長さやメモリーの上限のトラップが消えるか、別のトラップが先に起きる](_completed/GB89-fusion-loses-negative-length-and-heap-limit-traps.md) | P1 | S | GA77 | done |
| GB90 | [`@no_trap` の検査が、負の容量でトラップする `Vec.with_cap`・`Vec.reserve`・`Vec.reserve_mut` を受理する](_completed/GB90-no-trap-accepts-negative-vec-capacity.md) | P2 | S | – | done（2026-12-26、PW20） |
| GB91 | [値を解放する時点か順序が、仕様の文と実際の動作で 5 か所違い、そのうち 2 か所は最適化レベルで順序が変わる](_completed/GB91-drop-order-spec-and-implementation-mismatches.md) | P2 | L | – | done |
| GB92 | [`@packed` のレコードの `deriving (Decode)` が、ビット幅に入らない数値を下位ビットだけに切り詰めて `Ok` を返す](GB92-packed-record-derived-decode-range-check.md) | P2 | M | – | todo |
| GB93 | [`TensorCodec.decode_text` が TSV の行頭の空のフィールドをエラーにせずに捨て、値が左の列へずれる](GB93-tsv-empty-first-field-dropped.md) | P2 | S | – | todo |
| GB94 | [`TensorCodec` の復号が重なった ZIP エントリと不正な Huffman 符号を受理し、Safetensors では自分が書いたヘッダーを読めないことがある](GB94-tensor-codec-malformed-input-checks.md) | P2 | M | – | todo |
| GB95 | [`IO.try_puts` が一度失敗すると、その後は書き込めても `WriteFailed` を返し続け、`IO.try_gets` が一度失敗すると、入力の終端が `None` にならず `ReadFailed` のままになる](GB95-io-try-functions-report-earlier-stdio-error.md) | P2 | S | – | todo |
| GB96 | [`BufIo.read_line` をタイムアウトなどのエラーの後に呼び直すと、行末の `\r` が残ることと、改行のない最後の行が `Ok false` になることがある](GB96-bufio-read-line-resumed-after-error.md) | P2 | S | – | todo |
| GB97 | [`File.Handle` を `BufIo` で読むとき、1 GiB を超える読み込み先かバッファを渡すと、ファイルを読まずに `invalid input` になる](GB97-bufio-file-reads-above-1gib.md) | P2 | S | – | todo |
| GB98 | [`IO.gets` の後に `File.stdin ()` から読むと、行と一緒に届いた続きのバイトが読めず、終端と報告されるか、入力を待ち続ける](GB98-io-gets-then-file-stdin-loses-buffered-bytes.md) | P2 | M | – | todo |
| GB99 | [無限大か NaN の `const` を使う緩い GPU カーネルが受理され、WebGPU デバイスで呼ぶとシェーダーの作成に失敗してトラップする](GB99-gpu-relaxed-nonfinite-constant-invalid-wgsl.md) | P2 | S | – | todo |
| GC01 | [受理された GPU カーネルに有効な WGSL か SPIR-V がなく、WebGPU か Vulkan のデバイスで呼ぶとトラップする（`()` の比較、8,192 バイトを超える変数、別の整数型のシフト量）](GC01-gpu-accepted-kernels-without-valid-wgsl-or-spirv.md) | P2 | M | – | todo |
| GC02 | [`build --emit app` の配置が失敗すると、出力先に後から現れた他人のディレクトリや別のビルドのバンドルが消え、自分が作ったバンドルが次のビルドで `E2003` になることもある](GC02-app-bundle-publication-deletes-or-refuses-existing-output.md) | P2 | M | – | todo |
| GC03 | [`Info.plist` に足すファイルの `<date>` が 20 バイトで、ASCII でない文字を含むと、コンパイラがパニックする](GC03-plist-date-with-multibyte-character-panics.md) | P2 | S | – | todo |
| GC04 | [macOS で `-g --lto thin` を付けたビルドが成功しても、`.dwarf` と `.dSYM` に関数も行も 1 つも入らない](GC04-macos-thin-lto-debug-info-lost.md) | P2 | S | – | todo |
| GC05 | [macOS で `TSUZURI_LINKER=lld` を設定すると、`--lto thin` のビルドと、IR が 192 KiB 以上のプログラムの既定のビルドが `E2002` で失敗する](GC05-macos-lld-thinlto-cache-flag.md) | P2 | S | – | todo |
| GC06 | [言語仕様と README が、`-O0` のビルドの既定のコード生成器を `llvm` と書き、Windows AArch64 では高速バックエンドを使えないと書いている](GC06-default-o0-backend-documents.md) | P3 | S | – | todo |
| GC07 | [言語仕様・アーキテクチャ文書・`tsuzuri-docs`・`E1015` のメッセージに、今のコンパイラと違う説明が残っている](GC07-language-reference-contradictions.md) | P3 | M | – | todo |
| GC08 | [重複キーの後ろに別の誤りがある入力で、`Json.decode_utf8` と `Cbor.decode` が重複キーではなく後ろの誤りを返す](GC08-decoders-report-later-error-before-duplicate-key.md) | P3 | S | – | todo |
| GC09 | [手書きの `decode` が位置のあるエラーを返すと、`Json.decode_utf8` が外側のテキストの誤りとして扱い、本当の誤りを報告しない](GC09-streaming-json-decode-misreads-user-error-offset.md) | P3 | S | – | todo |
| GC10 | [`Json.put_raw` が入れ子の上限 128 段を検査せず、`Json.parse` が読めない JSON を書いて `Ok` を返す](GC10-json-put-raw-ignores-depth-limit.md) | P3 | S | – | todo |
| GC11 | [`--wasm-host wasi` では、NUL を含む名前の `Env.var` が `InvalidInput` ではなく `None` を返し、1970 年より前のファイルの `modified_ns` が 2262 年の値になる](GC11-wasi-env-var-nul-and-pre-1970-mtime.md) | P3 | S | – | todo |
| GC12 | [`Gpu.reduce` は 3 要素以上でオペランドの順序を入れ替えるのに、`combine` に交換律が要ることがどの文書にもなく、`Parallel.reduce` と違う値が黙って返る](GC12-gpu-reduce-operand-order-undocumented.md) | P3 | S | – | todo |
| GC13 | [`build --emit app` が `resources` のディレクトリの中の誤りをコンパイルとリンクの後まで報告せず、別のリンクを通って外へ出るシンボリックリンクはコピーしてしまう](GC13-app-bundle-resource-checks-late-and-link-chain-escape.md) | P3 | M | – | todo |
| GC14 | [9 段以上の深さにある `<data>` が、`plutil -convert xml1` と違う短い行で `Info.plist` に書かれる](GC14-plist-deep-data-lines-differ-from-plutil.md) | P3 | S | – | todo |
| GC15 | [仕様が「返すことはありません」と書いている `Os.ErrorKind.Interrupted` が、`Net` の `*_ctx` 関数のキャンセルと、割り込まれた `Dir.ls`・`Dir.make` などから返る](GC15-os-interrupted-reaches-the-caller.md) | P3 | S | – | todo |
| GC16 | [Windows で `Dir.ls "C:"` が、ドライブ C のカレントディレクトリではなく `C:\` の一覧を返す](GC16-windows-dir-ls-of-a-drive-lists-its-root.md) | P3 | S | – | todo |
| GC17 | [macOS の `--freestanding` の object が、仕様の一覧にない C の関数 `memset_pattern16` と `bzero` を参照する](GC17-freestanding-object-refers-to-memset-pattern16-and-bzero.md) | P3 | S | – | todo |
| GC18 | [レコードや文字列の固定長配列を関数に渡すと、wasm32 の既定のビルドが `unreachable` でトラップし、同じ原因で native の小さい関数の呼び出しがインライン展開されない](_completed/GC18-thinlto-unify-equal-struct-layouts.md) | P1 | S | – | done |

| GC19 | [ほかの tzroutine がブロッキング呼び出しに入ると、空いた P が使われず、走れる tzroutine がその呼び出しの終わりまで走らないことがある](_completed/GC19-wake-an-idle-processor-after-handoff-and-yield.md) | P1 | S | – | done |
| GC20 | [ブロッキング呼び出しから戻った tzroutine がプリエンプトされなくなり、ほかの tzroutine が走らないままになることがある](_completed/GC20-refresh-running-record-after-blocking-call.md) | P1 | S | – | done |
| GC21 | [大きい配列の複製や長い文字列の比較をくり返すループがプリエンプトされず、ほかの tzroutine が走らないままになる](_completed/GC21-preempt-loops-of-bulk-copies-and-fills.md) | P1 | M | – | done |
| GC22 | [同じソケットを 2 つ以上の tzroutine が待つと、データや接続が届いているのに、1 つが起こされないままになることがある](_completed/GC22-keep-readiness-for-every-waiter-of-a-socket.md) | P1 | S | – | done |
| GC23 | [一時配列をまとめて作って捨てるループが、WebAssembly でだけ 1 回ごとにヒープを伸ばし、約 200 KB しか使わないのに 195 回で中断する](_completed/GC23-wasm-heap-grows-every-round.md) | P1 | S | – | done |

| GC24 | [`65536 * 65536 > 0` のように `i64` の被演算子がない比較を含む定数が、配列の長さと `::<B>` の引数では、値として使うときと違う値になる](_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) | P1 | S | – | done |
| GC25 | [大きい `Maybe` の値などを多く作る `tzroutine` が、`--backend fast` でビルドしたときだけスタックオーバーフローで終わる](GC25-fast-backend-tzroutine-stack-bound.md) | P2 | S | – | todo |
| GC26 | [ループで読み終えた配列の `t.length` を文字列に埋め込むとコンパイラがパニックし、`ref` で渡すと SIGSEGV になり、要素数の式が変えた変数を初期化関数が変える前の値で読む](_completed/GC26-fusion-replaces-borrowed-or-late-array-length-by-its-count.md) | P0 | S | – | done（2026-12-24。PW12 で `replace_length_of` を `Length` ノードに限定し、`capture_bindings` を `$fuse_n` 後に評価） |
| GC27 | [関数ガードの条件に `s.ready` や `String.has_pfx "--" word` を書くと、パターンとして読まれてコンパイルエラーになる](_completed/GC27-function-guard-condition-read-as-pattern.md) | P2 | S | GA80 | done |
| GC28 | [書き手が途切れない `RwMutex` では、待っている `with_read` が、書き込みが全部終わるまで入れない](GC28-rwmutex-readers-starve-under-continuous-writers.md) | P2 | M | – | todo |
| GC29 | [新しい tzroutine の 1 回目の `select` は、すぐにできるアームが複数あると、ほとんどが同じアームを選ぶ](GC29-select-first-choice-of-new-tzroutines-is-not-random.md) | P2 | S | – | todo |
| GC30 | [有理数の `Monoids.Sum` を `Parallel.fold` で畳み込むと、`Array.fold_monoid` が値を返す入力でトラップすることがあり、逆もあるのに、仕様は「トラップすること自体は同じ」と約束し、`--report parallel` も置き換えを勧める](GC30-parallel-fold-partial-combine-trap-contract.md) | P2 | S | – | todo |
| GC31 | [`new [T; N] (count, initializer)` と書くと、`E1005` を報告せずに、コンパイラと言語サーバーがパニックして終わる](_completed/GC31-new-fixed-array-reports-e1005.md) | P2 | S | – | done |
| GC32 | [`[ubyte; 1000]` のような値を関数値に渡すと、WebAssembly の build は成功するのに、引数が 1,000 個を超える関数ができて、モジュールをロードできない](GC32-wasm-more-than-1000-parameters.md) | P2 | M | – | todo |
| GC33 | [型の中の定数式で、期待する型がある呼び出し、選ばれない分岐のゼロ除算、別のモジュールの定数が、正しいプログラムでも拒否される](_completed/GC33-type-level-constant-expressions-rejected.md) | P2 | M | – | done |
| GC34 | [利用者の型の `a + b` の結果がオペランドへの参照を残しても受理され、一時値のオペランドは破棄された後に読まれて異常終了し、変数のオペランドは後の代入で結果を変える](_completed/GC34-operator-result-drops-operand-borrows.md) | P0 | M | – | done（2026-12-25。PW13 で算術演算子結果へオペランド借用を維持） |
| GC35 | [関数値やチャネルの中に残った値の `Drop` が数えられず、それを捨てる関数が `@no_trap`・`@no_alloc`・`@terminates` の検査で受理され、ループの融合が `Drop` をトラップより先に実行する](_completed/GC35-hidden-drops-in-effect-checks-and-fusion.md) | P2 | M | GC36, GB89 | done（2026-12-26、PW20） |
| GC36 | [効果の検査が、実行されない `Drop` を数え、`Drop` を持つ値を借用して読むだけの関数と契約を拒否する](_completed/GC36-effect-check-counts-drops-that-never-run.md) | P2 | S | – | done（2026-12-26、PW20） |
| GC37 | [`Array.contains` などの std の関数を `Eq`・`Ord`・`Hash`・`Display` の実装から呼ぶと、`fn rec` と書いても `E1019` で拒否される](_completed/GC37-rec-required-on-std-function-from-instance.md) | P2 | S | – | done |
| GC38 | [コンパイラが受理するプログラムを `tsuzuri fmt` が `E2000 … please report a bug` で拒否する（`{` で始まるプレースホルダー、縦に揃えた `match` のアーム、4 つのまれなレイアウト）](_completed/GC38-fmt-refuses-accepted-layouts.md) | P2 | M | – | done（2026-12-26、PW20） |
| GC39 | [`tsuzuri fix` の「確実な」修正案が、省略記法のフィールド `{ x, y }` を `{ x, _y }` に変えて全体を止め、`to_string` を同じ名前のローカル変数 `str` の呼び出しに変えて結果を変える](_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md) | P2 | S | – | done（2026-12-26、PW20） |
| GC40 | [同じ本体に `do!`・`let!`・`do` の文か末尾の `return 式` があると、`for i = 1 to 3 do` と `downto` のループが `E0002` の構文エラーになる](_completed/GC40-counted-loop-rejected-in-computation-body.md) | P2 | S | – | done |
| GC41 | [`api-diff --effective` が、アクティブパターンのケースのペイロードの変更を報告せず、型検査の後にだけ現れる変更は前後が同じ文で報告する](_completed/GC41-api-diff-active-pattern-payloads.md) | P2 | S | – | done（2026-12-26、PW20） |
| GC42 | [関数の型に書いた `Capture<'a>` が呼び出しで検査されず、`Rc` や `Drop` 型の値を渡しても受理される](_completed/GC42-declared-capture-constraint-not-checked-at-calls.md) | P2 | S | – | done |
| GC43 | [MCP の `tz_check` は、`[capabilities]` で許可していない権限を使うプロジェクトに「OK: 0 errors」と答える（`tsuzuri check` は `E1036` で拒否する）](_completed/GC43-mcp-tz-check-ignores-capabilities.md) | P2 | S | – | done（2026-12-26、PW20） |
| GC44 | [MCP サーバーの答えのパスが誤る（`../app-lib` を `.-lib` と表示し、相対パスとソースの行からルートと同じ文字列を消し、ルートの外の依存は絶対パスか `.` で表示する）](_completed/GC44-mcp-root-removed-from-wrong-paths.md) | P2 | M | – | done（2026-12-26、PW20） |
| GC45 | [高速バックエンドの wasm32 が、大きい aggregate の phi に `select` の結果を渡す LLVM IR を、誤った値を返すコードに翻訳する](GC45-fast-wasm-select-large-phi.md) | P3 | S | – | todo |
| GC46 | [高階関数がコールバックを 2 通りの引数で呼ぶと、借用検査が片方の呼び出しを調べず、ロックの外に残した参照から解放済みのメモリを読む](_completed/GC46-store-memo-key-skips-second-callback-call.md) | P0 | S | – | done（2026-12-25。PW13 で `store_memo` キーに全 `Arg`/`Value` フィールドを追加） |
| GC47 | [匿名共用体と `BigInt` の `match` で、前のアームに覆い隠されたリテラルのアームに、到達不能の警告 `W1003` が出ない](GC47-missing-unreachable-warning-anonymous-union-bigint.md) | P3 | S | GA85 | todo |
| GC48 | [`Timer.stop` と `Timer.reset` が、プログラムがタイマーのチャンネルに送った値も捨てる](GC48-timer-stop-discards-values-sent-by-the-program.md) | P3 | S | – | todo |
| GC49 | [`Iter.lines_bytes`・`lines_utf8`・`lines_ranges` が、改行のない最後の行の末尾にある `\r` を捨てる](GC49-iter-lines-keep-final-carriage-return.md) | P3 | S | – | todo |
| GC50 | [仕様が定数の計算に使えると書いている `Char` の ASCII 関数と、固定小数点・有理数と 2 進浮動小数点の間の `as` が、`const` で拒否される](GC50-const-rejects-char-ascii-and-fixed-float-casts.md) | P3 | M | – | todo |
| GC51 | [`tsuzuri fmt` が、丸括弧の先頭の前置演算子の後ろに空白を入れる（`f (-1)` が `f (- 1)`、`(!ok)` が `(! ok)` になる）](GC51-fmt-prefix-operator-in-parentheses.md) | P3 | S | GC38 | todo |
| GC52 | [読み取り専用のはずの `tsuzuri mcp` が、`.tzlib` に依存するプロジェクトを読むと、ビルドキャッシュを作って `.tzlib` を展開する](GC52-mcp-server-writes-package-store.md) | P3 | S | – | todo |
| GC53 | [MCP のツールの本文が、宣言した上限に従わない（`tz_callers` は `limit` を上げると行が減り、`tz_search` は件数を切ったことを書かず、`tz_brief` の既定の `budget` は 6000 ではない）](GC53-mcp-text-limits-differ-from-schema.md) | P3 | S | – | todo |
| GC54 | [`tsuzuri mcp` の検査と読み込みの間に、ルートの下のファイルがシンボリックリンクに置き換わると、ルートの外のファイルの内容が答えに現れる](GC54-mcp-follows-link-swapped-after-check.md) | P3 | S | – | todo |
| GC55 | [`dyn` のメソッドにラムダ式を渡すと、スタックにある環境が `free` され、`dyn` のメソッドの部分適用を関数値として呼ぶと、捕捉した値が 2 回解放される](_completed/GC55-dyn-method-callback-frees-stack-environment.md) | P0 | S | – | done（2026-12-25。PW13 で `DynDispatch` のスタック環境・捕捉借用を無効化） |
| GC56 | [インスタンスがメソッドの引数の一部だけを名前で受け取り、残りを受け取る関数を返すと、`dyn` の値で呼んだ結果がメモリのアドレスになるか、異常終了する](_completed/GC56-dyn-slot-adapter-parameter-count.md) | P0 | S | GC61 | done（2026-12-25。PW13 で `dyn` スロットアダプタ引数をクラスメソッド宣言基準へ統一） |
| GC57 | [`if` や `match` の分岐で、`continue`・`break`・`return` の後ろに変数を書くと、その変数の格納場所に別の分岐の値が書かれ、解放済みのメモリを読むか、2 回解放する](_completed/GC57-unreachable-move-gives-away-live-slot.md) | P0 | S | – | done（2026-12-24。PW12 で `Move::reached` を追加し、到達不能ムーブを `dead_after` スロット引き継ぎから除外） |
| GC58 | [大きい値の一部として取り出したレコードを、`if` の片方の分岐でそのまま渡し、もう片方の分岐で分解して作り直すと、新しい値の一部が解放され、解放済みのメモリを読むか、2 回解放する](_completed/GC58-pattern-takes-part-of-meeting-slot.md) | P0 | S | – | done（2026-12-24。PW12 で `Spot::overlaps` を追加し、合流スロットと重なる部分のパターンスロット引き継ぎを拒否） |
| GC59 | [`for x in f () do` の本体から `return` か例外で抜けると、回していたコレクションが本体の変数より先に解放され、要素を借用した変数の `Drop` が解放済みのメモリを読み書きする](_completed/GC59-for-source-dropped-before-body-locals-on-return.md) | P0 | S | – | done（2026-12-24。PW12 で `for_each` の一時走査元を専用外側スコープへ移し、早期脱出時も本体ローカル解放後に解放） |
| GC60 | [`match` の腕が一致した値の全体を変数に束縛すると、腕の本体が作る再帰共用体のノードが、その値のセルを上書きするか null の指す場所へ書かれ、値が変わるか SIGSEGV で終わる](_completed/GC60-recursive-cell-reused-while-value-is-bound.md) | P0 | S | – | done（2026-12-24。PW12 で候補アドレス書き込み時の `Unknown` 化と `eligible_scrutinees` の最内側所有者 ID 一致検査を追加） |
| GC61 | [引数の一部だけを名前で受け取るインスタンスの `dyn` のメソッドが参照を格納しても借用検査が見落とし、解放済みのメモリを読むプログラムが受理される](_completed/GC61-dyn-slot-store-facts-by-vtable-slot.md) | P1 | S | – | done（2026-12-25。PW13 で `dyn` スロット格納事実を vtable キーとスロットで照合） |
| GC62 | [`let rec` の関数が捕捉した固定長配列を `Array.sort_mut` などで書き換えると、後で定義した `let rec` の関数からの呼び出しだけが、書き換え後の値を使う](_completed/GC62-let-rec-direct-call-sees-slice-writes-to-captured-array.md) | P1 | S | – | done |

| GC63 | [`@ensures` のある関数で、呼び出しの引数の中から `return` すると、まだ作っていない一時値が解放されるか、作り終えた引数が解放されない](_completed/GC63-ensures-body-needs-its-own-scope-for-early-return.md) | P1 | S | – | done |

| GC64 | [`match` の 1 つの腕の候補が、同じ変数を再帰共用体の違う深さに束縛すると、セルに残った値が解放されず、利用者定義の `Drop` が実行されないか、メモリが漏れる](_completed/GC64-recursive-cell-leaf-lost-across-alternatives.md) | P1 | S | – | done |

| GC65 | [`Random.pcg64_binomial` が、`p` が約 1e-13 より小さいと小さい標本や常に 0 を返すことがあり、`n * p > 30` では棄却するはずの値を約 1 万回に 1 回受理する](GC65-random-binomial-small-p-and-btpe-acceptance.md) | P2 | S | – | todo |
| GC66 | [`const def` がレコードか配列の中の `Vec` に `Vec.push_mut` で深い値を入れると、入れ子 128 の上限が働かず、40,000 段でコンパイラがスタックオーバーフローで異常終了する](_completed/GC66-const-def-nested-vec-push-skips-nesting-limit.md) | P2 | S | – | done |
| GC67 | [`Seq.of_iter` のように、標準ライブラリの関数の中のラムダで所有権エラーが見つかると、利用者の呼び出しの位置がどこにも示されない](_completed/GC67-std-lambda-ownership-errors-without-call-site.md) | P2 | S | – | done |
| GC68 | [`tsuzuri bindgen --winmd … -o DIR` が、`DIR` の下にある C ヘッダーと Objective-C の生成モジュールと、空のディレクトリ（`.git/refs` を含む）を、何も表示せずに消す](GC68-bindgen-prune-deletes-other-generated-modules.md) | P2 | S | – | todo |
| GC69 | [2 つのバッファが 1 つの長さの引数を共有する関数を `tsuzuri bindgen --winmd` で生成すると、長さの引数が宣言から消え、C の関数が短い方の配列の外を読み書きする](GC69-winmd-shared-count-drops-length.md) | P2 | S | – | todo |
| GC70 | [x86-64 の `--freestanding` の object が、`Math.floor`・`Math.round` などを使うと、仕様の一覧にない libm の関数 `floor`・`ceil`・`trunc` を参照する](GC70-freestanding-x86-64-rounding-calls-libm.md) | P2 | S | – | todo |
| GC71 | [`Random.pcg64_uniform` が狭い区間で上端 `high` を返し、`Random.pcg64_f_dist` と `Random.pcg64_beta` が極端に小さいか大きい正の引数で NaN か 0 を返す](GC71-random-uniform-high-and-extreme-parameters.md) | P3 | M | – | todo |
| GC72 | [仕様は `Format.parse` が制御文字の埋め文字を拒否すると書いているが、実際に拒否されるのは改行（CR・LF）だけで、タブや ESC は受理される](GC72-format-parse-fill-characters-in-specification.md) | P3 | S | – | todo |
| GC73 | [`tsuzuri bindgen --winmd` が型検査の上限や範囲を超える宣言を警告なしに書き出し、その 1 つのために生成したモジュール全体が `check` で拒否される](GC73-winmd-unchecked-limits-break-generated-module.md) | P3 | M | – | todo |
| GC74 | [`tsuzuri bindgen --winmd` が x86 だけの定数を省かずに生成し、x86 の値が元の名前を取る。省いた関数も名前を取り、使える方が `_2` になる](GC74-winmd-architecture-variants-take-the-name.md) | P3 | S | – | todo |
| GC75 | [`tsuzuri bindgen --winmd` が、使わない属性まですべて復号するので、配列の引数を持つ属性が 1 つあるだけでファイル全体が `E2002` になり、368 KB のファイルで 900 MB 以上のメモリを使う](GC75-winmd-decodes-unused-attributes.md) | P3 | S | – | todo |
| GC76 | [`tsuzuri bindgen --winmd` が、名前の衝突した宣言を警告なしに `_2` へ改名する。`--api` の一覧に 1 行足すと、既存の呼び出しが別の関数を呼ぶ](GC76-winmd-name-collisions-renamed-silently.md) | P3 | S | – | todo |
| GC77 | [`Seq.map` や `Seq.unfold` の列を捕捉した関数値を 2 回呼び出すか複製すると、null を呼び出して異常終了するか、何も出力せずに終了コード 0 で終わる](_completed/GC77-captured-seq-closure-clone-calls-null.md) | P0 | S | GC79 | done（2026-12-25。PW13 で `@tz.seq.clone.*` 出力と `tzroutine` スタック解析追跡を追加） |
| GC78 | [`pure def` と `Domain.run` の検査が、文字列補間と、タプル・配列・リストの比較・`Hash`・`Display` が呼ぶ要素のインスタンスを見逃し、副作用のある関数を受理する](_completed/GC78-pure-check-misses-element-instances.md) | P1 | S | – | done |
| GC79 | [`Rc` を状態に持つ `Seq` を別の tzroutine へ渡しても拒否されず、所有者の数の更新が競合して、解放したメモリを読む](_completed/GC79-seq-hidden-state-capture-check.md) | P1 | S | – | done（2026-12-25。PW13 で `Seq.__state` の `env`/`state` へ `Capture` 制約を適用） |
| GC80 | [`--trap-mode return` の呼び出しの中で確保されたブロックを、通常の object の関数か別のスレッドが解放した後でトラップすると、同じブロックがもう一度解放される](_completed/GC80-trap-return-stale-tracked-entry-double-free.md) | P1 | M | – | done |

| GC81 | [`--emit shared` の共有ライブラリを、ほかの Tsuzuri の実行ファイルかライブラリと同じプロセスで使うと、メモリの確保が相手の `tsuzuri_alloc` に解決され、異常終了かメモリの漏れになる](_completed/GC81-shared-libraries-share-tsuzuri-alloc.md) | P1 | S | – | done |

| GC82 | [`tsuzuri test --affected BASE` が、`const` の値・型の宣言・`Tsuzuri.toml` の変更や、宣言の削除で失敗するようになったテストを選ばず、「0 of N tests」と終了コード 0 で終わる](_completed/GC82-affected-tests-ignore-const-type-manifest-changes.md) | P1 | M | – | done |
| GC83 | [REPL で編集したファイルを `:load` し直すと、正しいファイルが `E1002` で拒否されるか値が変わり、再定義していない名前が消えることもある](_completed/GC83-repl-merge-replaces-wrong-items.md) | P1 | M | – | done |
| GC84 | [レコードなどに入れた関数値を通して自分を呼び続ける関数を `@terminates` が受理し、配列の融合も「終わる」と扱って先に起きるトラップを消す](_completed/GC84-terminates-recursion-through-function-values.md) | P2 | S | – | done（2026-12-26、PW20） |
| GC85 | [`@no_trap` の検査が、個数が負だとトラップする `Parallel.init`・`Parallel.init_with`・`Parallel.init_with_worker` の呼び出しを受理する](_completed/GC85-no-trap-accepts-negative-parallel-count.md) | P2 | S | – | done（2026-12-26、PW20） |
| GC86 | [`@no_trap` の検査が、トラップしない配列パターン `[.., last]`・`[head, ..rest]` を拒否し、逆に、アクティブパターンの引数にある範囲外の添字を受理する](_completed/GC86-no-trap-array-rest-and-active-pattern-index.md) | P2 | S | – | done（2026-12-26、PW20） |
| GC87 | [`--trap-mode return` で `File.read` がメモリ不足でトラップすると、同じハンドルの `File.close` が永久に戻らない](GC87-file-close-hangs-after-trapped-read.md) | P2 | S | – | todo |
| GC88 | [演算子・タプルの比較・`Drop`・class の既定のメソッド・関数制約・`dyn` を通る呼び出しの辺が知識グラフになく、`kg callers`・`kg tests-for` が 0 件と答え、`test --affected` が失敗するテストを選ばない](_completed/GC88-kg-missing-implicit-call-edges.md) | P2 | M | – | done（2026-12-26、PW20） |
| GC89 | [`;` で終わるインデントのブロックの範囲が次の文の先頭まで含むので、REPL の `:load` が正しいファイルを壊して読み、`check` のエラーが次の正しい宣言を指す](_completed/GC89-layout-block-span-and-repl-statement-boundaries.md) | P2 | S | – | done（2026-12-26、PW20） |
| GC90 | [1 行に同じ種類のトラップの位置が 2 つあると、`tsuzuri run` の `E2005` が、トラップした式ではなく行の前のほうの式を指すことがある](_completed/GC90-trap-position-prefix-match.md) | P2 | S | – | done（2026-12-26、PW20） |
| GC91 | [`TrapKind` の番号の表が 18 種類のままで、書いてある式で `site` から種類を求めると、20 種類を使う実際の番号と合わない](GC91-trap-kind-table-lists-18-of-20.md) | P3 | S | – | todo |
| GC92 | [`tsuzuri find` が、`dyn` の型・型構築子の変数（`'f<'a>`）・計算した配列の長さを持つ宣言を注記なしに検索から外し、定数の長さの配列をどの長さとも `exact` で一致させ、`SmallVec<'a, N>` の関数を `SmallVec<i64, 8>` で見つけない](GC92-find-skips-dyn-hkt-and-computed-lengths.md) | P3 | S | – | todo |
| GC93 | [`Gpu.map2`・`Gpu.reduce`・`Gpu.matmul` と `MainThread.after` に権限の分類がなく、`tsuzuri audit` が `used: none` と報告する。ジェネリック関数が解析されなかったことも表示されない](GC93-audit-unclassified-gpu-and-main-thread-builtins.md) | P3 | S | – | todo |
| GC94 | [`tsuzuri kg path`・`callees`・`callers` は、標準ライブラリの関数の中の呼び出しをたどらず、それを知らせずに「no path within depth 8」や少ない件数を答える](GC94-kg-queries-stop-at-std-without-note.md) | P3 | S | – | todo |
| GC95 | [REPL で `do!` のアクションがトラップするか時間切れになると、それまでに表示した出力が捨てられる](GC95-repl-output-lost-on-trap.md) | P3 | S | – | todo |
| GC96 | [REPL で `let Display = 3` と入力すると、`:reset` するまで、どの式も `E1007` で拒否される](GC96-repl-display-name-captured.md) | P3 | S | – | todo |
| GC97 | [早期 `return` のある関数の契約を `tsuzuri test --contracts test` が誤って判定するか `E1003` で拒否し、関数値を返す関数では `tsuzuri run` が `@ensures` の検査を飛ばす](_completed/GC97-contract-tests-early-return.md) | P1 | S | GD80 | done |
| GC98 | [`Process.run` の呼び出しが 2 つ重なると、プロセス全体が SIGPIPE で終わるか、後で起動する子プロセスが SIGPIPE を無視したままになる](_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md) | P1 | S | – | done |
| GC99 | [読み手が閉じたパイプへ `File` で書くと、`Result.Error` が返らずにプロセスが SIGPIPE で終わる（macOS では tzroutine を使うプログラム、`File.write_all` ではすべての POSIX）](_completed/GC99-file-write-to-broken-pipe-ends-process-by-sigpipe.md) | P1 | S | – | done |
| GD01 | [2 つ以上の tzroutine が `IO.gets` を呼ぶと、1,025 バイトを超える行が途中で切れ、別の行の一部とつながって返る](_completed/GD01-concurrent-io-gets-mixes-lines-over-1025-bytes.md) | P1 | S | – | done |
| GD02 | [標準入出力を閉じて起動したプログラムで、`IO.puts` などの出力が最初に開いたファイルかソケットへ書かれ、`IO.gets` がそのファイルの中身を入力として返す](_completed/GD02-closed-std-descriptor-reused-by-opened-file.md) | P1 | S | – | done |
| GD03 | [`tsuzuri prove` が `x \|> f` と組の `==` を `unsupported` にし、引数を `_`・`()`・分解パターン・型注釈で書いた関数では契約の行そのものが `E1033` になる](_completed/GD03-prove-pipes-tuple-equality-pattern-parameters.md) | P2 | M | – | done（2026-12-26、PW20） |
| GD04 | [相互再帰の末尾呼び出しが、3 つ目の関数・`&&` や `\|\|`・引数の型の違いによって診断なしに通常の呼び出しになり、深い再帰が `stack overflow` で止まる](GD04-mutual-tail-calls-lose-the-guarantee-and-overflow-the-stack.md) | P2 | L | – | todo |
| GD05 | [配列を受け取るローカルのラムダを簡約がインライン展開すると、`@no_copy` の検査を通った関数が `-O1` 以上で配列全体を複製し、`Arc.strong_count` の値も変わる](_completed/GD05-simplify-inlined-lambda-copies.md) | P2 | S | – | done |
| GD06 | [最初の引数だけを名前で受け取るメソッドを部分適用すると、レコードではその時点で実行される最初の段階が、`dyn` の値では残りの引数がそろうまで実行されない](_completed/GD06-dyn-partial-application-order.md) | P2 | S | GC56 | done |
| GD07 | [`--link answer.c` で渡した C のソースが読み込むヘッダーを変えても、`run`・`build`・`test` が変更前の実行ファイルをキャッシュから使う](GD07-link-c-source-stale-binary.md) | P2 | S | – | todo |
| GD08 | [`f16` の `Array.average`・`Tensor.mean`・`Tensor.var` などが、65,520 要素以上で 0 か NaN を返し、それより短くても平均から大きく外れる](GD08-f16-mean-and-variance-of-many-elements.md) | P2 | M | – | todo |
| GD09 | [`tsuzuri prove` の反例に値の代わりに `(_ bv42 32)` や `p0` が出て、`@requires` の中のトラップが本体の反例として報告され、満たせない `@requires` でも `proved` になることを文書が説明していない](GD09-prove-counterexample-values-and-precondition-traps.md) | P3 | S | – | todo |
| GD10 | [演算のない関数を何段も呼ぶと、`tsuzuri prove` の翻訳が大きさの上限（`E1017`）で止まらず、14 行のプログラムに CPU 時間で 10 秒近くかかる](GD10-prove-inlining-work-limit.md) | P3 | S | – | todo |
| GD11 | [タプルの引数で受け取ったレコードの排他参照に `deref c.value = v` と書き込むと、排他参照なのに「排他参照が必要」という `E1014` で拒否される](GD11-exclusive-reference-in-tuple-parameter.md) | P3 | S | GD48, GB14 | todo |
| GD12 | [モジュールと同じ名前の共用体は、ほかのファイルに `Shape.Circle` と書いてあるだけで、言語サーバーの名前の変更が `E1002` か `E1020` を理由に拒否される](GD12-rename-union-named-like-module.md) | P3 | S | – | todo |
| GD13 | [引数の途中で `return` などで抜けると、`Some (ref (値))` のように貸した一時値が、先に作った `own` の引数より後に解放され、仕様の「作った逆の順」と違う](GD13-jump-drops-waiting-argument-first.md) | P3 | S | – | todo |
| GD14 | [配列を作る 2 つのループを融合すると、2 つ目の配列の確保が先に実行され、1 つ目のループのゼロ除算が確保の失敗として報告される](_completed/GD14-fused-output-allocated-before-producer-traps.md) | P3 | M | GB89 | done |
| GD15 | [`tests/net_wasm.mjs` の `accept_flood` が、macOS が接続を 1 つでも切ると、コンパイラが正しくても失敗する](GD15-accept-flood-test-counts-refused-connections.md) | P3 | S | – | todo |
| GD16 | [`tsuzuri --help` に `test` の `--doc` と `--allow-overflow` がなく、README に古い上限が、`E1008` の文に古い制限が残っている](GD16-help-test-options-and-stale-limits-in-documents.md) | P3 | S | – | todo |
| GD17 | [`<(.*?)+>` のように、空に一致できる本体を `+`・`{n,}`・`*` で繰り返すと、`Regex.find` と `Regex.captures` が違う範囲を返すか、どちらも Rust の `regex` より長い範囲を返す](_completed/GD17-regex-nullable-loop-priority.md) | P1 | S | – | done |
| GD18 | [関数の本体を編集すると、`tsuzuri watch`・`lsp` がパニックで終わるか、`watch`・`serve`・`lsp` が、単独の `check` なら `E1013` で拒否するメモリ安全でないプログラムを受理する](_completed/GD18-resident-body-edit-panics-or-misses-e1013.md) | P1 | S | – | done |
| GD19 | [`tsuzuri watch`・`serve` が編集の後に書く知識グラフから、すべてのテストが消え、`tsuzuri test --affected` が、失敗するテストを実行せずに「0 of 0 tests」と終了コード 0 で終わる](_completed/GD19-resident-knowledge-graph-loses-tests.md) | P1 | S | – | done |
| GD20 | [参照先の借用をほかの変数に残した後で、排他参照を持つレコードを関数に渡しても拒否されず、残した借用が解放後の配列を読む](_completed/GD20-moved-exclusive-reference-skips-kept-borrow.md) | P1 | M | – | done |
| GD21 | [引数の参照をローカル変数のレコードに入れてコールバックに貸すと、コールバックが書き込んだ借用を呼び出し元が記録せず、解放後の配列を読む](_completed/GD21-callback-store-through-local-wrapper-lost.md) | P1 | M | – | done |
| GD22 | [レコードのフィールドの関数が、自分のローカル変数の借用をコールバックに渡すと、コールバックがそれを外に残しても拒否されず、解放後の配列を読む](_completed/GD22-unseen-function-value-lends-its-own-value.md) | P1 | L | GD23, GD24 | done |
| GD23 | [引数で受け取った関数に、ローカル変数の借用を渡す関数を渡すと、その借用が呼び出し元の関数のローカル変数に残っても拒否されず、解放後の配列を読む](_completed/GD23-lender-parameter-keeps-callee-local.md) | P1 | M | – | done |
| GD24 | [レコードの関数が、捕捉したセルに書き込む関数を作ってコールバックに渡すと、呼び出しがセルに残した借用が記録されず、解放後の配列を読む](_completed/GD24-function-value-handing-out-writer-is-no-sink.md) | P1 | S | – | done |
| GD25 | [`Maybe { }`・`Result { }`・利用者のビルダーの中の `while let` は、各回の値をループが終わるまで解放せず、回数が多いとスタックを使い切って異常終了する](_completed/GD25-while-let-in-builder-recurses-instead-of-while.md) | P1 | M | – | done |
| GD26 | [`Com.clone (make 7)` のように、一時値を `Com.clone`・`Com.cast` へ渡すと、`check` は通るのに `run` と `build` でコンパイラーが panic する](_completed/GD26-com-clone-cast-of-temporary-panics.md) | P1 | S | – | done |

| GD27 | [`ObjC.block` を使うプログラムが、出力する関数が 64 個以上になると、ビルドに失敗するか、別の型の署名を持つ Block を作る](_completed/GD27-objc-block-state-lost-in-parallel-emission.md) | P1 | S | – | done |

| GD28 | [tzroutine の中で Objective-C のオブジェクトを手放すと、`-dealloc` から呼ばれたコールバックがスレッドの固定なしに待ち、ホストの autorelease したオブジェクトが先に解放されるか、プロセスが異常終了する](_completed/GD28-pin-callbacks-called-from-objc-release.md) | P1 | S | – | done |

| GD29 | [Windows 向けで、`GetStdHandle`・`WriteFile`・`RaiseFailFastException` などを `@link("kernel32")` 付きの `extern` で宣言して使うと、ビルドが `invalid redefinition` で失敗する](_completed/GD29-windows-extern-collides-with-runtime-declarations.md) | P1 | S | – | done |

| GD30 | [`Main.tz` の最上位のコードで、継承した COM のメソッドか Objective-C のメンバーを派生の名前で呼ぶと、`E1002`（未知の名前）になる](GD30-inherited-foreign-members-in-top-level-code.md) | P2 | S | – | todo |
| GD31 | [効果の要約の上限（4,096 関数）がプログラム全体の関数の数で数えられ、`extern class` を 1 つ宣言しただけの大きいプログラムが `E1017` で拒否される](_completed/GD31-effect-summary-limit-counts-whole-program.md) | P2 | S | – | done（2026-12-26、PW20） |
| GD32 | [`tsuzuri bindgen --objc` が、macOS の SDK のヘッダーの 4 つの普通の書き方で、何も生成しないか、`check` を通らないモジュールを生成する](GD32-bindgen-objc-system-headers.md) | P2 | M | – | todo |
| GD33 | [`@link` で名前を指定したライブラリのファイルを新しい内容に置き換えても、`tsuzuri build`・`run`・`test` が、古いライブラリをリンクした実行ファイルをキャッシュから使う](GD33-build-cache-keeps-stale-link-library.md) | P3 | M | – | todo |
| GD34 | [ビルダーと同じ名前でフィールドが 1 つのレコードは、省略記法のリテラル `Result { value }` がコンピュテーション式と解釈されて `E1003` になる](GD34-punned-literal-of-record-named-like-builder.md) | P3 | S | – | todo |
| GD35 | [本体に `do!` か `do` の文が 1 つでもあると、値を捨てる文 `x + 10;` が `E1003` で拒否される](GD35-semicolon-discard-rejected-in-do-body.md) | P3 | S | GD81 | todo |
| GD36 | [`Com.object` が、IID の重なり、失敗したときの出力ポインター、長さのないバッファの 3 つで、COM の約束と違う動きを診断なしにする](GD36-com-object-iid-out-pointer-and-uncounted-buffer.md) | P3 | S | – | todo |
| GD37 | [C の構造体の名前が `Maybe`（`--winmd` では `Result`・`ZString`・`ExternAddr` も）だと、`tsuzuri bindgen` の生成したモジュールの中で標準の型が隠れ、`check` が失敗するか、文字列の引数が別の型になる](GD37-bindgen-std-type-name-shadow.md) | P3 | S | – | todo |
| GD38 | [ビルダー名を省略した本体は、束縛の位置や `do` の有無で読み方が変わり、`IO` の値を作るだけで入出力が実行されるか、名前を書いた本体と違う値になるか、正しい本体が `E1003`・`E1018` になる](_completed/GD38-implicit-computation-body-builder-selection.md) | P1 | M | – | done |
| GD39 | [`do!` のある本体で、オペランドのない `return` が次の行の式をオペランドとして読み、結果が黙って変わるか構文エラーになり、`$"…"` の最初の `{B}` も `E0001` になる](_completed/GD39-bare-return-operand-and-interpolation-b-hole.md) | P1 | S | – | done |
| GD40 | [要素が 1e-8（`f32` では 3e-4）程度より小さい行列や、1e154 より大きい行列で、`Linalg.eig` が誤った固有値と固有ベクトルを `Result.Ok` で返す](_completed/GD40-eig-scale-invariance.md) | P1 | S | – | done |
| GD41 | [同じ振動子が 2 つある系や 1 次遅れを 21 段以上つないだ系の行列で、`Linalg.eig` が固有ベクトルでない列や NaN を返し、下三角の射影行列では `DidNotConverge` か、`f32` で誤った固有値を返す](_completed/GD41-eig-shared-blocks-and-shift-stalls.md) | P1 | M | – | done |
| GD42 | [参照を最後に使った後、同じ文の中で元の変数を書き換えると `E1014`、`None` で始めた変数から参照を取り出すと `E1013` になり、正しいプログラムが拒否される](_completed/GD42-borrow-ends-after-last-use-within-a-statement.md) | P2 | M | GD64 | done |
| GD43 | [参照を返すパイプを `ref T` の引数に書くと `E1003`、パイプの右辺に文字列リテラルやラムダを渡すと `E1013` になり、同じ意味の関数呼び出しと違って拒否される](_completed/GD43-pipe-stage-checked-like-a-direct-call.md) | P2 | M | – | done |
| GD44 | [タプル代入 `(a, b) = deref pair` の借用エラーとデバッガーの行がファイルの先頭（1 行 1 列）になり、`E1031` などの診断が `Main.$instance.161.drop` のような内部の名前を表示する](_completed/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md) | P2 | S | – | done |
| GD45 | [`Linalg` の `matrix_power`・`trace`・`diagonal` が `i64` の最小値で単位行列やトラップになり、`vector_norm (P p)`・`matrix_power`・`eigh` が無限大かそれに近い要素で誤った値になり、`f32` の `eigh` が辺の少ないグラフの隣接行列で `DidNotConverge` を返す](GD45-linalg-edge-values.md) | P2 | M | – | todo |
| GD46 | [時計を読むループのように、重い処理を関数値の中だけで呼ぶループがプリエンプトされず、`--backend fast` と `tsuzuri test` でほかの `tzroutine` がループの終わりまで待たされる](GD46-clock-loop-has-no-preemption-check.md) | P2 | S | – | todo |
| GD47 | [`Mutex.with_lock`・`OnceValue.get`・`Parallel.map` などのコールバックがパターンを使うと、値のコピーだけを捕捉した関数を返しても `E1013` になる](GD47-callback-results-through-patterns-rejected.md) | P3 | S | GD69 | todo |
| GD48 | [共有参照を、`ref mut` と一緒に貸すか、`ref mut` のレコードか `let mut` の変数に入れると、`view[0] = 9` が拒否されず、変更できない値が書き換わるか、解放後のメモリを読むか、異常終了する](_completed/GD48-reject-writes-through-shared-references.md) | P0 | S | – | done（2026-12-25。PW13 で共有リファレンス経由の書き込みと排他借用を拒否） |
| GD49 | [`do`・`then`・`else`・`->` の次の行が `{ … }` で始まると本体が `}` で終わり、同じ字下げの残りの文がループや分岐の外で実行される](_completed/GD49-brace-first-indented-body-ends-early.md) | P1 | M | – | done |
| GD50 | [係数の大きさがそろっていない多項式で、`Polynomial.roots` が、離れた単根をエラーなしに誤った値で返す](_completed/GD50-polynomial-roots-balance-companion-matrix.md) | P1 | M | GD41 | done |
| GD51 | [丸括弧で囲んだ複数行の関数適用 `(f⏎ a⏎ b)` と、`let y =` の次の行から始まる複数の文のブロックが、仕様とヘルプのとおりに書いても `E0002` か `E1003` になる](_completed/GD51-multiline-application-and-let-block-layouts.md) | P2 | M | GD49 | done |
| GD52 | [長さ 0 の軸があると、実数の `Fft` の変換が、空のテンソルを返さずに 0 除算でトラップするか、`EmptyAxis` ではなく `InvalidLength (-2)` を返す](GD52-fft-real-transforms-empty-axes.md) | P2 | S | – | todo |
| GD53 | [`Polynomial.fit` が、べきの 2 乗がオーバーフローかアンダーフローする列の係数をエラーなしに 0 にし、点が係数より少ないときに、文書と違って最小ノルムでない解を返す](GD53-polynomial-fit-column-lengths-and-least-norm.md) | P2 | S | – | todo |
| GD54 | [`let x = if … then …` の `else` を、次の行の `if` より左に書くと、`let … else` の `else` として読まれ、`E1003` になるか、`else` の本体が実行されない](GD54-let-if-else-owner.md) | P3 | S | – | todo |
| GD55 | [`Fft.plan` が `2^61` を超える長さで終わらなくなり、偶数長の `Fft.r2c`・`Fft.c2r` が、`Fft.fwd`・`Fft.inv` なら有限の値になる `1e308` 程度の入力で `inf` と NaN を返す](GD55-fft-huge-plan-length-and-real-transform-overflow.md) | P3 | S | – | todo |
| GD56 | [可変借用・スライス・`@c_layout` レコードの値を受け渡すコールバックの型が 1 つでもあると、`--emit header` がパニックして C ヘッダーを出せない](_completed/GD56-header-callback-types-panic.md) | P1 | S | – | done |

| GD57 | [`export def bid64_mul` のように、公開名がランタイムの内部関数と同じになると、`-O0` では関係のない計算の結果が黙って変わり、既定の設定ではビルドできない](_completed/GD57-export-replaces-runtime-helper.md) | P1 | M | – | done |

| GD58 | [2^128 以上のサフィックスなしの整数リテラル、型別名を宣言したプログラムの型名 `bigint`、パターンの `0n` が、仕様どおりに書いてもコンパイルエラーになる](_completed/GD58-bigint-wide-literals-type-alias-and-patterns.md) | P2 | M | – | done |
| GD59 | [`-g` と `--trap-info` を一緒に使うと、入口が `IO` のプログラムや、配列・文字列を受け渡す `export def` のデバッグ情報が LLVM にすべて捨てられ、ブレークポイントを設定できない](GD59-debug-info-lost-with-trap-info-in-wrappers.md) | P2 | S | – | todo |
| GD60 | [`--emit bindings-py` が、テンソルのビューとハンドルを一緒に受け取る `export def` でインポートできないモジュールを、フィールド `__x` と `tz__x` を持つレコードで属性が 1 つ足りないクラスを出力する](GD60-python-bindings-names-and-views.md) | P2 | S | – | todo |
| GD61 | [`ref Tensor.View<bool>` を受け取る `export def` に、要素の間のバイトが 0・1 でない正しいビューを渡すと、入口でトラップする](GD61-bool-view-gap-bytes.md) | P2 | M | – | todo |
| GD62 | [再帰する関数やリストを分解する関数が、引数の借用を `ref mut` の引数の先に書き込むと、呼び出し側の検査がその書き込みを見落とし、解放した文字列を読むプログラムを受理する](_completed/GD62-recursive-and-list-move-functions-lose-stored-borrows.md) | P0 | M | – | done（2026-12-25。PW13 で再帰・リスト move・相互再帰関数の格納借用事実を維持し、GA27 std 失敗時の重複適用を抑止） |
| GD63 | [引数の先から読んだ参照と別の引数を `if` で選ぶ関数を呼ぶと、検査が借用を忘れ、解放した文字列を読むプログラムを受理する（借用を早く終わらせる誤りがほかに 3 つある）](_completed/GD63-chosen-references-and-shares-lose-borrows-early.md) | P0 | M | – | done（2026-12-25。PW13 で `stored`/`through` 分離、`non_direct_share`、`pointing_local`、`LOAN_DIRECT_SHARE` を追加） |
| GD64 | [参照か関数値を持つ型の `a == b` や `a + b` で、右のオペランドが `a` を move・代入・排他借用しても受理され、解放済みのメモリか書き換わった値を読む](_completed/GD64-operand-of-operator-not-borrowed.md) | P0 | S | – | done（2026-12-25。PW13 で非排他ローン保持オペランドの借用記録を追加） |
| GD65 | [パターンを 2 段に分けるかアクティブパターンを使うと、取り出した `[i64]` などの Copy の値が複製されず、元の値を move するか置き換えた後に解放済みのメモリを読む（消費する腕の中では、2 段目で取り出した値の move が `E1012` になる）](_completed/GD65-pattern-copy-kept-as-view.md) | P0 | M | GA89 | done（2026-12-25。PW13 でパターン `Copy` ビュー元の追跡と安定性メモ化を追加） |
| GD66 | [1,025〜4,096 文字の文字列を `Parse.parse` や JSON のデコードで `r64`・`r128` に変換すると、スタックの 1,024 バイトのバッファの外にその文字が書かれ、SIGSEGV か SIGBUS で終わる](_completed/GD66-rational-parse-stack-buffer-overflow.md) | P0 | S | – | done（2026-12-24。PW12 で `emit_parse` バッファ 4 箇所を `4096` 定数へ統一し、`tz_rat_parse` 上限修正・Clang 22.1.8 で `numeric.ll` 再生成） |
| GD67 | [借用した文字列を `String.split` や `+` に渡し、その結果を使い終わる前に元の文字列を解放すると、解放済みのメモリを読んで違う値を返す](_completed/GD67-string-views-read-text-after-its-owner-is-freed.md) | P0 | S | – | done（2026-12-24。PW12 で `loop_items` と `text_owner` を導入し、遅延 `String.split` と仮想連結で持ち主ローカル生存を検査） |
| GD68 | [配列を作るループの見出しかパターンの引数に `Vec.push_mut` があり、読むループが途中で抜けると、既定の設定で別の値になるか、コンパイラがパニックする](_completed/GD68-fusion-moves-loop-header-pushes-past-exits.md) | P1 | S | – | done |
| GD69 | [`Mutex.with_lock` や `Anchor.read` のコールバックを、分岐で代入した変数・途中の `return`・パイプで渡すと、ロック中の値の借用を返しても受理され、解放済みのメモリを読む](_completed/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md) | P1 | S | – | done |
| GD70 | [`値 \|> Channel.send jobs $` と書くと、チャネル・アンカー・ロックの借用検査が省かれ、残した関数が解放済みのメモリを読む](_completed/GD70-pipeline-topic-skips-escape-checks.md) | P1 | S | – | done |
| GD71 | [`Rational.approximate` が、整数部が分母の上限より大きい値に上限の数をそのまま返し、`0r` と整数の最小値の足し算と引き算が、オーバーフローにならずに範囲外の値を返す](_completed/GD71-rational-approximate-and-zero-plus-min.md) | P1 | S | – | done |
| GD72 | [`ref mut` の変数 `g` への `g[0] = 9` が、`g` をムーブして次の使用を `E1012` にするか、二重の参照のまま `index_mut` へ渡して SIGSEGV になる](_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md) | P1 | S | – | done |
| GD73 | [`Fixed.ceil 9.1` のように、正しい結果が型の範囲を超える丸めと `Fixed.mul_trunc`・`Fixed.div_trunc` が、`@checked` でも `--overflow-report` でも分からないまま、折り返した誤った値を返す](GD73-fixed-rounding-overflow-unreported.md) | P2 | M | – | todo |
| GD74 | [64 バイトを超える整数のレコードを `==` で比べると、WebAssembly の既定の build が `undefined symbol: memcmp` で失敗する](GD74-wasm-memcmp-undefined-for-wide-comparisons.md) | P2 | S | – | todo |
| GD75 | [`createBoundary` と生成バインディングが、呼び出しの途中で捨てたインスタンスや無効になったビューを使い、誤った値を成功として返す](GD75-wasm-js-hosts-use-stale-instances-and-views.md) | P2 | S | – | todo |
| GD76 | [LLVM 23 の Clang では、`-Os` と `-Oz` を付けてもコードサイズ優先の最適化が働かず、`tests/size.mjs` が失敗する](GD76-size-levels-ignored-by-clang-23-for-ir-input.md) | P2 | S | – | todo |
| GD77 | [固定小数点と有理数の `Parse.parse` が `1_234.5` を読まず、有理数の指数表記が `5.0e-02` になり、固定小数点の最小値の `%` がトラップし、どれも仕様の記述と違う](GD77-fixed-rational-parse-exponent-remainder.md) | P3 | S | – | todo |
| GD78 | [所有値と関数値（または参照）を両方持つ値を `Maybe`・`Result`・共用体に入れると、`==` や `deriving` が `E1012` で拒否される](GD78-derived-union-instance-moves-borrow-carrying-payload.md) | P3 | S | GD64, GB02 | todo |
| GD79 | [型の中の定数式の比較で、`if` を入れ子にすると検査の時間が 1 段ごとに 2 倍になり、`bool` どうしの `<` が受理される](GD79-type-level-comparison-operand-sort.md) | P3 | S | – | todo |
| GD80 | [境界検査の証明（`src/ranges_flow.rs`）が早期 `return` から `@ensures` へ進む経路を調べず、`@ensures` の条件の添字の検査を消して配列の領域外を読む](_completed/GD80-ensures-index-check-removed-after-early-return.md) | P0 | S | – | done（2026-12-24。PW12 で早期 `return` を含む `$contract.result` 束縛の区間全域化と `ranges_flow` の合流スタックを導入） |
| GD81 | [波括弧ブロックの途中に置いた `if`・`match`・入れ子のブロックのブランチに `do!` を書くと、チェッカーがブランチを `IO` の値として組み立てて捨てるため、ブランチの文が診断なしに実行されない（`else` を省くと `E1003` で拒否される）](_completed/GD81-brace-block-branch-with-do-bang-not-executed.md) | P1 | M | – | done |
| GD82 | [型別名の展開（`src/check.rs` の `TypeAliasExpansion`）が右辺の長さ・スケールの定数名を別名を使う側のモジュールで解決し、`Lib.Row` が別の長さの型になるか、正しいプログラムが拒否される](_completed/GD82-type-alias-length-constant-resolved-in-using-module.md) | P1 | S | – | done |
| GD83 | [`src/check/names_lookup.rs` が修飾名 `Vault.Secret` も参照元自身の宣言として先に探すため、`Shop.tz` の `Vault.Secret` が `Shop/Vault.tz` の `private` 宣言に解決され、ルートに `Vault.tz` があっても診断なしに `Shop/Vault.tz` の宣言が選ばれる](_completed/GD83-dotted-type-lookup-reaches-private-nested-module.md) | P1 | S | – | done |
| GD84 | [`--wasm-feature simd128` の WebAssembly で、8・16 bit レーンの論理右シフトと、自動ベクトル化されたループの 8・16 bit の右シフト・回転にレーンの幅より上のビットが混ざり、native・スカラーの WebAssembly と異なる値になる](_completed/GD84-wasm-simd128-lane-logical-right-shift.md) | P1 | M | – | done |

| GD85 | [括弧付きの長さを持つ型別名に、関数の `const` パラメーターや名前の積を渡すと、別名の長さパラメーターが引数に置き換わらず、正しい型が拒否されるか、別の長さの型として診断なしに受理される](_completed/GD85-type-alias-parenthesized-length-parameter-substitution.md) | P2 | S | – | done |
| GD86 | [`src/const_type_expr.rs` の `pre_evaluate_type_constants` がインスタンスのメソッド本体や契約の条件などを走査せず、そこだけで長さや定数実引数に使った計算式の `i64`・`bool` 定数が `E1005` で拒否される](_completed/GD86-computed-const-in-instance-method-or-contract-type.md) | P2 | S | – | done |
| GD87 | [`Names::canonical` がモジュールのキーとメンバー名を 1 つの文字列につなぐため、`A.tz` と `A/B.tz` が並ぶと `A.B.f` が診断なしに `A::B.f` に解決され、`module_identity` が別のモジュールに同じキーを付けるため、完全名の違う 2 つのファイルが `E1011` になる](_completed/GD87-module-key-collision-between-path-and-namespace.md) | P2 | M | – | done |
| GD88 | [`Arena` の要素へのブラケット形の書き込み（`g[key].f = v`、`g[key] = v`、`op=`、タプル代入の左辺、`ref mut g[key].f`）が、キーの評価中にベース `g` へガードを置かず、キーで `g` を排他借用・代入するプログラムを `E1014` にしないで受理し、キーが変更した後の `g` に書き込む](_completed/GD88-arena-bracket-write-without-base-guard.md) | P2 | S | – | done |
| GD89 | [`while let` の「条件が更新されない」警告 `W1003` が、`Array.write` など排他スライスによる配列の更新を数えず、1 回で終わるループを「終わらない」と報告し、`--deny-warnings` では有効なプログラムを拒否する](_completed/GD89-while-let-false-w1003-on-in-place-slice-update.md) | P2 | S | – | done（2026-12-26、PW20） |
| GD90 | [暗黙の複製の一覧（`src/copies.rs`）が、自己末尾呼び出しでそのまま転送する関数値の実引数を複製として数え、複製しない関数を `@no_alloc`・`@no_copy` の `E1031` で拒否し、`--warn implicit-copy` で誤った `W1006` を出す](_completed/GD90-self-tail-forwarded-argument-listed-as-copy.md) | P2 | S | – | done |
| GD91 | [ビルダー名を省略した本体で、最初の束縛の前に分解 `let` があると `Checker::implicit_prefix` がそこで走査を止め、束縛の右辺がサフィックスのない数値リテラルだと `implicit_candidates` が `IO`・`Maybe`・`Result` まで候補にするため、ビルダーが 1 つに決まる本体が `E1018` になる](_completed/GD91-implicit-builder-inference-destructuring-let-and-literals.md) | P2 | M | – | done |
| GD92 | [契約の行（`@requires`・`@ensures`）の直後がレコード更新 `{ p with x = 7 }` で始まる関数本体を、構文解析（`src/parse_control.rs` の `contract_clauses`）が `{ }` のブロックの本体と区別せず、有効なプログラムが `E1033` で拒否される](_completed/GD92-contract-lines-before-record-update-body.md) | P2 | S | – | done |
| GD93 | [`tsuzuri fmt` が、`Set.union(a, b)` や `pick::<Maybe<i64>>(x, 9)` の `(` の前に空白を入れ、行頭の `and!` をトップレベルの宣言として列 0 に出力するため、正しいファイルが `E2000` で拒否されるか、字下げの規則と違う形に書き換えられる](_completed/GD93-formatter-keyword-member-names-and-and-bang.md) | P2 | S | – | done（2026-12-26、PW20） |
| GD94 | [`src/parser.rs` のコンピュテーション文の構文解析が、空白を挟んだ `match !e`・`return !e`・`yield !e`・`do !e` を `match! e`・`return! e`・`yield! e`・`do! e` と読むため、有効なプログラムが `E1003`・`E1018` で拒否され、独自ビルダーでは診断なしに否定のない値になる](_completed/GD94-space-before-bang-read-as-computation-keyword.md) | P2 | S | – | done |
| GD95 | [wasm32 の `-O0`（LLVM バックエンド）で、要素が 1 バイトの静的な表（`match` の定数表と固定長配列の定数）を `i64` の添字で読むコードが出力され、`i32.load8_u` に `i64` のアドレスを渡す不正な WebAssembly モジュールになる](GD95-wasm32-o0-byte-match-table-invalid-module.md) | P2 | S | – | todo |
| GD96 | [`std/Cbor.tz` と `std/Json.tz` が、整数値の浮動小数点数を最短の 10 進表記にしてから正確な整数として扱い、`Cbor` の読み書きで `2^60` が `2^60 + 24` に、`65504.0f16` が `65500` に変わる](GD96-cbor-large-integral-float-changes-value.md) | P2 | S | – | todo |
| GD97 | [`Simd.alignr` のオフセットの畳み込み（`src/constants.rs` の `eval_const_scalar`）が、左辺で結果が決まる `&&`・`\|\|` の右辺も評価し、ゼロ除算を避けるガードを書いた正しいオフセットを `E1026` で拒否する](GD97-simd-alignr-offset-folder-evaluates-both-operands.md) | P3 | S | – | todo |
| GD98 | [型引数に書いた名前の積 `Row<(A * B)>`・`fix64<(A * B)>` で、`src/check.rs` が積の値の前に因子を 1 つずつ長さやスケールの範囲で検査し、値が範囲内の正しい積を `E1005`・`E1010`・`E1003` で拒否する](GD98-type-argument-product-factors-checked-as-lengths.md) | P3 | S | – | todo |
| GD99 | [定数や `const` パラメーターと同じ名前のローカル変数があると、`f::<K>` が実行時変数の `E1005` にならず、隠れた定数の値で特殊化され、同じ式の中の 2 つの `K` が別の値になる](GD99-local-shadows-constant-in-type-position.md) | P3 | S | – | todo |
| GE01 | [数値リテラルの変換（`src/numeric.rs`）が、指数が `i32`・`i64` の限界にあるとコンパイラのパニック、範囲外の 10 進リテラルの受理、値が 0 のリテラルの拒否を起こし、字句解析（`src/lexer.rs`）が `0byte` を 2 進リテラルと読んで `E0001` にする](GE01-numeric-literal-exponent-limits-and-0byte.md) | P3 | S | – | todo |
| GE02 | [LF が続かない CR を構文解析器は改行として読むが、`src/lexer.rs` の `//` コメントと `src/lsp.rs` の位置計算は改行として読まないため、コメントの後のコードが実行されずに終了コード 0 になり、末尾が CR のドキュメントの整形は同じ編集を返し続ける](GE02-lone-cr-handling-differs-between-tools.md) | P3 | S | – | todo |
| GE03 | [`opaque_record`（`crates/tsuzuri-stdlib/src/lib.rs`）にコレクションの反復子レコード（`HashSet.Iter`・`Map.Iter` など 8 種）がないため、利用者のコードがフィールドを読み書きでき、`HashSet` の内部の `HashMap` を取り出せ、偽の位置を入れると標準ライブラリの中でトラップする](GE03-collection-iterator-records-not-opaque.md) | P3 | S | – | todo |
| GE04 | [`Time.unix` が 1970 年より前の時計で `Other` エラーを返し、`File.stat` が 1677 年の約 0.85 秒間の更新時刻を `i64` の最小値として返す](GE04-time-unix-and-file-stat-range-checks.md) | P3 | S | – | todo |
| GE05 | [macOS の `Process.run` が、実行権限があって `#!` の行も実行形式のヘッダーもないファイルを `/bin/sh` で実行し、エラーを返すはずの呼び出しが `Result.Ok` になる](GE05-process-run-macos-headerless-file-shell.md) | P3 | S | (GC98) | todo |
| GE06 | [テキスト形式の診断で、10 行目以降の行を引用するとキャレット（`^`）が該当する文字より左にずれ、行番号の桁数が増えるほど離れた文字を指す](GE06-diagnostic-caret-column-shift.md) | P3 | S | – | todo |
| GE07 | [最後のアームが入れ子の `match` で終わる `E1021` に対し、`tsuzuri fix --applicability maybe --dry-run` と MCP の `tz_fix_plan` が、エラーを消さない同じ修正案を 5 ラウンド続けて適用した差分を返す](GE07-fix-dry-run-repeats-ineffective-fix.md) | P3 | S | – | todo |
| GE08 | [`-g` を付けたビルドで、行の 65,536 列目以降から始まる式があると、LLVM バックエンドが `!DILocation` に 16 ビットを超える列を書き、正しいプログラムが `E2002` でビルドできない](GE08-debug-info-column-above-65535.md) | P3 | S | – | todo |
| GE09 | [`E1042` の `certain` の修正案 `(ref ...)` が、一時値を基底にした添字にも付き、適用しても `E1013` などで拒否されるため、`tsuzuri fix` がプロジェクトのほかの修正も適用せずに `E2008` で止まる](GE09-e1042-fix-offered-for-temporary-base.md) | P3 | S | – | todo |
| GE10 | [`Fft.fwd2_parallel`・`Fft.inv2_parallel` が、最後の 2 軸の長さがどちらも 0 のとき、`Fft.fwd2`・`Fft.inv2` と違う軸番号の `EmptyAxis` を返す](GE10-fft-parallel-2d-empty-axis-error.md) | P3 | S | – | todo |
| GE11 | [`Tensor.arange_f64`・`arange_f32` の説明は `stop` を含まないと書くが、丸めで `stop` 以上の要素が入ることがあり、言語仕様が `Regex.compile` の誤りの一覧とメッセージの参照先とするページには、その一覧がない](GE11-docs-tensor-arange-and-regex-errors.md) | P3 | S | – | todo |
| GE12 | [`Effects::expr_disjoint_with_env` が `StructuralCompare`・`StructuralHash`・`StructuralDisplay`・`Interpolated` の要素インスタンスを辿らない](GE12-effects-expr-disjoint-skips-structural-and-interpolation-element-instances.md) | P2 | S | – | todo |

### TZ. tzroutine（Go の goroutine に相当する並行処理。第4期）

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| TZ01 | [tzroutine のランタイムの核（M:N スケジューラー・スタック・文脈切り替え・待ち・チャンネル・select）](_completed/TZ01-tzroutine-runtime.md) | P0 | XL | – | done（Phase 1・2。POSIX と Windows の Fiber） |
| TZ02 | [`tzroutine { }` 構文・`Routine` モジュール・終了の待ち](_completed/TZ02-tzroutine-spawn.md) | P0 | L | TZ01 | done（native の macOS・Linux・Windows。WebAssembly は TZ09） |
| TZ03 | [旧 `Channel` を `DataChannel` に改名し、Go と同じ双方向の `Channel<T>` を入れる（`for x in ch`・既定の WASM の 1 本の実行を含む）](_completed/TZ03-channel.md) | P0 | L | TZ02 | done（Phase 1・2。向きのあるハンドルは `SendOnly`・`ReceiveOnly`） |
| TZ04 | [`select` 式](_completed/TZ04-select.md) | P0 | L | TZ03 | done（native と既定の WebAssembly） |
| TZ05 | [時間（`Time.sleep`・`Time.after`・`Time.tick`・`Timer`・`Ticker`・`Time.after_func`）](_completed/TZ05-timers.md) | P1 | M | TZ03 | done（native の macOS・Linux・Windows。タイマーは組み込みの関数で `IO` を返さない。WebAssembly は TZ09） |
| TZ06 | [同期（`Mutex` の移設・`RwMutex`・`WaitGroup`・`Once`・`OnceValue`・`Cond`・`Semaphore`・`SyncMap`）](_completed/TZ06-sync.md) | P1 | L | TZ02 | done（native の macOS・Linux・Windows。既定の WebAssembly は tzroutine を起動しない 1 本の実行。`Mutex.with_lock` は tzroutine を使うプログラムで G のロック） |
| TZ07 | [`Context`（取り消し・期限）と `ErrGroup`](_completed/TZ07-context-errgroup.md) | P1 | M | TZ04, TZ05, TZ06 | done（native の macOS・Linux・Windows。`with_timeout`・`with_deadline` は `IO` を返さない。WebAssembly は TZ09） |
| TZ08 | [ブロッキング呼び出しの P の引き継ぎ（sysmon）と netpoller](_completed/TZ08-blocking-calls-netpoller.md) | P1 | XL | TZ02, TZ05 | done（`extern`・ファイル・標準入出力・GPU の呼び出しの間 P を sysmon が引き継ぐ。Net の待ちは netpoller（kqueue・epoll・`WSAPoll`）。`Routine.with_locked_thread`） |
| TZ09 | [WebAssembly（JSPI）の tzroutine](_completed/TZ09-wasm-jspi.md) | P2 | L | TZ04, TZ05, TZ06 | done（`--wasm-feature jspi` の wasm32。G は 1 本のスレッドの上を交代に走り、待つとその G の WebAssembly のスタックだけを JSPI で中断する。G のスタックは 64 KiB。import `tsuzuri_tz`・export `tsuzuri_tz_entry`／`tsuzuri_tz_fire` は spawn するモジュールだけ。デッドロックは `RuntimeError`） |
| TZ10 | [プリエンプション（長く走る tzroutine の横取り）](_completed/TZ10-preemption.md) | P2 | L | TZ08 | done（10 ms 走った tzroutine に sysmon が譲らせる。検査は再帰の呼び出しの前と、重い呼び出しのあるループ（ネイティブのすべて）。macOS・Linux の実行ファイルは呼び出しのないループも `SIGURG` で止める。Windows・オブジェクト・`--backend fast` は検査だけ。WebAssembly は横取りしない） |
| TZ11 | [`Parallel` と `Routine.scope` を tzroutine のスケジューラーへ移す](_completed/TZ11-parallel-on-scheduler.md) | P1 | M | TZ06 | done（tzroutine を使うネイティブのプログラムの `Parallel.*` はスケジューラーの上。`Domain.run` の中はプール。`Routine.scope` を追加） |
| TZ12 | [`Task`・`task { }` の削除と移行（`DataChannel` の待ちの移設を含む）](_completed/TZ12-remove-task.md) | P1 | L | TZ04, TZ07, TZ11 | done（`task { }`・`Task<T>`・`Task.*` は `E1040`（`removed_task_*`。`tsuzuri fix` が `Task.scope` を `Routine.scope` に）。ネイティブの `Parallel`・`Mutex`・`DataChannel` は全プログラムで tzroutine のランタイム。`task.c` を削除） |
| TZ13 | [`Async` と Net の `_async` の削除と移行](_completed/TZ13-remove-async.md) | P1 | M | TZ08, TZ12 | done（`Async`・`async { }`・`Async.*` と Net の `_async` は `E1040`（`removed_async`・`removed_net_async`）。reactor（`async.c`）とホスト駆動の実行器を削除し、後継はない（D2）） |
| TZ14 | [spawn しないプログラムの `Parallel.*` でも、スレッドの記憶域を読むランタイムの IR 関数を `noinline` にする](_completed/TZ14-thread-storage-across-parallel-waits.md) | P2 | S | TZ10, TZ11 | done（spawn せず `Parallel.*` を呼ぶネイティブのプログラムのうち、手伝いの tzroutine が待ちうるもの（入れ子の `Parallel.*`、ポインターを通す呼び出しや extern に届くコールバック。IR の保守的な解析）で、`--allocator small` の `tz_small_realloc` を `noinline` にする。横取りの検査は入れず、ほかのプログラムの IR は 1 byte も変わらない。すべてに付けると `Vec` を伸ばす核が 17 % 遅くなったので D1 を狭めた。`-O3` の SIGSEGV と TSan のデータ競合を再現して直した） |
| TZ15 | [ランタイムの IR の断片を改行で終え、次の断片が閉じ括弧の行から始まらないようにする](_completed/TZ15-runtime-ir-pieces-newline.md) | P3 | S | TZ02, TZ10, TZ14 | done（2026-11-08。`src/runtime/` のすべての `.ll` が改行で終わり（単体テスト `runtime_pieces_end_with_a_newline` が保つ）、つないだ IR に `}` の後に同じ行で何かが続く行は無い。spawn するか `Parallel.*` を呼ぶネイティブのプログラムでは、以前は `}define` の行にあった関数（`@tz.string.copy`・`@tz.closure.clone` など）の見出しにも `"probe-stack"="inline-asm"` が付き（Windows を除く）、その関数を通してだけ重い呼び出しに数えられていたループの横取りの検査（検査が残らなければ `@tz.preempt.poll` の定義も）が消える。174 の project の IR の違いは、行の分割、`rc`・`recursive_types` の `@tz.closure.clone` の probe、空の行 1 つ（ネイティブの `effects_sweep`、wasm32 の `concurrency`）と、スタック検査の動く wasm32 の build で分かれた行の関数の入口に入る `@tz.stack.check` の呼び出し（9 個の project に 1 つずつ）だけで、横取りの検査と `noinline` の付き方・実行結果・診断は変わらない。`runtime_definitions`・`ir_lines`・`definition_start` などの継ぎ目の処理は、別の形でつないだ IR への備えとして残す） |
| TZ16 | [tzroutine のランタイムの C のテストが CI でときどき落ちる（Windows x64 の `stack_size` は Xeon Platinum 8573C の runner だけで、`donor` の spinning の数は Windows x64 と Linux arm64 の ThreadSanitizer で）](_completed/TZ16-runtime-test-flakes.md) | P2 | M | TZ01, TZ02, TZ08 | done（2026-12-03。`stack_size`: XState に AMX を含む VM（`GetEnabledXStateFeatures` が `0x608e7`、例外の `CONTEXT` が 11,567 バイト）では、Fiber の既定のガード領域に `CONTEXT` が収まらず、溢れが `0xC0000005` で終わっていた。`CONTEXT` が 1 ページを超える x64 の機械でだけ、各 G の Fiber に `SetThreadStackGuarantee`（`CONTEXT` + 1 ページ）を設定する。`donor`: 検査が `nmspinning` を 2 回読む競合で、待ちを終わらせた値を判定するように直した（ランタイムは正しい）。失敗時に終了コード・XState・スケジューラーの状態を出す。マージ後の `main` の 10 回の実行の確認は未了） |
| TZ17 | [単一の結果を返す 1 回消費の並行ジョブハンドル（`Job<'a>`）](_completed/TZ17-job-handle.md) | P2 | S | TZ02, TZ03, A30 | done（2026-11-30。`std/Job.tz` 4 関数、native／WASM JSPI E2E と適合性規則 `TSK-032`・`TSK-033`、Windows 一時ディレクトリ削除の共有違反リトライ修正） |

### W. Tsuzuri だけで Win32 のアプリを書く（D-63）

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| W01 | [コールバックを取る `extern` に文字列の一時値を渡すと、`check` は通るのに不正な IR になる](_completed/W01-callback-extern-temporary-string.md) | P1 | S | – | done（`FunctionEmitter::call` の先頭でコールバック `extern` を直接 `host_call` へ送り、`BorrowOperand` を一時領域へ借用して呼び出し後に解放） |
| W02 | [`do!` を含む関数の `while` の中の `break` が `E1023` になる](_completed/W02-break-in-do-function.md) | P2 | S | – | done |
| W03 | [Windows のネイティブ連携の文書と診断の誤りを直す](_completed/W03-windows-interop-doc-fixes.md) | P2 | S | – | done（リンク失敗時の未定義シンボル名と `--link`/`-l`/`-L`/`[native]` の hint、`extern` 引数型・COFF object・標準ハンドルなし `IO`・リンク入力・`--backend fast` の文書修正） |
| W04 | [Windows でトラップの報告が黙って消える経路を塞ぐ](_completed/W04-windows-trap-report-lost.md) | P1 | S | – | done（Windows の `--trap-info` と tzroutine ランタイムの報告を `GetStdHandle`・`WriteFile` で直接書き、標準エラーが無い・書けないときは `OutputDebugStringW` へ送る） |
| W05 | [Windows の `--emit shared`（DLL）を実装する](_completed/W05-windows-shared-library.md) | P2 | L | – | done（`<name>.dll` と `<stem>.lib` の出力、`tsuzuri_alloc`/`tsuzuri_free` の強い `dllexport`、`.def`・PDB・ビルドキャッシュ、C++/Python/C# ホストバインディングと MinGW クロスリンク対応） |
| W06 | [Windows の GUI をヘッドレスに検査するテスト基盤](_completed/W06-windows-gui-test-harness.md) | P1 | M | – | done |
| W07 | [Windows のトラップを確実に終わらせる（fail-fast・VEH・`uwtable`）](_completed/W07-windows-trap-fail-fast.md) | P1 | M | W04, W06 | done |
| W08 | [標準ストリームが無いときの IO の意味を決めて実装する](_completed/W08-io-without-std-streams.md) | P1 | S | – | done |
| W09 | [GUI サブシステムの実行ファイル（`--subsystem windows` と `[windows] subsystem`）](_completed/W09-windows-gui-subsystem.md) | P1 | M | W08 | done |
| W10 | [Windows のリソース（マニフェスト・アイコン・版情報・`.rc`）を埋め込む](_completed/W10-windows-resources.md) | P2 | M | W09 | done（`[windows]` の `manifest`・`icon`・`version`・`resources`、`src/winres.rs` による外部ツール不要の 32-bit `.res` 生成と `RT_ICON`／`RT_CURSOR` 振り直し統合、`TSUZURI_RC` 5 段探索、ビルドキャッシュ `windows-resources` 対応） |
| W11 | [Windows の OS API（`File`・`Dir`・`Env`・`Random`・`Process`・`Time` の OS 時計）](_completed/W11-windows-os-api.md) | P1 | L | – | done（Phase 1: Win32 `File`・`Dir`・`Env`・`Time`・`Random` (`BCryptGenRandom`)；Phase 2: `CreateProcessW` による `Process.run`・バッチ拒否・1 GiB 出力上限・Windows ランタイム統合） |
| W12 | [静的コールバックの寿命の契約（native ではプロセスの寿命の間呼べる）](_completed/W12-static-callback-lifetime.md) | P1 | M | W06, W07 | done |
| W13 | [`extern` の `ref mut`（copy-in/copy-out）と、呼び出し先が書く可変バッファ・`@count`](_completed/W13-extern-ref-mut-and-mutable-buffers.md) | P1 | M | – | done |
| W14 | [同じ symbol の `extern` を、下げた C の ABI で照合して複数宣言できるようにする](_completed/W14-extern-multiple-declarations.md) | P1 | S | – | done |
| W15 | [ABI での `Maybe<H>` と `Maybe<ref R>`（NULL、native だけ）](_completed/W15-abi-nullable-handles.md) | P1 | M | – | done |
| W16 | [`@last_error`（呼び出し直後の `GetLastError`／`errno`）](_completed/W16-last-error-attribute.md) | P2 | S | – | done |
| W17 | [`extern` ごとのシステムライブラリ `@link` と `dllimport`](_completed/W17-link-attribute-dllimport.md) | P2 | M | – | done（`@link("name")` 属性・Windows `dllimport`・到達シンボルの `-l<name>` 自動収集・`tsuzuri audit` の `link` 表示） |
| W18 | [`extern type copy`（所有しない識別子のハンドル）](_completed/W18-copy-extern-type.md) | P1 | M | – | done |
| W19 | [スレッドに結び付くハンドル（`extern type local`）と、固定された文脈でだけ使える検査](_completed/W19-thread-bound-handles.md) | P1 | M | W18 | done |
| W20 | [NUL 終端の UTF-16 文字列 `ZString`](_completed/W20-zstring.md) | P1 | M | W13 | done |
| W21 | [C レイアウトの record（`@c_layout`）](_completed/W21-c-layout-records.md) | P1 | XL | W13, W15, W18（Phase 2: W20, W22） | done（Phase 1–3: `@c_layout` / `@c_layout(pack = N)`・C/C++ ヘッダー生成と `_Static_assert`・`FnPtr`/`ref ZString`/`Maybe<ref ZString>` フィールド・WASM & C#/Python/C++/JS バインディング対応） |
| W22 | [静的な関数ポインターの値 `FnPtr<F>`](_completed/W22-fnptr-values.md) | P1 | M | W12 | done |
| W23 | [コールバックから届くアプリの状態 `Anchor`](_completed/W23-anchor-state.md) | P1 | L | W12 | done |
| W24 | [`extern view`（ホストが渡したアドレスと C レイアウトの record の型付きの複写）](_completed/W24-extern-view.md) | P1 | M | W15（Phase 2: W21） | done（Phase 1–2: `extern view def` の構文・型検査・インライン NULL/アライメント検証付きロード/ストア・`@c_layout` レコード対応・パディング非破壊・効果解析・`tsuzuri audit` 表示） |
| W25 | [`extern interface`（COM の vtable のスロット呼び出し）](_completed/W25-extern-interface-com.md) | P2 | XL | W19, W21, W24 | done（2026-11-30。Phase 1〜3 完遂。`@trusted extern interface`・`Com.IUnknown`／`clone`／`cast`／`create`／`iid`・`Com.Iid<I>`・`Result<ZString, i32>`（`CoTaskMemFree`）・MSVC C++ メンバー構造体戻り値・`@count`・Windows SDK COM 実機テストを確認） |
| W26 | [COM オブジェクトを Tsuzuri で実装する（UI Automation・TSF・ドラッグ＆ドロップのため）](_completed/W26-com-objects-in-tsuzuri.md) | P2 | XL | W22, W23, W25 | done |
| W27 | [win32metadata（`.winmd`）からの生成器と公式の `win32` パッケージ](_completed/W27-win32-package-from-winmd.md) | P2 | XL | W01, W13, W14, W15, W16, W17, W18, W19, W20, W21, W22, W23, W24, W25 | done（2026-12-04。Phase 1〜3 完遂: `src/winmd.rs`（追加 crate・`unsafe` なしの ECMA-335 リーダー）、`src/bindgen_winmd.rs`・`tsuzuri bindgen --winmd FILE --api LIST -o DIR`（関数・定数・enum・`copy`/`local`/`RAIIFree` ハンドル・`@c_layout` 構造体・W36 値渡し・NS07 `ExternAddr` `extern view`・delegate・COM `extern interface` と `IUnknown` IID 識別・`CLSID_*` 定数・`W2002` スキップ・`MARKER` 出力保護と不要ファイル削除）、および Phase 3（ルート直接依存の `trusted = true` と `tsuzuri audit` の `trusted (dependency)`・JSON `"trusted":"dependency"`・`W1010` 抑制・非ルート拒否 `E2000`）。公式 `win32` パッケージ本体は `Windows.Win32.winmd` の Windows SDK ライセンス（S2）および M07 の 2026-12-04 改訂方針に従い本リポジトリのスコープ外） |
| W28 | [UI を固定した tzroutine（ファイバー）の上で動かすときのスタックと検証](_completed/W28-ui-on-fibers.md) | P2 | M | W06 | done（`tests/windows_ui_fiber.c` の 7 場面 `p`・`a`〜`f` を `main` と `Routine.with_locked_thread` で検証し最大 `84.0 KiB`（予約 1 MiB の 8.2%）、固定ファイバーに `SetThreadStackGuarantee(64 KiB)` を設定） |
| W29 | [コールバックの P の取り戻しの遅延を計測して短い経路を速くする](_completed/W29-callback-latency.md) | P2 | M | W12 | done（`benchmarks/run-callbacks.mjs` による計測と優先 P 再取得 `tzr_acquirep_for(m, 1)`・`npwait_urgent`・`tzr_sysmon_nudge` 導入、`locked-busy` p99 `9.06 ms → 0.038 ms`・`modal` p99 `3.77 ms → 0.137 ms`） |
| W30 | [Windows の実行ファイルのセキュリティの硬化（ASLR・NX・CET・CFG）](_completed/W30-windows-hardening.md) | P2 | M | W07（Phase 2: W25） | done（2026-11-30。Phase 1・2 完遂。`--cet-compat` 既定 `on`・`--cf-guard` 既定 `tables`／opt-in `checks`・`setjmp`/`longjmp` `GuardLongJumpTargetTable` 対応・ハードウェア CET シャドウスタックおよび CFG 実機検証を確認） |
| W31 | [トップレベルのコードで、最初の `let!`・`do!` より前にループがあると `E1018` になる](_completed/W31-top-level-loop-before-do.md) | P2 | S | – | done |
| W32 | [書き込みの失敗を黙って捨てる経路を塞ぐ（トップレベルの式の表示、`--overflow-report`）](_completed/W32-silent-write-failures.md) | P2 | S | W08 | done（トップレベル表示を `@write(1, ...)` 直書きにして失敗時は終了コード `1`、Windows の `--overflow-report` を `@tz.trap.write`／`OutputDebugStringW` へ転送） |
| W33 | [Windows のコマンドラインの分割を CRT（`CommandLineToArgvW`）の規則にそろえる](_completed/W33-windows-command-line-splitting.md) | P2 | M | – | done（`arguments-split.h` を UCRT の `wmain` 規則に統一し、`def main :: Array<string> -> i32` と `Env.args` を実 UCRT と完全一致） |
| W34 | [Windows の sysmon の待ちがミリ秒に切り上がり、TZ08 の 20 µs の刻みが成り立たない](_completed/W34-windows-sysmon-timer-resolution.md) | P2 | M | – | done（Windows の `tzr_sysmon` の周期待機を `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` へ移行し、5 ms 呼び出し 40 回の P 回収 `2/40 → 40/40`・p50 `0.84 ms` を確認） |
| W35 | [Windows の `--trap-mode return`（`trap.c` の移植と `.pdata`）](_completed/W35-windows-trap-mode-return.md) | P2 | L | W07 | done（Phase 1–2: `trap.c` の `SRWLOCK` 化、Windows `tzr_trap_boundary`・`tzr_abandon` と定義なし弱参照、`trap` 単独 COFF オブジェクトの `-mlink-bitcode-file` 結合、DLL・バインディングの `--trap-mode return` 対応、および Windows の `Domain.run` 対応） |
| W36 | [C レイアウトの record の値渡し（引数と結果。Windows x64・Arm64 から）](_completed/W36-c-layout-by-value.md) | P2 | L | W21 | done（Phase 1–2: Windows x64・Arm64、System V x86-64、AAPCS64。`ref` のない `@c_layout` record は C の値渡し・値返し（S1 は A。互換を破る変更として `docs/stability.md` に記録）。全 target の `declare` を Clang と突き合わせ） |
| W37 | [同梱の `tsuzuri-clang` が `-O0` の C に UBSan の実行時の参照を入れ、別のリンカーで使えない object になる](_completed/W37-bundled-clang-ubsan-objects.md) | P3 | S | – | done（`scripts/toolchain/clang.rs` の `zig cc` 経路に `ubsan_trap`／`UBSAN_TRAP` を追加し、コンパイル専用かつ Zig Debug 最適化水準かつ sanitizer 未指定時のみ `-fsanitize-trap=undefined -fno-sanitize=function` を付与。`tests/targets.rs` と `scripts/toolchain/smoke.mjs` の S-a〜S-f を追加） |
| W38 | [トップレベルの `do`（`!` なし）を含むコードで、最後の式に場違いな `E1003` が出る](_completed/W38-top-level-plain-do-misplaced-e1003.md) | P3 | S | – | done（式で終わるトップレベルのコードで、束縛が無ければ裸の `do` の後の最後の式を入口の値にする。型が `unit`・未定の式は従来どおり `unit` の文。最後の式はヒントの推論変数で検査し、腕・枝の暗黙の本体の直接実行と既存の IR を保つ。規則 CTL-034） |
| W39 | [Windows で 2 つの Tsuzuri の object を 1 つのホストにリンクできない（弱い定義の既定の名前が object ごとに違う）](_completed/W39-windows-multiple-objects-weak-defaults.md) | P2 | M | – | done（Windows COFF のすべての弱い関数・大域変数を `weak` のまま `comdat any` に入れ、`lld-link`・`link.exe`・MinGW での複数 object リンクに対応） |
| W40 | [同梱の launcher の `-x ir` の経路が `-Wl,--gc-sections` を IR のコンパイルに渡し、Windows のすべてのビルドで警告が出る](_completed/W40-launcher-ir-forwards-linker-flags.md) | P3 | S | – | done（`scripts/toolchain/clang.rs` に `compiles_ir` を追加し、`-x ir` の IR コンパイル引数から `-Wl,`・`-Wp,` を除外してリンク実行のみへ転送。`tests/targets.rs` の単体テストと `scripts/toolchain/smoke.mjs` の S-a・`docs/architecture.md` を追加） |
| W41 | [Windows のタイマーのスレッドの待ちがミリ秒に切り上がり、短い `Time.sleep` が大きく延びる](_completed/W41-windows-timer-thread-resolution.md) | P2 | M | W34 | done（高分解能待機タイマーと自動リセットイベントの組 `tzr_hires` で `tzr_timerproc` と `tzr_heap_push` の起床を統合し、1 ms `sleep` p50 `15.27 ms → 1.54 ms`・早期起床 0 回を確認） |
| W42 | [Windows x64 の `i128`・`i128u` の `/`・`%` が誤った値になり、リンクしたホストの `__int128` の除算も壊す](_completed/W42-windows-i128-division.md) | P1 | M | – | done（Windows x86-64 では `wasm.ll` の 9 個の本体を内部関数に読み替え、Win64 ABI の包み `src/runtime/i128-windows-x64.ll` を添える。Windows Arm64 と WebAssembly の IR は不変） |
| W43 | [結果の型の注釈がないラムダ・ブロックに `!` のない `do` があると、最後の式ではなく `unit` を返す型になる](_completed/W43-plain-do-in-lambda-returns-unit.md) | P2 | S | W38 | done（結果の型が決まらない本体（注釈のないラムダ・`let` の値のブロック・期待する型の無い `if` の枝や `match` の腕）で、束縛が無ければ裸の `do` の後の最後の式を本体の値にする。W38 の `entry_value` を `last_value` に改め、条件を `$entry` からビルダー名の無い本体に広げた。型が `unit`・未定の式、`do expr` と書いた最後の文は従来どおり `unit` の文。規則 CTL-035） |
| W44 | [数のリテラルの制約が破れたときの `E1003` が、単一化した位置ではなくリテラルを指す](_completed/W44-literal-constraint-error-location.md) | P3 | S | – | done（接尾辞のない整数リテラルの `Integer`・`SignedInteger` の制約が破れた `E1003` の主位置を、リテラルの型を決定した式にし、リテラルを関連位置 `required_by`（`required by this integer literal`）に回す。型を決定した式の位置を特定できないときは従来どおりリテラルを指す。文言・コード・kind は不変。規則 `TYP-027`） |
| W45 | [結果の型が決まった直接実行の本体が、`do expr`（`!` なし）で終わると、そのオペランドを本体の値として受け入れる](_completed/W45-direct-body-accepts-do-with-value.md) | P3 | S | W38 | done（2026-12-05。`Checker::direct_root` で末尾文が `do_keyword` の場合に `direct_block` を `unit` 期待型で検査し、本体の型 `unit` を呼び出し元の期待型と単一化する。既存例への影響が 0 件のため即時 `E1003` 拒否（案 a）を採用し、正常な `unit` 終端本体の IR と既存 466 プロジェクトの診断・IR 不変を確認。規則 `CTL-037`） |
| W46 | [裸の `do` を含み束縛の無い本体が `if`・`while`・`for` の文で終わると、ビルダーを推論できない `E1018` になる](_completed/W46-bare-do-body-ending-in-control-statement.md) | P3 | S | W43 | done（`src/computation.rs` に `is_plain_direct_block`・`plain_direct_root` を追加し、裸の `do` を含み制御文内部を含めて束縛・ビルダー操作が無い本体を直接実行。`body_ends_in_do` の `unit` 検査と `normal_loop_depth` を保持。規則 `CTL-036`） |
| W47 | [Windows x86-64 `--backend fast` の大規模オブジェクト出力が COFF BigObj 形式で `invalid COFF string table offset` になる](_completed/W47-fast-backend-coff-bigobj-postprocess.md) | P3 | S〜M | PB24 | done（2026-12-06。`object 0.36.7` の COFF ライターが BigObj 未実装でセクション数・番号を 16 ビットへ切り捨てていたため、`crates/tsuzuri-fast-backend/src/coff.rs` に x86-64 標準 COFF／COFF BigObj の 1 パス直接ライターを実装し、65,279 セクション超過時に 56 バイト `AnonObjectHeaderBigobj`・20 バイト `ImageSymbolEx`・32 ビット連想 COMDAT（`high_number`）へ自動切替。`IMAGE_SYM_CLASS_WEAK_EXTERNAL` + `ImageAuxSymbolWeak` を直接出力して旧後処理を廃止し、Windows x86-64 1,000 モジュール（104,089 セクション）の COFF BigObj 出力・リンク・実行結果一致を確認） |

### NS. Null 安全性の徹底（D-64）

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| NS01 | [不透明ハンドル `extern type` の非 Null 不変条件と `Maybe<H>` の NULL niche](_completed/NS01-nonnull-extern-handles.md) | P1 | M | W15 | done |
| NS02 | [`export def` とホストバインディング（C#・Python・C++）での `Maybe<H>`・`Maybe<ref R>`](_completed/NS02-export-and-bindings-nullable.md) | P2 | M | W15, NS01 | done |
| NS03 | [`tsuzuri bindgen` の Nullability 対応（`_Nullable`・`_Nonnull` と既定 `Maybe` 化）](_completed/NS03-bindgen-nullability.md) | P1 | M | W15, NS01 | done |
| NS04 | [ラムダ式引数・`for...in` の反駁可能パターンの静的検査と、`let` の反駁不可能パターン分解](_completed/NS04-irrefutable-binding-patterns.md) | P1 | M | – | done（全 Phase。単一パターン束縛の反駁可能パターンを 2027 で `E1021`・2026 で `W1012` にし、不変 `let <pattern> [: Type] = <expr>` の反駁不可能分解を追加） |
| NS05 | [強制アンラップ警告 `--warn unwrap`（`Maybe.get`・`Result.get`・`Result.get_error` の静的検出）](_completed/NS05-warn-unchecked-unwrap.md) | P2 | S | – | done |
| NS06 | [条件付きパターン束縛 `if let`（`elif let` 連鎖を含む安全な短絡取り出し）](_completed/NS06-if-let-conditional-binding.md) | P2 | M | (NS04) | done |
| NS07 | [非ゼロ外部アドレス型 `ExternAddr` と `extern view` の静的非 Null 化](_completed/NS07-extern-addr-nonnull-view.md) | P2 | S | W24 | done |
| NS08 | [`Owned.call` の部分適用が `Capture` 検査をすり抜けて解放後読み出しになる不具合の修正](_completed/NS08-owned-call-partial-capture-check.md) | P0 | S | – | done（`Owned.call` の結果が関数型のとき、直接呼び出し・パイプライン・関数値・ジェネリック単相化のすべてで第 2 引数に `Capture` を要求し、`owned2` の二重解放・解放後読み出しを `E1005` で拒否） |

### NC. 数値計算基盤と NumPy 互換機能（案 C: ハイブリッド。D-65）

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| NC01 | [複素数型 `Complex<'a>` と組み込み `Math` の不足関数群](_completed/NC01-complex-and-extended-math.md) | P1 | M | – | done（opt-in `std/Complex.tz` 32 関数 + 組み込み `Math` 23 関数 + `Int` 6 関数、ネイティブ/WASM 決定論実装・全 doc テスト） |
| NC02 | [`Tensor` コア基盤の拡張（`Tensor.Mut`・負/0 ストライド・ブロードキャスト・生成 API・`Eq`/`Display`）](_completed/NC02-tensor-core-views-and-broadcasting.md) | P0 | L | – | done（64 軸上限・負/0 ストライド・`Tensor.Mut`・`Tensor.Error`・NumPy 互換ブロードキャスト・Fortran レイアウト・生成 API 群・`Eq`/`Display`） |
| NC03 | [算術演算子型クラス（`Add`/`Sub`/`Mul`/`Div`/`Rem`/`Neg`）の借用対応（案 C・言語拡張 ①）](_completed/NC03-borrowed-arithmetic-operators.md) | P1 | L | – | done（D1-A: 非組み込み型の算術インスタンスを共有借用 `ref` で特殊化・値受け取りアダプター生成・`std/BigInt.tz` 非消費演算対応） |
| NC04 | [汎用 `Index` 型クラスとスライス記述子モジュール `Slice`（案 C・言語拡張 ②）](_completed/NC04-generic-index-class-and-slice.md) | P1 | L | (NC02) | done（Phase 1–2: 組み込み 3 引数クラス `Index`/`IndexMut`、`FRONTEND_FORMAT = 27`、opt-in `std/Slice.tz`、`Tensor`/`Matrix`/`MatrixView`/`Map`/`HashMap` のインスタンスと `slice`） |
| NC05 | [`Tensor` の形状操作・結合/分割・ファンシーインデキシング・ブールマスク](_completed/NC05-tensor-shape-indexing-and-masking.md) | P1 | M | NC02, (NC04) | done（形状操作・`pad` 5 モード・結合/ゼロコピー分割・ブールマスク/ファンシーインデキシング・`Tensor`/`View`/`Mut` マスク `Index`/`IndexMut` インスタンス） |
| NC06 | [ブロードキャスト対応の要素ごと演算（ufunc）・比較・インプレース出力・演算子インスタンス](_completed/NC06-tensor-ufuncs-and-elementwise.md) | P1 | L | NC01, NC02, (NC03), (A37) | done（ブロードキャスト反復エンジン `map_into`/`map2`/`map2_into`/`map3`/`map3_into`/`map2_in_place`、四則/床除算/数学/比較/論理/ビット ufunc、両側スカラー版、`_into`・`_in_place`、同型 `Tensor` 演算子インスタンスと非公開 `*_or_trap` カーネル、計 130 公開関数） |
| NC07 | [軸指定の還元・統計・累積・ソート・探索・集合演算](_completed/NC07-tensor-reductions-stats-and-sorting.md) | P1 | L | NC02, NC05, NC06 | done（`AxisOptions`/`AxesOptions`/`VarianceOptions`、単一軸・複数軸縮約と `nan*` 版、累積・有限差分・数値微分・台形積分・1D 畳み込み/相互相関・線形補間、分位点 5 手法・ヒストグラム・`bincount`・`digitize`・`cov`/`corrcoef`、`NaN` 末尾安定ソート・期待 $O(n)$ introselect・`searchsorted`・1D 集合演算、`numpy-migration.md`） |
| NC08 | [線形代数モジュール `Linalg` とテンソル縮約（`matmul`/`tensordot`/`einsum`/分解/求解）](_completed/NC08-linalg-core-and-einsum.md) | P1 | XL | NC01, NC02, NC05, NC06 | done（Phase 1–3: opt-in `std/Linalg.tz`、バッチ `matmul` と共通 `B` 行結合高速経路・`tensordot`・`einsum`/`einsum_path`・複素数版、部分ピボット `lu`・`cholesky`・Householder `qr`・1D/複数右辺 `solve`・再利用求解・SVD `lstsq`・`inv`/`det`/`slogdet`/`matrix_power`/ノルム/`cond`、Hestenes-Jacobi `svd`/`pinv`/`matrix_rank`・実対称/複素エルミート `eigh`・Hessenberg+Francis 実 Schur `eig`） |
| NC09 | [高速フーリエ変換 `Fft` と多項式 `Polynomial`](_completed/NC09-fft-and-polynomial.md) | P2 | L | NC01, NC02, NC08, (NC15) | done（Phase 1・1b・2: opt-in `std/Fft.tz`（任意長の複素・実数・エルミート・2D/ND 変換、基数 4・2・3・5 の混合基数と滑らかな畳み込み長の Bluestein、`fftfreq`・`fftshift`、不変の `Fft.Plan` と確保なしの `execute_into`・`execute_in_place`、直列とビットが同じ `fft_parallel`・`fft2_parallel` と逆変換。48 関数）と opt-in `std/Polynomial.tz`（昇べきの係数の配列の評価・四則・微積分・`fit`・`roots`、Chebyshev・Legendre。23 関数）。D1 は委任で承認（2026-11-28）） |
| NC10 | [`Random` の数値計算向け拡張（PCG64・`SeedSequence`・確率分布）と opt-in `RandomTensor`](_completed/NC10-random-distributions-and-generators.md) | P2 | M | NC01, NC02, (NC08) | done（Phase 1・2: 常時ロードの `std/Random.tz` に PCG-XSL-RR 128/64 の `Pcg64`、NumPy の `SeedSequence` と同じ混ぜ方の `SeedSequence`（`seed_sequence_spawn` で独立した子）、`pcg64_from_os`、`pcg64_next_u64`／`_f64`／`_i64_range`、15 のスカラー分布。opt-in の `std/RandomTensor.tz` に 16 のテンソル生成（スカラーの生成を行優先に並べたものとビット一致）、`dirichlet`・`multivariate_normal`・`permutation`・`shuffle_axis`・`choice_weighted`。種を明示する関数は `pure`・権限なし・WASM の import なしで、native／WASM の `-O0`／`-O3` でビット一致。生の列は NumPy の `PCG64` と一致し、分布は一致しない） |
| NC11 | [テンソル永続化モジュール `TensorCodec`（`.npy`/`.npz`/Safetensors/CSV）と `TensorIO`（ファイル/`mmap`）](_completed/NC11-tensor-codec-and-io.md) | P2 | L | NC01, NC02, (W11) | done（Phase 1・1b・2: opt-in `std/TensorCodec.tz`（`np.save` とバイト一致の `.npy`、形式 1.0〜3.0・big-endian・Fortran 順の読み込み、ZIP64 と純 Tsuzuri の Deflate／Inflate を含む `.npz`、Safetensors、CSV／TSV。不正な入力は必ず `Result.Error`）、封じた型クラス `std/TensorElement.tt`、`std/TensorIO.tz`（`fs` 権限のファイルの読み書きと、`Drop` で解除する読み取り専用のマップ `MappedTensor`・`view`。POSIX・Windows、WASI は `Io` エラー）。非公開の組み込み 5 つ（`TensorCodec.__to_bytes`・`__of_bytes`、`TensorIO.__mmap_slice`、`Os.__map`・`Os.__unmap`）。Windows のマップは CI で確かめる） |
| NC12 | [C FFI 数値可変バッファ拡張と外部 BLAS / LAPACK 明示バックエンド](_completed/NC12-ffi-numeric-buffers-and-blas-lapack.md) | P2 | L | W13, NC01, NC08 | done（2026-11-29。native の `extern` のバッファ（共有と可変）に `i8`・`i16`・`i64u`・`f32`・`Complex<f32>`・`Complex<f64>` を足して、C が同じ幅で持つ数値型（8〜64 bit の整数と `float`・`double`）の全部と複素数を写さずに渡せるようにし、native の `export def` は `Complex` を除く数値の配列を共有の引数に取る（C#・Python・C++ のバインディングも）。WebAssembly は `E1008` `abi_native_only`。外部の BLAS・LAPACK の明示バックエンドは opt-in の `std/Blas.tz`（`gemm` の `matmul`・`matmul_f32`・`matmul_complex`・`matmul_complex_f32`。行優先の窓とその転置は写さない）と `std/Lapack.tz`（`solve`・`cholesky`・`svd`・`svd_full`・`eigh`。`f64`、LP64 の Fortran の記号）。ライブラリは利用者がリンクし（同梱しない）、自動選択はなく、リンクしていなければ `E2002` の案内。D1・D2 は委任で承認。「実装と検証（2026-11-29）」） |
| NC13 | [テンソル向けハードウェア高速化（x86-64 FMA・`f16` 拡充・SIMD/Parallel/タイリング GEMM・GPU カーネル）](_completed/NC13-tensor-simd-parallel-and-gpu-kernels.md) | P2 | XL | NC02, NC06, NC07, NC08, (NC15) | done（2026-11-30。Phase 1〜4 完遂: x86-64 FMA3 CPUID 検証と `@cpu` ハードウェア `@llvm.fma` 下降、`f16x8`・`f16x16` SIMD、`Tensor.*_parallel`・`Linalg.matmul_parallel`、$B$ パネルパッキング L1/L2 タイル GEMM、$B=32$ 2×2 レジスタブロック `Linalg.cholesky`、`Gpu.map2`・`reduce`・`matmul` と `_relaxed` の Vulkan／WebGPU／Auto 実装・9 サンプル実測） |
| NC14 | [Python / NumPy ゼロコピー相互運用（`--emit bindings-py` Buffer Protocol・`__array_interface__`・DLPack）](_completed/NC14-python-buffer-protocol-and-dlpack-bindings.md) | P3 | M | NC02, NC12 | done（2026-11-30。Phase 1・2 完遂: ネイティブ `export def` の `ref Tensor.View<T>`／`Tensor<T>` 記述子 ABI と境界検査、`--emit bindings-py` の PEP 3118 `memoryview`・`__array_interface__`・DLPack 0.8／1.0 ゼロコピー双方向相互運用） |
| NC15 | [借用入力をゼロコピーで共有できるチャンク並列組み込み（`Parallel.for_each_chunk_with`）](_completed/NC15-parallel-borrowed-chunk-input.md) | P1 | M | – | done（共有借用入力を同期並列ワーカーへゼロコピー共有する `Parallel.for_each_chunk_with` を追加し、`Matrix.mul_parallel` の `Arc` 複製を除去） |
| NC16 | [土台を借りる添字に `ref` を必須にし、要素の読み出しを確保なしにする（NC04 の後続）](_completed/NC16-index-ref-and-zero-alloc-element-reads.md) | P0 | M | A37, A38 | done（土台を借りる `Index` に `ref` を必須化（`E1042`）し、値返却の `ref` は `E1003`、曖昧候補は `E1043`、`Tensor` 要素読み出しを確保 0 回＋1〜4 軸タプル添字に対応） |
| NC17 | [edition 2028 と範囲の構文の一本化（終端を含む `..`、`..<`、`<..`、`<..<`、`^k`）](_completed/NC17-edition-2028-inclusive-range-family.md) | P1 | XL | – | done（Phase 1–3: `i64u` 範囲上限飽和除去・edition 2028 の範囲構文統一（終端込み `..`、`..<`、`<..`、`<..<`、F# 方式 `^k`、`W1013`/`W1014`、`tsuzuri fix --edition 2028`）と `std/` 移行） |
| NC18 | [多次元の角括弧の添字 `t[i, a..b, ..]` と厳格なキー `Slice.Sel`](_completed/NC18-multi-axis-bracket-indexing.md) | P1 | L | A37, A38, NC16, NC17 | done（Phase 1–2: `MultiIndex` 構文、`Slice.Pos`/`Bound`/`Sel`（`Item`/`Span`/`Whole`/`Rest`/`AddAxis`）、`Tensor`/`Matrix`/`MatrixView` の多次元要素アクセスと厳格スライス窓、`^k` 要素読み書き） |
| NC19 | [演算子の拡張インスタンス（`View` どうし・`Tensor` と `View`・スカラーとの演算子）](_completed/NC19-operator-extension-instances.md) | P1 | L | NC06, A37, (A40), (NC16), (NC18) | done（3 引数 `Add<L, R, O>`〜`Pow`・2 引数 `Neg<S, O>` ヘッダ、単一演算子表と被覆規則 `E1016`、リテラル型決定と柔らかいヒント、`std/Tensor.tz` の 43 生成インスタンス） |
| NC20 | [複合代入 `+=`・`-=`・`*=`・`/=`・`%=` と書き込み窓 `ref mut t[…]`（組み込みの `AddAssign` 系と `IndexBorrowMut`）](_completed/NC20-compound-assignment-and-mutable-index-views.md) | P2 | L | A37, A38, A39, NC18, NC19, (A40) | done（Phase 1–3） |
| NC21 | [`Complex` と実数のスカラーの演算子（演算子の拡張インスタンス 8 個）](_completed/NC21-complex-real-scalar-operators.md) | P2 | S | NC19 | done |

### M. Tsuzuri だけで macOS のデスクトップアプリを書く（D-67）

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| M01 | [Objective-C のクラスの型と所有（`extern class`・`ObjC.Object`・`ObjC.Sel`、retain/release を所有に下げる、nil は `Maybe`）](_completed/M01-objc-class-types.md) | P1 | L | (M22), (M20) | done（`extern class`・`ObjC.Object`／`Class`／`Sel`・`retain`／`upcast`／`upcast_owned`／`downcast`／`sel`、drop で release、`@returns_*`、`@weak` のクラス、データシンボルの物体、監査の行、`-lobjc`） |
| M02 | [型付きのメッセージ送信（`extern class` のメンバー、`objc_msgSend` を宣言どおりの C の型で呼ぶ、`BOOL`・`f32`・`f64`・構造体の結果、カテゴリー、定数の NSString）](_completed/M02-objc-typed-message-send.md) | P1 | XL | M01, (W36) | done（Phase 1–2: メンバー・`extern category`・`Self`・族の所有・`BOOL`／小さい整数／`f32`／`f64` の幅・`ObjC.literal`・`@c_layout` の値渡しと値返し。`call` の型は clang の参照と一致） |
| M03 | [Objective-C のクラスを Tsuzuri で定義する（`extern class export`・オーバーライド・プロトコル・`Super` への送信・`Anchor` の状態・構造体を受け返す IMP）](_completed/M03-objc-classes-defined-in-tsuzuri.md) | P2 | XL | M02, (W36), (M09) | done |
| M04 | [Block（`^{}`）を作る・受け取る（`ObjC.Block<F>`）](_completed/M04-objc-blocks.md) | P2 | L | M01, (M02), (M03), (M09) | done |
| M05 | [Objective-C の例外の境界（`Result<R, ObjC.Exception>` と宣言した呼び出しの地点だけで受ける。D-10 の狭い解釈。D-67 の分岐 2 で承認）](_completed/M05-objc-exception-boundary.md) | P2 | M | M02 | done（2026-11-29。メンバーと `extern def` の結果の `Result<R, ObjC.Exception>`、組み込みの型 `ObjC.Exception`（`sync`）と `ObjC.exception_name`・`ObjC.exception_reason`。呼び出しの形ごとの `noinline` の補助関数 `tz.objc.boundary.<n>` だけが personality と LSDA を持ち、`invoke` と `catch ptr @OBJC_EHTYPE_id` で受ける（D11。境界でない例外は今までどおり最初の Tsuzuri のフレームで止まる）。例外の経路でも一時の複写と借用を解放し、`ref mut` は書き戻さない。tzroutine のプログラムでは補助関数がブロッキングの包みを持つ。C++ の例外・`--backend fast`（`E2002`）・wasm と Apple でない native（`E1008`）は変わらない。「実装と検証（2026-11-29）」） |
| M06 | [C の大域データシンボルの `extern` と NUL 終端の UTF-8 文字列 `ZUtf8String`](_completed/M06-extern-data-symbols-and-zutf8string.md) | P1 | L | (M01), (NS07) | done（Phase 1–2: `extern "sym" view def`・`extern "sym" address def`、opt-in `std/ZUtf8String.tz` と `ZUtf8String.literal`、`ref ZUtf8String` / `Maybe<ZUtf8String>` の C ABI と `tsuzuri audit` 報告） |
| M07 | [Apple SDK のヘッダーからの宣言の生成器（`tsuzuri bindgen --objc`。W27 の生成器の macOS 版）](_completed/M07-apple-sdk-bindgen-and-package.md) | P2 | L | M01, M02, M06, M20, W17, (M03), (M04), (M05), (M09), (M17), (W27), (W36) | done（2026-12-05。Phase 1: `src/bindgen_objc_input.rs`（JSON の AST の流しの切り出し、`file` の追跡、symbol graph、`swift_attr`、D14 の走査）・`src/bindgen_objc.rs`（模型・一覧と閉包・写像・名前・書き出し）、`tsuzuri bindgen --objc`。AppKit の一覧の生成は 4.9 秒で、headless の実行は 0。`extern class` に `@link` を書けないので framework のリンクは `[native] frameworks` か `--framework`（M24 を起票）。Clang は `TSUZURI_CLANG`、無ければ `xcrun --find clang`（同梱の launcher は sysroot を拒む）） |
| M08 | [macOS の GUI に `Routine.with_locked_thread` を勧める文書と `E1013` の誤り（with_locked_thread はワーカー M に固定し、メインスレッドにはならない）](_completed/M08-macos-main-thread-docs-and-e1013.md) | P1 | S | (W28) | done（`E1013` 診断文・`E1013.md`・`native-interop.md`・`routine.md`・`docs/language.md` のメインスレッド注意事項明記） |
| M09 | [メインスレッドへの投入（`MainThread`）とメインスレッドに結び付くハンドル（`extern type main`・`extern class main`）](_completed/M09-main-thread-dispatch-and-handles.md) | P2 | L | (M01), (M08) | done（2026-11-28。Phase 1〜3。`MainThread.post`・`after`・`is_current`（macOS。境界の終わりに残った投入は呼ばずに drop、ほかの native は `E2002`、wasm は `E2000` `wasm_main_thread_unsupported`）、`extern type main`・`extern class main` と効果 `main_thread`（`E1013` の `main_thread_code_spawned`・`main_thread_function_value`、`E1008` の `objc_class_main_base`、コールバック・export・test・bench の入口の検査）、どのスレッドからでも読める `Anchor.Shared`（`create_shared`・`shared_token`・`read_shared`・`detach_shared`・`release_shared`）。「実装と検証（2026-11-28）」） |
| M10 | [tzroutine と `main` の autorelease pool（`ObjC.with_autorelease_pool`）](_completed/M10-objc-autorelease-pools.md) | P2 | M | M01, (M02) | done（2026-11-29。Phase 1・2。`ObjC.with_autorelease_pool :: (unit -> 'a) -> 'a`（スケジューラーを使うプログラムでは push の前から pop の後までスレッドに固定。固定する境界、効果 `extern`、権限 `ffi`）、Objective-C を使うプログラムの実行ファイルの `@main` の pool、Objective-C のイメージの tzroutine のランタイムだけが回す実行区間の pool（`-DTZR_OBJC_POOLS`）。W14 の `i64` の結果の素の retain はブロッキングの包みの中に入れた。Objective-C を使わないプログラムの IR とランタイムは変わらない。「実装と検証（2026-11-29）」） |
| M11 | [Swift のバインディングの生成（`--emit bindings-swift`）](_completed/M11-swift-bindings.md) | P3 | L | (NS02) | done（2026-11-30。`--emit bindings-swift`、Swift 6.1+ コンパイラ（言語モード 5・6／`-default-isolation MainActor` 対応、Swift 6.4.2 で検証済み）、`#if canImport(<Name>C)` と bridging header の両対応、10 種数値配列スライス、`OpaquePointer` ハンドルラッパー、`Optional`、`TrapError`／`NestedCallError`） |
| M12 | [ウィンドウへの GPU の表示（バンドルの中の GPU ランタイムの探索と CAMetalLayer への提示）](_completed/M12-gpu-presentation-to-window.md) | P3 | L | (NC13), (M01), (M02), (M15) | done（Phase 1・2。2026-12-06） |
| M13 | [デスクトップの OS サービスの公式パッケージ（クリップボード・ファイルダイアログ・通知・設定・バンドルの資源。std に入れない）](_completed/M13-desktop-os-services-package.md) | P3 | XL | M07, (M15), (M04), (M09) | rejected（2026-12-09 に却下。2026-12-04 の方針で、このリポジトリの範囲の外。言語から独立したライブラリとして別に開発する） |
| M14 | [TLS と HTTP クライアントの公式パッケージ（E09 D13 に沿う。macOS は Network.framework）](_completed/M14-tls-http-packages.md) | P3 | XL | M04, M09, M20, (W17), (M07) | rejected（2026-12-09 に却下。2026-12-04 の方針で、このリポジトリの範囲の外。言語から独立したライブラリとして別に開発する） |
| M15 | [`.app` バンドルの生成（`--emit app`）と `[macos]` の manifest の節・`.dSYM`・`Env.executable_path`](_completed/M15-macos-app-bundle.md) | P2 | L | (M17), (M20) | done（2026-11-28。`--emit app`（`Info.plist`・`PkgInfo`・`Resources`・`Frameworks`、内側からの ad-hoc 署名と `bundle_id` の Identifier）、`-g` の `Name.app.dSYM`、`[macos]` の `bundle_id`・`name`・`version`・`build`・`icon`・`resources`・`embed`・`info_plist`・`category`・`ui_element`、`Env.executable_path`（macOS・Linux・Windows。WASI は `ENOSYS`）。Developer ID の署名と公証は M16。「実装と検証（2026-11-28）」） |
| M16 | [Developer ID 署名・hardened runtime・公証（`tsuzuri notarize`）と生成コードの硬化の記録（W30 の macOS 版）](_completed/M16-macos-signing-notarization-hardening.md) | P2 | M | M15 | done（2026-11-29。`[macos]` の `sign_identity`・`entitlements`・`hardened_runtime`・`timestamp`（`--emit app` の署名を内側から `codesign --force --sign <identity> [--options runtime] [--timestamp | --timestamp=none]`、entitlements はバンドルだけ、`embed` の framework の中のコードも深いものから、キーがなければ M15 の ad-hoc のまま。`timestamp` と ad-hoc の組は `E0002`）、ad-hoc・hardened runtime・`embed` の衝突の `macos_signing_conflict`、`tsuzuri notarize Name.app --keychain-profile <名前>`（署名の事前の検査、`ditto`、`notarytool submit --wait --output-format json`、`stapler staple`・`validate`。秘密は受け取らない。`notarize_signature_unsuitable`・`notarization_rejected`）、`TSUZURI_CODESIGN`・`TSUZURI_NOTARYTOOL`、硬化の記録（`tests/macos_hardening.mjs`）。D3 は測定の後に生成コードへ `ssp` を付けないと決めた。本物の Developer ID と公証は未確認。「実装と検証（2026-11-29）」） |
| M17 | [最低 OS 版の指定（`[macos] min_version`）と弱い import（`@weak`）](_completed/M17-macos-min-version-and-weak-import.md) | P1 | M | (M22), (M01), (M06) | done（`[macos] min_version` と既定 `12.0`、`@weak` Mach-O 関数/データシンボル弱参照、`Env.os_version`） |
| M18 | [Intel Mac（`x86_64-apple-darwin`）と Universal 2（d719cf68 の「5 つのプラットフォーム」の方針を改める決定が要る。D-67 の分岐 3 では改めないと決めた）](_completed/M18-intel-mac-and-universal2.md) | P3 | XL | (W36), (M17), (M02) | rejected（2026-12-09 に却下。D-67 の分岐 3 で方針を改めないと決めた） |
| M19 | [GUI として起動したときのトラップとランタイムの報告を unified logging（`os_log`）へ送る](_completed/M19-macos-trap-report-os-log.md) | P2 | M | – | done（2026-11-28。Apple の実行ファイル（`build --emit exe`・`--emit app`・`run`）は、標準エラーが閉じているか `/dev/null` のときだけ、トラップとランタイムの報告を unified logging（subsystem `dev.tsuzuri.runtime`、category `trap`・`runtime`）へ送る。端末・パイプ・ファイルへ書くバイト列と、ほかの OS・object・shared の出力は変わらない。「実装と検証（2026-11-28）」） |
| M20 | [macOS の framework のリンク入力（`--framework`・`-F`・`--rpath`・`[native] frameworks`・`@link(framework = ...)`）](_completed/M20-macos-framework-link-inputs.md) | P1 | M | (W17), (M22) | done（Phase 1–2: `--framework`/`-F`/`--rpath`、`[native] frameworks`/`framework_search`/`rpath`、同梱 clang 用 `xcrun` SDK 解決、`@link(framework = "...")`） |
| M21 | [`extern view` の書き込みに一時の record を渡すとコンパイラが panic する](_completed/M21-extern-view-temporary-record-panic.md) | P1 | S | – | done（`extern view` 書き込みの `BorrowOperand` を `operand_borrow` + `release_operands` で一時領域に下げる修正） |
| M22 | [本体のない `extern def` の直後の `@c_layout`・`@literal` が `E0002`（制約行）になる](_completed/M22-attribute-after-bodyless-extern-def.md) | P1 | S | – | done（宣言列の任意の `@ident` で本体のない signature を終端する構文修正） |
| M23 | [Objective-C の物体の出力引数（`NSError **`）と弱い参照（`ObjC.Weak<C>`）](_completed/M23-objc-out-parameters-and-weak-references.md) | P2 | L | M01, M02 | done（2026-11-29。Phase 1・2。`extern def` とメンバーの引数の `ref mut Maybe<C>` を ARC の pass-by-writeback（retain しない写し込みと `objc_storeStrong` の書き戻し。ブロッキングの包みの中）で渡し、`ref mut C` は `E1008` `objc_inout_object`。`ObjC.Weak<C>`（opt-in の `std/ObjC.tz` の不透明な record。箱は `@tz.alloc` の 8 バイト）と `ObjC.weak`・`ObjC.load_weak`・`ObjC.copy_weak`（`objc_initWeak`・`objc_loadWeakRetained`・`objc_copyWeak`、drop は `objc_destroyWeak`）。スレッドの性質は `C` に従う。新しい形を使わないプログラムの IR・header・`check --json` は変わらない。「実装と検証（2026-11-29）」） |
| M24 | [`extern class`・`extern category` に `@link(framework = "...")`（と `@link("lib")`）を書けない](_completed/M24-link-attribute-on-extern-class.md) | P2 | M | M01, M20, W17 | done |

### KS. Linux kernel coding style 準拠と標準ライブラリ関数名のシンプル化（D-70）

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| KS01 | [Linux kernel coding style 準拠の公式スタイル規約とシンプル命名原則の文書化](_completed/KS01-linux-kernel-coding-style-docs-and-guide.md) | P1 | S | – | done（2026-12-12。`docs/language`・`guide/`・`AGENTS.md`・`README.md`・`GUIDE.md` に公式スタイル規約・命名 2 大原則・`UPPER_SNAKE_CASE` 定数例・標準インデントブロック例を整備） |
| KS02 | [`std/` コードベースのスタイル正規化（4スペース統一・`private const` 大文字化・一体記法整理）](_completed/KS02-std-formatting-and-style-normalization.md) | P1 | M | (KS01) | done（2026-12-12。公開 API 不変（`api-diff` 0 件）のまま `std/` 81 ファイルを 4 スペース統一、95 件の `private const` を `UPPER_SNAKE_CASE` 化、トップレベル `def`+`fn` 2,958 箇所を一体記法へ統一） |
| KS03 | [OS・パス・環境・時刻・文字モジュールの関数名シンプル化と重複排除](_completed/KS03-std-sys-and-char-simple-names.md) | P1 | M | KS02 | done（2026-12-12。汎用改名診断 `E1040`（`renamed_std_function`）＋ `tsuzuri fix` 1 ラウンド書き換え基盤を実装し、`Dir`/`File`/`Path`/`Env`/`Time`/`Char`/`Utf8Char` 7 モジュール 32 関数をシンプル化、`std` doc-test 1,884 件・conformance 283 件通過） |
| KS04 | [`Maybe` / `Result`・文字列・バイト列・I/O バッファモジュールの関数名シンプル化と重複排除](_completed/KS04-std-core-text-and-bytes-simple-names.md) | P1 | L | KS03 | done（2026-12-13。`Maybe`/`Result`/`String`/`Utf8String`/`ZString`/`ZUtf8String`/`Bytes`/`SmallBytes`/`ByteWriter`/`BufIo`/`Json` 11 モジュール 112 旧関数名をシンプル化し `String.char_count` を `String.len` へ統合、8 組み込みと内部フック・`E1040`＋`tsuzuri fix` 1 ラウンド移行を同期） |
| KS05 | [コレクション・数値・FFI モジュールの関数名シンプル化と重複排除](_completed/KS05-std-collections-numeric-and-ffi-simple-names.md) | P2 | L | KS04 | done（2026-12-13。コレクション 16 モジュール・数値 5 モジュール・`ObjC` の計 22 モジュール 138 旧関数名を共通短語彙・重複排除名へ統一し、16 組み込み・`@soa`・`std/Tensor.tz`・`E1040`＋`tsuzuri fix` 1 ラウンド移行を同期） |
| KS06 | [`IO` モジュールと無修飾組み込み関数の C 風シンプル化](_completed/KS06-io-and-unqualified-builtins-simple-names.md) | P2 | L | KS05 | done（2026-12-13。`IO` 公開 10 関数を `print`/`puts`/`eprint`/`eputs`/`gets` と `try_` 版へ、無修飾組み込み 4 関数を `strdup`/`str`/`int`/`flt` へ改名し、`tsuzuri_io.*` ホスト ABI 保全・`renamed_builtin`（`E1040`）＋KG golden・`vsc/`・全ガイド例の一括同期を完了） |

### NL. 数値リテラルの全小文字短縮サフィックス優先化と期待型省略推論・精度損失検査（D-71）

| ID | チケット | 優先 | 規模 | 依存 | 状態 |
|---|---|---|---|---|---|
| NL01 | [数値リテラルの全小文字短縮サフィックス体系（案 A ＋ `fx`／`qfx`）と `tsuzuri fmt` 正規化](_completed/NL01-all-lowercase-short-numeric-suffixes-and-fmt.md) | P1 | M | – | done（2026-12-14。全 21 スカラー型短縮サフィックス＋固定小数点 `fx`／`qfx`、完全型名サフィックス・`I` 共存（`E0004` `short_literal_suffix_rejected` 退役）、`tsuzuri fmt` 短縮形正規化を実装） |
| NL02 | [サフィックス省略推論の対称化・小数リテラル遅延推論・整数リテラル精度損失検査](_completed/NL02-unsuffixed-numeric-inference-symmetry-and-exactness.md) | P1 | M | NL01 | done（2026-12-14。`\|>`・入れ子二項演算・配列／リスト・`if`・`match` における `untyped_numeric_tree` 対称推論、未注釈小数リテラルの `GenericFloat` 遅延推論、およびサフィックスなし整数リテラルの精度損失拒否 `float_literal_inexact`（`E1009`）を実装） |
| NL03 | [数値リテラル短縮サフィックス・省略推論の言語仕様・AI ガイド・適合性規則・VS Code 文法同期](_completed/NL03-numeric-literal-docs-guide-spec-and-vscode.md) | P1 | S | – | done（2026-12-14。`vsc/` TextMate 文法と単体テスト、`docs/language/06-numerics-recursion-abi.md`・`docs/stability.md`、`guide/`、`spec/rules/NUM.md` を更新） |
| NL04 | [サフィックス省略最優先・`sbyte`/`byte`/`ubyte` の `y`/`uy` 短縮形優先ルール徹底と `0x...byte` 対応](_completed/NL04-sbyte-byte-ubyte-short-suffix-priority.md) | P1 | S | NL01, NL02, NL03 | done（2026-12-14。`0xFFbyte` 字句・`fmt` 正規化対応、`Deflate.tz`・`std/`・`examples/` の IR 完全一致検証付きサフィックス省略＋`y`/`uy` 化、`README.md`・`docs/language/`・`guide/`・`Tsuzuri-Reference` の 2 段階優先規約反映を完了） |

## 推奨フェーズ

依存関係と価値の順に並べています。同じフェーズ内でも、上に書いたものから着手してください。

| フェーズ | 目的 | チケット（推奨順） |
|---|---|---|
| 0. 準備 | 誰でもビルドできる状態にする | G01 |
| 1. 基盤 | データを型で表し、失敗を値で扱い、診断を改善する | A01 → A02 → A03、E01 → E02 → B01、G02、A05、C05、B03 |
| 2. 最小標準ライブラリ | 文字列・数値・配列を実用的に扱う | D01、D03、D04、A08、A11、C03、C01、C04、D02、A06 → A07、B02、B04、G04、E07 |
| 3. 実用化・性能 | ホスト連携・並列・ツール | E05、F01 → F02、C02、G05、G06、G03、A04、D06 |
| 4. エコシステム | 大規模開発と高度な最適化 | G07、G08、E03、C06、C07、A09、F03、F04、F05、E06、B05、D05、G09 |
| 5. 長期 | 研究開発を伴う大型機能 | E04、F06、F07、A10、B06、G10、G11 |
| 6. 第2期・導入障壁 | 既存アプリへの組み込みと日常の開発を妨げる劣位を除く | G20 → G12、G14、F11、E12、E14、B07 → E08、C09、D07 |
| 7. 第2期・表現力と性能 | 所有権モデルの表現力・性能・エコシステムの差を縮める | A15、A12 → A13 → C08、A14、A16、F12、F13、F08、C10、D08、D09、E11、E13、E10、G16、G18、G17、G13 |
| 8. 第2期・長期 | 研究開発や外部環境の整備を伴う機能 | B08 → E09、F09、F10、C11、D10、D11、G15、G19（すべて完了） |
| 9. 追加（2026-10-07） | 言語リファレンスの執筆で見つけた不具合を直し、ローカルな再帰を書けるようにする | D12、B09（すべて完了） |
| 10. 追加（2026-10-13） | 暗黙の複製のコストを減らし、読むだけの引数に `ref` を書かずに済むようにし、副作用のない関数を署名で保証する | A17 → A18（全 Phase 承認・実装済み、PR48 は未マージ）。A19（`pure def`。承認済み）は A17・A18 から独立 |
| 11. 追加（2026-10-18） | AI と人間が少ない暗黙ルールで堅牢かつ高速に書けるようにする（引く: 知識を決定的に渡す／縛る: 性質を署名と検査で固定する／直す: 診断から機械的に直す） | ① G32・D13・C12・F14・G31 → ② G22 → G23・G24・G21 → ③ G26 → G27 → G28 → G30・G29 → ④ A19（既存）→ A20 → A21・E15、A22、A23 → ⑤ G25・G33〜G36・D14・B10・F15。詳細は [追加チケット（2026-10-18）](#追加チケット2026-10-18) |
| 12. 第4期（2026-11-01） | Task・Async を廃止し、Go の goroutine に相当する tzroutine と、チャンネル・`select`・同期・時間・取り消しを揃える | ① TZ01 → TZ02 → TZ03 → TZ04 → ② TZ05・TZ06 → TZ07、TZ11 → ③ TZ08 → ④ TZ12 → TZ13 → ⑤ TZ09・TZ10。詳細は [第4期](#第4期-tzroutinego-の-goroutine-に相当する並行処理) |
| 13. 追加（2026-11-02） | F# の Anonymous Type-tagged Unions（FS-1092）に相当する匿名共用体 `(A \| B)` を入れる | A24 → A25・A26。詳細は [追加チケット（2026-11-02。匿名共用体）](#追加チケット2026-11-02匿名共用体) |
| 14. 追加（2026-11-24） | 案 C（ハイブリッド）で NumPy 互換の数値計算基盤と最小の汎用言語拡張 2 点（借用演算子・汎用 `Index`）およびゼロコピー並列チャンクを整備する | ① NC01・NC02・NC03・NC04・NC15 → ② NC05・NC06 → NC07 → ③ NC08 → NC09・NC10 → ④ NC11・NC12（W13 後）・NC13・NC14。詳細は [追加チケット（2026-11-24。数値計算基盤と NumPy 互換機能：案 C）](#追加チケット2026-11-24数値計算基盤と-numpy-互換機能案-c) |
| 15. 追加（2026-11-25） | 自然な添字・範囲・演算子（D-66）: `Index` の借用の不具合を直し、窓を返す添字に `ref` を必須にし、edition 2028 で範囲の構文を一本化して、多次元の角括弧・演算子の拡張インスタンス・複合代入を入れる。委任による決定で、添字の評価順（A38）・フィールドの排他借用（A39）・参照の被演算子（A40）・`Complex` とスカラーの演算子（NC21）・std の複製の除去（PM10）を足した | ① A37 → A38 → NC16（NC03・NC04 を含む最初のリリースの前）、NC17 Phase 1 → ② NC17 Phase 2 → NC18、NC06 →（A40）→ NC19 → NC21、NC20 Phase 1（独立）・A39 → ③ NC20 Phase 2・3 → NC17 Phase 3。PM10（_perfs）は独立。詳細は [追加チケット（2026-11-25。自然な添字・範囲・演算子）](#追加チケット2026-11-25自然な添字範囲演算子) |
| 16. 追加（2026-11-26） | Tsuzuri だけで macOS のデスクトップアプリを書く（D-67。分岐は 2026-11-26 にすべて推奨の案で承認）: 調査で見つけた 2 つの不具合と文書の誤りを直し、Objective-C の型付きの連携、メインスレッド、framework のリンク、最低 OS 版、`.app`・署名・公証を足す | ① M21・M22・M08（承認不要）→ ② M20 Phase 1・M17・M06 Phase 1・M09 Phase 1（分岐 1 に依らない）、M17 → M15 → M16、M19 → ③ 分岐 1 の後に M01 → M02 → M03、M04・M05・M10・M23 → ④ M07（Phase 1 の生成器だけ）、M11・M12。M18 は分岐 3 で方針を改めないと決めたので着手しない（2026-12-09 に rejected）。M13・M14 は 2026-12-04 の方針（Apple の SDK を言語から切り離す）で、このリポジトリの範囲の外（2026-12-09 に rejected）。詳細は [追加チケット（2026-11-26。Tsuzuri だけで macOS のデスクトップアプリを書く）](#追加チケット2026-11-26tsuzuri-だけで-macos-のデスクトップアプリを書く) |
| 17. 追加（2026-11-28） | NC09〜NC11 の作業中に見つけた既存の不具合を直す | G46、F16（互いに独立）。詳細は [追加チケット（2026-11-28。NC09〜NC11 の作業中に見つけた既存の不具合）](#追加チケット2026-11-28nc09nc11-の作業中に見つけた既存の不具合) |
| 18. 追加（2026-11-29） | 高速かつ誤差のない小数数値基盤を整備する（D-69: 10進固定小数点プリミティブ・固定幅有理数プリミティブ・`d32`／`d64` BID 専用ファストパス） | D17（承認不要）・D15・D16（3 件とも互いに独立に着手可）。詳細は [追加チケット（2026-11-29。高速・厳密な小数数値基盤：D15〜D17）](#追加チケット2026-11-29高速厳密な小数数値基盤d15d17) |

## 依存関係図

```mermaid
graph LR
  G01 --> ALL[全チケットの作業環境]
  A01 --> A02 --> A03
  A02 --> A04
  A01 -.-> A05
  A01 -.-> A06 --> A07
  A11 --> A06
  A11 --> A07
  A11 --> C04
  A11 --> C06
  A02 --> A07
  E01 --> E02 --> B01
  A02 --> B01
  B01 --> B02
  B01 --> B04
  A02 --> B04
  E02 --> D01 --> A07
  B01 --> D01
  E02 --> D03
  E02 --> D04
  E02 --> A08 --> D02
  C03 --> D02
  E02 --> C01 --> C02
  E02 --> C04
  C03 --> C04 --> D05
  B01 --> C04
  A11 --> D02
  B01 --> D04
  C03 --> E05 --> F07
  F01 --> F02 --> F07
  B01 --> F07
  C04 --> F02
  C04 --> F05
  A06 --> C06
  A07 --> C06
  C02 --> C06
  B01 --> C07
  A06 --> C07
  D01 --> E07
  G02 --> G03
  E01 -.-> G03
  A03 -.-> G03
  G02 --> G07
  E02 --> E03 --> E04
  E03 -.-> G11
  E02 --> E06
  E01 --> G09
  F01 --> F06
  F01 --> B06
  A06 --> A10
```

第2期のチケットの主な依存です。第1期のチケットはすべて完了しています。点線は弱い依存です。

```mermaid
graph LR
  G02 --> G20 --> G12
  G07 --> G12
  G20 -.-> G13
  G11 --> G13
  G11 --> G17
  E03 --> G17
  A06 --> B07
  B07 --> E08
  E06 --> E08
  E05 --> E12
  E06 --> E12
  B07 -.-> E12
  E12 --> E11
  E12 --> E13
  G04 --> E14
  E05 --> E14
  A07 --> C09
  C06 --> C09
  D01 --> D07
  A09 --> A12 --> A13
  C03 --> C08
  A13 -.-> C08
  A06 --> A14
  G03 --> A15
  A01 --> A16
  D06 --> A16
  A16 --> C11
  F04 --> C11
  A07 --> D08
  D02 --> D09
  D03 --> D10
  D06 --> D11
  C02 --> C10
  B05 --> B08
  B07 --> B08
  E08 --> E09
  B08 --> E09
  E04 --> E10
  G11 --> E10
  F04 --> F08
  F05 --> F08
  F07 --> F09
  F01 --> F10
  B07 --> F10
  G10 --> G15
  G14 --> G15
  G08 --> G16
  G06 --> G18
  E04 --> G19
  G09 --> G19
  A15 --> A17
  A15 --> A18
  G19 --> A18
  A17 -.-> A18
  D11 --> A19
  A17 -.-> A19
```

## 運用ルール

- 着手時に状態を `doing`、完了時に `done` にする。判断待ちは `blocked` にして、チケットの「未決事項」に理由を書く。実装しないと決めたチケットは `rejected` にして `_completed/` へ移し、決定の日付と理由をチケットに書く。
- 機能を追加・変更・修正・削除するプルリクエスト（Phase ごとの PR や、チケットのない修正を含む）は、同じ PR で
  `_tsuzuri/language-reference/` の関連ページを最新にし、`node scripts/check-docs.mjs <変更したページ>` を通す（[GUIDE §8](GUIDE.md#8-ドキュメント更新規約)）。
- `done` にしたチケットは `git mv` で `_completed/` へ移動し、この一覧のリンクとチケット内の相対リンクを更新する。`_tsuzuri/language-reference/` に
  このチケットを指す「計画中」の注記やリンクが残っていれば、実装した振る舞いの説明に置き換える。
- 実装中に仕様・設計を変えた場合は、チケット本文と [GUIDE.md の設計決定台帳](GUIDE.md#9-設計決定台帳チケット横断) を同時に更新する。
- 1 チケットが大きすぎる場合（特に XL）は、チケット内の「段階」ごとに別のプルリクエストにする。

## レビュー状況（2026-09-23）

- **P0 と P1 の全チケット**（A01–A08、A11、B01–B04、C01–C05、D01–D04、E01、E02、E05、E07、F01、F02、G01–G06）は、
  作成後に実コードと突き合わせた独立レビューを受け、指摘（誤ったコード参照、健全性の穴、チケット間のインターフェース不一致、
  実行できない検証手順など）を反映済み。
- **P2／P3 のチケット**は設計の方向性と第 1 段階を示すもので、独立レビューは未実施。着手前に、その時点のコードに対して
  レビュー（GUIDE §0 の手順 2）を必ず行う。
- 人間による承認（2026-09-23）: D-20（比較演算は非消費。A11）と D-11（浮動小数点は最短往復表現で表示し、
  コンソール出力も揃える。D01）を承認済み。P2／P3 は着手前に再レビューする運用で合意済み。
- **第2期のチケット**（A12–A16、B07–B08、C08–C11、D07–D11、E08–E14、F08–F13、G12–G20、2026-09-29 起票）は、コミット `9012e92` 時点のコードと文書を調べて書いた計画です。
  独立レビューと人間の承認は未実施です。着手前に GUIDE §0 の手順 2 のレビューを行い、[D-30](GUIDE.md#d-30-第2期計画の仮割り当て未承認) の仮割り当てを確定してから実装します。
- レビューで確定した横断的な決定は GUIDE の台帳に追加済み: D-20（比較は非消費、A11）、D-21（`unreachable`）、
  D-22（関数の由来情報 `FunctionOrigin`）、D-03（型名の正規マングリング）、D-07（参照元に応じた名前解決、組み込みと std の関係）、
  D-10（網羅性検査後の方針）。

## 第2期チケットの詳細化（2026-09-29）

第2期の 38 件と G10 を、HEAD `f8dc655` のコードと突き合わせて、小さいモデルでも設計判断なしに実装できる粒度まで詳細化しました
（性能チケット `_perfs/` の 27 件も同様）。各チケットには次があります。

- 着手条件と停止条件（即興で回避せず止めて報告する条件）、grep で確認したコード参照、段ごとの変更表。
- 手順ごとの確認コマンドと期待結果、名前付きの Rust テストと E2E の suite、独立した参照による期待値。
- 「未決事項」を置き換えた「決定事項」。各項目は「既定案（実装者はこの案に従う）」か「要承認（承認前は該当 Phase に着手しない）」。

共通の手順は [GUIDE](GUIDE.md) の §0・§3.1・§11.1・§12・§13・§14 に追加しました。仮に決めた名前（CLI・環境変数・std・構文）は
[D-30](GUIDE.md#d-30-第2期計画の仮割り当て未承認) の台帳にあります。承認が必要な決定は次のとおりです（承認なしの Phase 1 から
着手できるチケットは F12・G10・G12・G16・G20・D10 など、表にないものと「Phase 2 以降」の行のもの）。

| チケット | 要承認の決定 |
| --- | --- |
| [A12](_completed/A12-multiple-regions.md) | D10（region の上限を 64 へ下げる）、D13（Phase 2）。承認済みで実装済み（2026-10-03。D10 は 128 を正式な上限にする見直し案を採用） |
| [A13](_completed/A13-exclusive-borrow-fields.md) | D1（D-28「排他参照 field は禁止」の変更。チケット全体）、D5。承認済みで実装済み（2026-10-06。Phase 2 も実装。D-38） |
| [A14](_completed/A14-dynamic-dispatch.md) | D1（`dyn`・`Dyn.of`・`E1028`）。承認済みで実装済み（2026-10-06。Phase 2 も実装。D-39） |
| [A15](_completed/A15-copy-cost-visibility.md) | D3（`--warn implicit-copy` と `W1006`）。承認済みで実装済み（2026-10-03） |
| [A16](_completed/A16-fixed-arrays.md) | D1（`[T; N]` の再導入）、D10（Phase 2）。承認済みで実装済み（2026-10-06。D-39） |
| [B07](_completed/B07-user-drop.md) | D1（`Drop`）、D2（`drop` の引数を `ref mut`）、D4（Drop 型からの move の禁止）、Phase 2（`use`・`use!`、`Owned` の早期解放と関数値）。すべて承認済みで実装済み（2026-10-02） |
| [B08](_completed/B08-async.md) | D1（`Async`）、D10（Phase 2）、Phase 3 と旧計画の再検討。すべて承認済みで実装済み（2026-10-09、D-42） |
| [C08](_completed/C08-mutable-slices.md) | D1（D-13 の変更。チケット全体）、D11（Phase 2）。承認済みで実装済み（2026-10-06。D-39） |
| C09 | Phase 2 以降だけ（C09 D11） |
| [C10](_completed/C10-shared-ownership.md) | D13（参照カウントの導入）、D14（`Rc`／`Arc`）。承認済みで実装済み（2026-10-07。Phase 1 も実装。D-40） |
| [C11](_completed/C11-multidimensional-arrays.md) | D9（Phase 2 の GPU との連携）。承認済みで実装済み（2026-10-10。Phase 1・2、D-44。行列積の GPU kernel は作らず、`Matrix.as_array`／`of_array` と `Gpu` の組み合わせだけ） |
| [D07](_completed/D07-string-interpolation.md) | D1（`$"..."`・`u8$"..."`）、D9（`numeric.ll` の増分） |
| [D08](_completed/D08-json-serialization.md) | D1（`Json`・`Encode`／`Decode`）。承認済みで実装済み（2026-10-07。Phase 2 も実装。D-40） |
| [D09](_completed/D09-regex-unicode.md) | D1（`Regex`・`Unicode` の予約）、D11（Phase 2）。承認済みで実装済み（2026-10-07。D-40） |
| [D11](_completed/D11-const-evaluation.md) | D10（Phase 2 の static データ）。承認済みで実装済み（2026-10-11。D-45。平たいデータの定数だけを静的データにし、D-28 の「static lifetime を導入しない」を改めた） |
| [E08](_completed/E08-os-api.md) | D1（7 つの std 名）、D9（`IO<i32>` の終了コード）、D10（`--wasm-host wasi`）、D12（段 B の `File.Handle` と B07 D5） |
| [E09](_completed/E09-network.md) | D1（`Net`）、D11（wasm32 の opt-in `--wasm-feature net`）、全フェーズ。すべて承認済みで実装済み（2026-10-10） |
| [E10](_completed/E10-package-registry.md) | D1（`tsuzuri fetch` と `git`、`E2007`、D-29 の E04 記録の更新）、D10（Phase 2）。承認済みで実装済み（2026-10-07。D-40） |
| [E11](_completed/E11-c-bindgen.md) | D1（`bindgen` と `W2002`）。承認済みで実装済み（2026-10-07。Phase 2 も実装。D-40） |
| [E12](_completed/E12-ffi-extensions.md) | D1（`extern "symbol" def`）、D3（`extern type` の意味）、D6（`--link`・`-l`・`-L`）、D8（コールバックを Phase 1 に含める）。すべて承認済みで実装済み |
| [E14](_completed/E14-trap-boundary.md) | D6・D7（`--trap-mode return`、確保 listと worker）、D9（signal handler）。すべて実装済み（2026-10-02 の包括承認） |
| G13・G14 | Phase 2 以降だけ（F11 の Phase 2 は承認済みで実装済み）。[G13](_completed/G13-repl.md) の D12（Phase 2）と D13（Phase 3）は承認済み（2026-10-08、D-41）。D12 は実装済み、D13 は再検討して JIT を採用しない |
| [E13](_completed/E13-host-bindings.md) | D11（Phase 2）。承認済みで実装済み（2026-10-07。D-40） |
| [F08](_completed/F08-wide-simd-multiversioning.md) | D7（Phase 2 の 256-bit 型）、D8（Phase 3 の `@cpu` 構文）、D9（AVX-512・SVE）。承認済みで実装済み（2026-10-06。D-39） |
| [F13](_completed/F13-custom-allocators.md) | D9（Phase 2・Phase 3）。承認済みで実装済み（2026-10-06。D-39） |
| [F09](_completed/F09-gpu-float-runtime.md) | D1（relaxed f32 の契約と名前）、D9・D10（Phase 2・3）。承認済みで実装済み（2026-10-10、統合時に D-44。D10 は SPIR-V を独自の emitter で作り、strict の `f32` に適合プローブを足した） |
| [F10](_completed/F10-concurrency-primitives.md) | D1（`Atomic`・`Mutex`・`Sync`・`AtomicValue`・`Task.scope`）、D10（Phase 2 の `Channel`）。すべて承認済みで実装済み（2026-10-10、統合時に D-44） |
| [G15](_completed/G15-platform-targets.md) | D8（CI の `targets.yml`）と Phase 2 の全体。承認済みで実装済み（2026-10-11。D-45。native の triple は 6 個から 22 個へ、実行器 `TSUZURI_RUNNER` を足した） |
| [G17](_completed/G17-incremental-compilation.md) | D5（`check`・`test`・`doc` の既定の cache）、D10・D11（Phase 2・3）。承認済み（2026-10-08、D-41）。D5・D11 は実装済み、D10 は実測で見送り |
| [G18](_completed/G18-bench-coverage.md) | D1（予約語 `bench`）。承認済みで実装済み（2026-10-08、D-41。Phase 2・3 も実装） |
| [G19](_completed/G19-editions-compatibility.md) | D1（manifest の `edition`）、D4（`@deprecated` と `W1005`）、D9（Phase 2）。すべて承認済みで実装済み（2026-10-11。D-45） |

詳細化の過程で見つけた、チケット外の食い違い: G10 の記録と `README.md`・`_features/README.md`・`docs/architecture.md`・`_docs/tools/build-and-cache.md` は
Windows 専用の CI があるように書いているが、`.github/workflows/windows.yml` は `16d4fa9` で削除されている（G10 の手順で復元する。2026-10-13 に復元した）。

## 追加チケット（2026-10-07）

言語リファレンス（当時の `_tsuzuri/language-reference/`。現在は [Tsuzuri-Reference](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/index.md)）を HEAD `5b896b7` の実装と突き合わせて書いた際に、
次の 2 件を起票しました。どちらも第2期の詳細化と同じ粒度（着手条件と停止条件、grep で確認したコード参照、段ごとの変更表、
名前付きのテスト、決定事項）で書いています。

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [D12](_completed/D12-intrinsic-declaration-duplicates.md) | 不具合 | 数値の表示や文字列化と一緒に `i32` の `Int.min`・`Int.max`、`i32`／`i32u` の `Int.leading_zeros` を使うと、生成コードと `numeric.ll` が同じ intrinsic を宣言し、clang が `invalid redefinition of function` で失敗する。native と WASM の両方で起きる。**実装済み（2026-10-12）**: 連結後の IR の `declare` をシンボル名ごとに最初の 1 つだけ残し、テストの一意性検査もシンボル名で行う | 不要 |
| [B09](_completed/B09-local-let-rec.md) | 機能 | 関数本体・ブロック・コンピュテーション式の中で `let rec go = \n -> ...` と書けるようにする。現在、再帰はモジュールの `def rec`（署名と実装を分ける形の `let rec`・`fn rec` を含む）でしか書けない。**実装済み（2026-10-12。Phase 1 と、承認済みの Phase 2 の両方）**: `let rec`（`and` で相互再帰）は自分・グループ・前や外側の `let rec` 関数を直接呼び、捕捉は値か共有借用で渡し、末尾呼び出しは `-O0` でもループになる | Phase 1 は不要。Phase 2（相互再帰、解放処理を持つ値の捕捉、ほかの `let rec` 関数の参照）の D9 は、人間の依頼（2026-10-12。最善の案を選ぶ包括許可）で承認済み |

## 追加チケット（2026-10-13）

「GC・`new`/`delete` ではない、より良いメモリ管理の戦略」の検討（所有権は据え置き、エイリアスの表し方を引数規約に替える案）から A17・A18 を、続く「純粋関数の構文 `def pure` を前提にすると方針は変わるか」の検討と人間の指示（`pure` は引数を共有借用で受け取り、`ref` を省略でき、構文は `pure def`。続けて、`own` でも純粋性が保たれることが保証されるなら `own` も許容する）から A19 を、起票しました。
A17・A18 は HEAD `2282fd96`、A19 は HEAD `cef6c67f` の実装と突き合わせて、着手条件と停止条件、コード参照、段ごとの変更表、名前付きのテスト、決定事項を、第2期の詳細化と同じ粒度で書いています。
検討で測った数（`ref` の使用、暗黙の複製の位置、時間）は各チケットの「現状と計測」にあります。

- 棚卸しの道具 `tests/copy_inventory.rs`（`cargo test --locked --test copy_inventory -- --ignored --nocapture`）と、A17 の回帰用の fixture `tests/fixtures/last_use/Main.tz`・suite `last_use`（`tests/features.mjs`。102 件。HEAD で通る）を、起票と同時に足しました。どちらもコンパイラの動作を変えません。
- 順序: A17（意味を変えない。Phase 1・2 は 2026-10-15 に完了）→ A18（意味を変える。要承認）。A17 は PM07 の Phase 2（[PM07](../_perfs/_completed/PM07-copy-elision.md)）を置き換えます。
  A19（`pure def`）は A17・A18 から独立していて、着手の順を問いません（A17 を先に入れると、`pure def` の中のローカル可変のループと `own` の蓄積引数が実用の速さになります）。A18 とは、`pure def` の引数を A19 の規則で補完し、A18 の補完の対象にしないこと（A18 の D11、A19 の D13）と、`own` の前置きの構文を共有すること（A19 が `pure def` の引数だけで先に導入し、A18 が受理する位置を広げる。A19 の D16、A18 の D2・D11）で整合させました。

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [A17](_completed/A17-last-use-move.md) | 性能・機能 | 値をもう読まない位置では、Copy の配列・リストを複製せず移動する。`for` が 1 つあるだけで関数の全局所が複製になる規則、分岐の両腕で最後に読む形、`match` の Copy の束縛（`Result.Ok bytes` が配列全体を複製する）を、型付き IR の逆向きの生存解析で直す。100 万要素の `[i64]` を `for` で `xs = Array.update_at .. xs` する 2 万回が 4.0 秒（1 回 0.2 ms の全複製）、移動を許した試作では 0.02 秒。意味・構文・診断コードは変えず、`W1006` の位置は実際に複製する位置に保つ。Phase 1・2 を実装・検証済み | 不要（言語の意味・構文・診断コードを変えない） |
| [A18](_completed/A18-parameter-conventions.md) | 機能 | edition 2027 の読み取り既定、`own`、checked migration、ジェネリック／関数の引数規約、`mut T` と射影代入。`LATEST` と std は 2027、版なし manifest は 2026 を維持する | D1〜D4 と全 Phase を 2026-10-23 に利用者が承認。2026-10-24 に Phase 1〜4 完了・アーカイブ済み。最終実装 head は Rust 1772 件・features 19740 件・CI 14 項目 green、Copilot の未解決指摘なし。文書移動後の結果は [PR48](https://github.com/tatsuya-midorikawa/tsuzuri-lang/pull/48) で確認する。未マージ |
| [A19](_completed/A19-pure-functions.md) | 機能 | `pure def` と `pure (T -> U)` の契約を有界な到達可能性解析で検証する。引数は共有借用か平たいデータの `own`。generic、純粋 callback、呼び出し段階、class／instance、`@cpu`、遅延 `IO` の構築、閉じた明示 `Task`／`Parallel`、Char・PCG の明示契約に対応する。不明な効果・外部状態・`ref mut`・利用者の `Drop` は `E1029`。通常の `def` の `own` は A18 の契約を維持する。`api-diff --effective` は解決後の契約を比較し、既定の構文比較は変えない。最適化は別途 `memory(none)` を証明できた同一基本ブロックの整数呼び出しの再利用だけで、最初の呼び出しを残す。自動 offload、所有結果の共有、グローバル memo cache は導入しない。速度向上は未計測 | 2026-10-23 の依頼で全 Phase を承認済み。旧 Phase 1 の制約との差は README とチケットに記録 |

## 追加チケット（2026-10-18）

「AI と人間が、少ない暗黙ルールで堅牢かつ高パフォーマンスなプログラムを書ける」という目標に対して、現在の実装と仕様に何が不足し、何が妨げになっているかを洗い出し（HEAD `a2313d19`。4 つの観点の調査を、実際に実行して確かめた）、人間の指示（「すべての改善案の設計を詰める。複数 Phase のものは全 Phase を設計する。判断が要るものは最善の案を採用してよい。あとから小さいモデルが実装しても大きいモデルと遜色ない内容にする」）から、27 件を起票しました。**コンパイラ本体・テスト・言語リファレンスは変えていません**（チケットと台帳だけ）。

- 骨子は 3 つの動詞です。**引く**（コンパイラが持つ事実を、決定的に KB・ガイド・MCP で渡し、AI がコードベースを探索し直さずに済むようにする）、**縛る**（性質を署名と検査で固定する）、**直す**（診断から機械的に直せるようにする）。加えて、edition 2027 の正準形（A22）、性能の構造的な保証（C12・D13・D14・F14・F15）、仕様の単一情報源（G33〜G36）、失敗の可観測性（B10）。
- 共通の決定は GUIDE の [D-50〜D-58](GUIDE.md#d-50-第3期計画ai堅牢性性能27-チケットの起票) です。**小さいモデルは [GUIDE-LITE.md](GUIDE-LITE.md) と担当のチケットだけを読めば着手できます**（GUIDE のほかの節は、チケットが指定したときだけ読む）。
- 各チケットは、着手条件・停止条件・実装者向け早見・段ごとの変更表・名前付きのテスト・決定事項と、検証に使った付録（`<ID>-appendix*.md`。試作で確かめた全文のコード・fixture・期待値）を持ちます。多くは作業ツリーの複製で試作して設計を実測しました（G22 は既存の 1,490 件のテストが通り、D13 は 18 件、A21 は z3 との差分 3,312 件が一致、G29 は公式の MCP の schema で検証）。
- **全 Phase を設計しました。着手する Phase は人間が指示します（指示がなければ Phase 1 だけ）。** Phase は順に積めて、それぞれ独立に実装・検証・マージできます。
- 承認: 人間の包括許可（2026-10-18）で、各チケットの決定事項はすべて承認済みです。**A18 の D1〜D4 は含みません**（A18 は独立に判断します。A22 は A18 に依存せず、edition `2027` の足場だけを共有し、先に実装した方が足します）。
- 守った方針: 「採用しない改善」（GC・例外・`unsafe`・境界検査の無効化・暗黙の fast-math）は変えない。新しい予約語・crate・`unsafe`・既定の WASM の import を足さない。共有 CI に速度の合否の閾値を置かない。native と WASM の `-O0`／`-O3` を保つ。

実装の推奨順（依存を満たす範囲で並行してよい）: ① G32・D13・C12・F14・G31（基準値）→ ② G22 → G23・G24・G21 → ③ G26 → G27 → G28 → G30・G29 → ④ A19（既存）→ A20 → A21・E15、A22、A23 → ⑤ G25・G33〜G36・D14・B10・F15。

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [G32](_completed/G32-repo-kb-and-ticket-brief.md) | ツール（P0） | **Phase 1〜3 実装済み**。`scripts/repo-kb.mjs`: チケット・GUIDE の決定・診断コード（G23 の kind と `DiagnosticKind::<名前>` の発行箇所を含む）・名前を決定的に索引し、`brief <ID>` が実装に要る文脈（要点・停止条件・仕様・指定 Phase の手順・テスト・受け入れ条件・依存先のインターフェース・GUIDE-LITE）を 24,000 字以内で出す。GUIDE-LITE と台帳の食い違いも検査する。小さいモデルが GUIDE（約 15.5 万字）とチケット全体を読まずに着手できる。**第3期で最初に入れる** | 承認済み・実装済み（Phase 1〜3） |
| [G22](_completed/G22-diagnostic-v2.md) | 診断（P0・基盤） | 診断に関連位置（移動元・借用元・期待の原因など）・`help`・`fixes`・`expected`／`found`・`candidates`・`scope` を足す。JSON はキーを足すだけで、追加の情報を持たない診断は 1 byte も変わらない。`Diagnostic` を 8 bytes の `Box` にして stack の余裕を保つ（フィールドを直に足すと GUIDE §3.1 の stack の回帰テストが溢れることを実測）。所有権の 7 か所と型の不一致に付け、LSP の `relatedInformation`・`quickfix` に接続する | 承認済み・実装済み（Phase 1〜4） |
| [G21](_completed/G21-ai-guide-pack.md) | 知識 | `tsuzuri guide`（L0 6,000 字・L1 20,000 字・std のページと 1 行索引。英語。コンパイラの表と実行を通った例から生成。`--json` あり）と、`tsuzuri new` が書く `AGENTS.md`・`llms.txt`。落とし穴の表は G23 のヒント DB と共有する | 承認済み・実装済み（Phase 1〜4。edition ブロックで 2026／2027 を書き分け） |
| [G23](_completed/G23-diagnostic-kinds-explain-hints.md) | 診断 | 粗い 47 コードを原因ごとの kind（653）に分け（enum とマクロの登録簿。`Diagnostic::of`）、`tsuzuri explain`（47 コードと厳選した 84 kind のページ、`--catalog --json`）と、`pair.0`・`Display.to_string` のように AI が繰り返す誤りに「どう書くか」を返すヒント DB を足す。発行 1,077 か所を `#[deprecated]` とモジュールごとの `deny` で段階的に移行する | 承認済み・実装済み（Phase 1〜4。kind 693・コードのページ 49） |
| [G24](_completed/G24-tsuzuri-fix.md) | 診断 | `tsuzuri fix [PATH]`: `fixes` の `certain` を既定で適用し（`--applicability likely` なら `likely` も）、適用後に再検査して新しい誤りが出れば何も書かない（`E2008`）。`--dry-run` は差分だけで、`maybe` は `--dry-run` のときだけ。`--edition 2027` で edition を移行する（A22 が使う）。編集の適用は LSP の quickfix と共有する（`apply_edits`） | 承認済み・実装済み（Phase 1〜4。`--edition` は A18 の移行に統合） |
| [G25](_completed/G25-typed-holes-and-find.md) | 診断・検索 | 型つき穴 `?`（`E1030`: 期待する型と、スコープの束縛・その型を作れる候補を出す）、`tsuzuri find 'ref [i64] -> i64'`（型でのシグネチャ検索。`kb find` と同じ実装）、未解決名の候補（`unknown value 'length'` に近い名前） | done（全 Phase） |
| [G26](_completed/G26-facts-model.md) | 知識（事実） | コンパイラが内部に持つ事実（シンボル・呼び出し・効果・複製・確保・トラップ・所有権の出来事・再帰・ループ・特殊化・型のレイアウト）を `tz-facts/1` の JSON Lines として定義し、`check` の解析だけから決定的に書き出す exporter。Phase 1〜6 は独立に出荷でき、A20 が揃うまで `effects_complete`・`alloc_complete` は `false` | 承認済み |
| [G27](_completed/G27-build-time-kb.md) | 知識（KB） | `check`・`build`・`run`・`test` が `target/tz/kb/`（`tz-kb/1`。シンボル・グラフ・facts・brief カード・図）を既定で書く。入力の SHA-256 で増分と鮮度（`E2009`）を判定し、`--no-kb`・`TSUZURI_KB=0` で止められる。brief カードは L0 2,400 字・L1 1,600 字・L2 700 字。`tsuzuri new` の `.gitignore` に `target/` を足す | 承認済み |
| [G28](_completed/G28-kb-query-and-impact.md) | 知識（照会） | `tsuzuri kb`（`show`・`brief`・`callers`・`callees`・`uses`・`search`・`tests-for`・`find`。1 項目 1〜3 行で、`--budget` で字数を抑える）と `kb impact`（2 つの KB・git の版の差を、署名・所有権の渡し方・効果・テストで分類し、回すべきテストを出す） | 承認済み |
| [G29](_completed/G29-mcp-server.md) | 知識（接続口） | `tsuzuri mcp`: stdio の MCP サーバー（プロトコルは 2025-06-18 だけ）。読み取り専用で型つきの 11 ツール（`tz_check`・`tz_guide`・`tz_explain`・`tz_symbol`・`tz_brief`・`tz_search`・`tz_callers`・`tz_find`・`tz_impact`・`tz_fix_plan`・`tz_diagram`）。ファイルは書き換えず、`tz_fix_plan` は計画だけを返す | 承認済み |
| [G30](_completed/G30-diagrams.md) | 知識（図） | `tsuzuri kb diagram KIND`: モジュールの依存・型・呼び出し・所有権・並行・メモリのレイアウト・状態遷移を、facts から決定的に Mermaid（と DOT）で出す（`views/*.mmd` も KB に置く）。ノード数の上限（`--max-nodes`）と、文書の Mermaid を検査する harness | 承認済み |
| [G31](_completed/G31-ai-cost-metrics.md) | 計測 | **Phase 1〜3 実装済み**。`node benchmarks/ai/run.mjs` が LLM・ネットワークなしで字数・往復数・推定トークンを決定的に数える（6 型 37 件）。grep・chunk・window・docs・診断 v1、外部実測の取り込み、静的サイズ上限と能力別アダプターを実装し、[基準値 104 行](../docs/ai-cost.md)を公開済み。G21・G27・G28・G29 本体は未実装で、ガイド・KB・MCP の実測行はない。診断 v2・`fix` もコンパイラの能力がなければ理由つきで省略し、改善値を捏造しない | 承認済み・実装済み（Phase 1〜3） |
| [A20](_completed/A20-effect-summary-and-checked-attributes.md) | 検査付き属性 | `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` を署名の約束として検査する（`E1031`）。関数ごとの効果の要約（14 個の効果の閉じた語彙。呼び出しグラフ上の不動点）を `src/effects.rs` に作る。属性は IR を変えない表明。A19 が未実装なら、本チケットが `pure def` の基盤を先に作る（経路 B） | done（全 Phase） |
| [A21](_completed/A21-contracts-requires-ensures.md) | 契約 | `@requires`・`@ensures` を `def` の本体の先頭に書き、`--contracts off`／`check`／`test`／`prove` で、実行時検査（`run`・`test` の既定）・性質テスト（`Arbitrary`・`Gen.for_all_where`）・静的検証（外部ソルバー。`E1034`）につなぐ。契約を最適化の前提に使うモード（assume）は作らない | done（全 Phase） |
| [A22](_completed/A22-edition-2027-canonical-forms.md) | edition | 同じ意味の複数の書き方を edition `2027` の正準形に絞る: `for` の範囲は `..<`・`..=`、数値の接尾辞は型名、借用は `ref`／`ref mut`／`deref`、旧ラムダ `x -> e` は廃止。正準形は全 edition が受理し、2026 では `W1007`（既定は無効）、2027 では `E0004` で拒否する。`tsuzuri fix --edition 2027` が移行する。`..` の意味は edition で変えず、`LATEST` は `2026` のまま | done（全 Phase） |
| [A23](_completed/A23-integer-overflow-intent.md) | 数値 | `Int.wrapping_add`・`wrapping_sub`・`wrapping_mul`・`wrapping_neg`（折り返しの意図を明示）と、範囲の証明で溢れないと示せない整数演算を計装する `--overflow-report`（報告して、折り返した値で続ける。意味は変えない）。`tsuzuri test` は既定で報告し、折り返したテストを失敗にする（`--allow-overflow` で警告にとどめる） | done（全 Phase） |
| [B10](_completed/B10-trap-backtrace-and-domains.md) | 失敗の可観測性 | `E2005` にトラップのバックトレース（`at Main.level2 (./Main.tz:5:15)`。`llvm-symbolizer` で解決）と、配布した実行ファイルのクラッシュレポート（`TSUZURI_TRAP_REPORT`）を足す（Phase 1）。純粋関数の失敗を値として受ける `Domain`（E14 の追跡確保と `sigsetjmp` で、計算 1 件の失敗をプロセスを失わずに閉じ込める。Phase 2。`E1038`） | done（全 Phase） |
| [C12](_completed/C12-ordered-map-set-chunked.md) | 性能 | **Phase 1・2 完了**。`std/Map.tz`・`std/Set.tz` をチャンク化したソート配列へ置き換え、回帰検査・実 LLDB での表示検査・比較計測を実施した。Rust のコンパイラと既存の公開 API は維持した。更新の計算量と高負荷時の測定結果は完了チケットの仕様・計測表を参照し、厳密な O(log n) やすべての負荷での高速化は保証しない | 承認済み |
| [D13](_completed/D13-interpolation-hole-temporaries.md) | 不具合（修正済み） | 補間の穴を型付けした場所・参照・一時値に分類し、`$"len = {s.length}"`・文字列の添字・呼び出し結果の射影を受理する。明示の不正な借用と所有権の拒否規則は維持し、既存コーパス 114 件の IR は byte 一致 | done（2026-10-23） |
| [D14](_completed/D14-text-class.md) | 標準ライブラリ | 型クラス `Text`（21 メソッド）を `String`／`Utf8String` の instance にして、同名の 20 関数を 1 つの名前で書けるようにする。ジェネリックな関数が両方の型を受けられ、単相化で直接呼び出しになる（ゼロコスト）。opt-in の `RegexText` も足す。既存の `String.*`・`Utf8String.*` は非推奨にしない | done（全 Phase） |
| [E15](_completed/E15-trust-boundary-and-capabilities.md) | 信頼 | `extern` の信頼を人が表明する `@trusted`（`E1037`・`W1010`・`--warn untrusted-extern`）、依存パッケージの権限を `Tsuzuri.toml` の `[capabilities]` で制限して検査する（`E1036`。語彙は `stdio`・`fs`・`env`・`time`・`random`・`process`・`net`・`gpu`・`ffi`）、`tsuzuri audit`。宣言がなければ何も変わらない（opt-in） | done（全 Phase） |
| [F14](_completed/F14-structural-performance-assertions.md) | 性能の保証 | 確保数をテストで確かめる `Alloc`（`snapshot`・`since`・`measure`）、`tsuzuri test` の自動の counting heap、`tsuzuri bench --allocs`、std の確保の契約 42 件。時間でなく構造（確保しない・償却で対数）を表明し、共有 CI に速度の閾値を置かない。**Phase 1・2・3 完了** | 承認済み |
| [F15](_completed/F15-sequential-equivalent-data-parallel.md) | 性能・安全 | 逐次と同じ結果を保証するデータ並列: 型クラス `Monoid` による還元（浮動小数点の instance は `E1039`）、逐次との等価のテスト、並列化できる箇所を**提案するだけ**の `--report parallel`。黙った自動並列化は採らない | done |
| [G33](_completed/G33-spec-rule-ids-conformance.md) | 仕様 | 仕様の規則に ID（`OWN-012` の形、15 領域）を付け、規則・文書のマーカー・適合性テストの対応を `scripts/check-spec.mjs` で検査する。適合性スイートは規則ごとのプログラムと期待（`spec/`・`tests/conformance/`）。OWN から始め、全 228 規則を Phase で足す | done（全 Phase） |
| [G34](_completed/G34-doc-tests.md) | 仕様・文書 | `///` の中の `tsuzuri` のフェンスを実行する `tsuzuri test --doc`（記法の誤りは `E2011`）と、例が 1 つもない std の公開関数への例の追加（Phase 3） | done |
| [G35](_completed/G35-generated-docs-single-source.md) | 文書 | 手書きと生成物の二重管理をなくす: 診断コード表・std 索引・計算量の表（`@complexity`・`@since`・`@see`）を生成物にし、`docs/benchmarks.md`（952 KB のうち 52% が HTML の 2 ブロック）を JSON 化して diff・レビューできる形にし、README の旗・サブコマンドの表を検査する。`_specs/`（初期設計）は `_specs/_archive/` へ移す | done |
| [G36](_completed/G36-language-differential-fuzz.md) | テスト | `tests/progfuzz.mjs`: 乱数から型つきのプログラムを作り、コンパイル時評価・native と wasm32 の `-O0`／`-O3` の結果を、JS の BigInt の評価器と突き合わせる差分ファズ。所有権つきの値の解放の漏れ（`owned`）も見る。壊した評価器（変異）を検出できることを自己テストで確かめる | done（全 Phase） |

```mermaid
graph LR
  G22 --> G23
  G22 --> G24
  G22 --> G25
  G22 -.-> G26
  G26 --> G27 --> G28
  G26 --> G30
  G27 --> G30
  G25 -.-> G28
  G23 -.-> G21
  G21 -.-> G29
  G23 -.-> G29
  G28 -.-> G29
  G27 -.-> G31
  G23 -.-> G35
  G22 -.-> A22
  G24 -.-> A22
  A19 -.-> A20
  A19 --> A21
  A20 -.-> A21
  A20 -.-> E15
  A20 -.-> G26
  A19 -.-> B10
  E14 --> B10
  A19 -.-> F15
  G26 -.-> F15
  F13 --> F14
  G18 --> F14
  F14 -.-> G36
  D11 --> G36
```

チケットの外で見つけた不具合・食い違い（起票時点。いずれもこの起票では直していません）:

- 補間の穴に `ref` の値を書くと `E1005`（`Display<ref i32>`）になる（`let n = 5; let r = ref n; $"{r}"`。D13 が報告。D13 の範囲外）。
- `src/parser.rs` の `index_or_slice` が `stop_at_slice_dotdot` を立てるため、添字の中に `for` の範囲を書けない（G36 の `KB1`）。
- `_tsuzuri/language-reference/built-in-types-and-modules/gpu.md` の Mermaid のノード ID `call` が予約語で、Mermaid 12.1.0 で parse できない（文書の 76 個のうち 1 個。G30）。
- `_completed/` の G13・G16・G17・G18 は、チケット自身の状態の欄が `todo` のまま（この README の一覧は `done`。G32 の検査が報告する）。
- `tsuzuri new` の `.gitignore` は `.tsuzuri/` だけで `target/` がない（G27 が足す）。

## 第4期: tzroutine（Go の goroutine に相当する並行処理）

2026-11-01、利用者の依頼「Task / Async を廃止し、Go 言語の goroutine のような非同期の仕組みを実装する。名称は `tzroutine` とし、goroutine に関連する機能（channel や sync など）を全て追加する」を、13 件のチケット（TZ01〜TZ13）にまとめました。起票時の HEAD は `9a76d8ac`、設計の決定は [GUIDE の D-61](GUIDE.md#d-61-第4期-taskasync-の廃止と-tzroutinego-の-goroutine-に相当する並行処理の導入tz01tz13) です。

### なぜ置き換えるか

- `Task` は OS スレッドのプール（`src/runtime/task.c`、追加ワーカーは `min(CPU 数, 32) - 1`）の上の同期フォーク・ジョインで、`Channel` の待ちは OS スレッドを止める。待つタスクの数がスレッド数を超えると完了せず（当時の channel.md の「待ちの規則」。tzroutine の後の規則は [channel.md の「待ちとデッドロック」](https://github.com/tatsuya-midorikawa/tsuzuri-lang/blob/0244fa5d546e66dbf7830d0a4b7872fe368e7825/_tsuzuri/language-reference/built-in-types-and-modules/channel.md#待ちとデッドロック)）、生産者・変換・消費のパイプラインの段数をスレッド数に合わせて設計する必要がある。
- `Async` は 1 スレッドの協調的な中断で、継続のクロージャを中断のたびに作る（非末尾の `let!` の入れ子は O(n²)）。`Task` と型も実行器も別で、CPU 並列と I/O の待ちを 1 つのプログラムで混ぜにくい。
- tzroutine は、tzroutine ごとに専用のスタックを持ち、少数の OS スレッドで多数（10 万単位）を走らせる M:N の実行。待つのは tzroutine だけで OS スレッドは止まらないので、待つ数とスレッド数の関係が消え、I/O の待ちも同じ書き方になる。

### 利用者が決めた 4 点（D-61）

| 論点 | 決定 |
| --- | --- |
| `main`・`export` の呼び出し・`test` が終わるとき、まだ動いている tzroutine | **すべての終了を待つ**（Go と違う）。`Drop` と確保の追跡を守る。全員が待ちに入ればデッドロックの判定でトラップ |
| WebAssembly | **`--wasm-feature jspi` を必須**にする。既定の WASM で tzroutine を生成するプログラムは `E2000` |
| チャンネル | **Go と同じ双方向型**の `Channel<T>` を入れる（TZ03） |
| 名前（追加の指示） | モジュールは **`Routine` と `Channel`**（起票時の案は `TzRoutine`・`TzChannel`）。生成の構文 `tzroutine { }` と概念の名前「tzroutine」はそのまま |
| 旧 `Channel`（追加の指示） | 削除せず **`DataChannel` に改名して維持**する。API と意味は変えない（TZ03 で改名、TZ12 で待ちを tzroutine のランタイムへ移す） |
| Task・Async の廃止 | **即削除**（非推奨の期間なし）。書かれていれば `E1040` で移行先を示す |

### Go の機能との対応

| Go | Tsuzuri | チケット |
| --- | --- | --- |
| `go f(x)` | `tzroutine { f x }`（文脈キーワード。型は `unit`。捕捉はムーブ） | TZ02 |
| `runtime.Gosched`・`NumGoroutine`・`GOMAXPROCS`・`NumCPU` | `Routine.yield`・`count`・`max_procs`・`cpu_count`（`TSUZURI_MAXPROCS`） | TZ02 |
| `chan T`・`make(chan T, n)` | `Channel<T>`・`Channel.make n`（0 はバッファなし） | TZ03 |
| `ch <- v`・`v, ok := <-ch`・`close`・`len`・`cap` | `Channel.send ch v`・`Channel.recv ch`（`Maybe`）・`close`・`length`・`capacity` | TZ03 |
| `for v := range ch` | `for v in ch do` | TZ03 |
| `chan<- T`・`<-chan T` | `Channel.SendOnly<T>`・`Channel.ReceiveOnly<T>`（TZ03 の Phase 2。`DataChannel.Sender`・`Receiver` とは別の型） | TZ03 |
| （Go にない）送り手と受け手の端が分かれ、最後の送り手の drop で閉じるチャンネル | `DataChannel`（旧 `Channel` の改名。`--wasm-feature threads` でも使える） | TZ03・TZ12 |
| `select`（`default`、nil チャンネルで腕を無効にする） | `select`（`\| default ->`、腕の `when`） | TZ04 |
| `time.Sleep`・`After`・`Tick`・`NewTimer`・`NewTicker`・`AfterFunc`・`time.Millisecond` | `Time.sleep`・`after`・`tick`・`Timer.create`・`Ticker.create`・`Time.after_func`・`Time.millisecond()` | TZ05 |
| `sync.Mutex`・`RWMutex` | `Mutex<T>`（既存。新しいスケジューラーの上へ移す）・`RwMutex<T>`。どちらも値を持ち、ロックの中でだけ触れる | TZ06 |
| `sync.WaitGroup`（`Go` を含む）・`Once`・`OnceFunc`・`OnceValue`・`Cond`・`Map` | `WaitGroup`・`Once`・`OnceValue<T>`・`Cond`・`SyncMap<K, V>` | TZ06 |
| `sync/atomic` | `Atomic<T>`（既存のまま） | — |
| `golang.org/x/sync/semaphore`・`errgroup` | `Semaphore`・`ErrGroup<E>` | TZ06・TZ07 |
| `context`（`WithCancel`・`WithTimeout`・`WithDeadline`・`Done`・`Err`・`AfterFunc`） | `Context` | TZ07 |
| 全 goroutine が眠ったときの `fatal error: all goroutines are asleep - deadlock!` | `Tsuzuri runtime: all tzroutines are asleep - deadlock! (…)` とトラップ | TZ01 |
| システムコール中の P の引き継ぎ（sysmon）・netpoller・`runtime.LockOSThread` | `extern`・ファイル・プロセス・標準入力の呼び出しの引き継ぎ、Net の待ちを kqueue／epoll へ、`Routine.with_locked_thread` | TZ08 |
| 非同期プリエンプション | sysmon と信号による横取り | TZ10 |
| `GOOS=js`・`wasip1` | wasm32 + `--wasm-feature jspi` | TZ09 |
| `sync.Pool`・`atomic.Value`・`runtime.Goexit`・`recover`・`context.WithValue`・`-race`・`singleflight` | 採用しない（D-61。GC がない、巻き戻しがない、型がない、データ競合は型で拒む、`OnceValue` と `SyncMap` で書ける） | — |

### 進め方

- ① ランタイムの核（TZ01）を C だけで作って単体で検査し、② 構文（TZ02）・チャンネル（TZ03。旧 `Channel` をここで `DataChannel` に改名する）・`select`（TZ04）で言語に接続し、③ 時間・同期・取り消し（TZ05〜TZ07）と既存の並列 API の移設（TZ11）で揃え、④ ブロッキング呼び出しと I/O（TZ08）を入れてから Task・Async を削除し（TZ12・TZ13）、⑤ WASM（TZ09）とプリエンプション（TZ10）を足す。
- TZ12 までは Task と tzroutine が共存する。共存中に tzroutine の中で `Task.run`・`Task.parallel` を使うと、その OS スレッドを止める（TZ02 の仕様。文書に書く）。TZ03 の後、Task のワーカーの中の新しい `Channel` の待ちは、そのワーカーの OS スレッドを止めて待つ（擬似 G）。`DataChannel` の待ちは TZ12 まで今の規則（手伝い・スレッド数による行き詰まり）のままで、TZ12 から tzroutine だけが待つ。
- 旧 `Channel` を使う既存のプログラムは、TZ03 から `E1040` で `DataChannel` の名前を示され、`tsuzuri fix` で機械的に直せる（`Channel.bounded` → `DataChannel.bounded` など。意味は同じ）。
- どのチケットも、tzroutine を使わないプログラムの IR・object・import・ABI を 1 byte も変えない（TZ12・TZ13 の削除そのものを除く）。
- 試作（TZ01 の付録 B）は、Apple M3（macOS 27.2）の arm64 と Rosetta の x86-64、P の数 1〜8、`-O0`〜`-O3`、TSan、ASan + UBSan で検査済み。Linux と Windows は CI で確かめる（TZ01 の停止条件）。

```mermaid
graph LR
  TZ01 --> TZ02
  TZ02 --> TZ03
  TZ03 --> TZ04
  TZ03 --> TZ05
  TZ02 --> TZ06
  TZ04 --> TZ07
  TZ05 --> TZ07
  TZ06 --> TZ07
  TZ02 --> TZ08
  TZ05 --> TZ08
  TZ04 --> TZ09
  TZ05 --> TZ09
  TZ06 --> TZ09
  TZ08 --> TZ10
  TZ06 --> TZ11
  TZ04 --> TZ12
  TZ07 --> TZ12
  TZ11 --> TZ12
  TZ08 --> TZ13
  TZ12 --> TZ13
```


## 追加チケット（2026-11-02。匿名共用体）

利用者の依頼「F# の [Anonymous Type-tagged Unions](https://github.com/fsharp/fslang-design/blob/main/RFCs/FS-1092-anonymous-type-tagged-unions.md) と同様の機能の実装計画も追加して」から、A24〜A26 を起票しました（HEAD `2f556480`）。
共通の決定は [GUIDE D-62](GUIDE.md#d-62-匿名共用体f-の-anonymous-type-tagged-unions-に相当a24a26)、再現の結果と行番号は各チケットの「現状」にあります。

```text
def font_size :: (f64 | i64 | string) -> string = \size ->
    match size with
    | :? f64 as points -> $"{points}pt"
    | :? i64 as pixels -> $"{pixels}px"
    | :? string as text -> text

font_size 12.0      // 期待型が (f64 | i64 | string) なので、12.0 はそのまま渡せる
```

### 利用者が決めた点（D-62）

| 項目 | 決定 |
| --- | --- |
| 値の作り方 | 期待型が匿名共用体の位置で、式の型が要素の 1 つに決まれば自動で包む（F# と同じ）。GUIDE §1 の規則 2（暗黙の変換をしない）の、範囲を限った唯一の例外として記録した。明示の `Union.of`（`Dyn.of` と同じ形）は採らなかった |
| 要素数の上限 | 32 個（A24 の D9） |
| 注入と所有権 | 注入は `Some x` と同じ値の使用。読み取りの引数へ渡した変数は共用体へ move され、非 Copy の読み取りの引数はそのまま渡せない（A24 の D10） |
| `Ord` の順 | 書いた順ではなく正準順（表示の順）で要素を比べる（A26 の D2） |
| `Decode` | 要素の JSON の種類が互いに素なときだけ（A26 の D5。Phase 2） |

### F# の FS-1092 との対応

| F# | Tsuzuri | チケット |
| --- | --- | --- |
| `(int \| string)`（括弧は必須、平坦化、可換・結合的） | 同じ。要素は正準順に並べ、表示もその順 | A24 |
| 期待型による暗黙の変換（`let x: (int \| string) = 1`） | 同じ。曖昧なら既定を選ばずエラー（`(i32 \| i64)` の `16` など） | A24 |
| `:? int`・`:? string as s`、網羅性 | 同じ。`missing: :? string` と修正候補 | A24 |
| 重なる要素・裸の型変数の拒否（`(int \| int)`、`('T \| int)`、`(list<'T> \| list<int>)`） | 同じ（型変数に先に出会って順序を決められない組を拒否）。借用を含む要素も拒否。要素は 32 個まで | A24 |
| `obj` などへの消去（値型は box する） | 消去しない。タグとペイロードの値（名前付きの union と同じレイアウト、確保なし） | A24 |
| `(A \| B) :> C`（共通の基底型） | 部分型はない。代わりに部分集合の匿名共用体からの拡大と `:? (A \| B) as x` の絞り込み | A25 |
| equality・comparison は自動では付かない | `Eq`・`Ord`・`Hash`・`Display` を要素から構造的に持つ（タグがあるので比べられる） | A26 |
| 値を要素にする型（`(int \| "auto")`。未解決事項） | 採らない | – |

### 進め方

- A24 が核（構文・正規化・注入・`:?`・網羅性・名前の隠蔽）で、A25 と A26 は A24 の後に互いに独立に進められる。
- どのチケットも、匿名共用体を書かないプログラムの IR・診断・`kg`・`doc`・`api-diff` の出力を 1 byte も変えない（A24 の停止条件）。
- 診断コードは `E1041`（D-55）。借用・上限・型の不一致・構文は既存のコード（`E1013`・`E1017`・`E1003`・`E0002`）の新しい kind で表す。

```mermaid
graph LR
  A02 --> A24
  A03 --> A24
  A05 --> A24
  A24 --> A25
  A24 --> A26
  A06 --> A26
  A07 --> A26
```

## 追加チケット（2026-11-05。TZ08〜TZ10 の作業中に見つけた既存の不具合）

TZ08・TZ12・TZ13・TZ09・TZ10 の実装中に見つけ、その PR では直さなかった既存の不具合を、HEAD `5ee6b0f2` で再現してから起票しました。
どれも言語の意味を変えず、承認は要りません。再現の手順と結果、原因のコード参照は各チケットの「現状」にあります。

| チケット | 種別 | 概要 |
| --- | --- | --- |
| [A30](_completed/A30-owned-function-from-borrowing-value.md) | 不具合（メモリ安全性） | 借用を捕捉した関数値を変数に置いてから `Owned.function` に渡すと検査を通り、`Routine.go`・`WaitGroup.go`・`Time.after_func` で解放した値を読む。`Owned.function` を作る時点で借用を拒否する |
| [A27](_completed/A27-call-argument-reference-hint.md) | 不具合（D14 が記録した既知の制限） | 結果の型が未定の呼び出しを `ref T` の引数へ直接渡すと、引数を見る前に結果を `ref T` と推測して `E1003`（`id (Owned.call (ref next) input)`。edition 2027 では型変数の引数が読み取りなので、ジェネリックな関数へ渡すだけで起きる）。推測を、結果を通す引数の直前か最後の引数の後まで遅らせる |
| [A28](_completed/A28-function-results-retain-ref-arguments.md) | 不具合 | 関数を含む型の呼び出し結果が `ref` 引数の借用をすべて持つとみなされ、`HashMap.remove`（関数の値の表）と、関数の `Arc` の `Arc.share` を捕捉する tzroutine が誤って `E1013`。callee の本文から引数ごとの「保持」「一時」と、`Arc.share` などの「読み通し」を求める |
| [A29](_completed/A29-dyn-marker-builtin-symbols.md) | 不具合 | `Channel<dyn (C, Send)>` のように印を持つ dyn 型を型引数にした組み込み関数のシンボルが `+` を含み、clang が `E2002`。`mangled_type` で `+` を `$P` にする |
| [E16](_completed/E16-bindgen-unnamed-tags-new-clang.md) | 不具合 | Clang 23 の AST（`ElaboratedType` が無い）では、`tsuzuri bindgen` が `typedef struct { ... } S;` の無名の struct を tag の `struct S` と取り違え、ABI の合わない extern を生成する |
| [G37](_completed/G37-lsp-signature-help-after-closer.md) | 不具合 | 閉じ括弧で終わる行の次の行の呼び出しで、LSP のシグネチャヘルプが `null` を返す |
| [G38](_completed/G38-unicode-test-references-pinned.md) | テスト基盤 | `features.mjs` の `regex`・`unicode` が V8 の Unicode の版に依存し、Unicode 18.0 の Node（Homebrew の `node@24`）で失敗する。V8 の参照値を std と同じ版の Node で書き出して commit する |
| [TZ14](_completed/TZ14-thread-storage-across-parallel-waits.md) | 潜在的な不具合 | spawn しないプログラムの `Parallel.*` の helper も別のスレッドで再開しうるのに、`--allocator small` の `tz_small_realloc`（TLS を読む）は spawn するプログラムでしか `noinline` にならない |
| [TZ15](_completed/TZ15-runtime-ir-pieces-newline.md) | 潜在的な不具合 | ランタイムの IR の断片のうち 4 個（`character.ll`・`display.ll`・`debug.ll`・`recursive.ll`）が改行で終わらず、次の断片が `}define ...` のように閉じ括弧の行から始まる。spawn するプログラムでその関数に `"probe-stack"` が付かず（TZ02）、その関数を呼ぶループに要らない横取りの検査が入る（TZ10）。**done（2026-11-08）**: 4 個の `.ll` を改行で終え、単体テストがすべての `.ll` の末尾の改行を保つ。その関数にも `"probe-stack"` が付き、要らない検査は消える（IR の違いは行の分割・probe・空の行・wasm32 のスタック検査だけ） |

### 進め方

- A30 を最初に直す（安全なコードで解放後の読み出しが起きる）。A28 は A30 と同じ借用検査を変えるので、A30 の後にする（A28 の停止条件）。
- A27・A29・E16・G37・G38・TZ14 は互いに独立で、順を問わない。
- TZ15 は TZ14 の作業中に見つけ、2026-11-06 に `main` の `72f06862` で再現してから足しました。TZ14 の `runtime_definitions` とその単体テストを比べる相手にするので、TZ14 の後に直します。
- 作業中に見つけたもののうち、HEAD で直っていたもの（`DataChannel.*` の展開の hint、trap の hook の配置の食い違い）は起票していません。

## 追加チケット（2026-11-22。Tsuzuri だけで Win32 のアプリを書く）

利用者の質問「Tsuzuri だけで C が wWinMain を持つ構成と同等の機能を有するようにしたい場合、どのような仕様変更やライブラリ開発が必要になりそう？」への回答で示した分岐のうち、利用者が X（E12 D13 を狭く改める）を選んだ。続く依頼「実現向けたチケットを @_features に W プリフィックスのチケットを作成して」「リスクについては修正が必要なものは修正用チケットを、改善が必要なものはあなたが考える中で最も良いと考えられる方法での改善チケットを作成して」から、W01〜W30 を起票した（HEAD `fa40eede`）。起票中に見つけた不具合と改善を W31〜W44 として足した。
共通の決定は [GUIDE D-63](GUIDE.md#d-63-tsuzuri-だけで-win32-のアプリを書くe12-d13-の狭い改訂w01w30) にある。各チケットの綴り・下げ方・WASM での扱いは、起票時に 1 つの表で決めてそろえた。再現の結果と行番号は各チケットの「現状」にある。

### 利用者が決めた点（D-63）

| 項目 | 決定 |
| --- | --- |
| 分岐 | X。E12 D13 を狭く改め、`extern` として宣言する型付きの 2 つの形だけを足す。`extern view`（ホストが渡したアドレスと C の配置の record の複写。W24）と `extern interface`（COM の vtable の呼び出し。W25）で、どちらも `@trusted` と `ffi` の監査の対象 |
| 入れないもの | 生ポインター型、ポインター演算の構文、`unsafe` ブロック |
| 改めないもの | GUI フレームワークを同梱しないという非目標（上の「採用しない改善」）。Win32 の宣言は std の外の公式パッケージにする案を W27 の既定案にした |
| 各チケットで決めること | 決定事項の「要承認」の項目。終了コード（W07）、IO の意味（W08）、新しい属性・名前の登録（D-53・D-55）など |

### 共通の綴り（起票時に決めた契約）

チケットの「共通契約」はこの表を指す。綴りを変えるときは、この表と関係するチケットを同じ PR で直す。新しい ABI の種類は、表に書かない限り native だけで、wasm32・wasm64 では `E1008`（kind 案 `abi_native_only`。`build` のときに出し、target を取らない `check` では出ない）。新しい機能を使わないプログラムの IR・header・診断は変えない（例外は W39 の COFF の `comdat`、W42 の Windows x64 の i128 の補助、ランタイムの C を直す W33・W34・W35 で、各チケットに範囲を書いた）。新しい属性の置き場の誤りは `E0002` の `misplaced_<名前>_attribute`、新しい属性・フラグ・manifest のキー・環境変数・モジュール名・文脈キーワードは D-53・D-55 の改訂として要承認。

| 機能 | 綴り | 要点 |
| --- | --- | --- |
| 所有しないハンドル（W18） | `extern type copy Hwnd` | Copy・捕捉できる・Send・Sync。値は今の `extern type` と同じ 1 ポインター |
| スレッドに結び付くハンドル（W19） | `extern type local Hdc` | Send・Sync でなく捕捉できない。固定された文脈（`main` などの境界の本体、`Routine.with_locked_thread` の本体、コールバックの本体）だけで使え、効果 `pinned` で静的に検査する |
| NULL（W15） | `Maybe<H>`・`Maybe<ref H>`・`Maybe<ref R>`、のちに `Maybe<ref ZString>` | `None` ⇔ NULL。`Maybe<ref ZString>` は W15 と W20 のうち後に入るほうが足す |
| `ref mut`（W13） | 引数の `ref mut R`・`ref mut T` | 既存の一時領域への copy-in/copy-out |
| 可変バッファ（W13） | `ref mut [T..]`（勧める）と `ref mut [T]`、`@count(<位置>, i32 \| i32u \| i64 \| i64u \| none)` | 写さずに `T *ptr, <長さ>` で渡す。範囲外の長さは呼び出しの前にトラップ |
| 複数宣言（W14） | 同じリンク名の `extern` を型を変えて複数書く | 位置ごとの C の ABI の分類が同じなら許し、`declare` を 1 つにまとめる |
| `@last_error`（W16） | 結果の型を `R * i32u` にした `extern` の前の `@last_error` | 呼び出しの直前に消し、直後に `GetLastError`／`errno` を読んで組の 2 番目にする |
| `@link`（W17） | `@link("user32")` | その extern に到達したときだけシステムライブラリをリンクし、Windows では `dllimport` |
| `ZString`（W20） | `ZString.of :: ref string -> Result<ZString, ZString.Error>`、`ZString.literal "..."`、`ZString.to_string` | NUL 終端で途中に U+0000 を持たない UTF-16。`ref ZString` は `const uint16_t *` 1 つ |
| C レイアウト（W21） | `@c_layout record ...`、`@c_layout(pack = n)` | 正確な幅・宣言順・C の整列。Phase 1 はスカラー・固定長配列・入れ子・`copy` ハンドル・`Maybe<H>`、Phase 2 は `FnPtr`・`ZString` の field。値渡しは W36 |
| 関数ポインターの値（W22） | `FnPtr<(A -> B -> R)>`、`FnPtr.of name` | コールバックと同じ包みを指す。Tsuzuri からは呼ばない |
| アプリの状態（W23） | `Anchor.create`・`Anchor.token`・`Anchor.read f token`・`Anchor.update f token` | 鍵は最後の引数。`Anchor.Error` は `Stale`・`Busy`・`WrongThread`・`WrongType`。再入はトラップせず `Busy` |
| `extern view`（W24） | `@trusted extern view def read_x :: i64 -> R`、`... :: i64 -> ref R -> unit` | アドレス（`i64`）と record の型付きの複写。0 と整列違反はトラップ |
| `extern interface`（W25） | `@trusted extern interface I : Base "<IID>" { m :: ... }`、`Module.I.m (ref obj) ...` | drop で `Release`。`AddRef`・`Release` は直接呼ばず `Com.clone`・`Com.cast`・`Com.create` |
| COM オブジェクト（W26） | `Com.object :: i64 -> I.Methods -> I` | `I.Methods` は field が `FnPtr` の record。状態は `Anchor` の鍵 |
| コールバックの寿命（W12） | – | native では保持してよい。実行ファイルは `main` の境界の終わりまで、ライブラリはプロセスの寿命の間呼べる。`main` の後の呼び出しはトラップ |
| GUI サブシステム・リソース（W09・W10） | `--subsystem console \| windows`、`[windows] subsystem`・`manifest`・`icon`・`version`・`resources`、`TSUZURI_RC` | 既定のマニフェストは入れない |

### 種別ごとの一覧

| 種別 | チケット | 概要 |
| --- | --- | --- |
| 修正 | W01 | コールバックを取る `extern` に文字列の一時値を渡すと、`check` は通るのに、生成した IR が定義のない `@tz.fn.Main.<extern>` を呼んで `E2002` になる |
| 修正 | W02 | `do!` を含む直接実行の本体で、`while`・`for` への `break`・`continue` が `E1023` になる（`do!` を消すと通る）。ビルダーで組み立てる計算（`IO { }` など）の中は、文書どおり `E1023` のまま |
| 修正 | W03 | 素の `string` の引数、ランタイム入りの COFF の `E2002`、DLL の助言、リンク失敗のヒント、std ハンドルなしの `IO.writeln`、`--backend fast` の Windows、リンク入力の記述の食い違いを直す |
| 修正 | W04 | Windows で std ハンドルがないと `_write` が失敗し（静的 UCRT では fd 2 が閉じていると fast-fail）、トラップとランタイムの報告が消える。CRT を通さずに書き、書けなければ `OutputDebugStringW` に送る |
| 修正 | W05 | Windows の `--emit shared` を実装する。今の `E2000` が勧める「object を DLL にリンク」では、弱いシンボルの `tsuzuri_alloc`・`tsuzuri_free` が export されず、LLD の import library の名前も壊れる。Windows の DLL ではこの 2 つを強い `dllexport` にする |
| 改善 | W06 | GUI を描かずに検査するテスト基盤（メッセージ専用の窓、std ハンドルなしの起動、PE の検査） |
| 改善 | W19 | スレッドに結び付くハンドルを、固定された文脈（`main`・`with_locked_thread`・コールバック）でだけ使えるよう静的に検査する |
| 改善 | W26 | COM オブジェクトを Tsuzuri で実装する。UI Automation・TSF・`IDropTarget` に要る |
| 改善 | W28 | 固定した tzroutine の UI が Fiber のスタックで動くことを検証し、要れば予約や保証を広げる |
| 改善 | W29 | コールバックごとの P の取り戻しの遅延を計測し、短い経路を速くする |
| 改善 | W30 | ASLR・NX・CET・CFG の状態を確かめ、CFG の表を既定にする |
| 機能 | W07〜W10 | Windows のトラップの fail-fast と `uwtable`、std ストリームがないときの IO、GUI サブシステム、リソース |
| 機能 | W11 | Windows の OS API（E08 の Windows の方針） |
| 機能 | W12・W22・W23 | 静的コールバックをプロセスの寿命の間呼べるようにする契約、関数ポインターの値、コールバックから届く状態 |
| 機能 | W13〜W18・W20 | `ref mut` と可変バッファ、同じ symbol の複数宣言、NULL のハンドル、`@last_error`、`@link`、Copy のハンドル、`ZString` |
| 機能 | W21・W24・W25 | C レイアウトの record、`extern view`、`extern interface` |
| 機能 | W27 | `.winmd` からの生成器と公式の `win32` パッケージ |
| 修正 | W31 | トップレベルのコードで、最初の `let!`・`do!` より前にループがあると、ビルダーを推論できず `E1018` になる |
| 修正 | W32 | トップレベルの式の表示（`putchar`）と `--overflow-report` が、書き込みの失敗を黙って捨てる。標準出力が閉じていても終了コードは 0 になる |
| 改善 | W33 | Windows のコマンドラインの分割を CRT の規則にそろえる。今の規則ではリテラルの `"` を受け取れない |
| 修正 | W34 | Windows の sysmon の待ちがミリ秒に切り上がる（1 ms の待ちが約 15.6 ms）。高分解能の待機タイマーにする |
| 改善 | W35 | Windows で `--trap-mode return` を使えるようにする（`trap.c` の移植。W07 の `uwtable` の上に立つ） |
| 機能 | W36 | C レイアウトの record を値で渡す・返す（`WindowFromPoint(POINT)`、Direct2D の点など） |
| 修正 | W37 | 同梱の `tsuzuri-clang` で `-O0` で作った C の object が UBSan の実行時を参照し、別のリンカーでリンクできない |
| 修正 | W38 | トップレベルの `do`（`!` なし）があると、最後の式を `unit` として検査し、関係のない位置（`let mut n = 0` の `0`）に `E1003` を出す |
| 修正 | W39 | Windows では、ランタイムのない object でも 2 つを 1 つのホストにリンクすると `duplicate symbol: __multi3`（lld-link）・`LNK1227`（link.exe）になる。COFF では弱い補助を selectany の COMDAT にする |
| 修正 | W40 | 同梱の launcher が `-Wl,--gc-sections` を IR のコンパイルにも渡し、Windows のすべてのビルドで「linker input unused」の警告が出る |
| 修正 | W41 | Windows のタイマーのスレッドの待ちもミリ秒に切り上がり、1 ms の `Time.sleep` 50 回が 1.2〜2.8 秒かかる。W34 の高分解能の待機タイマーを使う |

| 修正 | W42 | Windows x64 の `i128` の `/`・`%` が誤った値になる（`-O0` で `100 / 3` が `0`。`-O3` で正しく見えるのは定数を畳んだときだけで、実行時の値なら誤る）。i128 の補助が Win64 の呼び出しの規約と合わず、object をリンクしたホスト自身の `__int128` の除算も壊す |
| 修正 | W43 | 結果の型の注釈がないラムダに `!` のない `do` があると、ラムダが `unit` を返す型になり、正しいプログラムが `E1005` で拒否される |
| 修正 | W44 | 数のリテラルの制約が破れたとき、`E1003` が原因の行（`let u: unit = n`）ではなくリテラルの `0` を指す |

W31〜W37 は W01〜W30 の起票中に、W38〜W41 は W31〜W37 の起票中に、W42〜W44 は W38〜W41 の起票中に見つけた不具合と改善である。

### 進め方

- **最初に（承認なしで始められる）**: W01・W02・W03・W04・W06 は互いに独立。W05 は E13 の DLL の方針の承認の後。
- **Windows のトラップと GUI の実行ファイル**: W07 は W04・W06 の後。W08 → W09 → W10 の順。W11 は独立に並行して進められる。
- **コールバック**: W12 は W07 の後（トラップが user32 に握りつぶされる危険を先に塞ぐ）。その上に W22・W23・W29。
- **型付き ABI の基本**: W13〜W18 は互いに独立で並行できる。W19 は W18 の後、W20 は W13 の後。W13 だけで `GetMessageW`・`BeginPaint`・`GetClientRect` が契約内に入る（ハンドルを `i64` の field にした MSG・RECT・PAINTSTRUCT は、今の record でも C と同じ配置）。
- **`lParam` が指す構造体**: W24 の Phase 1 は W15 の後に出せ、32/64-bit の field だけの NMHDR・MINMAXINFO・CREATESTRUCTW を読める。W21 の Phase 1（W13・W15・W18）の後に W24 の Phase 2 で C レイアウトの record にも広げる。W21 の Phase 2 は W20・W22 の後。
- **COM と生成**: W25 は W19・W21・W24 の後（Phase 3 は W14 と W36 も要る）。W26 は W25・W22・W23 の後。W27 は ABI の機能（W13〜W25）がそろってから。W30 の Phase 2（COM の間接呼び出しの CFG）は W25 の後。W28 は W06 の後ならいつでも。
- **起票中に見つけたもの**: W31・W33・W34・W37・W38・W39・W40 は互いに独立。W31・W38 は W02 と同じ暗黙のビルダーの推論のコードを、W40 は W37 と同じ launcher を触るので、マージの順を各チケットに書いた。W32 は W08 の後、W35 は W07 の後、W36 は W21 の後、W41 は W34 の後、W43 は W38 の後。W42 は値を黙って誤るので、ほかより先に直す（P1。W39 と同じ i128 の補助を触るので、マージの順をチケットに書いた）。W44 は独立。
- W04・W08・W09・W10 は W06 のテストの補助（std ハンドルなしの起動器、PE の検査）を使う。W06 が先に入っていなければ、同じ名前で要る分だけ足す。
- Windows の挙動を変える W チケットの PR には `ci:full` を付ける（`windows.yml` は main への merge 後と `ci:full` でだけ動く）。

```mermaid
graph LR
  W04 --> W07
  W06 --> W07
  W06 --> W12
  W06 --> W28
  W07 --> W12
  W07 --> W30
  W08 --> W09
  W09 --> W10
  W12 --> W22
  W12 --> W23
  W12 --> W29
  W13 --> W20
  W13 --> W21
  W15 --> W21
  W18 --> W21
  W18 --> W19
  W20 -.Phase 2.-> W21
  W22 -.Phase 2.-> W21
  W15 --> W24
  W21 -.Phase 2.-> W24
  W19 --> W25
  W21 --> W25
  W24 --> W25
  W22 --> W26
  W23 --> W26
  W25 --> W26
  W25 -.Phase 2.-> W30
  W25 --> W27
  W01 --> W27
  W07 --> W35
  W08 --> W32
  W21 --> W36
  W36 -.Phase 3.-> W25
  W14 -.Phase 3.-> W25
  W34 --> W41
  W38 --> W43
```

## 追加チケット（2026-11-22。Null 安全性の徹底）

Tsuzuri を言語全体として完全な Null 安全にするための仕様調査（HEAD `edc61676`）から、純粋な Tsuzuri 内部の値モデルはすでに Null 安全である一方、C ABI / FFI 境界・`bindgen`・単一束縛パターンの網羅性・強制アンラップの静的統制・`Owned.call` 部分適用の捕捉検査に残っていた穴を塞ぐ NS01〜NS08 を起票した。共通の記録は [GUIDE D-64](GUIDE.md#d-64-null-安全性の徹底ns01ns08) にある。

| 種別 | チケット | 概要 | 承認 |
| --- | --- | --- | --- |
| 修正 | [NS08](_completed/NS08-owned-call-partial-capture-check.md) | 2 引数以上の関数を包んだ `Owned.Function` への `Owned.call` 部分適用が `Capture` 検査をすり抜け、非 Copy 値の二重解放・解放後読み出しになる不具合（[A33](_completed/A33-remaining-store-soundness-holes.md) の `owned2`）を塞ぐ（done） | 不要 |
| 機能 | [NS01](_completed/NS01-nonnull-extern-handles.md) | ネイティブと生成バインディングで不透明ハンドル `extern type`（`H`・`ref H`）を厳格に非 Null にし、非 `Maybe` 境界の `NULL` を `TrapKind::NullHandle` で止めて `Some(NULL)` を根絶する。ネイティブの `Maybe<H>` に `Niche::NullPointer`（1 ポインタ）を与える | D1・D2 |
| 機能 | [NS02](_completed/NS02-export-and-bindings-nullable.md) | [W15](_completed/W15-abi-nullable-handles.md) D3 の対象外を解除し、ネイティブの `export def` と C#・Python・C++ 生成バインディングで `Maybe<H>`・`Maybe<ref H>`・`Maybe<ref R>` を型安全に受け渡す（done） | D1 |
| 改善 | [NS03](_completed/NS03-bindgen-nullability.md) | `tsuzuri bindgen` が捨てていた `_Nullable`・`_Nonnull`・`nonnull` / `returns_nonnull` 属性を反映し、非 Null の根拠がない C ポインタを既定で `Maybe` に写す（`--nonnull` 注釈を追加） | D1・D2 |
| 改善 | [NS04](_completed/NS04-irrefutable-binding-patterns.md) | ラムダ引数・`for...in`・計算式束縛の単一パターンに網羅性検査を適用し、反駁可能パターン（`\(Some x) -> x` など）を 2027 で `E1021`、2026 で `W1012` にする。Phase 2 で不変 `let` に反駁不可能パターン分解を許す（done） | D1〜D3 |
| 機能 | [NS05](_completed/NS05-warn-unchecked-unwrap.md) | `--warn unwrap` でルートパッケージの `Maybe.get`・`Result.get`・`Result.get_error` に警告 `W1011`（`unchecked_unwrap`）を出し、`--deny-warnings` と併用して検査なしアンラップを禁止できるようにする（done） | D1・D2 |
| 機能 | [NS06](_completed/NS06-if-let-conditional-binding.md) | 新しい予約語を増やさず `if let <pattern> = <expr> [when <guard>] then ... [elif ... \| else ...]` を 2 アーム `match` の糖衣として導入し、単一ケースの安全な取り出しを簡潔にする（done） | D1 |
| 改善 | [NS07](_completed/NS07-extern-addr-nonnull-view.md) | opt-in の不透明値型 `ExternAddr`（`ExternAddr.of_i64 :: i64 -> Maybe<ExternAddr>`）を追加し、[W24](_completed/W24-extern-view.md) の `extern view` でアドレス `0`（NULL）の分岐確認を型レベルで強制する（done） | D1・D2 |

### 進め方

- **最初に（承認不要・P0）**: NS08 は他のすべてのチケットと独立しており、直ちに着手できる。
- **言語内検査と構文（W 系と独立）**: NS04・NS05・NS06 は互いに並行して進められる（NS06 の反駁不可能パターンの help 文だけ NS04 Phase 2 を弱く参照する）。
- **C ABI・bindgen・FFI アドレス**: W15 → NS01 → NS02・NS03（NS02 と NS03 は並行可）。W24 → NS07。

```mermaid
graph LR
  W15 --> NS01
  W15 --> NS02
  NS01 --> NS02
  W15 --> NS03
  NS01 --> NS03
  NS04 -.-> NS06
  W24 --> NS07
```

## 追加チケット（2026-11-24。数値計算基盤と NumPy 互換機能：案 C）

Tsuzuri で NumPy 互換の数値計算機能を提供するためのギャップ調査（HEAD `27069465`）と設計方針決定（**案 C: ハイブリッド** — 全機能は純 Tsuzuri 数値ライブラリ基盤で完結させつつ、言語側には他ドメインにも広く役立つ汎用拡張 2 点「借用算術演算子」「汎用 `Index` クラス＋`Slice`」だけを厳選導入。永続化モジュールは特定エコシステム名を避け中立な `TensorCodec` / `TensorIO` とする）から、NC01〜NC14 を起票した。共通の記録は [GUIDE D-65](GUIDE.md#d-65-数値計算基盤と-numpy-互換機能案-c-ハイブリッドnc01nc14) にある。

| 種別 | チケット | 概要 | 承認 |
| --- | --- | --- | --- |
| 機能 | [NC01](_completed/NC01-complex-and-extended-math.md) | opt-in 複素数型 `Complex<'a>` と組み込み `Math`/`Int` の不足関数群（双曲線・`expm1`/`log1p`/`logaddexp`/`fmod`/`floor_div`/`floor_mod`/`ieee_remainder`/`frexp`/`nextafter`・`Int.gcd`/`lcm`/`div_floor`/`rem_floor`）を追加 | D1・D2 |
| 機能 | [NC02](_completed/NC02-tensor-core-views-and-broadcasting.md) | `Tensor` 基盤を拡張（N 次元可変ビュー `Tensor.Mut`・`borrow_mut`/`update`・負/0 ストライド・64 軸・C/F 順・ブロードキャスト機構・`zeros`〜`meshgrid` 生成・`Eq`/`Display`） | D1・D2 |
| 言語 | [NC03](_completed/NC03-borrowed-arithmetic-operators.md) | **案 C 言語拡張 ①**: 算術演算子型クラス（`Add`/`Sub`/`Mul`/`Div`/`Rem`/`Pow`/`Neg`）を非消費の借用契約へ統一し、`Tensor`/`BigInt`/`Complex`/ユーザー型で `a + b` が値を消費しないようにする | D1・D2 |
| 言語 | [NC04](_completed/NC04-generic-index-class-and-slice.md) | **案 C 言語拡張 ②**: 既存の `x[k]` 構文をユーザー型へ開放する汎用 `Index`（Phase 2 で `IndexMut`）クラスと標準スライス記述子モジュール `Slice` を追加 | D1・D2 |
| 機能 | [NC05](_completed/NC05-tensor-shape-indexing-and-masking.md) | `Tensor` の形状操作（`-1` 推論 `reshape`/`squeeze`/`expand_dims`/`flip`/`pad`/`tile`）、結合・分割（`concatenate`/`stack`/`split`）、ファンシーインデキシング・ブールマスク（`mask`/`where_select`/`take`/`nonzero`/`clip`） | 不要 |
| 機能 | [NC06](_completed/NC06-tensor-ufuncs-and-elementwise.md) | ブロードキャスト対応の要素ごと演算（四則・`floor_divide`/`floor_mod`/`ieee_remainder`・スカラー・ビット・論理・比較 `allclose`・全数学 ufunc）、ゼロ確保 `_into` 版、`NC03` 後の `Tensor` 演算子インスタンス | 不要 |
| 機能 | [NC07](_completed/NC07-tensor-reductions-stats-and-sorting.md) | 軸指定・`keepdims` 対応の還元・統計（`sum`〜`std`・`nan*` 版・`median`/`percentile`/`histogram`/`cov`/`corrcoef`）、累積・差分・補間・畳み込み、軸指定 `sort`/`argsort`/`partition`/`searchsorted`/`unique`/集合演算、NumPy 対応・差分表（`numpy-migration.md`） | 不要 |
| 機能 | [NC08](_completed/NC08-linalg-core-and-einsum.md) | opt-in 線形代数モジュール `Linalg`（Phase 1: バッチ `matmul`・共通 `B` 行結合/`tensordot`/`einsum`、Phase 2: LU/Cholesky/QR/複数右辺 `solve`・`lu_solve`/`cholesky_solve`/`solve_triangular`/`lstsq`/`inv`/`det`/`norm`、Phase 3: SVD/`eigh`/`eig`）。純 Tsuzuri 決定論基準実装 | D1・D2 |
| 機能 | [NC09](_completed/NC09-fft-and-polynomial.md) | opt-in `Fft`（呼び出し内準備共有・不変 `Fft.Plan<'a>`・`i64` モジュラ位相・実測ベースの混合基数 `{2,3,5}` と並列バッチ/ND）と `Polynomial`（べき基底・Chebyshev/Legendre の評価・最小二乗フィット・求根） | D1 |
| 機能 | [NC10](_completed/NC10-random-distributions-and-generators.md) | Phase 1 で常時ロード `Random` に `Pcg64`・`SeedSequence`・全スカラー確率分布（純粋状態引き回し `pcg64_*`）を追加し、Phase 2 で opt-in `RandomTensor` に分離して `Tensor` 一括生成・多変量分布・軸シャッフルを提供 | D1（Phase 2） |
| 機能 | [NC11](_completed/NC11-tensor-codec-and-io.md) | 中立な永続化モジュール `TensorCodec`（純粋 `[ubyte]` 変換: `.npy`/`.npz`/Safetensors/CSV、WASM 動作）と `TensorIO`（ファイル I/O＋非ジェネリック `MappedTensor` と専用借用スライス合成による読み取り専用 `mmap`） | D1・D2 |
| 性能 | [NC12](_completed/NC12-ffi-numeric-buffers-and-blas-lapack.md) | [W13](_completed/W13-extern-ref-mut-and-mutable-buffers.md) の C FFI 可変バッファを `f32`/`i8`/`i16`/`i64u`/`Complex` へ拡張し、外部 BLAS/LAPACK/FFTW へゼロコピー接続する明示バックエンドを整備（done。opt-in の `Blas`・`Lapack`） | D1・D2（委任で承認、2026-11-29） |
| 性能 | [NC13](_completed/NC13-tensor-simd-parallel-and-gpu-kernels.md) | x86-64 FMA3 lowering・`f16` SIMD 拡充・計測先行のテンソル SIMD/並列カーネル（`Parallel.map`＋NC15）・加算順序保存タイリング GEMM・段階的ブロック化 Cholesky・GPU `map2`/`reduce`/`matmul` 拡張 | D1・D2（Phase 4、完了） |
| 連携 | [NC14](_completed/NC14-python-buffer-protocol-and-dlpack-bindings.md) | `export def` のストライドテンソル ABI と、`--emit bindings-py` の `__array_interface__` / Buffer Protocol / DLPack ゼロコピー相互運用 | D1・D2（完了） |
| 性能 | [NC15](_completed/NC15-parallel-borrowed-chunk-input.md) | 共有借用入力をコピーなしで同期並列チャンクへ渡せる組み込み `Parallel.for_each_chunk_with` を追加し、`Matrix.mul_parallel`・2 入力 ufunc・並列 FFT の `Arc` 複製税を解消 | D1 |

### 進め方

- **Phase 1（基盤・並行着手可）**: `NC01`・`NC02`・`NC03`・`NC15` は並行着手可能（ただし `NC01` の `Complex` 算術インスタンス署名は `NC03` D1 の契約と連動するため、`NC01` 先行時は `NC03` で `std/Complex.tz` も同時更新する）。`NC04` も `Index` クラスと `Slice` 本体は先行でき、`Tensor` インスタンス接続のみ `NC02` 完了後に合流する。
- **Phase 2（コア配列操作・ufunc・統計）**: `NC02` 完了後に `NC05`、さらに `NC01`・`NC02` 完了後に `NC06`（`NC03` 完了後に演算子インスタンスを接続）。`NC05`・`NC06` の上に `NC07`。
- **Phase 3（科学計算モジュール）**: `NC08`（Phase 1→2→3）を中心に、Phase 1 完了後または `NC01`/`NC02` の上に `NC09`（Phase 1a FFT は `NC01`・`NC02` のみで着手可、Phase 1b 並列は `NC15` 後、Phase 2 多項式は `NC08` 後）と `NC10`（`multivariate_normal` のみ `NC08` 後）。
- **Phase 4（永続化・高速化・Python 連携）**: `NC11` は `NC01`・`NC02` 完了後ならいつでも着手可。`NC12` は `W13`・`NC01`・`NC08` 後（2026-11-29 に完了）、`NC14` は `NC02`・`NC12` 後（`NC12` が完了したので、D1・D2 の承認だけが残る）、`NC13` は Phase 1（x86-64 FMA）を独立先行しつつ Phase 2〜4 を `NC06`〜`NC08`（および 2 入力/`_into`/GEMM 並列は `NC15`）後へ積む。

```mermaid
graph LR
  NC02 -.-> NC04
  NC02 --> NC05
  NC04 -.-> NC05
  NC01 --> NC06
  NC02 --> NC06
  NC03 -.-> NC06
  NC02 --> NC07
  NC05 --> NC07
  NC06 --> NC07
  NC01 --> NC08
  NC02 --> NC08
  NC05 --> NC08
  NC06 --> NC08
  NC01 --> NC09
  NC02 --> NC09
  NC08 --> NC09
  NC15 -.-> NC09
  NC01 --> NC10
  NC02 --> NC10
  NC08 -.-> NC10
  NC01 --> NC11
  NC02 --> NC11
  W11 -.-> NC11
  W13 --> NC12
  NC01 --> NC12
  NC08 --> NC12
  NC02 --> NC13
  NC06 --> NC13
  NC07 --> NC13
  NC08 --> NC13
  NC15 -.-> NC13
  NC02 --> NC14
  NC12 --> NC14
```

## 追加チケット（2026-11-25。自然な添字・範囲・演算子）

NumPy の `a[1:-1, 0]`・`a[1:] - a[:-1]`・`a += b` に当たる書き方を、Tsuzuri の範囲の構文と借用の規則の上で自然に書けるようにする設計（HEAD `858a949c`）から、A37・NC16〜NC20 を起票し（その後の委任による決定で A38〜A40・NC21・PM10 を足し）、NC06 を改めた。設計の途中で、NC04 の `Index` が土台の場所を借りない不具合（安全なコードで解放後のメモリを読む）が見つかったので、A37 として先に直す。共通の記録は [GUIDE D-66](GUIDE.md#d-66-自然な添字範囲演算子d-65-の改訂a37nc16nc20) にある。

### 利用者が決めた点（D-66）

範囲の意味（D-66a）は、利用者の指定をそのまま採った。

> Slice については、以下のような仕様を期待している
> - `1..3` : 1 〜 3 (3 を含む) / `1..<3` : 1 〜 2 (3 を含まない) / `1<..3` : 2 〜 3 (1 を含まず、3 を含む)
> - `..3` : 0 〜 3 (3 を含む) / `..<3` : 0 〜 2 (3 を含まない) / `0..` : 0 〜 N: 最終インデックス (N を含む)

設計の 3 つの問いへの回答:

| 問い | 回答（原文） | 決めたこと |
| --- | --- | --- |
| 末尾からの位置は `^1` を最後とする規則（C#）と `^0` を最後とする規則（F#）のどちらか | 「F# と同じ規則 (^0) にしてください。」 | D-66b: `^k` は位置 `n - 1 - k`。`^0` が最後、`..^1` は最後を除く（F# の RFC FS-1076 と同じ） |
| `..` の意味を新しい edition で変えるために、edition 方針の例外を認めるか | 「認めます。edition 2029 の実装に一気に変えていいです。」 | D-66c: 中間の edition を作らず、1 つの新しい edition でスライスの素の `..` を終端を含む意味に変える。名前は docs/stability.md の命名規則（作成年以上で最新より大きい最小の年）で **2028**（問いは 2 段階の案の 2 段目を 2029 と呼んでいた。続く確認で 2028 に決定） |
| 今の `t[[Slice…]]` にも `ref` を必須にするか | 「はい、`ref` を必須にしてください。」 | D-66d: 結果が土台を借りる添字は、どの綴りでも `ref` が要る。NC04 はどのリリースにも入っていないので edition を使わない |

基準の例（`xs = [10, 20, 30, 40, 50]`、edition 2028。全行は D-66 と NC17 の仕様 1）: `xs[^0]` は `50`、`ref xs[1..3]` は `[20, 30, 40]`、`ref xs[1..<3]` は `[20, 30]`、`ref xs[1<..3]` は `[30, 40]`、`ref xs[..^1]` は `[10, 20, 30, 40]`、`ref xs[0..5]` はトラップ。

| 種別 | チケット | 概要 | 承認 |
| --- | --- | --- | --- |
| 修正 | [A37](_completed/A37-index-base-place-borrow.md) | 結果が土台を借りる `Index`（`t[[Slice…]]`・`m[(Slice…, Slice…)]`・借用を返す利用者のインスタンス）の土台を、`Index.index (ref k) (ref x)` と同じく場所の共有借用で下げる。一時値の土台は、インスタンスが土台の中身だけを返すと証明できるとき（std の窓の窓）を除いて `E1013`。手順 5 で、std の型と組み込みの型への `Index`・`IndexMut`・1 引数の算術クラスのインスタンスの orphan 規則（`E1016`、kind `orphan_instance`。NC19・NC20 と 1 つの規則）と、利用者と std の重なりを利用者の位置で報告することを入れる | 不具合の修正は不要。orphan 規則（D4）と重なりの報告の位置（D7）は承認済み（D-66 の委任） |
| 修正 | [A38](_completed/A38-index-evaluation-order.md) | 添字の評価順を 1 つにする（土台、キーの成分を左から右。キーを評価する間は土台に共有の守り。`IndexMut` の `=` は右辺が先）。NC03・NC04 を含む最初のリリースの条件 | 決定（D-66 の委任） |
| 言語 | [A39](_completed/A39-field-exclusive-borrow.md) | レコードのフィールドの経路の排他借用（edition 2027 以降。2026 は今の `E1014`）。NC20 の std の本体と `model.w += g` の前提 | 承認済み（D-66 の委任） |
| 言語 | [A40](_completed/A40-reference-operands.md) | 演算子の被演算子に参照を直接書ける（今の道が `E1003`・`E1005` を報告し、参照先の頭が分かるときだけ）。全 edition | 承認済み（D-66 の委任） |
| 言語 | [NC16](_completed/NC16-index-ref-and-zero-alloc-element-reads.md) | 土台を借りる添字に `ref` を必須にする（ないと `E1042`。`ref t[[…]]` の型は `Tensor.View<'a>`）。借りない添字の `ref` は `E1003`、`Index` の候補が 2 つ以上なら `E1043`。`Tensor` の要素の読み出しを確保 0 回にし、1〜4 軸のタプルのキーを足す | `ref` 必須は承認済み（D-66d）。評価順（D8）は決定（D-66 の委任。A38 が実装）。ほかは既定案 |
| 言語 | [NC17](_completed/NC17-edition-2028-inclusive-range-family.md) | edition 2028 で範囲の構文を一本化する（終端を含む `..`、`..<`、`<..`、`<..<`、`^k`、角括弧の中の刻み、境界のモデル）。2026・2027 は `W1013` と `tsuzuri fix --edition 2028` で移行する。Phase 1 は `i64u` の終端と B3 の不具合の修正。添字の負の整数リテラルに `W1014`（kind `negative_literal_index`） | 承認済み（D-66a〜c）。未決だった 3 つの質問は決定（D-66 の委任。D8・D9・D13） |
| 言語 | [NC18](_completed/NC18-multi-axis-bracket-indexing.md) | 添字の角括弧のカンマ区切りの成分 `t[i, j]`・`ref t[1..^1, ..]` と、範囲外を丸めない厳格なキー `Slice.Sel`（`Slice.Pos`・`Slice.Bound`）。整数の位置と式だけのキーは全 edition、範囲・`^k`・単独 `..` を含むキーは 2028 から | 方向は承認済み（D-66a・d）。評価順（D7）、2028 の受理の時期（D1・D8）、窓の整数の成分の `W1014`（D15）は決定（D-66 の委任）。ほかは既定案 |
| 言語 | [NC19](_completed/NC19-operator-extension-instances.md) | 組み込みの算術クラスに限った 3 引数のインスタンス `Sub<L, R, O>`・`Neg<S, O>`（演算子の構文だけに効く）と 1 つの演算子表。`ref a[1..] - ref a[..^1]`・`2.0 * x + 1.0`・`t + v` を書けるようにする | D1（NC03 D2 の改訂）・D2（1 つの演算子表、orphan 規則は A37 と同じ）・D10 は承認済み（D-66 の委任）。D9 は (i) 却下、(ii) A40 に分けて承認、(iii) `Complex` は NC21 に分けて承認・`BigInt` は却下 |
| 言語 | [NC20](_completed/NC20-compound-assignment-and-mutable-index-views.md) | 複合代入 `+=`・`-=`・`*=`・`/=`・`%=`（組み込み型は `p = p op e` と同じ IR）、組み込みクラス `AddAssign` 系による `Tensor` の確保なしの更新、書き込み窓 `ref mut t[…]`（組み込みクラス `IndexBorrowMut`） | Phase 1 は不要。D1〜D5 は承認済み（D-66 の委任。D2 の std だけの特権は A39 の一般の規則に置き換え）。D13・D14 は決定（D13 の (a) は PM10、(b) は A38。D14 は連鎖した書き込み窓） |
| 言語 | [NC21](_completed/NC21-complex-real-scalar-operators.md) | `Complex` と実数のスカラーの 8 個の OEI（`c * 2.0`・`2.0 - c`・`c / s` など）。`BigInt` と整数の OEI は採らない | 承認済み（D-66 の委任） |
| 改訂 | [NC06](_completed/NC06-tensor-ufuncs-and-elementwise.md) | 演算子は同じ型どうしの `Tensor` だけを残し、NC19・NC20 が呼ぶ非公開のトラップ版カーネル（`*_or_trap`・`*_in_place_or_trap`）、両側のスカラー版、累積のインプレース版を足した。演算子インスタンスの段（手順 3）は A37 の手順 5 の後 | 不要（既存のまま） |
| 性能 | [PM10](../_perfs/_completed/PM10-std-consume-copies.md) | 文書が「複製しない」と書く std の関数（`Tensor.update`・`Tensor.to_array`・`Matrix.set` など）の要素の複製の除去と、A17 の X1 の精密化（A39・NC20 が作る借用の根を含む） | 決定（D-66 の委任） |

### 委任による決定（2026-11-25）

起票の後、利用者は各チケットの承認と未決の問いの決定を委任した。

> 「承認が必要なこと」と「決めていただきたいこと」については、あなたが考えられる最高の選択肢、手法、実装に基づいて決定することを承認します。

決定の全体（19 件の記録の表）は [GUIDE D-66](GUIDE.md#d-66-自然な添字範囲演算子d-65-の改訂a37nc16nc20) の「委任による決定（2026-11-25）」にある。要点は次のとおり。

- **orphan 規則**: A37・NC19・NC20 で 1 つの規則にし、A37 の手順 5 が入れる。利用者のモジュールのインスタンスでは、振り分けの位置の少なくとも 1 つの頭が、このプログラムで宣言した型でなければならない（`E1016`、kind `orphan_instance`）。利用者と std の重なりは利用者の位置で報告する。
- **演算子と新しい組み込みクラス**: NC19 の演算子の拡張インスタンス、NC20 の `AddAssign` 系と `IndexBorrowMut` を承認した。NC20 の std だけの特権は採らず、A39（edition 2027 以降のフィールドの排他借用）に置き換えた。参照の被演算子は A40、`Complex` と実数のスカラーは NC21 に分けた。マスクのビット演算子のテンソル版と、`BigInt` と整数の演算子は却下した。
- **添字の評価順**: 土台、キーの成分を左から右の 1 つの規則にする。A38 が実装する。
- **edition 2028 の凍結**: リリースを止めない。2028 の差の全体を NC17 の Phase 2 で宣言する。
- **`xs[-1]` とリリースの数え方**: `W1014` に kind `negative_literal_index` を足す。リリースはコンパイラを利用者に配布する版で、コンパイラが変わらない版は数えない。
- **`Tensor.update` の複製**: PM10 に起票した。

### 進め方

- **最初に（P0）**: A37（手順 5 の orphan 規則を含む）→ A38 → NC16。3 つとも、NC03・NC04 を含む最初のリリース（コンパイラを同梱する VS Code 拡張 `vsc-v*` を含む）より前に入れる。リリースの数え方は NC17 の仕様 10 で、NC17 の Phase 2 が docs/stability.md に書く。NC16 の手順 1〜3 は A37・A38 と並行してよい。
- **範囲の構文**: NC17 の Phase 1 はいつでも着手できる。Phase 2 で 2028 の差の全体を宣言し、2028 の拒否と意味の差をすべて入れる。NC18（A38 の後）の 2028 の受理は宣言した差の実装なので、2028 を含むリリースの後に入ってよい（NC17 の D13）。Phase 3 は移行を検証してから。
- **演算子と複合代入**: NC06（演算子インスタンスの段は A37 の手順 5 の後）→ NC19（A37 の手順 5 の後。A40 を先に入れるのを推奨）→ NC21。NC20 の Phase 1 は独立。A39 と A40 はいつでも着手できる。NC20 の Phase 2 は NC19・A39 の後、Phase 3 は A37・A38・A39・NC16・NC18 の後。
- **性能**: PM10（`_perfs`）は独立に進められる。
- orphan 規則は 1 つの規則に決めた（A37 が入れ、NC19・NC20 は振り分けの位置を足す。GUIDE D-66 の委任による決定）。

```mermaid
graph LR
  A37 --> A38
  A37 --> NC16
  A38 --> NC16
  A37 --> NC18
  A38 --> NC18
  NC16 --> NC18
  NC17 --> NC18
  A37 -.-> NC06
  NC06 --> NC19
  A37 --> NC19
  A40 -.-> NC19
  A40 -.-> NC20
  NC16 -.-> NC19
  NC18 -.-> NC19
  NC19 --> NC21
  A37 --> NC20
  A38 --> NC20
  A39 --> NC20
  NC18 --> NC20
  NC19 --> NC20
```

## 追加チケット（2026-11-26。Tsuzuri だけで macOS のデスクトップアプリを書く）

利用者の依頼「_features にあるチケットをすべて実装できたと仮定した場合、その状況で Tsuzuri を使った macOS のデスクトップ アプリ開発はできるか検討し、その結果を報告して」に対して、arm64 の Mac で調査と実測を行った（HEAD `804b7970`）。結論は「条件付きでできる」だった。今でも C を書かずに AppKit のアプリが動くが、ABI の知識に頼る回避策の積み重ねであり、Objective-C の連携・バンドル・署名・公証・Intel Mac を扱うチケットは 1 件もなかった。続く依頼「「どのチケットにもない壁」と「調査中に見つけたコンパイラの不具合（自分で再現済み）」のそれぞれについて @_features/ に開発チケットまたは修正チケットを作成して」から、M01〜M22 を起票した。M01〜M05・M07〜M19 は報告の「どのチケットにもない壁」に、M06・M20 は報告の「使った回避策」（`dlsym` で引いたデータシンボル、`u8"...\0"` の C 文字列、`-framework` の代わりの `.tbd`）を要らなくするものに、M21・M22 は「調査中に見つけたコンパイラの不具合」に当たる。起票の後の網羅性の検査で、壁 1 のうち物体の出力引数（`NSError **`）と弱い参照に行き先がないと分かり、M23 を足した。
共通の決定と、確かめた事実は [GUIDE D-67](GUIDE.md#d-67-tsuzuri-だけで-macos-のデスクトップアプリを書くm01m22) にある。D-67 の 7 つの分岐は、2026-11-26 に利用者がすべて推奨の案で承認した（「「決めていただきたいこと（D-67。どれも未承認）」については推奨の通りで進めてください。」）。各チケットの D-53・D-55 の登録と、分岐ではない「要承認」の決定は、各チケットの「承認」の行のとおり、まだ決まっていない。再現の結果と行番号は各チケットの「現状」にある。

### 利用者が決めた点（D-67。2026-11-26）

| 分岐 | 問い | 決定（すべて推奨の案） | 関係するチケット |
| --- | --- | --- | --- |
| 1. 言語の範囲 | Objective-C を、型付きの `extern` の宣言として言語に入れるか | X′: `extern class`・`extern category`・`extern protocol`・`extern class export`、組み込みのモジュール `ObjC` の型・Block・例外の境界を足す。生ポインター型と `unsafe` は入れない。ほかに Y′（ObjC は言語に入れない）と Z′（`objc_msgSend` 系に限って W14 の同一形の規則を外す属性だけ）がある | M01〜M05・M07・M10・M13・M14・M23、M12 の Phase 2（layer の受け方） |
| 2. M05 と D-10 | ObjC の例外を、`Result<R, ObjC.Exception>` と宣言した呼び出しの地点だけで値に変えることを、D-10 の狭い解釈として認めるか | 認める（巻き戻すのはホストのフレームだけ） | M05 |
| 3. Intel Mac | d719cf68 の「5 つのプラットフォーム」の方針を改め、Intel Mac と Universal 2 に広げるか | 改めない（M18 は 2026-12-09 に rejected） | M18 |
| 4. 構造体の値渡し | NSRect・NSPoint・NSSize・NSRange の値渡しのために、W36 を Phase 2（AAPCS64）まで実装することを求めるか | (a) 求める。(b) は M02 が HFA だけを先に扱う案。(a) では W36 の停止条件 S1 の選択も要る（W21 が `ref` の無い `@c_layout` record をポインターで渡して出荷したので、値渡しに変えると既存のプログラムの C の ABI が変わる。A は互換を破る変更として承認し `docs/stability.md` に記録する、B は値渡しに別の綴りを使う） | M02・M03 の Phase 2、W36 |
| 5. 公式パッケージ | `apple`・OS サービス・TLS と HTTP を、std の外の公式パッケージ（git）にするか | する（W27 の D3・D9 は W27 自身の決定として残る）。2026-12-04 に改訂: 「std の外」は変わらず、どれも言語から独立したライブラリとして別に開発し、このリポジトリの範囲から外す（Tsuzuri 本体に入れるのは M07 の Phase 1 の生成器だけ。M13・M14 は 2026-12-09 に rejected） | M07・M13・M14 |
| 6. 既定の最低 OS 版 | 既定の native ビルドの最低 OS 版を、ビルド機の版のままにするか、名前付きの target と同じ 12.0 に固定するか | 12.0 に固定 | M17 |
| 7. os_log | 標準エラーが閉じているか `/dev/null` のとき、macOS に限ってトラップとランタイムの報告を `os_log` へ送るか | 送る | M19 |

分岐 4 の (a) では、W36 の停止条件 S1 の選択（A・B）に推奨がなく、まだ決まっていない。W36 の着手の前に要る（W21 が `ref` の無い `@c_layout` record をポインターで渡して出荷した（`src/` に `c_layout_by_value_pending` が無い）ので、S1 は W36 の Phase 1 にも当たる）。選ばれなかった案でだけ要るチケットは M18 だけで、状態を `blocked` にした（2026-12-09 に利用者の決定で `rejected` にし、`_completed/` へ移した。`scripts/repo-kb` が読む状態は `todo`・`doing`・`done`・`blocked`・`rejected`）。承認の要らない M08・M21・M22 は、すぐに進めてよい。

### 共通の綴り（macOS。起票時に決めた契約）

D-67 の「共通の綴りと規則」とチケットの「共通の綴り」は、この表を指す。綴りを変えるときは、この表と関係するチケットを同じ PR で直す。新しい ABI の形は native だけで、wasm32・wasm64 では `E1008`（`abi_native_only`）にする。Apple でない native の target で Apple だけの形（ObjC の形、`@weak`）に到達したら `E1008`（kind 案 `abi_apple_only`。最初に出荷したチケットが登録する）にする。どちらも `build` のときに出し、`check` は宣言を受理する。M06 のデータシンボルは Linux でも使え、Windows で到達したら `E1008`（kind 案 `data_symbol_target`）にする。OS の API（M09 の `MainThread`、M12 の Phase 2 の `Gpu.surface` など）は、Apple でない native で `E2002`（`platform_unsupported_api`）、wasm で `E2000` にする。新しい機能を使わないプログラムの IR・object・header・診断・既定の `.wasm` は 1 byte も変えない。例外は次のとおりで、各チケットに範囲を書いた。① 分岐 6 の既定の最低 OS 版（M17）。② M19 の報告の送り先。③ M12 の Phase 1 が、macOS で `Gpu` を使うプログラムのランタイムの object を変えること（M12 の D1 の承認のときに諮る）。④ M16 の D3 の生成コードの `ssp`（測定の後に要承認。採れば native の全 target の生成 IR が変わる）。⑤ M06 の D8 が改める `extern_view_link_name` の文。⑥ 予約のモジュール名を足す M01（`ObjC`）・M06 の Phase 2（`ZUtf8String`）・M09（`MainThread`）で、同じ名前の利用者のモジュールが `E1011` になること。⑦ 受け付ける綴りを並べる既存の誤りの文（CLI の `script` のオプション、`--emit` の種類、target の名前、manifest の節とキー）の一覧が増えること。修正の M08・M21・M22 は、直す誤りの出力だけを変える。ランタイムに足す OS の操作（M15 の `Env.executable_path`、M17 の `Env.os_version`）は、`Os.__read` に操作を足さず、到達したプログラムにだけ `-D` の門（`-DTZ_TRAP_BOUNDARY` と同じ形。driver の native と WASI のランタイム、`src/test_runner.rs` の 3 か所）で入れるので、ランタイムの object は変わらない（`os.c` の文字列が変わるので、ランタイムのキャッシュの項目は 1 回だけ作り直される）。新しい診断コードは足さず、既存のコードに kind を足す。予約語は足さない（新しい語は文脈キーワードか、既存の予約語の新しい位置）。ObjC の送信・retain・release・drop・Block の呼び出しは、効果 `extern` と権限 `ffi` を持つ（`@trusted` がなければ `W1010`）。コンパイラが呼ぶ libobjc の symbol は予約せず、`declare` は symbol ごとに 1 行にする（利用者の `extern` があればその行を使い、呼び出しは自分の関数型で `call` する）。

| 機能 | 綴り | 要点 |
| --- | --- | --- |
| ObjC のクラスの型（M01） | `@trusted extern class NSObject : ObjC.Object`、`@trusted extern class NSView : NSResponder`、`@trusted extern "NSWindow" class Window : NSResponder`（文字列は実行時のクラス名。既定は型名）、`@trusted extern class sync NSNumber : NSObject` | 基底は必須で、連鎖の根は組み込みの `ObjC.Object`（W25 と同じく根を暗黙にしない）。宣言の連鎖はホストの階層の部分列でよい。値は強い参照を 1 つ所有する（+1）。drop で `objc_release`。Copy でない。既定のスレッドの性質は W19 の `local`（Send・Sync でなく、捕捉できず、効果 `pinned`）で、`sync` は Send・Sync（tzroutine・チャンネルへムーブでき、`Arc` で共有できる。drop で release するので、再利用できる関数値には捕捉できない）。`main` は M09 の Phase 2、`export` は M03 が足す。クラスの参照は `__objc_classrefs` から `OBJC_CLASS_$_<実行時名>` を読む（リンク時に解決するので、そのクラスの framework か libobjc のリンクが要る）。nil は `Maybe<C>` だけで表し、`Maybe` でない結果に nil が来たら NS01 の `null extern handle` でトラップする。基底の型への暗黙の変換はしない。M01 は本体のない宣言だけを扱い（本体は `E0002` `extern_class_syntax`）、`{ ... }` は M02 が足す。ほかのモジュールから使うときは `Module.NSView` |
| 組み込みの ObjC の型とセレクター（M01） | `ObjC.Object`（id。所有）、`ObjC.Class`（copy・Send・Sync）、`ObjC.Sel`（copy・Send・Sync）、`ObjC.sel "setTitle:"` | `ObjC.sel` の引数はコンパイル時の定数で、clang と同じ `__objc_selrefs`・`__objc_methname` に下げ、`@llvm.compiler.used` に入れる。セレクターごとに 1 つにまとめ、並びは決定的にする。`ObjC.Class` の値は、M02 で `NSObject` に宣言する `+class` のメンバー（`class "class" class_object :: unit -> ObjC.Class`）で得る（M01 は型だけを足す）。ObjC の参照を持つ IR にだけ、clang 21 と同じ 6 つのモジュールのフラグを足す |
| 借用・NULL・結果の位置（M01） | 引数 `ref C`・`Maybe<ref C>`、結果 `C`・`Maybe<C>` | `ref C` は `id` を +0 で渡す。所有する `C` の引数は `E1008` `objc_owned_object_argument`（例外は M02 の init の族の受け手）。`extern def` の `C` の結果は +0 とみなし、呼び出しに `clang.arc.attachedcall` の bundle（被演算子 `@llvm.objc.retainAutoreleasedReturnValue`。clang と同じ形）を付けて受ける（M01 の D6）。`@returns_retained` が付いていれば retain しない。`export def`・`@c_layout` の field・`FnPtr`・静的コールバックの引数と結果・`extern view`・`ref mut`・バッファの要素に ObjC の物体の型を置くと `E1008` `objc_object_position` |
| 所有の操作（M01） | `ObjC.retain :: ref C -> C`、`ObjC.upcast :: ref C -> ref B`、`ObjC.upcast_owned :: C -> B`、`ObjC.downcast :: ref C -> Maybe<D>` | どれも 1 引数なので D-59 の例外は要らない。`upcast` は宣言の継承の連鎖で静的に検査し（`E1003` `objc_not_superclass`）、費用はない。`downcast` は実行時に `objc_opt_isKindOfClass` で確かめて retain する。`B`・`D` は期待型から決め、決まらなければ `E1015`。`D` がクラスでなければ `E1005` `objc_target_not_class`（W25 の `Com.cast` と同じ形） |
| 所有の規則の属性（M01） | `@returns_retained`・`@returns_not_retained`（`extern def` と、M02 からは `extern class` のメンバーの前） | 既定: `extern def` は +0。メンバーは Cocoa の族の規則に従う。alloc・new・copy・mutableCopy は +1。init は受け手を消費して +1 を返す。族の判定は clang と同じで、最初のセレクターの部分から先頭の `_` を除き、族の語の次の文字が小文字でなければ族に入る（結果が物体の型のときだけ効き、init はインスタンスメソッドだけ）。M07 は `NS_RETURNS_RETAINED`・`NS_RETURNS_NOT_RETAINED` を写す |
| メンバーと型付きの送信（M02） | `@trusted extern class NSWindow : NSResponder { "setTitle:" set_title :: ref NSString -> unit; frame :: unit -> NSRect; class alloc :: unit -> Self; "initWithContentRect:styleMask:backing:defer:" init_with_content_rect :: NSRect -> i64u -> i64u -> bool -> Maybe<Self> }`。呼び出しは `NSWindow.set_title (ref w) (ref s)`・`NSWindow.frame (ref w)`・`NSWindow.alloc ()` | メンバーは改行か `;` で区切る。メンバー `m :: P1 -> … -> R` は関数 `C.m :: ref C -> P1 -> … -> R` になり、`m :: unit -> R` は `ref C -> R`（W25 と同じ）。クラスメソッドは受け手を取らない。セレクターの文字列は引数のないメンバーでは省略でき、そのときは名前と同じ。`:` の数は下げた C の引数の数（受け手と `_cmd` を除く。buffer は 2 つ）と同じでなければならない（`E1008` `objc_selector_arity`。`:` を超える Tsuzuri の引数は `objc_variadic_method`）。init の族の受け手は消費する `C`。`Self` はメンバーの結果（`Self`・`Maybe<Self>`）でだけ書け、呼び出しに使った型名になる（instancetype）。基底のメンバーは派生の名前で呼べる。受け手を先に置くのは W25 と同じで、利用者が宣言する `extern` のメンバーなので D-59 の対象の外。呼び出しはすべての引数を与えた直接の呼び出しだけで、関数値と部分適用は `E1008` `objc_method_not_called`。下げ方は selref を読み `call <R> @objc_msgSend(ptr %recv, ptr %sel, <引数>)` を宣言どおりの型で呼ぶ（可変長の型では呼ばない） |
| ObjC の位置の C の型（M02） | `bool`・`ref mut bool`・`f32`・`f64`・整数・`ObjC.Sel`・`ObjC.Class`・`ref C`・`Maybe<ref C>`・`@c_layout` record（ref なし。Phase 2） | メンバーの中の `bool` は `i1 zeroext`（arm64 の BOOL）。`ref mut bool` は 1 バイトの `BOOL *` で、非ゼロを true に正規化する。`extern def` の `bool` は今の `int32_t` のまま。受け手は型で非 nil なので、clang が nil の受け手に置く `sret` の 0 埋めは要らない（`@weak` のクラスは M17 が classref の NULL を検査する）。構造体の値渡しと値返しは Phase 2 で、W36 の Phase 2 の `llvm_byvalue::classify`（AAPCS64）を使う。HFA の引数は `[n x double\|float]`、結果は構造体。非 HFA は 8 バイト以下なら引数 `i64`・結果 `i{8s}`、16 バイト以下なら `[2 x i64]`。それより大きい引数は複写へのポインター、結果は `sret`（x8）。arm64 に `_stret` はない。Phase 2 の前は `E1008` `abi_record_by_value_target`（W36 と共有） |
| カテゴリー（M02） | `@trusted extern category NSStringDrawing : NSString { "drawAtPoint:withAttributes:" draw_at_point :: NSPoint -> Maybe<ref ObjC.Object> -> unit }`、呼び出しは `NSStringDrawing.draw_at_point (ref s) p None` | カテゴリーは名前空間で、ほかのモジュールの型を開き直さない。受け手は `ref NSString`（`Self` は NSString）。この例の `NSPoint` の値渡しは Phase 2 |
| 定数の NSString（M02） | `ObjC.literal "text"` | コンパイル時の定数で、CFSTR と同じ `__DATA,__cfstring` の構造体（`__CFConstantStringClassReference` を参照）を出す。途中に NUL のない ASCII なら flags 1992 と `__TEXT,__cstring`、それ以外は UTF-16 で flags 2000 と `__TEXT,__ustring`。フラグは clang の参照と照合する。結果は期待型に書いたクラス（実行時名 `NSString` のクラス、その基底の連鎖のクラス、`ObjC.Object`。派生は `E1003` `objc_literal_type`）の所有値で、不死なので release は効果を持たない。CoreFoundation のリンクが要る |
| Tsuzuri で定義するクラス（M03） | `@trusted extern class export main TzView : NSView with NSTextInputClient { override "drawRect:" draw_rect :: NSRect -> unit = on_draw; "buttonClicked:" button_clicked :: Maybe<ref ObjC.Object> -> unit = on_click }`、実装は `def on_click :: ref TzView -> i64 -> Maybe<ref ObjC.Object> -> unit` | 修飾子の順は `extern class [export] [main\|sync] Name`。`= 関数名` は型引数のないトップレベルの関数で、型は `ref Name -> i64 -> 引数… -> 結果`（`Name` は export のクラス。`i64` は ivar `tz_state` から読む状態の鍵）。IMP の引数の ObjC の物体は +0 の借用（`ref C`・`Maybe<ref C>`）。物体を返すときは、包みが `objc_autoreleaseReturnValue` で +0 にして返す。init・copy・mutableCopy・new の族と `dealloc` のメンバーは Phase 1 では `E1008` `objc_export_family_unsupported`。`override` は継承したメンバーと型が完全に一致しなければならない（`E1003` `objc_override_mismatch`）。継承にあるセレクターに `override` がなければ `E1008` `objc_missing_override`。クラスはロード時の constructor で `objc_allocateClassPair`・`class_addIvar`・`class_addMethod`・`class_addProtocol`・`objc_registerClassPair` を使って登録する。`ObjC.set_state :: i64 -> ref C -> unit`。super は `TzView.Super.draw_rect (ref self) rect` と書き、`objc_msgSendSuper2` と `{ receiver, class }` に下げる（`= 関数名` で結んだ関数の本体の中だけ）。この例の `drawRect:` は Phase 2 |
| プロトコル（M03） | `@trusted extern protocol NSApplicationDelegate { optional "applicationDidFinishLaunching:" did_finish_launching :: ref NSNotification -> unit }` | プロトコルの名前は型として使える（`ref P`・`Maybe<ref P>`・`P`。`id<P>` に当たる）。`with P` を宣言したクラス（基底の連鎖を含む。`with` は export でない `extern class` にも書ける）からは `ObjC.upcast`・`ObjC.upcast_owned` で変換できる（静的に検査する）。送信は `P.m (ref obj)` で、`optional` のメンバーの送信は `E1008` `objc_optional_member_called` |
| Block（M04） | `ObjC.Block<(P1 -> … -> R)>`、`ObjC.block on_item token`、`ObjC.copy_block :: ref ObjC.Block<F> -> ObjC.Block<F>`、引数 `ref ObjC.Block<F>`・`Maybe<ref ObjC.Block<F>>`、Phase 2 で `ObjC.call_block (ref b) a1 … an` | 値はヒープの Block への所有の参照で、drop で `_Block_release`。Copy でない。Send・Sync だが、drop を持つので再利用できる関数値には捕捉できない。`ObjC.block` の最初の引数は型 `i64 -> P1 -> … -> R` のトップレベルの関数の名前（静的コールバックと同じ規則）で、2 つ目は鍵（`Anchor.read f token` と同じ並び）。スタックの literal（`_NSConcreteStackBlock`、`BLOCK_HAS_SIGNATURE \| BLOCK_HAS_EXTENDED_LAYOUT`、型の符号）を `_Block_copy` してヒープに移す。invoke の包みは W12 のコールバックの契約に従い、GCD のスレッドから呼ばれることがある。`call_block` は資源のハンドルを先頭に置く D-59 の例外を要する（要承認） |
| 例外の境界（M05） | メンバーか `extern def` の結果を `Result<R, ObjC.Exception>` にする。`ObjC.exception_name`・`ObjC.exception_reason :: ref ObjC.Exception -> string` | その呼び出しを、呼び出しの形ごとの `noinline` の補助関数 `tz.objc.boundary.<n>` の中の `invoke` にし、personality `__objc_personality_v0`、`catch ptr @OBJC_EHTYPE_id`、`objc_begin_catch`・`objc_end_catch` で例外の物体を retain して `Error` にする。巻き戻しの表を持つのは補助関数だけ（M05 の D11）。ほかの呼び出しとコールバックのフレームは今のまま（abort）。D-10 の狭い解釈として D-67 の分岐 2 で承認済み（2026-11-26）。名前（M05 の D9。D-55）は 2026-11-29 に委任で決定し、出荷した |
| 大域データシンボル（M06） | `@trusted extern "NSDefaultRunLoopMode" view def default_run_loop_mode :: unit -> T`（symbol の場所の値を読む）、`@trusted extern "_dispatch_main_q" address def main_queue :: unit -> Queue`（symbol のアドレス） | `view` 形の `T` は、スカラー、`extern type copy`、`Maybe<copy H>`、W24 の view の record、M01 の ObjC の型（読んだ後に retain する）。`address` 形の結果は非 Null の `extern type copy`（NS07 の後は `ExternAddr` も）。W24 の `extern_view_link_name` の拒否は、アドレス（`i64`、NS07 の後は `ExternAddr`）を取る形にだけ残す。`__` で始まる symbol は今のとおり予約。Windows の target は、到達したら `E1008`（kind 案 `data_symbol_target`） |
| NUL 終端の UTF-8（M06） | `ZUtf8String.of :: ref utf8string -> Result<ZUtf8String, ZUtf8String.Error>`、`ZUtf8String.literal "..."`、`ZUtf8String.to_utf8string :: ref ZUtf8String -> utf8string` | `std/ZUtf8String.tz`（W20 の `ZString` と同じ形）。`ref ZUtf8String` は `const char *` 1 つ、`Maybe<ref ZUtf8String>` の `None` は NULL。途中の U+0000 は `Error`。literal は静的なデータで確保しない。`@c_layout` の入力専用の field にも置ける。Phase 2 で、モジュールの名前 `ZUtf8String`（`RESERVED_MODULES` が 1 増える）は要承認（M06 の D2。`CString` は採らない） |
| メインスレッドへの投入（M09） | `MainThread.post :: Owned.Function<unit, unit> -> unit`、`MainThread.after :: i64 -> Owned.Function<unit, unit> -> unit`、`MainThread.is_current :: unit -> bool`（Phase 1） | `Time.after_func :: i64 -> Owned.Function<unit, unit> -> Timer` と同じ形で、捕捉は Send に限る。macOS ではランタイムの C が `dispatch_async_f`・`dispatch_after_f` で main queue に投入する（データシンボルの構文は要らない）。ほかの native の OS では `E2002` `platform_unsupported_api`、wasm は `E2000`（新しい kind `wasm_main_thread_unsupported`）。投入した関数は W12 の静的コールバックと同じ境界の規則で呼ぶ。run loop（NSApp・CFRunLoop・dispatch_main）が回るときだけ実行され、`main`・`test`・`bench` の境界の終わりに残ったものは呼ばずに drop する。`--trap-mode return` との併用は `E2000` `option_conflict` |
| メインスレッドに結び付くハンドル（M09） | `extern type main Window`、`extern class main NSView : NSResponder`（Phase 2） | `main` は `extern type`・`extern class` の直後で同じ行に型名が続くときだけの文脈キーワード（W18 の `copy` と同じ規則）。効果 `main_thread` を推論する（`main` を宣言したプログラムでだけ解析する）。使える文脈は `main` の本体、コールバック・IMP・Block の本体（入口の包みで `pthread_main_np` を検査し、違えばトラップ）、`MainThread.post`・`after` の本体。tzroutine の本体・`Time.after_func` などの関数引数と、それ以外の関数値は `E1013`（`main_thread_code_spawned`・`main_thread_function_value`）。`Routine.with_locked_thread` は効果を運ぶ（`main` の中では通り、tzroutine の中では起動の位置で拒まれる）。`main` の型への送信はブロッキングの包みを省く |
| autorelease pool（M10） | `ObjC.with_autorelease_pool :: (unit -> 'a) -> 'a` | `Routine.with_locked_thread :: (unit -> 'a) -> 'a` と同じ形。tzroutine の中ではスレッドに固定し、`objc_autoreleasePoolPush`・`Pop` で挟む。ObjC を使うプログラムの生成した `@main`（IR）は、`main` の本体（`tz.fn.<main>` か `tsuzuri_main`）の呼び出しをプールで包む。Phase 2 は、ObjC を使うプログラムのランタイムが tzroutine の実行の区間ごとにプールを回す（2026-11-29 に委任による決定で採り、実装した） |
| framework のリンク（M20） | CLI `--framework AppKit`・`-F DIR`・`--rpath @executable_path/../Frameworks`。manifest `[native] frameworks = ["AppKit"]`・`framework_search`・`rpath`。Phase 2 は `@link(framework = "AppKit")`（W17 の拡張。`extern class` とデータシンボルにも付けられる） | リンクの行では `-F` を `-L` の後、`-framework X` を `-l` の後に置く。`@link` は名前だけなので git・registry のパッケージにも書ける（W17 D2 と同じ理由）。macOS でない target では、CLI の 3 つは `E2000`（既存の kind `option_unsupported_platform`）、manifest の 3 つは使わない（`[windows]` と同じ）。同梱の zig では SDK を探して `-F`・`-L` を足すか、明確な `E2002` にする。NC12:70 の `-framework Accelerate` はこれを指す |
| 最低 OS 版と弱い import（M17） | `[macos] min_version = "13.0"`、`@weak` を `extern def`・`extern class`（M01）・データシンボル（M06）の前に置く | `[macos]` の節は M15・M16・M17 のうち先に入ったチケットが作り、ほかはキーを足す。ルートの節だけを読む。優先順は manifest、`MACOSX_DEPLOYMENT_TARGET`、既定（分岐 6）。native、`--target aarch64-apple-darwin`、同梱の zig、ランタイムの object とその鍵のすべてに効く。manifest の 12.0 より前は `E0002`（`invalid_macos_setting`）、名前付きの target の `MACOSX_DEPLOYMENT_TARGET` の誤りは `E2000`。`@weak` は明示の symbol を要り（`extern "sym" def`）、`extern_weak` に下がる。無い関数を呼ぶとトラップし、`Tsuzuri runtime: the weak symbol '<sym>' is not available on this system` と報告する。`@weak` のクラスの classref は読むたびに NULL を検査して同じ報告でトラップする。データシンボルは `Maybe` で受ける。版の問い合わせ `Env.os_version :: own unit -> IO<Result<string, Os.Error>>` も足す（D3 で採ったとき。ランタイムは到達したプログラムにだけ入る（`-DTZ_OS_VERSION`）） |
| .app バンドル（M15） | `tsuzuri build --emit app -o Name.app`。`[macos]` の `bundle_id`・`name`・`version`・`build`・`icon`・`resources`・`embed`・`info_plist`・`category`・`ui_element`。`Env.executable_path :: own unit -> IO<Result<string, Os.Error>>` | `Contents/MacOS`・`Info.plist`（決定的な XML）・`PkgInfo`・`Resources`・`Frameworks`（`embed` に書いたファイル。M20 の `[native] frameworks` はリンクするシステムの framework で、別のもの）を作る。`LSMinimumSystemVersion` はリンクした実行ファイルの `minos` から作る（M17 の版がそこに入る）。リンク行に rpath は足さない（`embed` の dylib には M20 の `--rpath`）。ad-hoc で bundle 全体を署名し直し、Identifier は `bundle_id`。`-g` では `<Name>.app.dSYM` を作る。`bundle_id` がなければ `E2000`。macOS でないホストと Apple でない target では `E2000`（`option_unsupported_platform`）。`Env.executable_path` のランタイムは、到達したプログラムにだけ入る（`-DTZ_OS_EXECUTABLE_PATH`） |
| 署名と公証（M16） | `[macos] sign_identity`・`entitlements`・`hardened_runtime`・`timestamp`、`tsuzuri notarize Name.app --keychain-profile <名前>`、`TSUZURI_CODESIGN`・`TSUZURI_NOTARYTOOL` | 秘密は manifest に置かず、keychain の profile の名前だけを持つ。`hardened_runtime`・`timestamp` は明示したときだけ有効（既定は false。`tsuzuri notarize` が送信の前に署名を検査する）。`codesign` で内側（`Frameworks`）から署名し、公証は `notarytool submit --wait` と `stapler staple`。生成コードへの `ssp` は測定の後に付けないと決めた（2026-11-29 に実装済み） |
| Swift のバインディング（M11） | `--emit bindings-swift` | `--emit header` の C ヘッダーを包む `.swift` を出す。`Maybe` は NS02 の後に Optional、`--trap-mode return` の `tsuzuri_try_<name>` は `throws`、string は UTF-16 |
| Apple SDK からの生成（M07） | `tsuzuri bindgen --objc --framework AppKit --api api.txt -o Apple/` | `clang -x objective-c -Xclang -ast-dump=json` を読む。availability は `clang -extract-api` の symbol graph から読む。ObjCInterface は `extern class`、Category は `extern category`、Protocol は `extern protocol`（M03 があり、D14 で `@optional` を決められるとき）。クラスの単位の `NS_SWIFT_UI_ACTOR` は `main`（M09 の Phase 2 がなければ `local`）、`NS_SWIFT_SENDABLE` は `sync`、nullability は `Maybe`、`NS_RETURNS_RETAINED` は属性、instancetype は `Self`、クラス・C の関数・データシンボルの availability が `--min-version` より新しければ `@weak`（M17 がなければ注記の行）、Block は `ObjC.Block`、`NSString * const` は `view def`、`const char *` の引数は M06 の Phase 2 があれば `ref ZUtf8String`（なければ `// skipped`）。可変長は `W2002` で飛ばす |
| Intel Mac と Universal 2（M18） | `--target x86_64-apple-darwin`、Universal 2 は `--target universal2-apple-darwin`（D3）、`TSUZURI_LIPO` | 分岐 3 で方針を改めないと決めたので着手しない（2026-12-09 に rejected）。x86_64 の macOS では BOOL が `signed char`（`i8 signext`。`__OBJC_BOOL_IS_BOOL`=0）で、メモリーで返す構造体には `objc_msgSend_stret`・`objc_msgSendSuper2_stret` を使う。SysV の分類は W36 の Phase 2 |
| os_log への報告（M19） | 新しい綴りはない | macOS で fd 2 が閉じているか `/dev/null` のときだけ、トラップ・デッドロック・スタックのあふれ・ランタイムの報告を `os_log` へ送る（`%{public}.*s`、subsystem `dev.tsuzuri.runtime`、category `trap`・`runtime`。2026-11-28 に委任で決定）。端末・パイプ・ファイルへの出力は 1 byte も変えない。対象は Apple の実行ファイル（`build --emit exe`・`run`）だけで、変わる IR は `@tz.trap.write`（`--trap-info` のトラップと、W12 の `main` の後の呼び出しの報告）を持つものだけ。object・共有ライブラリ・テストのランナー・Linux・WASM は変えない |
| 物体の出力引数（M23） | `extern def`・メンバーの引数 `ref mut Maybe<C>`（`NSError **` など） | pass-by-writeback（clang の ARC の `__autoreleasing` と同じ）: 今の値を retain せずに一時の領域へ写し、戻った後に `objc_storeStrong` で場所へ書き戻す。`ref mut C`（`Maybe` でない物体）は `E1008` `objc_inout_object`。Swift の `throws` のような `Result` への自動の写像は足さない（D5）。M07 は `__autoreleasing` の `NSError **` だけを写す |
| 弱い参照（M23 の Phase 2） | `ObjC.Weak<C>`、`ObjC.weak :: ref C -> ObjC.Weak<C>`、`ObjC.load_weak :: ref ObjC.Weak<C> -> Maybe<C>`、`ObjC.copy_weak :: ref ObjC.Weak<C> -> ObjC.Weak<C>` | 弱い参照の場所は、値が所有するヒープの箱（8 バイト）に置く。`objc_initWeak`・`objc_loadWeakRetained`・`objc_copyWeak`・`objc_destroyWeak` を使い、箱は動かないので `objc_moveWeak` は要らない。スレッドの性質は `C` に従う。表現は M04 の D10 と同じ仕組み（先に入ったほうが作る）。M17 の `@weak`（弱い import）とは別のもの |

### 種別ごとの一覧

| 種別 | チケット | 概要 |
| --- | --- | --- |
| 修正 | M08 | macOS では、tzroutine の中の `Routine.with_locked_thread` はワーカー M に固定し、メインスレッドにはならない（実測で `pthread_main_np` = 0）。それなのに native-interop.md・routine.md と `E1013` の help が、GUI にそれを勧める。勧めに従うと `check` は通り、実行時に `NSInternalInconsistencyException` になる |
| 修正 | M21 | `extern view` の書き込みに一時の record（`ref (P { x: 1, y: 2 })`）を渡すと、`check` は通り、`build` が `src/llvm.rs:6087` の `unreachable!` で panic する |
| 修正 | M22 | 本体のない `extern def` の直後の `@c_layout`・`@literal` が `E0002`（`constraint lines must be indented after the 'def' signature`）になる。`@trusted` などは通る |
| 機能 | M01 | ObjC のクラスの型 `extern class` と `ObjC.Object`・`ObjC.Class`・`ObjC.Sel`。retain・release を所有に下げ、nil は `Maybe` だけで表す。今の `id` と `SEL` は型のない `i64` で、誤りは実行時の SIGSEGV か abort になる |
| 機能 | M02 | 型付きのメッセージ送信。`objc_msgSend` を宣言どおりの C の型で呼び、`BOOL`・`f64`・構造体の結果、カテゴリー、定数の NSString（`ObjC.literal`）を扱う。今の回避策（整数 9 個と double 4 個の上位形と 0 埋め、`method_invoke`）を不要にする |
| 機能 | M03 | ObjC のクラスを Tsuzuri で定義する（`extern class export`）。delegate・target-action・オーバーライド・プロトコル・`Super` への送信。状態は `Anchor` の鍵 |
| 機能 | M04 | Block を作る・受け取る（`ObjC.Block<F>`）。今は `dlsym` で引いた `_NSConcreteStackBlock`、`FnPtr` を入れた `@c_layout` の literal、`calloc` の記述子で手作りする。`free` は予約されていて記述子を解放できず、flags や大きさを誤るとランタイムが黙ってメモリーを壊す |
| 機能 | M05 | ObjC の例外を、`Result<R, ObjC.Exception>` と宣言した呼び出しの地点だけで値に変える。今は Tsuzuri のフレームを越えると abort する（exit 134） |
| 機能 | M06 | C の大域データシンボルの `extern`（`NSDefaultRunLoopMode`・`_dispatch_main_q`）と、NUL 終端の UTF-8 文字列 `ZUtf8String`。今は `dlsym` と `extern view` でしか読めない |
| 機能 | M07 | Apple SDK のヘッダーから宣言を生成する `tsuzuri bindgen --objc`（W27 の生成器の macOS 版）。今の bindgen は AppKit のヘッダーで `E2002` になる。SDK もその宣言も本体に同梱しない（2026-12-04 の方針。起票時の公式の `apple` パッケージは、言語から独立したライブラリとして別に開発する） |
| 機能 | M09 | メインスレッドへの投入（`MainThread.post`・`after`・`is_current`）と、メインスレッドに結び付くハンドル（`extern type main`・`extern class main`、効果 `main_thread`） |
| 機能 | M11 | Swift のバインディングの生成（`--emit bindings-swift`）。Swift か ObjC のアプリに Tsuzuri をライブラリとして入れる構成を楽にする |
| 機能 | M12 | ウィンドウへの GPU の表示。GPU のランタイムを Homebrew の絶対パスだけでなく `.app` の中からも探し、CAMetalLayer へ提示する |
| 機能 | M13 | デスクトップの OS サービスの公式パッケージ（クリップボード・ファイルダイアログ・通知・設定・バンドルの資源）。std には入れない。2026-12-04 の方針で、このリポジトリの範囲の外（2026-12-09 に rejected） |
| 機能 | M14 | TLS と HTTP クライアントの公式パッケージ（E09 D13 に沿う。macOS は Network.framework）。2026-12-04 の方針で、このリポジトリの範囲の外（2026-12-09 に rejected） |
| 機能 | M15 | `.app` バンドルの生成（`--emit app`）と `[macos]` の manifest（Info.plist・アイコン・資源・同梱）、`.dSYM`、`Env.executable_path` |
| 機能 | M16 | Developer ID 署名・hardened runtime・公証（`tsuzuri notarize`）と、生成コードの硬化の記録（W30 の macOS 版） |
| 機能 | M17 | 最低 OS 版の指定（`[macos] min_version`）と弱い import（`@weak`）。今の既定の native ビルドの最低 OS 版はビルド機の版（実測で 27.2）になる |
| 機能 | M18 | Intel Mac（`x86_64-apple-darwin`）と Universal 2。d719cf68 の「5 つのプラットフォーム」の方針の改訂が要る。D-67 の分岐 3 で方針を改めないと決めたので、着手しない（2026-12-09 に rejected） |
| 機能 | M20 | macOS の framework のリンク入力（`--framework`・`-F`・`--rpath`・`[native] frameworks`・`@link(framework = ...)`）。今は SDK の `.tbd` を `--link` に渡す回避策（文書にない使い方で、Apple の ld だけが読める）しかない。NC12 の `-framework Accelerate` の前提もこれで満たす |
| 機能 | M23 | Objective-C の物体の出力引数（`NSError **` を `ref mut Maybe<C>` で受ける）と弱い参照（`ObjC.Weak<C>`）。今は `ref mut i64` で受けて retain を手で書くしかなく、retain せずにプールの後で読むと解放後の使用になる（exit 139）。W13 の `ref mut` で `objc_initWeak` を呼ぶと、libobjc に登録される場所が copy-in/copy-out の一時の領域になり、後の読み出しで libobjc が落ちる（exit 139） |
| 改善 | M10 | tzroutine と `main` の autorelease pool（`ObjC.with_autorelease_pool`）。起票時はプールのない tzroutine で autorelease した物体が漏れた（200 万個で maxrss が 5.6 MiB から 51.8 MiB。Foundation をリンクした `-O3`）。2026-11-29 に完了した（Phase 1・2） |
| 改善 | M19 | Finder から起動した GUI では標準エラーが `/dev/null` で、トラップとランタイムの報告が消える。標準エラーが閉じているか `/dev/null` のときだけ、unified logging（`os_log`）へ送る |

### 進め方

- **最初に（承認なしで始められる）**: M21・M22（修正。どちらも P1・S で互いに独立）と M08（文書と `E1013` の文の修正。W28 と同じ段落を触るので、後に入るほうが文を合わせる）。M22 は、属性を足す M01・M17・M20 の Phase 2・W16・W17 より先にマージする（後になった場合は、M22 が先読みの一覧に足された分を消す）。
- **承認**: D-67 の分岐 1〜7 は承認済み（2026-11-26）。D-53・D-55 の登録と、分岐ではない「要承認」の決定は、各チケットの「承認」の行のとおりまだ決まっていない。承認が記録されるまで、該当する Phase に着手しない（GUIDE §0 の 1）。
- **分岐 1 に依らない土台（分岐 1 の承認は要らない。要る承認は各チケットの「承認」の行）**: M20 の Phase 1（framework のリンク入力。Phase 2 の `@link(framework = ...)` は人間が求め、W17 が done のとき）、M17（最低 OS 版と `@weak`。既定の版は分岐 6）、M06 の Phase 1（データシンボル。Phase 2 の `ZUtf8String` は人間が求めたとき）、M09 の Phase 1（`MainThread.post`。M08 の後が望ましい）。この 4 つに強い依存はなく、ObjC の型と並行して進められる（M17 の `@weak` のデータシンボルとクラスの段は、M06・M01 と後に入るほうが足す）。
- **配布**: M17 → M15 → M16 の順（`[macos]` の節は先に入ったほうが作る）。M15 はリンク行に rpath を足さないので、`embed` した dylib を rpath で読ませる E2E の段だけを M20 の後に足す。M19 は独立（分岐 7 は承認済み）。M15 と M19 は 2026-11-28 に、M16 は 2026-11-29 に完了した（`--emit app` の実行ファイルも M19 の報告の対象。M16 の D3・D4 は委任で決定）。M18 は分岐 3 で方針を改めないと決めたので着手しない（2026-12-09 に rejected）。
- **ObjC の型付きの連携（分岐 1 の X′ の後）**: M01 → M02 → M03 の順。M04 は M01 の後（M02・M03 があれば使う）。M05 は 2026-11-29 に完了した（分岐 2 は承認済み（2026-11-26）。D9 の名前は委任で決定。境界は `noinline` の補助関数に置いた（D11））。M10 は 2026-11-29 に Phase 1・2 を完了した（D3・D4 は委任で決定。`ObjC.with_autorelease_pool`、`@main` のプール、Objective-C のイメージのランタイムが回す実行区間のプール）。M03 の `dealloc`・M05 の例外の境界・M23 の出力引数は、GUIDE D-67 の「委任による決定（2026-11-29、M10）」の契約（retain までをブロッキングの包みの中に置く、区間のプールが呼ぶ `dealloc` は待たない）に従う。M23 は 2026-11-29 に Phase 1（物体の出力引数）・Phase 2（弱い参照）を完了した（D1・D2・D8・D9 と D-55 の登録は委任で決定）。型引数を持つ std の record の仕組み（M04 の D10）は M23 が作った（opt-in の `std/ObjC.tz`。`instance Drop` は置かず、性質と drop は名前で付ける）ので、M04 の `ObjC.Block<F>` はそれを使う。M07 は M23 があれば `NSError **` を写す。
- **構造体の受け渡し**: 分岐 4 は (a) で承認済み（2026-11-26）。W36 の停止条件 S1 の選択（A・B。未決。W21 の出荷により W36 の Phase 1 にも当たる）と W36 の「承認」の行の承認の後に、W36 の Phase 1 → W36 の Phase 2 → M02 の Phase 2（D14）→ M03 の Phase 2（D11）の順。M02・M03 の Phase 2 は、人間が求めたときだけ（分岐 4 が求めたのは W36 の Phase 2）。M02 の Phase 2 が HFA だけを先に扱う (b) は選ばれなかった。
- **メインスレッド**: M09 の Phase 2（`main` の型と効果 `main_thread`）は、D-53 の改訂と D-55 の `main` の承認（M09 の D11・D12）の後で、`extern class main` の段は M01 の後。Phase 3（別のスレッドから引ける預け先。M09 の D16）は M14 の着手より前に決める。M09 は 2026-11-28 に Phase 1〜3 を完了した（D1・D11・D12・D16 は委任で決定。Phase 3 は `Anchor.Shared` と `Anchor.create_shared`・`shared_token`・`read_shared`・`detach_shared`・`release_shared`）。
- **生成器**: M07 は M01・M02・M06 の Phase 1・M20 の Phase 2（と W17）の後で、どれも done。M03・M04・M05・M09・M17・M23 も done なので、写し方をすべて入れる。2026-12-04 に M07 の D2・D6・D9・D14 が承認され、あわせて「Apple の SDK を言語から切り離す」方針が決まった: Tsuzuri 本体に入れるのは M07 の Phase 1 の生成器だけで、生成器は開発者の手元の SDK のヘッダーを clang 経由で読み、SDK もその宣言も同梱しない。起票時の M07 の Phase 2（公式の `apple` パッケージ）と M13・M14 は、言語から独立したライブラリとして別に開発し、このリポジトリの範囲から外した（M13・M14 は 2026-12-09 に rejected。言語側に残る作業はなく、ライブラリの開発で言語に足りないものが見つかれば新しいチケットを起票する）。M07 の旧 Phase 3（ルートが依存の `extern` を信頼する印）は W27 の Phase 3 が作る。W27 の D3・D5・D9 は W27 自身の決定として残る。M07 は 2026-12-05 に Phase 1 を完了した（`extern class` の `@link` は M24、通常の `extern class` の適合の検査の欠落は G63 として起票した）。
- **外側**: M11 は独立（NS02 の後なら `Maybe` を Optional に写せる）。M12 の Phase 1 は独立で、Phase 2 は NC13 の Metal の判断（D2）を見てから。
- **macOS の挙動を変える PR には `ci:full` を付ける**（`targets.yml` は main への merge の後と `ci:full` でだけ動く）。GUI の E2E は headless（Prohibited か Accessory のポリシー、alphaValue 0、時間制限）で走らせ、残ったプロセスがないことを確かめる。Apple の ld と同梱ツールチェーン（macOS の最終リンクは同梱 LLD、再配置可能リンクは zig）の両方でリンクを確かめる。

```mermaid
graph LR
  M22 -.-> M01
  M20 -.-> M01
  M01 --> M02
  W36 -.->|Phase 2| M02
  M02 --> M03
  W36 -.->|Phase 2| M03
  M09 -.-> M03
  M01 --> M04
  M02 -.-> M04
  M03 -.-> M04
  M09 -.-> M04
  M02 --> M05
  M01 -.-> M06
  NS07 -.-> M06
  M01 --> M07
  M02 --> M07
  M06 --> M07
  M20 --> M07
  W17 --> M07
  M03 -.-> M07
  M04 -.-> M07
  M05 -.-> M07
  M09 -.-> M07
  M17 -.-> M07
  W27 -.-> M07
  W36 -.-> M07
  W28 -.-> M08
  M01 -.-> M09
  M08 -.-> M09
  M01 --> M10
  M02 -.-> M10
  NS02 -.-> M11
  NC13 -.-> M12
  M01 -.-> M12
  M02 -.-> M12
  M15 -.-> M12
  M07 --> M13
  M15 -.-> M13
  M04 -.-> M13
  M09 -.-> M13
  M04 --> M14
  M09 -->|Phase 3| M14
  M20 --> M14
  W17 -.-> M14
  M07 -.-> M14
  M17 -.-> M15
  M20 -.-> M15
  M15 --> M16
  M22 -.-> M17
  M01 -.-> M17
  M06 -.-> M17
  W36 -.-> M18
  M17 -.-> M18
  M02 -.-> M18
  W17 -.->|Phase 2| M20
  M22 -.-> M20
  M01 --> M23
  M02 --> M23
  M23 -.-> M07
```

## 追加チケット（2026-11-28。NC09〜NC11 の作業中に見つけた既存の不具合）

NC09・NC10・NC11 の実装中（PR #153）に見つけ、その PR では書き方を変えて避けた既存の不具合を、`main` の `7252006b` で再現してから起票しました。
どちらも言語の意味を変えず、承認は要りません。再現の手順と結果、原因のコード参照は各チケットの「現状」にあります。

| チケット | 種別 | 概要 |
| --- | --- | --- |
| [G46](_completed/G46-formatter-elif-after-else-less-if.md) | 不具合 | `if`／`elif` の枝の最後の文が `else` のない `if`（`if let` を含む）で、その直後が外側の `elif` だと、`tsuzuri fmt` が `E2000`（`formatter would change program semantics`）でファイル全体を拒否する。直後が `else` なら通る。`else`・`elif` の持ち主の決め方（`Hints::else_owners`）を直す（done） |
| [F16](_completed/F16-unroll-hint-on-loops-llvm-cannot-unroll.md) | 不具合 | 代入が 1 つの `while`、自己末尾呼び出しの reduction、境界検査の残る添字の `for` に `llvm.loop.unroll.enable` が付き、LLVM が展開できないと Clang が `loop not unrolled` を標準エラーへ出す（既定の `-O3` の `build`・`run`。`tsuzuri test --doc std -O3` では 40 行）。ヒントの効果を測り、表引きの整数リダクションにだけ残した（done） |

### 進め方

- G46 と F16 は互いに独立で、順を問わない。
- F16 は計測（手順 1）が先で、その結果でヒントをやめるか条件を狭めるかが決まる（計測の結果、条件を狭めて残した。記録は F16 の「実装記録」と [docs/benchmarks.md](../docs/benchmarks.md#展開ヒントの対象f16)）。
- 同じ作業で見つけたもののうち、Tsuzuri-Reference の網羅検査の未同期（`Linalg` のページ、`Tensor` の 140 関数、`ExternAddr`、`ZUtf8String`、`W1011`、`--framework`・`--rpath`）は、`_features/` のチケットではなく Tsuzuri-Reference の側の作業なので起票していません（Tsuzuri-Reference の PR #5 の説明に一覧があります）。

## 追加チケット（2026-11-29。単一結果の並行ジョブハンドル `Job<'a>`：案 C + `Job<'a>`）

C# の `Task<T>` 相当機能の導入要否とメリット・デメリットの検討、および現行仕様維持案（案 C）での記述対比（HEAD `77689df5`）を経て、利用者の指示「案C + Job<'a> を定義する方向で進めてほしい。実現のための開発チケットを `_features` に作成して。」に基づき、[TZ17](_completed/TZ17-job-handle.md) を起票した。共通の記録は [GUIDE D-68](GUIDE.md#d-68-単一結果の並行ジョブハンドル-jobtz17) にある。

| 種別 | チケット | 概要 | 承認 |
| --- | --- | --- | --- |
| 機能 | [TZ17](_completed/TZ17-job-handle.md) | 言語構文・組み込み関数・C ランタイムを増やさず（案 C）、`Channel`（容量 1）・`SendOnly`・`ReceiveOnly`・`Owned.Function`・`tzroutine` の上に純粋な Tsuzuri で組んだ opt-in 標準モジュール `std/Job.tz`（`Job<'a>`、`Job.spawn`・`wait`・`try_wait`・`into_channel`）を追加する | 承認済み・実装完了（D-68） |

## 追加チケット（2026-11-29。高速・厳密な小数数値基盤：D15〜D17）

「`f32`／`f64` の誤差と `d32`／`d64` の速度低下に対し、高速かつ誤差が生じない小数数値型を実現する 3 つのアプローチ」の検討（HEAD `fc5d77ac`）と、利用者の指示「現実的に「高速＆誤差なし」を実現する3つのアプローチの実装を進めるためのチケットを `_features` に作成してください。なお、1. と 2. は新しいプリミティブ型として実装してください。」に基づき、[D15](_completed/D15-fixed-point-decimal-primitives.md)・[D16](_completed/D16-rational-primitives.md)・[D17](_completed/D17-decimal-bid-fast-path.md) を起票した。共通の記録は [GUIDE D-69](GUIDE.md#d-69-高速厳密な小数数値基盤10進固定小数点プリミティブ有理数プリミティブd32d64-bid-高速化d15d17) にある。

| 種別 | チケット | 概要 | 承認 |
| --- | --- | --- | --- |
| 言語 | [D15](_completed/D15-fixed-point-decimal-primitives.md) | コンパイル時固定スケール $10^{-S}$ を持つ 10進固定小数点プリミティブ型 `fix64<S>`（$0 \le S \le 18$）・`fix128<S>`（$0 \le S \le 38$）と opt-in `std/Fixed.tz`（`div_exact`／`mul_exact`／`rescale_exact` 等・整数スカラー OEI）を導入し、10進表現・加減算誤差ゼロと整数 1 命令・SIMD 速度を両立する | 実装完了（D-69） |
| 言語 | [D16](_completed/D16-rational-primitives.md) | 分子・分母ペアを値型で持つ固定幅有理数プリミティブ型 `r64`・`r128` と opt-in `std/Rational.tz`（連分数近似 `approximate` 等）を導入し、表現非依存の遅延約分インライン経路＋Binary GCD により `1/3` 等の循環小数も含む四則演算の丸め誤差ゼロと高速実行を両立する | 実装完了（D-69） |
| 性能 | [D17](_completed/D17-decimal-bid-fast-path.md) | 既存の `d32`／`d64` の演算・比較・`Math`・`Hash`・変換・表示解析を、`alloca` ポインタ渡しと 5.6 KB 多倍長配列 `tzrt_big` 経由から SSA 値渡し（`i32`／`i64`）＋`u64`／`u128` レジスタ完結の `@tz_bid32_*`／`@tz_bid64_*` へ置き換え、全ビット一致を維持したまま高速化する | 実装完了 |

### 進め方

- **独立並行着手可**: `D15`・`D16`・`D17` の 3 件は互いに独立して着手・マージできる。
- **承認不要の先行施策**: `D17` は言語構文・型・ビット意味論を一切変えないため、直ちに Phase 1 から進められる。
- **相互変換の合流**: `D15`（`fix64<S>`／`fix128<S>`）と `D16`（`r64`／`r128`）の間の直接 `as` キャストは、両方のうち後からマージされる側が接続する。

## 追加チケット（2026-12-02。`G42` 実証開発に基づく開発プロセス・CI 高速化：G48〜G50）

開発プロセス高速化（PR `#172`）完了後の実証実装（PR `#176`、`G42`、HEAD `46b84be2`）および同時期の PR `#174`・`#175` の実測分析から特定された残存ボトルネックを解消するため、[G48](_completed/G48-repo-kb-bug-ticket-roles.md)・[G49](_completed/G49-vscode-ci-toolchain-cache-and-fastpath.md)・[G50](_completed/G50-pr-review-convergence-and-local-gate.md) を起票した。3 件とも言語仕様・コンパイラ生成物を変更しない内部改善であり、承認不要で互いに独立に着手できる。

| 種別 | チケット | 概要 | 承認 |
| --- | --- | --- | --- |
| ツール | [G48](_completed/G48-repo-kb-bug-ticket-roles.md) | `scripts/repo-kb/tickets.mjs` の役割分類と `brief.mjs` の抽出対象を拡張し、不具合調査チケットの見出し（`観測`・`原因`・`仮説`・`進め方`・`直し方`）を `brief` 1 回で取得可能にする | 不要 |
| CI 基盤 | [G49](_completed/G49-vscode-ci-toolchain-cache-and-fastpath.md) | `src/**` 等が不変な `vsc/**` 変更 PR で `vscode.yml` が厳密入力ハッシュ一致のコンパイラバイナリキャッシュを再利用できるようにし、`ci.yml` のワークフローパストリガーを `.github/workflows/ci.yml` に適正化する | 不要 |
| プロセス | [G50](_completed/G50-pr-review-convergence-and-local-gate.md) | `.github/copilot-instructions.md` によるレビュー判定基準の明文化、PR 前ローカル一括検査 `scripts/check-pr-ready.mjs`、および `dev-velocity-audit` の PR レビュー回数監視を整備し、Copilot レビュー反復を 1〜3 回以内に収束させる | 不要 |

## 追加チケット（2026-12-11。Linux kernel coding style 準拠と標準ライブラリ関数名のシンプル化：KS01〜KS06）

Linux kernel coding style（v4.10 全20章）との照合調査および「標準ライブラリの関数名を `printf` のように極力シンプル・非説明的にし、`Dir.make` のようにモジュール名と意味が重複しない名称にする」設計決定（HEAD `434b917f`）に基づき、[KS01](_completed/KS01-linux-kernel-coding-style-docs-and-guide.md)〜[KS06](_completed/KS06-io-and-unqualified-builtins-simple-names.md) を起票した。共通の記録は [GUIDE D-70](GUIDE.md#d-70-linux-kernel-coding-style-準拠と標準ライブラリ関数名のシンプル化重複排除ks01ks06) にあり、標準ライブラリ公開 API の改名は `docs/stability.md` の「既知の例外」として承認済みである。

| 種別 | チケット | 概要 | 承認 |
| --- | --- | --- | --- |
| 文書 | [KS01](_completed/KS01-linux-kernel-coding-style-docs-and-guide.md) | Ch.1 案1（4スペース・ネスト3段以内・`match`/`\|` 同列・1行1文）、Ch.2（80桁基準・文字列非分割）、Ch.3（`def ... = \x ->` 一本化）、Ch.12（`const` は `UPPER_SNAKE_CASE`・整数型名維持）、および命名2大原則を `docs/language.md`・`guide/`・`AGENTS.md`・`README.md` に明文化 | 実装完了（D-70） |
| 整理 | [KS02](_completed/KS02-std-formatting-and-style-normalization.md) | 公開 API 不変のまま、`std/` のタブ 24 ファイル＋混在 1 ファイルを `tsuzuri fmt` で 4 スペース統一し、全 `private const` 78 個の `UPPER_SNAKE_CASE` 化と `def`+`fn` 分離記法の一体記法化を実施 | 実装完了（D-70） |
| API | [KS03](_completed/KS03-std-sys-and-char-simple-names.md) | 汎用改名診断 `E1040`（`renamed_std_function`）＋ `tsuzuri fix` を整備し、内部フックなしの 7 モジュール（`Dir.make`/`rm`/`ls`, `File.stat`/`lstat`/`rm`, `Path.base`/`up`/`ext`, `Env.cwd`/`exe`/`os`, `Time.mono`/`unix`/`msleep`, `Char`/`Utf8Char` の `is_alpha` 等 32 関数）をシンプル化 | 実装完了（D-70） |
| API | [KS04](_completed/KS04-std-core-text-and-bytes-simple-names.md) | `Maybe`/`Result`（`or`, `or_fn`, `is_err`, `err`, `map_err`）、`String`/`Utf8String`/`ZString`/`ZUtf8String`（`len`, `of_u16`, `str` 等）、`Bytes`/`SmallBytes`/`ByteWriter`/`BufIo`/`Json` から `_byte`・`_ascii`・`write_`・`_buf` 等の重複と説明語を除去 | 実装完了（D-70） |
| API | [KS05](_completed/KS05-std-collections-numeric-and-ffi-simple-names.md) | コレクション共通語彙（`len`, `cap`, `with_cap`, `grow`, `shrink`, `bsearch`, `rsort`, `all`, `each`, `has`, `*_mut`）への統一と、`PriorityQueue.push`/`pop`、`Fft.fwd`/`inv`、`MatrixView.of`、`TensorCodec`/`TensorIO`（`*_st`, `mmap_*`）、`ObjC`（`pool`, `call`, `load`）の重複解消 | 実装完了（D-70） |
| API | [KS06](_completed/KS06-io-and-unqualified-builtins-simple-names.md) | `IO` の入出力 10 関数（`print`/`puts`/`eprint`/`eputs`/`gets` と `try_` 版）および無修飾組み込み 4 関数（`strdup`, `str`, `int`, `flt`、`renamed_builtin`）を C 風語彙へ統一（WASM/C ホスト ABI `tsuzuri_io.*` は維持） | 実装完了（D-70） |

### 進め方

- **先行・並行着手可（非破壊）**: `KS01`（文書・ガイド）と `KS02`（`std/` フォーマット・内部定数正規化）は公開 API を一切変えず、互いに独立に着手できる。
- **段階的 API 改名（1 Wave = 1 PR またはトレイン 1 コミット）**: コンフリクトとレビュー負荷を抑えるため `KS02` → `KS03` → `KS04` → `KS05` → `KS06` の順に進め、各段階で `tsuzuri fix` によりリポジトリ内の全呼び出しと `Tsuzuri-Reference` を同期する。

```mermaid
graph LR
  KS01 -.-> KS02
  KS02 --> KS03
  KS03 --> KS04
  KS04 --> KS05
  KS05 --> KS06
```

## 追加チケット（2026-12-14。リリースビルド時間とバイナリサイズの調査で見つけた既存の問題）

`benchmarks/results.md` のリリースビルド時間とバイナリサイズを C・C++・Go に近づける改善案を調べる中で、改善案とは別に、`main` にすでにある問題を 6 つ見つけました。利用者の指示「調査中に見つかった既存の問題について、`_features/` に修正のためのチケットを作成して」に基づき、HEAD `81f331fe` で再現してから起票しました。各チケットの事実・再現・書式は、起票した担当とは別の担当が確かめ直しています。どれも言語の意味を変えず、承認は要りません。再現の手順と結果、原因のコード参照は各チケットの「現状」にあります。

| チケット | 種別 | 概要 |
| --- | --- | --- |
| [GA14](_completed/GA14-benchmark-docs-label-no-cache-builds-as-first-builds.md) | 文書 | `docs/benchmarks.md`・`benchmarks/results.md`・`benchmarks/results.html` が、`--no-cache`（ランタイムをモジュールに埋め込む、既定でない経路）で測った Tsuzuri のビルド時間を「初回」「コールド」と表示している。既定の経路を空の cache から始めるビルドは、手元の計測でこの値の約 1.7〜2.1 倍（`-O0`）、約 1.5 倍（`-O3`）かかった。`docs/benchmarks.md` の手書きのビルド比較表は、`results.md` と値が食い違う。名前と計測条件の注記を直し、手書きの表を `results.md` へのリンクに置き換える |
| [GA15](_completed/GA15-macos-bundled-zig-link-leaves-relocated-constants-writable.md) | セキュリティ（多層防御） | VSIX の同梱ツールチェーン（zig cc）でリンクした macOS の実行ファイルでは、関数ポインタを持つクロージャの記述子 `_tz.desc.*` と C ランタイムのポインタの表が、実行中ずっと書き込める `__DATA,__const` に残る。Apple ld でリンクすると、fixup の後に読み取り専用になる `__DATA_CONST` に入り、書き込むと SIGBUS になる。Mach-O のときだけ、再配置の要る定数に `section "__DATA_CONST,__const"` を付け、同梱構成も検査する |
| [GA16](_completed/GA16-macos-bundled-toolchain-executables-keep-extra-data-page.md) | 性能（サイズ） | 同梱ツールチェーンの zig 0.16 のリンカーは古い形式の遅延バインドを使い、`__DATA,__data` に `dyld_private` を置く。そのため小さな実行ファイルが開発構成より 16 KiB 大きく（`examples/hello` の `-O3` で 34,776 B に対し 51,368 B）、PM17 のサイズ削減が VSIX の利用者に届いていない。同梱構成のサイズ計測を足し、Mach-O の最終リンクを同梱の LLD（`-fixup_chains`）へ切り替える |
| [GA17](_completed/GA17-macos-xcrun-shim-tool-memo-ignores-selected-clang.md) | 不具合（キャッシュの正しさ） | macOS の xcrun のシム `/usr/bin/clang` のツール識別のメモ（PB18）は、シムの stat だけを署名にする。そのため `xcode-select -s` や Command Line Tools・Xcode の更新で走る Clang が変わっても、古い識別のままビルド・ランタイム・codegen unit のキャッシュを再利用する。xcrun の選択の入力をメモの署名に加え、実体を `xcrun --find` で確かめ直し、`TOOLCHAINS` は設定されたときだけキーに入れる |
| [GA18](_completed/GA18-cache-lock-left-by-interrupted-store-blocks-key-for-thirty-days.md) | 不具合（性能の劣化） | キャッシュの保存中に Ctrl-C や SIGKILL でプロセスが終わると `.lock-<key>` が残り、そのキーは警告なしに少なくとも 30 日保存されず、ビルドのたびにコンパイルし直される。10 分より古いロックを取り除いて保存を 1 回やり直し、`evict` でも消す |
| [GA19](_completed/GA19-runtime-ir-generator-clang-version-not-pinned.md) | 再現性 | ランタイム IR の生成スクリプト（`generate.py`・`generate_math.py`）は clang の版を固定も検査もしない。文書の手順（Apple Clang 21）どおりに作り直すと、本来の変更と無関係な数万行の差分が出る。コミット済みの `math.ll` には、2 つの clang の出力が混ざっている。版を 22.1.8 に固定して検査し、出力を正規化し、`--check` を足して、`math.ll` を一度作り直す |

### 進め方

- 6 件は、性能改善計画（改訂 2）の Wave に入りました（[_perfs/README.md](../_perfs/README.md) の第6フェーズ）。GA14 は Wave 0（親 PW00。GA14 → PX05 → PX06 の順）、GA15〜GA19 は Wave 1（親 PW01。PW00 に依存する）の子チケットで、着手の順序は依存で決まります。優先度は、GA14・GA15・GA17 が P2、GA16・GA18・GA19 が P3 です。
- GA15 と GA16 は、どちらも同梱ツールチェーンの macOS のリンクに関わります。GA16 の既定案（同梱の LLD での最終リンク）は GA15 の置き場所も Apple ld と同じにしますが、GA15 はリンカーに頼らずコード生成で直すので、GA16 を待ちません（GA15 の D1）。
- GA17 と GA18 は、どちらも `src/cache.rs` を変えます。Wave 1 のトレインでは、PM23・PM22・GA15・PB51・GA16 と同じレーンで順に進めます（PW01 の設計のレーン A）。
- GA14 は `docs/benchmarks.md`（共有の合成ホットスポット）を変えます。バッチトレインの並列のレーンでは編集せず、Wave 0 の統合したブランチで直します（PW00 の設計、G70）。
- GA19 の `math.ll` の作り直しは、版の固定と検査とは別のコミットにします（GA19 の D2）。

### 委任で決定したこと（2026-12-14）

起票の際に選んだ既定案は、理由とともに各チケットの「決定事項」に書きました。

- GA14 の D1・D2: 手書きの表をリンクに置き換える。既定の経路の初回ビルドの値を計測して載せることは、計測の手順の見直し（PX05。Wave 0）で扱う。
- GA15 の D1・D2: GA16 を待たずコード生成で直す。優先度は P2。
- GA16 の D1〜D3: 同梱の LLD で最終リンクする。計測は `targets.yml` の darwin-arm64 の `strings-tools` の job で走らせる（D2 は PR のレビューで改めた）。GA15 とは独立に進める。
- GA17 の D1・D2: `TOOLCHAINS` は設定されたときだけキーに入れる。キャッシュの形式の番号は上げない。
- GA18 の D1: ロックの年齢で判定し、閾値は 10 分。
- GA19 の D1・D2: clang 22.1.8 に固定する。`math.ll` の作り直しを含める。

## 追加チケット（2026-12-14〜15。性能改善計画（改訂 2）の起票中の検証で見つけた既存の問題：GA20〜GA26）

性能改善計画（改訂 2）の検証と、その施策を起票する中で、`main` にすでにある問題を 7 つ見つけ、HEAD で再現してから起票しました（GA20・GA21 は計画書の発見事項 F-4・F-9 を起点にし、GA22〜GA26 は起票時の検証で見つけた）。どれも承認は要りません。文書だけを直す GA20・GA21 と、後の Wave の前提になる GA22〜GA24 は、性能の Wave 0（親 [PW00](../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md)）が束ねます（[_perfs/README.md](../_perfs/README.md) の第6フェーズ。PW00 の D2）。前の節の GA14 も Wave 0 に、GA15〜GA19 は Wave 1（親 [PW01](../_perfs/_completed/PW01-wave1-approval-free-p0-measures.md)）に入れました。GA25 は最優先の不具合として Wave の外で先に直し、GA26 も Wave の外です。

| チケット | 種別 | 概要 |
| --- | --- | --- |
| [GA20](_completed/GA20-tensorio-docs-use-pre-ks05-open-mmap-names.md) | 文書 | このリポジトリの文書（`docs/language/*.md`・`docs/architecture/*.md`・`README.md`・`spec/rules/STD.md`）と std・コードのコメントに、KS04〜KS06 で改名する前の関数名が残っている（`TensorIO.open_mmap_*`、`Fft` の節など） |
| [GA21](_completed/GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md) | 文書 | 言語仕様の PB15 の説明と `README.md` の CLI の表が `--lto full` を既定と書いているが、system clang の構成では 192 KiB 以上の IR を自動で ThinLTO にする（PB43）。Tsuzuri-Reference のキャッシュの表に `thinlto/` がない |
| [GA22](_completed/GA22-reference-not-synced-with-ks03-ks06-renames.md) | 文書 | Tsuzuri-Reference が KS03〜KS06 の改名に追従しておらず、コード例 244 件が `tsuzuri check` に失敗する |
| [GA23](_completed/GA23-macos-file-io-over-int-max-fails-with-einval.md) | 不具合 | macOS で、2 GiB 前後以上のファイルの読み込みと書き込みが EINVAL（os error 22）で失敗する。`File.write_all` は元の内容を消してから失敗する |
| [GA24](_completed/GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md) | CI | `tests/cpu_kernels.mjs`・`tests/cpu_dispatch.mjs`・`tests/stack_overflow.mjs`・`tests/bindings.mjs` を、どのワークフローも走らせない |
| [GA25](_completed/GA25-parallel-top-level-value-crashes-with-sigbus-on-apple-clang.md) | 不具合（最優先） | macOS arm64 の Apple clang 21 で、`Parallel.*` か spawn（`tzroutine { }` など）をどこか（呼ばれない `def` も含む）に持つプログラムのトップレベルのコードが、spawn に届かずに整数・文字・浮動小数点の値で終わると、`-O1` 以上の実行ファイルが SIGBUS で落ちる（PR36 からの退行。Tsuzuri-Reference の導入の例も落ちる） |
| [GA26](_completed/GA26-repo-kb-files-cell-ignores-html-and-part-paths.md) | ツール | `repo-kb` が「主な影響ファイル」の `.html`・`.part` などのパスを読まず、それらのファイルがバッチトレインのレーンの計算と `files` の照会から漏れる |

## 追加チケット（2026-12-16。単一ファイルライブラリパッケージ `.tzlib` とパッケージ系列別アイソレーション：E28〜E30）

ソースパッケージ方式の全機能（ジェネリクス・`.tt` 型クラス・`.tc` コンピュテーション式・`const def`・所有権/借用・`[capabilities]`・マルチターゲット出力）を 100% 維持したまま単一ファイル `.tzlib` としてライブラリを配布・利用でき、かつ複数の `.tzlib` が共通依存ライブラリの異なるバージョンを参照するダイヤモンド依存を安全に解決するための 3 チケットを起票した（HEAD `df74416d`）。共通の設計決定は [GUIDE D-73](GUIDE.md#d-73-単一ファイルライブラリパッケージ-tzlib-とパッケージ系列別アイソレーションe28e30) にある。

| 種別 | チケット | 概要 | 承認 |
| --- | --- | --- | --- |
| 機能 | [E28](_completed/E28-tzlib-portable-package-archive.md) | **案A（正規化ソースアーカイブ型 Thin `.tzlib`）**: `tsuzuri build --emit tzlib` による検証済み単一ファイルアーカイブ生成（依存先を同梱しない Thin 原則・CRLF 正規化・二重 SHA-256 検証）、`path = ".../*.tzlib"` ローカル依存、および `check` / `api-diff` / `doc` / `audit` の単体 `.tzlib` 対応 | 確定（D-73） |
| 機能 | [E29](_completed/E29-tzlib-distribution-registry-and-mvs.md) | **リモート／レジストリ配布＋MVS 単一バージョン解決**: `{ tzlib = "https://...", sha256 = "..." }` 取得、レジストリ `.tzlib` エントリと `publish --tzlib-url`、および複数 `.tzlib` 間の互換バージョン要求を MVS で単一の最新版へ統合（オフライン `vendor/*.tzlib` 束ねを含む） | 確定（D-73） |
| 言語・パッケージ | [E30](_completed/E30-package-series-isolation-and-scoped-deps.md) | **解決策 2（パッケージ系列別アイソレーション）**: `(name, Version::series())` 単位での複数メジャーバージョン同時ロード（`1.x` と `2.x` 共存）、重複名前空間の内部キー分離、直接依存スコープによる名前空間・無修飾探索隔離、パッケージ単位オーファン規則（`E1016`）、および異バージョン同名型の版番号付き `E1003` 診断 | 確定（D-73） |

### 進め方

- `src/package.rs`・`src/fetch.rs`・`src/driver/project.rs` を共有するため、`E28` → `E29` → `E30` の順に 1 チケットずつ実装・検証する。
- 単一系列のみの既存プロジェクトでは生成 LLVM IR と既存 `Tsuzuri.lock`（`format: 1` / `2`）を 1 byte も変えないことを全段で維持する。
- 2026-12-17 に、3 件を Wave 5（親 [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）の子チケットにした。着手は [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、`E31`・`E32` と同じ 1 本のバッチトレイン PR の中で、`E28` → `E29` → `E30` → `E31` → `E32` の順にコミットする。`E30` が Wave 4 の子チケットと `src/check.rs`・`src/llvm.rs` を共有するので、3 件とも `PW04` に依存させた。
- 3 件とも Wave 5 で完了した（2026-12-17。Wave 5 の記録は `PW05` の「完了の記録（2026-12-18）」）。

```mermaid
graph LR
  PW04 --> E28
  PW04 --> E29
  PW04 --> E30
  E04 --> E28
  E10 --> E28
  E15 --> E28
  E28 --> E29
  E10 --> E29
  E28 --> E30
  E29 --> E30
  E15 --> E30
```

## 追加チケット（2026-12-16。ターゲット別ソース選択と条件付きコンパイル属性：E31〜E32）

UI フレームワーク `akari` などのマルチプラットフォーム開発で、大規模な OS バックエンドディレクトリ（`MacOS/`・`Windows/`・`Linux/`）の分離と共通モジュール内の局所的な OS 切替を単一パッケージ・単一 `.tzlib` 内で両立させるための 2 チケットを起票した（HEAD `877dc284`）。共通の設計決定は [GUIDE D-74](GUIDE.md#d-74-ターゲット別ソース選択と条件付きコンパイル属性e31e32) にある。

| 種別 | チケット | 概要 | 承認 |
| --- | --- | --- | --- |
| パッケージ・CLI | [E31](_completed/E31-manifest-target-sources-and-check-target.md) | **ターゲット別ディレクトリ選択・除外フォルダ指定 `[sources]` と `check` / `audit` の `--target` 対応**: `common = ["*"]`（または `common` 省略）からの他 OS ディレクトリ自動除外、`excludes` による内部ドキュメント・サンプル等のフォルダ一貫除外（走査スキップ・展開後不在許容）、全依存パッケージへの一括適用、ディレクトリ実在・大文字小文字一致・親子ネスト禁止検査、`tsuzuri check --target` 追加、および `fmt` / `content_sha256` / `.tzlib` / Git 依存 / `audit` の全ターゲット和集合（`AllTargets`）対応 | 確定（D-74） |
| 言語・フロントエンド | [E32](_completed/E32-cfg-conditional-compilation-attribute.md) | **トップレベル宣言の `@cfg(...)` 属性**: 全分岐パース＋型検査前フィルタ方式による宣言単位のターゲット切替（`os`・`arch`・`family`・`all` / `any` / `not`、未知キー・未知値の即時 `E0002` 拒否）、`TZFRONT` 構文キャッシュ共有、`tsuzuri fmt` 整形保持、および非アクティブ分岐の `extern` 監査統合 | 確定（D-74） |

### 進め方

- `TargetProfile`・`tsuzuri check --target`・ターゲット別解析キャッシュキー・非アクティブ `extern` 監査基盤を共有するため、`E31` → `E32` の順に実装・検証する。
- `[sources]` および `@cfg` を使用しない既存プロジェクトでは生成 LLVM IR・診断出力・キャッシュ動作を 1 byte も変えないことを維持する。
- 2026-12-17 に、2 件を Wave 5（親 [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）の子チケットにした。着手は [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) の完了の後で、`E28`〜`E30` の後にコミットする（`E31` の依存に弱い依存 `(E30)` を足した）。同じ日に、2 件に「ドキュメント」「決定事項」「受け入れ条件」「落とし穴」「対象外」の節を足した。内容は GUIDE D-74 と 2 件の既存の節をもとにしていて、新しい仕様は足していない。
- 2 件とも Wave 5 で完了した（2026-12-17。Wave 5 の記録は `PW05` の「完了の記録（2026-12-18）」）。

```mermaid
graph LR
  PW04 --> E31
  PW04 --> E32
  E04 --> E31
  E15 --> E31
  G15 --> E31
  E28 -.-> E31
  E30 -.-> E31
  E31 --> E32
  G15 --> E32
```

## 追加チケット（2026-12-17。関数型と手続型の書き方の対を測る調査で見つけた既存の問題：GA27〜GA35）

同じ処理を手続型と関数型の書き方で書いた対を測る調査（性能の Wave 7。親 [PW07](../_perfs/_completed/PW07-wave7-general-mechanisms-for-functional-style-parity.md)）と、その起票の中で、`main` にすでにある問題を 9 つ見つけ、HEAD `83f62df9` で再現してから起票しました。2026-12-17 に、9 件を Wave 8（親 [PW08](../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)）の子チケットにしました（利用者の指示）。2026-12-18 に、9 件とも Wave 8 のトレインで完了しました（`PW08` の「完了の記録」）。実装とレビューで見つけた問題は、Wave 10（親 [PW10](../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md)）の GA44〜GA55 にしました。

- GA27〜GA29 は、原因をソースで確かめ、修正の設計まで書いてあります。
- GA30 は、再現と原因を確かめました。修正の仕様は、性能の [PR69](../_perfs/_completed/PR69-self-tail-loop-normalization-before-analyses.md) の Phase 1 に置いてあります。
- GA31〜GA35 は、再現と範囲を記録し、原因の特定を手順 1 に置いています（[G99](_completed/G99-generic-call-result-as-ref-argument-fails-with-e1003.md) と同じ形）。

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [GA27](_completed/GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md) | 不具合（借用検査・std） | 借用を持つ反復子（`Iter.slice`、行・区切りの反復子）にアダプタを重ねると、std の行で `E1014`・`E1013` になる。`Iter.filter` は `Iter.count` でも通らない。アダプタ越しに要素を保持する `last`・`find`・`nth`・`to_vec`・`to_array` も通らない | 不要（Phase 2 は、PR の前に健全性の独立したレビューを受ける） |
| [GA28](_completed/GA28-macos-realloc-doubling-retains-freed-large-blocks.md) | 不具合（ランタイム） | macOS で、`Vec` などを再確保の 2 倍の伸長で約 6 MiB 以上にしてから解放すると、そのメモリがプロセスに残り続ける。libc の `realloc` の挙動で、C だけのプログラムでも再現する | 不要 |
| [GA29](_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md) | 不具合（型検査） | 型を書かずに `let` で束縛したラムダ式を `Array.map`・`List.map`・`fold` などへ渡すと、`E1003` になるか、結果の型に `ref` が入る。同じラムダ式を直接書くと通る | D2 だけ要承認（今受理されるプログラムの型が変わる） |
| [GA30](_completed/GA30-capturing-let-rec-first-round-drops-last.md) | 不具合（コード生成） | 捕捉を持つローカルな `let rec` を、定義した本体から呼ぶと、1 反復目のローカルだけが再帰の最後に解放される | 不要 |
| [GA31](_completed/GA31-inline-partial-application-as-read-callback-fails-with-e1003.md) | 不具合（型検査） | `Array.map (add 3) xs` のように、部分適用を引数に直接書くと `E1003` になる。`let` に束縛するか、ラムダ式で包むと通る | 不要 |
| [GA32](_completed/GA32-two-parameter-lambda-calling-debug-print-fails-with-e1015.md) | 不具合（型検査） | 引数を 2 つ取るラムダ式の本体で `Debug.print` に式を渡すと、`E1015` になる | 不要 |
| [GA33](_completed/GA33-iter-zip-as-direct-argument-fails-with-e1005.md) | 不具合（型推論） | `Iter.count (Iter.zip (Iter.range 0 4) (Iter.range 0 3))` のように、`Iter.zip` を別の関数の引数に直接書くと `E1005` になる | 不要 |
| [GA34](_completed/GA34-pipeline-lambda-parameter-not-inferred-from-left-operand.md) | 不具合（型推論） | パイプラインの右辺の関数に渡すラムダ式で、仮引数の型が左辺から決まらず、`deref` が `E1005` になる。直接の呼び出しの形は通る | 不要 |
| [GA35](_completed/GA35-class-method-call-result-holds-all-argument-borrows-before-specialization.md) | 不具合（借用検査） | 総称でない関数で `Iterator.next` を直接呼んだ結果が、すべての引数の借用を持ち、参照の要素を 2 つ同時に使うと `E1014` になる | 不要の見込み（PR の前に健全性の独立したレビューを受ける） |

### 進め方

- Wave 8 のトレインは 1 本にしました（`PW08` の D4）。並列のレーンは、型推論の GA29 → GA31 → GA34、GA33、GA32、実行時の GA28、コード生成の GA30、借用検査の GA27 → GA35 です（`PW08` の D3）。9 件は完了済みの [PW04](../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md) に依存し、Wave 5〜7 の完了を待たずに着手できます。`PW07` に依存させると、`PR71` → `GA27` の依存と循環します（`PW08` の D2）。
- GA27 の Phase 1・2 は、性能の [PR71](../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) の前提です。Phase 1（std の `Filter.next`・`FilterMap.next` の書き直し）は、単独で先に入れられます。
- GA28 は、ほかのチケットから独立しています。直るまで、macOS の最大 RSS の比較（性能の `PX07`・`PX08`）は、くり返しの回数をそろえて行います。
- GA29 と GA31 は、同じ関数（コールバックの規約の変換）を変える見込みなので、GA29 → GA31 の順に進めます。
- GA30 は、PR69 の D2 の変更だけを単独の PR にして、先に直せます。
- GA32〜GA35 は、互いに独立しています。GA35 は GA27 と同じファイル（`src/ownership/checker_body.rs`）を変えるので、GA27 の後に着手します。

## 追加チケット（2026-12-17〜18。Wave 5（PW05）の実装とレビューで見つけた問題：GA36〜GA43・E33〜E38）

Wave 5（親 [PW05](../_perfs/_completed/PW05-wave5-package-distribution-and-target-conditional-sources.md)）の E28〜E31 の実装と、独立したレビュー・GitHub Copilot のレビューの中で、直さずに残した問題を 12 件起票しました。2026-12-18 に、E32 の統合で残した `@cfg` の項目を E37 として足し、知識グラフの 2 項目を GA43 に足しました。同じ日に、トレインの統合のレビューで見つけた `api-diff`・`doc` のターゲットの問題を E38 として足しました。どれも `main` の release のコンパイラ（HEAD `f934cba6` とコンパイラのソースが同じ）か、Wave 5 のトレインの dev ビルドで再現するか、そのコードを読んで確かめています。GA36・GA37 は Wave 5 より前からある問題で、ほかは Wave 5 の残りです。同じ調べで見つけたビルド速度の問題 1 件は、[_perfs/README.md](../_perfs/README.md) の PB52 にあります。13 件と、2026-12-18 に足した E37・E38 を、Wave 9（親 [PW09](../_perfs/_completed/PW09-wave9-follow-ups-from-the-wave5-implementation-and-reviews.md)）の子チケットにしました（利用者の指示）。

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [GA36](_completed/GA36-watch-runs-twice-for-a-manifest-project-given-by-a-relative-path.md) | 不具合（`watch`） | マニフェストのあるプロジェクトを相対パス（Windows では `\\?\` のない絶対パスでも）で `tsuzuri watch` に渡すと、起動の約 1 秒後に変更のない 2 回目の実行が始まる | 不要 |
| [GA37](_completed/GA37-check-audit-and-fix-refuse-a-library-directory-without-main.md) | 不具合（CLI） | `Main.tz` のないライブラリのディレクトリの `check`・`audit`・`fix` が `E2001` になる | 不要 |
| [GA38](_completed/GA38-fmt-and-package-hash-walks-ignore-nested-package-roots.md) | 不具合（`fmt`） | `[sources]` のあるパッケージの `fmt` が、中の「path 依存の path 依存」のファイルを整形する。内容のハッシュの走査も同じ規則から外れている（今の規則では違いが見えない） | 不要 |
| [GA39](_completed/GA39-watch-ignores-tzlib-inputs-and-reads-every-manifest-at-each-scan.md) | 不具合（`watch`） | `.tzlib` の入力と依存を監視しない。1 秒ごとの走査が、すべてのマニフェストを開いて解析する | 不要 |
| [GA40](_completed/GA40-standalone-tzlib-cannot-get-a-lockfile-and-input-messages.md) | 不具合（CLI） | 版の要求を持つ `.tzlib` の lockfile を作る手段がない。`lockfile_missing` と `.tzlib` の入力の `E2000` の文が誤り | 不要 |
| [GA41](_completed/GA41-tzlib-download-limit-depends-on-curl-and-fetch-has-no-time-limit.md) | 不具合（取得） | `.tzlib` の取得の 64 MiB の上限が、curl 8.4.0 より前では `Content-Length` のない応答に効かない。取得に時間の上限がない | 不要 |
| [GA42](_completed/GA42-tool-outputs-show-instance-segments-of-coexisting-series.md) | 不具合（ツールの出力） | 系列のセグメントが知識グラフ・`tsuzuri doc`・`-g`・MCP に出て、知識グラフの brief が 2 つの系列をまとめる。依存パッケージの `export def` が `"export": true` | 不要 |
| [GA43](_completed/GA43-build-and-test-for-another-target-rewrite-the-knowledge-graph.md) | 不具合（知識グラフ） | ホストと違うターゲットの `build`・`test` が、知識グラフをそのターゲットのソースで書き換える。そのグラフの `E2009` の理由が「sources changed」になり、`test --affected` の BASE にするとターゲットの違いを変更として数える | 不要 |
| [E33](_completed/E33-isolate-packages-whose-source-namespaces-collide.md) | 機能の追補 | ソースの `namespace` 宣言が同じモジュールを作る 2 つのパッケージを、セグメントで分離する（E30 の仕様 2 の残り） | 不要（D-73） |
| [E34](_completed/E34-registry-index-entry-with-several-series-of-one-package.md) | 機能の追補 | registry の index の項目に、1 つのパッケージの複数の系列への依存を書ける形を足す | 要承認（index の形式） |
| [E35](_completed/E35-dependency-orphan-rule-when-packaging.md) | 機能の追補 | `--emit tzlib`・`publish`・`.tzlib` の入力で、依存パッケージのインスタンスの規則（`E1016`）を使う | 不要 |
| [E36](_completed/E36-diagnostics-and-editor-for-names-out-of-package-scope.md) | 機能の追補 | パッケージの範囲の外の名前の候補と修正案をなくし、`[dependencies]` の案内を足し、言語サーバーの解決を型検査にそろえる | 不要 |
| [E37](_completed/E37-cfg-residuals-duplicate-notes-hints-and-declaration-order.md) | 機能の追補 | 同じターゲットに残った同名の `@cfg` の宣言の `E1001` に最初の宣言の位置を付け、ほかのターゲットの `@cfg` の下にある名前の `E1002`・`E1004` にヒントを足す。除いた宣言の匿名共用体の印を下ろし、`@cfg` の `def` をソースの順に並べる。`audit` が、除いた `extern category` のクラスを、カテゴリーが残るターゲットの `using` で解決する | 不要 |
| [E38](_completed/E38-api-diff-and-doc-read-only-the-host-target.md) | 機能の追補 | `api-diff`・`doc` がこのマシンのターゲットの宣言だけを読み、ほかのターゲットだけの公開 API の破壊的な変更を「変更なし」（終了コード 0）と報告する。`--target` と、`api-diff` のすべてのターゲットの比較を足す | 不要 |

### 進め方

- Wave 9 のトレインは 2 本で、どちらも 1 本のレーンです。1 本目は不具合の GA41 → GA37 → E38 → GA36 → GA39 → GA40 → GA38 → GA43 → GA42、2 本目は範囲の規則と系列の共存の追補と `@cfg` の残りの PB52 → E35 → E36 → E37 → E33 → E34 です（`PW09` の D3）。各トレインの子チケットは影響ファイルを共有するので、並列のレーンに分けません。
- 15 件は、完了済みの Wave 5 の親 `PW05` に依存し、Wave 6〜8 の完了を待ちません（`PW09` の D2）。Wave 6〜8 のトレインとはファイルが重なるので、同じトレインに入れません。
- E34 だけが要承認です。トレイン 2 の最後のコミットに置き、承認がなければ外します（`PW09` の D5）。
- E32（`@cfg`）の統合で残した項目のうち、知識グラフの 2 項目（ほかのターゲットのグラフの `E2009` の理由と `test --affected`）は、`manifest.json` のターゲットを使うので GA43 に入れました（E37 の D1）。

## 追加チケット（2026-12-18。Wave 8（PW08）の実装とレビューで見つけた問題：GA44〜GA55）

Wave 8（親 [PW08](../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)）の実装と独立レビュー、統合の作業と PR #342 のレビュー・CI、マージの後の `main` の CI の中で見つけた問題を 12 件起票しました。どれも Wave 8 を統合した dev ビルドで再現してから起票し、Wave 10 の親チケット [PW10](../_perfs/_completed/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) に束ねました。2026-12-21 に全 12 件を完了しました。

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [GA44](_completed/GA44-pipeline-over-a-temporary-list-fails-with-e1013-in-some-modules.md) | 不具合（借用検査） | 関数を呼ぶ `Drop` を持つレコードなどの宣言があるモジュールで、関数値を一時のリストのパイプラインに渡すと `E1013` になる | 不要 |
| [GA45](_completed/GA45-allocator-suite-runs-in-no-workflow.md) | CI | `tests/allocator.mjs` をどのワークフローも実行せず、GA28 が足した macOS のメモリの検査も CI で走らない | 不要 |
| [GA46](_completed/GA46-nested-partial-application-as-read-callback-fails-with-e1003.md) | 不具合（型検査） | 部分適用を入れ子にしてコールバックに直接書くと `E1003` になる（`Array.map (twice (add 3)) xs`） | 不要 |
| [GA47](_completed/GA47-open-element-type-callback-copies-heap-owning-copy-elements.md) | 不具合（型検査） | 要素の型がまだ決まっていない位置で `let` のラムダ式を渡すと、ヒープを持つ `Copy` 型の要素を 1 つずつコピーする | 不要 |
| [GA48](_completed/GA48-reference-parameter-iterator-next-twice-fails-with-e1014.md) | 不具合（借用検査） | 仮引数として受け取った `ref mut` の反復子を `Iterator.next it` で 2 回渡すと、反復子の種類によらず `E1014` になる | 不要（独立健全性レビュー実施済み） |
| [GA49](_completed/GA49-piped-method-call-keeps-all-argument-borrows.md) | 不具合（借用検査） | パイプラインの形のメソッドの呼び出し（`ref mut it \|> Iterator.next`）の結果が、すべての引数の借用を持つ | 不要（独立健全性レビュー実施済み） |
| [GA50](_completed/GA50-piped-explicit-borrow-of-iterator-fails-with-e1005.md) | 不具合（型推論） | 領域の引数を持つ反復子の排他借用をパイプラインの左辺に書くと、`ref mut it \|> Iter.next` が `E1005` になる | 不要 |
| [GA51](_completed/GA51-ref-mut-temporary-in-function-value-reports-at-the-call.md) | 不具合（診断） | 関数値の本体で `ref mut` の仮引数へ一時値を渡すと、関数値を呼ぶ位置で `E1003` になる | 不要 |
| [GA52](_completed/GA52-generic-receiver-method-call-keeps-all-argument-borrows.md) | 不具合（借用検査） | 受け手の型が型変数を含むメソッドの呼び出し（総称関数の本文の `Iterator.next (ref mut it)`）の結果が、すべての引数の借用を持つ | 不要（独立健全性レビュー実施済み） |
| [GA53](_completed/GA53-trap-return-mach-o-realloc-retains-freed-large-blocks.md) | 不具合（実行時） | `--trap-mode return` の Mach-O で、大きい領域を伸ばしてから解放したメモリが残る（GA28 の経路を追跡ヒープでは外した） | 不要 |
| [GA54](_completed/GA54-windows-run-prints-linker-import-library-line.md) | 不具合（CLI の出力） | Windows（MSVC）の `tsuzuri run` が、リンカーの「Creating library … artifact.lib and object … artifact.exp」の行を標準エラーに出す | 不要 |
| [GA55](_completed/GA55-test-runner-spawn-fails-with-text-file-busy.md) | 不具合（テストの実行） | テストランナーの起動が、並列に動くほかのテストの子プロセスと競合して ETXTBSY（Text file busy）で失敗し、`E2002` になる | 不要 |

### 進め方

- Wave 10 のレーンは、型推論の GA46 → GA47 → GA50 → GA51、借用検査の GA48 → GA49 → GA52、CI の GA45 → GA55、原因の調査の GA44・GA54、実行時の GA53 の 5 本です（`PW10` の D3）。GA44 は、原因の箇所が分かった後に、型推論か借用検査のレーンへ移します。
- 12 件は、完了済みの Wave 8 の親 `PW08` に依存し、Wave 9 の完了を待ちません（`PW10` の D2）。

## 追加チケット（2026-12-19。Wave 6（PW06）の実装とレビューで見つけた問題：GA56〜GA59）

Wave 6（親 [PW06](../_perfs/_completed/PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md)）の計測と独立レビューの中で、`main` にすでにある問題を 4 件見つけ、Wave 6 を統合したコンパイラで再現してから起票しました。Wave 11 の親チケット [PW11](../_perfs/_completed/PW11-wave11-follow-ups-from-the-wave6-implementation-and-reviews.md) に束ね、2026-12-21 に全 4 件を完了しました。ほかに見つけた 2 件（配列の `map`・`fold` の融合が、後の引数に解放された配列を読む不具合と、一時クロージャの内部エラー）は、Wave 6 の `PR65` の中で直したので、起票していません。

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [GA56](_completed/GA56-macos-thinlto-link-leaves-temporary-directory.md) | 不具合（ビルドの後始末） | macOS の自動 ThinLTO のリンクが、一時ディレクトリ `thinlto-XXXXXX` を `$TMPDIR` に毎回残す | 不要 |
| [GA57](_completed/GA57-const-evaluation-jump-in-while-condition-targets-the-while.md) | 不具合（コンパイル時評価） | コンパイル時評価で、`while` の条件の中の `break`・`continue` が、外側のループではなくその `while` に働き、実行時と違う値が定数になる | 不要 |
| [GA59](_completed/GA59-mutual-tail-call-loses-guarantee-for-copy-aggregate-over-32-bytes.md) | 不具合（保証された末尾呼び出し） | 32 バイトを超える `Copy` の値を引数に持つ相互再帰が、引数が新しい値のとき保証された末尾呼び出しにならず、深さ 1,000,000 でスタックを使い切る | 不要（直さずに文書へ例外を書く場合は要） |

### 進め方

- Wave 11 のレーンは、コンパイル時評価の GA57（`src/const_machine.rs`）、ビルドの後始末の GA56（`src/driver.rs`）、複製の一覧の GA58（`src/copies.rs`）、保証された末尾呼び出しの GA59（`src/llvm/emitter_expr.rs`）の 4 本です。変えるファイルが重なりません（`PW11` の D3）。
- 4 件は、完了済みの Wave 6 の親 `PW06` に依存し、Wave 7 の完了を待ちません（`PW11` の D2）。

## 追加チケット（2026-12-21。Wave 7（PW07）の検証・計測で見つけた問題：GA60〜GA61）

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [GA60](_completed/GA60-generate-checksum-python39-write-text-newline.md) | 不具合（Python 互換性） | `src/runtime/generate_checksum.py:696` が Python 3.10+ の `Path.write_text(..., newline="\n")` を呼び、macOS Python 3.9 で失敗する | 不要 |
| [GA61](_completed/GA61-run-apps-strict-float-ir-llvm23-vector-fdiv.md) | 不具合（ベンチ検証スクリプト） | `benchmarks/run-apps.mjs` の `assertStrictFloatIR` が Homebrew LLVM 23.1.7 の `<2 x double>` `fdiv` で失敗する（回避策: `TSUZURI_CLANG=/usr/bin/clang`） | 不要 |

## 追加チケット（2026-12-23。Lean 4・F* による形式モデル検証で見つけた欠陥：GA62〜GA67）

コンパイラ主要 8 領域（数値区間・範囲フロー、契約証明器、コンパイル時評価、所有権・解放計画、網羅性・共用体レイアウト、簡約・ストリーム融合、型システム、純粋性・隔離・並行）を Lean 4（4.37.1）および F*（2026.12.20 + Z3）でモデル化して反例を作り、`bcec3845` のコンパイラで再現を確認した不具合 6 件を起票しました。モデルのファイルはリポジトリに含めていません。性能の問題 1 件は [_perfs/README.md](../_perfs/README.md) の [PR74](../_perfs/PR74-drop-plan-short-circuit-self-tail.md) に起票しました。2026-12-24 に、後続の形式モデル検証チケットと統合して優先度×機能領域ごとの Wave 12〜28（[PW12](../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md)〜[PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md)）へ編成しました（各チケットの「親」欄および [_perfs/README.md](../_perfs/README.md) を参照）。

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [GA62](_completed/GA62-ranges-flow-cfg-soundness.md) | 不具合（メモリ安全性・境界検査） | `src/ranges_flow.rs` の CFG 走査が短絡評価 `&&`/`\|\|`・`match` の `when` ガード・`try`・`select` の未実行代入を伝播し、配列境界検査が誤除去されてヒープ領域外読み書きになる | 不要 |
| [GA63](_completed/GA63-fusion-law-soundness.md) | 不具合（最適化・誤コンパイル・ICE） | `src/fusion_law.rs`（`PR71`）で可変長 `n` の `t.length` 置換（誤計算）、非ループ P1＋`continue`（コンパイラ ICE・外側ループの反復の打ち切り）、`if` 内ループ P1＋`continue`（後続文スキップ）が起きる | 不要 |
| [GA64](_completed/GA64-pure-rules-pipe-and-comprehension-bypass.md) | 不具合（純粋性・隔離検査） | `src/pure_rules.rs` が `\|>`・`NewArray`・`NewList` を無視し、`pure def`・`pure` 関数値・`Domain.run`・`pure def` 内 `Parallel.*`（および `PR42` 純粋判定）の検査を迂回できる | 不要 |
| [GA65](_completed/GA65-const-machine-fill-return-and-utf8-mask.md) | 不具合（コンパイル時評価） | `src/const_machine.rs` の `Task::Fill` が `return` 境界を積まず、実行時と異なる値に評価するか、不正な LLVM IR を生成する。`Utf8StringValidateDetail` が `-1i64` を `u128::MAX` のまま格納する（この腕に到達するプログラムは見つかっていない） | 不要 |
| [GA66](_completed/GA66-prove-smt-contract-div-and-pattern-bind.md) | 不具合（契約証明器 `prove`） | `src/prove_smt.rs` が契約内ヘルパー展開で `in_contract` を消してゼロ除算契約を誤って `proved` にし、`PatternStep::Bind` が `test_path` を無視して偽の反例を出す | 不要 |
| [GA67](_completed/GA67-exhaustiveness-long-bytestring-signature.md) | 不具合（網羅性検査） | `src/exhaustiveness.rs` が 128 バイト以上の `"..."B` リテラルまたは 128 要素の配列パターンの後に `[..]` を置く網羅的 `match` を誤って `E1021` で拒否する | 不要 |

## 追加チケット（2026-12-23。Lean 4・F* による形式モデル検証の 2 回目で見つけた欠陥：GA68〜GA88）

GA62〜GA67 の検証を 12 領域（所有権のムーブ、所有権の借用、範囲の事実、範囲フローのその他の規則、型推論、`match` のコンパイル、コンパイル時評価、整数演算、簡約パス、ストリーム融合、クロージャと末尾呼び出し、解放のコード生成）に分けてやり直しました。領域ごとに Lean 4（4.37.1）と F*（2026.12.20 + Z3）のモデルを別々に作り、反例を `e01404da` のコンパイラで実行して、再現したものだけを起票しました。モデルのファイルはリポジトリに含めていません。同じ検証で、GA62〜GA67 と [PR74](../_perfs/PR74-drop-plan-short-circuit-self-tail.md) の記述の誤り（行番号、再現の条件、コンパイルできない再現コード）を直しました。性能の問題 1 件は [_perfs/README.md](../_perfs/README.md) の [PR75](../_perfs/PR75-pipeline-function-value-callee-escape-classification.md) に起票しました。2026-12-24 に、優先度×機能領域ごとの Wave 12〜28（[PW12](../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md)〜[PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md)）へ編成しました。

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [GA68](_completed/GA68-ranges-flow-facts-after-own-assignment.md) | 不具合（メモリ安全性・境界検査） | `src/ranges_flow.rs` が式の中の代入より後の `mut` ローカルの事実でその式を判定し、代入前に読んだオペランドの境界検査が消えて、`-O0`〜`-O3` で配列の領域外を読み書きする | 不要 |
| [GA69](_completed/GA69-region-contract-stores-borrow-of-temporary.md) | 不具合（メモリ安全性・所有権検査） | `ref mut {r} T {s}` へ入力を格納する関数に一時値を貸す呼び出しを `Checker::store_arguments` が受理し、解放後の値を読み出すプログラムが `check` を通る | 不要 |
| [GA70](_completed/GA70-simplifier-lent-temporary-lifetime-and-release-order.md) | 不具合（メモリ安全性・誤コンパイル・panic） | 簡約パス（`src/llvm_simplify.rs`）が貸した一時値を `let` 束縛へ移して本体より先に解放し、`-O1`〜`-O3` で解放済みヒープの読み出し・誤った計算結果・コンパイラの panic・解放順の逆転が起きる | 不要 |
| [GA71](_completed/GA71-simplifier-pipe-block-copies-borrowed-place.md) | 不具合（メモリ安全性・誤コンパイル） | 簡約パスの `stage_piped_before_hoist` が `場所 \|> { let ..; f }` の左辺の借用先を場所のコピーに置き換え、`-O1`〜`-O3` で `ref mut` の書き込みが失われ、所有者が空になり、解放済みのバッファを読み出す | 不要 |
| [GA72](_completed/GA72-fusion-moves-statements-across-producer.md) | 不具合（メモリ安全性・誤コンパイル・panic） | ストリーム融合（`src/fusion_law.rs`）が、プロデューサとコンシューマの間の文と平坦な builder の文を、ムーブと束縛の位置を検査せずに並べ替え、`-O1`〜`-O3` で解放済みメモリの読み出し・誤った計算結果・コンパイラの panic が起きる | 不要 |
| [GA73](_completed/GA73-fusion-ignores-exits-of-producer-and-consumer.md) | 不具合（最適化・誤コンパイル） | ストリーム融合が `return`・`break`・`continue` を前提の検査に入れておらず、`-O1`〜`-O3` でプロデューサのトラップが起きなくなるか、`-O0` と異なる値を返す | 不要 |
| [GA74](_completed/GA74-serial-callback-analysis-skips-active-pattern-steps.md) | 不具合（メモリ安全性・所有権検査） | 直列コールバックの解析が `match` のパターンに書いたアクティブパターン認識関数の呼び出しを調べず、コールバックの複製の返却・重複渡し・再入でも `E1005` にならないので、解放後のヒープ領域を読むプログラムが `check` を通る | 不要 |
| [GA75](_completed/GA75-match-i128-switch-wrong-arm-at-o0-aarch64.md) | 不具合（誤コンパイル・AArch64 の `-O0`） | `i128`・`i128u` の整数リテラルの `match` が `switch i128` になり、AArch64 ネイティブの `-O0` では対象の下位 64 bit だけで節が選ばれて、どのリテラルとも等しくない値でリテラルの節が実行される | 不要 |
| [GA76](_completed/GA76-simplifier-unsubstituted-inlined-parameter-panics.md) | 不具合（コンパイラの panic・簡約パス） | 簡約パスが、規則 H で残す腕と深さの上限に達したプレースでインライン展開した仮引数を置き換えず、`check` を通るプログラムが `-O1`〜`-O3` でコンパイラの panic（終了コード 101）になる | 不要 |
| [GA77](_completed/GA77-fused-allocation-size-trap-kind.md) | 不具合（トラップの種別・報告位置） | ストリーム融合が残す確保サイズの検査のトラップに種別が付かず、`-O1`〜`-O3` で種別 4（`allocation size overflow`）が種別 10（`numeric runtime trap`）と報告される | 不要 |
| [GA78](_completed/GA78-const-utf8string-of-str-lone-surrogate.md) | 不具合（コンパイル時評価） | コンパイル時評価の `Utf8String.of_str` が孤立サロゲートを U+FFFD に置き換え、実行時にはトラップする呼び出しが `E1026` にならずに定数になる | 不要 |
| [GA79](_completed/GA79-const-eval-vec-holding-locals-false-e1026.md) | 不具合（コンパイル時評価の誤拒否） | コンパイル時評価が、`Vec` を持つ局所変数を `match`・`if let`・`for` で読んだ後の再使用と、`Vec` を持たない値で作った局所変数のフィールド・要素への `Vec` を持つ値の代入を、実行時には動くのに `E1026` で拒否する | 不要 |
| [GA80](_completed/GA80-parenthesized-pattern-nested-negative-literal.md) | 不具合（構文解析の誤拒否） | 丸括弧のパターンを式かパターンか判定する走査が、括弧の先頭以外にある負の数値リテラルの `-` を演算子と読み、`((_, -1), _)` や `(Full -1)` などの有効なパターンを `E0002`・`E1020` で拒否する | 不要 |
| [GA81](_completed/GA81-compound-assignment-to-let-mut-record-field.md) | 不具合（所有権検査の誤拒否） | `let mut` レコードのフィールドへの複合代入（`o.n += 1`、`report.title += "x"`）で、所有権検査がレコード全体をガードし、`string` フィールドの古い値をムーブ済みにするため、仕様が受理するプログラムを `E1014`・`E1012` で拒否する | 不要 |
| [GA82](_completed/GA82-unsuffixed-literal-group-typing-order.md) | 不具合（型検査の誤拒否） | サフィックスなし数値リテラルだけのグループの型がメンバーの記述順で決まり、整数リテラルが先にある `1 + 2.5`・`[1, 2.5]`・`if c then 0 else 0.5` が `E1005`（`no instance for Float<i32>`）で拒否される | 承認済み（2026-12-24、D-75）: 小数リテラルを含むグループは、メンバーの記述順によらず浮動小数点型（文脈がなければ `f64`）にし、グループの整数リテラルをその型の値にする。`tests/specs.rs` の `let x = 2 ** 0.5` の期待を変え、規則 `TYP-028` を足す |
| [GA83](GA83-destructuring-let-ref-rvalue-and-own-034-wording.md) | 不具合（所有権検査の誤受理）・文書の矛盾 | パターンで分解する `let` と `let ... else` の初期化式の `ref <rvalue>` の一時値がブロックの終わりまで生き、OWN-034 が `E1013` と定める借用の持ち越しが受理される。呼び出しへ直接渡した `ref <rvalue>` の解放の時点と順序の記述も文書どうしで矛盾する | 承認済み（2026-12-24、D-75）: 案 A と案 C。パターンを持つ `let` の文は、`let ... else` を含めて初期化式までとし、一時値の借用を持ち越すと `E1013` にする。呼び出しへ直接渡した `ref <rvalue>` は、今の解放の時点と順序を文書に書く |
| [GA84](GA84-tuple-assignment-duplicate-element-targets.md) | 不具合（型検査の誤受理） | タプル一括代入の重複検査が、境界付きの排他スライス（`ref mut xs[0..]`）を通る要素と、先に代入した変数を添字にする要素（`(i, xs[i], xs[i]) = ...`）を比較せず、同じ配列要素へ 2 回書く代入を `E1014` にしないで受理する | 不要 |
| [GA85](GA85-false-w1003-rest-pattern-intersect-nesting-limit.md) | 不具合（診断の誤り・到達不能の警告） | `match` の到達不能検査の `intersect` が、要素が合計 129 個以上になる残りパターン 2 つの AND と、129 バイト以上のバイト列リテラルと同じ長さの配列パターンの AND を空と扱い、実行時に選ばれる OR パターンの節に誤った `W1003` を出す | 不要 |
| [GA86](GA86-e1014-note-for-captured-let-mut.md) | 不具合（診断の note・help の誤り） | 関数値・`let rec`・`tzroutine` の本体から捕捉した `let mut` 変数全体へ書き込むと、`E1014` の note が `let mut` の宣言を「`mut` なしで宣言した」と示し、help がすでに書いてある `let mut` を勧める | 不要 |
| [GA87](GA87-checked-lcm-i128-fast-backend-e2002.md) | 不具合（fast バックエンドの `E2002`） | `Int.checked_lcm` が `i128`・`i128u` で `@llvm.umul.with.overflow.i128` を直接出力し、`--backend fast` を明示したビルドが `E2002` で失敗する（誤った値は出ない） | 不要 |
| [GA88](GA88-docs-mismatches-range-flags-generics-example-const-callable.md) | 文書（言語仕様・設計文書・`README.md`・Tsuzuri-Reference の食い違い） | `TSUZURI_RANGE_FLAGS` の既定を `off` と書く 5 文、`E1005`・`E1013` で拒否される `identity` と部分適用の例 4 か所、Tsuzuri-Reference の「`const def` から呼べる関数」の一覧にある呼べない 3 つの関数名を、現在のコンパイラの動作に合わせて直す | 不要 |

## 追加チケット（2026-12-23。Lean 4 と F* のモデルを使った 71 領域の調査で見つけた欠陥：GA89〜GA99・GB01〜GB10・GB14〜GB99・GC01〜GC99・GD01〜GD79）

コンパイラ・ランタイム・標準ライブラリ・ツールを 71 の領域に分け、領域ごとに規則を Lean 4 または F* でモデル化して、範囲を限ったすべての入力で反例を探しました。見つけた反例は、別の担当が HEAD `53d32133` のコンパイラで最初から再現し、チケットは、さらに別の担当がレビューしました。2026-12-24 に、他の 3 回の形式モデル検証チケット（`GA62`〜`GA88`・`GD80`〜`GE11`・`PR74`〜`PR75`）と合わせた全未着手 `todo` 369 件を、優先度×機能領域ごとの Wave 12〜28（P0: [PW12](../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md)・[PW13](../_perfs/_completed/PW13-wave13-p0-ownership-borrow-checker-and-dyn-seq-memory-safety.md)、P1: [PW14](../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md)〜[PW17](../_perfs/_completed/PW17-wave17-p1-tzroutine-os-io-and-numerical-linalg-regex.md)、P2: [PW18](../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md)〜[PW23](../_perfs/PW23-wave23-p2-stdlib-collections-serde-numerics-tensor-and-gpu.md)、P3: [PW24](../_perfs/PW24-wave24-p3-frontend-syntax-types-const-and-borrow-refinements.md)〜[PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md)。一覧は [_perfs/README.md](../_perfs/README.md)）へ再編成しました。性能の 24 件（PB53・PB54・PR76〜PR97）は [_perfs/README.md](../_perfs/README.md) にあります。調べた範囲と、調べていない範囲は [PW12-appendix-coverage.md](../_perfs/_completed/PW12-appendix-coverage.md) に書きました。承認が要る決定は、GA82・GA83 と性能の 4 件を含む 72 件のすべてを、2026-12-24 に、性能を優先する案に直したうえで承認しました（[GUIDE](GUIDE.md) の D-75）。上の表の GA62・GA63・GA64・GA65・GA66・GA67・GA68・GA69・GA70・GA71・GA72・GA73・GA75・GA76・GA78・GA79・GA80・GA81・GA83・GA85・GA86 と同じ原因の欠陥は、新しいチケットにせず、既存のチケットの「追加の調査結果」に書き足しました。GA62〜GA88 と PR74・PR75 は別に行った 2 回の形式モデル検証のチケットで、重なる範囲はすべて突き合わせてあります。

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [GA89](_completed/GA89-list-literal-element-moved-without-relocation.md) | 不具合（メモリ安全性。スタックに置いた値をヒープへ移す処理の漏れ） | `frame_of_place` がリストの要素の記録を返さないため、`new` のないリストリテラルを消費する腕で分解すると、要素がヒープへ複製されずに所有値になり、文字列の定数かスタックのメモリを解放して SIGABRT で終わる。 | 不要 |
| [GA90](_completed/GA90-fusion-ignores-casts-in-indexes-lengths-and-arguments.md) | 不具合（最適化の誤り。ループの融合が、型変換を共有の借用と同じように外して式を比べる） | ループの融合が式を比べる前に型変換も外すため、`t[(i as i8u) as i64]` が別の要素を読み、`t.length as f64` で割る平均が既定のビルドで `E2002` になり、引数を変換して渡すだけの関数の変換も消える。 | 不要 |
| [GA91](_completed/GA91-let-rec-group-entry-facts.md) | 不具合（誤った値とメモリ安全性。関数の入口で成り立つ事実を集める規則の誤り） | 1 つの値を捕捉するローカルな `let rec … and …` の別々の関数へ `if` の両側から入ると、ほかの関数から引き継いだ捕捉の値を入口の事実に含めない（PR72 の `src/ranges_entry.rs`）ため、片側で分かった範囲がもう片側の値にも使われ、既定のビルドが誤った値を返すか配列の外を読み書きする。 | 不要 |
| [GA92](_completed/GA92-fusion-misreads-reference-elements.md) | 不具合（メモリ安全性。ループの融合が、要素の参照を 1 段余分に作るか、消した配列の代わりの変数への参照を残す） | ループの融合が、参照の要素を `for` の変数に置き換えるときに参照を 1 段余分に作り、消した配列の要素への参照を 1 つのスタック変数への参照として結果に残すため、アドレスや最後の要素が値として読まれる。 | 不要 |
| [GA93](_completed/GA93-callback-through-two-wrappers-invalid-ir.md) | 不具合（受理済みのプログラムのビルドの失敗。簡約器が、参照の変数にクロージャの値を入れる） | `own` なしのコールバックを 2 段続けて渡し、内側の関数が値として使うと既定の設定で `E2002` になるのは、簡約器の `peel_known_wrappers` が `ref *f` を参照ではなく値と記録し、参照型の変数にクロージャの値を入れるためである。 | 不要 |
| [GA94](_completed/GA94-let-else-jump-in-value-block-invalid-ir.md) | 不具合（受理済みのプログラムのビルドの失敗。値を返さないアームの扱いの誤り） | 値を返すブロックの中の `let … else { continue }` や `else { break }` が既定の設定で `E2002` になるのは、簡約器の規則 G と規則 H が、値を返さないアームを `match` の外に出し、コード生成が頼る型の違いを消すためである。 | 不要 |
| [GA95](_completed/GA95-partial-callbacks-keep-exclusive-captures.md) | 不具合（メモリ安全性。借用検査が、部分適用として残るラムダに排他借用の捕捉を許す条件の抜け） | `new [T] (n, f)` や `Array.init` に引数が 1 つ多いラムダを渡すと、排他借用の捕捉を許す検査がラムダの引数の数と呼び出し先が渡す数を比べないため、排他借用を持つ部分適用が配列に残り、要素の中で別の要素を呼ぶと解放した配列を読む。 | 不要 |
| [GA96](GA96-exponential-simplify-time-nested-over-application.md) | 不具合（コンパイル時間。簡約器が、書き換え済みの引数を捨てて、もう一度書き換える） | 関数を返す関数の呼び出しを引数の中に重ねると、1 段ごとに既定のビルド時間が 2 倍になるのは、簡約器の `apply_known_call` が、展開を断られたときに書き換え済みの引数を捨て、呼び出し元がもう一度書き換えるためである。 | 不要 |
| [GA97](_completed/GA97-callee-keeps-borrow-of-temporary-argument.md) | 不具合（メモリ安全性。借用検査が、一時値への参照を保存する呼び出しを見落とす） | 一時値への参照を、値で渡した `Rc`・`Arc` のセル、キーを借用する `Index` の `instance`、`Anchor.create` に渡すと、警告なしに受理されて破棄済みの値を読む。一時値の引数は借用を持たない `BorrowOperand` として評価され、保存する場所を調べる 3 つの検査が一時値かどうかを確かめないことが原因である。 | 不要 |
| [GA98](_completed/GA98-arm64-o0-aggregate-argument-layout.md) | 不具合（メモリ安全性。値渡しの引数の、スタック上の配置の食い違い） | arm64 の Clang `-O0` は関数ごとに GlobalISel と SelectionDAG を切り替え、両者で集成体の引数の置き場所が違ううえ、SelectionDAG は 4 バイトの集成体の最初の葉しか受け取らないため、`tsuzuri test` の既定で引数が別の値になるか SIGSEGV で終わる。 | 不要 |
| [GA99](_completed/GA99-tail-call-argument-early-return-clobbers-result.md) | 不具合（メモリ安全性。待っている引数と関数の結果が、同じ置き場を使う） | `argument_in_place` が、後の引数に `return` があっても待っている引数を関数の結果の置き場に作るため、返す値が解放されて空になり、待っていた引数は解放されない。 | 不要 |
| [GB01](_completed/GB01-jump-after-record-wrapper-argument-double-free.md) | 不具合（メモリ安全性。二重解放、解放後の読み出し、スタックのメモリの解放、解放漏れ。評価を終えた一時値の一覧に登録する値の誤り） | コールバックのフィールドを持つレコードを引数に渡し、後の引数が `return`・`break`・`continue`・例外で抜けると、渡した値が 2 回解放されるか漏れるか、呼び出し元のスタックが `free` される（`eval_specialized_arg` の 2 つの分岐が、一時値の一覧 `self.temporaries` を正しく更新しないため）。 | 不要 |
| [GB02](_completed/GB02-operand-store-target-loses-borrow.md) | 不具合（メモリ安全性。借用検査が、演算子と添字のオペランドへの格納を記録しない） | `Eq`・`Ord`・`Index` の `instance` が、片方のオペランドを借用する関数を、もう片方のオペランドが所有するセルに入れると、解放済みのメモリを読むプログラムが受理される。`apply_facts_once` が保存先の値に、場所のオペランドの借用（`Arg::reference`）を足さないことが原因である。 | 不要 |
| [GB03](_completed/GB03-bindgen-narrow-stack-arguments-apple-arm64.md) | 不具合（FFI。C の ABI と一致しない宣言の生成） | `bindgen` が引数の並びを調べずに `_Bool` や 8・16 ビットの引数を 32 ビットで渡す宣言に対応させるため、引数を詰めて置く macOS arm64 のスタックで 2 つ目以降の位置がずれる。 | 不要 |
| [GB04](_completed/GB04-seq-callback-missing-from-concurrency-callgraph.md) | 不具合（並行処理とメモリ安全性。コールグラフの辺の不足） | `Seq.map`・`filter`・`unfold`・`of_iter` のコールバックで起動した tzroutine を境界が待たず、stack probe とプリエンプションの検査も付かない（溢れたスタックが別の tzroutine のスタックを書き換える）。原因は、PR36 のコールグラフが `Seq.__state` の生成関数 `@tz.seq.apply` を知らず、`Seq.next` からステップ関数への辺がないこと。 | 不要 |
| [GB05](_completed/GB05-prove-ignores-traps-in-user-drop.md) | 不具合（誤った証明。値の破棄で実行されるコードの変換の漏れ） | `assert` や除算を含む利用者の `Drop` を持つ値を作るか所有する関数が、破棄でトラップする引数があるのに `tsuzuri prove` で `proved`（終了コード 0）になる誤りで、`src/prove_smt.rs` の変換がスコープの終わり・一時値・`own` の引数の破棄を扱わず、`Drop.drop` の中のトラップを条件に入れないことが原因です。 | 不要 |
| [GB06](_completed/GB06-prove-skips-generic-and-active-pattern-contracts.md) | 不具合（検査の漏れ。証明の対象の選び方の誤り） | 型引数か `const` 引数を持つ関数とアクティブパターンの誤った契約を、`tsuzuri prove` が何も表示せずに終了コード 0 で成功にする誤りで、`src/prove.rs` の `run` が対象を `Provenance::User` の関数に限り、特殊化した関数と認識関数（どちらも `Generated`）を外すことが原因です。 | 不要 |
| [GB07](_completed/GB07-tzroutine-stack-bound-undercounts-aggregate-spills.md) | 不具合（`tzroutine` のスタックの上限の計算。集約の値の退避を実際より小さく数える） | `[ubyte; 640]` を `match` で選ぶ `tzroutine` が `-O0` で、`[[bool; 48]; 48]` を入れ替える関数の入れ子が既定の `-O3` で `trap: stack overflow` になる。`ssa_result_spill_bytes` が、集約の SSA 値を型の大きさで 1 回だけ数え、葉ごとの 4 バイトの枠と `phi` の写しを数えないためである。 | 不要 |
| [GB08](_completed/GB08-net-read-frame-jumps-over-tzroutine-stack-guard.md) | 不具合（メモリ安全性。ランタイムの `tzroutine` のスタックのガードが、C の関数の frame より小さい） | スタックが溢れた `tzroutine` で `Net.read` を呼ぶと、ほかの `tzroutine` のローカル配列が黙って書き換わる。スタックプローブのない C の約 64 KiB の frame が、128 KiB のスタックの 16 KiB のガードを飛び越えるためである。 | 不要 |
| [GB09](_completed/GB09-tzroutine-stack-bound-ignores-llvm-inlining.md) | 不具合（`tzroutine` のスタックの上限の計算。LLVM のインライン展開で大きくなる frame を数えない） | 64 KiB の配列を使う関数を入れ子の 2 つの関数が呼ぶ `tzroutine` が、`-O1`〜`-O3` で `trap: stack overflow` になる。スタックの上限を LLVM のインライン展開の前に計算し、展開された frame が呼び出し元に残ることを数えないためである。 | 不要 |
| [GB10](_completed/GB10-jump-leaks-formatted-hole-buffer.md) | 不具合（メモリの解放漏れ。評価を終えた一時値の一覧への登録漏れ） | `d128`・`f128` を桁数付きで埋め込んだ補間の後のプレースホルダーで `return`・`break`・`continue`・例外が起きると、書式のバッファが毎回漏れ、wasm32 では既定の上限に達してトラップする（`number_piece` がヒープに確保したバッファを、一時値の一覧 `self.temporaries` に登録しないため）。 | 不要 |
| [GB14](_completed/GB14-move-of-shared-reference-holder-rejected-while-reborrowed.md) | 不具合（正しいプログラムの拒否。move の検査が、共有借用と排他借用を区別しない） | 共有参照を持つ `Copy` でない値の move が、同じ参照の再借用が残る間 `E1014` で拒否される。`moved_while_reborrowed` が、親の借用が排他かどうかを見ないためである。 | 不要 |
| [GB15](_completed/GB15-serial-callback-forwarding-and-list-fold-rejected.md) | 不具合（正しいプログラムの拒否。直列に実行されるコールバックを見分ける判定の不足） | 直列に実行されるコールバックの排他捕捉が `E1005`・`E1014` で拒否される。コンパイラが足す `let captured = f` を直列判定が格納とみなすことと、`ListMap`・`ListMapRef`・`ListFoldRef` が直列組み込みの一覧にないことが原因である。 | 不要 |
| [GB16](_completed/GB16-optional-index-of-temporary-rejected.md) | 不具合（正しいプログラムの拒否。オプショナル添字の変換が、一時値を早く終わらせる） | 一時値へのオプショナル添字が `E1013` で拒否される。`optional_index_base_borrow` が一時値の借用を生成した `let` に束縛し、一時値がその文の終わりで破棄されるためである。 | 不要 |
| [GB17](_completed/GB17-stored-callback-through-adapter-rejected-as-local-borrow.md) | 不具合（正しいプログラムの拒否。書き込みの事実の「参照」と「参照の先の中身」の取り違え） | 局所値への参照を渡す本文（読み取り引数のアダプターなど）を通して、参照の先の中身だけを保存する関数を呼ぶと、書き込みの事実が参照と中身を区別しないため `E1013` で拒否される。 | 不要 |
| [GB18](_completed/GB18-fusion-pipe-argument-order-and-nested-drops.md) | 不具合（メモリ安全性と評価順序。ループの融合が、パイプの左辺を先に束縛しない誤りと、間の文が実行する `drop` を見落とす誤り） | ループの融合が、`lhs \|> f a` の `a` を `lhs` より先に束縛するために、別の値になるか解放済みのメモリを読む。また、効果の検査が値の中の型の `Drop` を見落とすために、値の解放をトラップより先に実行する。 | 不要 |
| [GB19](_completed/GB19-pure-def-callback-hidden-by-purity-cast.md) | 不具合（正しいプログラムの拒否、報告の誤り、最適化の漏れ。型の `pure` だけを変える `Cast` の見落とし） | `def` なら受理されるコールバックの名前が、`pure def` にすると拒否されるか、純粋でないと報告されて最適化も外れる。原因は、型検査が純粋な関数値を包む `Cast` の中を、渡された関数を調べる 6 つの処理が見ないこと。 | 不要 |
| [GB20](GB20-context-done-outlives-last-handle.md) | 不具合（並行処理。取り消しと期限の通知が届かない） | `Context` の最後のハンドルが drop されると、残っている `done` のチャンネルに親の取り消しも期限も届かず、待つ側が終わらないかデッドロックの報告になる。原因は、ランタイムが外にある `done` のハンドルを数えず、期限のタイマーを止めて記録を解放すること。 | 承認済み（2026-12-24、D-75）: D1。残っている `done` と `AfterFunc` にも取り消しと期限を届ける。使っているハンドルは `Context` の側で数え、`done` の最後の drop だけがそれを知らせる。`Channel` の操作は今の命令数のままである |
| [GB21](GB21-recursion-through-data-has-no-preemption-check.md) | 不具合（`tzroutine` のプリエンプション。再帰の検査の入れ漏れ） | レコードや配列に入れた関数値を通る再帰にプリエンプションの検査が入らず、`--backend fast` では 20 ms のスリープが数秒かかる。`opaque_functions` が、本体に名前が書かれた関数だけを呼び出し先とみなすためである。 | 不要 |
| [GB22](GB22-overflow-report-and-coverage-skip-instance-methods.md) | 不具合（テストの報告の漏れ。利用者が書いた関数を選ぶ条件の誤り） | 具体的な型の `instance` のメソッドは生成した名前を持ち、`Report::covers` と `counted` が `user_written_body` を見ないので、整数の折り返しが報告されずテストが合格し、カバレッジにも行が出ない。 | 不要 |
| [GB23](GB23-bench-hoists-work-out-of-measured-loop.md) | 不具合（計測の誤り。最適化バリアの不足） | `Bench.with_input` と `Bench.of` は結果だけを最適化バリアに渡すので、副作用のない `run` の呼び出しを LLVM が計測ループの前へ移し、`-O1`・`-O3` の報告が 1 ns 前後になる。 | 承認済み（2026-12-24、D-75）: D1。`Bench.of` は、計測する処理がループの外へ移されないように、1 回分を関数呼び出しに分ける。報告値に呼び出し 1 回の時間が加わるが、計測の外のプログラムは変わらない |
| [GB24](GB24-coverage-counts-lines-after-early-exit.md) | 不具合（カバレッジの誤り。計数の単位の不足） | `coverage::plan` がブロックの文の並び全体を 1 つの region に入れるので、途中の `return` や `let!` などで実行されなかった後ろの行も、実行済みと報告される。 | 承認済み（2026-12-24、D-75）: D1。途中で抜けることがある文の後ろも、カバレッジの計数の単位にする。`--coverage` を付けないビルドの IR は変わらない |
| [GB25](GB25-parallel-map-over-closures-rejected-by-unrelated-functions.md) | 不具合（正しいプログラムの拒否。`Parallel` がコールバックに渡す要素の、借用の事実の誤り） | 使っていない関数の有無で `Parallel.map`・`map_ref` の呼び出しが `E1013` になる。`E::Parallel` の検査が、コールバックに貸す要素に `lent` の印を付けず、貸し出しの借用を格納されうる値に数えるためである。 | 不要 |
| [GB26](GB26-routine-scope-rejects-shared-value-holding-references.md) | 不具合（正しいプログラムの拒否。共有する値の検査の条件の誤り） | `Routine.scope` の共有値の検査が関数値だけでなく参照を持つすべての型を対象にするため、参照を持つレコード・タプル・ビューの共有が `E1013` で拒否される。 | 承認済み（2026-12-24、D-75）: D1。参照を持つ値の共有を受理する |
| [GB27](GB27-tail-jump-forwarded-parameter-drop-order.md) | 不具合（`Drop` の実行順の誤り） | `emit_self_tail_jump` と `guaranteed_call` が、後の引数のジャンプを調べずに仮引数をポインターのまま引き継ぐため、`return` で抜けたときの `Drop` の順が仕様と違う。 | 不要 |
| [GB28](GB28-main-stack-overflow-without-report.md) | 不具合（診断。スタックオーバーフローの報告の漏れと、原因を取り違える `E2005` の文面） | 1 段で約 200 KiB を超える frame の再帰や、再帰のない深い呼び出しでメインスレッドのスタックが溢れると、報告なしで SIGSEGV になる。ハンドラーが下端の周りの 192 KiB だけを溢れと判定し、直接の再帰か `tzroutine` のあるプログラムにしかリンクされないためである。 | 不要 |
| [GB29](GB29-test-runner-cache-key-misses-link-attribute-names.md) | 不具合（ビルドキャッシュ。キーの不足） | `compile_native_runner` のキャッシュのキーに `@link` のライブラリ名とフレームワーク名がないので、名前だけを変えると `test` と `bench` が古い実行ファイルを実行する。 | 不要 |
| [GB30](GB30-property-counterexample-lost-while-shrinking.md) | 不具合（標準ライブラリ `Gen`。診断の出力の順序） | `Gen.check` と `Gen.check_where` が縮小の終わった後にだけ報告を書くので、縮小の候補がトラップするか時間切れになると、見つけた反例とシードが失われる。 | 承認済み（2026-12-24、D-75）: D1。縮小の前に `property failed ...` と `failing value: ...` の 2 行を書く |
| [GB31](_completed/GB31-inlined-checked-body-caught-by-caller-try.md) | 不具合（例外の行き先。関数の本体を呼び出し側へ埋め込む条件の漏れ。メモリ安全性を含む） | `try` の中で呼んだラムダや `Maybe { }`・`Result { }` のブロックの `@checked` があふれると、トラップせずに呼び出し側のハンドラーへ進み、ムーブ済みの値を読んで SIGSEGV になることもある。原因は、簡約器とビルダーの展開が、`@checked` を含む本体を `try` の中へ埋め込むことである。 | 不要 |
| [GB32](_completed/GB32-nocapture-exclusive-slice-elements.md) | 不具合（メモリ安全性。LLVM に伝える関数属性 `nocapture` の条件の誤り） | 参照を `ref mut [ref T..]` に書き込む関数の参照引数に誤って `nocapture` が付き、`-O2` 以上で呼び出し元の変数の書き込みが消えるか、フレームが先に捨てられる。`parameter_facts` の型の走査が、排他スライスの要素の型を見ないことが原因である。 | 不要 |
| [GB33](_completed/GB33-simplifier-drop-order-when-a-later-argument-jumps.md) | 不具合（値の解放の順。呼び出しをブロックへ展開する条件の漏れ） | `-O1`〜`-O3` で、後ろの引数の中で `return` などで抜けると、評価を終えた引数の解放の順が変わる。簡約器の `inline_call` が、引数の中にジャンプがあるかどうかを調べずに、引数をブロックの束縛に変えるためである。 | 不要 |
| [GB34](_completed/GB34-simplifier-keeps-tail-call-kinds.md) | 不具合（末尾呼び出しの種類。簡約器が、名前での呼び出しと関数値を介した呼び出しを書き換え合う） | `-O1`〜`-O3` で、1 回ごとに文字列などを作るローカルな `let rec` の末尾再帰がスタックオーバーフローになり、関数値を介した再帰では `Drop` が早く動く。原因は、簡約器が名前での呼び出しと関数値を介した呼び出しを互いに書き換えることと、再帰グループを簡約の後に数えることである。 | 不要 |
| [GB35](_completed/GB35-floor-div-and-ieee-remainder-wrong-integer-quotient.md) | 不具合（数値の誤り。丸めた中間値で整数の商を決める） | `Math.floor_div` は、`fmod` の余りを引いて割った商を丸めてから床を取るので、小数第 1 位までの数の組の約 3% で 1 小さい商を返し、`Math.ieee_remainder` は `0.5 * ay` が丸められる小さい除数で商の 0 と 1 を取り違える。 | 不要 |
| [GB36](_completed/GB36-trap-boundary-restores-caller-thread-state.md) | 不具合（メモリ安全性と排他制御。捕捉したトラップの後始末の誤り） | ホストの関数の中で呼んだ `tsuzuri_try_<name>` がトラップすると、境界がスレッドの状態を入ったときの値に戻さないため（ロックは全部解放し、スコープ・固定・P は戻さない）、呼び出し元の `Mutex` が外れ、ワーカーでは SIGSEGV になり、以後のデッドロックが報告されなくなる。 | 不要 |
| [GB37](_completed/GB37-false-deadlock-while-host-thread-will-wake.md) | 不具合（デッドロックの判定の誤り。正しいプログラムを終わらせる） | GCD の完了ハンドラーなどのホストのスレッドが後から値を送る待ちを、`tzr_checkdead` が共有の `Anchor` と `MainThread.post` の残りを調べずにデッドロックと判定し、正しいプログラムをトラップで終わらせる。 | 承認済み（2026-12-24、D-75）: D1。共有の `Anchor` か、メインスレッドへ投入した関数が残っている間は、デッドロックを報告しない（その間は、本当のデッドロックも報告されない）。残っているかどうかは報告の直前にだけ調べ、数は数えない |
| [GB38](_completed/GB38-wasm-threads-false-deadlock-help-rule.md) | 不具合（デッドロックの判定の誤り。待つスレッドがほかのチャンクを手伝う条件の誤り） | チャネルで待つスレッドが、ワーカーが計算中で一時的に空いていないだけのときも未着手のチャンクを自分のスタックの上で始めるため（`help_one`）、待つ相手を自分の下に積んで進めなくなり、正しい生産者と消費者のプログラムがデッドロックと判定される。 | 承認済み（2026-12-24、D-75）: D1。チャネルで待つスレッドは、ほかのスレッドが計算している間は、自分が進まなくても終わると分かるチャンクだけを手伝い、ほかのチャンクは空いたスレッドに残す。仕様に書いてある規則を変える |
| [GB39](_completed/GB39-mask8x32-crosses-cpu-version-boundary.md) | 不具合（メモリ安全性。CPU の版をまたぐ呼び出しのレジスタの不一致） | AVX2 版の関数が `mask8x32` を渡すか受け取る呼び出しで、値とメモリが壊れる。版の境界で広いとみなす型の一覧 `WIDE_VECTORS` に `<32 x i1>` がなく、渡し方の違う portable 版を呼ぶことが原因である。 | 不要 |
| [GB40](_completed/GB40-linalg-pivot-tolerance-false-singular.md) | 不具合（数値の誤り。特異行列の判定が、行と列の単位で変わる） | 行ごとに大きさが違う正則行列を `det`・`slogdet`・`solve`・`inv` が特異と判定する。原因は、ピボットを行列全体の最大要素に比例する絶対値のしきい値 `eps * n * max\|A\|` と比べることである。 | 承認済み（2026-12-24、D-75）: D1。`det` と `slogdet` は LU 分解のピボットをそのまま掛け、結果が 0（`-inf`）になるのはピボットがちょうど 0 のときだけにする。`max_abs_slice` の走査がなくなり、`lu_solve` は速くなる |
| [GB41](_completed/GB41-svd-rotation-threshold-never-settles.md) | 不具合（数値計算の誤ったエラー。反復の終了条件が、丸め誤差より厳しい） | 条件の良い行列の `svd` 系の関数と `Polynomial.fit` が `DidNotConverge` を返す。原因は、片側 Jacobi 法の回転のしきい値 `eps` が内積の丸め誤差より小さく、直交した列を回転し続けることである。 | 不要 |
| [GB42](_completed/GB42-cholesky-solve-batched-factor-vector-rhs.md) | 不具合（数値の誤り。中間結果のベクトルを行列として読む） | 因子のバッチとベクトルの右辺を渡した `cholesky_solve` が、誤った形と値か、誤った `ShapeMismatch` を返す。原因は、1 回目の `solve_triangular` が返す `[..., n]` の中間結果を、2 回目が `n` 行の行列として読むことである。 | 不要 |
| [GB43](_completed/GB43-einsum-ellipsis-different-ranks-trap.md) | 不具合（誤ったトラップ。`...` を、オペランドの軸の数より多いラベルに置き換える） | `...` の軸の数が違うオペランドを渡した `einsum` がトラップする。原因は、`...` をどのオペランドでも最大の軸の数のラベルに置き換えるため、軸の少ないオペランドのラベルが実際の軸より多くなることである。 | 不要 |
| [GB44](_completed/GB44-net-accept-unix-drops-closed-client-on-macos.md) | 不具合（データの消失。`accept` の後の `setsockopt` の失敗を、切れた接続とみなす判断の誤り） | macOS で Unix ソケットのクライアントが書いて閉じた後の `accept_unix` が、`setsockopt(SO_NOSIGPIPE)` の `EINVAL` を切れた接続とみなし、届いたデータごと接続を捨てる。 | 不要 |
| [GB45](_completed/GB45-maybe-result-blocks-keep-arc-owners-and-drop-time.md) | 不具合（観測できる値と、解放の時点。ビルダーの操作をインライン展開する条件の漏れ） | `Maybe { }`・`Result { }` の中では、`Arc.strong_count`・`Arc.try_unwrap` の結果と `Drop` の動く時点が、すべての経路で仕様と違う。原因は、ビルダーの展開が、参照カウントや `Drop` を観測できる値の有無を調べずに継続を埋め込むことである。 | 承認済み（2026-12-24、D-75）: D1。`Maybe { }`・`Result { }` の継続を呼び出し側の制御フローとして実行する今の動作を残し、所有者の数と解放の時点を仕様に定める。`return!` の再帰は、深さによらないスタックのままである |
| [GB46](_completed/GB46-private-case-hides-own-active-pattern.md) | 不具合（正しいプログラムの拒否。名前の解決の順序の誤り） | 自分のアクティブパターンのケース `Empty` をパターンに書くと、`pattern_case` がほかのモジュールの `private` なケースのエラーをそのまま返してアクティブパターンの検索に進まないため、`E1022` で拒否される。 | 不要 |
| [GB47](_completed/GB47-instance-overlap-budget-counts-disjoint-heads.md) | 不具合（正しいプログラムの拒否。インスタンスの重複検査の数え方の誤り） | `register_iterator_instance` が `Iterator` のすべての組を数え、`head_constructor` が `dyn`・`Rc`・関数・固定長配列・SIMD・参照に鍵を付けないため、重なり得ない組が 1024 の上限を使い切り、正しいプログラムが `E1017` で拒否される。 | 不要 |
| [GB48](_completed/GB48-function-type-alias-parameter-count.md) | 不具合（正しいプログラムの拒否。シグネチャの引数を数える時点の誤り） | `def twice :: Step = \x -> x * 2`（`Step` は `i64 -> i64` の別名）が、型別名を展開する前の構文解析でシグネチャの引数を数えるため、`E1006` で拒否される。 | 不要 |
| [GB49](GB49-elementary-functions-exceed-one-ulp.md) | 不具合（数値の精度。文書の精度の約束との不一致） | 双曲線関数、`sinc`、`f32` の `atan2`、`logaddexp` は、誤差のある途中の値を倍精度（`atan2` は単精度）に丸めてからさらに計算するので、誤差が文書の約束の 1 ulp を超える。 | 承認済み（2026-12-24、D-75）: D1（`Math.logaddexp` と `Math.logaddexp2` の誤差の約束を、結果が 0 に近いときだけ緩める）と D2（double-double を使わず、低位の項を最後の 1 段だけで足す式に替える。どの関数も今より遅くしない） |
| [GB50](GB50-complex-functions-nan-from-intermediate-overflow.md) | 不具合（数値の誤り。途中の値のオーバーフローとアンダーフロー） | `Complex` の累乗・双曲線・指数・平方根・対数・除算は、結果が表せる値でも、途中の `-inf * 0`、`inf / inf`、`hypot` や比のオーバーフローとアンダーフローで、NaN・`inf`・桁を失った値を返す。 | 不要 |
| [GB51](GB51-idle-host-thread-silences-deadlock-report.md) | 不具合（デッドロックの判定の誤り。PR36 によるデグレ） | PR36 が tzroutine を起動しない `export` から入口の印を外したため、`Mutex` などを 1 度使ったホストのスレッドが走っているスレッドに数えられたままになり、本当のデッドロックが報告されずに止まる。 | 不要 |
| [GB52](GB52-std-functions-reject-function-and-reference-elements.md) | 不具合（正しいプログラムの拒否。std の本体の書き方） | `PriorityQueue`・`SmallVec`・`Map`・`HashMap`・`HashSet`・`Vec`・`List`・`Array` の 44 関数は、要素が関数や参照のとき、std の本体の書き方（名前のない `ref mut` の先への保存、ローカル変数を貸した呼び出しの結果、`for` の中の move）が所有権の規則に触れるため、`E1013`・`E1014` で拒否される。 | 不要 |
| [GB53](GB53-nan-inside-keys-breaks-library-orders.md) | 不具合（誤った結果。std の比較関数が、整列と二分探索に必要な順序になっていない） | NaN を含むキーがあると `PriorityQueue.pop`・`sort_by` の順と `Vec.bsearch`・`Array.bsearch`・`SmallVec` の比較の結果が誤るのは、std の比較関数が `Ord` を先に調べ、決まらないときだけ NaN を見る（または NaN を等しいとみなす）ため、狭義弱順序にならないからである。 | 承認済み（2026-12-24、D-75）: D1（B の `sort_by` だけ）。NaN を含むキーを昇順でも降順でも最後に置き、仕様の 1 文を変える。NaN の検査はループの外へ出し、NaN のない入力の並べ替え・取り出し・探索を今より遅くしない |
| [GB54](_completed/GB54-effects-callbacks-in-exclusive-slices.md) | 不具合（効果の検査の誤り。属性が禁じる効果を持つ関数を受理する） | 排他スライスで受け取った関数値を呼ぶ関数が `@no_trap` などの検査を通り、実行するとトラップする。`open_type` の型の走査が排他スライスの要素を見ず、閉じた関数とみなすことが原因である。 | 不要 |
| [GB55](GB55-cpu-functions-accepted-by-check-fail-to-build.md) | 不具合（受理したプログラムを、一部のターゲットと水準のビルドが拒否する） | `check` が受理した `@cpu` 関数のビルドが失敗する。マスクを返す関数を AVX-512 版から呼ぶと `-O0` の FastISel が内部エラーになり、呼び出し先の中で 256-bit ベクトルを関数値に渡すと、ビルドの `multiversion` だけが `E1005` を出す。 | 承認済み（2026-12-24、D-75）: D1。`@cpu` 関数が呼ぶ関数の中の、256-bit ベクトルを渡す関数値の呼び出しを受理し、中継関数で動かす。今ビルドできるプログラムの IR は変わらない |
| [GB56](GB56-tensor-digitize-decreasing-bins-right-flag.md) | 不具合（誤った結果。二分探索の側の選び方の誤り） | 単調減少の `bins` で境界に等しい値が隣のビンに入る。`digitize` が反転した `bins` を検索するときに、`m - idx` で戻る向きに加えて `SearchSide` も入れ替えるため。 | 不要 |
| [GB57](GB57-tensor-quantile-positions-and-interpolation.md) | 不具合（誤った結果。要素の型での位置の計算と、補間の式の誤り） | 大きい `f16`・`f32` のテンソルの中央値と分位点が違う要素になり、無限大や大きな値では NaN や無限大になる。`eval_sorted_quantile` が位置を要素の型で計算し、隣の要素の差をそのまま補間に使うため（`f16` の `linspace` も点数の変換で 0 と NaN になる）。 | 不要 |
| [GB58](GB58-net-wasm-close-wakes-read-and-write.md) | 不具合（誤った結果と、終わらない待機。Node.js のグルーの、閉じたハンドルの扱い） | wasm32（Node.js）で `close` すると、待っている `read` はハンドルの検査より先に送信終了を返し、待っている `write` は `entry.waiters` に入らないため終わらない。 | 不要 |
| [GB59](_completed/GB59-diagram-types-escape-region-braces.md) | 不具合（ツールの出力。Mermaid のエスケープの漏れ） | `ref {r} T` を持つ型が 1 つあると型の図全体を Mermaid が拒否する。classDiagram のメンバーのエスケープ（`escape.rs` の `member`）が `{`・`}`・`:` を置き換えないことが原因。 | 不要 |
| [GB60](_completed/GB60-diagram-ownership-false-transitions-and-lost-events.md) | 不具合（ツールの誤った出力。所有権の図と表） | 受理されたプログラムに `Moved → Borrowed` や `Dropped → Borrowed` の遷移が描かれ、101 件目からの出来事が注記なしで消える。出来事をソースの順に 1 本の列へつなぐこと、`return` の `drop` の位置が式の先頭であること、`truncated` と `conv` を読まないことが原因。 | 承認済み（2026-12-24、D-75）: D1。`Moved` と `Dropped` の後の出来事をその前の状態から描き、図が静的近似であることを文書に書く |
| [GB61](_completed/GB61-lsp-rename-misses-uses.md) | 不具合（言語サーバー。名前の索引の抜け） | 名前の索引が `do!` の最後の名前、`and!` の右辺、`t[^i, j]` の `i`、配列の長さの定数を落とし、ビルダーの操作と `main` の役割も調べないため、受理された名前の変更がプログラムの意味を変える。 | 不要 |
| [GB62](_completed/GB62-type-annotation-in-do-body-has-no-reference.md) | 不具合（型の参照の収集の抜け。言語サーバー・警告・知識グラフ） | 型の参照の収集が `ExprKind::Computation` の文の型注釈を読まないため、`do!` のある本体の注釈の型で名前の変更が拒否され、`W1005` も出ない。 | 不要 |
| [GB63](_completed/GB63-pattern-view-of-owned-function-rejected.md) | 不具合（仕様が受理すると書いているプログラムの拒否。型が借用を持つかの判定の誤り） | 共有借用の先・コレクションの要素・リストの tail にある `Owned.Function`（とそれを含む値）をパターンで束縛すると `E1012` になる。原因は、`eval_match` と `TypedMatchArm::views` が使う `carries_loans` が、所有関数値を借用を持ちうる値と数えることである。 | 不要 |
| [GB64](_completed/GB64-consuming-list-arm-rejects-owned-functions.md) | 不具合（仕様が受理すると書いているプログラムの拒否）と、仕様の記載漏れ（関数値を持つ要素の扱い） | 所有リストの `p :: rest` や `[\|a, b\|]` は、要素の中に関数型があると `E1012` になる。原因は、`eligible_phase2_list_arm` が `carries_loans` の真の要素を消費する腕の候補から外すことで、借用を持たない `Owned.Function` まで外れ、仕様にもこの制限がない。 | 承認済み（2026-12-24、D-75）: D1。`Owned.Function` のリストの分解だけを受理し、借用を持ちうるほかの要素を拒否することを仕様に書く |
| [GB65](_completed/GB65-marker-constraints-not-entailed-structurally.md) | 不具合（正しいプログラムの拒否。型クラスの制約の含意の判定の漏れ） | 文脈の `Copy<'a>`・`Send<'a>`・`Sync<'a>` から、`'a` を含むレコードやタプルの同じ制約が認められず、`E1027`（制約の伝播では `E1017`）になる。原因は、`Classes::entails` が型の等しさだけを比べ、`is_copy` などが文脈を受け取らずに型変数を偽とすることである。 | 不要 |
| [GB66](GB66-pure-function-type-nested-lambda-rejected.md) | 不具合（正しいプログラムの拒否。続けて書いたラムダの引数をまとめる処理の誤り） | 続けて書いたラムダを、`Checker::lambda` は `pure` な期待型の引数の数までまとめず、`normalize_definition` は `pure` な結果の境界を越えてまとめるため、仕様で同じ関数とされる書き方が `E1003` か `E1006` で拒否される。 | 不要 |
| [GB67](GB67-tensor-set-functions-merge-elements-with-nan.md) | 不具合（誤った結果。等値の判定） | `Tensor.unique`・`isin` など 7 つの集合の関数は、整列用の `total_cmp` が NaN を含む 2 つの要素に返す 0（同順位）を「等しい」と読むため、`(1, nan)` と `(2, nan)` のような違う要素を 1 つにまとめる。 | 承認済み（2026-12-24、D-75）: D1。7 関数の型に `Hash<'a>` を足し、NaN を含む要素だけを `Hash` で区別する。NaN のない入力は今より遅くしない |
| [GB68](GB68-tensor-correlate-same-shorter-left-window.md) | 不具合（誤った結果。切り出す位置の誤り） | `correlate Same` の結果が、第 1 引数が短く偶数の長さのとき `np.correlate` から 1 つずれる。畳み込み用の開始位置 `(min - 1) / 2` を、引数の順で逆順になる相互相関にもそのまま使うため。 | 不要 |
| [GB69](GB69-tensor-stack-cov-arange-edge-arguments.md) | 不具合（余分なトラップ、足りないトラップ、誤った結果。引数の検査の漏れ） | `stack` は階数の低いビューでトラップし、`cov` は 2^32 個の変数で形とデータの合わないテンソルを返し、`arange_f64` は商のアンダーフローで空になる。階数の比較、`volume` による要素数の検査、個数の下限 1 がそれぞれ抜けているため。 | 不要 |
| [GB70](GB70-netpoller-retry-after-descriptor-exhaustion.md) | 不具合（ランタイム。一時的な失敗を、プロセスが終わるまで覚えている） | 最初のソケットの待機が `EMFILE` と重なると `tzr_netpoll_init` が「始められない」と記録し、以後の待機が 1 つにつき OS スレッドを 1 本使う。 | 不要 |
| [GB71](GB71-net-reuse-port-macos-documentation.md) | 不具合（文書の誤り。実装は変えない） | 文書は macOS の `reuse_port` も接続を負荷分散すると書くが、実際は最後に `bind` した listener がすべての接続を受け取る。 | 不要 |
| [GB72](GB72-net-wasm-keepalive-and-unix-socket-results.md) | 不具合（文書と違う結果。Node.js のグルーの 3 件） | wasm32（Node.js）の keep-alive の時間が秒未満で切り捨てられて設定されず、ディレクトリがない `bind_unix` が `PermissionDenied` になり、`close_unix_listener` がソケットファイルを消す。 | 承認済み（2026-12-24、D-75）: D1。`close_unix_listener` がソケットファイルを消すことを、wasm32 の違いとして文書に書く |
| [GB73](GB73-explain-pages-describe-removed-editions.md) | 不具合（文書。コンパイラに埋め込んだ診断の説明が、今の言語と違う） | G81 の edition の廃止で `src/explain/` が直されず、14 ページが使えないコマンドと設定を勧め、`E0004`・`E1005`・`E1025`・`E1026` のページに今の言語と違う文がある。 | 不要 |
| [GB74](GB74-reference-names-missing-from-std.md) | 不具合（文書。`tsuzuri-docs` の本文にある関数名の誤り） | `tsuzuri-docs` の 4 ページが存在しない関数名を 7 つ挙げていて、使うと `E1002` になる。ページにある名前が標準ライブラリにあるかを確かめる検査がない。 | 不要 |
| [GB75](GB75-lone-surrogate-trap-kind.md) | 不具合（診断。トラップの種別の誤り） | `runtime_kind` が関数名の一部で種別を決め、`@tz.utf8string.from_string` を数値のトラップに分類するため、UTF-8 への変換の失敗が種別 12 ではなく 10 で報告される。 | 不要 |
| [GB76](GB76-interpolated-ref-and-nullary-call-documents.md) | 不具合（文書。補間の借用の規則と、引数のない関数の型と呼び方の誤り） | 仕様とリファレンスが、受理される補間の中の `ref` 付き一時値を `E1013` と書き、引数のない 9 つの関数の型を `unit -> T` と書いている（コンパイラの動作は正しい）。 | 不要 |
| [GB77](GB77-diagram-missing-transitions-effect-colors-packed-layout.md) | 不具合（ツールの誤った出力。図と表の内容の漏れと誤り） | `transitions` の遷移、`calls` の色、`layout` の `@packed` と符号なし整数の位置が欠けるか誤る。ガードとペイロードのテストを見ない `named`、`_x`・`return`・引数を扱わない抽出、`effects` に書かれない語の検査、ビット位置のない `layout` の行が原因。 | 不要 |
| [GB78](GB78-lsp-rename-across-path-dependents.md) | 不具合（言語サーバー。複数のプロジェクトにまたがる参照の抜け） | 名前の変更と参照の検索が、リクエストしたファイルの属する 1 つのプロジェクトの索引だけを使うため、パス依存の利用側の呼び出しが編集されず `E1002` になる。 | 不要 |
| [GB79](GB79-lsp-definition-of-generated-locals.md) | 不具合（言語サーバー。コンパイラが作ったローカル変数の情報が、利用者の名前の情報を隠す） | コンパイラが作ったローカル変数の情報が、同じ範囲の利用者の名前より先に選ばれるため、定義への移動が自分自身か束縛先へ移動し、ホバーが違う型を表示する。 | 不要 |
| [GB80](GB80-lsp-rename-edits-tzlib-cache.md) | 不具合（言語サーバー。書き換えてはいけないファイルへの編集） | 名前の変更の対象の検査が依存パッケージのソースを利用者のファイルとして扱うため、`.tzlib` の展開先への編集が返され、次のビルドで元に戻って `E1002` になる。 | 不要 |
| [GB81](GB81-vec-append-order-contradicts-argument-rule.md) | 不具合（文書。引数の順序の規則と、std の関数の動作の食い違い） | `Vec.append [1, 2] [3]` は `[3, 1, 2]` になり、`append` は F# の順だという引数の規則と食い違う。原因は、延ばす側を最後に取る意図した順序を、規則の文が例外として書いていないことである。 | 承認済み（2026-12-24、D-75）: D1。`Vec.append` の動作を変えず、引数の順序の規則に例外を書く |
| [GB82](GB82-checksum-runtime-functions-declared-readonly.md) | 不具合（LLVM への誤った約束。今は結果に影響しない） | 検査和の C の関数 3 つは、初回に CPU の判定結果を変数へ保存するのに、`checksum_cpu.ll` で `readonly` と宣言されている。誤った結果になるプログラムは見つかっていないが、LLVM への約束が実際の動作と違う。 | 不要 |
| [GB83](GB83-guide-denies-early-return-and-let-patterns.md) | 不具合（コンパイラに組み込んだガイドの文が、言語の変更に追いついていない） | `tsuzuri guide --level 1` が、使える 2 つの書き方（早期リターンと `let` のタプルのパターン）を「ない」と説明する。原因は、NS04 と B11 で機能を足したときに `guide/language.md` の 35 行と 96 行を直さなかったことである。 | 不要 |
| [GB84](_completed/GB84-simplify-keep-value-when-place-replaces-it.md) | 不具合（メモリ安全性。型付き AST の簡約が、値を場所に置き換える条件の漏れ） | `for item in { queue }` や `let current = state` の後で元の変数に代入すると、簡約器が値を取り出すブロックや `let` を、残る式が場所かどうかを調べずに取り除くため、既定の最適化で解放済みのメモリか代入後の値を読む。 | 不要 |
| [GB85](_completed/GB85-simplify-preserve-explicit-ref-temporary-lifetime.md) | 不具合（メモリ安全性。型付き AST の簡約が、明示的な `ref (値)` の一時値の寿命を変える） | 簡約器が、`ref (値)` の一時値のスコープになっていたブロックか `let` を取り除くため、一時値の `Drop` が文の終わりより遅れて、解放済みのメモリを読むかデッドロックになる。ループの融合は、引数の一部にある `ref (値)` を使う前に解放する。 | 不要 |
| [GB86](_completed/GB86-fusion-delays-drops-of-callee-locals.md) | 不具合（誤った最適化。配列の融合が、関数やブロックの値を呼び出し元のスコープへ移す） | 配列の融合が、関数や内側のブロックの束縛を呼び出し元のブロックへ並べるため、それらが持つ値（利用者の `Drop`、`Rc`・`Arc`、`DataChannel` の送信側）の解放が、呼び出し元の残りの文の後まで遅れる。 | 不要 |
| [GB87](_completed/GB87-simplify-borrowed-callback-copy-dangles.md) | 不具合（メモリ安全性。型付き AST の簡約が、借りた関数値を、寿命の短いコピーに置き換える） | `ref (A -> B)` を受け取り同じ参照を返す関数の結果を呼ぶとクラッシュするのは、`inline_call` が引数の借用を、展開したブロックの中に作ったクロージャのコピー `$fn` の借用に置き換えるためである。 | 不要 |
| [GB88](_completed/GB88-fusion-panics-on-new-element-type-and-lost-binding.md) | 不具合（コンパイラのパニック。配列の融合が、コード生成の受け取れない型付き AST を作る） | `Array.filter` の後に要素の型を変える `Array.map` と、作った配列を写して読み返す関数が、融合の作る組み込み関数がコード生成のフォールバックの一覧にないことと、融合の計画が写した配列の変数を捨てることにより、既定の設定でコンパイラのパニックになる。 | 不要 |
| [GB89](_completed/GB89-fusion-loses-negative-length-and-heap-limit-traps.md) | 不具合（最適化の誤り。前の融合が残した長さの検査を、次の融合がトラップしない式として扱う） | 要素ごとに配列を作る二重のループなどで、前の融合が残した長さの検査を次の融合がトラップしない式として扱うために、負の長さや wasm32 のメモリーの上限のトラップが、既定の設定で消えるか、別のトラップが先に起きる。 | 不要 |
| [GB90](_completed/GB90-no-trap-accepts-negative-vec-capacity.md) | 不具合（効果の検査の誤り。`@no_trap` が、トラップする関数を受理する） | `@no_trap` の検査が、負の容量でトラップする `Vec.with_cap`・`Vec.reserve`・`Vec.reserve_mut` を、効果の表がトラップしない組み込み関数に分類しているために受理する。 | 承認済み（2026-12-24、D-75）: D1。負の容量を `@no_trap` が禁じるトラップに数え、0 以上と証明できる呼び出しだけを受理する。検査だけの変更で、IR は変わらない |
| [GB91](_completed/GB91-drop-order-spec-and-implementation-mismatches.md) | 不具合（`Drop` の実行順。A〜C は実装の誤り、D・E と B の一部は仕様の記述の誤り） | 利用者の `Drop` の順が仕様と 5 か所で違い、`own` のコールバックの特殊化と再帰共用体の簡約では最適化レベルでも順序が変わる。 | 承認済み（2026-12-24、D-75）: D1（コールバックの特殊化を 1 つも減らさずに、利用者のコードを実行する解放の順だけを仕様に合わせる）・D2（再帰共用体の仕様に、実際の順を書く）・D3（途中で抜けたリテラルの要素を、1 つのループで後ろから解放する）・D4 と D5（仕様を実装に合わせる） |
| [GB92](GB92-packed-record-derived-decode-range-check.md) | 不具合（`deriving (Decode)` が作るコード。入力の範囲の検査がない。仕様に決まりがないので、決定が要る） | `@packed` のレコードの `deriving (Decode)` は、フィールドを宣言の型で読んで普通のレコード式で組み立て、`@bits` の幅と比べないため、幅に入らない数値を別の値に変えて `Ok` を返す。 | 承認済み（2026-12-24、D-75）: D1。ビット幅に入らない数値を `NumberRange` で拒否する。型の範囲の検査をビット幅の範囲の検査に置き換えるので、復号は速くなる |
| [GB93](GB93-tsv-empty-first-field-dropped.md) | 不具合（標準ライブラリ。不正な入力の検査の漏れ） | `decode_text` が空行の判定のために行頭の空白を飛ばした位置から最初のフィールドを読むので、`tsv ()` では行頭の区切りのタブまで飛ばされ、空の 1 列目がエラーにならずに値が左の列へずれる。 | 不要 |
| [GB94](GB94-tensor-codec-malformed-input-checks.md) | 不具合（標準ライブラリ。不正な入力の検査の漏れと、書き出しと読み込みの上限の不一致） | `TensorCodec` に、ZIP エントリの範囲の重なり、1 記号だけの Huffman 符号の長さ、積がちょうど 2^62 の形、64 MiB を超える Safetensors のヘッダー（`Json.parse` の上限）、メタデータの重複したキーの検査の漏れか誤りがあり、不正な入力の受理、誤った種類のエラー、読めないファイルの書き出しが起きる。 | 承認済み（2026-12-24、D-75）: D1。`Json` に公開関数 `parse_within` を足し、`Json.TooLarge` の表示の文を変える。`Json.parse` と復号は今より遅くしない |
| [GB95](GB95-io-try-functions-report-earlier-stdio-error.md) | 不具合（標準入出力。前の呼び出しのエラーを、今の呼び出しの結果として返す） | 標準ストリームで一時的なエラーが起きると、C のストリームのエラー指示子を `io.c` が今の呼び出しの結果として読むため、その後の `IO.try_puts` は失敗を返し続け、`IO.try_gets` は終端を返さない。 | 不要 |
| [GB96](GB96-bufio-read-line-resumed-after-error.md) | 不具合（標準ライブラリ。行の区切りの判定が、今回の呼び出しで読んだバイトだけを見る） | `BufIo.read_line` が今回の呼び出しで追記したバイト数だけで行末と終端を判定するため、エラーの後に呼び直すと `\r` が残るか、改行のない最後の行が `Ok false` になる。 | 不要 |
| [GB97](GB97-bufio-file-reads-above-1gib.md) | 不具合（標準ライブラリ。1 回のシステムコールの上限を、`ByteRead` のインスタンスが利用者に返す） | `BufIo` の `File.Handle` のインスタンスが長さを切り詰めずに `File.read_into` へ渡すため、1 GiB を超える読み込み先かバッファでは、読める入力が `invalid input` になる。 | 不要 |
| [GB98](GB98-io-gets-then-file-stdin-loses-buffered-bytes.md) | 不具合（標準入出力。同じ標準入力を読む 2 つの API の片方だけが先読みバッファを持つ） | `IO.gets` が標準入力を先読みバッファへ取り、`File.stdin ()` の読み込みは記述子 0 を直接読むため、行と一緒に届いた続きのバイトが欠けるか、入力を待ち続ける。 | 承認済み（2026-12-24、D-75）: D1。実行ファイルと WASI で、`IO.gets` と `File.stdin ()` が 1 つの先読みバッファを共有する。`IO.gets` は行をまとめて写すので今より速くなり、`File.read` の経路は変わらない。共有できない場合は仕様に書く |
| [GB99](GB99-gpu-relaxed-nonfinite-constant-invalid-wgsl.md) | 不具合（誤ったトラップ。WGSL として無効なカーネルを出す） | 無限大か NaN の `f32`・`f16` の `const` を使う緩いカーネルは、`Wgsl::expression` が値によらず `bitcast<f32>(<bit 列>u)` の定数式を出すため、WebGPU がシェーダーを拒否して呼び出しがトラップする。 | 不要 |
| [GC01](GC01-gpu-accepted-kernels-without-valid-wgsl-or-spirv.md) | 不具合（誤ったトラップ。カーネルの出力の抜け） | `()` の比較と代入、1 関数で 8,192 バイトを超える変数、左辺と違う整数型のシフト量を使うカーネルは受理されるが、WGSL の出力が空のオペランドと変数のサイズを調べず、SPIR-V の出力が型の違うシフト量を拒否するため、GPU デバイスでの呼び出しがトラップする。 | 承認済み（2026-12-24、D-75）: D1。`var` の合計が 8,192 バイトを超える緩いカーネルを `E1017` にする。ほかのカーネルの WGSL と SPIR-V は変わらない |
| [GC02](GC02-app-bundle-publication-deletes-or-refuses-existing-output.md) | 不具合（データの消失と誤った拒否。出力先にあるものの判定の誤り） | `publish` が配置に失敗した項目も自分の出力とみなして取り除くため同時のビルドのバンドルなどが消え、`existing_info` が 1 MiB の上限と XML の文字の検査を使うため自分のバンドルを `E2003` で拒む。 | 不要 |
| [GC03](GC03-plist-date-with-multibyte-character-panics.md) | 不具合（コンパイラのパニック） | `valid_date` がバイト数だけを確かめて `&str` を決まった位置で切るため、ASCII でない文字を含む 20 バイトの日付で、`E2001` の代わりにパニックする。 | 不要 |
| [GC04](GC04-macos-thin-lto-debug-info-lost.md) | 不具合（デバッグ情報の消失） | リンクに `-object_path_lto` を渡さないため、ThinLTO の object を Clang が `dsymutil` の実行前に消し、デバッグ情報が空になる。 | 不要 |
| [GC05](GC05-macos-lld-thinlto-cache-flag.md) | 不具合（リンカーに渡す引数の誤り。正しいプログラムがビルドできない） | `thinlto_native_link_args` が `ld64.lld` にない ELF 用の引数 `--thinlto-cache-dir` を渡すため、macOS の LLD で ThinLTO のリンクが失敗する。 | 不要 |
| [GC06](GC06-default-o0-backend-documents.md) | 不具合（文書。PB42 の変更が反映されていない） | `-O0` の build と run は対応する構成で高速バックエンドを自動で選ぶのに、PB42 の変更が仕様・README・安定性の文書に反映されておらず、既定を llvm と書いている。 | 不要 |
| [GC07](GC07-language-reference-contradictions.md) | 不具合（文書と診断メッセージ。後のチケットの変更が、文書の一部にしか反映されていない） | 後のチケットで動作が変わったときに一部の節だけが直されたため、文書と E1015 のメッセージに、E0004 になる記号の借用や古い上限・既定値などの誤った説明が残っている。 | 承認済み（2026-12-24、D-75）: D1 の案 A（匿名共用体の正準順序は、今の実装のまま文書に書く）と D2 の案 A（`tsuzuri test` で簡約と融合が動かないことを文書に書く） |
| [GC08](GC08-decoders-report-later-error-before-duplicate-key.md) | 不具合（標準ライブラリ。エラーの種類と位置の誤り） | 重複キーの後ろに別の誤りがあると、`Json.decode_utf8` は `next_token` がキーとコロンを一度に読むため、`Cbor.decode` は `members_at` がほかの誤りのないときだけ重複を調べるため、いちばん前の誤りである重複キーを報告しない。 | 不要 |
| [GC09](GC09-streaming-json-decode-misreads-user-error-offset.md) | 不具合（標準ライブラリ。エラーの種類と位置の誤り） | `Json.decode_utf8` は `error.offset >= 0` を外側のテキストの誤りの印に使うため、手書きの `decode` が位置のあるエラーを返すと残りを調べず、`Json.deserialize` と違うエラーを返す。 | 不要 |
| [GC10](GC10-json-put-raw-ignores-depth-limit.md) | 不具合（標準ライブラリ。上限の検査がない） | `Json.put_raw` は段数の検査がある `open_writer` を通らないため、開いている段と合わせて 128 段を超える値も書き、`Json.parse` が `TooDeep` で拒否するテキストを `Ok` で返す。 | 不要 |
| [GC11](GC11-wasi-env-var-nul-and-pre-1970-mtime.md) | 不具合（WASI のランタイム。native と同じ規則の一部が実装されていない） | `os-wasi.c` が変数名の NUL を検査せず、1970 年より前の時刻を符号なしの大きい値として上限に丸めるため、WASI の `Env.var` と `File.stat` の結果が native と違う。 | 承認済み（2026-12-24、D-75）: D1。WASI の更新時刻を符号付きで読み、2262 年より後の時刻を区別できないことを仕様に書く |
| [GC12](GC12-gpu-reduce-operand-order-undocumented.md) | 不具合（仕様の抜け。`Gpu.reduce` の前提条件） | `Gpu.reduce` は間隔 128 から 1 の順で縮約するため、3 要素以上で要素の順序が入れ替わり、交換律を満たさない `combine` では `Array.fold`・`Parallel.reduce` と違う値になるが、仕様も std の説明もこの条件を書いていない。 | 承認済み（2026-12-24、D-75）: D1。`Gpu.reduce` の今の順序を変えず、`combine` に交換律が要ることを文書に書く |
| [GC13](GC13-app-bundle-resource-checks-late-and-link-chain-escape.md) | 不具合（診断の時期と、入力の検査の漏れ） | ディレクトリの中の検査がビルド後の `copy_tree` にあるため入力の誤りの報告が遅れ、`link_stays_inside` が途中のリンクをたどらず段数だけを数えるため外を指すリンクがコピーされる。 | 不要 |
| [GC14](GC14-plist-deep-data-lines-differ-from-plutil.md) | 不具合（文書が約束したバイト列との違い） | `write_base64` が行の長さとインデントの深さを 8 で止めないため、深さ 9 以上の `<data>` の改行とインデントが `plutil` の出力と違う。 | 不要 |
| [GC15](GC15-os-interrupted-reaches-the-caller.md) | 不具合（文書の誤りと、再試行の抜け） | `Interrupted` は返らないという仕様の文が `*_ctx` のキャンセルの説明と矛盾し、`opendir`・`mkdir`・`stat` などの呼び出しには `EINTR` の再試行がない。 | 不要 |
| [GC16](GC16-windows-dir-ls-of-a-drive-lists-its-root.md) | 不具合（パスの変換の誤り） | `tz_os_wide_ex` が `C:` にも `\*` を付けて検索パターンを `C:\*` にするため、相対パスの `C:` がドライブのルートの一覧になる（Windows では未実行）。 | 不要 |
| [GC17](GC17-freestanding-object-refers-to-memset-pattern16-and-bzero.md) | 不具合（文書が約束した外部シンボルの一覧との違い） | C ライブラリがないことを LLVM に伝えていないため、配列を定数や 0 で埋めるコードが `memset_pattern16` と `bzero` の呼び出しに置き換わる。 | 承認済み（2026-12-24、D-75）: D1。Apple のターゲットの `--freestanding` で `memset_pattern16` を生成しないようにし、`bzero` を仕様の一覧に足す。定数で埋めるループは遅くならない |
| [GC18](_completed/GC18-thinlto-unify-equal-struct-layouts.md) | 不具合（コード生成の誤りと性能。ThinLTO が関数をほかの unit へ取り込むときに、呼び出しと呼ばれる関数の型がずれる） | ThinLTO を使うビルド（既定の `-O3` で IR が 192 KiB 以上のとき自動）で、固定長配列を値で渡す wasm32 の呼び出しが `unreachable` でトラップし、native では別モジュールの小さい関数がインライン展開されない。原因は、本体が同じ LLVM 構造体に型ごとの別の名前が付いたまま unit に分かれ、関数の取り込みで片方の名前だけが置き換わって、呼び出しと定義の型が食い違うこと。 | 不要 |
| [GC19](_completed/GC19-wake-an-idle-processor-after-handoff-and-yield.md) | 不具合（活性。スケジューラーの起こし忘れ） | 標準入力の読み取りなどで空いた P が使われず、走れる tzroutine が呼び出しの終わりまで走らないことがある。原因は、`tzr_handoffp` が P を空きにした後でほかの P の環を見ず、`tzr_after_yield` と `tzr_injectglist` の一部の経路が G を列に入れた後で空きの P を起こさないことである。 | 不要 |
| [GC20](_completed/GC20-refresh-running-record-after-blocking-call.md) | 不具合（活性。プリエンプションの信号を別の OS スレッドに送る） | ファイルを読んだ後に計算を続ける tzroutine がプリエンプトされず、プログラムが終わらないことがある。原因は、`tzr_exitsyscall_for` の速い経路が、ほかの OS スレッドの呼び出しの間の P を取り戻したときに P の記録（`runm`・`run_lo`・`run_hi`）を書き直さず、`SIGURG` が別の OS スレッドに送られることである。 | 不要 |
| [GC21](_completed/GC21-preempt-loops-of-bulk-copies-and-fills.md) | 不具合（活性。プリエンプションの検査を入れる場所の漏れ） | `Array.copy` や `Array.fill` などをくり返すループがプリエンプトされず、ほかの tzroutine が走らない。原因は、検査を入れる規則が `@llvm.memcpy` などを軽い呼び出しとみなして検査を入れず、信号のハンドラーが C ライブラリの中に届いた信号を捨てることである。 | 不要 |
| [GC22](_completed/GC22-keep-readiness-for-every-waiter-of-a-socket.md) | 不具合（活性。netpoller の起こし忘れ） | 同じソケットを 2 つ以上の tzroutine が待つと、データや接続が届いているのに 1 つが眠り続けるか、誤って `TimedOut` を返す。原因は、エッジトリガーの 1 回の通知が 1 つの tzroutine だけに渡り、その前に `EAGAIN` を受け取ったほかの tzroutine がソケットを見直さずに眠ることである。 | 不要 |
| [GC23](_completed/GC23-wasm-heap-grows-every-round.md) | 不具合（WebAssembly のヒープの、空きブロックを選ぶ規則。メモリが足りるプログラムの中断） | 小さい配列をまとめて作り、大きい配列を 1 個作って捨てるループが、wasm32 と wasm64 で 1 回ごとにヒープを伸ばして 195 回で中断する。原因は、大きい要求のために空きブロックを見送る規則（@tz.heap.alloc_slow と @tz.slab.alloc_page）に、1 回の探索で見送る個数の上限がないこと。 | 不要 |
| [GC24](_completed/GC24-type-level-const-comparisons-evaluated-at-64-bits.md) | 不具合（誤った値。型の位置で使う定数を、リテラルの型を決めずに 64 ビットで計算する） | `fast_eval_expr` がリテラルの型（既定は `i32`）を決めずに比較の両辺を 64 ビットで計算するため、同じ定数が、型の位置と値の位置で違う値になる。 | 不要 |
| [GC25](GC25-fast-backend-tzroutine-stack-bound.md) | 不具合（高速バックエンド。`tzroutine` のスタックの見積もりの不足） | `tzroutine` のスタックの見積もりが、高速バックエンドが frame に足す領域（大きい定数の slot、大きい phi のコピー先、vector のレーンごとの退避）を数えないので、小さいスタックが選ばれ、正しいプログラムがスタックオーバーフローで終わる。 | 不要 |
| [GC26](_completed/GC26-fusion-replaces-borrowed-or-late-array-length-by-its-count.md) | 不具合（メモリ安全性と、誤った最適化。融合が、消した配列の長さを借用ごと置き換え、初期化関数の捕捉を要素数の式より先に評価する） | 消した配列の `t.length` を、融合が借用ごと要素数の値に置き換えるためパニックか SIGSEGV になり、初期化関数の捕捉を要素数の式より先に評価するため別の値になる。 | 不要 |
| [GC27](_completed/GC27-function-guard-condition-read-as-pattern.md) | 不具合（正しいプログラムの拒否。パーサーが、関数ガードのアームを条件とパターンのどちらに読むかの判定の誤り） | `guard_predicate` が字句の表だけで条件とパターンを分けるため、修飾名の関数の呼び出し・`bool` のフィールド・添字・`\|>` の条件がパターンとして読まれ、`E0002`・`E1020` で拒否される。 | 承認済み（2026-12-24、D-75）: D1。大文字の名前に引数を付けた関数ガードのアームは、いつもパターンと読む |
| [GC28](GC28-rwmutex-readers-starve-under-continuous-writers.md) | 不具合（並行処理。読み手が待ち続ける） | 2 つ以上の tzroutine が `RwMutex.with_write` を呼び続けると、書き手の解放が待っている読み手を中に入れず、起こされた読み手も待つ書き手の数を見て断られるため、`with_read` と `SyncMap.load` が書き込みが全部終わるまで待つ。 | 承認済み（2026-12-24、D-75）: D1。書き込みの終わりに起こされても入れず、その後 1 ms たった読み手を、待つ書き手より先に入れる。遅れた読み手がいることは、ロックの語の 1 ビットで持つ |
| [GC29](GC29-select-first-choice-of-new-tzroutines-is-not-random.md) | 不具合（並行処理。乱数の種の混ぜ方の不足） | 乱数の種が「定数 ^ 記録の番地」のまま混ざっていないため、新しい tzroutine と新しい OS スレッドの 1 回目の `select` は、一様乱数ではなく、ほとんどが同じアームを選ぶ。 | 不要 |
| [GC30](GC30-parallel-fold-partial-combine-trap-contract.md) | 不具合（仕様の誤った約束と、それに基づく提案） | 有理数の和と積は途中の値が範囲を超えるとトラップし、途中の値はチャンクの分け方で変わるので、`Parallel.fold` と `Array.fold_monoid` の片方だけがトラップする。両方がトラップするという仕様の約束と、`--report parallel` の提案が誤っている。 | 承認済み（2026-12-24、D-75）: D1。仕様の約束を狭め、`--report parallel` は、有理数でも途中のトラップの注意を付けて提案を続ける。並列の計算は変わらない |
| [GC31](_completed/GC31-new-fixed-array-reports-e1005.md) | 不具合（誤ったプログラムでのコンパイラのパニック） | 構文解析器は `new` の後の `[T; N]` を受理するが、型検査は配列かリストだけだと仮定して `unreachable!` に達するので、仕様に書かれた `E1005` の代わりにパニックする。 | 不要 |
| [GC32](GC32-wasm-more-than-1000-parameters.md) | 不具合（ロードできないモジュールの生成。WebAssembly の関数の引数の上限） | 1 KB の固定長配列を関数値か dyn のメソッドに渡すと、build は成功するが、V8 がモジュールを CompileError で拒否する。原因は、関数値・dyn のスロット・組み込みの補助関数と一部の名前で呼ぶ関数が値を集約型のまま受け取り、LLVM がスカラー 1 個につき 1 個の WebAssembly の引数に分けること。 | 不要 |
| [GC33](_completed/GC33-type-level-constant-expressions-rejected.md) | 不具合（正しいプログラムの拒否。型の中の定数式の単一化・評価・名前の解決） | 未確定の長さの式をすぐ不一致にする単一化、演算子ごとのトラップの検査、`Lib.SIZE.Lib` を作る名前の組み立ての誤りにより、型の中の正しい定数式が `E1003`・`E1026`・`E1002` で拒否される。 | 不要 |
| [GC34](_completed/GC34-operator-result-drops-operand-borrows.md) | 不具合（メモリ安全性。算術演算子の結果に残るオペランドの借用を、借用検査が落とす） | 算術演算子のオペランドは結果の型にかかわらず呼び出しの間だけの借用（`E::BorrowOperand`）として渡されるので、結果に残るオペランドへの参照を借用検査が見落とし、`step 1 + step 10` のような式が破棄された値を読みます。 | 承認済み（2026-12-24、D-75）: D1（演算子の結果がオペランドを借用する条件を広げ、「中身だけ」と示せる本体は今と同じく受理する。本体がほかの関数を呼ぶインスタンスの一部は `E1013`・`E1014` になる）と D2（ヘルプと仕様に、受理される `own` の `def` の書き方を載せる）。生成するコードは変わらない |
| [GC35](_completed/GC35-hidden-drops-in-effect-checks-and-fusion.md) | 不具合（効果の解析の誤り。属性が禁じる効果を持つ関数を受理し、融合の条件も誤る） | 関数値・`dyn`・チャネルのハンドルなどに入った値の `Drop` を `State::drop_functions` が数えないため、それを捨てる関数が `@no_trap`・`@no_alloc`・`@terminates` の検査で受理され、既定の最適化ではループの融合が `Drop` を配列を作る式のトラップより先に実行する。 | 承認済み（2026-12-24、D-75）: D1（型が中身を表さない値を捨てる関数は、プログラムの中のどの `Drop` も実行しうるとみなす。今は受理されるプログラムの一部が `E1031` になる）と D2（トラップを追い越す `Drop` は、融合したループの後へ移して融合を残し、移せない組だけ融合をやめる） |
| [GC36](_completed/GC36-effect-check-counts-drops-that-never-run.md) | 不具合（効果の検査の誤り。`E1031` と `E1033` の誤った拒否） | `src/effects.rs` の `scan_root` が、借用して読むだけの式の型が持つ `Drop` を数え、`drop_functions` が弱参照の先の `Drop` も数えるため、何も捨てない関数と契約が `E1031`・`E1033` で拒否される。 | 不要 |
| [GC37](_completed/GC37-rec-required-on-std-function-from-instance.md) | 不具合（再帰の検査の誤り。正しいプログラムを `E1019` で拒否し、利用者には直せない） | `src/recursion.rs` の `check_graph` が、循環に入った std の関数にも `rec` を求めるため、型クラスの実装から `Array.contains` などを呼ぶと、`fn rec` と書いても `E1019` で拒否される。 | 不要 |
| [GC38](_completed/GC38-fmt-refuses-accepted-layouts.md) | 不具合（誤った拒否。フォーマッタの出力が、元と同じ構文木にならない） | `{` で始まるプレースホルダー、行の途中の最初のアームに揃えたアーム、まれな 4 つのレイアウトを、`spacing` と `Layout::before` が別の構文木になる形で出力するため、`tsuzuri fmt` が `E2000` で拒否し、ディレクトリ全体の整形も止まる。 | 不要 |
| [GC39](_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md) | 不具合（診断の `certain` の修正案の誤り） | `W1001` の修正案が省略記法のフィールド名まで書き換えて `tsuzuri fix` 全体が `E2008` で止まり、`E1040` の修正案は新しい名前がローカル変数に解決するかを調べないため、プログラムの結果が警告なしに変わる。 | 不要 |
| [GC40](_completed/GC40-counted-loop-rejected-in-computation-body.md) | 不具合（仕様が受理を約束するプログラムの拒否。構文解析の抜け） | `do!`・`let!`・`do` の文か末尾の `return 式` がある本体では、文を読む `computation_statement` の `for` の分岐が `in` しか受け付けないので、仕様にある `for i = a to b do` と `downto` が `E0002` で拒否される。 | 不要 |
| [GC41](_completed/GC41-api-diff-active-pattern-payloads.md) | 不具合（A: 互換性の検査の抜け。B: 報告の文） | ケースが 2 つ以上のアクティブパターンのペイロードの型が変わっても、`add_items` が結果の型を `'T` に置き換えるため `api-diff --effective` は `0 breaking` を返し、型検査の後にだけ現れる変更は、書かれたままの形を報告に使うため前後が同じ文になる。 | 不要 |
| [GC42](_completed/GC42-declared-capture-constraint-not-checked-at-calls.md) | 不具合（型検査。宣言した制約の検査の抜け） | `Type::can_capture` が型変数を真と判定し、宣言した `Capture<'a>` が関数の定義の簡約で消えるため、`Rc`・`Drop` 型・`ref mut`・`Mutex` などを渡す呼び出しが受理される。 | 不要 |
| [GC43](_completed/GC43-mcp-tz-check-ignores-capabilities.md) | 不具合（診断の抜け。MCP サーバーが権限の検査を呼ばない） | `tz_check` は `analyze_all` の成功だけで OK と答え、CLI が解析の後に呼ぶ `check_capabilities` を呼ばないので、`E1036` で拒否されるプロジェクトを正しいと答える。 | 不要 |
| [GC44](_completed/GC44-mcp-root-removed-from-wrong-paths.md) | 不具合（診断の表示。ルートのパスを消す範囲の誤り） | `scrub` がパスの境界を見ずにルートの文字列を本文と JSON の全体から消し、ルートの外のパスは絶対パスのままか `.` になるので、`tz_check` などが実在しないパスや絶対パスを答える。 | 不要 |
| [GC45](GC45-fast-wasm-select-large-phi.md) | 不具合（高速バックエンドの wasm32。phi の同時代入の誤り） | wasm32 の `edge` の重なりの判定が、`select` が local に置いた phi の slot のアドレスを見落とすので、先に書き換えた phi の新しい値を読む（今の Tsuzuri のプログラムからは出ない形）。 | 不要 |
| [GC46](_completed/GC46-store-memo-key-skips-second-callback-call.md) | 不具合（メモリ安全性。借用検査が「調べ済みの呼び出し」を見分ける鍵の不足） | 借用検査が調べ済みの呼び出しを見分ける鍵（`store_key`）に `Arg` の `locked`・`hides`・`origin`・`part` などの欄がないので、同じコールバックの 2 つ目の呼び出しの検査が省かれ、ロックの外に残した参照が解放済みのメモリを読みます。 | 不要 |
| [GC47](GC47-missing-unreachable-warning-anonymous-union-bigint.md) | 不具合（到達不能の警告の抜け。網羅性検査が、リテラルどうしと、型テストとリテラルを比べていない） | 網羅性検査が、匿名共用体に包まれたリテラルと `BigInt` のリテラルに毎回新しいキーを付け、型テストとも比べないため、重複したリテラルや型テストの後のリテラルに `W1003` が出ない。 | 不要 |
| [GC48](GC48-timer-stop-discards-values-sent-by-the-program.md) | 不具合（値の消失。捨てる値の区別の不足） | `Timer`・`Ticker` の `stop` と `reset` が、チャンネルのバッファーの値を誰が送ったか調べずに捨てるため、プログラムが送った値がエラーなしに消える。 | 承認済み（2026-12-24、D-75）: D1。`Timer.stop` と `Timer.reset` は、タイマー自身が送った時刻だけを捨て、プログラムが送った値を残す。チャンネルの送受信の処理は変わらない |
| [GC49](GC49-iter-lines-keep-final-carriage-return.md) | 不具合（標準ライブラリの誤った値） | 行の反復子の `next` が、`\n` の見つからない最後の行でも末尾の `\r` を行末の一部として除くので、`"ab\r"` の行の長さが 3 ではなく 2 になる。 | 不要 |
| [GC50](GC50-const-rejects-char-ascii-and-fixed-float-casts.md) | 不具合（正しいプログラムの拒否。コンパイル時評価の未対応） | `std/Char.tz` の 6 つの関数が `const def` でなく、定数の `cast` に固定小数点・有理数と 2 進浮動小数点の組がないため、仕様が使えると書いている計算が `E1026` で拒否される。 | 不要 |
| [GC51](GC51-fmt-prefix-operator-in-parentheses.md) | 不具合（整形の規則の不統一） | パーサーが丸括弧の中の式の範囲を括弧まで広げるので、フォーマッタが前置演算子の位置を `(` と記録し、2 項演算子と同じ空白を入れて `(-1)` を `(- 1)` に変える。 | 不要 |
| [GC52](GC52-mcp-server-writes-package-store.md) | 不具合（文書の約束に反するファイルの書き込み） | `src/mcp/` が `InMemoryScope` に入らないので、`.tzlib` の依存があるプロジェクトを読むたびに、`Project::load` がビルドキャッシュの保存先へパッケージを展開する。 | 不要 |
| [GC53](GC53-mcp-text-limits-differ-from-schema.md) | 不具合（ツールの出力と、スキーマ・文書の数値の誤り） | 本文が CLI 用の 2,000 文字などの上限で切られるので、`limit` と `budget` の宣言や `truncated` と本文が合わず、JSON の入れ子の上限も文書の 128 ではなく 127 段である。 | 承認済み（2026-12-24、D-75）: D1。`tz_brief` のスキーマの既定値を、実装に合わせて直す |
| [GC54](GC54-mcp-follows-link-swapped-after-check.md) | 不具合（検査と使用の間の競合。ルートの外のファイルの読み込み） | リンクの検査と読み込みが同じ名前を別々に引くので、その間にファイルがリンクに置き換わると、ルートの外のファイルの行が答えに現れる。 | 承認済み（2026-12-24、D-75）: D1。最後の要素の置き換えを防ぎ、途中のディレクトリの置き換えからは守らないことを文書に書く |
| [GC55](_completed/GC55-dyn-method-callback-frees-stack-environment.md) | 不具合（メモリ安全性。関数値の環境をスタックに置く条件と、捕捉した値を借用で渡す条件の誤り） | `dyn` のメソッドにラムダ式を渡すか、その部分適用をコールバックにすると、スタックの環境が `free` されるか捕捉した値が 2 回解放される。原因は、本体が `DynDispatch` の関数を、`src/call_specialization.rs` の `new_with_limits` と `can_borrow` が「仮引数を使わない」と読むこと。 | 不要 |
| [GC56](_completed/GC56-dyn-slot-adapter-parameter-count.md) | 不具合（誤った値とメモリ安全性。vtable のアダプターの型が、ディスパッチの呼び出しの型と違う） | 引数の一部だけを名前で受け取るインスタンスを `dyn` の値で呼ぶと、結果がアドレスになるか不正な `free` で終わる。原因は、`src/llvm.rs` の `dyn_adapter` が、アダプターの引数をクラスの宣言ではなくインスタンスの関数の引数の数で作り、ディスパッチの呼び出しと型が食い違うこと。 | 不要 |
| [GC57](_completed/GC57-unreachable-move-gives-away-live-slot.md) | 不具合（メモリ安全性。解放計画が、経路の届かないムーブを、格納場所を引き継げるムーブと答える） | 分岐の中のジャンプの後ろに変数を書くと、生きているその変数の格納場所に別の分岐の値が書かれ、解放済みのメモリを読むか 2 回解放する。原因は、`src/llvm_drop_plan.rs` の `move_out` と `finish` が、経路の届かないムーブにも `dead_after` を真にすること。 | 不要 |
| [GC58](_completed/GC58-pattern-takes-part-of-meeting-slot.md) | 不具合（メモリ安全性。分岐が合流するスロットを、分岐の中のパターンが引き継がないようにする検査の誤り） | 入れ子のレコードを分解し、`if` の片方の分岐だけで作り直すと、新しい値の一部が解放され、解放済みのメモリを読むか 2 回解放する。原因は、`src/llvm_forward.rs` の `take_part` が、一番外側の格納場所の名前を、合流するスロットの名前の集合から探すこと。 | 不要 |
| [GC59](_completed/GC59-for-source-dropped-before-body-locals-on-return.md) | 不具合（メモリ安全性。ジャンプで抜けるときの解放の順序の誤り） | 一時的なコレクションを回す `for` の本体から `return` か例外で抜けると、要素を借用した本体の変数の `Drop` が、解放済みのメモリを読み書きする。原因は、`for_each`（`src/llvm_control.rs`）が走査元をスコープに入れず、本体の変数より先に解放される一時値の一覧に残すこと。 | 不要 |
| [GC60](_completed/GC60-recursive-cell-reused-while-value-is-bound.md) | 不具合（メモリ安全性。再帰共用体のセルを再利用する条件の誤り） | `match` の腕が対象の値の全体を変数に束縛すると、セルの再利用（PM21）の解析が、アドレスのスロットを通る取り出しと 32 バイトを超える値のスロットの引き継ぎを見落とし、使用中のセルか null の指す場所に新しいノードを書くため、値が変わるか SIGSEGV で終わる。 | 不要 |
| [GC61](_completed/GC61-dyn-slot-store-facts-by-vtable-slot.md) | 不具合（メモリ安全性。借用検査が、`dyn` のメソッドの呼び出し先を引数の数で探す。同じ誤りで、安全なプログラムも拒否する） | 引数の一部だけを名前で受け取るインスタンスの `dyn` のメソッドが参照を格納しても `E1013` にならず、解放済みのメモリを読む（逆に、安全なプログラムも拒否する）。原因は、`src/ownership/call_facts.rs` の `store_candidates` が、`dyn` の呼び出し先を vtable のキーとスロットではなく引数の数で集めること。 | 不要 |
| [GC62](_completed/GC62-let-rec-direct-call-sees-slice-writes-to-captured-array.md) | 不具合（誤った結果。捕捉した変数が書き換えられないことの判定の漏れ） | `let rec` の関数が値で捕捉した固定長配列を排他スライスで書き換えると、後の `let rec` グループからの呼び出しだけが書き換え後の値を返す。原因は、直接呼び出しの可否を決める `mutated`（`src/closures_rec.rs`）に、排他スライスを作る `Slice` の節がないこと。 | 不要 |
| [GC63](_completed/GC63-ensures-body-needs-its-own-scope-for-early-return.md) | 不具合（メモリ安全性。早期リターンで解放する範囲の誤り） | `@ensures` があり本体が 1 つの式だけの関数で、引数の中から `return` すると、`tsuzuri run` の既定の設定で、初期化されていないポインターが解放されるか、待っている引数の `Drop` が動かない。原因は、簡約が本体の `Block` を消した後、`bind_with_next`（`src/llvm/emitter_expr.rs`）が本体のスコープを開かずに早期リターンの飛び先を記録すること。 | 不要 |
| [GC64](_completed/GC64-recursive-cell-leaf-lost-across-alternatives.md) | 不具合（所有権。空になったセルだけを解放する条件の誤り） | 候補が 2 つ以上ある腕が同じ変数を再帰共用体の違う深さに束縛すると、セルの解析が最初に見た候補の書き込みだけで取り出した葉を数え、値の残ったセルを空とみなして `@tz.free` だけで解放するため、利用者定義の `Drop` が実行されないか、メモリが漏れる。 | 不要 |
| [GC65](GC65-random-binomial-small-p-and-btpe-acceptance.md) | 不具合（値の誤り。二項分布の標本） | `Random.pcg64_binomial` は、`1.0 - p` を丸めてから対数を取るので `p` が約 1e-13 より小さいと標本の平均がずれるか常に 0 になり、BTPE の最後の判定でスターリングの補正項の符号と定数を誤っているので、棄却するはずの値をまれに受理する。 | 不要 |
| [GC66](_completed/GC66-const-def-nested-vec-push-skips-nesting-limit.md) | 不具合（コンパイラの異常終了。定数評価の資源上限の検査漏れ） | 定数評価の `mut_vec_call` が、変更した `Vec` を持つレコードや配列の `depth` を直さないので、値の入れ子 128 の上限が働かず、深い値でコンパイラのスタックがあふれる。 | 不要 |
| [GC67](_completed/GC67-std-lambda-ownership-errors-without-call-site.md) | 不具合（診断。位置の欠落） | 標準ライブラリの関数の中のラムダで見つかった所有権エラーに、利用者の呼び出しの位置が付かない。`first_call` が `E::Closure` を使用箇所と見なさず、呼び出し元をたどれないためである。 | 不要 |
| [GC68](GC68-bindgen-prune-deletes-other-generated-modules.md) | 不具合（ファイルの消失。古い生成ファイルを見分ける条件の誤り） | `bindgen --winmd` と `--objc` の後処理が、3 つの生成器に共通の `MARKER` だけで古いファイルを見分け、もとから空のディレクトリも消すので、別の生成器のモジュールや `.git/refs` が消える。 | 不要 |
| [GC69](GC69-winmd-shared-count-drops-length.md) | 不具合（FFI。長さの情報を失う宣言の生成） | `map_api_function` が、長さの引数をほかのバッファも指しているかを調べずに直前のバッファへまとめるので、残りのバッファの長さを決める引数が宣言から消える。 | 不要 |
| [GC70](GC70-freestanding-x86-64-rounding-calls-libm.md) | 不具合（文書が約束した外部シンボルの一覧との違い） | x86-64 の `--freestanding` の object が丸めの関数で libm の `floor`・`ceil`・`trunc` を参照し、C ライブラリなしでリンクできない。SSE4.1 のない既定の x86-64 で、LLVM が `llvm.floor` などを libm の呼び出しに変えるためである。 | 不要 |
| [GC71](GC71-random-uniform-high-and-extreme-parameters.md) | 不具合（A: 仕様の文の誤り。B: 値の誤り。計算の途中のアンダーフローとオーバーフロー） | `pcg64_uniform` が `high` を返すのは区間が狭いときなのに文書は逆の条件を書いており、`pcg64_f_dist`・`pcg64_beta`・`dirichlet`・`choice_weighted` は途中の値のアンダーフローとオーバーフローで NaN や誤った値を返す。 | 承認済み（2026-12-24、D-75）: D1。`Random.pcg64_uniform` の計算を変えず、`high` が出る条件を文書に書く。B は、今の式の結果が有限でないときだけ別の式で計算する |
| [GC72](GC72-format-parse-fill-characters-in-specification.md) | 不具合（仕様書の誤記） | 仕様の `Format.parse` の行が、文書の書き直しで「制御文字を拒否する」という誤った文になり、`\` の拒否と、種別と精度の組み合わせを検査しないことの説明も落ちた。 | 不要 |
| [GC73](GC73-winmd-unchecked-limits-break-generated-module.md) | 不具合（生成器。省く条件の抜け） | 64 KiB を超える構造体、範囲外の `[Constant]`、C の型が違う同じ entry point、129 個以上の引数を生成器が調べずに出力するので、生成したモジュール全体が `check` で失敗する。 | 不要 |
| [GC74](GC74-winmd-architecture-variants-take-the-name.md) | 不具合（生成器。`SupportedArchitecture` の確認の抜けと、名前を割り当てる順の誤り） | `emit_api_constant` が `SupportedArchitecture` を調べず、関数の名前を省くかどうかの判定より前に割り当てるので、x86 の定数の値と省いた関数が元の名前を取る。 | 不要 |
| [GC75](GC75-winmd-decodes-unused-attributes.md) | 不具合（生成器。正しいメタデータの拒否と、過大なメモリ使用量） | `custom_attributes_for` が、生成器の読まない属性の引数まで復号して文字列を複製するので、配列の引数でファイル全体が拒否され、同じ blob を指す行の数だけメモリが増える。 | 不要 |
| [GC76](GC76-winmd-name-collisions-renamed-silently.md) | 不具合（生成器。文書の命名規則と、名前の衝突の扱いの違い） | `bindgen --winmd` は名前の衝突した関数・定数・型を `W2002` で省かずに警告なしで `_2` に改名し、一覧に `OpenPath` を足すと `open_path` の呼び出しが別の関数を呼ぶ。`ModuleNames::alloc_value` と `alloc_type` が衝突を呼び出し側に伝えないためである。 | 承認済み（2026-12-24、D-75）: D1。名前の衝突した宣言は、先に割り当てたものだけを生成し、残りを `W2002` で省く |
| [GC77](_completed/GC77-captured-seq-closure-clone-calls-null.md) | 不具合（メモリ安全性。`Seq` の状態のボックスを複製する関数の抜け） | `Seq.unfold`・`Seq.map` などの列を捕捉した関数値を 2 回呼び出すか複製すると異常終了するか、何も出力せずに終了コード 0 で終わる。`sequence_state` が作る状態のボックスのディスクリプタで `clone` が null のまま、`@tz.closure.clone` がそれを呼び出すことが原因である。 | 不要 |
| [GC78](_completed/GC78-pure-check-misses-element-instances.md) | 不具合（純粋性の検査の抜け。`Domain.run` ではメモリ安全性） | `pure def` と `Domain.run` が、補間・要素ごとの比較・`Hash`・`Display` から呼ばれる副作用のあるインスタンスを受理する。原因は、`src/pure_rules.rs` の `scan_body` がこれらの式を「効果なし」と扱い、呼ばれるメソッドを調べないこと。 | 不要 |
| [GC79](_completed/GC79-seq-hidden-state-capture-check.md) | 不具合（メモリ安全性。データ競合。`Seq` が隠す値の `Capture` の検査の抜け） | `Rc` を状態に持つ `Seq` を tzroutine へ渡すプログラムが受理され、データ競合で解放済みのメモリを読む。`Seq.__state` が関数値の環境に隠す `env` と `state` に、`Capture` の検査がないことが原因である。 | 不要 |
| [GC80](_completed/GC80-trap-return-stale-tracked-entry-double-free.md) | 不具合（メモリ安全性。トラップの境界の追跡表に、解放済みのブロックが残る） | 境界の中で確保されたブロックを通常の object の関数か別のスレッドが解放しても、境界の追跡表から記録が消えないため、その後のトラップが二重解放かホストのブロックの解放を起こす。 | 不要 |
| [GC81](_completed/GC81-shared-libraries-share-tsuzuri-alloc.md) | 不具合（メモリ安全性。公開アロケータのシンボルの解決の誤り） | 共有ライブラリが `tsuzuri_alloc` と `tsuzuri_free` を弱い定義のまま export するため、macOS の dyld が別の実行ファイルやライブラリの定義にまとめ、確保と解放の allocator が食い違って異常終了かメモリの漏れになる。 | 不要 |
| [GC82](_completed/GC82-affected-tests-ignore-const-type-manifest-changes.md) | 不具合（ツールの誤った答え。変更の影響を調べる対象の漏れ） | `test --affected` は本体のハッシュが変わった関数からしかテストを探さず、`const` の値・型の宣言・マニフェストの変更と宣言の削除を変更として扱わないので、失敗するテストを選ばずに終了コード 0 で終わる。 | 不要 |
| [GC83](_completed/GC83-repl-merge-replaces-wrong-items.md) | 不具合（値の誤り、受理した定義の消失、正しい入力の拒否。REPL が置き換える項目の選び方と置く位置の誤り） | REPL の `merge` が入力の項目を 1 つずつ別々に置き、鍵を 1 つでも共有する項目を丸ごと置き換えるため、同じファイルの再 `:load` で値が変わるか正しいファイルが拒否され、パターンのほかの名前・別のインスタンス・ローカルな `and` を持つ関数が消え、`let` の後の同名の `def` が使われない。 | 承認済み（2026-12-24、D-75）: D1。同じファイルを `:load` し直したときは、前の `:load` が入れた項目を全部置き換える |
| [GC84](_completed/GC84-terminates-recursion-through-function-values.md) | 不具合（効果の検査の誤り。データに入れた関数値を通る再帰を `diverge` に数えない） | データに入れた関数値を通る再帰を `@terminates` が受理し、配列の融合も先に起きるトラップを消す。原因は、`src/effects.rs` が再帰を関数の参照の循環だけで見つけ、たどれない呼び出しの印を要約から消すこと。 | 承認済み（2026-12-24、D-75）: D1。自分を受け取る型の関数値の呼び出しを、終わらないかもしれない呼び出しとみなす。`i64 -> i64` のような関数値の呼び出しと、その融合は変わらない |
| [GC85](_completed/GC85-no-trap-accepts-negative-parallel-count.md) | 不具合（効果の検査の誤り。`@no_trap` が、トラップする関数を受理する） | 個数が負だとトラップする `Parallel.init` 系の 3 つの呼び出しを `@no_trap` が受理する。原因は、`src/effects.rs` の `builtin_facts` が `Parallel` の組み込み関数をまとめて「トラップしない」とし、個数の式を調べないこと。 | 承認済み（2026-12-24、D-75）: D1。負の個数を `@no_trap` が禁じるトラップに数え、0 以上と証明できる呼び出しだけを受理する。検査だけの変更で、IR は変わらない |
| [GC86](_completed/GC86-no-trap-array-rest-and-active-pattern-index.md) | 不具合（効果の検査の誤り。正しい関数の拒否と、トラップする関数の受理） | `@no_trap` が、必ず範囲内の配列の残りパターンを拒否し、アクティブパターンの引数の範囲外の添字を受理する。原因は、`src/effects.rs` のパターン用の免除がリテラルの添字だけを対象とし、利用者が書いた引数にも及ぶこと。 | 不要 |
| [GC87](GC87-file-close-hangs-after-trapped-read.md) | 不具合（ハング。トラップで飛ばされる後始末） | `File.read` がハンドルの使用数を増やした後に `tsuzuri_alloc` を呼ぶため、確保の失敗のトラップが使用数を戻す処理を飛ばし、通常ファイルの `File.close` が使用の終わりを永久に待つ。 | 不要 |
| [GC88](_completed/GC88-kg-missing-implicit-call-edges.md) | 不具合（ツールの誤った答え。呼び出しの関係の漏れ） | 知識グラフの `calls` と `tested_by` は特殊化前の本体に書かれた呼び出しだけから作られ、演算子・`Drop`・既定のメソッド・関数制約・`dyn` を通る呼び出しが入らないので、`kg callers`・`kg tests-for`・`test --affected` が関係する関数とテストを落とす。 | 不要 |
| [GC89](_completed/GC89-layout-block-span-and-repl-statement-boundaries.md) | 不具合（A: 構文木の範囲の誤りによる、正しい入力の拒否と診断の位置の誤り。B: REPL の文の区切りの誤り） | `layout_block` が補う `()` の範囲に次の字句を使うため、`;` か `let` で終わるブロックの `E1003` が次の宣言を指し、REPL の `:load` が次の文の先頭を前の文に含める。文と `;` の間のコメントでも、REPL の区切りが誤る。 | 不要 |
| [GC90](_completed/GC90-trap-position-prefix-match.md) | 不具合（診断の位置の誤り。トラップの地点を文字列の部分一致で探す） | `run` がトラップの地点を標準エラーの部分一致で探すため、`2:10` のトラップが `2:1` と報告され、`--json` の `span` と `trap.site` も誤る。 | 不要 |
| [GC91](GC91-trap-kind-table-lists-18-of-20.md) | 文書の誤り（トラップの番号の表と式） | NS01 と D16 が `TrapKind` を 20 種類に増やしたときに仕様の表と `site` の式が直されず、文書の式で解読すると違うトラップの理由になる。 | 不要 |
| [GC92](GC92-find-skips-dyn-hkt-and-computed-lengths.md) | 不具合（検索の結果の漏れと誤り） | `tsuzuri find` の独自の型の構文解析器が `dyn`・`'f<'a>`・計算した配列の長さを読めず、読めない宣言を黙って飛ばし、定数の名前の長さを変数として扱うので、宣言が検索から漏れ、長さの違う配列が `exact` になる。 | 不要 |
| [GC93](GC93-audit-unclassified-gpu-and-main-thread-builtins.md) | 不具合（権限の監査の漏れ。分類の表の更新漏れ） | `src/capabilities.rs` の権限の表に後から足された GPU の操作と `MainThread.after` がなく、特殊化されないジェネリック関数を調べていないことも示さないので、`tsuzuri audit` がライブラリの使う権限を `used: none` と報告する。 | 承認済み（2026-12-24、D-75）: D1。`Gpu.map2`・`Gpu.reduce`・`Gpu.matmul` と `_relaxed` に `gpu`、`MainThread.after` に `time` の権限を求める |
| [GC94](GC94-kg-queries-stop-at-std-without-note.md) | 不具合（ツールの出力と文書の説明の不足） | `kg path`・`callees`・`callers` はプロジェクトか std のどちらか 1 つの知識グラフだけをたどる設計で、std の関数で止まったことを出力にも利用者向けの文書にも書かないので、経路や呼び出し元がないと誤解させる。 | 不要 |
| [GC95](GC95-repl-output-lost-on-trap.md) | 不具合（出力の消失） | `run_process` と `capture` が失敗のときに診断だけを返し、集めた標準出力を捨てるため、REPL のアクションがトラップか時間切れの前に書いた出力が表示されない。 | 不要 |
| [GC96](GC96-repl-display-name-captured.md) | 不具合（正しい入力の拒否。生成したコードの名前が、利用者の名前に隠される） | REPL が式の表示のために足す `Display.display (ref it)` がセッションの `let` と同じスコープにあるため、利用者の `Display` が型クラスを隠し、以後のすべての式が `E1007` になる。 | 不要 |
| [GC97](_completed/GC97-contract-tests-early-return.md) | 不具合（A・B は契約のテストの生成の誤り、C は最適化による `@ensures` の検査の漏れ） | 契約から生成するテストが本体の複製の `return e` を構文の上で書き換えるため、判定を誤るか `E1003` で全体が止まる。`tsuzuri run` でも、関数値を返す関数の早期 `return` が `@ensures` の検査より前に移され、検査が飛ばされる。 | 不要 |
| [GC98](_completed/GC98-process-run-overlap-sigpipe-and-inherited-pipe.md) | 不具合（異常終了。プロセス全体の設定を、重なる呼び出しがそれぞれ保存して戻す競合） | `Process.run` がプロセス全体の SIGPIPE の設定を呼び出しごとに保存して戻すため、重なるとプロセスが SIGPIPE で終わるか無視の設定が残り、Linux では `pipe` と `fcntl` の間に起動した別の子がパイプの端を引き継いで呼び出しが戻らない。 | 不要 |
| [GC99](_completed/GC99-file-write-to-broken-pipe-ends-process-by-sigpipe.md) | 不具合（異常終了。SIGPIPE を止める場所の誤り） | macOS は `write` の SIGPIPE をプロセスへ送るので、書くスレッドだけのマスクでは止まらず、スレッドが 2 つ以上あるプログラムの `File.write`・`File.write_slice` がプロセスを終わらせ、`File.write_all`・`writes`・`append` は SIGPIPE をまったく止めていない。 | 承認済み（2026-12-24、D-75）: D1。`IO.*` の書き込みは `try_` の付く関数も含めて壊れたパイプでプロセスを終える今の動作を文書に書き、回復には `File.write_slice (File.stdout ())` を案内する。A と B の修正は、1 回の `File.write` のシステムコールを今より増やさない |
| [GD01](_completed/GD01-concurrent-io-gets-mixes-lines-over-1025-bytes.md) | 不具合（データの混入。1 行を読む途中でロックを放す） | `tz_io_read_line_inner` がバッファを広げるたびに行の途中で `stdin` のロックを放すため、2 つ以上のスレッドが `IO.gets` を呼ぶと、1,026 バイト以上の行がエラーなしに別の行と混ざる。 | 不要 |
| [GD02](_completed/GD02-closed-std-descriptor-reused-by-opened-file.md) | 不具合（データの混入。閉じた標準ストリームの記述子の番号を、別のファイルが受け取る） | 記述子 0〜2 が閉じたまま起動すると、最初に開いたファイルやソケットがその番号を受け取り、番号を予約も記録もしていないので、`IO.*` の入出力がそのファイルや通信相手に混ざって成功を返す。 | 不要 |
| [GD03](_completed/GD03-prove-pipes-tuple-equality-pattern-parameters.md) | 不具合（仕様が対応すると書いている正しいプログラムの拒否） | 仕様が対応すると書いている形のうち、パイプラインと組の比較を `src/prove_smt.rs` の翻訳が拒否し、名前だけでない引数の後の契約の行を `src/parse_control.rs` の `explicit_lambda` が読まずに `E1033` にする。 | 不要 |
| [GD04](GD04-mutual-tail-calls-lose-the-guarantee-and-overflow-the-stack.md) | 不具合（深い再帰の異常終了。保証された末尾呼び出しの条件の実装の誤り） | `tail_reusable_byval_params` が書き込んでよい引数を型ごとの集合で決め、`emit_tail` が `&&`・`\|\|` の右辺を自己呼び出しがあるときしか末尾位置にしないため、文書がスタックを一定に保つと約束する相互再帰の末尾呼び出しが診断なしに通常の呼び出しになり、深さ 10 万〜30 万回で `stack overflow` になる。 | 承認済み（2026-12-24、D-75）: D1（`&&`・`\|\|` の右辺を保証の位置に加える）と D2（保証が消えている組だけ、関数に引数を書く領域のポインターを 1 つ足す。今は写さない引数は写さず、`Arc` などとの組も保証する） |
| [GD05](_completed/GD05-simplify-inlined-lambda-copies.md) | 不具合（最適化。インライン展開の後の「1 回だけ使う変数」の判定が、展開の前の判定と違う） | ローカルのラムダのインライン展開がループを呼び出し側へ持ち込み、`single_use_locals` がループの前の変数の使用回数まで 2 以上にするため、`-O1` 以上で配列が複製され、`@no_copy` の保証が破れる。 | 承認済み（2026-12-24、D-75）: D1。最後の使用と判定する条件を広げ、`-O0` を含むすべての設定で、余分な複製をなくす |
| [GD06](_completed/GD06-dyn-partial-application-order.md) | 不具合（仕様と実装の不一致。`dyn` のメソッドの段階の実行時点） | `dyn` のディスパッチの関数がクラスの宣言と同じ数の引数を持つため、部分適用ではインスタンスの最初の段階が実行されず、副作用の順・トラップの位置・実行の回数がレコードと違う。 | 承認済み（2026-12-24、D-75）: D1。`dyn` のメソッドの部分適用の順は今のままにし、仕様に例外を書く。1 回の間接呼び出しで引数を渡す形を保つ |
| [GD07](GD07-link-c-source-stale-binary.md) | 不具合（ビルドキャッシュ。内容だけでは結果が決まらないファイルをキーに使う） | `LinkInputs::is_cacheable` が通常のファイルをすべてキャッシュの対象にするため、`--link` の C のソースが読み込むヘッダーを変えても、キーが変わらず古い実行ファイルが使われる。 | 承認済み（2026-12-24、D-75）: D1。リンク入力があるビルドのキャッシュを残し、仕様の文を実装に合わせる |
| [GD08](GD08-f16-mean-and-variance-of-many-elements.md) | 不具合（標準ライブラリの数値計算。個数の変換のオーバーフローと、和の精度の不足） | `f16` の平均と分散が、個数を要素の型に変換して無限大にすることと、和を要素の型で累積することのために、長い入力で 0・NaN・外れた値になる。 | 承認済み（2026-12-24、D-75）: D1。`f16` の平均・分散・共分散を `f64` で累積する。型の判定はコンパイル時に消し、ほかの型のコードは 1 命令も変えない |
| [GD09](GD09-prove-counterexample-values-and-precondition-traps.md) | 不具合（A は診断の文、B は証明の前提の扱い、C は文書の漏れ） | `src/prove.rs` の `render` がリテラルの項と固定小数点の値を読まずに SMT-LIB の項や内部の名前を出し、`prove_function` が `@requires` の評価のトラップを本体の義務に混ぜて反例にし、満たす引数がない `@requires` の `proved` の意味が文書にない。 | 不要 |
| [GD10](GD10-prove-inlining-work-limit.md) | 不具合（性能。翻訳の量の上限の数え漏れ） | 証明のスクリプトの上限 50,000 個を `define` だけが調べるため、定義を作らない呼び出しの展開とトラップの条件の定義が数えられず、翻訳が呼び出しの数の 8 乗に比例して続く。 | 不要 |
| [GD11](GD11-exclusive-reference-in-tuple-parameter.md) | 不具合（正しいプログラムの拒否と、誤った説明の診断） | `external_loans` がタプルの引数の借用に排他の印を付けないため、`own` のタプルで受け取った排他参照への書き込みが `E1014` で拒否される。 | 承認済み（2026-12-24、D-75）: D1。`own` のタプルの引数にも排他の印を付け、成分を通した書き込みを受理する |
| [GD12](GD12-rename-union-named-like-module.md) | 不具合（言語サーバー。モジュール名としても読める修飾子を書き換える） | 名前の変更が、モジュール名としても読める `Shape.Circle` の修飾子を共用体の新しい名前に書き換えるため、編集後の再解析が失敗し、正しい変更が拒否される。 | 不要 |
| [GD13](GD13-jump-drops-waiting-argument-first.md) | 不具合（仕様と実装の不一致。ジャンプのときの解放の順） | `drop_on_jump` が、明示の `ref` が貸す一時値をスコープの変数として扱い、待っている `own` の引数の後に解放するため、仕様に書かれた解放の順と違う。 | 承認済み（2026-12-24、D-75）: D1。今の解放の順を仕様に書く。生成するコードは変わらない |
| [GD14](_completed/GD14-fused-output-allocated-before-producer-traps.md) | 不具合（最適化。融合がトラップの順序を変える） | wasm32 の既定の設定で、融合した 2 つ目の配列の `Vec.with_cap` が 1 つ目のループより前に置かれるため、要素のゼロ除算の代わりに `allocation failed` が報告される。 | 承認済み（2026-12-24、D-75）: D1。融合を 1 つも減らさず、2 つ目の配列を確保できなかったときだけ、1 つ目のループを実行してトラップを先に出し、その後で確保の失敗を報告する |
| [GD15](GD15-accept-flood-test-counts-refused-connections.md) | 不具合（テスト。OS に切られた接続を、届いたものとして数える） | テスト `accept_flood` が、OS に切られた接続の代わりを作らずに 200 個の到着を待つため、macOS でときどき時間切れになり、128024 ではなく 128000 で失敗する。 | 不要 |
| [GD16](GD16-help-test-options-and-stale-limits-in-documents.md) | 不具合（文書とヘルプ。後の変更が一部にしか反映されていない） | `--help` に `tsuzuri test` の 2 つのオプションがなく、README の特殊化の上限と `E1008` の文が古い。文書から `--help` への逆向きの検査がないことが原因である。 | 不要 |
| [GD17](_completed/GD17-regex-nullable-loop-priority.md) | 不具合（誤った値。正規表現の繰り返しの優先順位の誤り） | 空に一致できる本体を `+`・`{n,}`・`*` で繰り返すパターンで、`emit` と `emit_bnfa` の繰り返しの命令が優先順位を正しく表さないため、`find` と `captures` が違う範囲か、Rust の `regex` より長い範囲を返す。 | 不要 |
| [GD18](_completed/GD18-resident-body-edit-panics-or-misses-e1013.md) | 不具合（コンパイラのパニックと、メモリ安全性。常駐プロセスの解析の、差分の更新の漏れ） | 常駐プロセスが関数の本体の編集を差分で解析するとき、総称関数の新しい具体化で `lineage` の要素が足りずにパニックし、また Drop の環境の事実を計算し直さないため、`E1013` になるはずの解放済みメモリを読むプログラムを受理する。 | 不要 |
| [GD19](_completed/GD19-resident-knowledge-graph-loses-tests.md) | 不具合（ツールの誤った答え。常駐プロセスが知識グラフを作るときの、テストの抜け） | 常駐プロセスがスナップショットから知識グラフを作るとき、`fill_capture_from_snapshot` が `tests` と `benches` を空のまま渡すため、グラフからすべてのテストが消え、`test --affected` が失敗するテストを実行せずに成功する。 | 不要 |
| [GD20](_completed/GD20-moved-exclusive-reference-skips-kept-borrow.md) | 不具合（メモリ安全性。借用検査が、排他参照を値として渡すときに、残っている共有の借用を調べる条件の抜け） | 参照先の一部の借用を残した後で、排他参照を持つレコードや `if` で選んだ排他参照を関数に渡すと検査を通り、解放後の配列を読む。残した借用の複製が親を持たず、move の検査が親だけを調べるため。 | 不要 |
| [GD21](_completed/GD21-callback-store-through-local-wrapper-lost.md) | 不具合（メモリ安全性。書き込みの事実（A31）が、ローカル変数を通して引数の先に届く書き込みを記録しない） | 引数を入れたローカル変数の参照をコールバックに貸すと、コールバックの書き込みが呼び出し元に記録されず、解放後の配列を読む。高階の事実が、ローカル変数を通して届く引数を記録しないため。 | 不要 |
| [GD22](_completed/GD22-unseen-function-value-lends-its-own-value.md) | 不具合（メモリ安全性。本体の見えない関数値を呼ぶときの規則に、関数値が自分で作った値を渡す場合がない） | 本体の見えない関数値が自分の値をコールバックに貸す形と、コールバックが自分の値を見えない関数値に貸す形で、残った借用が解放後の配列を読む。見えないコードの規則が、引数と環境の借用しか考えないため。 | 不要 |
| [GD23](_completed/GD23-lender-parameter-keeps-callee-local.md) | 不具合（メモリ安全性。書き込みの事実（A31）の置き換えが、借用の持ち主と書き込み先が別の関数のローカル変数であることを区別しない） | 引数で受け取った関数が貸したローカル変数の借用を、途中の関数のローカル変数に残しても検査を通り、解放後の配列を読む。事実の置き換えが、どの本体のローカル変数かを区別しないため。 | 不要 |
| [GD24](_completed/GD24-function-value-handing-out-writer-is-no-sink.md) | 不具合（メモリ安全性。環境へ書き込む関数値の型を集める走査が、捕捉した値から作った関数を渡す形を数えない） | 捕捉したセルに書き込む関数を本体の中で作って渡す関数値を呼ぶと、セルに残った借用が記録されず、解放後の配列を読む。環境へ書き込む関数値の型の走査が、渡した値の型だけを見るため。 | 不要 |
| [GD25](_completed/GD25-while-let-in-builder-recurses-instead-of-while.md) | 不具合（コンピュテーション式の展開の誤り。解放の順序、スタックとメモリの消費、呼ばれるビルダー操作） | ビルダーの中の `while let` は、各回の値がループの終わりまで解放されず、数万〜10 万回でスタックを使い切って異常終了する。原因は、`src/computation.rs` の `Lowering::block` がビルダーの `While` を呼ばず、パターンの変数を持つアームの中で残りの回を呼ぶ再帰関数に展開することである。 | 不要 |
| [GD26](_completed/GD26-com-clone-cast-of-temporary-panics.md) | 不具合（コンパイラーの panic。型検査が受理した呼び出しの LLVM への変換漏れ） | 一時値を `Com.clone`・`Com.cast` へ渡すとコンパイラーが panic する。`FunctionEmitter::call` が、`BorrowOperand` の引数を `Com` の組み込み関数の分岐より先に `comparison_call` へ送るため。 | 不要 |
| [GD27](_completed/GD27-objc-block-state-lost-in-parallel-emission.md) | 不具合（コード生成。並列の IR の出力が、worker の表を捨てる） | 出力する関数が 64 個以上のプログラムで、Block だけを使う関数の宣言とディスクリプタが失われ、ビルドの失敗か誤った `@encode` の署名になる。`emit_function_worker` が Block のフィールドを見ずに worker の IR を採用するため。 | 不要 |
| [GD28](_completed/GD28-pin-callbacks-called-from-objc-release.md) | 不具合（メモリ安全性。ホストの frame を持つ tzroutine が OS スレッドを手放す） | tzroutine の中の解放から呼ばれたコールバックが yield・待機・プリエンプションをすると、ホストの解放済みメモリの使用か SIGABRT になる。`tsuzuri_tz_callback_enter` が `syscall_depth == 0` のとき OS スレッドに固定しないため。 | 不要 |
| [GD29](_completed/GD29-windows-extern-collides-with-runtime-declarations.md) | 不具合（正しいプログラムをビルドできない。LLVM IR の宣言の重複） | ランタイムも使う 7 つの Win32 の関数を `@link` 付きで宣言すると、Windows 向けのビルドが宣言の重複で失敗する。`windows_abi` が、宣言の有無をシンボルではなく行の文字列で判定するため。 | 不要 |
| [GD30](GD30-inherited-foreign-members-in-top-level-code.md) | 不具合（正しいプログラムの拒否。名前の収集が最上位のコードを調べない） | 最上位のコードで継承したメンバーを派生の名前で呼ぶと `E1002` になる。`declare_objc_sends` と `declare_com_methods` が `program.entry` を調べないため。 | 不要 |
| [GD31](_completed/GD31-effect-summary-limit-counts-whole-program.md) | 不具合（正しいプログラムの拒否。上限を数える単位の誤り） | 4,096 個を超える関数を持つプログラムが、スレッドに固定されるハンドルを宣言するだけで `E1017` になる。`summarize_roots` が、要約ごとではなく解析全体でたどった関数を上限と比べるため。 | 承認済み（2026-12-24、D-75）: D1。効果の要約の上限を「1 回の解析」の大きさとして文書に書き、65,536 関数・16,777,216 式に上げる |
| [GD32](GD32-bindgen-objc-system-headers.md) | 不具合（Objective-C のヘッダーからの生成。ヘッダーの順序、宣言し直したメンバー、セレクターの検査） | `NSURLSessionConfiguration`・`MTLResource`・`NSPopUpButtonCell`・`CAMediaTimingFunction` などの生成が失敗するか、生成物が `check` を通らない。ヘッダーを名前順に読むこと、宣言し直したメンバーの判定の抜け、セレクターの検査の抜けが原因。 | 不要 |
| [GD33](GD33-build-cache-keeps-stale-link-library.md) | 不具合（ビルドキャッシュ。キーの不足） | `@link` の名前からリンカーが見つけるライブラリファイルの内容がビルドキャッシュのどのキーにも入らないため、ライブラリを置き換えた後も `build`・`run`・`test` が古いライブラリをリンクした実行ファイルを使う。 | 不要 |
| [GD34](GD34-punned-literal-of-record-named-like-builder.md) | 不具合（仕様が受理を約束するプログラムの拒否と、原因の分からない診断） | `record Result { value: i64 }` を宣言したファイルで `Result { value }` が `E1003` になる。原因は、`src/computation.rs` の `expand` が、同じ名前のレコードがあるかを見ずに、見えるビルダー（std を含む）の名前ならコンピュテーション式に変えることである。 | 不要 |
| [GD35](GD35-semicolon-discard-rejected-in-do-body.md) | 不具合（仕様が受理を約束するプログラムの拒否） | `do`・`do!`・`let!` のある本体では、値を捨てる文 `x + 10;` が `E1003` になる。原因は、`src/parser.rs` の `computation_sequence` が文の後の `;` を読み飛ばして記録せず、展開する側がすべての式の文を `let _: unit = 式` にすることである。 | 不要 |
| [GD36](GD36-com-object-iid-out-pointer-and-uncounted-buffer.md) | 不具合（COM オブジェクトの実装。検査の不足と、thunk の早期の戻り） | `Com.object` が、同じ IID の 2 つのインターフェース、`E_POINTER` のときに NULL にならない `[out]` ポインター、いつも空になる `@count(k, none)` のバッファを診断なしに通す。IID を比べる検査の不足、thunk の早期の戻り、長さを 0 と決める変換が原因。 | 承認済み（2026-12-24、D-75）: D1。`@count(k, none)` のバッファを持つメソッドを、`Com.object` で実装できないようにする |
| [GD37](GD37-bindgen-std-type-name-shadow.md) | 不具合（生成器。予約する型名の抜け） | `type_name` が、生成器が修飾なしで書く標準の型の名前に `_` を付けないので、同じ名前の構造体が標準の型を隠し、`check` が失敗するか引数の型が変わる。 | 不要 |
| [GD38](_completed/GD38-implicit-computation-body-builder-selection.md) | 不具合（コンピュテーション式。ビルダー名を省略した本体の、ビルダーの選択と展開の誤り） | ビルダー名を省略した本体で、`match!` の後ろの文が `Bind` の継続の中で実行され、無修飾の `do` が本体を結果の型のビルダーに渡し、制御文の中だけの束縛と `Bind` のないビルダーが認識されないため、入出力の時点や計算の値が名前を書いた形と変わるか、正しい本体が拒否される。 | 承認済み（2026-12-24、D-75）: D1（ビルダー名を省略した本体の規則を、`match` のアームと `if` の枝にも使う）と D2（`IO` 以外のビルダーの型を返す関数の、制御文の中の `do! IO…` は、今の動作を残して文書に書く） |
| [GD39](_completed/GD39-bare-return-operand-and-interpolation-b-hole.md) | 不具合（構文解析。オペランドの有無の判定の抜けと、字句解析での `B` 接尾辞の検査位置の誤り） | `computation_statement` が `return` の後ろを必ずオペランドとして読むため、`do!` のある本体の早期リターンが次の行の式を取り込んで結果が黙って変わるか構文エラーになり、`no_byte_suffix` が補間の開始トークンでも `B` 接尾辞を調べるため、`$"…"` の最初の `{B}` が `E0001` になる。 | 不要 |
| [GD40](_completed/GD40-eig-scale-invariance.md) | 不具合（数値の誤り。行列の大きさによらない計算に、絶対値のしきい値と、桁あふれする式を使っている） | 要素がとても小さい行列や大きい行列で `Linalg.eig` が誤った固有値と固有ベクトルを返す。`schur_to_eigen` が、元の大きさに戻した `T` に絶対値のしきい値 `eps * max(\|T\|, 1)` と、桁あふれする判別式を使うためである。 | 不要 |
| [GD41](_completed/GD41-eig-shared-blocks-and-shift-stalls.md) | 不具合（数値の誤りと、誤ったエラー。固有ベクトルの後退代入、QR 反復のシフト、鏡映の長さ） | 固有値が重複する行列で `Linalg.eig` が誤った固有ベクトル・NaN・`DidNotConverge` を返す。特異な 2 行 2 列のブロックをクラメルの公式で解くこと、2 つの実固有値を両方シフトに使い 1 列目の計算で桁落ちすること、後退代入の途中で `w` を割らないことが原因である。 | 不要 |
| [GD42](_completed/GD42-borrow-ends-after-last-use-within-a-statement.md) | 不具合（借用検査の誤った拒否。A: 借用が終わる位置の決め方、B: 借用を 1 つも持たない参照の扱い） | 参照を最後に使った後の同じ文の中の書き換えが `E1014`、`None` で始めた変数から取り出した参照が `E1013` で誤って拒否されるのは、借用検査が、式の全体が使う局所値を部分の評価中もずっと生きているとみなし、借用を 1 つも持たない参照を「持ち主がない」とみなすためである。 | 不要 |
| [GD43](_completed/GD43-pipe-stage-checked-like-a-direct-call.md) | 不具合（誤った拒否。A: パイプを実引数にしたときの型の決め方、B: パイプの段が一時値を貸す条件） | 参照を返すパイプを `ref T` の引数に書くと `E1003`、パイプの右辺にリテラルやラムダを渡すと `E1013` になるのは、`argument_with_pending` がパイプを一時値として検査し、`temporary_borrows` が引数の 1 つ足りない右辺の呼び出しに一時値を貸さないためである。 | 承認済み（2026-12-24、D-75）: D1。パイプの段 `x \|> f a` を、実引数の検査と一時値の貸し出しでは `f a x` と同じに扱う |
| [GD44](_completed/GD44-tuple-assign-position-and-internal-names-in-diagnostics.md) | 不具合（A: 診断とデバッグ情報の位置の誤り、B: 診断に内部の名前が表示される） | タプル代入の要素を取り出す式に位置がないため、借用エラーと `-g` の行がファイルの先頭になり、関数の表示名から `.$mono.N` しか取り除かないため、診断に `$instance.N`・`$lambda.N` などの内部の名前が表示される。 | 不要 |
| [GD45](GD45-linalg-edge-values.md) | 不具合（整数の符号反転のオーバーフロー、浮動小数点の途中の計算の桁あふれ、ごく小さい要素の扱い） | `i64` の最小値の対角番号・指数と、無限大か最大値に近い要素で、`Linalg` と `Tensor.diagonal` がトラップや誤った値になる。最小値の符号反転と、途中の計算の桁あふれが原因である。 | 不要 |
| [GD46](GD46-clock-loop-has-no-preemption-check.md) | 不具合（`tzroutine` のプリエンプション。ループの検査の入れ漏れ） | 時計を読むループなど、重い処理を関数値（`IO` のアクションを含む）の中だけで呼ぶループにプリエンプションの検査が入らず、`--backend fast` と `tsuzuri test` ではほかの `tzroutine` がループの終わりまで走らない。`src/llvm_preempt.rs` の `callee` がポインターを通る呼び出しをすべて軽いとみなすためである。 | 不要 |
| [GD47](GD47-callback-results-through-patterns-rejected.md) | 不具合（借用検査の誤った拒否。「結果が借用を持たない」と証明する関数に、`match` の規則がない） | コールバックが `()`・`_`・タプルのパターン、`match`、`try`、パイプを使うと、値のコピーだけを捕捉した関数を返しても `E1013` になるのは、結果が借用を持たないことを証明する `closed`（`src/ownership.rs`）に、これらの式の規則がないためである。 | 不要 |
| [GD48](_completed/GD48-reject-writes-through-shared-references.md) | 不具合（メモリ安全性。借用検査と型検査が、共有参照を通した代入と排他借用を受理する） | 共有参照を通した要素・フィールドへの代入と排他借用が受理され、`let` の値や `const` の書き換え・解放後の使用・SIGSEGV が起きる。`shared_exclusive` が参照の型ではなく loan の排他の印に判定を任せ、`check_assign_target` が `IndexMut` の対象の変数の型が `ref` であることを見落とすためである。 | 不要 |
| [GD49](_completed/GD49-brace-first-indented-body-ends-early.md) | 不具合（構文解析。インデント本体の終わりの判定の誤り） | 次の行が `{ … }` で始まるインデント本体が `}` で終わり、同じ列の残りの文が診断なしにループや分岐の外で実行されるのは、`body_expression_inner`・`computation_body`・`let_else_body` が改行の有無より先に `{` を調べて波括弧のブロックだけを本体にし、外側の `layout_block` が深い行を受け入れるためである。 | 承認済み（2026-12-24、D-75）: D1。本体がキーワードと同じ行で始まり、次の行がその行の先頭より深い列にあるときは `E0002` にする |
| [GD50](_completed/GD50-polynomial-roots-balance-companion-matrix.md) | 不具合（数値の誤り。固有値の計算の前に行列を平衡化せず、小さい副対角要素を消す判定も粗い） | 係数の大きさがそろっていない多項式で `Polynomial.roots` が離れた単根を誤った値で返す原因は、`Linalg.eig` がコンパニオン行列を平衡化せず、副対角要素を 0 とみなす判定も行列の要素の大きさの差を考慮しないことである。 | 承認済み（2026-12-24、D-75）: D1。平衡化の費用を、固有値だけを求める経路を分けて取り戻し、今より遅くしない。`tsuzuri-docs` の単根の精度の約束に条件を足す |
| [GD51](_completed/GD51-multiline-application-and-let-block-layouts.md) | 不具合（誤った拒否。構文解析での改行の扱い） | 丸括弧の中の複数行の関数適用と、`let y =` の次の行から始まる複数の文のブロックが `E0002` か `E1003` になるのは、`space_argument` が括弧の中でも改行で引数を打ち切り、`binding_rest` と代入の右辺が 1 つの式しか読まないためである。 | 承認済み（2026-12-24、D-75）: D1。関数適用の引数が改行を越えるのは、最も内側の括弧が `(` のときだけにする |
| [GD52](GD52-fft-real-transforms-empty-axes.md) | 不具合（仕様が定める空の結果の代わりのトラップと、誤ったエラーの値） | 変換する軸より後ろに長さ 0 の軸があると `r2c_axis`・`c2r_with` などが `stride` 0 の除算でトラップし、変換する軸の長さが 0 だと `c2r`・`h2r` が既定の出力長 -2 を先に検査して `EmptyAxis` ではなく `InvalidLength (-2)` を返す。 | 不要 |
| [GD53](GD53-polynomial-fit-column-lengths-and-least-norm.md) | 不具合（A: 数値の誤り。途中の値のオーバーフローとアンダーフロー。B: 仕様と実装の不一致） | `solve_weighted` が列の長さを 2 乗の和の平方根で求めるので、和がオーバーフローかアンダーフローした列の係数が 0 になり、点が係数より少ないときは列を正規化した方程式の最小ノルム解を返すので、文書の「ノルムが最小の解」と違う。 | 承認済み（2026-12-24、D-75）: D1。点が係数より少ない `Polynomial.fit` の動作を変えず、文書を実装が返す解の説明に直す。普通の大きさの列の計算は変わらない |
| [GD54](GD54-let-if-else-owner.md) | 不具合（構文解析。`else` の持ち主の判定と、仕様の抜け） | `let x = if … then …` の次の行の `else` が `if` より左にあると `E1003` になるか `else` の本体が実行されないのは、`conditional_else_opt` が `if` の列より浅い `else` を受け取らず、`binding_rest` がそれを `let … else` の `else` として読むためである。 | 承認済み（2026-12-24、D-75）: D1。束縛の値の `if` に `else` がないとき、次の行の `else`・`elif` を `if` のものにする |
| [GD55](GD55-fft-huge-plan-length-and-real-transform-overflow.md) | 不具合（A: 整数のラップアラウンドによる無限ループ。B: 数値の誤り。途中の値のオーバーフロー） | `doubled_to` の 2 倍が `2^62` を超えると 0 へラップして `Fft.plan` が無限ループになり、偶数長の `Fft.r2c`・`Fft.c2r` は求める値より大きい途中の値を作ってから縮めるので、`Fft.fwd`・`Fft.inv` なら有限になる入力で `inf` か NaN になる。 | 不要 |
| [GD56](_completed/GD56-header-callback-types-panic.md) | 不具合（コンパイラのパニックと、誤った C プロトタイプ。型の網羅の漏れ） | 仕様が許すコールバックの型（可変借用・スライス・`@c_layout` レコードの値など 12 種類）を 1 つ宣言するだけで `--emit header` が終了コード 101 でパニックし、原因はヘッダーの型の変換がスカラーとハンドルしか扱っていないこと。 | 不要 |
| [GD57](_completed/GD57-export-replaces-runtime-helper.md) | 不具合（黙って間違った値・メモリの破壊・正しいプログラムをビルドできない。シンボル名の衝突） | 公開名が 229 個のランタイムの名前のどれかと同じだと、`-O0` では値が黙って変わるかメモリが壊れ、既定の設定では `E2002` になる不具合で、原因は公開関数とランタイムが同じ接頭辞 `tz_` を使い、高速バックエンドの `add_symbol` が 2 つ目の定義を黙って捨てること。 | 承認済み（2026-12-24、D-75）: D1。ランタイムの関数の名前を `tsuzuri_` に変え、利用者の公開名を制限しない |
| [GD58](_completed/GD58-bigint-wide-literals-type-alias-and-patterns.md) | 不具合（正しいプログラムの拒否。構文解析と名前解決の抜け） | 仕様どおりに書いた 2^128 以上のサフィックスなしの整数リテラル（`E0002`）、型別名が 1 つでもあるプログラムの型名 `bigint`（`E1004`）、パターンの `0n`（`E0002`）が拒否される。原因は、構文解析が整数を `u128` に読み込むこと、型別名の展開と公開の型の検査に `bigint` の読み替えがないこと、パターンの構文解析が `BigInteger` のトークンを扱わないことである。 | 承認済み（2026-12-24、D-75）: D1。公開の宣言でも、型名 `bigint` を `BigInt` と同じ型として受理する |
| [GD59](GD59-debug-info-lost-with-trap-info-in-wrappers.md) | 不具合（デバッグ情報。ソース位置とトラップの目印を行に書く順序の誤り） | `tsuzuri run -g` や VS Code 拡張のデバッグのように `-g` と `--trap-info` を一緒に使うと、入口が `IO` のプログラムなどのデバッグ情報がすべて捨てられ、ブレークポイントを設定できない。原因は、`src/llvm_debug.rs` の `wrapper` がソース位置をトラップの目印の後ろに書き、`marked` が目印と一緒に位置を捨てることである。 | 不要 |
| [GD60](GD60-python-bindings-names-and-views.md) | 不具合（生成コード。インデントの誤りと、名前の衝突） | 生成した Python モジュールが `IndentationError` でインポートできない、またはレコードの 2 つのフィールドが同じ属性名になる不具合で、原因はビューとハンドルを併用したときの字下げの誤りと、`python_name` の変換の後に名前の重複を調べていないこと。 | 不要 |
| [GD61](GD61-bool-view-gap-bytes.md) | 不具合（ホスト ABI。値の検査の範囲の誤り） | ストライド付きの `bool` のビューが要素ではないバイトの値だけでトラップし、要素のないビューでは逆に検査が抜けて最適化レベルで結果が変わる不具合で、原因は `read_host_tensor_view` が要素ではなく `data_len` バイトの全体を、しかも要素があるときだけ調べること。 | 承認済み（2026-12-24、D-75）: D1。`bool` のビューで、要素でないバイトに 0・1 以外があるときだけ、入口で複製を作る。今受理されるビューはゼロコピーのままである |
| [GD62](_completed/GD62-recursive-and-list-move-functions-lose-stored-borrows.md) | 不具合（メモリ安全性。借用検査が、検査に失敗した関数の呼び出しを「何も書き込まない」とみなす条件の誤り） | 再帰する関数、所有するリストの要素を move する関数、互いに呼び合う関数が引数の借用を `ref mut` の引数の先に書き込むと、途中の検査で「失敗」と記録された関数の呼び出しを「何も書き込まない」とみなすため、呼び出し側の検査が書き込みを見落とし、解放した文字列を読むプログラムを受理する。 | 不要 |
| [GD63](_completed/GD63-chosen-references-and-shares-lose-borrows-early.md) | 不具合（メモリ安全性。借用検査が、値がまだ持っている借用を捨てる条件の誤り） | 引数の先から読んだ参照と別の引数を `if` やループで選ぶ関数を呼ぶと、`Checker::place` が「先から読んだ借用」を「先のセルに格納された借用」と区別せずに飛ばすため、解放した文字列を読むプログラムを受理する（古い `share_returns`、`deref p = …` の前に読み返した値、参照や子の共有を所有者に数える検査でも、借用が早く終わる）。 | 不要 |
| [GD64](_completed/GD64-operand-of-operator-not-borrowed.md) | 不具合（メモリ安全性。借用検査が左のオペランドの借用を記録しない） | `eval_read_with_holder_guard` が排他参照を持つ型でしか左のオペランドの場所を借用しないため、`ref` か関数値を持つ型の `a == b` や `a + b` で、右のオペランドが `a` を move・代入・排他借用しても受理され、解放済みのメモリか書き換わった値を読む。 | 不要 |
| [GD65](_completed/GD65-pattern-copy-kept-as-view.md) | 不具合（A・B: メモリ安全性。パターンが束縛する Copy の値の複製を省く条件の誤り。C: 正しいプログラムの拒否） | PR56 の複製の省略が照合した式の始まりの変数しか調べず、ビューとアクティブパターンの結果の元の所有者を調べないため、取り出した `[i64]` などが元の値の変更後に解放済みのメモリを読み、別に、消費する腕の要素を分解した束縛がビューのまま残るため、その move が `E1012` になる。 | 不要 |
| [GD66](_completed/GD66-rational-parse-stack-buffer-overflow.md) | 不具合（メモリ安全性。スタックのバッファの大きさと、そこへ写す長さの上限の不一致） | 1,025〜4,096 文字の数を `r64`・`r128` に変換するとスタックが壊れて異常終了するか別の変数の値が変わり、原因は、`emit_parse` が有理数だけ 1,024 バイトのバッファを置くのに、コピーする `@tz.string.to_ascii` が 4,096 文字まで書くことである。 | 不要 |
| [GD67](_completed/GD67-string-views-read-text-after-its-owner-is-freed.md) | 不具合（メモリ安全性。文字列を作らない最適化の条件の誤り） | 借用した文字列の `String.split` の結果を `for` で読む途中や、`+` の結果を比べる前に元の文字列を解放すると、解放済みのメモリを読んで `for` が語を飛ばし `==` が `false` になる。原因は、PR44 の 2 つの最適化が、文字列の持ち主ではなく、借用した値が入った変数の代入と move しか調べないこと。 | 不要 |
| [GD68](_completed/GD68-fusion-moves-loop-header-pushes-past-exits.md) | 不具合（最適化の誤り。ループの融合が、push の場所を調べる条件の漏れ） | ループの融合の `builder_allows_early_exit` と `builder_allows_continue` がループの本体だけを調べるため、作るループの見出しかパターンの引数に `Vec.push_mut` がある配列を、途中で抜けるループとまとめて、別の値になるか、コンパイラがパニックする。 | 不要 |
| [GD69](_completed/GD69-callback-result-borrow-proof-lost-at-joins-and-returns.md) | 不具合（メモリ安全性。借用検査の「コールバックの結果は借用を持たない」の証明の誤り） | 分岐やループの合流、参照を通した代入、途中の `return`、パイプと `new` で「コールバックの結果は借用を持たない」という事実（`Value::closed_result`）が誤って真のまま残り、ロックや `Anchor.read` の外に出た借用が解放済みのメモリを読みます。 | 不要 |
| [GD70](_completed/GD70-pipeline-topic-skips-escape-checks.md) | 不具合（メモリ安全性。借用検査を省く条件の誤り） | パイプトピック `$` が生成されたローカル変数なので、組み込み関数を包む生成関数の引数のための除外条件（`is_generated_parameter`）に当たり、チャネルの要素やアンカーの値などの借用検査が省かれて、残した関数が解放済みのメモリを読みます。 | 不要 |
| [GD71](_completed/GD71-rational-approximate-and-zero-plus-min.md) | 不具合（計算の結果の誤り。A: 分母の上限を分子に当てる誤り。B: 範囲検査の抜け） | `Rational.approximate 8 12.4r` が 8 に、`0r - i64::MIN` が範囲外の負の値になり、原因は、`tz_rat_approx_big` が最初の商に分母の上限を当てることと、`tz_rat64_op`・`tz_rat128_op` の片方が 0 のときの早い戻りに範囲検査がないことである。 | 不要 |
| [GD72](_completed/GD72-index-assignment-moves-or-misreads-exclusive-reference.md) | 不具合（正しいプログラムの拒否と、メモリ安全性。添字代入の対象を、場所ではなく参照の値として渡す） | `IndexMut` などのインスタンスを使う添字代入・複合代入・窓の排他借用が、対象の `ref mut` の変数を再借用せずに値として渡すため、2 回目の使用が `E1012` になり、`ref mut ref mut T` の変数では型の合わない参照が渡って SIGSEGV になる。 | 不要 |
| [GD73](GD73-fixed-rounding-overflow-unreported.md) | 不具合（計算の結果の誤り。オーバーフローを呼び出し側に伝えない） | 固定小数点の丸めと `mul_trunc`・`div_trunc` の結果が型の範囲を超えると、例外も報告もなく折り返した値になり、原因は、`tz_fix_round_unit` が検査せずに切り詰めることと、`fixed_builtin` がオーバーフローの状態を捨てることである。 | 承認済み（2026-12-24、D-75）: D1。範囲を超えた 6 つの丸めの関数は、今と同じく値を折り返し、`@checked` とオーバーフローの報告だけが検出する。検査を付けない呼び出しのコードは変わらない |
| [GD74](GD74-wasm-memcmp-undefined-for-wide-comparisons.md) | 不具合（正しいプログラムの build の失敗。WebAssembly に同梱する補助関数の不足） | 64 バイトを超える整数だけのレコードや固定長配列を等値比較するプログラムは、LLVM が比較を 1 回の `memcmp` にまとめるのに、WebAssembly に同梱するランタイムに `memcmp` の定義がないため、既定の `-O3` の build がリンクエラーで失敗する。 | 不要 |
| [GD75](GD75-wasm-js-hosts-use-stale-instances-and-views.md) | 不具合（誤った値。WebAssembly を呼ぶ JavaScript が、呼び出しの途中で変わった状態を調べない） | WebAssembly を呼ぶ JavaScript が、入れ子の呼び出しや引数の getter のトラップで捨てたインスタンスと、自分の確保で無効になったメモリのビューを、呼び出しの途中で調べ直さないため、誤った値をエラーなしに返す。 | 不要 |
| [GD76](GD76-size-levels-ignored-by-clang-23-for-ir-input.md) | 不具合（最適化レベルの指定が Clang に効かない。LLVM のバージョンへの追従） | LLVM 23 は最適化レベル `Os`・`Oz` を廃止して関数の属性 `optsize`・`minsize` だけでサイズ優先を伝えるようになったが、コンパイラは IR に属性を付けずレベルだけを Clang に渡すので、`-Os`・`-Oz` が Clang の `-O2` と同じ最適化になり、`tests/size.mjs` が失敗する。 | 承認済み（2026-12-24、D-75）: D1。`-Os` では `optsize`、`-Oz` では `optsize` と `minsize` を、Clang に渡す直前の IR に付ける。`-O0`〜`-O3` は変わらない |
| [GD77](GD77-fixed-rational-parse-exponent-remainder.md) | 不具合（仕様との食い違い。原因の違う 3 件） | 固定小数点と有理数の `_` を含む解析、有理数の指数表記、固定小数点の最小値の `%` が仕様と違い、原因は、専用の解析と書式の関数がほかの数値型の規則に従っていないことと、`%` に整数の `MIN % -1` の検査が付いていることである。 | 承認済み（2026-12-24、D-75）: D1。固定小数点の `%` は、右辺の内部の整数が -1 なら 0 を返す。オーバーフローの検査と分岐がなくなる |
| [GD78](GD78-derived-union-instance-moves-borrow-carrying-payload.md) | 不具合（仕様が受理すると書いているプログラムの拒否。`deriving` が合成した本体で、ペイロードの束縛をムーブと数える） | 非 Copy で関数値か参照を含むペイロードを持つ `Maybe`・`Result`・共用体の `==`・`<`・`Hash`・`Display`・`Encode` が `E1012` で拒否される。原因は、`deriving` が合成した `match` の `$payload` の束縛が、`carries_loans` の条件でビューにならず、ムーブと数えられること。 | 不要 |
| [GD79](GD79-type-level-comparison-operand-sort.md) | 不具合（型検査。比較の被演算子の型を、`i64` と `bool` の順に試して決める） | 型の中の比較は、左辺を `i64` で調べて失敗すると理由を捨てて `bool` で調べ直すので、入れ子の `if` で検査の時間が段ごとに 2 倍になり、本当の原因と違う診断が出て、`bool` の `<` も受理される。 | 承認済み（2026-12-24、D-75）: D1。型の中でも、`bool` の `<`・`<=`・`>`・`>=` を `E1005` で拒否する |

## 追加チケット（2026-12-24。Lean 4・F* による形式モデル検証の 3 回目で見つけた、未起票の欠陥：GD80〜GD99・GE01〜GE11）

GA68〜GA88 の検証の続きです。型と名前の解決、構文解析と整形、コンピュテーション式、契約と証明、効果の検査、数値と文字列、C との連携、コレクション、正規表現、並行処理の部品、OS の関数、テンソルと線形代数、診断と言語サーバーなど 38 の領域（うち 8 つは、GA68〜GA88 で調べた領域の再調査）を、領域ごとに Lean 4（4.37.1）と F*（2026.12.20 + Z3）の別々のモデルで調べました。反例は `e01404da` のコンパイラで実行し、別の担当が再現できたものだけを残しました。モデルのファイルはリポジトリに含めていません。

検証の途中で GA89〜GD79 が `main` に入ったので、残った 135 件の反例を未完了のチケットの本文・進め方・受け入れ条件と照合しました。87 件はすでに起票されていたため、起票していません。残りの 48 件は、別の担当がもう 1 回照合しました。同じ原因のチケットがあり、その計画のままでは直らない 7 件は、[GA80](_completed/GA80-parenthesized-pattern-nested-negative-literal.md)・[GC07](GC07-language-reference-contradictions.md)・[GC39](_completed/GC39-fix-certain-edits-punned-field-and-renamed-builtin.md)・[GC65](GC65-random-binomial-small-p-and-btpe-acceptance.md)・[GD38](_completed/GD38-implicit-computation-body-builder-selection.md)・[GD56](_completed/GD56-header-callback-types-panic.md) に「追加の調査結果（2026-12-24）」として書き足しました。`Linalg.lu_solve` に範囲外のピボットを渡す 1 件は、動作を定める文書がないため、起票していません。どのチケットも扱っていない残りの 40 件を、次の 31 件にまとめています。

承認が要るとした 10 件は、2026-12-24 に利用者が承認しました（[GUIDE.md](GUIDE.md) の D-76・D-77）。GD84・GD96・GE03 は、性能を下げない案に替えてから承認しています。31 件はすべて優先度×機能領域ごとの Wave 12〜28（[PW12](../_perfs/_completed/PW12-wave12-p0-optimization-passes-and-codegen-memory-safety.md)〜[PW28](../_perfs/PW28-wave28-p3-specification-reference-explain-and-guide-alignment.md)）へ編成済みです。

| チケット | 種別 | 概要 | 承認 |
| --- | --- | --- | --- |
| [GD80](_completed/GD80-ensures-index-check-removed-after-early-return.md) | 不具合（メモリ安全性・境界検査） | `@ensures` のある関数で早期 `return` の値と状態が範囲の証明に合流しないため、条件の添字の境界検査が消え、`check` を通るプログラムが配列の領域外を読む | 不要 |
| [GD81](_completed/GD81-brace-block-branch-with-do-bang-not-executed.md) | 不具合（コンピュテーション式・文の未実行） | 波括弧ブロックの途中の `if`・`match` のブランチに `do!` を書くと、ブランチが `IO` の値として捨てられ、入出力や `return` が診断なしに実行されない | 承認済み（2026-12-24、D-76）: D1。`;` で終わる文でも、ブランチの `do!` をその場で実行する。改行で終わる文の修正は承認不要 |
| [GD82](_completed/GD82-type-alias-length-constant-resolved-in-using-module.md) | 不具合（型検査・型別名の解決） | 型別名の右辺に書いた長さ・スケールの定数名と `dyn` のクラス名が、宣言元ではなく使う側のモジュールで解決され、別の型になるか、正しいプログラムが拒否される | 不要 |
| [GD83](_completed/GD83-dotted-type-lookup-reaches-private-nested-module.md) | 不具合（名前解決・可視性） | `Shop.tz` に書いた `Vault.T` が `Shop/Vault.tz` の宣言に解決され、`private` の検査が働かず、ルートの `Vault.tz` の型・型クラス・アクティブパターンの代わりに使われる | 不要 |
| [GD84](_completed/GD84-wasm-simd128-lane-logical-right-shift.md) | 不具合（誤コンパイル・WebAssembly simd128） | `--wasm-feature simd128` の WebAssembly で、8・16 bit レーンの可変量の論理右シフトと、自動ベクトル化されたループの 8・16 bit の右シフト・回転が、レーンの幅より上のビットの混入で誤った値になる | 承認済み（2026-12-24、D-77）: D1。自動ベクトル化も ThinLTO も止めず、最適化済みの IR に残った誤る命令だけを正しい値になる形へ書き換える |
| [GD85](_completed/GD85-type-alias-parenthesized-length-parameter-substitution.md) | 不具合（型検査・型別名の長さ） | 括弧付きの長さを持つ型別名に関数の `const` パラメーターや名前の積を渡すと、別名の長さパラメーターが置き換わらず、正しい型が `E1003` などで拒否されるか、別の長さの型として受理される | 不要 |
| [GD86](_completed/GD86-computed-const-in-instance-method-or-contract-type.md) | 不具合（型検査・正しいプログラムの拒否） | 計算式で初期化した `i64`・`bool` 定数を、インスタンスのメソッド本体や契約の条件だけで長さや定数実引数に使うと、事前評価の走査から漏れて `E1005` で拒否される | 不要 |
| [GD87](_completed/GD87-module-key-collision-between-path-and-namespace.md) | 不具合（名前解決・モジュールのキー） | `A.tz` と `A/B.tz` が並ぶと、`A.B.f` が診断なしに `A::B.f` に解決される。完全名の違う 2 つのファイルのキーが重なると、`E1011` で拒否される | 承認済み（2026-12-24、D-76）: D1。キーが重なる 2 つのファイルは、制限を仕様に書いて専用の診断を出す。名前の解決の修正は承認不要 |
| [GD88](_completed/GD88-arena-bracket-write-without-base-guard.md) | 不具合（所有権検査の誤受理・評価順） | `Arena` の要素へのブラケット形の書き込み `g[key].f = v` が、キーの評価中にベースへガードを置かず、キーで `g` を排他借用・代入するプログラムを `E1014` にしないで受理する | 不要 |
| [GD89](_completed/GD89-while-let-false-w1003-on-in-place-slice-update.md) | 不具合（誤った警告・有効なプログラムの拒否） | `while let` の本体が `Array.write` などの排他スライスで配列を更新しても、`W1003` が「更新されない」と報告し、`--deny-warnings` で有効なプログラムが拒否される | 不要 |
| [GD90](_completed/GD90-self-tail-forwarded-argument-listed-as-copy.md) | 不具合（検査の誤り・有効なプログラムの拒否） | 自己末尾呼び出しでそのまま転送する関数値の実引数を、実際には作らない複製として数え、`@no_alloc`・`@no_copy` の誤った `E1031` と誤った `W1006` を出す | 不要 |
| [GD91](_completed/GD91-implicit-builder-inference-destructuring-let-and-literals.md) | 不具合（コンピュテーション式・正しいプログラムの拒否） | ビルダー名を省略した本体で、最初の束縛の前に分解 `let` があるか、束縛の右辺がサフィックスのない数値リテラルだと、`E1018` で拒否される | 不要 |
| [GD92](_completed/GD92-contract-lines-before-record-update-body.md) | 不具合（構文解析・有効なプログラムの拒否） | 契約の行の直後にレコード更新 `{ p with x = 7 }` を書いた関数の本体を `{ }` のブロックと読み、誤った `E1033` で拒否する | 不要 |
| [GD93](_completed/GD93-formatter-keyword-member-names-and-and-bang.md) | 不具合（整形・正しいファイルの拒否） | `tsuzuri fmt` が `Set.union(a, b)` や `>>` の後の `(` の前に空白を入れ、行頭の `and!` を列 0 に出力して、`E2000` になるか字下げを崩す | 不要 |
| [GD94](_completed/GD94-space-before-bang-read-as-computation-keyword.md) | 不具合（構文解析・有効なプログラムの拒否と誤った値） | 空白を挟んだ `return !e`・`match !e` などの `!` をコンピュテーション式のキーワードの一部と読み、誤った `E1003`・`E1018` を出すか、独自のビルダーで否定が消える | 承認済み（2026-12-24、D-76）: D1。キーワードの直後の `!` と `match ! e` だけを束縛の形と読む。今受理されるプログラムの一部が拒否される |
| [GD95](GD95-wasm32-o0-byte-match-table-invalid-module.md) | 不具合（誤コンパイル・WebAssembly） | wasm32 の `-O0` で、結果が 1 バイトの `match` の定数表と固定長配列の定数を `i64` の添字で読み、モジュールが WebAssembly の検証で拒否される | 不要 |
| [GD96](GD96-cbor-large-integral-float-changes-value.md) | 不具合（標準ライブラリの誤った結果） | `Cbor` の読み書きで、最短の 10 進表記が正確でない大きな整数値の浮動小数点数が、別の値の整数の項目になる（`2^60` が `2^60 + 24`） | 承認済み（2026-12-24、D-76・D-77）: D1・D2。最短表記が別の整数になる値だけ、`Encode` が全桁を書く。書く桁が変わる `f16`〜`f64` の値も今より速い。浮動小数点の項目は、今と同じ範囲で整数型へ正確に読む。読み書きの値の修正は承認不要 |
| [GD97](GD97-simd-alignr-offset-folder-evaluates-both-operands.md) | 不具合（型検査。正しいプログラムの拒否） | `Simd.alignr` のオフセットに書いた `K == 0 \|\| 16 / K > 2` のようなガードで、評価されない右辺のゼロ除算まで計算し、正しいプログラムを `E1026` で拒否する | 不要 |
| [GD98](GD98-type-argument-product-factors-checked-as-lengths.md) | 不具合（型検査。正しいプログラムの拒否） | 型引数の積 `Row<(A * B)>` や `fix64<(A * B)>` で、積の値ではなく因子を 1 つずつ範囲検査するため、負の定数どうしの積など値が範囲内の正しい型が拒否される | 不要 |
| [GD99](GD99-local-shadows-constant-in-type-position.md) | 不具合（型検査。誤ったプログラムの受理）と仕様の矛盾 | 定数や `const` パラメーターと同じ名前のローカル変数があると、`f::<K>` が `E1005` にならず隠れた定数の値で特殊化され、同じ式の中の `K` が 2 つの値を持つ | 承認済み（2026-12-24、D-76）: D1。ローカル変数が定数と `const` パラメーターを隠すことを認め、`::<...>` の中の隠れた名前だけを拒否する |
| [GE01](GE01-numeric-literal-exponent-limits-and-0byte.md) | 不具合（コンパイラのパニック・リテラルの受理と拒否） | 指数が `i32`・`i64` の限界にある 10 進・有理数・固定小数点のリテラルがパニック・誤受理・誤拒否になり、`0byte` が `E0001` になる | 不要 |
| [GE02](GE02-lone-cr-handling-differs-between-tools.md) | 仕様の未定義と実装の不一致（字句解析器・言語サーバー） | LF が続かない CR を構文解析器は改行と読むが、`//` コメントと言語サーバーは改行と読まず、コメントの後のコードが実行されない | 承認済み（2026-12-24、D-76）: D1。単独の CR を `E0001` で拒否する |
| [GE03](GE03-collection-iterator-records-not-opaque.md) | 不具合（型検査の誤受理） | コレクションの反復子レコード 8 種が `opaque_record` にないため、モジュールの外から内部のフィールドを読み書きでき、`HashSet` の内部の `HashMap` も取り出せる | 承認済み（2026-12-24、D-76）: D1。反復子レコード 8 種を `E1022` の対象にする。`opaque_record` には足さず、生成コードを変えない |
| [GE04](GE04-time-unix-and-file-stat-range-checks.md) | 不具合（標準ライブラリの結果の誤り） | `Time.unix` が `i64` に収まる 1970 年より前の時刻を `Other` エラーにし、`File.stat` が 1677 年の約 0.85 秒間の更新時刻を `i64` の最小値にする | 不要 |
| [GE05](GE05-process-run-macos-headerless-file-shell.md) | 不具合（標準ライブラリの結果の誤り・シェルの起動） | macOS の `Process.run` が、`#!` の行もヘッダーもない実行可能ファイルを、`posix_spawnp` を通して `/bin/sh` に実行させる | 不要 |
| [GE06](GE06-diagnostic-caret-column-shift.md) | 不具合（診断の表示の誤り） | テキスト形式の診断のキャレットが、10 行目以降では行番号の桁数に応じて左にずれ、タブの後でもずれる。見出しの列と `--json` の位置は正しい | 不要 |
| [GE07](GE07-fix-dry-run-repeats-ineffective-fix.md) | 不具合（診断の修正案の適用） | `tsuzuri fix --dry-run` と `tz_fix_plan` が、`E1021` を消さない同じアームを 5 回足した差分を返し、再実行を勧める | 承認済み（2026-12-24、D-76）: D1。`reason` に新しい値 `no_effect` を足す |
| [GE08](GE08-debug-info-column-above-65535.md) | 不具合（デバッグ情報） | `-g` を付けると、65,536 列目以降の式の列が LLVM IR の上限（65,535）を超え、clang が IR を拒否して `E2002` になる | 不要 |
| [GE09](GE09-e1042-fix-offered-for-temporary-base.md) | 不具合（診断の `certain` の修正案と助言の誤り） | `E1042` の `certain` の修正案 `(ref ...)` が一時値を基底にした添字にも付き、適用すると `E1013` になるので、`tsuzuri fix` がほかの修正も適用せずに `E2008` で止まる | 不要 |
| [GE10](GE10-fft-parallel-2d-empty-axis-error.md) | 不具合（標準ライブラリ。並列版と直列版のエラー値の不一致） | 最後の 2 軸の長さがどちらも 0 のとき、`Fft.fwd2_parallel`・`inv2_parallel` が、`fwd2`・`inv2` と違う軸番号の `EmptyAxis` を返す | 不要 |
| [GE11](GE11-docs-tensor-arange-and-regex-errors.md) | 文書（標準ライブラリの説明と参照先の欠落） | `Tensor.arange_f64`・`arange_f32` の説明は `stop` を含まないと書くが、丸めで `stop` 以上の要素が入ることがあり、`Regex.compile` の誤りの一覧は参照先のページにない | 承認済み（2026-12-24、D-76）: D1。`arange` の実装を変えず、説明を直す。`Regex.compile` の誤りの一覧は承認不要 |

## 追加チケット（2026-12-26。ゼロコスト篩型と静的篩契約：A60）

配列インデックスの関数間安全性、ドメインモデルのスマートコンストラクタ代替、および数値計算の安全性・高速化を、素のプリミティブ型と同一（検査除去箇所ではそれ以上）の実行時性能で実現する 4 Phase 構成のチケットを起票した（[GUIDE D-79](GUIDE.md#d-79-ゼロコスト篩型と静的篩契約の導入a60)）。

| チケット | 分類 | 要旨 | 承認 |
| --- | --- | --- | --- |
| [A60](_completed/A60-zero-cost-refinement-types-and-static-contracts.md) | 機能（型システム・静的契約・最適化連携） | 透過篩型 `{ v: T \| P }`、タグ 0 byte の名目的篩型 `@newtype`（`make`／`try_make`／`get`／`get_ref` 自動導出）、および既存の動的契約 `@requires`／`@ensures` と非破壊共存する静的篩契約 `@refines`／`@returns` を導入し、外部 SMT 非依存の内蔵決定手続きと単相化前述語消去によりゼロコスト化する | 完了（2026-12-26、Phase 1〜4・D-79） |
