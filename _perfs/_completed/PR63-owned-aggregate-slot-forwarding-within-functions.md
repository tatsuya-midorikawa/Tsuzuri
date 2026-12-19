# PR63: 関数の中で所有集約値を集約 SSA 値にせず、格納場所を引き継ぐ（分解パターン、`match`・`if` の合流、自己末尾再帰の引数）

| 項目 | 内容 |
| --- | --- |
| ID | PR63 |
| 分類 | 実行速度・サイズ（汎用のコード生成の変更。Wave 6 の子チケット） |
| 優先度 | P1（関数の中で、所有レコードとタプルの全体の複写をなくす。[PR64](../PR64-in-place-owned-parameter-result-abi.md) の呼び出し先が、引数の格納場所をそのまま結果に使う前提になる） |
| 規模 | L |
| 依存 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](../PX07-owned-handoff-and-drop-measurement.md)), ([PR62](PR62-static-drop-plan-for-moved-values.md)) |
| 後続 | [PR64](../PR64-in-place-owned-parameter-result-abi.md), [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PR57](PR57-large-owned-value-internal-abi-and-sret-reuse.md)（`sret`、最終使用の `{ s with ... }` のその場更新）, [PR17](PR17-internal-fastcc-and-small-aggregate-ssa.md)（小さい集約値の SSA 化。32 B 以下は変えない）, [PR35](PR35-self-tail-recursion-unchanged-shared-borrow.md), [PM09](PM09-stack-and-tail-calls.md), [PR56](PR56-match-ref-readonly-copy-payload-views.md) |
| 親 | [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | done |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` の調査に基づく起票。HEAD `97017e1f`、コンパイラ SHA-256 `abe82e4a…`。行番号は HEAD `97017e1f` で確認した。独立レビューは未実施） |
| 承認 | 不要（関数の中の値の置き方だけを変える内部最適化。評価順序、解放、トラップ、外部 ABI を変えない。判断を D1〜D4 に記録する） |
| 改善する劣位 | 所有レコードとタプルは、(1) タプルを組み立てて直後に分解するとき、(2) `match`・`if` の腕の値を合流するとき、(3) 自己末尾再帰で引数を渡し直すときに、LLVM の集約値（`insertvalue` の連鎖と集約値の `phi`）として出力される。関数呼び出しが間に入ると LLVM はこれを分解できない。`-O3` の後の `find_at`（`regex` の `tsuzuri_fp`）には集約値の `phi` が 39 個、`insertvalue` が 651 個残り、命令の 62%（4,571 命令中 2,856）がスタックの読み書きになる。`__text` は命令型の 98,708 B に対して 191,316 B である |
| 手本にする既存実装 | `src/llvm/emitter_expr.rs:1378-1388`（名前 1 個の `let` が、呼び出し・レコード・タプルを格納場所へ直接組み立てる経路）、`src/llvm/emitter_expr.rs:2265-2343`（末尾位置で `%tz.sret` へフィールド単位に書く経路）、`src/llvm/emitter_expr.rs:1953-1967`・`2047-2069`（自己末尾再帰で、変わらない `OwnedMove` の引数を複写せずに渡す経路と `self_tail_slots`） |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`, `src/llvm_control.rs`, `src/llvm_frame.rs`, `src/llvm_drop_plan.rs`, `src/llvm_facts.rs`, `tests/slot_forwarding.rs`, `tests/suite_codegen.rs`, `tests/stack_frames.rs`, `tests/tail_recursion.rs`, `tests/param_facts.rs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 計測対象 | `node benchmarks/run-handoff.mjs`（`handoff` の 1 バイトあたりの命令数、`algorithm` の 1 サンプルあたりの命令数）、`benchmarks/algorithm/run.mjs`（時間、`__text`、`-O3` のビルド時間）、最適化後の IR の集約値の `phi` と `insertvalue` の個数、`benchmarks/run-apps.mjs` |

## 実装者向け早見

- 対象は、32 B を超える所有集約値（レコード、タプル、共用体、固定長配列で、解放が要るもの）です。32 B 以下で解放の要らない値は、PR17 の SSA のままにします（D1）。
- 変える場所は 4 つです。
  1. **分解パターン**: `let (a, b, c) = e` と `match e with | (a, b) -> ...` の束縛が、`$match` の格納場所のフィールドをそのまま自分の格納場所にする（複写しない）。
  2. **タプルの組み立て直後の分解**: `e` がタプルのリテラルで、要素がローカル全体のムーブのとき、束縛の名前を元のローカルの格納場所へ付け替える。
  3. **`match`・`if` の合流**: 腕の値を集約値の `phi` にせず、結果の格納場所へ各腕が直接書く。
  4. **自己末尾再帰**: 所有集約値の仮引数を、反復をまたいで 1 つの格納場所に置く。集約値の `phi` を出力しない。
- 「元のローカルがこの後どこからも読まれない」ことは、[PR62](PR62-static-drop-plan-for-moved-values.md) の `DropPlan::dead_after` で判定します。
- **最初に読む**: `src/llvm_control.rs:1370-1410`・`1586-1588`・`1733-1808`、`src/llvm/emitter_expr.rs:219-243`・`365-384`・`1198-1245`・`1918-2070`・`3257-3260`・`3319-3342`、`src/llvm_frame.rs:418-482`・`1278-1303`。

## 目的

1. 関数の中で、所有集約値のムーブを「全体の読み出し＋全体の書き込み」ではなく、格納場所の引き継ぎ（複写なし）にする。
2. 自己末尾再帰のループで、所有集約値の状態を 1 つの格納場所に置き、変わったフィールドだけを書く。
3. 最適化後の IR に、32 B を超える集約値の `phi` と `insertvalue` の連鎖を残さない。

## 着手条件と停止条件

### 着手条件

- [PR62](PR62-static-drop-plan-for-moved-values.md) が `done` で、`DropPlan::dead_after` と静的ローカルの判定が使えること。
- before を `target/perf/PR63-before` に取ってあること。

### 停止条件

- **S1**: 格納場所を共有した 2 つの束縛が、同時に生存する経路がある場合（別名の読み書きで値が壊れる）。`TSUZURI_DROP_PLAN=audit` と同じ形の検査（引き継いだ後に元の名前から読んだらトラップ）で検出し、判定を直せなければ、その構文の引き継ぎをやめる。
- **S2**: `benchmarks/run-apps.mjs` の 11 種目、`benchmarks/algorithm` の命令型 `tsuzuri`、`handoff` の `imp` のいずれかが、同じ計測機の 9 サンプルの中央値で 2% を超えて遅くなる場合。値をレジスタに置けていた経路をメモリへ落としている。閾値（D1）を上げるか、対象の構文を絞る。
- **S3**: 自己末尾再帰のテスト（`tests/tail_recursion.rs` の深さ 100,000 のテスト、`834-915`）でスタックが伸びる場合。

## 現状と計測

コード生成の現状（HEAD `97017e1f`）:

- タプルのリテラルは、`zeroinitializer` から始める `insertvalue` の連鎖です（`src/llvm/emitter_expr.rs:3331-3342`）。レコードのリテラルも同じです（`3319-3329`）。`let` の初期化子と `match` の対象を作る経路は `frame_aggregate`（`src/llvm_frame.rs:1278-1303`）です。
- `let (x, y, z) = e` は、`MatchOrigin::LetDestructuring` の `match` として構文解析されます（`src/parser.rs:4714`）。コード生成は `match_expression`（`src/llvm_control.rs:1370`）を通ります。
- 対象の値は `$match` の格納場所へ書かれます。束縛はその格納場所のフィールドへの GEP の別名になり（`src/llvm_control.rs:1586-1588`）、所有値の束縛は、そこから値を読み、元をゼロにして、新しい格納場所へ書きます（`1733-1745`）。
- 対象がタプルのリテラルや呼び出しのときの近道はありません。近道は 2 つだけです。32 B 以下で解放の要らないタプルを SSA に置く経路（`989-1054`）と、名前 1 個の `let x = 呼び出し／レコード／タプル／更新` を格納場所へ直接組み立てる経路（`1378-1388`、`can_direct_sret_expr` `2229-2258`）です。
- 末尾位置でない `match`・`if` は、腕の値を集約値の `phi` で合流します（`if`: `3257-3260`、`src/llvm_frame.rs:454-457`。`match`: `src/llvm_control.rs:1769-1775`・`1795-1799`）。
- `sret` を使う呼び出しは、宛先が渡されないとき、一時の格納場所へ受けてから集約値として読み直します（`src/llvm/emitter_expr.rs:966-976`）。
- 自己末尾再帰は、`br label %loop` と、仮引数ごとの `phi` を出力します（`371-384`）。512 B 以下の所有集約値の仮引数は集約値の `phi` で、ループの先頭で毎回 `store %pN, ptr slot` されます（`bind_local` `239-240` → `bind_slot` `1198-1205`）。戻り辺の引数は、読み出しとゼロ書き込みです（`2379-2388`）。その場更新の経路も、更新の後にレコード全体を読み直します（`2484`）。
- `OwnedMove`（512 B を超える所有引数）の仮引数は、ポインタの `phi` です。変わらないときはポインタをそのまま渡し（`1953-1967`・`2047-2051`）、変わるときは入口ブロックの `self_tail_slots[i]` へ書きます（`2052-2069`）。

`let (tgt, fwd1, vis1, gen1) = match fwd.trans[i] with | Uncompiled -> compile ... fwd vis gen | cached -> (cached, fwd, vis, gen)`（`RegexEngine.tz:1554-1557` の形）は、今は次の順に出力されます。

1. 呼び出しの腕は、結果を集約値にする（`sret` の大きさなら、一時の格納場所から読み直す）。
2. タプルの腕は、各要素を読み出しとゼロ書き込みでムーブし、`insertvalue` でつなぐ。
3. 2 つの腕を集約値の `phi` で合流する。
4. `phi` を `$match` の格納場所へ書く。
5. 束縛ごとに、フィールドを読み、元をゼロにして、新しい格納場所へ書く。

176 B の `LazyDfa` は、この 1 文で 3 回（タプルの組み立て、`$match` への書き込み、束縛への書き込み）複写されます。

計測（条件は [PX07](../PX07-owned-handoff-and-drop-measurement.md) の「現状と計測」）:

- `handoff` の 1 バイトあたりの命令数は、`fp` が 27.02、`imp` が 23.03 です。この差（+17%）が、関数の中の受け渡しの費用です。サイクル数は両方とも 9.3 サイクル/バイトで、差はありません。
- `-O3` の後の `find_at`（単一モジュールで最適化した IR）は、集約値の `phi` が 39 個、`insertvalue` が 651 個、`extractvalue` が 267 個です。
- 既定のビルドの `regex` `tsuzuri_fp` は、全命令 47,900 のうち 33.8% がスタックポインタ相対の読み書きです（命令型は 24,753 命令の 13.4%）。`find_at` のフレームは 2,144 B です。
- LLVM の `reg2mem` を最適化の前にかける実験（集約値の `phi` をいったんメモリへ落とす。LLVM 23.1.1、単一モジュール）では、命令数は減りませんでした（`regex` `tsuzuri_fp` 62.4 M → 64.5 M）。LLVM の側のパスでは直らないので、出力の時点で複写を作らない形にします。

## 変えてはいけない意味

1. 評価順序を変えない。タプルの要素、`match` の対象、自己末尾再帰の引数は、今と同じ順に評価する。自己末尾再帰は、全引数を評価してから仮引数へ書く（`loop b a` のような入れ替えで値が壊れない）。
2. 解放の回数・順序・時点を変えない。格納場所を引き継いだ値の解放の責任は、引き継いだ束縛へ移る。
3. 借用の規則を変えない。借用中の値、読み取り専用のビュー（PR56）、`ref mut` の対象は、引き継ぎの対象にしない。
4. 32 B 以下で解放の要らない集約値の出力を変えない（PR17）。
5. Native と WebAssembly、`-O0` と `-O3`、fast バックエンド、分割コード生成で同じ意味にする。IR は決定的に保つ。デバッグ情報（`-g`）で、束縛の名前から正しい値が見える。

## 仕様

### Phase 1: 分解パターンと、タプルの組み立て直後の分解

- `$match` の格納場所が、この `match` のために作った一時の格納場所（借用した場所ではない）のとき、所有値の束縛は、フィールドへの GEP をそのまま自分の格納場所にする。読み出し、ゼロ書き込み、新しい格納場所への書き込みを出力しない。フィールドの解放の責任は、束縛のスコープへ移す。
- 対象がタプルのリテラルで、パターンがタプルのとき、`$match` の格納場所を作らない。要素ごとに次のどちらかにする。
  - 要素がローカル全体のムーブで、`DropPlan::dead_after` が真のとき: 束縛の名前を、元のローカルの格納場所へ付け替える。
  - それ以外: 要素の値を、束縛の格納場所へ直接評価する。
- 対象が `sret` を使う呼び出しのとき、`$match` の格納場所を宛先として渡す（`emit_fastcc_call` の `dest_sret`、`src/llvm/emitter_expr.rs:957-964`）。集約値として読み直さない。

### Phase 2: `match`・`if` の合流

- 末尾位置でない `match`・`if` の結果が対象の型のとき、結果の格納場所を 1 つ作り、各腕がそこへ直接書く。集約値の `phi` を出力しない。
- 腕の値の書き方は、末尾位置の `emit_expr_into_sret_tail`（`2265-2343`）と同じにする。呼び出しは宛先として渡し、レコードとタプルのリテラルはフィールド単位に書き、ローカルのムーブは Phase 1 の付け替えができるときは付け替える。
- 結果を分解パターンが受けるとき、結果の格納場所を `$match` の格納場所として使う。

### Phase 3: 自己末尾再帰の仮引数

- 対象の型の仮引数に、新しい束縛の方式を足す。入口ブロックで `%argN` を格納場所へ 1 回書き、ループの中では格納場所から読む。この仮引数の `phi` は出力しない。
- 戻り辺では、全引数を評価し、`drop_all` を走らせた後に、仮引数の格納場所へ書く。次のときは書かない。
  - 引数が、その仮引数そのもの（変わらない）。
  - 引数が、その仮引数を基底にしたその場更新（`{ p with f = e }`）で、更新が格納場所の上で済んでいる。
  - 引数の束縛が、Phase 1・2 でその仮引数の格納場所を引き継いでいる。
- その場更新（`2476-2492`）は、基底が格納場所を引き継がれるとき、更新の後にレコード全体を読み直さない。

### 後続へ提供するインターフェース

- 関数の本体について、「結果（または結果のタプルの第 k 要素）の格納場所が、第 j 仮引数の格納場所と同じ」かを答える関数。[PR64](../PR64-in-place-owned-parameter-result-abi.md) の呼び出し先が、書き戻しを省く判定に使う。

## 設計

- **格納場所の付け替えの安全性**: 所有値は線形に使われるので、ムーブ元は、再び束縛されるまで読まれません。`let` の不変のローカルは再束縛されないので、付け替えは常に安全です。`let mut` のローカルは、ムーブの後に代入されると、元の格納場所に別の値が入ります。Phase 1 では、ムーブ元が `let mut` で、ムーブの後に代入がある場合は付け替えません。
- **PR62 との関係**: 付け替えたムーブ元は、解放計画で `Moved` の静的ローカルです。ゼロ書き込みと解放は出力されないので、付け替え先の値を壊しません。動的ローカルは付け替えの対象にしません。
- **入口ブロックへの書き込み**: 入口ブロックには今、`alloca` とデバッグの宣言だけを出力しています（`365-370`）。仮引数を 1 回書くための行の一覧を足します。
- **仮引数を格納場所から読む箇所**: 長さの仮定を出力する `assume_parameter_lengths`（`src/llvm_facts.rs:257-266`）と、仮引数の再束縛の判定 `body_rebinds_promoted_param`（`src/llvm/emitter_expr.rs:1734-1774`）を、新しい束縛の方式に合わせます。
- **フレームの大きさ**: 付け替えで格納場所の数が減ります。一時の格納場所には今と同じく `llvm.lifetime.start`・`end` を付けます（`tests/stack_frames.rs:584-623` の対の検査）。

## 実装手順

1. before を取る: `node benchmarks/run-handoff.mjs target/release/tsuzuri --metrics target/perf/PR63-before`、`node benchmarks/run-algorithm.mjs target/release/tsuzuri --languages tsuzuri,tsuzuri_fp --metrics target/perf/PR63-before`。
2. Phase 1 を実装する。確認: `cargo nextest run --locked --test suite_codegen --test suite_frontend --test suite_ownership slot_forwarding:: pattern_matching:: stack_frames:: param_facts::`。
3. Phase 2 を実装する。確認: 手順 2 のテストに加えて `cargo nextest run --locked --test suite_frontend control::`。
4. Phase 3 を実装する。確認: `cargo nextest run --locked --test suite_codegen tail_recursion:: stack_frames::`。
5. Native の `-O0`・`-O3` と `wasm32`・`wasm64` で、`node tests/features.mjs` の全 shard と `tsuzuri test --doc std` を通す。
6. after を取り、S2 を判定する。最適化後の IR の集約値の `phi` と `insertvalue` の個数を数える（`tsuzuri build <dir> -O3 --no-kg --emit llvm -o <file>` の出力を `clang -O3 -x ir -S -emit-llvm` にかけて数える）。
7. 文書を更新する。

## テスト計画

- `tests/slot_forwarding.rs`（新規。`tests/suite_codegen.rs` に `mod slot_forwarding;` を足す。`tests/param_facts.rs:4-13` の `emit` と `tests/stack_frames.rs:5-120` の `body_of`・`allocas` を使う）:
  - `let (a, b) = (x, y)` で、`x`・`y` が 64 B の所有レコードのとき、IR に `insertvalue` と、束縛のための `alloca` の追加がないこと。
  - `let (r, s1) = step s` で、`step` が `sret` を使うとき、`$match` の格納場所が `sret` の宛先になり、`s1` のための別の `alloca` がないこと。
  - `let v = if c then f a else (x, y)` で、集約値の `phi` がないこと。
  - 64 B の所有レコードを回す自己末尾再帰で、`loop:` の先頭に集約値の `phi` と `store %p` がないこと。引数を入れ替える再帰（`loop b a`）が正しい値を返すこと。
  - `let mut` のムーブ元がムーブの後に代入されるとき、付け替えが起きないこと。
- 実行のテスト: 解放を数える型を、上の各構文で使うプログラムを、Native の `-O0`・`-O3` と `wasm32` で実行し、解放の回数が変更前と同じであること。
- 既存のテスト: `tests/tail_recursion.rs`（ループと `musttail` の形、深さ 100,000）、`tests/stack_frames.rs`（`alloca` の個数と lifetime の対）、`tests/param_facts.rs:1745-1791`（PR57 の `sret` の転送）は、今の形を固定しています。変わる箇所の期待値を更新します。
- デバッグ情報: `node tests/debugger.mjs` で、付け替えた束縛の値が表示されること。

## ドキュメント

- [docs/architecture/04-ownership-and-lowering.md](../../docs/architecture/04-ownership-and-lowering.md) の「レコード更新」「タプル一括代入」「メモリ領域（スタックとヒープ）」と、[docs/architecture/05-llvm-wasm-and-abi.md](../../docs/architecture/05-llvm-wasm-and-abi.md) の「局所変数の配置先（PB16）」「末尾再帰」に、格納場所の引き継ぎと、自己末尾再帰の仮引数の置き方を書く。
- 利用者から見える振る舞いは変わらないので、`docs/language.md` と `Tsuzuri-Reference` の更新は要らない。

## 受け入れ条件

- [x] `handoff` の `fp` の 1 バイトあたりの命令数が、`imp` の 1.05 倍以下になる（起票時は 27.02 と 23.03）。
- [ ] 最適化後の `find_at`（`regex` の `tsuzuri_fp`）で、32 B を超える集約値の `phi` が 0 個になり、`insertvalue` が起票時の 651 個の半分以下になる。
- [ ] `regex` `tsuzuri_fp` の `__text` と `-O3` のビルド時間が before より減る（値を記録する）。
- [x] 自己末尾再帰の深さ 100,000 のテストが、Native と WebAssembly の `-O0`・`-O3` で通る。
- [x] 解放の回数を数えるテスト、`live == 0` のスイート、デバッガのスイートが通る。
- [x] `benchmarks/algorithm` の命令型 `tsuzuri`、`handoff` の `imp`、`benchmarks/run-apps.mjs` が遅くならない（S2）。

## 落とし穴

- 束縛が GEP の別名のまま残ると、スコープの解放の一覧（`(格納場所の名前, 型)`）に、親の格納場所とフィールドの両方が載り、二重に解放します。引き継いだら、親の格納場所の該当フィールドを解放の対象から外します。
- 自己末尾再帰で、引数の評価が仮引数の格納場所を読む場合があります（`loop (f p) p`）。全引数を一時の値に評価してから書きます。書かない最適化（変わらない引数）は、その引数がほかの引数の評価より後に読まれないことに頼りません。
- `match` の腕が発散する場合（`return`・トラップ）、結果の格納場所へは書きません。合流の後に読む側は、発散しない腕だけを前提にします。
- 共用体の値を結果の格納場所へ書くときは、パディングを保つ書き込み（`store_preserving_padding`）を使います。タグをパディングに置くレイアウト（PM28）があるためです。
- WebAssembly では、アドレス 0 の `alloca` があります。フレームの判定（`src/llvm_frame.rs:1447-1475`）は、ムーブ済みのゼロと区別するためにポインタと長さの両方を見ます。フレームの格納場所は引き継ぎの対象にしません。

## 対象外

- 関数をまたぐ受け渡し（[PR64](../PR64-in-place-owned-parameter-result-abi.md)）。
- レコードを分解して、同じ型のレコードを組み立て直すときの、フィールド単位の格納場所の共有。[PR64](../PR64-in-place-owned-parameter-result-abi.md) の Phase 2 で扱う。
- 32 B 以下の集約値の出力の変更。
- 型付き AST と LLVM IR の間に、汎用の中間表現を足すこと。

## 決定事項

- **D1**（委任で決定）: 対象は、32 B を超え、解放が要る所有集約値にする。32 B は PR17・PR20 の閾値（`PROMOTED_BYVAL_THRESHOLD`、`src/llvm_facts.rs:8`）と同じ値である。S2 に当たるときは、64 B との比較を計測して決め直す。
- **D2**（委任で決定）: 引き継ぎの対象は、[PR62](PR62-static-drop-plan-for-moved-values.md) の静的ローカルだけにする。動的ローカルは今の出力のままにする。
- **D3**（委任で決定）: `PROMOTED_OWNED_THRESHOLD = 512`・`SRET_THRESHOLD = 256`（`src/llvm_facts.rs:14`・`21`）は、このチケットでは変えない。この 2 つは、中くらいのレコードを LLVM がレジスタへ載せる前提で決めた値で、[PR64](../PR64-in-place-owned-parameter-result-abi.md) が見直す。
- **D4**（委任で決定）: Phase 1 → 2 → 3 の順に、それぞれ計測して進める。Phase 3 が S3 に当たるときは、Phase 1・2 だけで閉じて、Phase 3 を別のチケットにする。
- **D5**（委任で決定）: スロットを渡す側だけでなく、受け取る側も静的ローカルに限る。動的ローカルは、ムーブの後にスロットをゼロにし、出口で中身を読んで解放する。戻り値の格納先として呼び出し先に渡したスロットを LLVM は要素に分けないので、動的ローカルがそこを引き継ぐと、空の値の解放が残る。この条件がないと、既定のビルドの `regex` `tsuzuri_fp` で、`free(NULL)` が 1 サンプルあたり 13 回から 170,869 回に増え、命令数が 64.04 M から 65.39 M に増えた。条件を足すと、`free(NULL)` は 13 回、命令数は 58.24 M になる。
- **D6**（委任で決定）: S1 の「引き継いだ後に元の名前から読んだらトラップする」検査は足さない。元の名前からの読み出しは所有権検査（E1012）が拒否し、元のローカルの解放は解放計画が決めるので、残る危険は、引き継いだ後に計画が成り立たないと分かる場合だけである。そのときは、引き継ぎを使わずに本体を出力し直す（`Again`）。`benchmarks/algorithm`・`examples/`・`tests/fixtures/`・`benchmarks/` の 233 プロジェクトの 434 ビルドでは、出力し直した本体はなかった。すべての本体を出力し直すように変えたコンパイラで、`--lib` と `suite_codegen`・`suite_ownership`・`suite_types` を実行し、新しい出力の形を調べるテストと、引き継ぎの起きない `-g` のテスト 1 件以外が通ることを確かめた。
- **D7**（委任で決定）: `TSUZURI_DROP_PLAN` の `off` と `audit`、`-g` の出力は、変更前のままにする。監査は、ムーブした後の格納場所がゼロであることを前提にする。`-g` では、束縛ごとに自分のスロットを持つ（G16 D7）。
- **D8**（委任で決定）: Phase 3 の対象を、値がその場所に残るバックエッジを 1 つ以上持つ仮引数に限る（`parameters_passed_on`）。どの周でも呼び出しの結果を受け取る仮引数は、スロットに置くと複写が増える。`regex` `tsuzuri_fp` の命令数は、対象の仮引数をすべてスロットに置くと 0.9% 増え、1 つも置かないと 7.6% 増える（既定のビルド）。
- **D9**（委任で決定）: どのバックエッジも仮引数のスロットへ書かない関数では、複数のバックエッジを 1 つのブロック（`tz.latch`）に集める。集めないと、LLVM が、一部の引数が変わらないバックエッジだけで内側のループを作る。既定のビルドの命令数は、集めないと `regex` `tsuzuri_fp` で 5.3% 増え、すべての自己末尾再帰で集めると `deflate` `tsuzuri_fp` で 5.7% 増える。
- **D10**（委任で決定）: 32 B を超え 256 B 以下の所有集約値を返す関数は、PR03 の戻り値スロットで `ret` を 1 つにまとめる。LLVM が関数をインライン化すると、複数の `ret` が集約値の `phi` になるためである。値が呼び出しの結果になりうる関数は、LLVM の末尾呼び出しを残すために対象にしない。まとめないと、既定のビルドの `tsuzuri_fp` の命令数は 0.7〜1.3% 増え、`handoff` の `fp` は 1 バイトあたり 24.0 から 26.0 に増える。`--lto full` の `regex` `tsuzuri_fp` だけは、まとめないほうが 4.0% 少ない。
- **D11**（委任で決定）: 合流に使うスロットは、分岐の中では、ほかのローカルに引き継がない。引き継いだローカルが、分岐の値を書く時点でまだ生きていることがある（乱数のプログラムが見つけた）。
- **D12**（委任で決定）: 共用体の値は、今と同じ読み書き（`load`・`store`）で複写し、`memcpy` に変えない。`handoff` の命令数が 1 バイトあたり 1.0 減る実験結果があったが、32 B 以下の値の出力が変わる（「変えてはいけない意味」の 4）。引き継ぐスロットと合流のスロットは、共用体のペイロードの中には作らないので、パディングを保つ書き込みは要らない。
- **D13**（委任で決定。[PR62](PR62-static-drop-plan-for-moved-values.md) のレビューの指摘）: 末尾位置の式が作った一時値を、その式の終わりで手放す（`tail`）。`then` が所有値を作り、`else` の途中に `return` があると、`return` が `then` の値を解放しようとして、不正な IR（E2002）になっていた。変更前の `main` にもある不具合で、分岐の合流を変えるこのチケットで直す。

## 完了の記録（2026-12-19）

- **実装内容**:
  - `src/llvm_forward.rs` を足した。解放が要る 32 B 超の集約値（`facts::stays_in_slot`）を、関数の中では集約値の SSA 値にしない。Phase 1（分解パターンと、組み立てた直後に分解するタプル）、Phase 2（`match`・`if` の合流）、Phase 3（自己末尾再帰の仮引数）の 3 つを入れた。
  - 分岐の合流は、`if`・`match`・フレームの値の 3 か所にあった出力を `meet_branches` と `Arms` にまとめ、`phi` で合流する形とスロットで合流する形を同じ経路にした。
  - スコープの項目が自分のローカルとフィールドの経路を持つ（`Owned`）ようにして、2 つのローカルが同じスロットを持てるようにした。
  - 後続の [PR64](../PR64-in-place-owned-parameter-result-abi.md) のために `parameter_holding(expression)` を用意した。式の値が、どの仮引数の格納場所に複写なしで残っているかを答える。自己末尾再帰の戻り辺が、書き戻しを省く判定に使っている。
- **起票時の仕様との違い**: 受け取る側も静的ローカルに限る（D5）。Phase 3 は、値がその場に残る仮引数だけを対象にする（D8）。戻り辺を集めるブロック（D9）と、所有集約値の戻り値スロット（D10）を足した。S1 の実行時の検査の代わりに、本体を出力し直す（D6）。
- **計測条件**: 2026-12-19、Apple M1 Max、macOS 27.2.1、Apple clang 21.0.0（`TSUZURI_CLANG` は未設定、`distribution: none`）、`-O3 --cpu generic --no-kg`、9 標本の中央値。[PX07](../PX07-owned-handoff-and-drop-measurement.md) の `benchmarks/run-handoff.mjs` を使った。[PR61](../PR61-inline-null-check-in-free-wrapper.md) の null 判定は入っていない。
  - 変更前: [PR62](PR62-static-drop-plan-for-moved-values.md) と、そのレビューの修正までを含む release ビルド（SHA-256 `d3a17b5809f76cd9b792b3326bea1591c54de6e2f6da8f10ac4655eba6d6b2ff`）。負荷平均は `142.51 141.41 125.95` → `107.45 121.88 122.92`。生データは `target/perf/PR63-before`。
  - 変更後: それにこのチケットだけを加えた release ビルド（SHA-256 `6880d48c55f9582fdfe34d65616017135045875aefe5a9734b2f8fc0e9c9bc9a`、`target/perf/PR63-compiler/tsuzuri`）。負荷平均は `88.51 84.00 76.46` → `88.22 94.90 84.79`。生データは `target/perf/PR63-after`（コミットの前に測ったので `dirty: true`）。
  - 変更後のソースツリー識別: `src` `1ae623bb5f76623968835c4aae6094582c0379f9` / `crates` `4288fcf4a56938be68192d16e2dc3148937e3162` / `std` `258cc3772ac4c4ce43232e83d5c64131c7b24c50` / `guide` `99f96874e6acde8d434b0a7ad795a3dddecb646e` / `Cargo.toml` `34233528ee5ec5a076e76ff4961444fa13f694ed` / `Cargo.lock` `cc9a51e3395a56916ccf890a39198987f21bf659`
- **`handoff` の命令数**:

| ビルド | 形式 | 1 バイトあたり（変更前 → 変更後） | 呼び出し 1 回あたり（変更前 → 変更後） |
| --- | --- | ---: | ---: |
| 既定 | `fp` | 27.03 → **24.02** | 303.1 → 367.6 |
| 既定 | `imp` | 23.03 → 23.01 | 37.7 → 38.0 |
| `--lto full` | `fp` | 27.03 → **22.01** | 300.3 → 364.1 |
| `--lto full` | `imp` | 23.01 → 23.02 | 38.8 → 37.1 |

  - `fp` は `imp` の 1.04 倍（既定）と 0.96 倍（`--lto full`）になった。
  - 呼び出し 1 回あたりの命令数は 21% 増えた。このうち約 40 命令は、`ret` をまとめたこと（D10）で増えた。値を返す関数をまたぐ複写は、[PR64](../PR64-in-place-owned-parameter-result-abi.md) が対象にする。
- **`benchmarks/algorithm` の命令数**（1 サンプルあたり）:

| スイート・実装 | ビルド | 変更前 | 変更後 | 差 | `free(NULL)`（変更前 → 変更後） |
| --- | --- | ---: | ---: | ---: | ---: |
| `deflate` `tsuzuri` | 既定 | 113.52 M | 113.47 M | −0.0% | 0 → 0 |
| `deflate` `tsuzuri` | `--lto full` | 116.86 M | 116.75 M | −0.1% | 0 → 0 |
| `deflate` `tsuzuri_fp` | 既定 | 152.92 M | 150.52 M | **−1.6%** | 9 → 9 |
| `deflate` `tsuzuri_fp` | `--lto full` | 153.32 M | 148.33 M | **−3.3%** | 9 → 9 |
| `regex` `tsuzuri` | 既定 | 31.48 M | 31.50 M | +0.1% | 0 → 0 |
| `regex` `tsuzuri` | `--lto full` | 31.67 M | 31.66 M | −0.0% | 0 → 0 |
| `regex` `tsuzuri_fp` | 既定 | 64.04 M | 58.24 M | **−9.1%** | 13 → 13 |
| `regex` `tsuzuri_fp` | `--lto full` | 60.62 M | 60.28 M | −0.6% | 13 → 0 |
| `dijkstra` `tsuzuri` | 既定 | 79.66 M | 79.62 M | −0.1% | 0 → 0 |
| `dijkstra` `tsuzuri` | `--lto full` | 74.97 M | 74.94 M | −0.0% | 0 → 0 |
| `dijkstra` `tsuzuri_fp` | 既定 | 128.26 M | 126.81 M | **−1.1%** | 0 → 0 |
| `dijkstra` `tsuzuri_fp` | `--lto full` | 127.36 M | 125.43 M | **−1.5%** | 0 → 0 |

  - S2 には当たらない。`benchmarks/apps` の 11 件の関数を 1 回呼ぶ命令数の差は −0.4%〜+1.6% で、同じ計測の揺れの大きさである（最も差が大きい `filter_pipeline` は、変更後の値が 1 回目の計測で 1.8% 小さく、2 回目で 1.6% 大きかった）。425 個の関数のうち出力 IR が変わったのは、`Map` と `Set` の 14 個だけである。
- **最適化後の IR の集約値**（出力 IR を単一モジュールで `clang -O3` にかけた。変更前 → 変更後）:

| 対象 | 32 B 超の集約値の `phi` | `insertvalue` |
| --- | ---: | ---: |
| `regex` `tsuzuri_fp` の `find_at` | 16 → 2 | 525 → 591 |
| `regex` `tsuzuri_fp` の全体 | 56 → 28 | 3,587 → 3,564 |
| `deflate` `tsuzuri_fp` の全体 | 36 → 28 | 859 → 782 |
| `dijkstra` `tsuzuri_fp` の全体 | 21 → 16 | 995 → 803 |

  - `find_at` の `phi` は、起票時の 39 個が PR62 で 16 個に減っていた。残る 2 個は、`DfaCache` を渡し直すループの仮引数で、どの周でも呼び出しの結果を受け取る。
  - `insertvalue` は半分にならなかった。残りの多くは、512 B 以下の集約値を値で渡す引数と、256 B 以下の集約値を値で返す戻り値を組み立てる命令である。ポインタで渡す ABI にする [PR64](../PR64-in-place-owned-parameter-result-abi.md) の対象になる。
- **`__text` とビルドの費用**（キャッシュなし、変更前後を交互に 9 回ずつ。命令数はコンパイラのプロセスだけ、CPU 時間は `clang` とリンカを含む。値は中央値の差）:

| プロジェクト | `-O0` の命令数 | `-O0` の CPU 時間 | `-O0` の `__text` | `-O3` の命令数 | `-O3` の CPU 時間 | `-O3` の `__text` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `deflate` `tsuzuri` | −0.1% | 0.0% | 151,184 → 151,184 | −0.2% | 0.0% | 71,828 → 71,828 |
| `deflate` `tsuzuri_fp` | −0.2% | +1.3% | 251,492 → 250,212 | −0.3% | +1.9% | 85,076 → 86,484 |
| `regex` `tsuzuri` | −0.2% | 0.0% | 214,564 → 214,628 | −0.1% | 0.0% | 96,788 → 96,852 |
| `regex` `tsuzuri_fp` | −0.6% | −2.0% | 479,588 → 466,852 | −0.3% | +0.2% | 160,148 → 160,660 |
| `dijkstra` `tsuzuri` | −0.1% | +1.9% | 144,400 → 144,400 | −0.4% | −0.4% | 67,156 → 67,156 |
| `dijkstra` `tsuzuri_fp` | −0.2% | −1.4% | 209,040 → 207,696 | −0.3% | +0.3% | 82,708 → 82,516 |

- **`off`・`audit`・`-g` の一致**: 変更前後のコンパイラの `--emit llvm` の出力を、`benchmarks/algorithm` の 6 件、`examples/`、`tests/fixtures/` の 207 プロジェクトで比べた。`off` と `audit` はそれぞれ 300 ビルドのうち 299 件、`static` の `-g`（`-O0` と `-O3`）は 274 ビルドのうち 273 件がバイト単位で一致する。残る 1 件は、D13 の不具合の回帰テストを持つ `tests/fixtures/slot_forwarding` である。
- **テスト結果**:
  - Rust: `cargo nextest run --locked --workspace` の 4,804 件のうち 4,803 件が通る。残る 1 件（`alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3`）は、負荷平均が 100 前後のときに 1 つのプログラムが 30 秒の制限を超えたもので、単独で実行すると 7 秒で通る。自己末尾再帰の深さ 100,000 のテスト（`tail_recursion::`）もこの中にある。
  - `tests/slot_forwarding.rs`（14 件）: IR の形のほか、解放の順序と確保の釣り合いを記録する `tests/fixtures/slot_forwarding` を、3 つのモードと native・wasm32 の `-O0`・`-O3` で実行する。
  - Node: `node tests/features.mjs` の全 112 スイート、`user_drop`・`computations`・`control`・`json`・`primitives`・`debugger`・`codegen_units`・`fast_backend`・`e2e`・`tzroutine`・`trap_boundary`・`trap_return`・`stack`・`simd`・`objc_*` の 8 件、Node.js 24 での `wasm64` と `features` の 4 スイート、`tsuzuri test --doc std` の `-O0`・`-O3`（各 1,888 件）が通る。`TSUZURI_ASAN=1` の `user_drop`・`computations`・`control` と、`features` の所有権に関係する 46 スイート（`ASAN_OPTIONS=detect_stack_use_after_return=1`）も通る。`tests/debug_info.mjs` は `llvm-link` がこの計測機にないので実行していない（`-g` の出力は変更前と一致する）。
  - ランダムなプログラム: `tests/progfuzz.mjs`（`owned` 100 本・`values` 60 本）と `tests/last_use_fuzz.mjs`（60 本）が通る。所有値の受け渡し・分岐・ループ・条件式の中のジャンプ・`try`・レコード更新を組み合わせた 468 個の関数を、3 つのモードの `-O0`・`-O3` で実行し、解放の順序と確保の釣り合いに差はなかった。PR62 のレビューの生成器が作る 2,079 個の関数でも、`off` と `static` の結果に差はない（半分は AddressSanitizer つき）。どちらの生成器もリポジトリに入れていない。
- **残した項目**:
  - 受け入れ条件の「`phi` が 0 個、`insertvalue` が半分以下」は満たさない。理由は上に書いた。
  - 受け入れ条件の「`__text` と `-O3` のビルド時間が before より減る」は、既定のビルドでは満たさない。`regex` `tsuzuri_fp` の `__text` は 0.3% 増え、ビルドの CPU 時間は変わらない。`__text` は、`--lto full` では 166,964 → 165,876（−0.7%）、`-O0` では 2.7% 減った。
  - `benchmarks/run-algorithm.mjs` と `benchmarks/run-apps.mjs` の時間の比較は、負荷の低い状態で行う Wave の締めくくりの計測（9 標本）に残す。
