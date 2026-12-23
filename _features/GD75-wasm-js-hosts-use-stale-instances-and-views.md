# GD75: `createBoundary` と生成バインディングが、呼び出しの途中で捨てたインスタンスや無効になったビューを使い、誤った値を成功として返す

| 項目 | 内容 |
| --- | --- |
| ID | GD75 |
| 分類 | 不具合（誤った値。WebAssembly を呼ぶ JavaScript が、呼び出しの途中で変わった状態を調べない） |
| 優先度 | P2（C: 生成された型宣言が受け付ける `view()` の引数で、エラーなしに誤った値が返る。A と B は、トラップを握りつぶすホストのコードが要るので、単独では P3） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | E13・E14 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（JavaScript のソースを読んで見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Node.js 26.15.1。「進め方」1〜4 の修正は、ソースの複製に当てて試した。`tests/trap_boundary.mjs`、型検査を含む `tests/bindings.mjs`、`tests/wasm_threads.mjs`、`tests/bindings_threads.mjs` は通った。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書のとおりに動かす修正。文書にない入れ子の呼び出しは、同じ規則を持つ生成バインディングの今の動作に合わせる） |
| 影響 | A: `createBoundary` と `createThreadPool`。B・C: `--emit bindings-js` の生成物（`--wasm-feature jspi`・`threads` の生成物は `Borrowed` を受け付けないので起きない）。`.wasm` は正しく、既定のレベルと `-O0` で同じ結果になる |
| 主な影響ファイル | `src/runtime/trap-boundary.mjs`（`createBoundary`）, `src/runtime/wasm-threads.mjs`（`createThreadPool`）, `src/runtime/bindings-core.mjs`（`Borrowed.view`、`argumentChecker`、`checkSlice`、`bind`、`wrapImports`、`createState`）, `tests/trap_boundary.mjs`, `tests/fixtures/trap_boundary_host/Main.tz`, `tests/bindings.mjs`, `tests/fixtures/bindings/Main.tz`, `tests/wasm_threads.mjs`, `docs/language/02-io-trap-debug-test.md`, `docs/architecture/01-overview-and-principles.md` |
| 再現 | 「現状」を参照 |

## 現状

3 つの欠陥を、1 つのプログラム（`Main.tz`）と 1 つのホスト（`host.mjs`）で再現します。

```text
extern "rate" def rate :: i64 -> i64

record Scale { factor: f64, offset: f64 }

export def per_unit :: i64 -> i64 -> i64 = \total count -> total / count

export def doubled :: i64 -> i64 = \item -> rate item * 2

export def weighted :: ref [i64] -> Scale -> f64 = \xs s -> Array.sum xs as f64 * s.factor + s.offset

export def total :: ref [f64] -> ref [f64] -> f64 = \xs ys -> Array.sum xs + Array.sum ys
```

```js
import { readFileSync } from 'node:fs';
import { createBoundary } from '<リポジトリ>/src/runtime/trap-boundary.mjs';
import { load } from './app.mjs';
const bytes = readFileSync('app.wasm');
const attempt = (body) => { try { return body(); } catch (error) { return `${error.name}: ${error.message}`; } };

// A: import が同じ境界をもう一度呼び、その呼び出しがトラップする
const boundary = createBoundary(new WebAssembly.Module(bytes), { imports: { tsuzuri: { rate: (item) => {
  const inner = boundary.call('tz_per_unit', 100n, item);
  return inner.ok ? inner.value : -1n;
} } } });
console.log('A', boundary.call('tz_doubled', 4n), boundary.call('tz_doubled', 0n));

// B: 2 番目の引数の getter が別の export を呼ぶ。count が 0n のときはトラップする
const fresh = () => load(bytes, { imports: { rate: (n) => n } });
for (const count of [1n, 0n]) {
  const api = await fresh();
  const scale = { get factor() { attempt(() => api.exports.per_unit(1n, count)); return 1; }, offset: 0.5 };
  console.log('B', count, attempt(() => api.withBorrowed('i64', 3, (lent) => {
    lent.view().set([100n, 200n, 300n]);
    return api.exports.weighted(lent, scale);
  })));
}

// C: 借りた領域を、Borrowed のまま渡す場合と、ビューで渡す場合
const samples = new Float64Array(100_000).fill(0.5);
for (const pass of [(lent) => lent, (lent) => lent.view()]) {
  const api = await fresh();
  console.log('C', attempt(() => api.withBorrowed('f64', 100_000, (lent) => {
    lent.view().fill(2);
    return api.exports.total(samples, pass(lent));
  })));
}
```

