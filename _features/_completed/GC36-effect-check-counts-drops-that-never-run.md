# GC36: 効果の検査が、実行されない `Drop` を数え、`Drop` を持つ値を借用して読むだけの関数と契約を拒否する

| 項目 | 内容 |
| --- | --- |
| ID | GC36 |
| 分類 | 不具合（効果の検査の誤り。`E1031` と `E1033` の誤った拒否） |
| 優先度 | P2（`Drop` を持つ型の欄を読む関数に、効果の属性も契約も付けられない。生成されるコードに誤りはない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 関連 | A20・A21・A31・B07 |
| 親 | [PW20](../../_perfs/_completed/PW20-wave20-p2-effects-prove-fmt-fix-and-developer-tools.md) |
| 状態 | done |
| 起票 | 2026-12-23（効果の検査の規則を、値を捨てる形ごとの小さいプログラムで調べて見つけ、起草の担当が再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2 の修正は、GC35 の修正と一緒に、ソースの複製に当てて試し、受け入れ条件の 3 つのテストが通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が約束する判定に合わせる。新しく拒否されるのは、値を読まないコールバックを `Anchor.read`・`Anchor.read_shared` に渡す関数だけで、実際に `Drop` を実行しうる） |
| 影響 | `Drop` を持つ型（それを持つ配列・`Vec`・`Arc`・レコードなどを含む）を使う関数の `@no_alloc`・`@no_copy`・`@no_trap`・`@terminates` と、`@requires`・`@ensures`。`tsuzuri check` の判定の誤りなので、最適化の水準とターゲットによらない |
| 主な影響ファイル | `src/effects.rs`（`Scan::scan_root`、`State::drop_functions`）, `tests/effects_attributes.rs`, `tests/effects_terminates.rs`, `tests/contracts.rs` |
| 再現 | 「現状」を参照 |

## 現状

### A. 借用した値を読むだけで、`Drop` を実行すると数える

- 再現プログラム（`Main.tz`）:

```text
record Guard { level: i64 }

instance Drop<Guard> {
    fn drop g = assert (g.level >= 0)
}

@no_trap
def level :: ref Guard -> i64 = \g -> g.level

def main :: unit -> i32 = \() ->
    let guard = Guard { level: 3 }
    do! IO.puts $"{level (ref guard)}"
    0
```

- 実際の結果: `tsuzuri check` が `Main.tz:8:39: error[E1031]: 'Main.level' is marked '@no_trap' but this call reaches 'Main.$instance.161.drop', which can trap (through 'Main.$instance.161.drop' -> 'assert')` で拒否します。

- 期待する結果と根拠: 受理され、`3` を表示するはずです。`docs/language/05-control-and-expressions.md` の「効果の表明（`@no_alloc`・`@no_copy`・`@no_trap`・`@terminates`）」は「値を捨てる関数は、その型の `Drop` の実装の効果を持ちます。」と書いています。`level` は何も捨てません。属性を外し、`drop` に `Debug.print` を入れて実行すると、`drop` は `level` の中では一度も実行されず、`main` の終わりに 1 回だけ実行されます（既定・`-O0`・`-O3`・`--backend fast` とも）。契約については、「契約（`@requires`・`@ensures`）」が、条件は「A19 の `pure` と同じ効果を禁じ」ると定めています。同じ式を本体に持つ `pure def level :: ref Guard -> i64 = \g -> g.level` は受理されるので、`@requires g.level >= 0` も受理されるはずです。

- 同じ原因のほかの形:

| 形（`Guard` は上と同じ） | 結果 |
| --- | --- |
| `ref [Guard]` の `gs.length`・`gs[0].level`・`for g in gs do …`、`ref Maybe<Guard>` の `match`、`(Arc.get a).level`、`Guard` を持つレコードの別の欄、`ref mut Guard` への `g.level = 1` | `E1031` |
| `@no_alloc`（`drop` が配列を作るとき）、`@terminates` | `E1031` |
| `@requires g.level >= 0`・`@ensures \r -> r == g.level`（`fn drop _g = ()` でも） | `E1033`（`a contract must be pure: it holds a value whose type has a user Drop`） |
| `pure def level` を呼ぶ `@requires level g >= 0` | `E1033`（`through 'Main.level'`） |
| `@terminates def discard :: own Guard -> i64 = \_g -> 0`、`@terminates` の関数が捨てる `own Channel<i64>` | `E1031`（`is recursive (through '….drop' -> '….drop')`。`drop` は再帰していない） |
| 引数を読まない `\_g -> 0`（`ref Guard`） | 受理する |

