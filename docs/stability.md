# 安定性と互換性の方針

コンパイラを更新しても利用者のソースが破壊されないように、維持するものと維持しないものを事前に定義します。本ページは、安定契約として維持する対象、維持しない対象、バージョンと互換性、非推奨宣言の扱い、既知の例外、公開 API 差分の検証手順を整理します。各機能の仕様は [言語仕様](language.md) と [tsuzuri-docs](https://github.com/tatsuya-midorikawa/tsuzuri-docs) にあり、実装構造は [アーキテクチャ](architecture.md) にあります。

## 保証の単位

Tsuzuri は単一の言語仕様をビルド日に基づく日付バージョン（CalVer: `YYYY.MM.DD+stable.N`、先頭ゼロなし 10 進数、`N` は 1 始まりの同日リリース連番）で管理します。コンパイラ更新時は原則として既存ソースの意味論を維持し、破壊的変更を行う場合はリリースノートおよび [既知の例外](#既知の例外) に明記します。

### 安定として保つもの

| 対象 | 保つこと |
| --- | --- |
| 構文と意味論 | 型、値、評価順序、所有権と借用、数値のオーバーフロー・丸め・NaN・トラップ。不具合の修正は除きます |
| std の公開 API | 公開した宣言を削除せず、シグネチャも変えません。例外は [既知の例外](#既知の例外) です |
| 公開 ABI | `export def` の `tz_<name>` シンボル、`--emit header` が出す C ヘッダー、`tsuzuri_` で始まるシンボル（`--overflow-report` の WebAssembly が export する `tsuzuri_overflow_count`・`tsuzuri_overflow_hit` を含む）、`extern` のリンク名と WebAssembly の import 名。`--trap-info` の `.trap.json` と `--overflow-report` の `.overflow.json` のキーも同じ扱いです（キーが増えることはあります） |
| 診断のコード・重要度・JSON のキー | コードの意味を変えず、別の条件へ再利用しません。`--json` の既存のキーを消したり改名したりしません（キーが増えることはあります）。追加の情報のキー（`kind`・`related`・`help`・`expected`・`found`・`candidates`・`scope`・`fixes`、`run` のトラップの `E2005` の `trap`）は値があるときだけ出し、名前と順序、`related` の `role` と修正案の `applicability` の値を変えません（[診断](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/diagnostics.md)） |
| 仕様の規則の ID（G33） | `spec/rules/` の規則の ID（`OWN-012` など）を再利用しません。廃止した規則は行を消さずに `retired` にし、意味が変わる規則には新しい ID を付けます（[仕様の規則と適合性テスト](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/conformance.md)） |
| 診断の kind | すべての診断が持つ `kind` の値（`use_after_move` など）。kind は追加することはあっても、削除・改名・別コードへの移動は行いません。1 つの kind を 2 つに分割するのは互換変更であり、既存の kind は残余の条件に使用し続けます（[kind と explain](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/diagnostics.md)） |
| `tsuzuri guide` | サブコマンドとオプションの名前、`--json` の schema `tz-guide/1` とキーの名前と順序（キーが増えることはあります）、終了コード（出力 0、`--agents`・`--llms-txt` のマニフェスト欠如 1、引数不備 2） |
| `tsuzuri fix --json` | `event` ごとのキー（`fix`・`file`・`summary`）の名前と順序、`status`・`reason`・`applicability`・`stop` の値を変えません（キーが増えることはあります）。終了コードは完了 0、中止 1、引数の誤り 2 です。`--applicability` の既定（`certain`）を変えません |
| `tsuzuri explain` の JSON | `--json` と `--catalog --json` のキーの名前と順序を変えません（キーが増えることはあります）。終了コードは成功 0、引数の誤りと不明な対象 2 です |
| `tsuzuri api-diff` の出力形式 | テキストの行の形と `--json` のキー（キーが増えることはあります） |
| `tsuzuri audit`（E15・W27 Phase 3） | テキストの行の形、`--json` の schema `tz-audit/1` と行の `type`（`audit`・`package`・`extern`・`summary`）、キーの名前と順序（キーが増えることはあります。リーダは未知のキーを無視します。ルートの直接依存に `trusted = true` を指定したパッケージの `@trusted` なし `extern` はテキスト `trusted (dependency)`・JSON `"trusted":"dependency"`）、終了コード（違反なし 0、`E1036` か `--deny-warnings` の `W1010` 1、引数の誤り 2）。互換のない変更は `tz-audit/2` にします |
| マニフェストの権限（E15・W27 Phase 3） | `[capabilities]` の `allow` と依存の `capabilities`・`trusted`（ルート直接依存のみ `trusted = true`）の書き方、権限の 9 個の名前（`env`・`ffi`・`fs`・`gpu`・`net`・`process`・`random`・`stdio`・`time`）。権限の宣言がないプロジェクトは検査しません。権限の名前は足すことはあっても、消したり意味を変えたりしません |
| 知識グラフの schema（facts の行は `tz-facts/1`。G26・D-60） | `nodes.jsonl`・`edges.jsonl`・`tests.jsonl`・`facts/`・`layout/` の行のキーを消さず・改名せず、行の意味を変えません。キーと、`kind`・`rel`・`event`・`conv`・`layout` の語彙を足すのは互換の変更です（リーダは未知のキーと語彙を無視します）。互換のない変更は schema の番号を上げます（[知識グラフの形式](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/knowledge-graph-format.md)） |
| 知識グラフの格納先と `tsuzuri kg`（G27） | `target/tz/kg/` のファイル名、`manifest.json` の schema `tz-kg/1` とキー（`counts` の項目は増えることがあります）、`tsuzuri kg` のサブコマンド・オプション・`--json` のキー・終了コード、`E2009` の kind（[知識グラフ](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/knowledge-graph.md)） |
| `tsuzuri find`（G25） | オプションの名前、テキストの行の形（`{段} {名前} :: {署名}`、`  (+n)`、`no matches`、`... N more; raise --limit (at most 100)`）、`--json` の `event`（`result`・`summary`）とキーの名前と順序（キーが増えることはあります）、段の名前（`exact`・`borrow`・`partial`）、終了コード（結果が 0 件でも 0、プロジェクトの誤り 1、引数の誤り 2）、`find_bad_arguments`・`find_unknown_module` の kind。どの宣言がどの段に当たるか、候補の並びの細部は照合の改良で変わることがあります |
| doc の例（G34） | `///` の中の ```` ```tsuzuri ```` のフェンスの記法: 属性なし・`run=`（パーセント符号化と比べ方）・`test`・`fails=`・`ignore` の意味と、`# ` の隠し行。属性は追加することがあっても、意味を変えません。`tsuzuri test --doc` の `--json` の `type`（`doctest`・`summary`）とキーの名前と順序（`--allow-overflow` で通った `test` の例の `overflow` を含む）、`--list --json` のキー（キーが増えることはあります）、終了コード（成功か 0 件 0、失敗・記法の誤り 1、引数の誤り 2）、`doc_example_invalid`（`E2011`）と `doc_test_failed`（`E2006`）の kind |
| 型付きホール（G25） | `?`・`?名前` は `E1030`（kind `typed_hole`）のエラーであり、プログラムを生成しません。`candidates` の内容と順序、`scope` の整列順序は改良で変化することがあります |
| `tsuzuri mcp`（G29） | ツールの名前、引数のキーと値、`structuredContent` のキー（キーは増えることがあります）、資源の URI、`E2010` と `mcp_*` の kind。`tools.json` のキーを消す・改名するのは互換のない変更です |
| `tsuzuri kg diagram`（G30） | `KIND` の 7 つの名前、`--format` の値（`mermaid`・`dot`）、`--json` の行のキー（`kind`・`format`・`text`・`nodes`・`folded`）、`DiagramOutput` のフィールド、`views/` のファイル名（`modules.mmd`・`types.mmd`・`concurrency.mmd`）、`E2000` の `diagram_*` の kind と終了コード |
| `tsuzuri kg impact` と `test --affected`（G28） | `impact --json` の行の `type` と、`change` の `severity`・`action`・`kind`・`name`・`old`・`new`・`note`、`tests` の `mode`・`affected`・`total`・`reason`・`paths`、`summary` の `breaking`・`non_breaking`・`info`・`omitted`。`--affected --json` の `mode`・`affected`・`total`・`base`・`reason`。`impact` の終了コードは差があっても 0。照会と git のリビジョンの `E2000` の kind `kg_ambiguous_id`・`kg_unknown_id`・`unknown_git_revision` |

### 安定として保たないもの

| 対象 | 理由 |
| --- | --- |
| LLVM IR の形、内部のシンボル名、内部の型の配置 | 最適化と実装のために変化します。`@deprecated` の有無では変化しません |
| ビルドキャッシュと構文解析キャッシュの形式 | コンパイラが変われば読み捨てます |
| 診断のメッセージの文言 | 読みやすくするために直します。コードと位置の意味は保ちます。`related` の `message`、`help`、修正案の `title` と `text` も同じです。どの診断が関連する位置や修正案を持つかも増えることがあります。ヒントの表（`help` とヒントの修正案を付ける規則）も増減します |
| `tsuzuri guide` の本文、`AGENTS.md`・`llms.txt` のテンプレート | 文言・章立て・例・std の索引の行は直します（D-56） |
| `tsuzuri explain` の説明 | 題と本文の文言、例、専用の説明を持つ kind の範囲は直します |
| 知識グラフの brief カードの文言 | 行の並び・文言・優先度・切り詰め方は直します（上限の文字数は保ちます） |
| MCP の本文 | `content` の本文、ツールと資源の説明、`instructions` の文言は直します |
| `kg diagram` と `views/*.mmd` の図の本文 | Mermaid・DOT・Markdown の字句、色、ノードと辺の順序、ラベルの切り方の細部は直します（生成した Mermaid が Mermaid で読めることは保ちます） |
| 警告が出るかどうか | 新しい警告が増えることがあります。`--deny-warnings` を付けたビルドは、コンパイラの更新や、依存パッケージが宣言を非推奨にしたことで失敗することがあります。警告を出す・出さないと `--deny-warnings` の結果は、保証の対象外です。`tsuzuri test` が整数の折り返しを報告してテストを失敗にする（A23。`--allow-overflow` で報告だけ）のも、この扱いです。範囲の証明が強くなると報告される地点は減り、計装の対象が変わると増えることがあります |
| 実験的と書いた機能（GPU カーネルなど） | 仕様が固まるまで変わります |
| `tsuzuri api-diff` が見つける変更の範囲 | 宣言のシグネチャだけを読むので、見つけられない変更があります（[公開 API の差分](#公開-api-の差分)） |
| std の関数が要る権限 | std の関数の本体が変わると、その権限も変わることがあります（権限は本体から導出します）。権限を新たに要るようになった std の関数を、権限を宣言したプロジェクトが使っていれば `E1036` になります。リリースノートで知らせます |

## バージョンと互換性

<!-- rule: EDN-004 --> <!-- rule: EDN-009 -->

Tsuzuri コンパイラおよび言語仕様は、ビルド当日の日付に基づく `YYYY.MM.DD+stable.N`（先頭ゼロなし 10 進数、`N` は 1 始まりの整数、現行バージョンは Tsuzuri 2026.12.22+stable.1）で管理します。同一日に初回リリース（`+stable.1`）のあとに追加リリースを行う場合は、末尾をインクリメントして `+stable.2`、`+stable.3` … と採番します。なお、Visual Studio Marketplace で配布する VS Code 拡張機能は Marketplace および `vsce` の 3 セグメント数値バージョン制約に合わせてビルド日ベースの `YYYY.MMDD.N`（第 2 セグメントは `M * 100 + DD`、例: `2026.1214.1` → `2026.1214.2`、1 月 5 日は `2027.105.1`）で採番します。拡張機能の公開では、同梱コンパイラも同じ日付と連番へ更新し、各 VSIX の `--version` が対応するコンパイラ版と一致することを検証します（例: 拡張 `2026.1214.2` はコンパイラ `2026.12.14+stable.2`）。

- すべてのパッケージ、マニフェストを持たないプロジェクト、単独ファイル、`tsuzuri script`、`tsuzuri repl`、`tsuzuri fmt`、および標準ライブラリは、同一の現行言語仕様で解析されます。
- `Tsuzuri.toml` は先頭に `[package]` セクションを必須とし、`[package]` を欠くマニフェストは `E0002` で拒否されます。`[package]` セクションが受理するキーは `name`、`version`、`namespace` の 3 つのみであり、それ以外の未知のキーはすべて `E0002`（`unknown_manifest_key`）で拒否されます（[パッケージ](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/modules/packages.md)）。
- 通常の `def` の無修飾仮引数（ヒープ所有型・無修飾型変数・関数型）は既定で共有借用（`ref T` 相当）となり、所有権移動は `own T`、排他更新は `mut T` で明示します。`let mut` 所有者・`mut T` 仮引数・`ref mut` 参照からのレコードフィールドおよび配列・コレクション要素への代入が有効です。
- 非正準表記（記号借用・参照外し `&x`・`&mut x`・`*r`・型の `&T`、バックスラッシュなしの旧ラムダ `x -> e`）は `E0004` で拒否されます。一方、数値リテラルのサフィックスは全小文字の正準短縮サフィックス（`86uy`・`5il`・`1200m` 等）と完全型名サフィックス（`86i8u`・`5i64`・`1200d64` 等、フォーマッタ `tsuzuri fmt` が正準短縮サフィックスへ正規化）の双方が受理され、`for` ループのベア `..` およびスライスの終端付きベア `..`（`ref xs[a..b]`・`ref xs[..b]`）も終端を含む閉区間として正準形であり、`<..`・`<..<`・末尾基準位置 `^k` も単一仕様の一部として利用可能です。
- コンパイラ内部の Rust 単体テスト互換エントリ `tsuzuri::analyze*` は既存テスト資産維持のために旧規約を残しますが、現行仕様での単体テスト検証には `tsuzuri::analyze_current` / `tsuzuri::analyze_modules_current` を使用します。

### リリースの計数規則

互換性判断における「リリース」は、以下の規則で計数します。

1. リリースは、コンパイラを利用者へ配布する版を指します。現在は、コンパイラを同梱する VS Code 拡張の配布版（タグ `vsc-v*`）およびコンパイラの配布タグが該当します。
2. 同一コンパイラを複数経路で配布する場合は 1 回と計数します。
3. 前回計数したリリースからコンパイラが変化していない版は計数しません。

予約語を識別子として記述する構文（raw identifier）は存在しません。予約語を追加する場合は破壊的変更としてリリースノートで告知します。

## 非推奨の手順

宣言は、削除する前に非推奨化します。

1. **非推奨アノテーションの付与**: 宣言の `///` 説明コメントに、`@deprecated` で始まる行を追加します。後続テキストが移行先の案内となります（`@deprecated use LegacyLib::Old.next instead`）。`tsuzuri doc` と LSP のホバーは、この行も説明として表示します。警告の対象は `def`（`extern def` を除く）、`record`、`union` です。`const`、`type`、`class`、class のメソッド、`extern def` の `@deprecated` は説明表示のみとなります。
2. **警告の発行**: 別パッケージ（標準ライブラリを含む）が使用すると、警告 `W1005` が報告されます。同一パッケージ内の使用には発行されないため、移行期間中に自パッケージの `--deny-warnings` ビルドが失敗することはありません。標準ライブラリの宣言は全利用プロジェクトで警告対象となります。
3. **削除**: 削除方針は対象によって定まります。
   - 標準ライブラリの公開 API は削除しません。
   - 利用者パッケージの公開 API 削除は非互換変更です。`tsuzuri api-diff` で検証し、registry の互換範囲が変化する版（1.0.0 以降は MAJOR、それ以前は `0.MINOR`）へ更新します。

## 既知の例外

標準ライブラリの公開 API は削除しませんが、以下の変更は利用者のソースに影響し得るため、リリースノートで告知します。

- **std へのモジュールの追加**: 新規モジュール名は予約されます。同名の利用者モジュールは `E1011` になります。
- **std の union への case の追加**: その union を網羅的に `match` するソースが `E1021` になります。case の追加は非互換変更として扱い、別途承認を得ます。
- **std への instance の追加**: orphan 規則により、ディスパッチ位置に利用者の型を持つ利用者のインスタンスは std のインスタンス追加と重なりませんが、次の 3 つは利用者のソースに影響しえます。(1) ディスパッチ位置に無修飾の型変数を持つ std のインスタンス（例: `Map`・`HashMap` の `Index` に対する利用者の `Index<Map<K, i64>, K, i64>`、`Tensor` のスカラー演算 `Mul<'a, Tensor<'a>, Tensor<'a>>`、および `Complex` の実数スカラー演算 `Mul<Complex<'a>, 'a, Complex<'a>>` に対する利用者の `Mul<Complex<Money>, Money, Complex<Money>>` など）は重なりえます。こうした std のインスタンスは固定の一覧テストに載せ、その追加は承認を要する互換性のない変更として release notes で予告します。(2) orphan 規則の対象外のクラス（`Eq`・`Ord`・`Bits` など）のインスタンスを std の型に足すと、同じ型への利用者のインスタンスと重なりえます。(3) std のインスタンスが増えると、候補が 2 つ以上になって曖昧になる式がありえます。

- **macOS の既定の最低 OS 版（M17 / D-67 分岐 6）**: `[macos] min_version` も `MACOSX_DEPLOYMENT_TARGET` もないときの macOS 向けビルドの最低 OS 版（Mach-O `LC_BUILD_VERSION` の `minos`）は、名前付きの `--target aarch64-apple-darwin` と同じく `12.0` に固定します（以前は Apple clang の `--target native` でビルド機の OS 版になり、`--target aarch64-apple-darwin` や同梱の zig では `MACOSX_DEPLOYMENT_TARGET` が効きませんでした）。より新しい OS 版を対象にするときは `Tsuzuri.toml` の `[macos] min_version` または `MACOSX_DEPLOYMENT_TARGET` を使います。生成される LLVM IR は変わりません。
- **組み込みのモジュール `ObjC` の予約と Objective-C の構文（M01・M02 / D-67 分岐 1）**: `ObjC` は標準ライブラリの予約モジュール名になりました。同じ名前の利用者のモジュール `ObjC.tz` は `E1011` になります（ファイル名を変えてください）。あわせて、`extern` の直後の `class`（既存の予約語の新しい位置）と、文脈キーワード `sync`（`extern class` の直後）・`category`（`extern` の直後）、属性 `@returns_retained`・`@returns_not_retained` を足しました。どれも今まで構文エラーだった位置だけで意味を持つので、既存のソースの意味は変わりません。
- **Objective-C の例外の境界（M05 / D-67 分岐 2）**: 予約モジュール `ObjC` に型 `ObjC.Exception` と関数 `ObjC.exception_name`・`ObjC.exception_reason` を足しました。`ObjC` は M01 から予約されているので、利用者の名前とは重なりません。`extern def` とメンバーの結果の `Result<R, ObjC.Exception>` は、以前は `E1004`（`ObjC.Exception` が無い）か `E1008` だった位置だけで意味を持つので、既存のソースの意味と出力は変わりません。
- **型エイリアスまたは `std::Maybe` でオブジェクトを返すメンバーのメソッドファミリー（M05 で見つけた M02 の不具合の修正）**: メンバーの結果のオブジェクトを型エイリアス（`type Made = NSObject` の `Made`）か `std::Maybe<C>` で書くと、Cocoa のメソッドファミリー（`alloc`・`new`・`copy`・`mutableCopy`・`init`）が適用されていませんでした。`copy` などの +1 の結果をもう一度 retain してリークし、`init` ファミリーは消費するレシーバを借用として扱っていました（レシーバを init が解放した後に、Tsuzuri がもう一度 release します）。今は別名を解決した型でメソッドファミリーを決めます。そうしたメンバーの `init` ファミリーはレシーバを所有で受け取るので、`(ref object)` で呼んでいたソースは `E1003`（`expected C, found ref C`）になります（レシーバをムーブして渡してください）。`copy`・`new` などは retain が 1 回減ります。別名も `std::Maybe` も使わないメンバーの出力は変わりません。

- **`@c_layout` レコードの `extern def` での値渡し（W36）**: `ref` のない `@c_layout` レコードを `extern def` の引数・結果に書いたときの C の ABI が変わりました。以前は、引数を `const T *`、結果を先頭の out 引数（`T *out`。戻り値は `void`）で受け渡していました。今は C の構造体の値渡し・値返し（C の `T`）で、ターゲットの C の ABI のとおりにレジスターかメモリーで受け渡します。ソースはそのままコンパイルでき、診断は出ません。ポインターを取る C の関数をこの形で宣言していたプログラムは、引数を `ref R` に、out 引数を `ref mut R` の引数に書き直してください（書き直さないと、C の側は構造体の中身をポインターとして読みます）。`@c_layout` の付かないレコード、`ref R`・`ref mut R`、`export def`、コールバックは変わりません。WebAssembly では、この形は到達したときに `E1008`（`abi_native_only`）になります（以前はポインターで渡していました。`ref R` は引き続き使えます）。リンク名のない `extern def` の C ヘッダーのプロトタイプも、値渡しの形（`tz_record_… f(tz_record_… arg0)`）に変わります。`--backend fast`（既定ではない高速バックエンド）は、そのターゲットでスカラー 1 つ（整数か浮動小数点数）に下がらない値渡し・値返しを `E2002`（`fast_backend_unsupported_construct`）で拒みます。以前のポインターの形は翻訳できていたので、そのプログラムは既定の `--backend llvm` でビルドしてください。

- **Windows の `def main :: Array<string> -> i32` と `Env.args` のコマンドライン分割の UCRT 準拠（W33）**: Windows の実行ファイルが `GetCommandLineW()` を分割する規則を、UCRT（Visual Studio 2008 以降の `wmain` の `argv[1..]`）と同じ規則にしました。`"` の直前のバックスラッシュ（`\"` など）と引用中の `""`、および先頭の空白の扱いが変わり、`"C:\dir\"` は以前は `C:\dir\` でしたが、UCRT と同じく `C:\dir"` になります（末尾にバックスラッシュを含むパスを引用符で囲む場合は `"C:\dir\\"` または `"C:\dir"` と指定してください）。生成される LLVM IR は変わりません。
- **標準ライブラリの予約モジュール `Com` と `extern interface` 構文の追加（W25）**: `Com` を標準ライブラリの予約モジュール名として追加しました。同名の利用者モジュール `Com.tz` は `E1011` となるため改名が必要です。あわせて、`extern` 直後の文脈キーワード `interface`（COM インターフェース宣言）を追加しました。これまで構文エラーであった位置でのみ有効となるため、既存ソースの意味は変化しません。
- **Windows MSVC バイナリの CET 互換・Control Flow Guard 既定有効化（W30）**: Windows x64 MSVC でリンクする実行ファイルと共有ライブラリに `/CETCOMPAT`（ハードウェア CET シャドウスタック互換）を、Windows MSVC（x64・Arm64）の実行ファイル・共有ライブラリ・オブジェクト・LLVM IR に Control Flow Guard の関数表（`cfguard` フラグ `1` と `/guard:cf`）を既定で付与しました。独自のアセンブリ製スタック切替を持つ C コードを `--link` する場合は `--cet-compat off`、CFG を無効化する場合は `--cf-guard off` を指定してください。POSIX・WebAssembly・同梱 MinGW ツールチェーンの既定出力は変化しません。
- **標準ライブラリ関数名と無修飾組み込み関数のシンプル化・重複排除（KS03〜KS06 / D-70）**: 標準ライブラリの公開関数名および無修飾組み込み関数を、C 標準ライブラリ流の簡潔な語彙かつモジュール名との意味重複がない名称へ改名します（KS03 では `Dir`・`File`・`Path`・`Env`・`Time`・`Char`・`Utf8Char` の 32 関数、KS04 では `Maybe`・`Result`・`String`・`Utf8String`・`ZString`・`ZUtf8String`・`Bytes`・`SmallBytes`・`ByteWriter`・`BufIo`・`Json` の 112 旧関数名、KS05 ではコレクション・同期プリミティブ・`Fft`・`MatrixView`・`Tensor`・`TensorCodec`・`TensorIO`・`ObjC` の 22 モジュール 138 旧関数名、KS06 では `IO` の公開入出力 10 関数（`print`・`puts`・`eprint`・`eputs`・`gets` と `try_` 版、旧 18 名からの直接移行）および無修飾組み込み 4 関数（`strdup`・`str`・`int`・`flt`）を改名）。引数順序（D-59）・型シグネチャ・エラー条件・権限分類・コンパクト文字列表現・`@soa` 自動導出・公開ホスト ABI（`tsuzuri_io.read_line`・`tsuzuri_io.write`・`tsuzuri_io_*`・`tsuzuri_os_*` 等）および組み込み `Time.sleep`・局所変数シャドウイング規則の意味論は不変です。旧関数名はすべて `E1040`（`renamed_std_function`・`renamed_io_function`・`renamed_builtin`）として診断され、`Applicability::Certain` の修正案により `tsuzuri fix` 1 ラウンドで自動移行できます。
- **`TensorCodec`・`TensorIO` の形式サフィックス廃止とアーカイブ API 統合（GA20 D5）**: 関数名末尾の不要な形式サフィックス（`_npy`・`_st`・`_npz`・`_csv`）を廃止し、単一テンソル（`encode`/`decode`/`inspect`/`save`/`load`/`mmap`/`mmap_as`/`with_mmap` および `_raw` 版）、区切りテキスト（`encode_text`/`decode_text`/`save_text`/`load_text`）、単一エントリ検査・マップ（`inspect_entry`/`mmap_entry`）へ整理しました。複数テンソルアーカイブは `union TensorCodec.ArchiveFormat` を引数に取る `encode_archive`・`TensorIO.save_archive` と自動判別する `decode_archive`・`TensorIO.load_archive` へ統合しています（`TensorIO` の `fs` 権限関数は 16 → 12 関数）。1 対 1 でシグネチャが一致する旧関数名は `E1040`（`renamed_std_function`）と `tsuzuri fix` で自動移行できます。
- **書き出し専用 WebAssembly モジュールの `tsuzuri_alloc`・`tsuzuri_free` エクスポート除外（PM26 / D1）**: `--wasm-host` を指定しない wasm32・wasm64 モジュール（`.wasm`）のうち、標準入出力で書き出し（`tsuzuri_io.write`）のみを使用し、`tsuzuri_io.read_line`・ホスト ABI・OS API・`--wasm-feature net`・`--allocator counting` のいずれも持たないモジュール（引数を受け取るものや JSPI で spawn するものを含む）からは、`tsuzuri_alloc`・`tsuzuri_free` のエクスポートを外し、`memory` のみをエクスポートします（PM24 後の書き出し専用モジュールから未使用ヒープをリンク時に除去するため）。`--wasm-host wasi`・読み込み・ホスト ABI・OS API・`net`・`counting` のエクスポートおよび IR／`--emit object` の weak 定義は不変です。書き出し専用モジュールに対して独自のホストから `tsuzuri_alloc` を直接呼び出していた場合は、入力 ABI・ホスト ABI（文字列・配列・レコード等）を使う `export def` または `--allocator counting` を使用してください。
- **コレクション 8 モジュールの `iter` 関数の戻り値型変更（PR71 Phase 4 / 案 C）**: `Vec.iter`・`Map.iter`・`Set.iter`・`HashMap.iter`・`HashSet.iter`・`SmallVec.iter`・`Arena.iter`・`PriorityQueue.iter` の戻り値型を、遅延 `Seq<...>` から各モジュールが宣言する具体 `Iterator` レコード（`Vec.Iter<'a> { r }`・`Map.Iter<'key, 'value> { r }`・`Set.Iter<'key> { r }`・`HashMap.Iter<'key, 'value> { r }`・`HashSet.Iter<'key> { r }`・`SmallVec.Iter<'a, N> { r }`・`Arena.Iter<'a> { r }`・`PriorityQueue.Iter<'element, 'priority> { r }`）へ変更しました。`for ... in M.iter ...` の記述はそのまま動作し、ヒープ確保なしで走査できます。`Seq<...>` を期待する箇所や型注釈を書いているコードは、新設の `Seq.of_iter` で変換してください。`Array.to_seq`・`Array.to_seqr`・`List.to_seq`・`List.to_seqr`・`*.of_seq`・`Seq` モジュールの既存関数のシグネチャは変わりません。
- **`pure def` における `|>`・`new [T](n, f)`・`new [|T|](n, f)` の呼び出し検査（GA64）**: これまで `src/pure_rules.rs` は `|>` の右辺と `new` の初期化コールバックを検査していなかったため、副作用のある関数呼び出しが `E1029`（`Domain.run` では `E1038`）にならず通過していました。修正後は通常の呼び出しと同じ規則で検査するため、副作用のない処理であっても、解決できない関数値（レコードのフィールド・配列要素・タプル要素から取り出した関数値、`let mut` の変数、本体で計算して非 `pure` な関数を返す関数の結果 `n |> make 3`、その場で引数を渡したカリー化ラムダ `n |> (\k -> \x -> k * x) 3`）を `|>` や `new` の初期化子に渡すと `E1029` になります。レコードのフィールド等の型を `pure (A -> B)` にして `pure def` を格納するか、直接の関数名・ラムダ・部分適用・`match` アーム・合成（`f >> g`）へ書き換えてください。
- **`pure def`・`Domain.run` における文字列補間・構造的比較・`Hash`・`Display` の要素インスタンス検査（GC78）**: これまで `src/pure_rules.rs` は `K::Interpolated` の `Display`／`Format` メソッドと、`K::StructuralCompare`・`K::StructuralHash`・`K::StructuralDisplay` が呼ぶ要素の `Eq`・`Ord`・`Hash`・`Display` メソッドを検査していませんでした。修正後は通常の呼び出しと同じ規則で検査するため、これらのメソッドに副作用（外部入出力・`Atomic`・`tzroutine`・`Debug.print` 等）がある型を `pure def` の補間やタプル・配列・リストの比較・`Hash.hash`・`Display.display` で使うと `E1029`（`Domain.run` では `E1038`）になります。メソッドを純粋にするか、副作用のある処理を通常の `def` へ移してください。
- **ビルダー名を省略した本体の選定と `match!`／`return!` の展開（GD38 / D-75）**: (1) `IO<unit>` などの一意ビルダーを持つ本体で、制御文（`for`・`if`・`match` 等）の中にだけ `do!` があり、その後に `unit` でない通常の式（例: `IO.puts "done"`）が続く本体は、以前は作成時に `do!` を実行して受理していましたが、`E1003` になります（`do! IO.puts "done"` としてください）。また `if` 前の通常の `let` やループは `IO { ... }` と同じく実行のたびに評価されます。(2) 非標準ビルダーの暗黙本体では `match!` の後ろの文を `Bind` の外側の `Combine` でつなぐため、継続を 0 回・複数回呼ぶビルダーや `Delay` のないビルダーでは結果・評価時点が明示の `Builder { ... }` と一致するように変わります（所有値をアームと後ろの文の両方で使う場合は `E1012`）。(3) 束縛のない無修飾 `do` 本体では `Maybe<Maybe<i64>>` の `return None` が `Some None` ではなく `None` になり、`unit` を返す関数／ラムダは `unit` ビルダーで包まれなくなります。(4) `Delay` のある利用者ビルダーで制御文の中にだけ束縛がありループが外の可変変数に代入する本体は `E1014` になります。(5) `return!` の値型と閉じた期待結果型が現在のビルダーの `ReturnFrom`（最初の引数が型変数のみでないもの）に適合する場合は、他ビルダーの `Bind` より `ReturnFrom` が優先されます。
- **`do!` などのある本体での単独 `return` と改行（GD39）**: `do!`・`let!` などを含む本体および `Builder { ... }` 内で、`return` の次の行に同じか浅い列で書いた式は、以前は `return` のオペランドとして解釈していましたが、単独 `return`（オペランドは `()`）として扱うようになりました。改行の後ろのオペランドを返す場合は `return` の行の先頭より深く字下げするか、同じ行に書いてください。
- **改行後に `{ ... }` で始まるインデント本体と同じ行本体の継続（GD49 / D-75）**: (1) `do`・`then`・`else`・`->`・`=` などの次の行がより深く字下げされた `{ ... }` で始まり、同じ列以上の後続文・同じ行の演算子・`;` 後の文が続く場合、以前は `}` で本体が閉じていましたが、インデント本体全体として解釈されるようになります。(2) キーワードと同じ行で始まった本体が終了した直後の行がキーワード行の先頭より深く字下げされている場合（`let rec` の `and` と行頭継続演算子を除く）、`E0002` になります。
- **`=` の次の行から始まる複数文のインデントブロック（GD51 / D-75）**: `let y =`・`let mut y =`・`let! y =`・`where`・`=`・複合代入の右辺が次の行で `=` の行より深く字下げされている場合、複数の文を含むインデントブロックとして読まれます。以前「`y` の値は最初の文だけで、後続行は外側の関数の文」と読まれていた形（例: `let y =\n    n * 10\n    c = c + 1` や `let y =\n    n * 10; note ()`）は、途中の式がブロックの一部になり `E1003` になります。また、丸括弧 `( ... )` の内部で改行した関数適用が許されるため、`(volume(a\n b, 4))` のようなカンマの書き忘れは `E0002` から 1 行と同じ `E1005` に変わります。
- **ビルダー内の `while let` の展開（GD25）**: `Maybe`・`Result`・カスタム `.tc` ビルダー内の `while let` は、`while` と同じく `B.While`・`B.Delay`・`B.Zero` へ展開されるようになりました。そのため `Delay` を定義しないビルダーや `While` の型が本体の計算と合わないビルダーでの `while let` は `E1018`・`E1003` になります（後続文がない場合は `Combine` は不要です）。各回の値は次の回の前に解放され、反復回数に比例してスタックやメモリを消費しません。
- **空白を挟んだ `return !e`・`yield !e`・`do !e`・`match !e with` の解釈変更（GD94 / D-76）**: キーワードと `!` の間に空白・改行・コメントがある `return !e`・`yield !e`・`do !e`・`match !e with` は単項論理否定として解釈されるようになりました（`match ! value with` のように `!` の前後両方に空白がある形のみ互換のため `match!` として扱い、`tsuzuri fmt` で `match!` に正規化されます）。これらを束縛の形として書いていたソースは `E1003` 等になるか、`Return` と `ReturnFrom` が同じ型を受け取る独自ビルダーでは否定した値になります。束縛の形にするには `!` をキーワードに続けて書いてください。
- **排他スライス `ref mut [(T -> U)..]` で受け取った関数値を呼ぶ関数の効果検査（GB54）**: 効果の検査が `ref mut [(T -> U)..]`（およびそれを含むレコードや `Maybe` 等の型）の中にある関数値を見落としていたため、`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` を付けた関数が呼び出し元から受け取った関数値を呼んでも `E1031` にならず受理されていました。修正後は配列全体の `ref mut [(T -> U)]` と同じく、呼び出し元が選べる関数値の呼び出しとして `E1031`（`effect_unknown_callee`）で拒否されます。関数値を本体内だけで作る閉じた関数や、関数値を含まない排他スライス（`ref mut [i64..]` 等）は引き続き受理されます。
- **`@no_trap` の検査における `Vec.with_cap`・`Vec.reserve`・`Vec.reserve_mut` の負の容量（GB90 / D-75）**: これまで `Vec.with_cap`・`Vec.reserve`・`Vec.reserve_mut`（およびそれらに容量を渡す `PriorityQueue.with_cap`・`Arena.with_cap`）は `@no_trap` でトラップしない組み込み関数として扱われていましたが、負の容量は論理によるトラップとして `trap` に含めるように変更しました。0 以上と証明できない容量（`xs.length * 2`・`Map.len map`・`Int.max 0 n`・ループで数えた変数・関数値渡し `List.map Vec.with_cap`・`PriorityQueue.with_cap 16`・`Arena.with_cap 16` 等）を `@no_trap` 関数から渡すと `E1031`（`effect_trap_in_no_trap`）になります。`if n > 0 then n else 0` で 0 以上にして渡すか、`PriorityQueue.empty()`・`Arena.empty()` を使ってください。`0` 以上の証明ができる容量や非 ZST 要素の長さ式と `2^31` 未満のリテラルを 8 個まで足した式は引き続き受理されます。
- **`@no_trap` の検査における `Parallel.init`・`Parallel.init_with`・`Parallel.init_with_worker` の負の個数（GC85 / D-75）**: これら 3 関数の個数引数が 0 以上と証明できない場合（`Int.max n 0`・`xs.length * 2`・`if n < 0 then return 0` の後の `n`・未検証の変数等）は、負の長さと同じ論理によるトラップとして `E1031`（`effect_trap_in_no_trap`）で拒否されます。`if n > 0 then n else 0` の形にして渡してください。リテラル、`xs.length`、`xs.length / 2`、`n & 255`、`for` ループ変数、`if n >= 0 then` 内など 0 以上と証明できる個数は引き続き受理されます。
- **`@no_trap` の検査におけるアクティブパターンの引数の添字（GC86）**: アクティブパターンの認識器に渡す利用者記述の引数に含まれるリテラル添字（例: `Above (limits[1] * 10)`）が誤ってパターン射影として免除されていた不具合を修正しました。今後は境界内と証明できない場合、`E1031`（`effect_trap_in_no_trap`）で拒否されます。あわせて、`[.., last]`・`[head, ..rest]` などの配列残りパターンが取り出す要素とスライスは、一致後に必ず範囲内であるため `@no_trap` で受理されるようになりました。
- **`@terminates` の検査における自分を受け取る型の関数値と `Arc.new_cyclic`（GC84 / D-75）**: レコード・union・コレクション等に格納した自分自身を引数に取りうる型の関数値（例: `record Loop { step: ref Loop -> i64 -> i64 }`）の呼び出しと、関数値を含みうる型を作る `Arc.new_cyclic` を `diverge` に含めるように変更しました。これらを含む関数に `@terminates` を付けると、実際には停止する場合（受け取った自分を呼ばない、引数を減らして呼び戻す等）でも `E1031`（`effect_diverge_in_terminates`）で拒否されます（`@terminates` を外せば通ります）。`i64 -> i64` のように自分へ戻らない関数値や、結果の側だけ・引数の偶数回だけを通って戻る関数値、`Rc.new_cyclic`／関数値を含まない `Arc.new_cyclic` は引き続き受理されます。
- **効果の検査における隠れた `Drop` とチャネル／`Anchor` 経由の関数値（GC35 / D-75）**: 関数値・`dyn`・`Once`・`Owned.Function`・`Seq`・`Timer`・`Context.AfterFunc` のように型が中身を表さない値、および `Channel`・`SendOnly`・`ReceiveOnly`・`DataChannel.Sender`・`DataChannel.Receiver`・`Anchor.Shared`（とこれらを欄に持つ `Job`・`ErrGroup`）を捨てる関数は、プログラム内に属性が禁じる効果を持つ `Drop` が存在する場合に `E1031`（`effect_unknown_callee`）で拒否されます（借用して受け取る形に変えるか属性を外してください）。`Anchor.release_shared` はプログラム内の全 `Drop` の効果を持ち、関数値を含みうる型の `Anchor.read`・`read_shared`・`update` は全効果属性で `E1031` になります。また、ループ融合はトラップしうる `P` の前に隠れた `Drop` が実行されないよう、`Drop` をループ直後へ移せない組では融合を見送ります。

## 公開 API の差分

`tsuzuri api-diff OLD NEW [--json] [--effective]` は、パッケージやプロジェクトの 2 つの版の公開 API を比べ、1 変更 1 行で出します。互換性のない変更があると、終了コードは 1 です。使い方と出力は [コンパイラの使い方](https://github.com/tatsuya-midorikawa/tsuzuri-docs/blob/main/docs/compiler/cli.md) にあります。

- 互換性のない変更: 公開宣言の削除、シグネチャの変更（型、制約、region、`export` と `const`（`const def`）の取り消し。別のモジュールの `const` の初期化式が `const def` を呼べるので、`const` を外すとそれが壊れます）、record への field の追加（構築式が壊れます）、union への case の追加（網羅的な `match` が壊れます）、既定のない class メソッドの追加、`deriving` の削除。
- 互換性を保つ変更: 宣言の追加、説明の変更、`@deprecated` の追加、`export` の追加。説明の構造化タグ（`@complexity`・`@since`・`@see`）の追加と変更も説明の変更です（G35）。

`pure def` の `pure` を加えるのは契約の追加、取り消すのは非互換な契約の削除として報告します。
ただし、共有借用の補完でシグネチャが変わる場合や、保証する呼び出し段階を変える場合は非互換です。
class メソッドの純粋性の追加も、既存 instance の義務が増えるため非互換です。
効果の属性（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）を足すのは約束の追加で互換、外すのは約束の削除で非互換として報告します。関数を受け取りうる引数を持つ関数に足すのは、呼び出し側が渡す関数にも同じ属性を求めるので非互換です。型変数や長さパラメーター（`[i64; N]` の `N`。結果の型にだけあるものも）を含む関数に足すのも、呼び出し側が選ぶ型と長さのインスタンスごとに検査するので非互換です。属性は生成コードを変えません。
契約の行は、`@requires` を足す（呼ぶ側の義務が増える）・`@ensures` を外す（保証が減る）のを非互換、`@requires` を外す・`@ensures` を足すのを互換として報告します。

`extern` の宣言の `@trusted`（E15）は、人間が確認したアノテーションであり、API には入れません。足しても外しても報告しません。外すと `--warn untrusted-extern` と `tsuzuri audit` の `W1010` が増えることがあります。

既定は宣言のシグネチャの文字列を比較します。
`--effective` は両方を依存込みで型検査し、型エイリアス解決後の型、ケースが 2 つ以上のアクティブパターンのペイロードの型、実際の引数規約、純粋性の呼び出し段階、
制約、region の対応を比較します。書かれた形が前後で同じ変更は、解決後の形で示します。依存の読み込み・型検査に失敗した場合は診断で停止し、構文比較には戻しません。
このモードも、関数本体の挙動・性能・`const` 値の互換性を証明するものではありません。
関数本体の挙動、性能、その他の所有権意味論の変更は検出できません。
`tsuzuri publish` は `api-diff` を呼び出しません。公開前に、前版のチェックアウトと比較してください。

```sh
git worktree add ../geometry-1.2.0 v1.2.0
tsuzuri api-diff ../geometry-1.2.0 .
```

## 現時点の制限

- `tsuzuri fmt` は、指定ディレクトリ直下（ファイル指定時はそのファイルのみ）を対象に整形を行います。
- `W1005` は、非推奨宣言の名前を記述した位置に報告されます。型エイリアス経由の使用はエイリアス定義の 1 件のみであり、利用側には報告されません。パターン内の型注釈（`match` アームの `| q: T ->`、ラムダの `\(p: T) ->`、`for` パターン）に記述した名前には報告されません。
