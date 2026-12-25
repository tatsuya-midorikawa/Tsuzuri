## 開発と検証

### 開発リポジトリの索引（G32）

`scripts/repo-kb.mjs` は Node 20 以降と git だけで、チケット・決定・責務表・診断の発行箇所・テスト・文書を
`target/repo-kb/` に索引化します。Rust 側の Facts／KG とは別の開発用ツールです。
診断の発行箇所は、コードの文字列と `DiagnosticKind::<名前>` の参照です（kind は `src/diagnostic_kinds.rs` のレジストリから引き、
レジストリの宣言は発行箇所に数えません）。
入力ハッシュで鮮度を確認し、照会の前に古い索引を作り直します。出力の隣のロックで構築・鮮度検査・読み取りを直列化し、
全索引と manifest が同じ入力の世代になるように公開します。ロック自身と出力は入力ハッシュに含めません。
`brief <ID>` は指定した Phase の文脈を
既定 24,000 コードポイント以内に収め、削った部分の取得コマンドを残します。
見出し・Rust の文字列とテスト領域は反復走査し、出力に実行日時やホスト固有の絶対パスを加えません。
`check-guide-lite.mjs` は参照の存在を検査するだけで、文書を書き換えません。

```sh
node tests/repo_kb.mjs
node scripts/check-guide-lite.mjs
node scripts/repo-kb.mjs build
```

### コンパイルの段階別時間

`src/timings.rs` は `TSUZURI_TIME_PASSES=1` のときだけ時計と段の記録を使い、CLI の終了時に stderr の最後へ
`{"time_passes":1,"phases":[{"name":"load","ms":0.412}],"total_ms":7.702}` の形式で 1 行を出します。
値は ms、小数 3 桁です。同じ段は最初に現れた位置に合算し、入れ子にはしません。
`Phase` の RAII で診断による早期 return でも段を閉じ、`Report` が成功・失敗・LSP 終了のどの経路でも出力します。
`Report::start()` は前の報告の段を捨てるので、コマンドを続けて実行するプロセス（`watch`）は 1 回ごとに報告を出し、
そのプロセスの `main` の報告は `disarm()` で出しません。
並列に実行する段（PB04）も `Phase` は呼び出しスレッドだけが開閉し、ワーカーは `timings` に触れないので、
段は wall-clock で、合計は total を超えません。

- `load`: CLI のプロジェクト読み込み。`parse`: ソースの構文解析と frontend cache からの復号。
- `summary-plan`・`summary-record`（PB20・PB27・PB28）: 依存パッケージを持つ project の `check`・`build`（実行ファイル・スタンドアロン WASM）・`run`・`test` の段です。`summary-plan` は、要約が見つかった実行の key の計算・要約の読み込みと復号・検証、除く関数の計画、縮小解析の構文解析（`parse` の代わり）で、縮小解析が成立しなかった実行ではその後に `parse` が続きます。`summary-record` は完全解析の後の要約の作成と保存、および知識グラフの依存パッケージの行の保存です（PB27）。
- `check`: 展開、名前・型の検査、抽象の所有権と Copy の推論。`specialize`・`closures`・`ownership`: 単相化、
  クロージャの lowering、具体化後の所有権検査。
- `emit`: LLVM IR、header、GPU カーネルの生成と target ごとの IR 変換。Windows ABI・CodeView・no-red-zone、
  WASM の heap／host／runtime の処理と freestanding header の IR の検査までを含み、外部ツールの前に閉じる。
  `cache`: frontend cache の準備・保存と whole-build cache のキー・読み込み・復元・保存・掃除。
- `tool.<実行ファイルの stem>`: `run_tool` が待ち合わせる Clang・リンカーなど。stem の空白・日本語も保持し、
  性能レコードで同じ名前を使います。cache の内部での版の照会は `cache` に含みます。
- `split`・`units`（PB07）: codegen unit に分けるビルドだけの段です。`split` は IR の分割、`units` は unit のキーの計算・unit cache の読み書き・
  ファイルの書き出しで、並列の worker が走る間も呼び出しスレッドだけが開閉します。unit のコンパイルの待ちは `tool.<clang の stem>` です。
- 引数解析、生成後の GPU 検査、成果物の書き出し、`run` の子プロセスは `total_ms` にだけ含みます。

