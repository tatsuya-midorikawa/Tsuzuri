# GD32: `tsuzuri bindgen --objc` が、macOS の SDK のヘッダーの 4 つの普通の書き方で、何も生成しないか、`check` を通らないモジュールを生成する

| 項目 | 内容 |
| --- | --- |
| ID | GD32 |
| 分類 | 不具合（Objective-C のヘッダーからの生成。ヘッダーの順序、宣言し直したメンバー、セレクターの検査） |
| 優先度 | P2（`NSURLSessionConfiguration`・`NSPopUpButtonCell`・`MTLResource`・`CAMediaTimingFunction` などを一覧に書くと必ず起きる。生成か `check` の時点でエラーになり、誤ったコードは実行されない） |
| 規模 | M |
| 依存 | – |
| 後続 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 関連 | M07・M02・M24・G63 |
| 親 | [PW14](../_perfs/PW14-wave14-false-rejections-diagnostics-and-performance-defects-found-by-models.md) |
| 状態 | todo |
| 起票 | 2026-12-23（SDK の framework のクラスとプロトコルを順に生成して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64、Command Line Tools の clang 21.0.0、SDK 27.3。「進め方」1〜4 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（文書が約束している生成物にする修正） |
| 影響 | macOS のホストの `tsuzuri bindgen --objc`。ほかの `bindgen` は影響を受けない |
| 主な影響ファイル | `src/bindgen_driver.rs`, `src/bindgen_objc.rs`（`ModelBuilder`・`Namer::protocol`・`member_skip`・メンバーの出力）, `tests/bindgen_objc.rs`, `tests/bindgen_objc.mjs`, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

再現には、次のヘッダーを `fw/Mini.framework/Headers/Mini.h` に置き、`LIST` に項目を 1 行ずつ書いて、2 つのコマンドを実行します。`TSUZURI_CLANG` は設定しません。`out/Main.tz` は `def main :: unit -> i32 = \() -> 0` だけのファイルです。

```objc
#import <Foundation/Foundation.h>
NS_ASSUME_NONNULL_BEGIN
@protocol Sized <NSObject>
@property (readonly) NSUInteger byteCount;
@end
@protocol Buffer <Sized>
@property (readonly) NSUInteger byteCount;
@end

@interface Root : NSObject
- (void)setLabel:(NSString *)label;
@end
@interface Middle : Root
- (void)setLabel:(nullable NSString *)label;
@end
@interface Leaf : Middle
- (void)setLabel:(nullable NSString *)label;
@end

@interface Curve : NSObject
- (instancetype)initWithPoints:(float)a :(float)b;
@end
NS_ASSUME_NONNULL_END
```

```sh
tsuzuri bindgen --objc --framework Mini -F fw --api LIST -o out
tsuzuri check out
```

根拠の文は、すべて `docs/language/01-overview-and-declarations.md` の「Objective-C のヘッダーからの生成」のもの、行番号は HEAD `53d32133` のものです。

### A. 名前順では読めないヘッダーがある framework で、生成が失敗する

- 再現: `fw/Order.framework/Headers/Order.h` に `#import <Foundation/Foundation.h>` と `#import <Order/Item.h>`、`Item.h` に `@interface Item : NSObject` と `@end` だけを書き、`--framework Order` で `Item` を生成します。
- 実際の結果: `error[E2002]`。`Item.h` で `cannot find interface declaration for 'NSObject', superclass of 'Item'` になり、何も生成されません。SDK では、`--framework Foundation` で `NSURLSessionConfiguration` を生成すると、Security の `SecProtocolOptions.h` で `unknown type name 'sec_protocol_metadata_t'` になります。
- 期待する結果: 生成されます。「availability は依存クロージャの宣言がある header ディレクトリごとに `clang -extract-api` の symbol graph から読み」とあり、宣言を読む最初の `clang`（`#import <NAME/NAME.h>`）は成功しています。
- 原因: `src/bindgen_driver.rs` の 914〜936 行が、ディレクトリの `*.h` を全部、名前のバイト順に `clang -extract-api` へ渡します。framework のヘッダーは、umbrella（`<NAME/NAME.h>`）が読む順序でだけ正しいことがあります。umbrella が読まないヘッダーには、互いに一緒に読めないもの（OpenGL の `gl3.h` と `CGLMacro.h`）もあります。

