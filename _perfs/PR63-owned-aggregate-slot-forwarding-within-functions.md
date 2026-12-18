# PR63: 関数の中で所有集約値を集約 SSA 値にせず、格納場所を引き継ぐ（分解パターン、`match`・`if` の合流、自己末尾再帰の引数）

| 項目 | 内容 |
| --- | --- |
| ID | PR63 |
| 分類 | 実行速度・サイズ（汎用のコード生成の変更。Wave 6 の子チケット） |
| 優先度 | P1（関数の中で、所有レコードとタプルの全体の複写をなくす。[PR64](PR64-in-place-owned-parameter-result-abi.md) の呼び出し先が、引数の格納場所をそのまま結果に使う前提になる） |
| 規模 | L |
| 依存 | [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](_completed/PX07-owned-handoff-and-drop-measurement.md)), ([PR62](_completed/PR62-static-drop-plan-for-moved-values.md)) |
| 後続 | [PR64](PR64-in-place-owned-parameter-result-abi.md), [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PR57](_completed/PR57-large-owned-value-internal-abi-and-sret-reuse.md)（`sret`、最終使用の `{ s with ... }` のその場更新）, [PR17](_completed/PR17-internal-fastcc-and-small-aggregate-ssa.md)（小さい集約値の SSA 化。32 B 以下は変えない）, [PR35](_completed/PR35-self-tail-recursion-unchanged-shared-borrow.md), [PM09](_completed/PM09-stack-and-tail-calls.md), [PR56](_completed/PR56-match-ref-readonly-copy-payload-views.md) |
| 親 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | todo |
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
- 「元のローカルがこの後どこからも読まれない」ことは、[PR62](_completed/PR62-static-drop-plan-for-moved-values.md) の `DropPlan::dead_after` で判定します。
- **最初に読む**: `src/llvm_control.rs:1370-1410`・`1586-1588`・`1733-1808`、`src/llvm/emitter_expr.rs:219-243`・`365-384`・`1198-1245`・`1918-2070`・`3257-3260`・`3319-3342`、`src/llvm_frame.rs:418-482`・`1278-1303`。

## 目的

1. 関数の中で、所有集約値のムーブを「全体の読み出し＋全体の書き込み」ではなく、格納場所の引き継ぎ（複写なし）にする。
2. 自己末尾再帰のループで、所有集約値の状態を 1 つの格納場所に置き、変わったフィールドだけを書く。
3. 最適化後の IR に、32 B を超える集約値の `phi` と `insertvalue` の連鎖を残さない。

## 着手条件と停止条件

### 着手条件

- [PR62](_completed/PR62-static-drop-plan-for-moved-values.md) が `done` で、`DropPlan::dead_after` と静的ローカルの判定が使えること。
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

計測（条件は [PX07](_completed/PX07-owned-handoff-and-drop-measurement.md) の「現状と計測」）:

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

- 関数の本体について、「結果（または結果のタプルの第 k 要素）の格納場所が、第 j 仮引数の格納場所と同じ」かを答える関数。[PR64](PR64-in-place-owned-parameter-result-abi.md) の呼び出し先が、書き戻しを省く判定に使う。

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

- [docs/architecture/04-ownership-and-lowering.md](../docs/architecture/04-ownership-and-lowering.md) の「レコード更新」「タプル一括代入」「メモリ領域（スタックとヒープ）」と、[docs/architecture/05-llvm-wasm-and-abi.md](../docs/architecture/05-llvm-wasm-and-abi.md) の「局所変数の配置先（PB16）」「末尾再帰」に、格納場所の引き継ぎと、自己末尾再帰の仮引数の置き方を書く。
- 利用者から見える振る舞いは変わらないので、`docs/language.md` と `Tsuzuri-Reference` の更新は要らない。

## 受け入れ条件

- [ ] `handoff` の `fp` の 1 バイトあたりの命令数が、`imp` の 1.05 倍以下になる（起票時は 27.02 と 23.03）。
- [ ] 最適化後の `find_at`（`regex` の `tsuzuri_fp`）で、32 B を超える集約値の `phi` が 0 個になり、`insertvalue` が起票時の 651 個の半分以下になる。
- [ ] `regex` `tsuzuri_fp` の `__text` と `-O3` のビルド時間が before より減る（値を記録する）。
- [ ] 自己末尾再帰の深さ 100,000 のテストが、Native と WebAssembly の `-O0`・`-O3` で通る。
- [ ] 解放の回数を数えるテスト、`live == 0` のスイート、デバッガのスイートが通る。
- [ ] `benchmarks/algorithm` の命令型 `tsuzuri`、`handoff` の `imp`、`benchmarks/run-apps.mjs` が遅くならない（S2）。

## 落とし穴

- 束縛が GEP の別名のまま残ると、スコープの解放の一覧（`(格納場所の名前, 型)`）に、親の格納場所とフィールドの両方が載り、二重に解放します。引き継いだら、親の格納場所の該当フィールドを解放の対象から外します。
- 自己末尾再帰で、引数の評価が仮引数の格納場所を読む場合があります（`loop (f p) p`）。全引数を一時の値に評価してから書きます。書かない最適化（変わらない引数）は、その引数がほかの引数の評価より後に読まれないことに頼りません。
- `match` の腕が発散する場合（`return`・トラップ）、結果の格納場所へは書きません。合流の後に読む側は、発散しない腕だけを前提にします。
- 共用体の値を結果の格納場所へ書くときは、パディングを保つ書き込み（`store_preserving_padding`）を使います。タグをパディングに置くレイアウト（PM28）があるためです。
- WebAssembly では、アドレス 0 の `alloca` があります。フレームの判定（`src/llvm_frame.rs:1447-1475`）は、ムーブ済みのゼロと区別するためにポインタと長さの両方を見ます。フレームの格納場所は引き継ぎの対象にしません。

## 対象外

- 関数をまたぐ受け渡し（[PR64](PR64-in-place-owned-parameter-result-abi.md)）。
- レコードを分解して、同じ型のレコードを組み立て直すときの、フィールド単位の格納場所の共有。[PR64](PR64-in-place-owned-parameter-result-abi.md) の Phase 2 で扱う。
- 32 B 以下の集約値の出力の変更。
- 型付き AST と LLVM IR の間に、汎用の中間表現を足すこと。

## 決定事項

- **D1**（委任で決定）: 対象は、32 B を超え、解放が要る所有集約値にする。32 B は PR17・PR20 の閾値（`PROMOTED_BYVAL_THRESHOLD`、`src/llvm_facts.rs:8`）と同じ値である。S2 に当たるときは、64 B との比較を計測して決め直す。
- **D2**（委任で決定）: 引き継ぎの対象は、[PR62](_completed/PR62-static-drop-plan-for-moved-values.md) の静的ローカルだけにする。動的ローカルは今の出力のままにする。
- **D3**（委任で決定）: `PROMOTED_OWNED_THRESHOLD = 512`・`SRET_THRESHOLD = 256`（`src/llvm_facts.rs:14`・`21`）は、このチケットでは変えない。この 2 つは、中くらいのレコードを LLVM がレジスタへ載せる前提で決めた値で、[PR64](PR64-in-place-owned-parameter-result-abi.md) が見直す。
- **D4**（委任で決定）: Phase 1 → 2 → 3 の順に、それぞれ計測して進める。Phase 3 が S3 に当たるときは、Phase 1・2 だけで閉じて、Phase 3 を別のチケットにする。