成果物、診断、終了コードは変えません。`1` 以外は無効で、無効時は時計・記録用の文字列・mutex を使いません。
比較時だけ、Mach-O の既存の UUID／署名と、native Windows Clang の標準 COFF object の
`TimeDateStamp`（offset 4 の 4 bytes）を除きます。残りの byte とサイズを検査し、生成物や compiler flags は書き換えません。
PX01 の記録と PX03 のビルド比較は、この同じ JSON を使います（[性能指標の記録](benchmarks.md#性能指標の記録)）。

### 検証コマンド

コンパイラの健全性を検証するコマンドと、変更の種類ごとに回す範囲は、[README の「検証と性能測定」](../README.md#検証と性能測定)にまとめています。ここには、各テストが何を確かめるかを書きます。
`node tests/ai_cost.mjs target/release/tsuzuri` は、コンパイラを変更せず AI 作業コストの定義・独立 golden・37 タスク・診断ループ・外部実測・能力に応じた静的サイズと KB/MCP を検査します（[AI 作業コスト](ai-cost.md)）。

`node scripts/conformance.mjs target/release/tsuzuri` は、`spec/rules/<AREA>.md` の規則（ID `AREA-NNN`、D-58）ごとの適合性テスト（`tests/conformance/<AREA>/`。`Main.tz` の末尾の `// rule:`・`// expect:` の行が期待を書く）を、`check --json`・`run -O0`/`-O3`・`test --json`（native と wasm32）・任意のコマンドで実行して照合し、`node scripts/check-spec.mjs` はコンパイラを使わずに、規則表・テスト・文書のマーカー（`<!-- rule: ID -->`）の整合と、言語リファレンスのカバレッジの表を検査します（`scripts/conformance/` の `directives`・`discover`・`expect`・`run`・`spec`。自己テストは `tests/conformance_harness.mjs`）。
Rust レベルの単体テストは、LLVM がインストールされていない軽量環境でも完全に実行可能です。字句解析、型検査、エラー発生ケース、メモリレイアウト計算、IR の不変条件検証、および 6,500 パターンに及ぶ決定論的なソースコード変異テスト（mutation test）を網羅的に実行します。
`tests/diagnostics.rs` および CLI E2E テストは、複数ファイル構成、宣言境界の判定、括弧内行頭の `let`、不正なシグネチャや認識器のエラー抑制、関数内部での型・所有権エラーからの回復、スコープの復元、エラー関数から返された参照による二次エラーの抑制、50 件を超える正確な省略件数表示と 1000 件の収集上限、デフォルトスタックでの深い回復処理、JSON lines 形式の出力、ならびにファイル出力保護の堅牢性を検証します。
所有権テストでは、正常な move、共有借用、排他借用の検査に加え、move 後の不正使用、部分 move、条件分岐や短絡評価における追跡、再借用の整合性、生存期間の満了検出、およびオペランド評価中における参照先の早期無効化を厳格に検出します。
Node.js による E2E テストスイートは、本物の Clang／LLD ツールチェーン、ネイティブ C ホスト環境、および WebAssembly 実行エンジンを用い、JavaScript の `BigInt` や `Number` による独立した参照計算結果とビット単位で照合します。
最適化の無効化（`-O0`）と有効化（`-O3`）の双方でテストを実行し、100 万回の末尾再帰実行、トラップ発生の正確性、キャリーフラグを含む 128-bit 幅の補助関数の挙動を網羅します。外部ツールが存在しない場合にテストを勝手にスキップして成功扱いにすることはありません。
サンプルコードの検証には、HTTP 経由での WASM モジュール読み込みや、Python によるデスクトップホストのヘッドレス実行環境も含まれます。
複数ファイルのテストでは、モジュール間の名前空間の分離、修飾された高階関数およびレコードの呼び出し、相互再帰、`Main.tz` の選定ロジック、ファイルごとの診断表示、および依存ソースの出力保護が検査されます。
`tests/polymorphism.rs` は、抽象関数本体、型クラス制約、関数要件制約、インスタンスの重複判定、特殊化処理、および型の再帰的増大の検出を検証します。
`tests/e2e.mjs` の多相性 fixture は、C および WASM において整数、浮動小数点、ユーザー定義レコードの演算、高階関数、型クラスのメソッド値、型に基づくモジュール関数の選択と部分適用、所有文字列、評価順序、および 100 万回の末尾再帰を実行して正確性を担保します。
`tests/primitives.mjs` は、decimal 演算の結果を Python の IEEE 754 準拠 decimal コンテキストと厳密に照合し、ネイティブ環境でのメモリ確保と解放を追跡してメモリリークや二重解放を検出します。
`tests/numeric_casts.mjs` は、全ビット幅の整数・符号と f32／f64 間の高速型変換を、`BigInt` による直接丸め、飽和演算の参照実装、および f128 を経由する正確なソフトウェア実装と照合します。NaN、無限大、符号付きゼロ、非正規化数、丸めの中点（tie）および二重丸めが発生しやすい境界値、ならびに飽和の限界値を、ネイティブおよび WASM の `-O0`／`-O3`、ならびに native CPU 指定の各環境で検証します。
`tests/display_parse.mjs` は、すべての f16 ビット列、f32／f64 各 10,000 パターン、f128 の 2,000 パターンに及ぶ決定論的なランダム列と境界値、ならびに decimal や全整数幅の値を、Python の `Fraction` を用いた区間内整数仮数探索および `Decimal` の独立リファレンスと照合します。最短桁表示、非 NaN におけるビット往復の完全性、NaN の分類、decimal の数値および符号付きゼロ、解析失敗時のエラー処理、リソース上限の挙動を、ネイティブおよび WASM の `-O0`／`-O3` で検査します。
`tests/json.mjs` は、RFC 8259 の例、すべてのエスケープ、孤立サロゲート、生の制御文字、先頭ゼロや末尾カンマなどの拒否例、128／129 段の入れ子、32 メンバーを超える object の重複キー、seed 固定の LCG で JavaScript が作る 200 個の値（詰めた形と字下げした形）からなる約 300 個の入力を `Cases.tz` に生成し、`Json.parse` の受理・拒否（種類とバイト位置）と `Json.to_utf8` の FNV-1a を、`JSON.parse`／`JSON.stringify` と手で求めた期待値（字句を保つ数値、整数形のキーの順）に照合します。ネイティブ（確保の追跡で `live == 0`）と WASM（import なし）の `-O0`／`-O3` で実行します。
`tests/strings.rs` および `tests/strings.mjs` は、UTF-16 の型表現、サロゲートペア、文字エンコーディング変換、および従来の UTF-8 動作を検証します。Node.js の標準 `String` をリファレンスとし、コード単位数、添字アクセス、文字列比較をネイティブおよび WASM の各最適化レベルで照合します。
同一のランナーが `tests/strings_runtime.c` の独立した整数演算リファレンスを用いてすべての Unicode スカラー値を小分けに往復変換し、不正な UTF-8 シーケンスや孤立サロゲートの変換が確実にトラップされることを確認します。
また、巨大メモリを確保しないシミュレーション用アロケータにより、$2^{53} - 1$ の文字長上限およびコード単位あたり 2 バイトのメモリ消費量を照合します。WASM においては累積確保量がメモリ上限を超えるような反復処理を実行し、解放された空き領域が正しく再利用されることを検証します。
カリー化のテストでは `tests/currying.rs` が型、捕捉、生存期間を検証し、`tests/fixtures/currying` を `tests/primitives.mjs` から C および WASM の双方で実行します。匿名関数、途中段階での副作用、関数を含む集約値、入れ子の所有文字列、ならびに 40,000 回に及ぶ環境の生成・複製・解放を追跡し、公開関数の各呼び出し完了後にネイティブメモリの未解放バイト数が完全に 0 に復帰することを確認します。
配列のテストでは `tests/arrays.rs` と `tests/fixtures/arrays` を用い、型情報から配列長が独立していること、実行時の動的生成、異なる長さを持つ入れ子配列、空配列、不変性、および借用参照の生存期間を検証します。`tests/primitives.mjs` では 1024 要素を超える生成、確保サイズ計算時のオーバーフロー検出、所有要素や関数要素の複製と解放、100,000 回の末尾再帰、ならびにトラップ挙動を確認します。
連結リストのテストでは `tests/lists.rs` と `tests/fixtures/lists` を用い、配列と同様の検証項目に加え、区切り記号と演算子の共存、型クラスの適用、配列との混在、可変参照による不変性の迂回防止、chunk の型と `List.cons` の容量の定数、一括で作るリストの確保が 1 回であることを検証します。`tests/fixtures/list_chunks` の E2E suite は、`List.cons` で伸ばしたリストの chunk の境界（要素 1 個の最初の chunk から 4,093 slot の上限まで。16 bytes の slot と、大きさのない要素も）とその前後の長さで、走査・添字・`List.tail`・比較・複製・変換・パターン・表示と hash・スタックのリテラルを native と WASM の `-O0`・`-O3` で検証し、native では 100 万要素の clone・比較・`List.tail` も行います。`tests/primitives.mjs` は、chunk の確保数（100,000 要素のリストの確保が 1 回）、複製および所有要素・クロージャ環境の解放、100,000 回の末尾再帰、ならびに WASM のヒープ再利用と、100 万要素のリストが既定の 16 MiB のヒープに収まることを検証します。
メモリ領域のテストでは `tests/storage.rs` が `new` 構文のパース、束縛変数や一時値リテラルのエントリーブロック `alloca` 配置、`new` やメモリ移動・`&mut` に伴うヒープ確保の位置、64 KiB 上限の境界判定、および末尾ループのエントリー配置を LLVM IR レベルで検査します。`tests/fixtures/storage` は `tests/primitives.mjs` からネイティブおよび WASM の `-O0`／`-O3` で実行され、ネイティブでは各呼び出しにおけるヒープ確保回数（スタックに束縛されたリテラルは 0 回、`new` やスコープ外への移動・Copy による複製は各 1 回以上）とメモリリーク 0 を厳密に照合します。

数値ランタイムを変更する際は、`src/runtime/numeric.c` を編集した後に、Clang 22.1.8 を `TSUZURI_CLANG` に指定して `python3 -I src/runtime/generate.py` を実行し、`numeric.ll` を再生成します。
続けて、同じ Clang 22.1.8 と LLVM 22.1.8 の `llvm-link` を `TSUZURI_CLANG`・`TSUZURI_LLVM_LINK` に指定して `python3 -I src/runtime/generate_math.py` を実行し、`math.ll` も再生成して、メタデータおよび attribute ID が `numeric.ll` の最大値より後方へ割り振られるようにします。
`Math` モジュールを使用する場合にのみ `numeric.ll` の後に `math.ll` が結合されます。`numeric.ll`・`math.ll`・生成コードが重複して宣言する LLVM intrinsic は、`math.ll` の有無によらず、`emit_program` の最後にシンボル名ごとに最初の宣言だけが残ります（`math.ll` の結合直後の `declare` の整理は従来のまま残しています）。
トラップおよびループ用の生成メタデータ ID は、両ランタイムの最大 ID より後方の範囲に予約されます。
math 生成スクリプトは、必要な musl 1.2.5 のソースコードを個別にコンパイルしたうえで `llvm-link` を用いて結合します。
固定された再生成環境は Clang 22.1.8 および `llvm-link` 22.1.8（各スクリプトの `CLANG_VERSION`）であり、環境変数 `TSUZURI_CLANG` および `TSUZURI_LLVM_LINK` によってツールパスを指定します。両スクリプトは実行前にツールバージョンを検査し（Apple Clang はバージョン番号が LLVM と対応しないため拒否）、`generate_math.py` は `numeric.ll` の正規化済み ident の一致も検査して、不一致時はファイルを書き換えずに終了します（意図的な検証時のみ `--allow-clang-mismatch` で警告付き続行が可能です）。確認には両スクリプトの `--check` を使用します。
保存処理に先立って同一の Clang で IR のコンパイル検証を行い、未解決の外部関数参照、FMA 命令の暗黙生成、fast-math フラグ、および意図しない拡張精度の混入を厳格に拒否します。
通常の Cargo ビルドにおいて Clang や llvm-link への依存関係を追加することはありません。アップストリームのライセンス条項およびソース取得元のハッシュ情報は `runtime/musl` に同梱されています。

浮動小数点数の平方根（sqrt）および丸め処理は、f32／f64 では型付き intrinsic および明示命令を用い、その他の広幅形式では既存の整数数値ランタイムを使用します。f16 の平方根は、経路が `Hardware` のときだけ `llvm.sqrt.f16` です（丸め処理は常にソフトウェア）。
明示的な `Math.fma` のみが、AArch64 ネイティブ環境（ビルド機が AArch64 のときの `--target native`、または AArch64 の triple）の f32／f64 において `llvm.fma` 命令へと lowering されます。ハードウェア命令を保証できないネイティブターゲット、WASM、およびその他の浮動小数点形式では、高精度なソフトウェア実装 `tsuzuri_soft_fma` が使用されます。
通常の乗算や加算に対して `contract` や fast-math 属性を付与することはなく、libm の `fma` インポートを無用に生成することもありません。
ソフトウェア FMA は、係数の積と加数を符号付き多倍長整数として正確に合成し、既存の `pack` 処理によって 1 回だけ丸め込みます。指数差が $3p + 8$ 桁を超える極小の非ゼロ項については、丸めの中点（tie）の判定方向のみを保存する sticky digit へと縮約します。
これにより、固定長の `LIMBS` 領域を無駄に拡大することなく、f128 や decimal128 の極端な指数差を持つ演算も正確に取り扱うことができます。特殊値（NaN、無限大など）は事前に処理され、decimal 型は十進表記のまま厳密に計算されます。
`Array` の `pairwise`、`Neumaier`、`dot`、`dot_fma` は通常の標準ライブラリ関数として実装されています。`pairwise` は 1 回の所有コピーを `Array.__set` でインプレース更新し、各段の隣接ペアツリー構造を維持します。従来の `sum` や通常の内積計算は左結合の順序と個別の丸め処理を維持します。
ソフトウェア平方根 `soft sqrt` は目標の量子指数を算出した後、整数二乗比較によって仮数部を探索し、2 つの丸め候補の中点の二乗と比較して 1 回だけ正確に丸めます（decimal から binary への変換は行いません）。最小値・最大値関数（min/max）は NaN の伝播と符号付きゼロを厳格に扱い、クランプ関数（clamp）は引数の順序関係の検査を維持します。
初等超越関数（Elementary）は f32／f64 のみに提供されます。musl の標準的な f64 `atan2` 実装において 1 ulp（Unit in the Last Place）を超える誤差が確認されたため、有限の通常比の範囲については double-double 精度による範囲縮小と 31 次の多項式近似級数へと置き換えられました。
縮小後の変数値は 1/8 以下に収められ、多項式係数は 256-bit 精度から上位・下位に分割して保持されます（特殊値や極端な比率の処理はアップストリームの堅牢なロジックを維持しています）。
速度向上の誇大な主張は行いません。`tests/math.mjs` では、FMA を含む `BigInt` 参照実装による基本演算 759,675 件、および 256-bit `mpmath` 参照による初等超越関数 26,376 件をネイティブおよび WASM の `-O0`／`-O3` で照合検証しています。
f16 の単項基本演算は全 65,536 パターン、広幅形式は各 1,000 件の乱数パターンを含み、非 NaN におけるビット完全一致および実行時ヒープ非確保が確認されています。

f16 を LLVM の `half` で計算する経路（D10）は、`F16Path`（`Soft`、`Conversions`、`Hardware`）が `EmitOptions`・`Instrumentation`・`TestRunnerOptions` から `Globals` へ渡り、`FunctionEmitter::binary`・`cast`・`math_builtin` の 3 か所が、経路が許すときだけ `src/llvm_math.rs` の `half_binary`・`half_cast`・`half_sqrt` を呼びます。f16 の値の保存、ABI、デバッグ情報は経路によらず `i16` のままで、演算の前後でだけ `bitcast` で `half` と行き来します。`F16Path` の既定は `Soft` で、WASM は `emit_program` が常に `Soft` にします。`f16` を使わないプログラムの IR は、導入前とバイト単位で同一です。
経路は `driver::f16_path` が選ぶ純関数です。入力は、WASM か、ターゲットの OS とアーキテクチャ、`--cpu`、`CpuFeatures`（ホストの `f16c`・`avx512fp16`・`fp16`。`--cpu native` のときだけ見る）で、`std::env::consts` やホストの `cfg!` を関数の中で読みません。クロスコンパイルを持ち込む変更は、ターゲットの OS とアーキテクチャを渡し、ホストの機能は渡さない（`CpuFeatures::default()`）ようにします。AArch64 は、FEAT_FP16 の有無によらず `Hardware` です（定数 `AARCH64_HALF_WITHOUT_FP16`。`false` にすると、macOS と、`--cpu native` で `fp16` を検出したホストだけです）。x86-64 は `--cpu native` のときだけ、`avx512fp16` で `Hardware`、`f16c` で `Conversions` で、`--cpu generic` は `Soft` です。`Conversions` は、`f16`→`f32`／`f64` と `f32`→`f16` だけを `half` の `fpext`／`fptrunc` にし、演算と `f64`→`f16` は `Soft` のままです。F16C に `f64`→`f16` の命令がなく、LLVM が `__truncdfhf2` を呼ぶことと、`f32` を経由すると二重丸めになることが理由です。能力がなければ `Soft` に戻ります。利用者が経路を指定する手段はなく、`--cpu native` が使えないアーキテクチャの `E2000` は従来どおりです。経路は性能の選択で、結果のビットは変わりません。
`--cpu native` の x86-64 は、`clang -x ir` に `-march=native` と、選んだ経路の `-mf16c`・`-mavx512fp16` を渡し、コンパイラの検出と clang の検出が食い違っても `half` がライブラリ関数（`__extendhfsf2`・`__truncsfhf2`・`__truncdfhf2`）に下がらないようにします。`@cpu` の版は `target-features` がビルドの特徴を置き換えるので、x86-64 の level 1〜3 の版に `+f16c`（`Conversions`）か `+avx512fp16,+f16c`（`Hardware`）を足します（`src/llvm_cpu.rs`）。
`half` の命令は `fadd`・`fsub`・`fmul`・`fdiv`・`fcmp`・`llvm.sqrt.f16`・`fpext`・`fptrunc` で、fast-math フラグも融合もありません。`llvm.sqrt.f16` の宣言は intrinsic の集合で 1 度だけ出ます（`numeric.ll` と `math.ll` は宣言しません）。FEAT_FP16 のない AArch64 では、LLVM が演算ごとに `f32` へ広げて 1 回の `f32` 演算をし、`half` へ丸め直します。`+`・`-`・`*`・`/`・平方根は、`f32` の仮数 24 bit が `2 × 11 + 2` 以上なので二重丸めにならず、結果は 1 回丸めと同じです。生成した機械語がライブラリ関数を呼ばないことは、`tests/f16_hardware.rs` が AArch64（Linux の gnu と musl、Windows の msvc、macOS の各 `-O0`・`-O3`）と x86-64（`-mf16c`、`-mavx512fp16`）で確かめ、フラグなしの x86-64 が呼ぶことも負の対照として確かめます。
結果が NaN のときは、ハードウェアの符号とペイロードに頼らず、`numeric.c` と同じビット（quiet NaN `0x7E00` に、`+`・`-` は左辺、`*`・`/` は両辺の符号の排他的論理和）へ整数の `select` で置き換えます。NaN の判定は `(bits & 0x7FFF) > 0x7C00` で、`fcmp uno half` は使いません。`Math.sqrt` は NaN の入力をそのまま返し、変換は入力の符号を保った目的の型の quiet NaN を返します。この置き換えを外した試作は macOS arm64 で C の `_Float16` と同じ時間でした。その費用と、ほかの形の試作は [benchmarks.md](benchmarks.md#f16-のハードウェア経路d10) にあります（1 回ずつの測定）。
`tests/f16_hardware.rs` は、IR の形（既定は `Soft`、WASM は経路によらず同一で `half` と import がない、`f16` を使わない IR は不変、決定性、演算・比較・平方根・変換）、経路ごとの機械語、`@cpu` の版の特徴、`driver::build` の経路を検査します。`tests/f16_hardware.mjs` は、全 65,536 パターンの単項、二重丸めの罠を含む境界の値、中点、乱数の 2 項演算・比較・変換を、JavaScript の倍精度で厳密に求めた参照（コンパイラを使わない）と、NaN のビットまで照合します。native の `half` の IR（`-O0`・`-O3`、macOS arm64 では FEAT_FP16 なしの `-mcpu=generic` も。`-O3` でベクトル化される一括ループも）、WASM のソフトウェア経路（import なし）、`--cpu generic` と `--cpu native` のオブジェクトを調べます。実行した経路は、オブジェクトの `tsuzuri_soft_` の有無から分類して表示し、環境変数 `TSUZURI_F16_EXPECT`（テスト専用）で期待する経路を決めると、別の経路を通ったときに失敗します。`tsuzuri test` も `-O0`・`-O3`・wasm32 で確かめます。この実行が確かめるのは実行したホストの経路だけです。CI の `targets.yml` は、macOS arm64・Linux x86-64・Linux arm64 の runner で `TSUZURI_F16_EXPECT` を付けて実行します。Linux x86-64 は runner の機能に応じ `native=conversions|hardware` を許容し、現時点では `conversions` を参照と照合済みです。AVX512-FP16 の `hardware` と Windows の実行は未確認です。`benchmarks/run-f16.mjs` は、ソフトウェア経路、`half` 命令、C の `_Float16` を同条件で測ります。
機能テストの `fma_reductions` は長さ 0〜17 および 1025 までの境界値・奇数長において 872 ケースと 2 件のトラップを検証し、C 言語の `fma_runtime` テストはホスト環境の `fma`／`fmaf` と 20,513 組の演算結果を ASan／UBSan 有効環境で照合しています。

生成時のみ Clang を使用し、通常の Cargo ビルド、型検査、および LLVM IR の出力においてローカル環境への LLVM インストールを要求することはありません。
生成スクリプトは、ホスト環境のターゲットトリプル、データレイアウト、CPU 属性、および新しい IR 専用の属性を除き、little-endian ネイティブと wasm32 の双方で同一の整数アルゴリズムを使用します。
自動生成された IR ファイルを直接手動編集することは禁止されており、必ず C 言語ソースの変更とともにスクリプト経由で更新してください。
`numeric.ll` を含む `include_str!` の対象となるランタイム IR ファイル群はすべて Git のバージョン管理下に置かれます（`*.ll` の全体的な除外設定に対して `.gitignore` 内の例外指定で対応しています）。新しいランタイム `.ll` を埋め込む際は例外行を追加し、`sh scripts/check-runtime-includes.sh` を実行して追跡漏れがないことを確認してください。
再生成の整合性は、Clang 22.1.8 と `llvm-link` 22.1.8 を指定した `python3 -I src/runtime/generate.py --check` および `python3 -I src/runtime/generate_math.py --check`（または再生成後の `git diff --exit-code -- src/runtime/numeric.ll src/runtime/numeric_tables.h src/runtime/math.ll`）で検証します。同梱の `numeric.ll` と `math.ll` は Clang 22.1.8（`math.ll` は `llvm-link` 22.1.8 を併用）で生成し、ident を `"clang version 22.1.8"` へ正規化しているため、同じバージョンであれば配布元の違いによらずバイト単位で一致します。
なお、LLVM 23 系など別のバージョンの Clang は未正規化の IR 属性や異なるメタデータ ID を出力するため、両スクリプトは `CLANG_VERSION` と一致しない Clang・`llvm-link` および Apple Clang を拒否します。プログラムのビルド用に `TSUZURI_CLANG` や `TSUZURI_LLVM_LINK` を LLVM 21 へ設定している環境では、生成コマンドの実行時だけ 22.1.8 のツールパスを明示指定し、非互換な差分を手動で取り込まないように注意してください。

tzroutine と並列処理は、`tests/tzroutine.rs`（構文、本体と捕捉の規則、spawn と境界の IR）、`tests/parallel.rs`（`Parallel.*` の検査と lowering）・`tests/parallel_scheduler.rs`（スケジューラーの上の `Parallel.*` と `Routine.scope` の検査と IR）、`tests/removed_features.rs`（TZ12 で削除した `task { }`・`Task<T>`・`Task.*` の `E1040`、利用者の `Task` が勝つこと、`tsuzuri fix` の `Routine.scope`）が検証します。
`tests/features.mjs` の `parallel_scheduler`・`concurrency`・`data_channel` スイートは native と WASM の `-O0`／`-O3` で結果・トラップ・残存確保数を確かめ、`tests/tzroutine_runtime.c`（`tests/tzroutine_runtime.mjs` が P 1・2・4、TSan／ASan で実行）は `tsuzuri_tz_parallel`・`tsuzuri_tz_scope_run`・`DataChannel` を含むランタイムを C から直接検証します。
TZ12 で `tests/tasks.rs`・`tests/tasks.mjs`・`tests/task_runtime.c`・`tests/task_stress.c` を Task とともに削除しました。
単なる経過時間の短縮をテストの合否判定基準とすることはしません。

B08 の `Async` を検証した `tests/async.rs`・`tests/async.mjs`・`tests/features.mjs` の `async` suite は、TZ13 で `Async` とともに削除しました。削除した名前の `E1040` と、利用者の定義（モジュール `Async`、`@alias async`）が先に選ばれることは、`tests/removed_features.rs` が確かめます。

コンピュテーション式は、`tests/computations.rs` が拡張子ごとの宣言制限、複数型クラスの適用、ビルダーの各構文、単相化、クロージャ捕捉、生存期間、未実装操作の検出、ネスト展開深度、および未使用ビルダーの型検査を検証します。
`tests/computations.mjs` は、ネイティブおよび WASM の `-O0`／`-O3` においてカスタム短絡評価、複数回の yield、入れ子の反復、`Delay`／`Run` の有無による挙動差異、評価順序、数値境界、およびトラップをテストします。
ネイティブ環境では全関数呼び出し後の未解放メモリバイト数が 0 であることを検証し、WASM 環境ではデフォルトの 16 MiB を超える累積確保の反復耐性を検査します。また、型注釈のない配列 bind と手書きのループ処理においてメモリ確保量が完全に一致することを確認します。
`.tt` および `.tc` におけるエラー診断の正確な位置特定、ファイル出力保護、ならびに決定論的な IR および WASM 生成も確認されます。
`tests/call_specialization.rs` と `tests/fixtures/computations/Optimization.tz` は、静的に既知の関数値、動的関数値、スコープ外へエスケープする関数値、可変引数の評価順序、所有権を持つ捕捉値および戻り値、相互再帰、ならびに特殊化予算上限に達した際の安全な通常経路へのフォールバックを網羅的に検査します。
同じファイルの `standard_let_chain_workers_are_direct_and_allocation_free` は、`let!` が 2 つの標準 Maybe／Result の連鎖から到達する worker が確保・クロージャの複製・間接呼び出し・apply wrapper を持たないこと（native と wasm32、IR の決定性を含む）を、`known_local_function_values_call_directly` は、let で束縛した関数値（捕捉付き lambda・捕捉なし lambda・部分適用）の呼び出しが直接であることを固定します。
`exhausted_worker_budget_completes_chains_instead_of_cutting_all_of_them` は、600 個の連鎖が予算を使い切るとき、worker の定義が 1,024 個のまま、先頭の連鎖から到達する worker がすべて直接呼び出しで、最後の連鎖が通常の経路を使うことを、`workers_within_the_budget_are_emitted_in_request_order` は、予算内の program の worker が連続した id で要求順に出力されることを固定します。
`union_results_return_through_one_slot` は戻り値 slot を使う関数（constructor・引数を返す exit、`facts::apply` が本体の前に scope の宣言を足す参照引数を含む）と使わない関数を、`tail_forwarding_to_a_cycle_keeps_every_ret` は、相互再帰・局所を経由する再帰・引数のクロージャを経由する再帰を含む、呼び出しを返しうる exit が通常の `ret` のままであること、`no_call_result_leaves_through_a_slot_in_real_programs` は、ベンチマークと fixture の IR で呼び出しの結果が slot に入らないことを固定します。`tests/computations.mjs` は、この 5 つの再帰の 1e8 段が native `-O2`・`-O3` で通ることを実行して確かめます。
コンピュテーション式の実行テストには、520 個の異なる継続によって予算を超過する大規模ケースや、300 個の `let!` の連鎖（約 2,400 個の worker を要求）で予算を使い切って結果が変わらないことの確認、`-O3` 最適化下で 262,144 回のコールバックを実行するストレステストが含まれ、ネイティブおよび WASM の双方でメモリ解放、スタック消費量、および演算結果の正確性が確認されています。
`benchmarks/run-computations.mjs` は、最適化後 IR におけるメモリ確保回数と、手書きの Tsuzuri および C++ 実装との実行時間を分離して測定し、共有 CI 上では `--quick` による意味論の正しさの検査のみを実行します。
Clang の AddressSanitizer（ASan）が利用可能な環境では、
`TSUZURI_ASAN=1 ASAN_OPTIONS=detect_stack_use_after_return=1 node tests/computations.mjs target/release/tsuzuri`
を実行することにより、生成されたネイティブ IR におけるヒープおよびスタックメモリアクセスの完全な安全性を検証できます。

制御構文のテストでは、`tests/control.rs` と `tests/control.mjs` が新しい構文、単相化、再帰の指定漏れ検出、move／loan の反復追跡、OR パターンの束縛とガード条件、アクティブパターンの評価順序と一時値解放、タプル処理、ならびに宣言およびパターンのネスト深度を検査します。
ネイティブおよび WASM の `-O0`／`-O3` において、整数の両端点、正負のステップ幅、ゼロステップ、空のコレクション列挙、NaN、符号付きゼロ、ソフトウェア数値演算、密なジャンプテーブルの境界外アクセス、ならびに 100 万回の match 末尾再帰を実行します。
ネイティブのメモリ確保追跡および WASM のヒープ再利用も検査され、
`TSUZURI_ASAN=1 ASAN_OPTIONS=detect_stack_use_after_return=1 node tests/control.mjs target/release/tsuzuri`
によって追加のメモリ安全性検証を実行可能です。
`benchmarks/run-control.mjs` は、同一の C 言語 ABI を共有する C、C++、Rust 実装と、match、if、`Sub.sub` による末尾再帰を含む 7 つの同一条件ワークロード（matched workloads）を比較します。
小規模な入力データについては独立した `BigInt` 参照実装とも照合され、共有 CI 環境では `--quick` によって意味論の正しさのみを検査します。
`--baseline` オプションを指定すれば、最適化適用前のコンパイラバイナリを同一プロセス内にリンクして交互測定を実施できます。
`tests/tail_recursion.rs` および `tests/fixtures/control/Recursion.tz` は、SSA 命令の配置順序に加え、負のカウンタ値、8／64／128-bit 整数のオーバーフロー折り返し、可変引数のスナップショット、左右オペランドの副作用、トラップ挙動、IEEE 754 加算順序、所有値の解放、ならびに借用を含む引数や非末尾呼び出しにおける安全な通常経路を厳格に検証します。
`tests/local_recursion.rs` はローカルな `let rec` の構文と診断、捕捉の分類、リフトした関数の直接呼び出しとループ（入れ子のグループ、ラムダ式・継続の中のグループ、代入された捕捉）、グループ、`match` の読み取り、コンピュテーション式、未使用の警告を検証し、深さ 1,000,000 の末尾再帰を `-O0` のネイティブで実行します。`tests/features.mjs` の suite `local_recursion`（`tests/fixtures/local_recursion`）は、ネイティブと WASM の両方で、閉じた式から求めた期待値と、リフトした関数のループを検査します。`tests/local_recursion_fuzz.mjs` は、乱数で作った入れ子のグループ・クロージャ・代入される捕捉・借用した文字列と配列を持つプログラムを、独立した JS の評価器（期待値は仕様から求め、コンパイラの出力は使わない）と照合する差分テストです。リフトを変えたときに手で回します。

`tests/features.mjs` は、`tests/fixtures/<suite>` に配置された機能別のテストフィクスチャ（モジュールの可視性制御など）をネイティブおよび WASM の `-O0`／`-O3` で実行し、ネイティブのメモリ追跡によって各呼び出し後に全メモリが完全に解放されること、および WASM バイナリが不要な外部インポートを持たないことを検証します（第 2 引数にスイート名を渡すことで個別のテストスイートのみを実行可能です）。
例えば `node tests/features.mjs target/release/tsuzuri option_result` は、標準ビルダーにおける短絡評価、反復、部分関数のトラップ、参照経由のパターン束縛、Copy 値の独立性、および所有ペイロードの反復解放を包括的に検査します。

任意の実ブラウザ環境における検証手順:

```sh
TSUZURI_BROWSER="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
  node tests/examples.mjs target/release/tsuzuri
```

専用の一時プロファイルを動的に生成してヘッドレスモードの Google Chrome を起動し、WebAssembly モジュールの読み込み成功および UI の正常な活性化を確認します。ローカルマシン上に既存のブラウザプロファイルを使用することはありません。

新機能を設計・実装する際は、構文、型システム、LLVM コード生成、ホスト ABI、エラー診断、および関連ドキュメントのすべてを同時に同期して更新してください。
言語の基本的な値の意味論を改変してしまうような安易な最適化の導入は固く禁じられています。特に、短絡評価、トラップ挙動、符号付きゼロ、整数オーバーフロー、および評価順序の一貫性は、ネイティブと WebAssembly の両ターゲット環境において厳格に確認されなければなりません。
型付き IR が要求する重要な不変条件は、コード生成時における場当たり的なキャストによってではなく、必ずコンパイラフロントエンドの型検査によって論理的に保証される必要があります。

## 初版の次に必要な設計

共有可変キャプチャ（shared mutable capture）、外部パッケージレジストリからの自動依存解決、およびエフェクトシステムによる効果の型付けは現時点で未実装です。
例外処理は関数本体の内部における字句的な大域脱出のみに対応しており、関数の境界やラムダ式の境界を越えてスタックをアンワインドしながら伝播する機構は未対応です。
共有・排他の借用フィールドを含むレコード、複数 region の名前付き契約、再帰的なヒープ型、およびユーザー定義の `Drop` は実装済みですが、region 間の outlives 制約、`let mut` やループで合流する値の region ごとの追跡、トラップ発生時における安全なスタックアンワインドと確実なリソース解放、ならびに汎用ホスト環境を跨いだ完全な所有権移転モデルは今後の課題です。
これらの新機能を追加設計する際にも、生存期間モデル、ホスト境界プロトコル、およびエラーハンドリングの失敗モデルを、型システムおよび静的検査と完全に統合して設計する必要があります。

標準 OS API（Windows は W11）、ハッシュコンテナ、文字列補間、およびネットワークソケット API（E09）は実装済みですが、WASI preview2 および WebAssembly コンポーネントモデルへの対応（E13 の対象外で、計画チケットはありません）、ハッシュコンテナにおける SIMD を活用した群探査アルゴリズム（F08）、ならびに書式指定における Unicode 書記素クラスタ（grapheme cluster）幅の考慮（D09）は今後の実装課題として計画されています。