- 原因（行番号は HEAD `53d32133` のもの）: `src/effects.rs` の `Scan::scan_root` は、関数の本体のすべての式について、その型が持つ `Drop` を `user_drop` に渡します（2081〜2083 行）。`g.level` の中の `g` は `Guard` 型の式なので、借用した場所を読むだけでも、値を捨てると数えます。`Drop.drop` の本体が引数を読むと、自分自身への辺ができ、再帰とみなされます。契約の条件も同じ `scan_root` で調べます（`impurities`、4495 行）。

### B. 弱参照を捨てると、指す値の `Drop` を実行すると数える

- 再現プログラム: A の `level` と `main` を、次のものに替えます。

```text
@no_trap
def forget :: own Rc.Weak<Guard> -> i64 = \_handle -> 0

def main :: unit -> i32 = \() ->
    let guard = Rc.new (Guard { level: 3 })
    do! IO.puts $"{forget (Rc.downgrade (ref guard))}"
    0
```

- 実際の結果: `E1031` で拒否します（理由は A と同じ文）。`Arc.Weak<Guard>` と、弱参照を欄に持つレコードも同じです。

- 期待する結果と根拠: 受理され、`0` を表示するはずです。`docs/language/03-types-and-memory.md` の型の表は、`Rc.Weak<T>`・`Arc.Weak<T>` を「値の寿命を延ばさない弱参照」と定めています。弱参照を捨てても、指す値は破棄されません。属性を外し、`drop` に `Debug.print` を入れて実行すると、`drop` は `forget` の中では実行されず、`main` の終わりに 1 回だけ実行されます（既定・`-O0`・`-O3`・`--backend fast` とも。`Arc.Weak` も同じ）。

- 原因: `State::drop_functions`（`src/effects.rs` の 1439〜1464 行）は、`stored_all` で、型が持つ部分を弱参照の先まで調べます。借用の検査が使う `Type::drops_some`（`src/check.rs` の 998〜1013 行、A31）は、「a weak pointer destroys nothing of what it points at」として、弱参照の先を調べません。

- 見つけ方: 値を捨てる形と捨てない形を、属性と契約ごとに 60 個の小さいプログラムにして `tsuzuri check` の判定を比べました。実装の規則の誤りなので、付録のモデルはありません。

## 進め方

1. `scan_root` の 2081 行の条件に `!expression.is_place()`（`src/check.rs` の 4196 行）を足します。`Drop` を数えるのは、値を作る式（場所でない式）、所有の引数（2005〜2031 行）、要素を捨てる組み込み関数（2267〜2276 行、`select` の 2650〜2656 行）だけになります。
   - 組み込み関数の一覧（2267〜2276 行）に `Anchor.read`・`Anchor.read_shared` を足します。読み取りの間に所有者が値を手放すと、値は最後の読み取りの終わりに、読んでいる関数の中で drop されます（`docs/language/04-computation-and-concurrency.md` の「共有の `Anchor`」）。今は、コールバックが値を読む式（`\(g: ref Guard) -> g.level`）で数えているだけなので、足さないと新しい数え落としになります。`Anchor.update` は足さなくてもかまいません。コールバックが値を所有の引数で受け取るので、そこで数えてあります。
   - ほかに数え落としは増えません。`Drop` を持つ型は Copy ではなく、借用した場所から値として取り出すと `E1012` になります。場所からムーブできる所有の値は、引数か、値を作る式のどちらかから来ていて、そこで数えてあります。`for g in ch do`（チャネル）と `select` の `recv g` が受け取る値も、受け取る式で数えてあります。上書き（`deref g = next`）で捨てる古い値は、新しい値の型で数えます。
   - `Drop.drop` から自分自身への辺もなくなるので、`@terminates` の誤った「recursive」も消えます。
2. `drop_functions` の `stored_all` を `stored_all_closed` に替え、`Type::Shared(_, SharedKind::RcWeak | SharedKind::ArcWeak)` の先を調べないようにします（`drops_some` と同じ条件）。`Rc`・`Arc` は、今と同じく中を調べます。
3. 回帰テスト: `tests/effects_attributes.rs` の `unused_owned_parameters_run_their_destructors` の隣に、受け入れ条件の受理と拒否を `accepts`・`rejects` で書きます。`@terminates` の形は `tests/effects_terminates.rs`、契約の形は `tests/contracts.rs` に書きます。
4. 配列の融合（`FusionEffects`）と hover も同じ要約を読みます。要素の欄を読むだけのラムダ（`\g -> g.level`）が `user_drop` を持たなくなるので、`Guard` の配列を回すループの融合が増えることがあります。結果が変わらないことを `tests/fusion_law.rs` で確かめます。`examples/` と `benchmarks/` の 57 個のプログラムでは、`tsuzuri build <Main.tz> --emit llvm` の出力は修正の前後で同じでした。
5. `src/effects.rs` は GC78・GC84・GC85・GC86・GB90 も変えるので、1 つずつマージします。

## 受け入れ条件