```text
$ tsuzuri build Main.tz --target wasm32 -o app.wasm
$ tsuzuri build Main.tz --target wasm32 --emit bindings-js -o app.mjs
$ node host.mjs
A { ok: true, value: 50n } { ok: true, value: -2n }
B 1n 600.5
B 0n 9209861237972664000
C 250000
C 50000
```

正しくは、A の 2 つ目が `{ ok: false, trap: … }`、`B 0n` が `TypeError`、C が 2 行とも 250000 です。

見つけ方: 3 つのファイルを読み、呼び出しの途中でインスタンスが捨てられる場合と、メモリが伸びる場合を実行して見つけました。モデルは使っていないので、付録はありません。

### A. 入れ子の呼び出しがトラップしても、外側の `call` が `{ ok: true }` を返す

- 起きること: `tz_doubled(0n)` が呼ぶ import `rate` は、同じ `boundary` で `tz_per_unit(100n, 0n)` を呼びます。この呼び出しはゼロ除算でトラップし、`{ ok: false }` を返してインスタンスを捨てます。外側の `tz_doubled` は、捨てたインスタンスの中で実行を続け、成功を返します。
- 期待する結果の根拠: `docs/language/02-io-trap-debug-test.md` の「整数の折り返しの報告」の節にある `createBoundary` の段落は、「境界ラッパーはそのインスタンスを二度と再利用せず、次回の `call` 実行時には同一モジュールから新しくインスタンスを再生成します。」と書いています。`docs/architecture/01-overview-and-principles.md` は、生成バインディングの「境界の規則は `trap-boundary.mjs` と同じ」としています。その生成バインディングは、同じ入れ子の呼び出しで外側も `TsuzuriTrap` を投げます。
- 原因: `src/runtime/trap-boundary.mjs` の `createBoundary` です。`call` は最初に `exports` を取り（95 行）、入れ子の呼び出しが `instance = null` を実行したか（103 行）を調べずに、`{ ok: true }` を返します（101 行）。import の wrapper（85〜87 行）も、ホスト関数が戻った後に調べません。
- 同じ原因のほかの形:

| 形 | 実際の結果 | 正しい結果 |
| --- | --- | --- |
| 入れ子の `call` がホストの例外で失敗し、import がその例外を捕まえて 5 を返す | `{ ok: true, value: 10n }` | 同じ例外の再送出 |
| 外側の export が所有文字列を返す | `{ ok: true }`。`boundary.exports` は別のインスタンスなので、読める文字列は長さ 0 | `{ ok: false, trap: … }` |
| 引数の `valueOf` が入れ子の `call` をトラップさせる | 捨てたインスタンスで外側が始まり、`{ ok: true, value: 6n }` | `{ ok: false, trap: … }` |
| 入れ子の失敗の後で新しいインスタンスができ、その後に外側も失敗する | 新しいインスタンスも捨てられる | 新しいインスタンスは残る |
| `createThreadPool`（`src/runtime/wasm-threads.mjs` の 154〜164 行、`workers: 0`）の import が、同じ pool の `call` をトラップさせる | 外側は `-2n` を返し、次の `call` が `WASM thread pool is closed or failed` で失敗する | 外側の `call` も失敗する |

### B. 引数の getter がインスタンスを捨てると、古いアドレスを新しいインスタンスに渡す

- 起きること: `weighted(lent, scale)` は、`lent` を検査した後で `scale.factor` を読みます。getter の中の `per_unit(1n, 0n)` がトラップし、`lent` を貸したインスタンスが捨てられます。グルーは新しいインスタンスを作り、`lent` の古いアドレスを渡します。そこには `scale` の複製があるので、1.0 と 0.5 のビット列を整数として足した値が返ります。
- 期待する結果の根拠: `_features/_completed/E13-host-bindings.md` は「instance が捨てられた後や解放後の `Borrowed` は、`view()` や引数に使うと `TypeError` になる。」と決めています。`docs/language/06-numerics-recursion-abi.md` の「生成バインディング」は、「引数の個数・型・範囲を先に検査し（失敗は `TypeError`／`RangeError` で、インスタンスに触れない）」と書いています。
- 原因: `src/runtime/bindings-core.mjs` の `argumentChecker`（422〜440 行）は、引数を左から 1 回ずつ検査します。`Borrowed.use`（279〜284 行）は、その時点で有効かを調べて、アドレスと長さだけを返します。後の引数のプロパティーの読み取り（183・219 行）が getter を動かし、その後の `current()`（969 行）が別のインスタンスを返しても、アドレスは調べ直されません。
- 同じ原因のほかの形: getter が最後のフィールドや固定長配列の要素にあるとき、`Borrowed` と getter の間に型付き配列の引数があるときも、エラーなしに誤った値が返ります。

