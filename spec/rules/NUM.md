# NUM: Numerics

The rules of this area, one sentence each, with the document that states them and the conformance tests that check them (`tests/conformance/NUM/`). See `spec/README.md` for the format.

| ID | Rule | Doc | Tests | Status |
| --- | --- | --- | --- | --- |
| NUM-001 | An integer literal without a suffix and without any typing context MUST have type `i32`. | [language.md § 型とメモリ](../../docs/language.md#型とメモリ) | NUM-001-integer-literal-without-suffix | active |
| NUM-002 | Outside `@checked`, fixed-width integer `+` MUST wrap modulo 2^width. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-002-integer-must-wrap-modulo | active |
| NUM-003 | Outside `@checked`, fixed-width integer `-` MUST wrap modulo 2^width. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-003-integer-must-wrap-modulo | active |
| NUM-004 | Outside `@checked`, fixed-width integer `*` MUST wrap modulo 2^width. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-004-integer-must-wrap-modulo | active |
| NUM-005 | Outside `@checked`, unary minus of the minimum value of a fixed-width signed integer MUST wrap to the same value. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-005-unary-minus-of-minimum | active |
| NUM-006 | Integer `/` MUST truncate toward zero. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-006-integer-must-truncate-toward | active |
| NUM-007 | Integer `%` MUST take the sign of the dividend. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-007-integer-must-take-sign | active |
| NUM-008 | Integer division by zero MUST trap. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-008-integer-division-by-zero | active |
| NUM-009 | Signed integer division of the minimum value by -1 MUST trap. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-009-signed-integer-division-of | active |
| NUM-010 | Signed integer remainder of the minimum value by -1 MUST trap. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-010-signed-integer-remainder-of | active |
| NUM-011 | A shift count MUST be masked with `bit_width - 1`. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-011-shift-count-must-be | active |
| NUM-012 | `>>>` MUST be an arithmetic shift on signed integers and a logical shift on unsigned integers. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-012-must-be-arithmetic-shift | active |
| NUM-013 | `**` MUST be right-associative. | [language.md § 式と評価順序](../../docs/language.md#式と評価順序) | NUM-013-must-be-right-associative | active |
| NUM-014 | Unary minus MUST bind tighter than `**`, so `-2 ** 2` is `(-2) ** 2`. | [language.md § 式と評価順序](../../docs/language.md#式と評価順序) | NUM-014-unary-minus-must-bind | active |
| NUM-015 | An integer `**` with a negative exponent MUST trap. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-015-integer-with-negative-exponent | active |
| NUM-016 | The bitwise operators `&&&`, `\|\|\|`, `^^^` and `~~~` MUST work on the bits of the operand type. | [language.md § 式と評価順序](../../docs/language.md#式と評価順序) | NUM-016-bitwise-operators-and-must | active |
| NUM-017 | There MUST be no implicit conversion between integer types of different widths. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-017-there-must-be-no | active |
| NUM-018 | Narrowing integer `as` MUST keep the low bits. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-018-narrowing-integer-as-must | active |
| NUM-019 | Widening integer `as` MUST sign-extend signed values and zero-extend unsigned values. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-019-widening-integer-as-must | active |
| NUM-020 | Float to integer `as` MUST truncate toward zero. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-020-float-to-integer-as | active |
| NUM-021 | Float to integer `as` MUST saturate at the minimum and maximum of the target type. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-021-float-to-integer-as | active |
| NUM-022 | A NaN converted to an integer by `as` MUST become 0. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-022-nan-converted-to-integer | active |
| NUM-023 | Float division by zero MUST NOT trap; it MUST yield an infinity or NaN. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-023-float-division-by-zero | active |
| NUM-024 | Every ordering and equality comparison with a NaN operand MUST be false, except `!=`, which MUST be true. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-024-every-ordering-and-equality | active |
| NUM-025 | Negative zero MUST compare equal to zero and MUST keep its sign through division. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-025-negative-zero-must-compare | active |
| NUM-026 | `f64` arithmetic MUST be IEEE 754 round-to-nearest-even without fused or reassociated operations. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-026-f64-arithmetic-must-be | active |
| NUM-027 | Integer to float `as` MUST round to nearest, ties to even. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-027-integer-to-float-as | active |
| NUM-028 | `f32` arithmetic MUST round to `f32` after each operation, without an `f64` intermediate. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-028-f32-arithmetic-must-round | active |
| NUM-029 | An integer `+` inside `@checked` MUST raise `OverflowException` on overflow instead of wrapping. | [language.md § 検査付き算術と例外](../../docs/language.md#検査付き算術と例外) | NUM-029-integer-inside-checked-must | active |
| NUM-030 | In edition 2026, a short suffix MUST fix the literal type: `l` is `i64`, `y` is `i8`, and `u` is `i32u`. | - | - | retired |
| NUM-031 | A decimal fixed-point literal with nonzero digits finer than `10^-S` MUST be rejected at compile time. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-031-fixed-point-inexact-literal | active |
| NUM-032 | Decimal fixed-point `+` and `-` MUST compute exact scaled sums and differences without binary floating-point rounding. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-032-fixed-point-exact-add-sub | active |
| NUM-033 | Decimal fixed-point `*` and `/` MUST round to nearest with ties to even over a double-width intermediate, and `Fixed.mul_exact` and `Fixed.div_exact` MUST return `None` when inexact. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-033-fixed-point-wide-mul-div | active |
| NUM-034 | Fixed-width rational `r64` and `r128` arithmetic MUST represent finite decimal literals and repeating-decimal quotients without rounding error. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-034-rational-exact-repeating-fractions | active |
| NUM-035 | Lazy reduction on `r64` and `r128` MUST NOT affect equality, ordering, hashing, formatting, or canonical `Rational.num` and `Rational.den` results. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-035-rational-lazy-reduction-transparency | active |
| NUM-036 | Rational literals outside the symmetric bound `2^(W-1) - 1` MUST be rejected at compile time, and `@checked` rational overflow MUST raise `OverflowException`. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-036-rational-symmetric-range-and-checked | active |
| NUM-037 | An explicit numeric suffix (short suffix such as `il`, `y`, `u`, or `m`, or type-name suffix such as `i64`, `i8`, `i32u`, or `d64`) MUST fix the literal type. | [language.md § 数値仕様](../../docs/language.md#数値仕様) | NUM-037-suffix-must-fix-literal | active |

