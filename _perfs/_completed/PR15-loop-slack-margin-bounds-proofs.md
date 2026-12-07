# PR15: 可変ステップループに対する残りマージン関係証明（`pos + K <= xs.length`）による一括境界検査除去

| 項目 | 内容 |
| --- | --- |
| ID | PR15 |
| 分類 | 実行速度（フロントエンド境界検査除去・可変長ストリーム走査ループ） |
| 優先度 | P1（圧縮・伸長・字句解析・バイナリプロトコルの高速内側ループから残存境界検査を一括消去する） |
| 規模 | M |
| 依存 | [F12](../../_features/_completed/F12-bounds-check-elimination.md), [PR02](PR02-integer-ranges.md), ([PR09](PR09-collection-length-nonnegative-facts.md)), ([PR10](PR10-bounds-check-assert-mask-and-field-length.md)) |
| 後続 | [PR24](../PR24-dynamic-bitmask-else-branch-and-string-vec-bounds.md) |
| 関連 | [D18](../../_features/_completed/D18-unaligned-byte-word-load-store.md), [F19](../../_features/_completed/F19-simd-bitmask-reduction-and-bounds.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の高速ループ逆アセンブルと `src/ranges.rs` の条件認識調査から起票） |
| 承認 | 不要（範囲外トラップの有無・位置・評価順序を一切変えない健全な線形マージン証明の追加） |
| 改善する劣位 | `src/ranges.rs` の `last_index_root` が `xs.length` と `xs.length - 1` しか認識せず、`while pos <= xs.length - 16` のような可変ステップ高速ループ内で `xs[pos + d]`・`Bytes.load_u64_le (pos + 8)`・`Simd.load xs pos` ごとに個別の境界検査が残る |
| 主な影響ファイル | `src/ranges.rs`, `src/ranges_intervals.rs`, `src/llvm/emitter_expr.rs`, `src/llvm/emitter_builtins.rs`, `src/llvm_simd.rs`, `tests/bounds_checks.rs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/bounds_shapes`、可変ステップ LZ77／Huffman／UTF-8／RESP ストリームループの生成命令数と実行時間（native `-O3`・`-O0`・WASM `-O3`） |

## 目的

`while` / `if` / `assert` の条件式で **`0 <= pos` かつ `pos + K <= xs.length`（または `pos <= xs.length - K`、`pos < xs.length - (K - 1)`）** が成り立つスコープにおいて、`pos` が変更されるまでの定数オフセット・定数幅アクセス（`xs[pos + d]`、`Bytes.load_u{16,32,64}`、`Bytes.store_u*`、`Simd.load` / `Simd.store`）の境界検査を `d >= 0 && d + width <= K` のもとで静的に一括消去する。

## 現状

（起票時の記述は PR10・F19 より前のコードに基づいていたため、実装時に現在のコードに合わせて訂正した。）

- 起票時の `src/ranges.rs`（386 行）は F12 の規則だけを持っていた。PR10 が `src/ranges_flow.rs`（本体を評価順に 1 回歩き、証明した添字式をアドレスで `RangeFacts::proven` に記録する歩行）を、F19 が窓 `Window { base, array, slack, live }`（`0 <= base` かつ `base + slack <= len(array)`）と `window_term`（`b <= len - k`・`b < len - k`・`len - b >= k`・`b < len` とその鏡像、区間が折り返さないことを示すときだけ `b + k <= len`）を足した。チケットの条件形は `window_term` がすでに認識する。`last_index_root` の定数 `1` は F12 の `for` の規則（R1・R2）のためのもので、この形の経路ではない。
- しかし窓は `Simd.load`・`Simd.store` だけが使い、`xs[pos + d]`・`Bytes.load_u{16,32,64}_*`／`store_*`・スライス `ref xs[a ..< b]` は窓を問わない。
- 窓の基底は、不変のローカル（`fixed`）か、F19 のカウンター（`0` 以上のリテラルで始まり `b = b + c`（リテラル）だけで変わる `let mut`）だけで、`pos = pos + match_len` のようなデータ依存の歩幅の `let mut` は対象外。R5 の守り（`guarded`）も PR10 の区間・マスクの証明も、値の変わらないローカルだけを扱う。
- 歩行は `if` の then 枝と else 枝を順に歩くので、then 枝の代入が else 枝の窓も終わらせる（F19 のカウンターでは、else 枝の `b = b + c` が窓の外と見なされ、カウンターの証明がすべて捨てられる）。また代入は場所を値より先に歩くが、emitter は値を先に計算する（不変のローカルの事実では差が出ない）。
- 結果として、ループ入口で 16B や 258B の残り容量を検査済みであっても、可変ステップの高速ループの本体の添字・ワード・スライスの読み書きには `cmp + b.hs trap` が残る（LLVM の `-O3` は PR09 の長さの事実から一部を自分で消すが、`-O0` と、LLVM が関係を追えない形では残る）。

## 仕様（案）

- **1. フロー感度付きの局所マージン事実（Block-local Slack Facts）**:
  - `let mut pos` のような可変ローカルであっても、条件式 `if cond` / `while cond` / `assert cond` が評価された直後から、**`pos`（または対象配列 `xs` の長さ）へ次の代入・排他借用・変更しうるループ合流が発生するまでの直線経路（支配領域）** では、検査時点の `pos` の値に関する事実が健全に成立する。
  - 認識する条件形（`K >= 1` はコンパイル時正整数定数）：
    - 下界: `pos >= 0`、`0 <= pos`（あるいは非負区間から導出）。
    - 上界マージン `slack(pos, xs) >= K`:
      - `pos <= xs.length - K`（**注意**: `xs.length` は `>= 0` だが、`xs.length < K` のとき符号付き減算 `xs.length - K` は負になる。`0 <= pos && pos <= xs.length - K` が真なら必然的に `0 <= xs.length - K` すなわち `xs.length >= K` かつ `pos + K <= xs.length` がオーバーフローなしに数学的に成立する！一方、`pos >= 0` が未証明のまま `pos <= xs.length - K` だけがある場合は負の `pos` を許すため必ず下界 `pos >= 0` と対で要求する）。
      - `pos < xs.length - K`（`slack >= K + 1`、`pos >= 0` と対）。
      - `xs.length - pos >= K`（`0 <= pos <= xs.length` またはオーバーフロー安全条件と対）。
- **2. 定数オフセット・マルチバイト幅アクセスの証明**:
  - `slack(pos, xs) >= K` かつ `pos >= 0` が有効な地点で、添字式 `pos` または `pos + d`（`d >= 0` の定数）に対する幅 `W` 要素のアクセス：
    - 通常の要素添字 `xs[pos + d]`: `W = 1`
    - [D18](../../_features/_completed/D18-unaligned-byte-word-load-store.md) の `Bytes.load_u{16,32,64}_*` / `store_*`: `W = 2, 4, 8`
    - [F19](../../_features/_completed/F19-simd-bitmask-reduction-and-bounds.md) の `Simd.load` / `Simd.store`: `W = lanes`（`16` または `32` 等）
    - スライス切り出し `xs[pos + d1 ..< pos + d2]`（`0 <= d1 <= d2 <= K`）
    において **`d + W <= K`**（符号なし加算でオーバーフローなし）ならば、範囲内であることが 100% 証明されるため `BoundsCheck` ガードを省略する。
- **3. 無効化規則（健全性の核心）**:
  - `pos` に対する代入（`pos = ...`, `pos += ...`）または `ref mut pos` 借用が現れた瞬間、`pos` に関するマージン事実を即座に破棄する（ただし `pos += c` で `0 <= c <= K` の定数前進なら `slack` を `K - c` に減算して継続することも可能であり、安全に証明できる範囲で採用する）。
  - 内部に `pos` への代入を含みうるネストした `while` / `for` ループに入る際は、ループ本体に入る前に `pos` の事実を事前走査で無効化する（ループ反復後に `pos` が増えているため！）。
  - `xs` が長さ不変でない場合（`Vec` への変更や配列変数自体の再代入）も `xs` に関する事実を破棄する。

## 設計

（実装は「決定事項」の D1〜D10 のとおり。起票時の案の `AssignedLocals` の事前集計と `range_in_bounds` の新設は採らず、F19 の窓を広げた。）

1. `src/ranges.rs`: `Scan` が `i64` のローカルと可変借用されるローカルを集め、`RangeFacts::tracked`（1 回だけ宣言され、可変借用されない `i64` のローカル。`fixed` と `counters` を含む）を作る。`enter_condition` は窓の基底を `tracked` に広げ、`0 <= b` を同じ条件の `b >= 0`・区間・生きている同じローカルの窓から得る。`Window::counted` は `0 <= b` がカウンターの帰納法だけによるかを記録する。`based`（`b`・`b + c`・入れ子の和）と `bytes_access` を足し、`simd_access_in_bounds` を `access_in_bounds` に改名し、`slice_in_bounds` を足す。
2. `src/ranges_flow.rs`: 代入は値を先に歩き、`Step::Assigned(local, Some(c))` は `b = b + c` で窓の余裕を `c` 減らし（足りなければ終える）、ほかの代入は窓を終える。ループの始まりは `fixed` 以外の窓を終える。`Step::Fork`・`Guarded`・`Next`・`Join` が `if` の 2 枝と `match` の腕を同じ窓の状態から歩かせ、後で交わりを取る。添字（幅 1）、`Simd.load`/`store`（幅 = レーン数）と `Bytes` のワード（幅 = 2・4・8）を `access_proof`、スライスを `slice_proof` で証明する。
3. 利用側: emitter の添字は従来どおり `index_in_bounds`、スライスは `array_slice` の `proven`、`Bytes` は呼び出しの位置の `unchecked_bytes_access`（`bytes_word_access` と共有の `bytes_word`）。`@no_trap`（`src/effects.rs`）は `proven-bytes-access`・`proven-slice` として外し、知識グラフ（`src/kg/sites.rs`）はスライスの `bounds_check` の `proven` を `slice_in_bounds` から読む。

## 決定事項（実装時、委任で決定）

- D1: F19 の窓を可変のローカルへ広げる（基底は `tracked`）。チケットの設計 1・2（書き換えうるローカルの事前集計、`lower_term`／`upper_term` の一般化と `range_in_bounds` の新設）は採らない。理由: 窓と `window_term` はチケットの条件形をすでに認識しており、事実を 1 種類に保てば添字・`Bytes`・`Simd`・スライスが同じ判定になる（AGENTS.md の「同等の形は同じ性能の経路を選ぶ」）。
- D2: `0 <= pos` は、同じ条件の `pos >= 0`（`0 <= pos`）、不変のローカルの区間、または生きている同じローカルの窓から得る。可変のローカルには区間がないため。生きている窓は `0 <= pos` を今の値について言うので、`while pos >= 0 && pos < xs.length` の中の `if pos <= xs.length - 4 then` は `pos >= 0` を繰り返さなくてよい。配列を持たない `assert (pos >= 0)` だけの事実は持たない（窓の形でない）。
- D3: 可変のローカルの窓は、次の代入（値を計算した後）で終わる。ただし `pos = pos + c`（`c` は `0` 以上のリテラル。`pos += c` は型付き IR で同じ形）は余裕を `c` 減らして続け、余裕が `c` に足りなければ終える。`0 <= pos` と `pos + k <= len` から、代入の後の `0 <= pos` と `pos + (k - c) <= len` が折り返しなしに従う。可変借用されるローカル（`ref mut pos` を渡すなど）は `tracked` から外し、窓を持たない（借用先の変更を歩行が見ないため）。ラムダは捕捉した可変のローカルへ代入できない。
- D4: ループの始まりでは、`fixed` 以外の基底の窓をすべて終える。内側のループが `pos` を書かない場合も終える（チケットの事前走査は採らない）。理由: F19 と同じ規則で健全性の論証が単純、内側のループで外側の基底の定数オフセットを読む形は稀で、内側のループ自身の条件で窓を作り直せる。
- D5: `if` の then 枝と else 枝、`match` の各腕は、分岐の始まりの窓の状態から歩き、分岐の後は全分岐が残した状態の交わり（全分岐で生きている窓だけが生き、余裕は最小）を使う。`match` の腕は、前の腕のパターンと guard を評価した後の状態から始める（guard は次の腕より前に評価されるため。腕の本体は次の腕に届かない）。理由: 分岐を順に歩くと、then 枝の `pos = pos + 3` が else 枝の窓まで減らし、タグで分岐するストリームのループ（このチケットの対象）では最初の枝しか証明できない。F19 のカウンターの確認（`broken`）も枝ごとに正しくなる。
- D6: カウンターの帰納法に頼る証明だけが、そのカウンターが `broken` でないことに依存する（`Window::counted`）。明示的な `pos >= 0` から作った窓の証明は依存しない（F19 は基底がカウンターなら常に依存させていた）。
- D7: スライスは、両端のある `ref xs[b + c1 ..< b + c2]`（型付き IR では `..=` の終端と `<..` の始端に `+ 1` が付く）で、両端が同じ基底 `b`、`c1 <= c2`、窓の余裕が `c2` 以上のときに証明する。片側だけの境界（`ref xs[pos..]`）・`^k`・異なる基底は対象外（仕様どおり）。証明はスライス式のアドレスで `proven` に記録する。
- D8: `Bytes.load_*`／`store_*` の証明した呼び出しは、F19 の `Simd.load` と同じく、ラッパーを呼ばずに builtin と同じ `getelementptr inbounds` と `align 1` の読み書き（ビッグエンディアンは `llvm.bswap`）をその場に書く。証明は区間（長さの下限 − W 以下）か窓。
- D9: 歩行は代入の値を場所より先に歩く（emitter の順）。`data[pos] = { pos = pos + 100; 1 }` の場所は動いた後の `pos` を読むので、窓で証明してはならない。F19 までは場所を先に歩いていた（不変のローカルの事実では差が出ないが、窓の証明では健全性に関わる）。
- D10: `pos + K <= xs.length` の形は、可変の `pos` では窓にしない。`pos` が最大値の近くなら `pos + K` は折り返して負になり条件を満たすため（F19 と同じ）。チケットの題の関係は `pos <= xs.length - K`（または `pos < xs.length - K`、`xs.length - pos >= K`）と書く。
- D11（既存のテストへの影響）: `while i < xs.length do ... xs[i] ...; i = i + 1` のカウンターのループと、代入の後の条件の中の可変のローカルの添字が証明されるようになった。`tests/bounds_checks.rs` の検査を残す形 `while` を `while i <= values.length`（余裕 0。`i == values.length` でトラップする）に替え、元の形は PR15 の証明する形に移した。`src/ranges.rs` の `unmatched_shapes_keep_their_checks` の `counted` と `dominating_conjunction_proves_the_then_branch_only` の `reassigned` は証明する判定に直した。知識グラフの例 `tests/fixtures/kg_shop` の `Cart.total`（同じ `while` のカウンターのループ）の `bounds_check` が `proven: true` になるので、golden（`tests/golden/kg/shop` の L2・facts・manifest、`tests/golden/kg/queries/show_total.txt`）と `kg_brief::card_fit_drops_the_lowest_priority_first`（G27 付録 E-1 の手計算を `sites:` の行（14 字）なしでやり直した数: 370・301・190・149・93）を直した。
- D12（統合の自己レビューで見つかった健全性の欠陥の修正）: 条件の中で代入されるローカルには、その条件から窓を開かない（`if`・`while`・`assert`・`@requires` に共通。`enter_condition` が条件の式の中の `Assign(Local b)` を、ラムダの本体を除いて集める `assigned_locals`）。条件の各項は評価した時点の `pos` を比べるが、窓は条件全体を評価した後に開いていたので、`pos >= 0 && pos <= data.length - 1 && { pos = pos + 100000000; true }` の then 枝の `data[pos]` を誤って証明し、検査のない読み出しが範囲外を読んでいた（native で SIGSEGV）。`pos >= 0 && { pos = pos - 5; true } && pos <= data.length - 1` のように、下界と上界の項が違う値の `pos` を比べる形も同じ。カウンターでは、`while i < xs.length do if i < xs.length && { i = i + 1; true } then ... xs[i]` の増分がループの窓（余裕 1）の中にあるのでカウンターは壊れず（`i <= xs.length` は正しい）、`if` の窓だけが増分の前の `i` を表していた。この規則で古い窓がなくなるので、カウンターの帰納法の確認（増分の時点で生きている窓を問う）は変えずに健全になる（F19 の `Simd.load` も同じ経路で直る）。代入が全部の項より前にある条件（`{ pos = pos + 1; true } && pos >= 0 && ...`）でも窓を開かない（最も単純な規則を選んだ。証明が減るだけで健全）。区間の絞り込み・R5 の守り・長さの下限は、関数のどこでも代入されないローカルと長さの変わらない配列だけを扱うので影響しない。

## テスト計画

- `while pos >= 0 && pos <= data.length - 16` ループ内で `pos` を可変量 `pos += step` で進めるテストにおいて、`pos` 更新前の `data[pos]`・`data[pos + 15]`・`Simd.load data pos` の境界検査が消え、`data[pos + 16]` の境界検査は残ってトラップすることを `tests/bounds_checks.rs` で検証する。
- **健全性・負例テスト（必須）**:
  - `data.length == 4`（`data.length - 16 == -12`）かつ `pos == -15` のとき、`pos <= data.length - 16` 単独では `pos >= 0` がないため証明不成立となり、`data[pos]` が確実に `BoundsCheck` でトラップすること。
  - ループ途中で `pos += 8` した**後**の `data[pos + 12]`（合計 `pos_0 + 20 > K=16`）で境界検査が誤って消えず確実にトラップすること。
  - ネストした内側ループが `pos` を書き換える場合に外側条件のマージンが内側ループへ誤伝播しないこと。

## 受け入れ条件

- [x] `pos >= 0 && pos <= xs.length - K` の支配下で、`pos` 更新前の `0 <= d` かつ `d + W <= K` を満たす添字・スライス・ワード／SIMD 読み書きの境界検査が一括除去される（`pos = pos + c` の後は余裕 `K - c` で続く。D3）。
- [x] `pos < 0`・`xs.length < K`・`pos` 更新後・ネストループ書き換えの全負例で境界検査が確実に維持される。
- [x] `@no_trap`・native / WASM（`-O0` / `-O3`）の全テストが通過し、IR 出力が決定的である（ワークスペース全体の `cargo nextest` の失敗 3 件は PR15 と無関係。「実装と検証」を参照）。

## 対象外

- 任意の非線形添字式（乗算 `i * stride` 等）に対する汎用整数計画ソルバーの導入。

## 実装と検証（2026-12-07）

仕様の 1〜3 を、「決定事項」の D1〜D11 のとおり実装した（任意とされた `pos += c` の余裕の減算も実装した。D3）。

### 実装

- `src/ranges.rs`: `Scan` が `i64` のローカル（`integers`）と可変借用されるローカル（`lent`）を集め、`RangeFacts::tracked` を作る（`counters` も `tracked` の中から選ぶ）。`enter_condition` は窓の基底を `tracked` に広げ、`0 <= b` を同じ条件の `b >= 0`・区間・生きている同じローカルの窓（帰納法に頼らないもの）から得て、どれもなくカウンターなら `Window::counted` の窓にする。`based`（`b`・`b + c`・`c + b` とその入れ子）、`bytes_access`（直接か `$builtin` のラッパーを通した `Bytes` のワードの完全適用と幅）、`slice_in_bounds` を足し、`simd_access_in_bounds` を `access_in_bounds` に改名した。
- `src/ranges_flow.rs`: 添字を窓で証明し（幅 1）、`simd_proof` を `access_proof`（`Simd` は幅 = レーン数、`Bytes` は 2・4・8。区間による証明も共通）に一般化し、`slice_proof` を足した。窓に頼る証明は `accesses` に積み、帰納法に頼る窓の証明だけがカウンターに依存する（`window`）。代入は値を先に歩き、`Step::Assigned(local, Option<c>)` が余裕を減らすか窓を終える。`Step::Loop` は `fixed` 以外の窓を終える。`Step::Fork`・`Guarded`・`Next`・`Join` と `WindowState` が、`if` の 2 枝と `match` の腕を分岐の始まりの状態から歩かせ、交わり（`meet`）を後に残す。
- `src/llvm/emitter_expr.rs`: スライスは `array_slice` の `proven` で `start <= end <= length` の検査を書かない。`Bytes` の証明した呼び出しは `unchecked_bytes_access` に下降する。`src/llvm/emitter_builtins.rs`: `bytes_word_access` の読み書きの部分を `bytes_word` に分け、`unchecked_bytes_access` と共有する（引数を順に評価してから、同じ `getelementptr inbounds`・`align 1` の読み書きと `_be` の `llvm.bswap` を書く）。
- `src/effects.rs`: `Bytes` の証明した呼び出しを `proven-bytes-access`、証明したスライスを `proven-slice` として `Trap` から外す（builtin の分類表は変えていない）。`src/kg/sites.rs`: スライスの `bounds_check` の `proven` を `slice_in_bounds` から読む。

### 検証

- `cargo test --locked --lib ranges::`: 21 件成功（新規 1 件 `slack_windows_prove_reads_until_the_position_moves`: 可変の歩幅、`pos >= 0` のない条件、`pos += 8` の後、`pos = pos + step` の後、内側のループ（`pos` を書く・書かない）、可変借用、外側の窓、代入の前の条件、代入の評価順、`if`／`else` と `if`／`elif`／`else` と `match` の分岐の 15 関数を、区間ありとなしの両モードで）。`--lib` 全体は下のワークスペースの実行で 835 件成功。
- `cargo nextest run --locked --test suite_numeric bounds_checks::`: 14 件成功（新規 3 件: 証明する 6 形と検査を残す 7 形の trap サイト、`Bytes`・`Simd` の 4 形と検査を残す 3 形のラッパーの呼び出し、`llvm.assume`・`!range` を足さないこと。native と WebAssembly の trap サイトの一致と IR の決定性も確かめる）。`suite_numeric` 全体は 193 件成功。
- `effects_trap::reads_in_slack_windows_are_trap_free`（新規。添字・`Bytes.load_u64_le`・スライスが `@no_trap` を通り、余裕を 1 越えた 3 形が `E1031`）、`kg::trap_sites_proven_by_slack_windows`（新規。添字とスライスの `proven: true`、余裕の外の添字の `proven: false`）、`kg` を名前に含む 128 件: 成功。
- `node tests/features.mjs target/debug/tsuzuri bounds_checks`（native と WASM の `-O0`／`-O3`）: 98 件成功（59 → 98。新規 39 件と、検査を残す読み出しのトラップ 14 件。期待値とトラップの有無は JavaScript の BigInt の独立した参照 `pr15` が、すべての読み出しの範囲を確かめて決める）。`TSUZURI_RANGE_FLAGS=proven`・`audit` でも成功。`slices`（11）・`mutable_slices`（49）・`in_place_writes`（85）・`array_bulk`（20）・`fixed_arrays`（23）・`borrowed_records`（59）・`param_facts`（118）・`simd`（1073）・`range_forms`（82）・`range_reference`（905）・`bytes`（392）も成功。
- `node tests/simd.mjs`（Homebrew LLVM 23.1.1 の Clang と LLVM の道具を `PATH` に置いて。2 回とも 1073 件）、`node tests/wasm_simd.mjs`: 成功。
- `cargo nextest run --locked --workspace`: 4,196 件中 4,193 件成功。失敗した 3 件は PR15 と関係しない。`gpu_spirv::integer_kernels_match_the_reference_on_a_vulkan_device` は手元で既知の失敗（G71）。`multiversion::cpu_versions_drop_debug_information_and_keep_trap_sites` は、この木の下にある PR22 のコミットが `@cpu` の関数の `Simd.sum_lanes`（`i32x8`）を `@llvm.vector.reduce.add.v8i32` に下降し、`src/llvm_cpu.rs` の幅広ベクトルの境界の検査がこの intrinsic の呼び出しを本体のない関数への呼び出しとみなして `E1005`（`cpu_function_wide_vector_boundary`）にするため（このソースには添字も `Bytes`・`Simd.load` もなく、PR15 の歩行は動かない）。`alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3` は load average 約 190 の下での wasm32 の 30 秒の時間切れで、単独の再実行で成功した。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`cargo clippy --workspace --all-targets -- -D warnings`: 成功。
- Tsuzuri-Reference: `check-docs.mjs` で変更した 6 ページ（91 リンク、37 例、native の `-O0`／`-O3` で 70 回の実行）が成功。

### 生成コードと計測

`benchmarks/stream_window`（新規）は、可変ステップのストリームの復号器です。各レコードは 1 バイトのタグと、タグが選ぶ 2・4・8 バイトの語（`Bytes.load_u16_le`・`load_u32_be`・`load_u64_le`）か、長さのバイトと 1〜16 バイトの連なり（16 レーンの `Simd.load` で読み、`pos = pos + 2 + length` で進む）で、`while pos >= 0 && pos <= data.length - 18` の中で `if`／`elif`／`else` で分岐します。4 MiB のバイト列について、乱数のレコード（分岐の予測が外れる列）と、種類 0・1・2・3 を順に並べたレコード（`regular`。予測が当たる列）を、`bench.c`（native）と `bench.mjs`（wasm32、Node.js 20.19.6、`--no-liftoff`）で測った。前は PR22 の木の `--release` のコンパイラ、後はこの木の `--release` のコンパイラ（dev ビルドと IR・object（`-O0`・`-O3`、両方の Clang）・`.wasm` がバイト単位で同一であることを確かめた）。チェックサムは C と JavaScript の独立した参照と一致する。

- 型付き IR の段階（`--emit llvm`）: `decode` の `llvm.trap` の塊 3 個と検査つきのラッパーの呼び出し 4 個（`Bytes` 3・`Simd.load` 1）が 0 個と 0 個になる。
- Apple clang 21 の `-O3` の AArch64（`tsuzuri build --emit object -O3`）: 前はループに 5 個の検査（`cmp`＋`b.hs`／`b.hi` からトラップへ）が残り、後は 0 個。語の読み出しは `ldurh w14, [x14, #0x1]`・`ldur x14, [x14, #0x1]`・`ldur w14, [x14, #0x1]`＋`rev` になる。object の命令数は 397 → 378。
- wasm32 `-O3`（Homebrew Clang 23.1.1 の後の `.s`）: `tz_run` の `br_if` 25 → 20、命令数 521 → 481。`.wasm` は 3,839 → 3,763 バイト。

時間（Apple M1 Max、交互に 11 標本、各標本は 14 回の呼び出しの最小、表は最小／中央値。計測中の load average は 20〜22。load average 176〜190 の時間帯の 11 標本でも、差の向きと大きさは同じだった）:

| 構成 | 乱数 前 | 乱数 後 | 差 | 並び 前 | 並び 後 | 差 |
| --- | --- | --- | --- | --- | --- | --- |
| native `-O3`（Apple clang 21） | 4.076／4.100 ms | 4.269／4.306 ms | +4.7%／+5.0% | 0.570／0.573 ms | 0.527／0.528 ms | −7.5%／−7.9% |
| native `-O3`（Homebrew LLVM 23.1.1） | 4.333／4.353 ms | 4.235／4.277 ms | −2.3%／−1.7% | 0.571／0.579 ms | 0.536／0.537 ms | −6.1%／−7.3% |
| native `-O0` | 8.197／8.233 ms | 6.348／6.376 ms | −22.6%／−22.6% | 4.348／4.362 ms | 2.218／2.229 ms | −49.0%／−48.9% |
| wasm32 `-O3`（Node.js 20） | 5.539／5.566 ms | 5.292／5.312 ms | −4.5%／−4.6% | 1.194／1.199 ms | 1.135／1.143 ms | −4.9%／−4.7% |

乱数のレコードの Apple clang 21 の `-O3` だけが遅くなる（11 標本のすべてで後が遅い）。検査がなくなると、LLVM は位置 `data + pos` を `add x13, x0, x12` で 1 回作ってタグと語の読み出しで共有し、タグの読み出しが `ldrb w14, [x13]` になる（前は検査が `pos + 1` を使うので、タグは `ldrb w4, [x0, x3]`、語は不変の `data + 1` を基底とするレジスターの添字の読み出しだった）。分岐の予測が外れ続けるループでは、位置からタグの読み出しと分岐の解決までの依存の鎖が 1 命令長くなり、1 レコードあたり約 23 サイクルのうちの約 1 サイクルが効く。同じ機械語の形でも、予測の当たる列では検査の分岐が減った分だけ速く（−7.9%）、Homebrew LLVM 23.1.1 では乱数の列でも遅くならない。検査を戻して速くする手段は採らない（AGENTS.md の方針。`-O0`・wasm32・予測の当たる列で速く、退行は LLVM のアドレスの選び方による）。

既存のベンチマーク: `benchmarks/length_facts` は `pos >= 0 && pos <= data.length - 4` で守った 4 バイトの読み出しの検査 4 個が型付き IR から消え（`llvm.trap` 34 → 30）、`-O0` の object の `__text` 22,156 → 21,984 バイト・`brk` 30 → 26、時間は 403.1 → 329.1 ms（中央値、5 標本、−18.4%）。`-O3` は LLVM が前から検査を消していたので `brk` は同じ 2 個、`__text` は 1,416 → 1,412 バイト、時間は 103.2 → 103.8 ms（中央値。最小 102.9 と 102.9 ms で雑音の範囲）。`benchmarks/bounds_shapes` は `sum_while`（`while i < values.length` のカウンター）の検査が消え（`llvm.trap` 33 → 32、`-O0` の `__text` 19,836 → 19,792 バイト）、`-O3` の `__text` は同じ 900 バイト。`benchmarks/table_lookup`・`control`・`apps`・`simd_sum` は `--emit llvm` の IR が前後で同一。x86_64 は実機がなく未計測。

### 更新した文書

- `docs/architecture/03-frontend-and-types.md`: 「境界検査の省略」の F19 の段落を PR15 に合わせて直し（`tracked`、ループの始まりで終える窓、帰納法に頼る証明、`access_in_bounds`）、PR15 の段落（窓の基底と `0 <= b`、`based` と幅、`Bytes` とスライス、代入と余裕、代入の評価順、分岐の交わり、emitter・`@no_trap`・知識グラフ、検証）を足した。
- `docs/architecture/01-overview-and-principles.md`: モジュール表の `src/ranges.rs`・`src/ranges_flow.rs` の行。
- `docs/language/05-control-and-expressions.md`: 配列の境界検査の段落（PR09 の文、可変ステップのループの添字とスライス、カウンターの `while`）、`Simd.load` の段落の `b` の条件、効果の表明の `trap` の免除、`Bytes` の節（証明した呼び出しの検査の省略と `@no_trap`、unchecked の形がないこと）。
- Tsuzuri-Reference: `docs/stdlib/collections/array.md`（可変ステップのループの段落と実行例、PR09 の文）、`docs/stdlib/encoding/bytes.md`（要点・効果と属性・「境界検査の除去」の節と実行例）、`docs/stdlib/numeric/simd.md`（`b` の条件）、`docs/expressions/contracts-and-attributes.md`（`@no_trap` の許可の表）、`docs/expressions/loops.md`（`while` の添字）、`docs/overview/design-philosophy.md`（証明付き境界検査の項）。
- `docs/benchmarks.md`・`_perfs/README.md` はバッチトレインの統合で更新する。

### 変更したファイル

- コンパイラ: `src/ranges.rs`、`src/ranges_flow.rs`、`src/llvm/emitter_expr.rs`、`src/llvm/emitter_builtins.rs`、`src/effects.rs`、`src/kg/sites.rs`
- テスト: `tests/bounds_checks.rs`、`tests/effects_trap.rs`、`tests/kg.rs`、`tests/kg_brief.rs`、`tests/features.mjs`、`tests/fixtures/bounds_checks/Main.tz`、`tests/golden/kg/shop/brief/L2/Acme.Shop.Cart.total.md`、`tests/golden/kg/shop/facts/Cart.jsonl`、`tests/golden/kg/shop/manifest.json`、`tests/golden/kg/queries/show_total.txt`
- 計測: `benchmarks/stream_window/Main.tz`・`bench.c`・`bench.mjs`（新規）
- 文書: `docs/architecture/01-overview-and-principles.md`、`docs/architecture/03-frontend-and-types.md`、`docs/language/05-control-and-expressions.md`
- チケット: `_perfs/PR15-loop-slack-margin-bounds-proofs.md`（`_perfs/_completed/` へ移動）

### D12 の修正（2026-12-07、統合の自己レビュー）

- 原因: `enter_condition` は条件全体を評価した後に、条件の項から窓を開いていた。条件の中の代入（`{ pos = pos + 16; true }`、条件の中の `if` 式の枝の代入など）は、その時点で生きている外側の窓へ `Step::Assigned` で反映されるが、同じ条件の項が作る窓は代入の前の `pos` を表したまま、then 枝・`while` の本体・`assert` の後へ渡っていた。証明した読み書きが範囲外へ届き（native で SIGSEGV や範囲外の値）、`@no_trap` と知識グラフも同じ誤った判定を読んでいた。カウンターでは、条件の中の増分は外側の窓の中で正しく確かめられ（カウンターは壊れない）、誤りは条件の窓だけにあった（F19 の `Simd.load` も同じ経路）。
- 修正: `src/ranges.rs` の `enter_condition` は、窓の候補があるとき、条件の式の中で代入されるローカル（`assigned_locals`。ラムダの本体を除く `Assign(Local b)`）を集め、それを基底とする窓を開かない（D12）。`if`・`while`・`assert`・`@requires` は同じ関数を通るので、すべてに効く。
- テスト（修正の前に失敗することを確かめた）: `ranges::tests::a_condition_that_assigns_a_position_opens_no_window_for_it`（7 関数: 遠くへの跳び、字句解析の 1 歩、`if` の中で進むカウンター、下界と上界の項の間の代入、`while` の条件の中の代入、`assert` の中の代入、全部の項より前の代入）、`bounds_checks::a_condition_that_assigns_the_position_keeps_every_check`（`if`・`while`・`assert` の `pos >= 0` の形とカウンターの形の 6 形で、添字・`Bytes.load_u32_le`・スライス・`Simd.load` の検査が残ることを native と WebAssembly で。レビューの 3 つのプログラムも）、`effects_trap::reads_after_a_condition_that_moves_the_position_can_trap`（2 形が `@no_trap` で `E1031`）、E2E suite `bounds_checks` の `cond_if`・`cond_if_counter`・`cond_while`・`cond_while_counter`・`cond_assert`・`cond_assert_counter`・`program_jump`・`program_lexer`・`program_counter`・`program_counter_write`（範囲外の読み書き 50 件が `index out of bounds`、範囲外の開始位置の 8 件が `assertion failed` でトラップし、範囲内の 72 件が JavaScript の参照の値を返す）。修正を外した compiler で 6 形の IR を比べると、5 形（`while` のカウンターの形を除く）で 4 種の検査がすべて消えており、修正の後は 6 形すべてで残る。`while` のカウンターの形は、条件の中の増分がどの窓の中にもないのでカウンターが壊れ、修正の前から検査が残っていた。
- 検証: `cargo test --locked --lib ranges` 22 件成功（新規 1 件）、`cargo nextest run --locked --test suite_numeric --test suite_types --test suite_tooling`（`bounds_checks`・`effects_trap`・`kg` を含む）1,307 件成功（suite_numeric 194・suite_types 562・suite_tooling 551）、`node tests/features.mjs target/debug/tsuzuri bounds_checks` 170 件成功（98 → 170。`TSUZURI_RANGE_FLAGS=proven`・`audit` でも成功）、`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`: 成功。`benchmarks/stream_window` の `decode` は `--emit llvm` で `llvm.trap` 0 個・検査つきのラッパーの呼び出し 0 個のまま（条件に代入がない）。
- 文書: `docs/language/05-control-and-expressions.md`（配列・`Simd.load`・`Bytes` の規則に 1 文ずつ）、`docs/architecture/03-frontend-and-types.md`（PR15 の段落に D12 の規則と検証）、Tsuzuri-Reference の `docs/stdlib/collections/array.md`・`docs/stdlib/encoding/bytes.md`・`docs/stdlib/numeric/simd.md`（`check-docs.mjs` で 3 ページ、55 リンク、26 例）。