### C. メモリのビューを引数に渡すと、グルー自身の確保で無効になり、空の配列として渡る

- 起きること: `total(samples, lent.view())` は、`samples` だけの和を返します。`lent` か `lent.view().slice()` を渡すと、正しい値になります。
- 期待する結果の根拠: 生成された `app.d.mts` の `total` の引数の型は `Float64Array | Borrowed<Float64Array>` で、`view()` の戻り値は `Float64Array` です。`docs/language/06-numerics-recursion-abi.md` の「生成バインディング」は「入力を左から順に `tsuzuri_alloc` へ複製し」と書き、ビューを除いていません。`_features/_completed/E13-host-bindings.md` は「view は使う直前に `memory.buffer` から作る。確保・export・import のどの呼び出しの後でも古い view を使わない（memory grow）。」と決めています。
- 原因: `src/runtime/bindings-core.mjs` の `lower`（891〜918 行）は、引数を 1 つずつ `writeBuffer`（75〜88 行）で確保して複製します。前の引数の `allocate`（85 行）がメモリを伸ばすと、そのメモリのビューはすべて無効になり、長さが 0 になります。次の `writeBuffer` は、長さ 0 を読んで（76 行）空の配列を渡します。
- 同じ原因のほかの形:
  - `total(lent.view(), samples)` は、`TypeError: Cannot perform %TypedArray%.prototype.set on a detached or out-of-bounds ArrayBuffer` になります。インスタンスも捨てられるので、`lent` はもう使えません。スライスの引数が 1 つの export でも同じです。
  - import が `lent.view()` を返すと、同じ `TypeError` になります（596 行の `writeBuffer`）。
  - 結果は、メモリが伸びるかどうかで変わります。`lent` を 4 要素にして `total(samples, lent.view())` を続けて 2 回呼ぶと、50000 と 50008 が返ります（正しい値は 2 回とも 50008）。

## 進め方

1. A の `createBoundary`: 状態をインスタンスごとに持ちます（`exports` と、そのインスタンスを捨てた失敗）。規則は `bindings-core.mjs` の `fail`（491〜523 行）と `wrapImports`（564・593 行）に合わせます。
   - import の wrapper をインスタンスごとに作り、ホスト関数を呼ぶ前と戻った後に、自分のインスタンスが捨てられていれば例外を投げます。捨てたインスタンスの実行は、そこで止まります。
   - `call` は、export が戻った後と `catch` の中で、自分のインスタンスが捨てられているかを調べます。捨てられていれば、最初の失敗と同じ `{ ok: false, trap }` を返すか、同じホストの例外を再送出します。外側の import が自分で投げた例外は、今と同じく、その例外を再送出します。
   - 現在のインスタンスを消すのは、失敗したインスタンスが現在のものであるときだけにします。
2. A の `createThreadPool`: `call` で、export が戻った後にも、155 行の `Atomics.load` と同じ失敗の印を調べ、立っていれば `WASM thread pool is closed or failed` を投げます。`closed` は調べません。import が `pool.close()` を呼んだだけなら、外側の値は正しいからです。
3. B: `argumentChecker` で、すべての引数の検査が終わった後に、`Borrowed` の引数へ `Borrowed.use` をもう一度呼びます。`current()` より前なので、新しいインスタンスに触れずに `TypeError` になります。
4. C: `checkSlice` で、型付き配列の `buffer` が現在のインスタンスのメモリなら、複製してから返します。現在のインスタンスの状態は、`bind` の `bindings`（478 行）に取得する関数を持たせて渡します。import の結果も、`writeBuffer`（596 行）の前に同じ方法で複製します。
   - `buffer` を読むのは、`Borrowed.view()` を呼んだことがあるインスタンスだけにします。`createState` の状態（620 行）に印を持たせ、`view()` で立てます。グルーが利用者に渡すメモリのビューは、`view()` の戻り値だけです。引数ごとに `buffer` を読むと、新しく作った 3 要素の `Float64Array` を渡す呼び出しは、1 回 418 ns から 653 ns に遅くなりました。印を使うと 431 ns でした（Node.js 26.15.1、CPU 時間の最小値）。
   - 複製には、JSPI の経路（946 行）と同じく型付き配列のコンストラクターを使います。Node.js の `Buffer` も `Uint8Array` として受け付けますが、`Buffer` の `slice` は複製せず、同じメモリのビューを返すからです。
   - `lower` の先頭ではなく検査の時点で複製するのは、後の引数の getter もメモリを伸ばすからです。`weighted(lent.view(), scale)` の getter が 100,000 要素の配列を export に渡すと、今は 0.5 が返ります（正しい値は 600.5）。
