# GA44: 関数を呼ぶ `Drop` を持つレコードなどの宣言があるモジュールで、関数値を一時のリストのパイプライン（`[|n, n + 1|] |> List.map g |> List.sum`）に渡すと `E1013` になる

| 項目 | 内容 |
| --- | --- |
| ID | GA44 |
| 分類 | 不具合（借用検査。受理するべきプログラムを拒否する） |
| 優先度 | P2（同じ式が、モジュールにある別の宣言によって通ったり通らなかったりする。ラムダ式を直接書く、`Array` を使う、リストを先に `let` で束縛すると通る） |
| 規模 | S〜M（原因の特定を含む） |
| 依存 | [PW08](../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 後続 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 関連 | [GA29](_completed/GA29-let-bound-lambda-as-callback-fails-with-e1003.md)（実装中に見つけた） |
| 親 | [PW10](../_perfs/PW10-wave10-follow-ups-from-the-wave8-implementation-and-reviews.md) |
| 状態 | todo |
| 起票 | 2026-12-18（Wave 8（PW08）の実装とレビューの中で見つけた問題。`train/all`（Wave 8 の 8 件を統合したコンパイラ）と、Wave 8 の前のコンパイラ（`tsuzuri 2026.12.14+stable.1`）で再現を確かめた。独立レビューは未実施） |
| 承認 | 不要（受理するべきプログラムを受理する。仕様どおりの拒否だった場合は、手順 1 で記録して閉じる） |
| 影響 | 関数値を、一時のリストを左辺に持つ `List.map` のパイプラインに渡す式のうち、モジュールに特定の宣言があるもの |
| 主な影響ファイル | `src/ownership/checker_body.rs`, `tests/borrowed_records.rs`（原因の箇所は手順 1 で確かめる） |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-18、macOS Arm64。Wave 8 の前のコンパイラと、Wave 8 を統合したコンパイラの両方で同じ結果）:

```text
record Caller { f: unit -> i64 }
instance Drop<Caller> {
    fn drop c = { let _x = c.f (); () }
}
def keep :: string -> Mutex<[Caller]> -> unit = \(s: ref string) (m: ref Mutex<[Caller]>) -> { let t = ref s; Mutex.with_lock m (\b -> Array.write 0 (Caller { f: \() -> String.len t }) b) }
export def f :: i64 -> i64 = \n ->
    let g: i64 -> i64 = \v -> v * 3 + 1
    [|n, n + 1|] |> List.map g |> List.sum
f 1
// 8:5: error[E1013]: cannot keep a borrow of a temporary value in itself or in a temporary made after it: …
```

- `Caller`・`Drop<Caller>`・`keep` の宣言を消すと、同じ `f` は通り、`f 1` は `11` を返します。
- 同じモジュールでも、`List.map (\v -> v * 3 + 1)` と直接書く、`Array` を使う、`let ns = [|n, n + 1|]` と先に束縛すると通ります（GA29 の調査の結果）。
- 原因は特定していません。

## 進め方

1. 再現を小さくし、どの宣言が引き金かを確かめる。原因の箇所（借用検査の一時値の扱いか、関数値の事実の計算か）を特定する。仕様どおりの拒否だった場合は、理由を記録して閉じる。
2. 宣言の有無で結果が変わらないように直す。確認: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership borrowed_records::`。
3. 再現のプログラムと、宣言のない形をテストに足す（期待値は `f 1` の `11`）。

## 受け入れ条件

- [ ] 「現状」のプログラムが受理され、`11` を返す。
- [ ] 一時値の借用を拒否する既存のテスト（`E1013` を期待するもの）が変わらず通る。

## 対象外

- `let` に束縛したラムダ式の型推論（GA29 で完了）。
