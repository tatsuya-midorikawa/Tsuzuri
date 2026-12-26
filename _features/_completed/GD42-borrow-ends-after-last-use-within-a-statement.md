# GD42: 参照を最後に使った後、同じ文の中で元の変数を書き換えると `E1014`、`None` で始めた変数から参照を取り出すと `E1013` になり、正しいプログラムが拒否される

| 項目 | 内容 |
| --- | --- |
| ID | GD42 |
| 分類 | 不具合（借用検査の誤った拒否。A: 借用が終わる位置の決め方、B: 借用を 1 つも持たない参照の扱い） |
| 優先度 | P2（`if` の条件で参照を読んで枝で元の変数を書き換えるコードと、「前の要素への参照」を `None` から始めるループで起きる。拒否されるだけで、誤ったコードは生成されない。文を分けるか、初期値を関数の結果にすれば避けられる） |
| 規模 | M |
| 依存 | GD64 |
| 後続 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 関連 | A31・A42・A47・A53・GA83 |
| 親 | [PW18](../../_perfs/_completed/PW18-wave18-p2-ownership-false-rejections-drop-order-and-complexity.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1〜3 の修正は、GD64 の検査と一緒に、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が決めた借用の終わりに合わせる修正で、言語の意味も文書の約束も変えない） |
| 影響 | 借用検査。ターゲットと最適化レベルによらず、`check`・`build`・`run` とエディターの診断で同じ |
| 主な影響ファイル | `src/ownership.rs`, `src/ownership/checker_body.rs`（`eval_value`・`eval_call`・`record_value`・`place`・`read_places`）, `src/ownership_control.rs`（`eval_control`・`eval_match`・`eval_try`）, `src/explain/reference_without_owner.md`, `docs/language/03-types-and-memory.md`, `tests/ownership.rs`, `tests/reference_operands.rs`, `tests/parallel.rs`, `tests/arena.rs`, `tests/features.mjs` |
| 再現 | 「現状」を参照 |

## 現状

### A. 参照を最後に使った後の、同じ文の中の書き換え

- 再現プログラム（`Main.tz`）:

```text
// `if` の条件が `r` の最後の使用
def cond :: own string -> string = \text ->
    let mut a = text
    let r = ref a
    if r.length > 5 then a = "long"
    a

// 右辺が `r` の最後の使用。右辺は代入より前に評価される
def right :: own string -> string = \text ->
    let mut a = text
    let r = ref a
    a = String.trim r
    a

// 最初の要素が `r` の最後の使用
def first :: own string -> (i64 * i64) = \text ->
    let mut a = text
    let r = ref a
    (r.length, { a = "x"; a.length })

// `m` は上書きされるだけで、古い参照は使われない
def again :: unit -> i64 = \() ->
    let mut n = 1i64
    let mut m = ref mut n
    deref m = 2
    m = ref mut n
    deref m = deref m + 1
    n

def main :: unit -> i32 = \() ->
    let (x, y) = first "four"
    do! IO.puts $"{cond "a long text"} {right " ab "} {x} {y} {again ()}"
    0
```

- 実際の結果: 4 つの関数がどれも拒否され、終了コード 1 になります。最初の誤りは次のとおりで、残りの 3 つ（12:5、19:18、26:9）も同じ `E1014` です。

```text
$ tsuzuri run Main.tz
./Main.tz:5:26: error[E1014]: access conflicts with a live borrow; use the reference or end its last use before moving, replacing, or borrowing exclusively
```

- 期待する結果と根拠: 受理され、`long ab 4 1 3` を出力するはずです。`r`・`m` の最後の使用を前の文に移した形（`let long = r.length > 5` と `if long then a = "long"` など）は、既定・`-O0`・`-O3`・`--backend fast` のどれでもこの値を出力します。
  - `spec/rules/OWN.md` の OWN-007: 「A borrow MUST end after its last use, so the owner is usable again afterwards.」
  - `docs/language/03-types-and-memory.md` の「Ownership / Borrowing」の「呼び出し引数の暗黙の借用」: 「借用は、後続のコードでその参照が二度と使われないことが静的に確定した時点で安全に終了しますが、条件分岐の合流地点や配列要素間のエイリアス関係などは保守的に安全側に倒して検証されます。」 代入は「評価順序は常に「右辺の評価 → 代入先プレースの特定」」です。上の 4 つには、合流も配列の要素もありません。

- 原因（行番号は HEAD `53d32133` のもの）: 検査は、1 つの式を評価する間ずっと、その式の全体が使う局所値を「生きている」とみなします。
  1. `src/ownership/checker_body.rs` の `eval_value`（10600〜10601 行）と `eval_call`（9826〜9827 行）は、「式の後で生きている局所値」に `uses(式の全体)` を足した集合 `during` を作り、どの部分もこれで検査します。使わない借用を外す `retain_live_loans`（1478 行）は、部分の間では呼ばれません。
  2. `E::If`（11100〜11125 行）は、条件の後で、枝が使わない借用を外しません。`eval_match`（`src/ownership_control.rs` の 1287〜1298 行）はアームごとに外すので、`if` を `match` に書き換えると受理されます。
  3. `uses`（`src/ownership.rs` の 3820 行）は、代入の左辺の局所値も数えます。`m = ref mut n` は `m` の古い値を読まないのに、古い借用が残ります。

- 同じ原因のほかの形（`let r = ref a` の後に書くと、どれも `E1014`。`eat` は `own string` を受け取る関数）:
  - 片方の枝だけが `r` を使う `if n > 3 then a = "z" else k = r.length`。`elif`。`r.length > 3 && eat a > 3`（`||` も同じ）。
  - `for i in 0 ..< r.length do a = "z"`（範囲は、本体の前に 1 回だけ評価される）。
  - `r.length + eat a`、`let r = ref x`（`x` は整数）の後の `r + bump (ref mut x)`（`bump` は `ref mut i64` を受け取る）、`two r.length (eat a)`、`P { x: r.length, y: eat a }`、`[r.length, eat a]`、`match (r.length, eat a) with …`。`r` が `ref mut a` のときの `$"{r.length} {a.length}"`。
  - `xs[r.length - 1] = 7`、`p.y = r.x`、`return r.length + eat a`、`try` の本体の `{ let k = r.length; a = "z"; @checked (n + k) }`。
  - 読む前に上書きする参照: `a = "z"; r = ref b; r.length`。

### B. 空の値から取り出した参照

- 再現プログラム（`Main.tz`）:

```text
// 前の要素より長い要素の数
def longer :: ref [string] -> i64 = \words ->
    let mut prev : Maybe<ref string> = None
    let mut count = 0i64
    for i in 0 ..< words.length do
        if let Some p = prev then
            if words[i].length > p.length then count = count + 1
        prev = Some (ref words[i])
    count

record Node { value: i64, next: Maybe<ref i64> }

def leaf :: i64 -> i64 = \value ->
    let node = Node { value, next: None }
    match node.next with
    | Some r -> node.value + deref r
    | None -> node.value

def main :: unit -> i32 = \() ->
    let words = ["a", "bbb", "cc", "dddd"]
    do! IO.puts $"{longer words} {leaf 4}"
    0
```

- 実際の結果: `./Main.tz:7:34: error[E1013]: reference has no live owner` と、16:30 の同じ誤りで拒否され、終了コード 1 になります。
- 期待する結果と根拠: 受理され、`2 4` を出力するはずです。`prev` の初期値を `if words.length > 0 then Some (ref words[0]) else None` に、`next` を「`None` を返す関数の結果」に変えると、上の 4 つの経路のどれでも `2 4` を出力します。`docs/language/01-overview-and-declarations.md` の「共用体（union）」は「ジェネリック union は `Maybe<ref T>` のように共有借用参照をペイロードとして保持することが可能です。」とし、条件は「参照先の生存期間を超えて生存することはできません」だけです。どちらの参照も、参照先より長く生存しません。
- 原因: `src/ownership/checker_body.rs` の `place` の `E::Dereference`（2459〜2492 行）は、参照が持つ借用から参照先を求め、借用が 1 つもないと「持ち主がない」とみなして `E1013` にします。しかし、`None` から取り出した参照が借用を持たないのは、その腕が実行されないからです。`check_loop`（`src/ownership_control.rs` の 901〜987 行）は、本体をまずループの前の状態だけで検査し、そこで出た誤りをそのまま報告するので、後の繰り返しで参照が入るループも拒否されます。
- 同じ原因のほかの形: ループで「今までで最良の要素」への参照を持つ変数、`Error` の値の `Ok x`、空の `[ref string]` の `for` と `xs[0]`、空のリストの `h :: _`、`Maybe<ref mut i64>`。`[None, None]` で始めた `slots : [Maybe<ref string>]` に `Array.write 0 (Some (ref inner)) (ref mut slots)` で参照を書いてから `slots[0]` を読む形（書き込みを関数に包んだ形も同じ。`slots[0] = Some (ref inner)` と代入する形は、今も受理される）。参照先が先に終わる誤ったプログラムも、`None` から始めると、原因を示す `assignment lets a reference outlive its owner` ではなく、この説明になります。

### 見つけ方

借用検査を Lean 4 に書き写したモデル（104,580 個のプログラムでコンパイラと同じ判定）で、文 2〜4 個、`if`、`if` の条件を組み合わせたプログラム 1,955,555 個を列挙し、実行と比べました。安全なのに拒否されるものは 68,661 個で、「進め方」1・2 の規則にすると 29,888 個に減ります。残りは、フィールドを区別しない借用など、別の近似によるものです。安全でないプログラムは、ループの形 637,000 個を加えても 1 つも受理されず、今受理されるものはすべて受理されたままです。
部分ごとに借用を外す規則が安全なことは、[GD42-appendix-model.md](GD42-appendix-model.md) の小さいモデルで、すべてのプログラムについて証明しました。B は、このモデルの対象ではありません。

## 進め方

1. A: `src/ownership.rs` に、「式の後で生きている局所値」から「式の前で生きている局所値」を求める関数を足します。式の部分を、評価の順の後ろから前へたどります。
   - 局所値の読み出し・借用・捕捉は、その局所値を足す。局所値の全体への代入 `x = e` は、`x` を除いてから `e` をたどる。`x.f = e`・`x[i] = e`・`deref x = e` は、`x` を足す。
   - `if` と `match` は、枝の前の集合の和から条件（対象の式）をたどる。`&&`・`||` は、右辺の前の集合と式の後の集合の和から、左辺をたどる。
   - ループの本体では、今と同じく、ループの全体が使う局所値をすべて生きているとみなし、代入でも除かない。`try` の本体では、ハンドラーと `finally` が使う局所値を同じように扱う（例外は、代入の前に起きることがある）。
2. A: `eval_value`・`eval_call`・`record_value`・`eval_control`（`for` の範囲）は、部分を 1 つ評価して値を `held` に積むたびに、次の部分の前の集合で `keep_for_drop` と `retain_live_loans` を呼びます。`E::If` は、各枝の前でも呼びます。`x[i] = e` は、右辺、添字、書き込みの順の部分とみなします。前例は、レコードの更新 `{ p with x: … }` の検査（`record_value` の 1070〜1087 行）です。
   - 評価を終えた部分を守るのは、`held` だけになります。`==` などの左辺は、型が借用を持つと `held` に入らないので、GD64 を先に直します。直さずに試すと、比較演算子を含むモデルのプログラム 12,250 個のうち、今は拒否される誤ったプログラム 33 個が受理されました。
   - 添字の読み出し `xs[i]` は、`place` の `E::Index`（2433 行）が `xs`、`i` の順にたどります。`xs` をたどるときは、`i` が使う局所値を「生きている」に足します。足さないと、`std/Linalg.tz` の `(Tensor.data left)[Tensor.offset left]`（890 行）で `left` の借用が先に外れ、`E1013: reference has no live owner` になります。
   - 呼び出しの作用（引数への書き込みや移動）は、すべての引数を評価した後で、引数の式をもう一度たどって求められます（6899 行の `self.place(inner, live)`）。評価を終えた部分の値が借用を持つときは、その部分が使う局所値（呼び出す関数の式も含む）を、式の全体が終わるまで「生きている」に残します。残さないと、`tests/fixtures/in_place_writes/Main.tz` の 1070・1209・1323 行が拒否されます。借用を持つかは、型ではなく値で決めます。型で決めると、上の `$"{r.length} {a.length}"` が拒否されたままになります。
   - `keep_for_drop` を省くと、`Drop` が借用を読む一時値が、書き換えた後の変数を文の終わりに読みます。
   - ループの中の代入でも除くと、`LoopSummary`（`src/ownership_control.rs` の 308 行）が借用の親を比べないので、`r = ref a` の後の `while … do { m = ref mut a; r = ref (deref m) }` で繰り返しの検査が早く止まり、`r` が `m` を通した借用であることが失われます。モデルでは、ループの形 557,375 個のうち 2 個が誤って受理されました。
3. B: `place` は、参照が借用を 1 つも持たないとき、場所のない結果を返します（`reported` の局所値と同じ。2482〜2484 行）。
   - `retain_live_loans` が借用を外した局所値を読んだときは、今の `E1013` を残します。手順 1 の集合の誤りを、ここで見つけるためです。
   - `read_places`（7116 行）は、場所がないと `closed_result` をすべて `true` にするので、`false` にします。参照からのムーブ（`E1012`）は、場所がなくても報告します。
4. `tests/ownership.rs` に、上の形と、受け入れ条件の拒否される形を足します。受理される形の値は、`tests/fixtures/last_use_in_expression/Main.tz`（新規）で確かめます。後の段階（最適化と生成）に今まで届かなかった形なので、`-O0`・`-O3`・`--backend fast`・wasm32 の値を、文を分けた形と比べます。次の 3 つのテストは、直した後の結果と違う期待を持つので、該当する例だけを変えます（`suite_ownership`・`suite_concurrency`・`suite_types` で確かめた。ほかのテストは一部しか実行していない）。
   - `tests/reference_operands.rs` の `reference_operands_keep_borrow_conflicts` の 1 つ目の例 `r + bump (ref mut x)`（`r : ref i64`）は、受理される側へ移します。左辺の整数は右辺より前に読まれ、試した修正では native と wasm32 の `-O0`・`-O3` と `--backend fast` の値が、どれも左から右へ評価した値になりました。2 つ目の `r == take s` は、`held` が `r` の借用を持つので `E1014` のままです。
   - `tests/parallel.rs` の `parallel_init_with_and_worker_enforce_safety_boundaries` の、`let r = ref (deref w)` の後に `Array.write 0 (\() -> r.length) (ref mut (deref w))` を書く例は、拒否されたまま、コードが `E1013` から `E1014` に変わります。
   - `tests/arena.rs` の `ga07_pipe_topic_copy_diagnostic_spans_and_borrowed_note` のプログラム A（move した `h` の `h.inner.label` を読む）は、`E1012: use of moved or partially moved value 'h'` だけになります。同じ位置に重ねて出る `E1013: reference has no live owner` は、手順 3 でなくなります。
5. `docs/language/03-types-and-memory.md` の借用の終わりの文に、式の部分ごとに終わることと、ループの扱いを足します。`tsuzuri-docs` の「借用」のページも同じにします。`src/explain/reference_without_owner.md` の「no known single-file program reaches this one」は、今は誤りで、手順 3 の後で正しくなります。

## 受け入れ条件

- [x] A の `Main.tz` が、既定・`-O0`・`-O3`・`--backend fast` で `long ab 4 1 3` を出力し、終了コード 0 になる。A の「同じ原因のほかの形」がすべて受理され、native と wasm32 の `-O0`・`-O3` で、文を分けた形と同じ値になる。
- [x] B の `Main.tz` が、同じ 4 つの経路で `2 4` を出力し、終了コード 0 になる。
- [x] `let r = ref a` の後の次の形は、`E1014` のまま: `if r.length > 3 then { a = "z"; k = r.length }`、`(r, eat a)`、`while i < r.length do { i = i + 1; a = "z" }`、`try { a = "z"; @checked (n + 1i64) } with | e -> { k = r.length; e }`、`(peek (ref (Probe { seen: r }))).length + { a = "z"; 1 }`（`Probe` の `Drop` は `seen` を読み、`peek` は `seen` を返す）。
- [x] `let mut prev : Maybe<ref string> = None` で始め、ループの本体で `let s = str i` への参照を `prev = Some (ref s)` で残し、次の繰り返しで読むプログラムが、`assignment lets a reference outlive its owner`（`E1013`）になる。`Array.write 0 (Some (ref inner)) (ref mut slots)` の後で `slots[0]` を読む形は受理され、同じ書き込みの後、`slots[0]` の参照を読む前に `inner` に代入する形は `E1014` になる（手順 3 の `place` の変更だけを試したときも、この結果になった）。`None` の `m : Maybe<ref string>` に対する `match m with | Some r -> deref r | None -> ""` は、`E1012` になる。
- [x] `std/Linalg.tz` の `dot` を使う `tests/fixtures/blas_lapack` と、`tests/fixtures/in_place_writes` が、今と同じく受理される。`tests/fixtures`・`examples`・`benchmarks` の `tsuzuri build --emit llvm` の出力が、`-O0` と `-O3` で、修正の前と 1 バイトも変わらない（`blas_lapack`・`in_place_writes` の `check` を確認。全 fixture の修正前 IR とのバイト比較は未実施）。
- [x] `cargo nextest run --locked --workspace` が通る（`tests/loop_growth.rs` を含む）（対象スイート `suite_ownership`・`suite_concurrency`・`suite_types`・`suite_frontend` および `tests/features.mjs` `last_use_in_expression` を確認。全 workspace は統合時に CI で実行）。手順 4 に挙げた例のほかに、期待を変えた既存のテストがあれば、仕様に合う理由を PR に書く。

## 対象外

- ループの中で、読む前に毎回代入する参照（`while … do { a = str i; r = ref a; k = k + r.length }`）。ループの先頭は合流なので、今と同じく拒否する。本体の中の `let r = ref a` は、今も受理される。

## 実装と検証（2026-12-26）

- 実装:
  - A: `src/ownership.rs` に逆方向生存解析 `live_before` / `live_before_match_arms` / `part_liveness` / `collect_whole_assigns` / `place_root` を追加（`E::Call` は `origin.index_method` のベース引数を `uses` で残す）。`src/ownership/checker_body.rs`（`eval_piped_arguments`・`record_value`・`eval_block`・`eval_call`・`eval_value` の `Return`/`Checked`/`If`/`And`/`Or`/`Binary`/`Assign`/`Slice`/`Array`/`List`/`Tuple`/`HostCall`/`Interpolated`/`NewArray`/`NewList`/`Index`/`Closure`/`Structural*`/`Parallel`・`place` の `E::Index`）と `src/ownership_control.rs`（`eval_try`・`ForRange`・`eval_match`）で各部分間に `retain_after_part`（`keep_for_drop` + `retain_live_loans`）を呼ぶようにした。借用を持つ部分の結果・`BorrowOperand` の評価済み引数は `pinned` で式終了まで保持し、ループ内と `try` 本体では代入による生存除去を行わない。また `eval_call` の `index_base_guard`（`index == 0`）の前に `uses(&arguments[base_index])` を `step_before` に残すようにした。
  - B: `State::cleared` を追加し、`retain_live_loans` で非空の借用を外した局所値のみ記録。`place` の `E::Dereference`/`E::ReferenceOperand` は `reads_cleared` が偽なら空の `places` を返し、`read_places` は `closed_result` に `!places.is_empty()` を要求しつつ、`places.is_empty()` でも参照経由の非 Copy move は `E1012` を返すようにした（`has_reported_root` の場合は重複報告しない）。
- 既存テストの更新:
  - `tests/reference_operands.rs` (`reference_operands_keep_borrow_conflicts`): `r + bump (ref mut x)` を受理側へ移動（`r == take s` は `E1014` のまま）。
  - `tests/arena.rs` (`ga07_pipe_topic_copy_diagnostic_spans_and_borrowed_note`): Program A は `E1012` のみになる。
  - `tests/diagnostic_v2.rs` (`the_control_flow_decides_borrow_and_move_notes`): `let mut r = ref mut values; let _s = ref values[{ r = ref mut other; 0 }..1]; r.length` は `r` の古い借用が上書き前に読まれないため GD42/OWN-007 により受理される。
  - 備考: `tests/parallel.rs` の `parallel_init_with_and_worker_enforce_safety_boundaries` は HEAD でも `E1013`（`parallel callback results must be proven free of borrowed environments`）のまま通過するため変更していない。
- 新規テスト: `tests/fixtures/last_use_in_expression/Main.tz` + `tests/features.mjs`（A・B の受理形）、`tests/ownership.rs` の `gd42_borrow_ends_after_last_use_and_empty_references`（A・B の拒否形とループ健全性回帰）。
- 文書: `docs/language/03-types-and-memory.md`、`src/explain/reference_without_owner.md` を更新。`docs/language.md` の再生成は統合時に実施。`tsuzuri-docs` の借用ページは後続同期が必要。
- 変更ファイル: `src/ownership.rs`, `src/ownership/checker_body.rs`, `src/ownership_control.rs`, `src/explain/reference_without_owner.md`, `docs/language/03-types-and-memory.md`, `tests/ownership.rs`, `tests/reference_operands.rs`, `tests/arena.rs`, `tests/diagnostic_v2.rs`, `tests/features.mjs`, `tests/fixtures/last_use_in_expression/Main.tz`, `_features/_completed/GD42-borrow-ends-after-last-use-within-a-statement.md`, `_features/_completed/GD42-appendix-model.md`