### B. 基底のプロトコルのメンバーを宣言し直したプロトコルが、`E1001` になる

- 再現: 一覧は `@protocol Sized` と `@protocol Buffer` です。SDK では `@protocol MTLAllocation` と `@protocol MTLResource`（`allocated_size`）です。
- 実際の結果: 生成は成功し、`check` が `error[E1001]: 'byte_count' is declared more than once for 'Mini.Buffer' (its bases included)` になります。
- 期待する結果: 「派生が基底と同じセレクターを同じ型で宣言し直したものは基底の名前を使い、基底を本体ごと出すときだけ省きます」
- 同じ原因のほかの形: 必須かどうかだけを変えた宣言し直し（基底が `@optional` で派生が `@required`、その逆）も、同じ `E1001` になります。
- 原因: `src/bindgen_objc.rs` のプロトコルの出力（3885〜3904 行）は、基底が出したメンバーを調べません。省く判定の材料の `emitted`（4301〜4325 行）も、`plan.classes` だけから作ります。

### C. 途中のクラスが型を変えたメンバーを、その派生が同じ型で宣言し直すと、`E1001` になる

- 再現: 一覧は `Root`・`Middle`・`Leaf` です。SDK では `NSCell`・`NSButtonCell`・`NSPopUpButtonCell`（`set_title_2`）です。
- 実際の結果: `error[E1001]: 'set_label_2' is declared more than once for 'Mini.Leaf' (its bases included)`。`Middle` と `Leaf` だけの一覧では起きません。
- 期待する結果: B と同じ文のとおり、`Leaf` の `setLabel:` が省かれます。
- 原因: クラスの出力の `ancestor_members`（3667〜3671 行）は、祖先のメンバーを、近い基底からルートの順に `BTreeMap` へ集めます。同じセレクターは後の値で上書きされるので、`Root` の型だけが残り、`Middle` と同じ型であることが分かりません。

### D. 空の部分を持つセレクターを、`// skipped` にせずに生成する

- 再現: 一覧は `Curve` です。SDK では QuartzCore の `CAMediaTimingFunction`（`functionWithControlPoints::::`）です。
- 実際の結果: 生成は警告なしに成功し、`check` が `error[E1008]: 'initWithPoints::' is not an Objective-C selector` になります。
- 期待する結果: 「推測で別の型にマップせず、その位置に `// skipped <名前>: <理由>` を書き、そのヘッダーの位置に `W2002`（`bindgen_skipped_declaration`）を出します」
- 原因: `src/bindgen_objc.rs` の `member_skip`（3458 行）が、言語が受け付けるセレクターか（`src/objc.rs:169` の `valid_selector`）を調べません。

モデルは使っていないので、付録はありません。

## 進め方

1. A: `clang -extract-api` に、最初に一時の `bindgen.m`（`#import <NAME/NAME.h>` を並べたもの）を渡し、その後に、宣言を読む `clang` が実際に読んだヘッダーだけを、名前のバイト順で渡します。`ModelBuilder` は、ディレクトリの表 `directories` と一緒にヘッダーのパスを記録します。依存クロージャの宣言は、必ずこのヘッダーの中にあります。
   - 記録したパスとディレクトリの中のパスは、同じ形にそろえて比べます。比べ方を間違えて 1 つも一致しないと、生成は成功したまま、availability（`// macOS 14.0` の行と `@weak`）だけがなくなります。修正を試したときに起き、`tests/bindgen_objc.mjs` の `Fixture.tz.expected` との比較で見つかりました。
   - 手で試した結果: `bindgen.m` に当たるファイルを先に渡すと、Order、Foundation から読む Security、NetworkExtension、OSLog のすべてのヘッダーを読めました。OpenGL は、読んだヘッダーだけに絞ると読めました。