- [x] A の `Main.tz` が受理され、`3` を表示する。A の表で拒否される形が、すべて受理される。
- [x] B の `forget` と、`own Arc.Weak<Guard>` の形が受理される。
- [x] `Guard` を捨てる次の `@no_trap` の関数は、今と同じく `E1031` になる: `own Guard`・`own Maybe<Guard>`・`own [Guard]`・`own Rc<Guard>` の引数を使わないか、読んでから捨てる関数、`let g = Guard { level: n }`、`deref g = Guard { level: n }`、`deref g = next`（`next` は `own Guard`）、`Vec.clear_mut v`・`ignore (Vec.pop_mut v)`（`v` は `ref mut Vec<Guard>`）、`ignore (Channel.try_recv ch)`、`Rc.upgrade` の結果を捨てる関数、これらを含むラムダを渡す `Array.fold`、`Anchor.read_shared (\(g: ref Guard) -> g.level) key` を呼ぶ `i64 -> i64` の関数。同じ呼び出しでコールバックが値を読まない形（`\(_g: ref Guard) -> 1`）も、新しく `E1031` になる。
- [x] `@no_alloc` と、配列を作る `drop` の組で、`own Guard` を捨てる関数が `E1031` になる。`@terminates` と、`while` を含む `drop` の組も同じ。
- [x] `cargo nextest run --locked --test suite_types effects_`、`cargo nextest run --locked --test suite_types contracts::`、`cargo nextest run --locked --test suite_stdlib fusion_law::` が通る。

## 対象外

- 作った値を返すだけの関数（`\n -> Guard { level: n }`）と、受け取った値を返すだけの関数（`own Guard -> Guard` の `\g -> g`）。値を捨てないが、今と同じく `E1031` のままにする。所有の値がムーブされたかを、この解析は調べない。
- 数え落としている `Drop`（GC35）。
- 診断が示す `Main.$instance.161.drop` という内部の名前（GD44）。

## 実装と検証（2026-12-26）

- 実装した内容:
  - `src/effects.rs` の `Scan::scan_root` で `user_drop` を呼ぶ条件に `!expression.is_place()` を追加し、借用した場所を読むだけの式を `Drop` に数えないようにした。
  - `Scan::node` の `K::Function(FunctionRef::Builtin(instance))` で、`VecClearMut`・`VecTruncateMut`・`VecSetUnchecked` に `AnchorRead`・`AnchorReadShared` を追加し、コールバックが値を読まない場合でも `Drop`（と `objc_release`）を数えるようにした。
  - `State::drop_functions` で `stored_all` を `stored_all_closed` に替え、`RcWeak`・`ArcWeak` の先をたどらないようにした。
  - `tests/effects_attributes.rs` に `drops_that_never_run_are_not_counted_and_anchor_reads_count_drops`、`tests/effects_terminates.rs` に `terminates_checks_real_drop_effects_without_false_recursion`、`tests/contracts.rs` に `contract_lines_accept_borrowed_reads_of_droppable_values` を追加した。
  - `tests/effects_terminates.rs` の `terminates_rejects_recursion_through_function_values`（GC84 で追加）から、GC36 の誤った自己再帰に依存していた素の `Arc<Channel<i64 -> i64>>` サブケースを外し、注記を残した（GC35 でチャネルの隠れた `Drop` と呼び出しを検証）。
- 実行したコマンドと結果:
  - `cargo fmt --all -- --check`: 成功。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_types effects_`: 初回は新テストのインデントと上記 `Arc<Channel<...>>` サブケース以外 100/102 通過。修正後、`drops_that_never_run_are_not_counted_and_anchor_reads_count_drops`（`Result<i64, Anchor.Error>` 修正後）と `terminates_rejects_recursion_through_function_values` が 1 passed ずつ、`contracts::` 37 件も全通過（計 `effects_` 102 passed、`contracts::` 37 passed）。
  - `node scripts/slot.mjs -- cargo nextest run --locked --profile ci --color never --show-progress=none --status-level=fail --final-status-level=fail --failure-output=immediate-final --test suite_stdlib fusion_law::`: 21 passed。
  - `node scripts/slot.mjs -- cargo clippy --locked --workspace --all-targets -- -D warnings`: 成功。
- チケットから外れた判断: 上記のとおり、GC84 のテストに追加した `Arc<Channel<i64 -> i64>>`（`Drop` に `while` なし）は `Channel.Drop` の誤った自己再帰に依存しており、GC36 の修正で受理に変わるため外した（GC35 で正しい形を検証）。
- 更新した文書: なし（仕様どおりの修正）。
- 変更したファイル: `src/effects.rs`, `tests/effects_attributes.rs`, `tests/effects_terminates.rs`, `tests/contracts.rs`, `_features/_completed/GC36-effect-check-counts-drops-that-never-run.md`。