5. テストを足します。`tests/fixtures/trap_boundary_host/Main.tz` に除算の export を足し、`tests/trap_boundary.mjs` に A の表の形を入れます（ケース数 20 を書いた `docs/architecture/01-overview-and-principles.md` も直します）。`tests/fixtures/bindings/Main.tz` に、スライスとレコードを取る export と、スライスを 2 つ取る export を足し、`tests/bindings.mjs` の `cases` に B と C を入れます。`tests/wasm_threads.mjs` に、`workers: 0` の入れ子の呼び出しを入れます。`bindings-core.mjs` はコンパイラーに埋め込まれるので、`tests/bindings.mjs` はコンパイラーを build し直してから実行します。
6. `docs/language/02-io-trap-debug-test.md` の `createBoundary` の段落に、「ホスト関数が同じ境界の `call` を呼び、それが失敗したときは、外側の `call` も同じ失敗を返します。」と足し、`node scripts/gen-docs.mjs` を実行します。`tsuzuri-docs` の WebAssembly のページの `createBoundary` の説明にも、同じ規則を書きます。

## 受け入れ条件

- [ ] `host.mjs` の A の 2 つ目が `{ ok: false, trap: { reason: 'trap', site: 0 } }`、`B 0n` が `TypeError: argument 0 of 'weighted' must be a live Borrowed<BigInt64Array>`、C が 2 行とも `250000` になる。
- [ ] A の表の 5 つの形が「正しい結果」になる。`--trap-info` で build して `sites` を渡すと、外側の `trap` の `kind`・`line`・`column` が、入れ子の呼び出しの `trap` と同じになる。
- [ ] B で、getter が最後のフィールドにあるとき、固定長配列の要素にあるとき、`Borrowed` と getter の間に型付き配列の引数があるときも、同じ形の `TypeError` になる。
- [ ] C の `total(lent.view(), samples)`、import が `lent.view()` を返す呼び出し、4 要素のビューでの 2 回の呼び出し、getter がメモリを伸ばす `weighted(lent.view(), scale)` が、正しい値を返す。`TypeError` にならず、`lent` は呼び出しの後も使える。`ref [f64]` と `ref [ubyte]` を取る export に、`samples` と、ビューの上に作った `Buffer`（`Buffer.from(view.buffer, view.byteOffset, view.length)`）を渡しても、正しい値を返す。
- [ ] 今正しい動作が残る。入れ子の呼び出しが成功するときの `{ ok: true, value: 50n }`、getter の呼び出しが成功するときの `600.5`、`lent` をそのまま渡すときの `250000`（`Borrowed` は複製しない）。入れ子の呼び出しが失敗した後で import が自分の例外を投げると、外側の `call` はその例外を再送出する。
- [ ] `view()` を呼んでいない `api` では、型付き配列の引数の `buffer` を読まない。自分の `buffer` に例外を投げる getter を定義した `Float64Array` を `total` の 2 つの引数に渡しても、今と同じく和を返す。
- [ ] `tests/trap_boundary.mjs`・`tests/bindings.mjs`・`tests/wasm_threads.mjs`・`tests/bindings_threads.mjs` が、`target/debug/tsuzuri` を渡して通る。

## 対象外

- 呼び出しの前に無効になっていたビューと、`transfer` した型付き配列。今と同じく、長さ 0 の配列として渡る。
- `boundary.exports` の export を、`call` を通さずに直接呼ぶコード。