2. B: `emitted` に、本体を出すプロトコルのメンバーも入れます。プロトコルの出力では、基底プロトコル（間接の基底を含む）が同じセレクターを同じ署名で出していれば省きます。
   - 署名の比較に `optional` の有無を含めます。基底で `@optional`、派生で `@required` のメンバーを省くと、必須であることが失われるためです。この形は `Namer::protocol` で別の署名として扱い、`"size" size_2 :: unit -> i64` のように番号の付いた名前で出します。
   - 派生だけを一覧に書いたときも、この形のメンバーの名前は `size` から `size_2` に変わります。基底の本体を出すかどうかで名前を変えないためです。
3. C: 「出力した祖先のどれかが、同じセレクターを同じ署名で持てば省く」に変えます。`ancestor_members` の `BTreeMap` をやめ、祖先を順に調べます。
   - 最も近い祖先だけと比べる規則にはしません。`Root` と同じ型に戻した派生（今は正しく省かれる）が、新しい名前で出力されるようになるためです。
   - `catch` を移す先は、同じ署名を持つ最も遠い祖先です（4326〜4353 行）。この規則では、それより近いものがすべて省かれるので、変更は要りません。
4. D: `member_skip` に「`valid_selector` が偽なら `selector with an empty part`」を足します。文書の「生成しないもの」の一覧にも足し、`node scripts/gen-docs.mjs` を実行します。
5. 回帰テストを足します。`tests/bindgen_objc.rs` に、B・C・D と、B の `optional` の形、`Root` と同じ型に戻す形の生成結果を入れます。`tests/bindgen_objc.mjs` に、A の Order と、SDK の `NSURLSessionConfiguration`・`MTLResource`・`NSPopUpButtonCell`・`CAMediaTimingFunction` の生成と `check` を入れます。

1〜4 の修正を試すと、Mini と Order の生成物、上の SDK の 4 つの形、必須かどうかだけを変えた 2 つの形は、どれも生成と `check` に成功しました。`tests/bindgen_objc.mjs` も通りました。

## 受け入れ条件

- [ ] A: Order の `Item` と、SDK の `NSURLSessionConfiguration` が生成され、`tsuzuri check` を通る。`Item` に `API_AVAILABLE(macos(14.0))` を付けると、生成物の `Item` に `@weak` が付く。
- [ ] B: `Sized` と `Buffer`、SDK の `MTLAllocation` と `MTLResource` の生成物が `check` を通る。`Buffer` だけの一覧では、`byte_count` が今と同じに出力される。
- [ ] B: 基底で `@optional`、派生で `@required` のメンバーは、派生に必須のメンバーとして残り、`check` を通る。逆の形も `check` を通る。
- [ ] C: `Root`・`Middle`・`Leaf` と、SDK の `NSCell`・`NSButtonCell`・`NSPopUpButtonCell` の生成物が `check` を通る。`Middle` を挟んで `Root` と同じ型に戻した派生のメンバーは、今と同じに省かれる。
- [ ] D: `Curve` の生成物に `// skipped` の行があり、`W2002` が 1 つ出て、`check` を通る。`CAMediaTimingFunction` も `check` を通る。
- [ ] 今動いている生成物は変わらない: `tests/fixtures/bindgen_objc/api.txt` の生成物が、availability の行と `@weak` を含めて、`Fixture.tz.expected` と今と同じに一致する。
- [ ] `cargo nextest run --locked --test suite_ffi bindgen_objc` と `node tests/bindgen_objc.mjs target/debug/tsuzuri` が通る。

## 対象外

- 空の部分を持つセレクターを、言語が受け付けるようにすること。
- umbrella のヘッダー自体が `clang` で読めない framework。
