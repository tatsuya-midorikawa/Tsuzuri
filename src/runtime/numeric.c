/* Portable round-to-nearest, ties-to-even arithmetic. No host floating-point
   operations are used, including for binary128 and BID decimal encodings. */
typedef unsigned int u32;
typedef unsigned long long u64;
typedef unsigned __int128 u128;

#include "numeric_tables.h"

/* Enough for exact alignment of the most widely separated decimal128 values. */
#define LIMBS 1400
typedef struct { int n; u32 w[LIMBS]; } tzrt_big;
typedef struct { int base, precision, minimum, maximum, fraction, bias, width, integer, sign; } tzrt_format;
typedef struct { tzrt_big coefficient; int exponent, negative, special; } tzrt_number;

static tzrt_big small(u128 value) {
    tzrt_big result = {0};
    while (value) {
        result.w[result.n++] = (u32)value;
        value >>= 32;
    }
    return result;
}
static void normalize(tzrt_big *a) {
    while (a->n && !a->w[a->n - 1]) --a->n;
}
static int compare(const tzrt_big *a, const tzrt_big *b) {
    if (a->n != b->n) return a->n < b->n ? -1 : 1;
    for (int i = a->n; i--;) {
        if (a->w[i] != b->w[i]) return a->w[i] < b->w[i] ? -1 : 1;
    }
    return 0;
}
static int bits(const tzrt_big *a) {
    return a->n ? (a->n - 1) * 32 + 32 - __builtin_clz(a->w[a->n - 1]) : 0;
}
static void shift(tzrt_big *a, int count) {
    if (!a->n || !count) return;
    int words = count / 32, rest = count % 32, n = a->n;
    if (n + words + 1 > LIMBS) __builtin_trap();
    for (int i = n; i--;) a->w[i + words] = a->w[i];
    for (int i = 0; i < words; ++i) a->w[i] = 0;
    a->n += words;
    u64 carry = 0;
    for (int i = words; i < a->n; ++i) {
        u64 value = ((u64)a->w[i] << rest) | carry;
        a->w[i] = (u32)value;
        carry = value >> 32;
    }
    if (carry) a->w[a->n++] = (u32)carry;
}
static void shift_down(tzrt_big *a) {
    u32 carry = 0;
    for (int i = a->n; i--;) {
        u32 word = a->w[i];
        a->w[i] = (word >> 1) | carry;
        carry = word << 31;
    }
    normalize(a);
}
static void multiply_small(tzrt_big *a, u32 b) {
    u64 carry = 0;
    for (int i = 0; i < a->n; ++i) {
        u64 value = (u64)a->w[i] * b + carry;
        a->w[i] = (u32)value;
        carry = value >> 32;
    }
    if (carry) {
        if (a->n == LIMBS) __builtin_trap();
        a->w[a->n++] = (u32)carry;
    }
}
static void power(tzrt_big *a, int base, int exponent) {
    if (base == 2) { shift(a, exponent); return; }
    while (exponent >= 9) { multiply_small(a, 1000000000); exponent -= 9; }
    while (exponent-- > 0) multiply_small(a, 10);
}
static void add(tzrt_big *a, const tzrt_big *b) {
    int old = a->n;
    if (a->n < b->n) a->n = b->n;
    u64 carry = 0;
    for (int i = 0; i < a->n; ++i) {
        u64 value = (i < old ? (u64)a->w[i] : 0) + (i < b->n ? b->w[i] : 0) + carry;
        a->w[i] = (u32)value;
        carry = value >> 32;
    }
    if (carry) {
        if (a->n == LIMBS) __builtin_trap();
        a->w[a->n++] = (u32)carry;
    }
}
static void subtract(tzrt_big *a, const tzrt_big *b) {
    u64 borrow = 0;
    for (int i = 0; i < a->n; ++i) {
        u64 sub = (i < b->n ? (u64)b->w[i] : 0) + borrow;
        u32 word = a->w[i];
        a->w[i] = (u32)((u64)word - sub);
        borrow = (u64)word < sub;
    }
    normalize(a);
}
static tzrt_big multiply(const tzrt_big *a, const tzrt_big *b) {
    tzrt_big result = {0};
    if (a->n + b->n > LIMBS) __builtin_trap();
    result.n = a->n + b->n;
    for (int i = 0; i < a->n; ++i) {
        u64 carry = 0;
        for (int j = 0; j < b->n; ++j) {
            u64 value = (u64)a->w[i] * b->w[j] + result.w[i + j] + carry;
            result.w[i + j] = (u32)value;
            carry = value >> 32;
        }
        result.w[i + b->n] = (u32)carry;
    }
    normalize(&result);
    return result;
}
static tzrt_big divide(tzrt_big *remainder, const tzrt_big *denominator) {
    tzrt_big quotient = {0}, divisor = *denominator;
    if (!denominator->n) __builtin_trap();
    int distance = bits(remainder) - bits(denominator);
    if (distance < 0) return quotient;
    shift(&divisor, distance);
    quotient.n = distance / 32 + 1;
    for (int i = distance; i >= 0; --i) {
        if (compare(remainder, &divisor) >= 0) {
            subtract(remainder, &divisor);
            quotient.w[i / 32] |= (u32)1 << (i % 32);
        }
        shift_down(&divisor);
    }
    normalize(&quotient);
    return quotient;
}
static u32 divide_small(tzrt_big *a, u32 divisor) {
    u64 remainder = 0;
    for (int i = a->n; i--;) {
        u64 value = (remainder << 32) | a->w[i];
        a->w[i] = (u32)(value / divisor);
        remainder = value % divisor;
    }
    normalize(a);
    return (u32)remainder;
}
static u32 divide_u128_small(u128 *value, u32 divisor) {
    u32 words[4] = {(u32)*value, (u32)(*value >> 32), (u32)(*value >> 64), (u32)(*value >> 96)};
    u64 remainder = 0;
    for (int i = 3; i >= 0; --i) {
        u64 current = (remainder << 32) | words[i];
        words[i] = (u32)(current / divisor);
        remainder = current % divisor;
    }
    *value = ((u128)words[3] << 96) | ((u128)words[2] << 64) | ((u128)words[1] << 32) | words[0];
    return (u32)remainder;
}
static u128 narrow(const tzrt_big *a) {
    if (a->n > 4) __builtin_trap();
    u128 value = 0;
    for (int i = a->n; i--;) value = (value << 32) | a->w[i];
    return value;
}
static tzrt_format format(int kind) {
    switch (kind) {
        case 0: return (tzrt_format){2, 11, -24, 5, 10, 15, 16, 0, 1};
        case 1: return (tzrt_format){2, 24, -149, 104, 23, 127, 32, 0, 1};
        case 2: return (tzrt_format){2, 53, -1074, 971, 52, 1023, 64, 0, 1};
        case 3: return (tzrt_format){2, 113, -16494, 16271, 112, 16383, 128, 0, 1};
        case 4: return (tzrt_format){10, 7, -101, 90, 23, 101, 32, 0, 1};
        case 5: return (tzrt_format){10, 16, -398, 369, 53, 398, 64, 0, 1};
        case 6: return (tzrt_format){10, 34, -6176, 6111, 113, 6176, 128, 0, 1};
        default: {
            int width = 8 << ((kind - 16) & 7);
            return (tzrt_format){2, width, 0, 0, 0, 0, width, 1, kind < 24};
        }
    }
}
static u128 mask(int count) { return count == 128 ? ~(u128)0 : ((u128)1 << count) - 1; }
static u128 load(const unsigned char *p, int width) {
#if __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
    switch (width) {
        case 8: return *p;
        case 16: {
            unsigned short raw;
            __builtin_memcpy(&raw, p, sizeof(raw));
            return raw;
        }
        case 32: {
            u32 raw;
            __builtin_memcpy(&raw, p, sizeof(raw));
            return raw;
        }
        case 64: {
            u64 raw;
            __builtin_memcpy(&raw, p, sizeof(raw));
            return raw;
        }
        case 128: {
            u128 raw;
            __builtin_memcpy(&raw, p, sizeof(raw));
            return raw;
        }
    }
#endif
    u128 value = 0;
    for (int i = width / 8; i--;) value = (value << 8) | p[i];
    return value;
}
static void store(unsigned char *p, u128 value, int width) {
#if __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
    switch (width) {
        case 8: *p = (unsigned char)value; return;
        case 16: {
            unsigned short raw = (unsigned short)value;
            __builtin_memcpy(p, &raw, sizeof(raw));
            return;
        }
        case 32: {
            u32 raw = (u32)value;
            __builtin_memcpy(p, &raw, sizeof(raw));
            return;
        }
        case 64: {
            u64 raw = (u64)value;
            __builtin_memcpy(p, &raw, sizeof(raw));
            return;
        }
        case 128: __builtin_memcpy(p, &value, sizeof(value)); return;
    }
#endif
    for (int i = 0; i < width / 8; ++i) { p[i] = (unsigned char)value; value >>= 8; }
}
static tzrt_number decode(const unsigned char *p, tzrt_format f) {
    u128 raw = load(p, f.width);
    tzrt_number result = {0};
    result.negative = (int)(raw >> (f.width - 1));
    if (f.integer) {
        result.negative &= f.sign;
        result.coefficient = small(result.negative ? (-raw & mask(f.width)) : raw);
        return result;
    }
    raw &= mask(f.width - 1);
    if (f.base == 2) {
        int exponent = (int)(raw >> f.fraction);
        u128 coefficient = raw & mask(f.fraction);
        if (exponent == f.bias * 2 + 1) {
            result.special = coefficient ? 2 : 1;
        } else {
            result.exponent = exponent ? exponent - f.bias - f.fraction : f.minimum;
            result.coefficient = small(coefficient | (exponent ? (u128)1 << f.fraction : 0));
        }
    } else {
        int combination = (int)(raw >> (f.width - 6));
        if (combination >= 30) {
            result.special = combination == 30 ? 1 : 2;
        } else {
            u128 coefficient;
            int exponent;
            if ((raw >> (f.width - 3)) == 3 && f.width != 128) {
                exponent = (int)((raw >> (f.fraction - 2)) & mask(f.width - f.fraction - 1));
                coefficient = (raw & mask(f.fraction - 2)) | ((u128)1 << f.fraction);
            } else {
                exponent = (int)(raw >> f.fraction);
                coefficient = raw & mask(f.fraction);
            }
            result.coefficient = small(coefficient);
            tzrt_big limit = small(1);
            power(&limit, 10, f.precision);
            if (compare(&result.coefficient, &limit) >= 0 || (f.width == 128 && (raw >> 125) == 3)) result.coefficient = small(0);
            result.exponent = exponent - f.bias;
        }
    }
    return result;
}
static int compare_power(const tzrt_big *n, const tzrt_big *d, int base, int exponent) {
    tzrt_big scaled = exponent >= 0 ? *d : *n;
    power(&scaled, base, exponent >= 0 ? exponent : -exponent);
    return exponent >= 0 ? compare(n, &scaled) : compare(&scaled, d);
}
static int magnitude(const tzrt_big *n, const tzrt_big *d, int base) {
    int exponent = bits(n) - bits(d);
    if (base == 10) exponent = exponent * 30103 / 100000;
    while (compare_power(n, d, base, exponent) < 0) --exponent;
    while (compare_power(n, d, base, exponent + 1) >= 0) ++exponent;
    return exponent;
}
static tzrt_big rounded(const tzrt_big *n, const tzrt_big *d, int base, int scale) {
    tzrt_big numerator = *n, denominator = *d;
    if (scale >= 0) power(&numerator, base, scale);
    else power(&denominator, base, -scale);
    tzrt_big result = divide(&numerator, &denominator);
    multiply_small(&numerator, 2);
    int order = compare(&numerator, &denominator);
    if (order > 0 || (order == 0 && result.n && (result.w[0] & 1))) {
        tzrt_big one = small(1);
        add(&result, &one);
    }
    return result;
}
static u128 special(tzrt_format f, int kind, int negative) {
    u128 value = (u128)negative << (f.width - 1);
    if (f.base == 2) {
        value |= (u128)(f.bias * 2 + 1) << f.fraction;
        if (kind == 2) value |= (u128)1 << (f.fraction - 1);
    } else {
        value |= (u128)(kind == 2 ? 31 : 30) << (f.width - 6);
    }
    return value;
}
static u128 pack(const tzrt_big *n, const tzrt_big *d, int exponent, int negative, tzrt_format f) {
    u128 sign = (u128)negative << (f.width - 1);
    if (!n->n) {
        int quantum = exponent < f.minimum ? f.minimum : exponent > f.maximum ? f.maximum : exponent;
        return sign | (f.base == 10 ? (u128)(quantum + f.bias) << f.fraction : 0);
    }
    int quantum = magnitude(n, d, f.base) + exponent - (f.precision - 1);
    if (quantum < f.minimum) quantum = f.minimum;
    if (quantum > f.maximum) return special(f, 1, negative);
    tzrt_big coefficient = rounded(n, d, f.base, exponent - quantum);
    tzrt_big limit = small(1);
    power(&limit, f.base, f.precision);
    if (compare(&coefficient, &limit) >= 0) {
        divide_small(&coefficient, f.base);
        if (++quantum > f.maximum) return special(f, 1, negative);
    }
    if (f.base == 10) {
        while (quantum < exponent && quantum < f.maximum && coefficient.n) {
            tzrt_big shortened = coefficient;
            if (divide_small(&shortened, 10)) break;
            coefficient = shortened;
            ++quantum;
        }
    }
    u128 value = narrow(&coefficient);
    if (f.base == 2) {
        int encoded = value >> f.fraction ? quantum + f.fraction + f.bias : 0;
        return sign | ((u128)encoded << f.fraction) | (value & mask(f.fraction));
    }
    int encoded = quantum + f.bias;
    if (f.width != 128 && value >> f.fraction) {
        return sign | ((u128)3 << (f.width - 3)) | ((u128)encoded << (f.fraction - 2)) | (value & mask(f.fraction - 2));
    }
    return sign | ((u128)encoded << f.fraction) | value;
}

__attribute__((visibility("hidden")))
void tsuzuri_soft_op(unsigned char *out, const unsigned char *left, const unsigned char *right, int kind, int op) {
    tzrt_format f = format(kind);
    tzrt_number a = decode(left, f), b = decode(right, f);
    if (op == 1) b.negative ^= 1;
    int negative = op < 2 ? a.negative : a.negative ^ b.negative;
    int exceptional = 0;
    if (a.special == 2 || b.special == 2) exceptional = 2;
    else if (op < 2 && (a.special || b.special)) {
        exceptional = a.special && b.special && a.negative != b.negative ? 2 : 1;
        negative = a.special ? a.negative : b.negative;
    } else if (op == 2 && (a.special || b.special)) {
        exceptional = (!a.special && !a.coefficient.n) || (!b.special && !b.coefficient.n) ? 2 : 1;
    } else if (op == 3) {
        if (a.special && b.special) exceptional = 2;
        else if (a.special) exceptional = 1;
        else if (b.special) { a.coefficient = small(0); b.coefficient = small(1); }
        else if (!b.coefficient.n) exceptional = a.coefficient.n ? 1 : 2;
    }
    if (exceptional) { store(out, special(f, exceptional, negative), f.width); return; }
    tzrt_big numerator = a.coefficient, denominator = small(1);
    int exponent;
    if (op < 2) {
        exponent = a.exponent < b.exponent ? a.exponent : b.exponent;
        power(&numerator, f.base, a.exponent - exponent);
        power(&b.coefficient, f.base, b.exponent - exponent);
        if (a.negative == b.negative) add(&numerator, &b.coefficient);
        else {
            int order = compare(&numerator, &b.coefficient);
            if (order >= 0) subtract(&numerator, &b.coefficient);
            else { subtract(&b.coefficient, &numerator); numerator = b.coefficient; negative = b.negative; }
            if (!numerator.n) negative = 0;
        }
    } else if (op == 2) {
        numerator = multiply(&a.coefficient, &b.coefficient);
        exponent = a.exponent + b.exponent;
    } else {
        denominator = b.coefficient;
        exponent = a.exponent - b.exponent;
    }
    store(out, pack(&numerator, &denominator, exponent, negative, f), f.width);
}

__attribute__((visibility("hidden")))
void tsuzuri_soft_fma(unsigned char *out, const unsigned char *left, const unsigned char *right, const unsigned char *addend, int kind) {
    tzrt_format descriptor = format(kind);
    tzrt_number first = decode(left, descriptor);
    tzrt_number second = decode(right, descriptor);
    tzrt_number last = decode(addend, descriptor);
    int negative = first.negative ^ second.negative;
    int exceptional = 0;
    if (first.special == 2 || second.special == 2 || last.special == 2) exceptional = 2;
    else if (first.special || second.special) {
        if ((!first.special && !first.coefficient.n) || (!second.special && !second.coefficient.n)) exceptional = 2;
        else if (last.special && last.negative != negative) exceptional = 2;
        else exceptional = 1;
    } else if (last.special) { exceptional = 1; negative = last.negative; }
    if (exceptional) { store(out, special(descriptor, exceptional, negative), descriptor.width); return; }
    tzrt_big product = multiply(&first.coefficient, &second.coefficient);
    tzrt_big one = small(1);
    int exponent = first.exponent + second.exponent;
    if (!product.n && !last.coefficient.n) {
        if (negative != last.negative) negative = 0;
        if (last.exponent < exponent) exponent = last.exponent;
        store(out, pack(&product, &one, exponent, negative, descriptor), descriptor.width);
        return;
    }
    if (!product.n) { store(out, pack(&last.coefficient, &one, last.exponent, last.negative, descriptor), descriptor.width); return; }
    if (!last.coefficient.n) { store(out, pack(&product, &one, exponent, negative, descriptor), descriptor.width); return; }
     /* Product and addend have at most 2p and p digits. Beyond this gap the
         smaller nonzero term can only break a rounding tie; retain its sign
         as a sticky digit without aligning the full exponent range. */
     int guard_digits = 3 * descriptor.precision + 8;
    if (exponent - last.exponent > guard_digits) {
        last.coefficient = small(1);
        last.exponent = exponent - guard_digits;
    } else if (last.exponent - exponent > guard_digits) {
        product = small(1);
        exponent = last.exponent - guard_digits;
    }
    int common = exponent < last.exponent ? exponent : last.exponent;
    power(&product, descriptor.base, exponent - common);
    power(&last.coefficient, descriptor.base, last.exponent - common);
    if (negative == last.negative) add(&product, &last.coefficient);
    else {
        int order = compare(&product, &last.coefficient);
        if (order >= 0) subtract(&product, &last.coefficient);
        else { subtract(&last.coefficient, &product); product = last.coefficient; negative = last.negative; }
        if (!product.n) negative = 0;
    }
    store(out, pack(&product, &one, common, negative, descriptor), descriptor.width);
}

__attribute__((visibility("hidden")))
int tsuzuri_soft_cmp(const unsigned char *left, const unsigned char *right, int kind) {
    tzrt_format f = format(kind);
    tzrt_number a = decode(left, f), b = decode(right, f);
    if (a.special == 2 || b.special == 2) return 2;
    if (!a.special && !b.special && !a.coefficient.n && !b.coefficient.n) return 0;
    if (a.negative != b.negative) return a.negative ? -1 : 1;
    int order;
    if (a.special || b.special) order = (a.special > b.special) - (a.special < b.special);
    else {
        int exponent = a.exponent < b.exponent ? a.exponent : b.exponent;
        power(&a.coefficient, f.base, a.exponent - exponent);
        power(&b.coefficient, f.base, b.exponent - exponent);
        order = compare(&a.coefficient, &b.coefficient);
    }
    return a.negative ? -order : order;
}

__attribute__((visibility("hidden")))
void tsuzuri_soft_hash_canonical(unsigned char *out, const unsigned char *input, int kind) {
    tzrt_format descriptor = format(kind);
    tzrt_number value = decode(input, descriptor);
    if (value.special) {
        store(out, special(descriptor, value.special, value.special == 2 ? 0 : value.negative), descriptor.width);
        return;
    }
    u128 coefficient = narrow(&value.coefficient);
    if (!coefficient) {
        store(out, (u128)descriptor.bias << descriptor.fraction, descriptor.width);
        return;
    }
    while (value.exponent < descriptor.maximum && coefficient % 10 == 0) {
        coefficient /= 10;
        ++value.exponent;
    }
    u128 encoded = (u128)value.negative << (descriptor.width - 1);
    int exponent = value.exponent + descriptor.bias;
    if (descriptor.width != 128 && coefficient >> descriptor.fraction) {
        encoded |= ((u128)3 << (descriptor.width - 3)) | ((u128)exponent << (descriptor.fraction - 2)) | (coefficient & mask(descriptor.fraction - 2));
    } else {
        encoded |= ((u128)exponent << descriptor.fraction) | coefficient;
    }
    store(out, encoded, descriptor.width);
}

__attribute__((visibility("hidden")))
void tsuzuri_soft_math_unary(unsigned char *out, const unsigned char *input, int kind, int operation) {
    tzrt_format descriptor = format(kind);
    tzrt_number value = decode(input, descriptor);
    u128 raw = load(input, descriptor.width);
    if (value.special == 2 || (value.special == 1 && (operation != 0 || !value.negative)) || (!value.special && !value.coefficient.n)) {
        store(out, raw, descriptor.width);
        return;
    }
    if (operation == 0) {
        if (value.negative) {
            store(out, special(descriptor, 2, 0), descriptor.width);
            return;
        }
        tzrt_big one = small(1);
        int exponent = magnitude(&value.coefficient, &one, descriptor.base) + value.exponent;
        int quantum = (exponent >= 0 ? exponent / 2 : (exponent - 1) / 2) - descriptor.precision + 1;
        if (quantum < descriptor.minimum) quantum = descriptor.minimum;
        int scale = value.exponent - 2 * quantum;
        tzrt_big numerator = value.coefficient, denominator = one;
        if (scale >= 0) power(&numerator, descriptor.base, scale);
        else power(&denominator, descriptor.base, -scale);
        u128 lower = 0, upper = 1;
        for (int digit = 0; digit < descriptor.precision; ++digit) upper *= (u32)descriptor.base;
        while (upper - lower > 1) {
            u128 middle = lower + (upper - lower) / 2;
            tzrt_big candidate = small(middle);
            tzrt_big square = multiply(&candidate, &candidate);
            square = multiply(&square, &denominator);
            if (compare(&square, &numerator) <= 0) lower = middle;
            else upper = middle;
        }
        tzrt_big midpoint = small(2 * lower + 1);
        midpoint = multiply(&midpoint, &midpoint);
        midpoint = multiply(&midpoint, &denominator);
        multiply_small(&numerator, 4);
        int order = compare(&numerator, &midpoint);
        if (order > 0 || (order == 0 && (lower & 1))) ++lower;
        tzrt_big coefficient = small(lower);
        store(out, pack(&coefficient, &one, quantum, 0, descriptor), descriptor.width);
        return;
    }
    if (value.exponent >= 0) { store(out, raw, descriptor.width); return; }
    tzrt_big denominator = small(1), remainder = value.coefficient;
    power(&denominator, descriptor.base, -value.exponent);
    tzrt_big integral = divide(&remainder, &denominator);
    if (!remainder.n) { store(out, raw, descriptor.width); return; }
    int increment = (operation == 1 && value.negative) || (operation == 2 && !value.negative);
    if (operation == 4 || operation == 5) {
        multiply_small(&remainder, 2);
        int order = compare(&remainder, &denominator);
        increment = order > 0 || (order == 0 && (operation == 4 || (integral.n && (integral.w[0] & 1))));
    }
    tzrt_big one = small(1);
    if (increment) add(&integral, &one);
    store(out, pack(&integral, &one, 0, value.negative, descriptor), descriptor.width);
}

__attribute__((visibility("hidden")))
void tsuzuri_soft_math_binary(unsigned char *out, const unsigned char *left, const unsigned char *right, int kind, int maximum) {
    tzrt_format descriptor = format(kind);
    tzrt_number first = decode(left, descriptor), second = decode(right, descriptor);
    if (first.special == 2 || second.special == 2) { store(out, special(descriptor, 2, 0), descriptor.width); return; }
    if (!first.special && !second.special && !first.coefficient.n && !second.coefficient.n) {
        int negative = maximum ? first.negative && second.negative : first.negative || second.negative;
        u128 raw = load(left, descriptor.width) & mask(descriptor.width - 1);
        store(out, raw | ((u128)negative << (descriptor.width - 1)), descriptor.width);
        return;
    }
    int order = tsuzuri_soft_cmp(left, right, kind);
    store(out, load((maximum ? order >= 0 : order <= 0) ? left : right, descriptor.width), descriptor.width);
}

__attribute__((visibility("hidden")))
void tsuzuri_soft_cast(unsigned char *out, const unsigned char *input, int from, int to) {
    tzrt_format source = format(from), target = format(to);
    tzrt_number value = decode(input, source);
    if (target.integer) {
        u128 maximum = mask(target.width - target.sign);
        if (target.sign && value.negative) maximum += 1;
        if ((!target.sign && value.negative) || value.special == 2) maximum = 0;
        if (value.special) { store(out, value.negative ? -maximum : maximum, target.width); return; }
        tzrt_big numerator = value.coefficient, denominator = small(1), limit = small(maximum);
        if (value.exponent >= 0) power(&numerator, source.base, value.exponent);
        else power(&denominator, source.base, -value.exponent);
        limit = multiply(&limit, &denominator);
        u128 result;
        if (compare(&numerator, &limit) >= 0) result = maximum;
        else { tzrt_big quotient = divide(&numerator, &denominator); result = narrow(&quotient); }
        store(out, value.negative ? -result : result, target.width);
        return;
    }
    if (value.special) { store(out, special(target, value.special, value.negative), target.width); return; }
    tzrt_big denominator = small(1);
    if (source.base != target.base) {
        if (value.exponent >= 0) power(&value.coefficient, source.base, value.exponent);
        else power(&denominator, source.base, -value.exponent);
        value.exponent = 0;
    }
    store(out, pack(&value.coefficient, &denominator, value.exponent, value.negative, target), target.width);
}

static int unsigned_text(char *out, u32 value) {
    char reversed[12];
    int count = 0;
    do { reversed[count++] = (char)('0' + value % 10); value /= 10; } while (value);
    for (int i = 0; i < count; ++i) out[i] = reversed[count - i - 1];
    return count;
}

/* Dragon4: generate digits until the remainder enters a rounding boundary.
   Powers of two (except the smallest normal) have a closer lower neighbor. */
static void shortest(tzrt_number *value, tzrt_format f) {
    u128 significand = narrow(&value->coefficient);
    int closed = !(significand & 1);
    tzrt_big numerator = small(significand << 2), denominator = small(4);
    tzrt_big lower = small(significand == ((u128)1 << f.fraction) && value->exponent > f.minimum ? 1 : 2);
    tzrt_big upper = small(2);
    if (value->exponent >= 0) {
        shift(&numerator, value->exponent);
        shift(&lower, value->exponent);
        shift(&upper, value->exponent);
    } else shift(&denominator, -value->exponent);
    int exponent = magnitude(&numerator, &denominator, 10);
    if (exponent >= 0) power(&denominator, 10, exponent);
    else {
        power(&numerator, 10, -exponent);
        power(&lower, 10, -exponent);
        power(&upper, 10, -exponent);
    }
    u128 coefficient = 0;
    for (int digits = 1; ; ++digits) {
        u32 digit = 0;
        while (compare(&numerator, &denominator) >= 0) {
            subtract(&numerator, &denominator);
            ++digit;
        }
        coefficient = coefficient * 10 + digit;
        int low_order = compare(&numerator, &lower);
        tzrt_big gap = denominator;
        subtract(&gap, &numerator);
        int high_order = compare(&gap, &upper);
        int low = low_order < 0 || (closed && !low_order);
        int high = high_order < 0 || (closed && !high_order);
        if (low || high) {
            multiply_small(&numerator, 2);
            int nearest = compare(&numerator, &denominator);
            if (high && (!low || nearest > 0 || (!nearest && (coefficient & 1)))) ++coefficient;
            value->coefficient = small(coefficient);
            value->exponent = exponent - digits + 1;
            return;
        }
        multiply_small(&numerator, 10);
        multiply_small(&lower, 10);
        multiply_small(&upper, 10);
    }
}

static __attribute__((noinline)) int format_float(char *out, const unsigned char *input, tzrt_format f);
static int layout_decimal(char *out, int length, const char *digits, int count, int quantum);
static __attribute__((noinline)) int format_binary_fast(char *out, const unsigned char *input, int kind);

/* The caller supplies 128 bytes. No locale, host FP, or allocation is used. */
__attribute__((visibility("hidden")))
int tsuzuri_soft_format(char *out, const unsigned char *input, int kind) {
    tzrt_format f = format(kind);
    if (f.integer) {
        u128 value = load(input, f.width);
        int negative = f.sign && (value >> (f.width - 1));
        if (negative) value = -value & mask(f.width);
        char digits[40];
        int count = 0, length = 0;
        while (value >> 64) {
            u32 pair = divide_u128_small(&value, 100);
            digits[count++] = (char)('0' + pair % 10);
            digits[count++] = (char)('0' + pair / 10);
        }
        u64 remaining = (u64)value;
        while (remaining >= 100) {
            u32 pair = (u32)(remaining % 100);
            digits[count++] = (char)('0' + pair % 10);
            digits[count++] = (char)('0' + pair / 10);
            remaining /= 100;
        }
        if (remaining >= 10) {
            digits[count++] = (char)('0' + (u32)remaining % 10);
            digits[count++] = (char)('0' + (u32)remaining / 10);
        } else digits[count++] = (char)('0' + remaining);
        if (negative) out[length++] = '-';
        while (count) out[length++] = digits[--count];
        return length;
    }
    if (f.base == 2) {
        u128 raw = load(input, f.width);
        if (!(raw & mask(f.width - 1))) {
            int length = 0;
            if (raw) out[length++] = '-';
            out[length++] = '0';
            return length;
        }
    }
    if (kind == 1 || kind == 2) return format_binary_fast(out, input, kind);
    return format_float(out, input, f);
}

static __attribute__((noinline)) int format_float(char *out, const unsigned char *input, tzrt_format f) {
    tzrt_number value = decode(input, f);
    int length = 0;
    if (value.negative && value.special != 2) out[length++] = '-';
    if (value.special) {
        const char *text = value.special == 2 ? "nan" : "inf";
        for (int i = 0; i < 3; ++i) out[length++] = text[i];
        return length;
    }
    if (!value.coefficient.n) { out[length++] = '0'; return length; }
    if (f.base == 2) shortest(&value, f);
    char digits[48];
    int count = 0;
    do { digits[count++] = (char)('0' + divide_small(&value.coefficient, 10)); } while (value.coefficient.n);
    return layout_decimal(out, length, digits, count, value.exponent);
}

static int layout_decimal(char *out, int length, const char *digits, int count, int quantum) {
    int first = 0;
    while (first + 1 < count && digits[first] == '0') { ++first; ++quantum; }
    int significant = count - first;
    int exponent = quantum + significant - 1;
    if (exponent >= -6 && exponent < significant + 6) {
        int point = significant + quantum;
        if (point <= 0) {
            out[length++] = '0'; out[length++] = '.';
            for (int i = 0; i < -point; ++i) out[length++] = '0';
        }
        for (int i = count - 1; i >= first; --i) {
            out[length++] = digits[i];
            if (--point == 0 && i > first) out[length++] = '.';
        }
        while (point-- > 0) out[length++] = '0';
    } else {
        out[length++] = digits[count - 1];
        if (significant > 1) out[length++] = '.';
        for (int i = count - 2; i >= first; --i) out[length++] = digits[i];
        out[length++] = 'e';
        out[length++] = exponent < 0 ? '-' : '+';
        length += unsigned_text(out + length, (u32)(exponent < 0 ? -exponent : exponent));
    }
    return length;
}

static inline int flog10pow2(int q) {
    return (int)(((long long)q * 661971961083LL) >> 41);
}
static inline int flog10threequarterspow2(int q) {
    return (int)(((long long)q * 661971961083LL - 274743187321LL) >> 41);
}
static inline int flog2pow10(int e) {
    return (int)(((long long)e * 913124641741LL) >> 38);
}
static inline u64 rop64(u64 g1, u64 g0, u64 cp) {
    u64 x1 = (u64)(((u128)g0 * cp) >> 64);
    u128 y = (u128)g1 * cp;
    u64 z = ((u64)y >> 1) + x1;
    return ((u64)(y >> 64) + (z >> 63)) |
        (((z & 0x7fffffffffffffffULL) + 0x7fffffffffffffffULL) >> 63);
}
static inline u64 rop32(u64 g, u64 cp) {
    u64 x1 = (u64)(((u128)g * cp) >> 64);
    return (x1 >> 31) | (((x1 & 0xffffffffULL) + 0xffffffffULL) >> 32);
}

static inline u64 schubfach(int q, u64 c, int precision, int *exponent) {
    u64 excluded = c & 1;
    u64 cb = 4 * c, cbl = cb - 2, cbr = cb + 2;
    int minimum = precision == 53 ? -1074 : -149;
    int k = flog10pow2(q);
    if (c == (1ULL << (precision - 1)) && q != minimum) {
        cbl = cb - 1;
        k = flog10threequarterspow2(q);
    }
    int h = q + flog2pow10(-k) + (precision == 53 ? 2 : 33);
    int index = 2 * (k + 324);
    u64 g1 = tzrt_schubfach_g[index], g0 = tzrt_schubfach_g[index + 1];
    u64 vb, vbl, vbr;
    if (precision == 53) {
        vb = rop64(g1, g0, cb << h);
        vbl = rop64(g1, g0, cbl << h);
        vbr = rop64(g1, g0, cbr << h);
    } else {
        vb = rop32(g1 + 1, cb << h);
        vbl = rop32(g1 + 1, cbl << h);
        vbr = rop32(g1 + 1, cbr << h);
    }
    *exponent = k;
    u64 s = vb >> 2;
    if (s >= 10) {
        u64 sp = 10 * (s / 10), tp = sp + 10;
        int upin = vbl + excluded <= 4 * sp;
        int wpin = 4 * tp + excluded <= vbr;
        if (upin != wpin) return upin ? sp : tp;
    }
    u64 u = s + 1;
    int uin = vbl + excluded <= 4 * s;
    int win = 4 * u + excluded <= vbr;
    if (uin != win) return uin ? s : u;
    u64 midpoint = 2 * (s + u);
    return vb < midpoint || (vb == midpoint && !(s & 1)) ? s : u;
}

static __attribute__((noinline)) int format_binary_fast(char *out, const unsigned char *input, int kind) {
    int width = kind == 1 ? 32 : 64, fraction = kind == 1 ? 23 : 52;
    int bias = kind == 1 ? 127 : 1023;
    u64 raw = (u64)load(input, width);
    int negative = (int)(raw >> (width - 1));
    raw &= (1ULL << (width - 1)) - 1;
    u64 t = raw & ((1ULL << fraction) - 1);
    int bq = (int)(raw >> fraction), length = 0;
    if (bq == 2 * bias + 1 && t) {
        out[0] = 'n'; out[1] = 'a'; out[2] = 'n';
        return 3;
    }
    if (negative) out[length++] = '-';
    if (bq == 2 * bias + 1) {
        out[length++] = 'i'; out[length++] = 'n'; out[length++] = 'f';
        return length;
    }
    int q = bq - bias - fraction;
    /* The unsigned borrow supplies the subnormal exponent offset. */
    q += (int)((raw - (1ULL << fraction)) >> 63);
    u64 c = bq ? (1ULL << fraction) | t : t;
    int exponent = 0;
    u64 coefficient;
    if (q < 0 && q > -(fraction + 1) && !(c & ((1ULL << -q) - 1)))
        coefficient = c >> -q;
    else coefficient = schubfach(q, c, fraction + 1, &exponent);
    char digits[24];
    int count = 0;
    do { digits[count++] = (char)('0' + coefficient % 10); coefficient /= 10; } while (coefficient);
    return layout_decimal(out, length, digits, count, exponent);
}

static int radix_digit(u32 digit, int upper) {
    return digit < 10 ? '0' + (int)digit : (upper ? 'A' : 'a') + (int)digit - 10;
}

/* The digits of `value` in `base`, most significant first. */
static int radix_text(char *out, u128 value, int base, int upper) {
    char reversed[128];
    int count = 0;
    do {
        reversed[count++] = (char)radix_digit((u32)(value % (u32)base), upper);
        value /= (u32)base;
    } while (value);
    for (int i = 0; i < count; ++i) out[i] = reversed[count - 1 - i];
    return count;
}

/* The decimal digits of `value`, most significant first; the number is consumed.
   The text is built in groups of nine digits, so it needs no scratch space. */
static int big_decimal_text(char *out, tzrt_big *value) {
    int count = 0;
    while (1) {
        u32 group = divide_small(value, 1000000000);
        int last = !value->n;
        for (int i = 0; i < 9 && (!last || group); ++i) {
            out[count++] = (char)('0' + group % 10);
            group /= 10;
        }
        if (last) break;
    }
    if (!count) out[count++] = '0';
    for (int i = 0, j = count - 1; i < j; ++i, --j) {
        char swap = out[i];
        out[i] = out[j];
        out[j] = swap;
    }
    return count;
}

/* The exact value of a finite number as numerator and denominator. */
static void rational(const tzrt_number *value, int base, tzrt_big *numerator, tzrt_big *denominator) {
    *numerator = value->coefficient;
    *denominator = small(1);
    if (value->exponent >= 0) power(numerator, base, value->exponent);
    else power(denominator, base, -value->exponent);
}

/* n * 10^scale / d rounded to nearest, ties to even. This repeats `rounded` so
   that function keeps its single call site and stays inlined into `pack`. */
static tzrt_big decimal_scaled(const tzrt_big *n, const tzrt_big *d, int scale) {
    tzrt_big numerator = *n, denominator = *d;
    if (scale >= 0) power(&numerator, 10, scale);
    else power(&denominator, 10, -scale);
    tzrt_big result = divide(&numerator, &denominator);
    multiply_small(&numerator, 2);
    int order = compare(&numerator, &denominator);
    if (order > 0 || (order == 0 && result.n && (result.w[0] & 1))) {
        tzrt_big one = small(1);
        add(&result, &one);
    }
    return result;
}

static int signed_prefix(char *out, int negative, int plus) {
    if (negative) { out[0] = '-'; return 1; }
    if (plus) { out[0] = '+'; return 1; }
    return 0;
}

static __attribute__((noinline)) int format_fixed(char *out, const tzrt_number *value, tzrt_format f, int plus, int precision) {
    int length = signed_prefix(out, value->negative, plus);
    char *digits = out + length;
    int count;
    if (!value->coefficient.n) {
        digits[0] = '0';
        count = 1;
        length += 1;
        if (precision) {
            digits[1] = '.';
            for (int i = 0; i < precision; ++i) digits[2 + i] = '0';
            length += 1 + precision;
        }
        return length;
    }
    tzrt_big numerator, denominator;
    rational(value, f.base, &numerator, &denominator);
    tzrt_big scaled = decimal_scaled(&numerator, &denominator, precision);
    count = big_decimal_text(digits, &scaled);
    if (!precision) return length + count;
    if (count > precision) {
        for (int i = count - 1; i >= count - precision; --i) digits[i + 1] = digits[i];
        digits[count - precision] = '.';
        return length + count + 1;
    }
    /* Fewer digits than decimals: "0." and zeros come before them. */
    int shifted = precision - count + 2;
    for (int i = count - 1; i >= 0; --i) digits[i + shifted] = digits[i];
    digits[0] = '0';
    digits[1] = '.';
    for (int i = 2; i < shifted; ++i) digits[i] = '0';
    return length + precision + 2;
}

static __attribute__((noinline)) int format_exponent(char *out, const tzrt_number *value, tzrt_format f, int plus, int precision) {
    int length = signed_prefix(out, value->negative, plus);
    int exponent = 0;
    if (!value->coefficient.n) {
        out[length++] = '0';
        if (precision) {
            out[length++] = '.';
            for (int i = 0; i < precision; ++i) out[length++] = '0';
        }
    } else {
        tzrt_big numerator, denominator;
        rational(value, f.base, &numerator, &denominator);
        int significant = precision + 1;
        exponent = magnitude(&numerator, &denominator, 10);
        tzrt_big scaled = decimal_scaled(&numerator, &denominator, significant - 1 - exponent);
        tzrt_big limit = small(1);
        power(&limit, 10, significant);
        if (compare(&scaled, &limit) >= 0) {
            divide_small(&scaled, 10);
            ++exponent;
        }
        char *digits = out + length;
        big_decimal_text(digits, &scaled);
        if (precision) {
            for (int i = significant - 1; i >= 1; --i) digits[i + 1] = digits[i];
            digits[1] = '.';
            length += 1;
        }
        length += significant;
    }
    out[length++] = 'e';
    if (exponent < 0) out[length++] = '-';
    return length + unsigned_text(out + length, (u32)(exponent < 0 ? -exponent : exponent));
}

/* Formats a number for an interpolation hole. `flags` bit 0 puts a '+' before a
   number that is not negative; bits 4-7 pick the form: 0 shortest round-trip
   text, 1 fixed, 2 exponent, 3 hexadecimal, 4 uppercase hexadecimal, 5 octal,
   6 binary. Fixed and exponent forms round the exact value to `precision`
   decimals once, to nearest with ties to even. The caller supplies enough
   space for the text (see FunctionEmitter::format_capacity). */
__attribute__((visibility("hidden")))
int tsuzuri_soft_format_spec(char *out, const unsigned char *input, int kind, int flags, int precision) {
    tzrt_format f = format(kind);
    int plus = flags & 1, style = (flags >> 4) & 15;
    if (f.integer) {
        u128 raw = load(input, f.width);
        int negative = f.sign && (raw >> (f.width - 1));
        u128 value = negative ? -raw & mask(f.width) : raw;
        int base = style == 3 || style == 4 ? 16 : style == 5 ? 8 : style == 6 ? 2 : 10;
        if (base == 10) {
            int length = negative ? 0 : signed_prefix(out, 0, plus);
            return length + tsuzuri_soft_format(out + length, input, kind);
        }
        int length = signed_prefix(out, negative, plus);
        return length + radix_text(out + length, value, base, style == 4);
    }
    tzrt_number value = decode(input, f);
    if (value.special == 2) {
        out[0] = 'n'; out[1] = 'a'; out[2] = 'n';
        return 3;
    }
    if (value.special) {
        int length = signed_prefix(out, value.negative, plus);
        out[length++] = 'i'; out[length++] = 'n'; out[length++] = 'f';
        return length;
    }
    if (style == 1) return format_fixed(out, &value, f, plus, precision);
    if (style == 2) return format_exponent(out, &value, f, plus, precision);
    int length = value.negative ? 0 : signed_prefix(out, 0, plus);
    return length + tsuzuri_soft_format(out + length, input, kind);
}

static int digit_value(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static int eight_decimal_digits(const char *input, u32 *result) {
    u64 packed;
    __builtin_memcpy(&packed, input, sizeof(packed));
#if __BYTE_ORDER__ == __ORDER_BIG_ENDIAN__
    packed = __builtin_bswap64(packed);
#endif
    u64 digits = packed - 0x3030303030303030ULL;
    if ((digits | (packed + 0x4646464646464646ULL)) & 0x8080808080808080ULL) return 0;
    digits = (digits * 10 + (digits >> 8)) & 0x00ff00ff00ff00ffULL;
    digits = (digits * 100 + (digits >> 16)) & 0x0000ffff0000ffffULL;
    *result = (u32)(digits * 10000 + (digits >> 32));
    return 1;
}

/* A null coefficient parses an exponent, saturating well beyond any format's
   range. Separators must have decimal digits on both sides in this section. */
static int decimal_digits(const char *input, u64 length, u64 *index, tzrt_big *coefficient, int *exponent) {
    int count = 0;
    while (*index < length) {
        char c = input[*index];
        if (c == '_') {
            if (!count || *index + 1 == length || input[*index + 1] < '0' || input[*index + 1] > '9') return -1;
            ++*index;
            continue;
        }
        if (c < '0' || c > '9') break;
        u32 digit = (u32)(c - '0');
        if (coefficient) {
            multiply_small(coefficient, 10);
            u64 carry = digit;
            for (int i = 0; carry; ++i) {
                if (i == coefficient->n) coefficient->w[coefficient->n++] = 0;
                carry += coefficient->w[i];
                coefficient->w[i] = (u32)carry;
                carry >>= 32;
            }
        } else if (*exponent < 100000) {
            *exponent = *exponent * 10 + (int)digit;
        }
        ++count;
        ++*index;
    }
    return count;
}

static __attribute__((noinline)) int parse_float(unsigned char *out, const char *input, u64 length, u64 index, int negative, tzrt_format f);

static inline int eisel_lemire(u64 w, int q, int fraction, u64 *raw) {
    if (q < -342) { *raw = 0; return 1; }
    if (q > 308) return 0;
    int lz = w >> 32 ? __builtin_clz((u32)(w >> 32)) : 32 + __builtin_clz((u32)w);
    w <<= lz;
    int index = 2 * (q + 342);
    u128 product = (u128)w * tzrt_pow5[index];
    u64 hi = (u64)(product >> 64), lo = (u64)product;
    u64 precision_mask = (1ULL << (64 - fraction - 3)) - 1;
    if ((hi & precision_mask) == precision_mask) {
        u64 s = (u64)(((u128)w * tzrt_pow5[index + 1]) >> 64);
        lo += s;
        if (lo < s) ++hi;
    }
    if (lo == ~0ULL && (q < -27 || q > 55)) return 0;
    int up = (int)(hi >> 63), shift = up + 64 - fraction - 3;
    u64 m = hi >> shift;
    int bias = fraction == 52 ? 1023 : 127;
    int p2 = ((217706 * q) >> 16) + 63 + up - lz + bias;
    if (p2 <= 0) {
        if (1 - p2 >= 64) { *raw = 0; return 1; }
        m >>= 1 - p2;
        m += m & 1;
        *raw = m >> 1;
        return 1;
    }
    int tie_min = fraction == 52 ? -4 : -17;
    int tie_max = fraction == 52 ? 23 : 10;
    if (lo <= 1 && q >= tie_min && q <= tie_max && (m & 3) == 1 && (m << shift) == hi)
        m &= ~1ULL;
    m += m & 1;
    m >>= 1;
    if (m >= (1ULL << (fraction + 1))) {
        m = 1ULL << fraction;
        ++p2;
    }
    if (p2 >= 2 * bias + 1) return 0;
    *raw = ((u64)p2 << fraction) | (m & ((1ULL << fraction) - 1));
    return 1;
}

/* Only acceptance is decided here. Ambiguous rounding and grammar still use
   the exact parser, including overflow, separators and long coefficients. */
static __attribute__((noinline)) int parse_binary_fast(unsigned char *out, const char *input, u64 length,
                                                       u64 index, int negative, int kind) {
    u64 w = 0;
    int digits = 0, fractional = 0, seen = 0, point = 0;
    while (index < length) {
        char c = input[index];
        if (c == '.' && !point) { point = 1; ++index; continue; }
        if (c < '0' || c > '9') break;
        seen = 1;
        if (point) ++fractional;
        if (w || c != '0') {
            if (digits == 19) return -1;
            w = 10 * w + (u32)(c - '0');
            ++digits;
        }
        ++index;
    }
    if (!seen) return -1;
    int exponent = 0;
    if (index < length && (input[index] == 'e' || input[index] == 'E')) {
        ++index;
        int sign = index < length && input[index] == '-';
        if (index < length && (sign || input[index] == '+')) ++index;
        int count = 0;
        while (index < length && input[index] >= '0' && input[index] <= '9') {
            if (exponent >= 100000) return -1;
            exponent = exponent * 10 + input[index++] - '0';
            ++count;
        }
        if (!count) return -1;
        if (sign) exponent = -exponent;
    }
    if (index != length) return -1;
    int width = kind == 1 ? 32 : 64;
    u64 raw = 0;
    if (w && !eisel_lemire(w, exponent - fractional, kind == 1 ? 23 : 52, &raw)) return -1;
    store(out, ((u64)negative << (width - 1)) | raw, width);
    return 1;
}

__attribute__((visibility("hidden")))
int tsuzuri_soft_parse(unsigned char *out, const char *input, u64 length, int kind) {
    if (!length || length > 4096) return 0;
    tzrt_format f = format(kind);
    u64 index = 0;
    int negative = input[0] == '-';
    if (negative || input[0] == '+') ++index;
    if (index == length) return 0;
    if (f.integer) {
        if (negative && !f.sign) return 0;
        int base = 10;
        if (index + 1 < length && input[index] == '0') {
            if (input[index + 1] == 'x') { base = 16; index += 2; }
            else if (input[index + 1] == 'b') { base = 2; index += 2; }
        }
        if (index == length) return 0;
        u128 limit = mask(f.width - f.sign) + (f.sign && negative);
        u128 cutoff;
        u32 last;
        if (f.width <= 64) {
            cutoff = (u64)limit / (u32)base;
            last = (u32)((u64)limit % (u32)base);
        } else {
            cutoff = limit;
            last = divide_u128_small(&cutoff, (u32)base);
        }
        u128 value = 0;
        int previous = 0;
        u32 group;
        if (base == 10 && length - index >= 8 && eight_decimal_digits(input + index, &group)) {
            u128 group_cutoff;
            u32 group_last;
            if (f.width <= 64) {
                group_cutoff = (u64)limit / 100000000;
                group_last = (u32)((u64)limit % 100000000);
            } else {
                group_cutoff = limit;
                group_last = divide_u128_small(&group_cutoff, 100000000);
            }
            do {
                if (value > group_cutoff || (value == group_cutoff && group > group_last)) return 0;
                value = value * 100000000 + group;
                previous = 1;
                index += 8;
            } while (length - index >= 8 && eight_decimal_digits(input + index, &group));
        }
        for (; index < length; ++index) {
            if (input[index] == '_') {
                if (!previous || index + 1 == length) return 0;
                previous = 0;
                continue;
            }
            int digit = digit_value(input[index]);
            if (digit < 0 || digit >= base || value > cutoff || (value == cutoff && (u32)digit > last)) return 0;
            value = value * (u32)base + (u32)digit;
            previous = 1;
        }
        store(out, negative ? -value : value, f.width);
        return 1;
    }
    if (length - index == 3) {
        const char *p = input + index;
        if (p[0] == 'i' && p[1] == 'n' && p[2] == 'f') {
            store(out, special(f, 1, negative), f.width);
            return 1;
        }
        if (p[0] == 'n' && p[1] == 'a' && p[2] == 'n') {
            store(out, special(f, 2, 0), f.width);
            return 1;
        }
    }
    /* A normalized 19-digit scientific form fits 25 bytes after the sign. */
    if ((kind == 1 || kind == 2) && length - index <= 25) {
        int result = parse_binary_fast(out, input, length, index, negative, kind);
        if (result > 0) return result;
    }
    return parse_float(out, input, length, index, negative, f);
}

static __attribute__((noinline)) int parse_float(unsigned char *out, const char *input, u64 length, u64 index, int negative, tzrt_format f) {
    tzrt_big coefficient = small(0), denominator = small(1);
    int integral = decimal_digits(input, length, &index, &coefficient, 0);
    if (integral < 0) return 0;
    int fractional = 0;
    if (index < length && input[index] == '.') {
        ++index;
        fractional = decimal_digits(input, length, &index, &coefficient, 0);
        if (fractional < 0) return 0;
    }
    if (!integral && !fractional) return 0;
    int exponent = 0;
    if (index < length && (input[index] == 'e' || input[index] == 'E')) {
        ++index;
        int sign = index < length && input[index] == '-';
        if (index < length && (sign || input[index] == '+')) ++index;
        if (decimal_digits(input, length, &index, 0, &exponent) <= 0) return 0;
        if (sign) exponent = -exponent;
    }
    if (index != length) return 0;
    exponent -= fractional;
    if (!coefficient.n) {
        store(out, pack(&coefficient, &denominator, exponent, negative, f), f.width);
        return 1;
    }
    int adjusted = magnitude(&coefficient, &denominator, 10) + exponent;
    int maximum = f.base == 10 ? f.maximum + f.precision - 1 : (f.maximum + f.precision) * 30103 / 100000 + 1;
    int minimum = f.base == 10 ? f.minimum - 1 : f.minimum * 30103 / 100000 - 2;
    if (adjusted > maximum) return 0;
    if (adjusted < minimum) {
        coefficient = small(0);
        exponent = f.minimum;
    } else if (f.base == 2) {
        if (exponent >= 0) power(&coefficient, 10, exponent);
        else power(&denominator, 10, -exponent);
        exponent = 0;
    }
    /* At most 4096 input digits plus the target's exponent range fit LIMBS.
       Classifying extreme exponents first keeps malformed input trap-free. */
    u128 raw = pack(&coefficient, &denominator, exponent, negative, f);
    if ((raw & mask(f.width - 1)) == special(f, 1, 0)) return 0;
    store(out, raw, f.width);
    return 1;
}

/* =========================================================================
   D17: Register-passed IEEE 754-2008 BID fast paths for d32 and d64.
   Every entry point preserves 100% bit-for-bit identity with tsuzuri_soft_*
   (including preferred quantum, subnormal clamping, ties-to-even rounding,
   non-canonical BID zeroing, signed zero, and NaN sign/quiet payload)
   without stack spills or tzrt_big[1400] multi-precision buffers.
   ========================================================================= */

static const u64 tsuzuri_bid_pow10_u64[20] = {
    1ULL,
    10ULL,
    100ULL,
    1000ULL,
    10000ULL,
    100000ULL,
    1000000ULL,
    10000000ULL,
    100000000ULL,
    1000000000ULL,
    10000000000ULL,
    100000000000ULL,
    1000000000000ULL,
    10000000000000ULL,
    100000000000000ULL,
    1000000000000000ULL,
    10000000000000000ULL,
    100000000000000000ULL,
    1000000000000000000ULL,
    10000000000000000000ULL,
};

static inline u128 tsuzuri_bid_pow10_u128(int k) {
    if (k <= 19) return tsuzuri_bid_pow10_u64[k];
    return (u128)tsuzuri_bid_pow10_u64[19] * tsuzuri_bid_pow10_u64[k - 19];
}

static inline int tsuzuri_bid_clz64(u64 x) {
    u32 hi = (u32)(x >> 32);
    return hi ? __builtin_clz(hi) : 32 + __builtin_clz((u32)x);
}

static inline int tsuzuri_bid_digits64(u64 x) {
    int bits_minus_one = 63 - tsuzuri_bid_clz64(x);
    int guess = (bits_minus_one * 1233) >> 12;
    return guess + 1 + (guess + 1 < 20 && x >= tsuzuri_bid_pow10_u64[guess + 1]);
}

static inline int tsuzuri_bid_digits128(u128 x) {
    u64 hi = (u64)(x >> 64);
    if (!hi) return tsuzuri_bid_digits64((u64)x);
    int bits_minus_one = 64 + (63 - tsuzuri_bid_clz64(hi));
    int guess = (bits_minus_one * 1233) >> 12;
    if (guess >= 38) return 39;
    return guess + 1 + (x >= tsuzuri_bid_pow10_u128(guess + 1));
}

/* Knuth / Hacker's Delight 128-by-64 unsigned division without emitting udiv i128 (__udivti3). */
static u64 tsuzuri_bid_divlu2(u64 u1, u64 u0, u64 v, u64 *rem_out) {
    const u64 b = 1ULL << 32;
    int s = tsuzuri_bid_clz64(v);
    if (s > 0) {
        v <<= s;
        u1 = (u1 << s) | (u0 >> (64 - s));
        u0 <<= s;
    }
    u64 vn1 = v >> 32, vn0 = (u32)v;
    u64 un1 = u0 >> 32, un0 = (u32)u0;
    u64 q1 = u1 / vn1;
    u64 rhat = u1 - q1 * vn1;
    while (q1 >= b || q1 * vn0 > b * rhat + un1) {
        --q1;
        rhat += vn1;
        if (rhat >= b) break;
    }
    u64 un21 = u1 * b + un1 - q1 * v;
    u64 q0 = un21 / vn1;
    rhat = un21 - q0 * vn1;
    while (q0 >= b || q0 * vn0 > b * rhat + un0) {
        --q0;
        rhat += vn1;
        if (rhat >= b) break;
    }
    *rem_out = (un21 * b + un0 - q0 * v) >> s;
    return q1 * b + q0;
}

static u64 tsuzuri_bid_div128_u64(u128 *value, u64 divisor) {
    u64 hi = (u64)(*value >> 64), lo = (u64)*value;
    if (!hi) {
        *value = lo / divisor;
        return lo % divisor;
    }
    if ((divisor >> 32) == 0) {
        return divide_u128_small(value, (u32)divisor);
    }
    u64 q_hi = 0, rem_hi = hi;
    if (hi >= divisor) {
        q_hi = hi / divisor;
        rem_hi = hi % divisor;
    }
    u64 rem = 0;
    u64 q_lo = tsuzuri_bid_divlu2(rem_hi, lo, divisor, &rem);
    *value = ((u128)q_hi << 64) | q_lo;
    return rem;
}

/* Divides `n` (< 10^38) by `10^drop` (`1 <= drop <= 38`), rounding to nearest, ties to even. */
static u128 tsuzuri_bid_round_pow10_u128(u128 n, int drop) {
    if (drop <= 19) {
        u64 d = tsuzuri_bid_pow10_u64[drop];
        u128 q = n;
        u64 r = tsuzuri_bid_div128_u64(&q, d);
        u64 half = d >> 1;
        if (r > half || (r == half && ((u64)q & 1))) ++q;
        return q;
    }
    /* Split 10^drop = 10^19 * 10^(drop - 19): low remainder becomes sticky. */
    u64 d_lo = tsuzuri_bid_pow10_u64[19];
    u128 q1 = n;
    u64 r_lo = tsuzuri_bid_div128_u64(&q1, d_lo);
    u64 d_hi = tsuzuri_bid_pow10_u64[drop - 19];
    u128 q = q1;
    u64 r_hi = tsuzuri_bid_div128_u64(&q, d_hi);
    u64 half = d_hi >> 1;
    if (r_hi > half || (r_hi == half && (r_lo != 0 || ((u64)q & 1)))) ++q;
    return q;
}

static u64 tsuzuri_bid_round_pow10_u64(u64 n, int drop) {
    u64 d = tsuzuri_bid_pow10_u64[drop];
    u64 q = n / d, r = n % d;
    u64 half = d >> 1;
    if (r > half || (r == half && (q & 1))) ++q;
    return q;
}

typedef struct { u32 coeff; int exp; int neg; int special; } tsuzuri_bid32_dec;
typedef struct { u64 coeff; int exp; int neg; int special; } tsuzuri_bid64_dec;

static inline tsuzuri_bid32_dec tsuzuri_bid32_unpack(u32 raw) {
    tsuzuri_bid32_dec d;
    d.neg = (int)(raw >> 31);
    u32 mag = raw & 0x7fffffffU;
    int comb = (int)(mag >> 26);
    if (comb >= 30) {
        d.coeff = 0;
        d.exp = 0;
        d.special = comb == 30 ? 1 : 2;
        return d;
    }
    d.special = 0;
    if ((mag >> 29) == 3) {
        d.exp = (int)((mag >> 21) & 0xffU) - 101;
        d.coeff = (mag & 0x1fffffU) | (1U << 23);
        if (d.coeff >= 10000000U) d.coeff = 0;
    } else {
        d.exp = (int)((mag >> 23) & 0xffU) - 101;
        d.coeff = mag & 0x7fffffU;
    }
    return d;
}

static inline tsuzuri_bid64_dec tsuzuri_bid64_unpack(u64 raw) {
    tsuzuri_bid64_dec d;
    d.neg = (int)(raw >> 63);
    u64 mag = raw & 0x7fffffffffffffffULL;
    int comb = (int)(mag >> 58);
    if (comb >= 30) {
        d.coeff = 0;
        d.exp = 0;
        d.special = comb == 30 ? 1 : 2;
        return d;
    }
    d.special = 0;
    if ((mag >> 61) == 3) {
        d.exp = (int)((mag >> 51) & 0x3ffULL) - 398;
        d.coeff = (mag & ((1ULL << 51) - 1)) | (1ULL << 53);
        if (d.coeff >= 10000000000000000ULL) d.coeff = 0;
    } else {
        d.exp = (int)((mag >> 53) & 0x3ffULL) - 398;
        d.coeff = mag & ((1ULL << 53) - 1);
    }
    return d;
}

static inline u32 tsuzuri_bid32_special(int kind, int neg) {
    return ((u32)neg << 31) | ((u32)(kind == 2 ? 31 : 30) << 26);
}

static inline u64 tsuzuri_bid64_special(int kind, int neg) {
    return ((u64)neg << 63) | ((u64)(kind == 2 ? 31 : 30) << 58);
}

static inline u32 tsuzuri_bid32_encode(int neg, int quantum, u32 coeff) {
    u32 sign = (u32)neg << 31;
    u32 enc = (u32)(quantum + 101);
    if (coeff >> 23) {
        return sign | (3U << 29) | (enc << 21) | (coeff & 0x1fffffU);
    }
    return sign | (enc << 23) | coeff;
}

static inline u64 tsuzuri_bid64_encode(int neg, int quantum, u64 coeff) {
    u64 sign = (u64)neg << 63;
    u64 enc = (u64)(quantum + 398);
    if (coeff >> 53) {
        return sign | (3ULL << 61) | (enc << 51) | (coeff & ((1ULL << 51) - 1));
    }
    return sign | (enc << 53) | coeff;
}

static u32 tsuzuri_bid32_pack_u64(u64 n, int exponent, int neg) {
    if (!n) {
        int q = exponent < -101 ? -101 : exponent > 90 ? 90 : exponent;
        return tsuzuri_bid32_encode(neg, q, 0);
    }
    int digits = tsuzuri_bid_digits64(n);
    int quantum = digits + exponent - 7;
    if (quantum < -101) quantum = -101;
    if (quantum > 90) return tsuzuri_bid32_special(1, neg);
    int scale = exponent - quantum;
    u64 coeff;
    if (scale >= 0) {
        if (exponent <= 90) {
            return tsuzuri_bid32_encode(neg, exponent, (u32)n);
        }
        coeff = n * tsuzuri_bid_pow10_u64[exponent - 90];
        return tsuzuri_bid32_encode(neg, 90, (u32)coeff);
    }
    int drop = -scale;
    if (drop > digits) {
        return tsuzuri_bid32_encode(neg, quantum, 0);
    }
    coeff = tsuzuri_bid_round_pow10_u64(n, drop);
    if (coeff >= 10000000ULL) {
        coeff /= 10;
        if (++quantum > 90) return tsuzuri_bid32_special(1, neg);
    }
    return tsuzuri_bid32_encode(neg, quantum, (u32)coeff);
}

static u64 tsuzuri_bid64_pack_u128(u128 n, int exponent, int neg) {
    if (!n) {
        int q = exponent < -398 ? -398 : exponent > 369 ? 369 : exponent;
        return tsuzuri_bid64_encode(neg, q, 0);
    }
    int digits = tsuzuri_bid_digits128(n);
    int quantum = digits + exponent - 16;
    if (quantum < -398) quantum = -398;
    if (quantum > 369) return tsuzuri_bid64_special(1, neg);
    int scale = exponent - quantum;
    if (scale >= 0) {
        if (exponent <= 369) {
            return tsuzuri_bid64_encode(neg, exponent, (u64)n);
        }
        u64 coeff = (u64)n * tsuzuri_bid_pow10_u64[exponent - 369];
        return tsuzuri_bid64_encode(neg, 369, coeff);
    }
    int drop = -scale;
    if (drop > digits) {
        return tsuzuri_bid64_encode(neg, quantum, 0);
    }
    u128 q = tsuzuri_bid_round_pow10_u128(n, drop);
    if (q >= 10000000000000000ULL) {
        q = (u64)q / 10;
        if (++quantum > 369) return tsuzuri_bid64_special(1, neg);
    }
    return tsuzuri_bid64_encode(neg, quantum, (u64)q);
}

static u32 tsuzuri_bid32_pack_u128(u128 n, int exponent, int neg) {
    if (!(n >> 64)) return tsuzuri_bid32_pack_u64((u64)n, exponent, neg);
    int digits = tsuzuri_bid_digits128(n);
    int quantum = digits + exponent - 7;
    if (quantum < -101) quantum = -101;
    if (quantum > 90) return tsuzuri_bid32_special(1, neg);
    int drop = quantum - exponent;
    if (drop > digits) return tsuzuri_bid32_encode(neg, quantum, 0);
    u64 q = (u64)tsuzuri_bid_round_pow10_u128(n, drop);
    if (q >= 10000000ULL) {
        q /= 10;
        if (++quantum > 90) return tsuzuri_bid32_special(1, neg);
    }
    return tsuzuri_bid32_encode(neg, quantum, (u32)q);
}

static u32 tsuzuri_bid32_add_zero(u32 c_nz, int e_nz, int neg_nz, int e_z) {
    if (e_nz <= e_z) return tsuzuri_bid32_pack_u64(c_nz, e_nz, neg_nz);
    int delta = e_nz - e_z;
    if (delta <= 9) return tsuzuri_bid32_pack_u64((u64)c_nz * tsuzuri_bid_pow10_u64[delta], e_z, neg_nz);
    int d = tsuzuri_bid_digits64(c_nz);
    int z = 7 - d;
    return tsuzuri_bid32_pack_u64((u64)c_nz * tsuzuri_bid_pow10_u64[z], e_nz - z, neg_nz);
}

static u64 tsuzuri_bid64_add_zero(u64 c_nz, int e_nz, int neg_nz, int e_z) {
    if (e_nz <= e_z) return tsuzuri_bid64_pack_u128(c_nz, e_nz, neg_nz);
    int delta = e_nz - e_z;
    if (delta <= 19) return tsuzuri_bid64_pack_u128((u128)c_nz * tsuzuri_bid_pow10_u64[delta], e_z, neg_nz);
    int d = tsuzuri_bid_digits64(c_nz);
    int z = 16 - d;
    return tsuzuri_bid64_pack_u128((u128)(c_nz * tsuzuri_bid_pow10_u64[z]), e_nz - z, neg_nz);
}

static u32 tsuzuri_bid32_addsub(u32 left, u32 right, int sub) {
    tsuzuri_bid32_dec a = tsuzuri_bid32_unpack(left), b = tsuzuri_bid32_unpack(right);
    if (sub) b.neg ^= 1;
    if (a.special || b.special) {
        if (a.special == 2 || b.special == 2) return tsuzuri_bid32_special(2, a.neg);
        if (a.special && b.special && a.neg != b.neg) return tsuzuri_bid32_special(2, a.neg);
        return tsuzuri_bid32_special(1, a.special ? a.neg : b.neg);
    }
    if (!a.coeff && !b.coeff) {
        int exp = a.exp < b.exp ? a.exp : b.exp;
        int neg = a.neg == b.neg ? a.neg : 0;
        return tsuzuri_bid32_pack_u64(0, exp, neg);
    }
    if (!a.coeff) return tsuzuri_bid32_add_zero(b.coeff, b.exp, b.neg, a.exp);
    if (!b.coeff) return tsuzuri_bid32_add_zero(a.coeff, a.exp, a.neg, b.exp);
    if (a.exp == b.exp) {
        if (a.neg == b.neg) {
            u32 sum = a.coeff + b.coeff;
            if (sum < 10000000U) return tsuzuri_bid32_encode(a.neg, a.exp, sum);
            return tsuzuri_bid32_pack_u64(sum, a.exp, a.neg);
        }
        if (a.coeff == b.coeff) return tsuzuri_bid32_encode(0, a.exp, 0);
        if (a.coeff > b.coeff) return tsuzuri_bid32_encode(a.neg, a.exp, a.coeff - b.coeff);
        return tsuzuri_bid32_encode(b.neg, a.exp, b.coeff - a.coeff);
    }
    tsuzuri_bid32_dec hi = a.exp > b.exp ? a : b;
    tsuzuri_bid32_dec lo = a.exp > b.exp ? b : a;
    int delta = hi.exp - lo.exp;
    int d_hi = tsuzuri_bid_digits64(hi.coeff);
    if (d_hi + delta <= 18) {
        u64 scaled = (u64)hi.coeff * tsuzuri_bid_pow10_u64[delta];
        if (hi.neg == lo.neg) return tsuzuri_bid32_pack_u64(scaled + lo.coeff, lo.exp, hi.neg);
        if (scaled == lo.coeff) return tsuzuri_bid32_pack_u64(0, lo.exp, 0);
        if (scaled > lo.coeff) return tsuzuri_bid32_pack_u64(scaled - lo.coeff, lo.exp, hi.neg);
        return tsuzuri_bid32_pack_u64(lo.coeff - scaled, lo.exp, lo.neg);
    }
    int shift = 10 - d_hi;
    u64 base = (u64)hi.coeff * tsuzuri_bid_pow10_u64[shift];
    u64 adjusted = hi.neg == lo.neg ? base + 1 : base - 1;
    return tsuzuri_bid32_pack_u64(adjusted, hi.exp - shift, hi.neg);
}

static u64 tsuzuri_bid64_addsub(u64 left, u64 right, int sub) {
    tsuzuri_bid64_dec a = tsuzuri_bid64_unpack(left), b = tsuzuri_bid64_unpack(right);
    if (sub) b.neg ^= 1;
    if (a.special || b.special) {
        if (a.special == 2 || b.special == 2) return tsuzuri_bid64_special(2, a.neg);
        if (a.special && b.special && a.neg != b.neg) return tsuzuri_bid64_special(2, a.neg);
        return tsuzuri_bid64_special(1, a.special ? a.neg : b.neg);
    }
    if (!a.coeff && !b.coeff) {
        int exp = a.exp < b.exp ? a.exp : b.exp;
        int neg = a.neg == b.neg ? a.neg : 0;
        return tsuzuri_bid64_pack_u128(0, exp, neg);
    }
    if (!a.coeff) return tsuzuri_bid64_add_zero(b.coeff, b.exp, b.neg, a.exp);
    if (!b.coeff) return tsuzuri_bid64_add_zero(a.coeff, a.exp, a.neg, b.exp);
    if (a.exp == b.exp) {
        if (a.neg == b.neg) {
            u64 sum = a.coeff + b.coeff;
            if (sum < 10000000000000000ULL) return tsuzuri_bid64_encode(a.neg, a.exp, sum);
            return tsuzuri_bid64_pack_u128(sum, a.exp, a.neg);
        }
        if (a.coeff == b.coeff) return tsuzuri_bid64_encode(0, a.exp, 0);
        if (a.coeff > b.coeff) return tsuzuri_bid64_encode(a.neg, a.exp, a.coeff - b.coeff);
        return tsuzuri_bid64_encode(b.neg, a.exp, b.coeff - a.coeff);
    }
    tsuzuri_bid64_dec hi = a.exp > b.exp ? a : b;
    tsuzuri_bid64_dec lo = a.exp > b.exp ? b : a;
    int delta = hi.exp - lo.exp;
    int d_hi = tsuzuri_bid_digits64(hi.coeff);
    if (d_hi + delta <= 35) {
        u128 scaled = (u128)hi.coeff * tsuzuri_bid_pow10_u128(delta);
        if (hi.neg == lo.neg) return tsuzuri_bid64_pack_u128(scaled + lo.coeff, lo.exp, hi.neg);
        if (scaled == lo.coeff) return tsuzuri_bid64_pack_u128(0, lo.exp, 0);
        if (scaled > lo.coeff) return tsuzuri_bid64_pack_u128(scaled - lo.coeff, lo.exp, hi.neg);
        return tsuzuri_bid64_pack_u128(lo.coeff - scaled, lo.exp, lo.neg);
    }
    int shift = 19 - d_hi;
    u64 base = hi.coeff * tsuzuri_bid_pow10_u64[shift];
    u64 adjusted = hi.neg == lo.neg ? base + 1 : base - 1;
    return tsuzuri_bid64_pack_u128(adjusted, hi.exp - shift, hi.neg);
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_add(u32 a, u32 b) { return tsuzuri_bid32_addsub(a, b, 0); }

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_sub(u32 a, u32 b) { return tsuzuri_bid32_addsub(a, b, 1); }

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_add(u64 a, u64 b) { return tsuzuri_bid64_addsub(a, b, 0); }

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_sub(u64 a, u64 b) { return tsuzuri_bid64_addsub(a, b, 1); }

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_mul(u32 left, u32 right) {
    tsuzuri_bid32_dec a = tsuzuri_bid32_unpack(left), b = tsuzuri_bid32_unpack(right);
    int neg = a.neg ^ b.neg;
    if (a.special || b.special) {
        if (a.special == 2 || b.special == 2) return tsuzuri_bid32_special(2, neg);
        if ((!a.special && !a.coeff) || (!b.special && !b.coeff)) return tsuzuri_bid32_special(2, neg);
        return tsuzuri_bid32_special(1, neg);
    }
    return tsuzuri_bid32_pack_u64((u64)a.coeff * b.coeff, a.exp + b.exp, neg);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_mul(u64 left, u64 right) {
    tsuzuri_bid64_dec a = tsuzuri_bid64_unpack(left), b = tsuzuri_bid64_unpack(right);
    int neg = a.neg ^ b.neg;
    if (a.special || b.special) {
        if (a.special == 2 || b.special == 2) return tsuzuri_bid64_special(2, neg);
        if ((!a.special && !a.coeff) || (!b.special && !b.coeff)) return tsuzuri_bid64_special(2, neg);
        return tsuzuri_bid64_special(1, neg);
    }
    return tsuzuri_bid64_pack_u128((u128)a.coeff * b.coeff, a.exp + b.exp, neg);
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_div(u32 left, u32 right) {
    tsuzuri_bid32_dec a = tsuzuri_bid32_unpack(left), b = tsuzuri_bid32_unpack(right);
    int neg = a.neg ^ b.neg;
    int exponent = a.exp - b.exp;
    if (a.special == 2 || b.special == 2) return tsuzuri_bid32_special(2, neg);
    if (a.special && b.special) return tsuzuri_bid32_special(2, neg);
    if (a.special) return tsuzuri_bid32_special(1, neg);
    if (b.special) return tsuzuri_bid32_pack_u64(0, exponent, neg);
    if (!b.coeff) return tsuzuri_bid32_special(a.coeff ? 1 : 2, neg);
    if (!a.coeff) return tsuzuri_bid32_pack_u64(0, exponent, neg);
    int da = tsuzuri_bid_digits64(a.coeff), db = tsuzuri_bid_digits64(b.coeff);
    int mag;
    if (da >= db) {
        mag = (u64)a.coeff >= (u64)b.coeff * tsuzuri_bid_pow10_u64[da - db] ? da - db : da - db - 1;
    } else {
        mag = (u64)a.coeff * tsuzuri_bid_pow10_u64[db - da] >= (u64)b.coeff ? da - db : da - db - 1;
    }
    int quantum = mag + exponent - 6;
    if (quantum < -101) quantum = -101;
    if (quantum > 90) return tsuzuri_bid32_special(1, neg);
    int scale = exponent - quantum;
    u64 q;
    if (scale >= 0) {
        u64 num = (u64)a.coeff * tsuzuri_bid_pow10_u64[scale];
        q = num / b.coeff;
        u64 rem = num % b.coeff;
        u64 twice = rem * 2;
        if (twice > b.coeff || (twice == b.coeff && (q & 1))) ++q;
    } else {
        int drop = -scale;
        if (drop >= 9) {
            q = 0;
        } else {
            u64 denom = (u64)b.coeff * tsuzuri_bid_pow10_u64[drop];
            q = a.coeff / denom;
            u64 rem = a.coeff % denom;
            u64 twice = rem * 2;
            if (twice > denom || (twice == denom && (q & 1))) ++q;
        }
    }
    if (q >= 10000000ULL) {
        q /= 10;
        if (++quantum > 90) return tsuzuri_bid32_special(1, neg);
    }
    while (quantum < exponent && quantum < 90 && q && q % 10 == 0) {
        q /= 10;
        ++quantum;
    }
    return tsuzuri_bid32_encode(neg, quantum, (u32)q);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_div(u64 left, u64 right) {
    tsuzuri_bid64_dec a = tsuzuri_bid64_unpack(left), b = tsuzuri_bid64_unpack(right);
    int neg = a.neg ^ b.neg;
    int exponent = a.exp - b.exp;
    if (a.special == 2 || b.special == 2) return tsuzuri_bid64_special(2, neg);
    if (a.special && b.special) return tsuzuri_bid64_special(2, neg);
    if (a.special) return tsuzuri_bid64_special(1, neg);
    if (b.special) return tsuzuri_bid64_pack_u128(0, exponent, neg);
    if (!b.coeff) return tsuzuri_bid64_special(a.coeff ? 1 : 2, neg);
    if (!a.coeff) return tsuzuri_bid64_pack_u128(0, exponent, neg);
    int da = tsuzuri_bid_digits64(a.coeff), db = tsuzuri_bid_digits64(b.coeff);
    int mag;
    if (da >= db) {
        mag = (u128)a.coeff >= (u128)b.coeff * tsuzuri_bid_pow10_u64[da - db] ? da - db : da - db - 1;
    } else {
        mag = (u128)a.coeff * tsuzuri_bid_pow10_u64[db - da] >= (u128)b.coeff ? da - db : da - db - 1;
    }
    int quantum = mag + exponent - 15;
    if (quantum < -398) quantum = -398;
    if (quantum > 369) return tsuzuri_bid64_special(1, neg);
    int scale = exponent - quantum;
    u64 q;
    if (scale >= 0) {
        u128 num = (u128)a.coeff * tsuzuri_bid_pow10_u128(scale);
        u64 rem = tsuzuri_bid_div128_u64(&num, b.coeff);
        q = (u64)num;
        u64 twice = rem * 2;
        if (twice > b.coeff || (twice == b.coeff && (q & 1))) ++q;
    } else {
        int drop = -scale;
        if (drop >= 17) {
            q = 0;
        } else {
            u128 denom128 = (u128)b.coeff * tsuzuri_bid_pow10_u64[drop];
            if (denom128 >> 64) {
                q = 0;
            } else {
                u64 denom = (u64)denom128;
                q = a.coeff / denom;
                u64 rem = a.coeff % denom;
                u128 twice = (u128)rem * 2;
                if (twice > denom || (twice == denom && (q & 1))) ++q;
            }
        }
    }
    if (q >= 10000000000000000ULL) {
        q /= 10;
        if (++quantum > 369) return tsuzuri_bid64_special(1, neg);
    }
    while (quantum < exponent && quantum < 369 && q && q % 10 == 0) {
        q /= 10;
        ++quantum;
    }
    return tsuzuri_bid64_encode(neg, quantum, q);
}

__attribute__((visibility("hidden")))
int tsuzuri_bid32_cmp(u32 left, u32 right) {
    tsuzuri_bid32_dec a = tsuzuri_bid32_unpack(left), b = tsuzuri_bid32_unpack(right);
    if (a.special == 2 || b.special == 2) return 2;
    if (!a.special && !b.special && !a.coeff && !b.coeff) return 0;
    if (a.neg != b.neg) return a.neg ? -1 : 1;
    int order;
    if (a.special || b.special) {
        order = (a.special > b.special) - (a.special < b.special);
    } else if (!a.coeff) {
        order = -1;
    } else if (!b.coeff) {
        order = 1;
    } else if (a.exp == b.exp) {
        order = (a.coeff > b.coeff) - (a.coeff < b.coeff);
    } else if (a.exp > b.exp) {
        int delta = a.exp - b.exp;
        if (delta >= 7) order = 1;
        else {
            u64 sa = (u64)a.coeff * tsuzuri_bid_pow10_u64[delta];
            order = (sa > b.coeff) - (sa < b.coeff);
        }
    } else {
        int delta = b.exp - a.exp;
        if (delta >= 7) order = -1;
        else {
            u64 sb = (u64)b.coeff * tsuzuri_bid_pow10_u64[delta];
            order = (a.coeff > sb) - (a.coeff < sb);
        }
    }
    return a.neg ? -order : order;
}

__attribute__((visibility("hidden")))
int tsuzuri_bid64_cmp(u64 left, u64 right) {
    tsuzuri_bid64_dec a = tsuzuri_bid64_unpack(left), b = tsuzuri_bid64_unpack(right);
    if (a.special == 2 || b.special == 2) return 2;
    if (!a.special && !b.special && !a.coeff && !b.coeff) return 0;
    if (a.neg != b.neg) return a.neg ? -1 : 1;
    int order;
    if (a.special || b.special) {
        order = (a.special > b.special) - (a.special < b.special);
    } else if (!a.coeff) {
        order = -1;
    } else if (!b.coeff) {
        order = 1;
    } else if (a.exp == b.exp) {
        order = (a.coeff > b.coeff) - (a.coeff < b.coeff);
    } else if (a.exp > b.exp) {
        int delta = a.exp - b.exp;
        if (delta >= 16) order = 1;
        else {
            u128 sa = (u128)a.coeff * tsuzuri_bid_pow10_u64[delta];
            order = (sa > b.coeff) - (sa < b.coeff);
        }
    } else {
        int delta = b.exp - a.exp;
        if (delta >= 16) order = -1;
        else {
            u128 sb = (u128)b.coeff * tsuzuri_bid_pow10_u64[delta];
            order = (a.coeff > sb) - (a.coeff < sb);
        }
    }
    return a.neg ? -order : order;
}

/* ---- Phase 2: Math (minmax, fma, sqrt/round), Hash, Casts, Format & Parse ---- */

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_minmax(u32 left, u32 right, int maximum) {
    tsuzuri_bid32_dec a = tsuzuri_bid32_unpack(left), b = tsuzuri_bid32_unpack(right);
    if (a.special == 2 || b.special == 2) return tsuzuri_bid32_special(2, 0);
    if (!a.special && !b.special && !a.coeff && !b.coeff) {
        int neg = maximum ? (a.neg && b.neg) : (a.neg || b.neg);
        return (left & 0x7fffffffU) | ((u32)neg << 31);
    }
    int order = tsuzuri_bid32_cmp(left, right);
    return (maximum ? order >= 0 : order <= 0) ? left : right;
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_minmax(u64 left, u64 right, int maximum) {
    tsuzuri_bid64_dec a = tsuzuri_bid64_unpack(left), b = tsuzuri_bid64_unpack(right);
    if (a.special == 2 || b.special == 2) return tsuzuri_bid64_special(2, 0);
    if (!a.special && !b.special && !a.coeff && !b.coeff) {
        int neg = maximum ? (a.neg && b.neg) : (a.neg || b.neg);
        return (left & 0x7fffffffffffffffULL) | ((u64)neg << 63);
    }
    int order = tsuzuri_bid64_cmp(left, right);
    return (maximum ? order >= 0 : order <= 0) ? left : right;
}

/* Fixed 192-bit (`u64 w[3]`) helper for exact d64 FMA alignment up to 56 digits. */
typedef struct { u64 w[3]; } tsuzuri_bid_u192;

static inline tsuzuri_bid_u192 tsuzuri_bid_u192_from128(u128 v) {
    tsuzuri_bid_u192 r = {{ (u64)v, (u64)(v >> 64), 0 }};
    return r;
}

static void tsuzuri_bid_u192_mul_u64(tsuzuri_bid_u192 *a, u64 m) {
    u128 p0 = (u128)a->w[0] * m;
    a->w[0] = (u64)p0;
    u128 p1 = (u128)a->w[1] * m + (p0 >> 64);
    a->w[1] = (u64)p1;
    a->w[2] = a->w[2] * m + (u64)(p1 >> 64);
}

static void tsuzuri_bid_u192_mul_pow10(tsuzuri_bid_u192 *a, int k) {
    while (k >= 19) { tsuzuri_bid_u192_mul_u64(a, tsuzuri_bid_pow10_u64[19]); k -= 19; }
    if (k > 0) tsuzuri_bid_u192_mul_u64(a, tsuzuri_bid_pow10_u64[k]);
}

static void tsuzuri_bid_u192_add(tsuzuri_bid_u192 *a, const tsuzuri_bid_u192 *b) {
    u128 s0 = (u128)a->w[0] + b->w[0];
    a->w[0] = (u64)s0;
    u128 s1 = (u128)a->w[1] + b->w[1] + (s0 >> 64);
    a->w[1] = (u64)s1;
    a->w[2] = a->w[2] + b->w[2] + (u64)(s1 >> 64);
}

static int tsuzuri_bid_u192_cmp(const tsuzuri_bid_u192 *a, const tsuzuri_bid_u192 *b) {
    if (a->w[2] != b->w[2]) return a->w[2] > b->w[2] ? 1 : -1;
    if (a->w[1] != b->w[1]) return a->w[1] > b->w[1] ? 1 : -1;
    if (a->w[0] != b->w[0]) return a->w[0] > b->w[0] ? 1 : -1;
    return 0;
}

static void tsuzuri_bid_u192_sub(tsuzuri_bid_u192 *a, const tsuzuri_bid_u192 *b) {
    u64 borrow0 = a->w[0] < b->w[0];
    a->w[0] -= b->w[0];
    u64 sub1 = b->w[1] + borrow0;
    u64 borrow1 = (a->w[1] < b->w[1]) || (borrow0 && a->w[1] == b->w[1]);
    a->w[1] -= sub1;
    a->w[2] -= b->w[2] + borrow1;
}

static u64 tsuzuri_bid_u192_div_u32(tsuzuri_bid_u192 *a, u32 d) {
    u64 rem = 0;
    for (int i = 2; i >= 0; --i) {
        u64 hi = rem, lo = a->w[i];
        u64 w_hi = (hi << 32) | (lo >> 32);
        u64 q_hi = w_hi / d;
        rem = w_hi % d;
        u64 w_lo = (rem << 32) | (u32)lo;
        u64 q_lo = w_lo / d;
        rem = w_lo % d;
        a->w[i] = (q_hi << 32) | q_lo;
    }
    return rem;
}

static u64 tsuzuri_bid64_pack_u192(tsuzuri_bid_u192 v, int exponent, int neg) {
    if (!v.w[2]) {
        return tsuzuri_bid64_pack_u128(((u128)v.w[1] << 64) | v.w[0], exponent, neg);
    }
    /* Compute exact decimal digit count via division of a scratch copy by 10^9 chunks. */
    tsuzuri_bid_u192 tmp = v;
    int extra = 0;
    while (tmp.w[2]) {
        tsuzuri_bid_u192_div_u32(&tmp, 1000000000U);
        extra += 9;
    }
    int digits = extra + tsuzuri_bid_digits128(((u128)tmp.w[1] << 64) | tmp.w[0]);
    int quantum = digits + exponent - 16;
    if (quantum < -398) quantum = -398;
    if (quantum > 369) return tsuzuri_bid64_special(1, neg);
    int drop = quantum - exponent;
    if (drop > digits) return tsuzuri_bid64_encode(neg, quantum, 0);
    /* Drop digits in chunks of 9, tracking sticky remainder, until `drop <= 9`. */
    int sticky = 0;
    while (drop > 9) {
        if (tsuzuri_bid_u192_div_u32(&v, 1000000000U) != 0) sticky = 1;
        drop -= 9;
    }
    u32 d = (u32)tsuzuri_bid_pow10_u64[drop];
    u64 rem = tsuzuri_bid_u192_div_u32(&v, d);
    u64 q = v.w[0];
    u64 half = d >> 1;
    if (rem > half || (rem == half && (sticky || (q & 1)))) ++q;
    if (q >= 10000000000000000ULL) {
        q /= 10;
        if (++quantum > 369) return tsuzuri_bid64_special(1, neg);
    }
    return tsuzuri_bid64_encode(neg, quantum, q);
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_fma(u32 left, u32 right, u32 addend) {
    tsuzuri_bid32_dec a = tsuzuri_bid32_unpack(left), b = tsuzuri_bid32_unpack(right), c = tsuzuri_bid32_unpack(addend);
    int neg = a.neg ^ b.neg;
    if (a.special == 2 || b.special == 2 || c.special == 2) return tsuzuri_bid32_special(2, neg);
    if (a.special || b.special) {
        if ((!a.special && !a.coeff) || (!b.special && !b.coeff)) return tsuzuri_bid32_special(2, neg);
        if (c.special && c.neg != neg) return tsuzuri_bid32_special(2, neg);
        return tsuzuri_bid32_special(1, neg);
    }
    if (c.special) return tsuzuri_bid32_special(1, c.neg);
    u64 prod = (u64)a.coeff * b.coeff;
    int exp = a.exp + b.exp;
    if (!prod && !c.coeff) {
        if (neg != c.neg) neg = 0;
        if (c.exp < exp) exp = c.exp;
        return tsuzuri_bid32_pack_u64(0, exp, neg);
    }
    if (!prod) return tsuzuri_bid32_pack_u64(c.coeff, c.exp, c.neg);
    if (!c.coeff) return tsuzuri_bid32_pack_u64(prod, exp, neg);
    /* prod < 10^14, c.coeff < 10^7; u128 holds up to 38 digits! */
    if (exp >= c.exp) {
        int delta = exp - c.exp;
        int dp = tsuzuri_bid_digits64(prod);
        if (dp + delta <= 36) {
            u128 sp = (u128)prod * tsuzuri_bid_pow10_u128(delta);
            if (neg == c.neg) return tsuzuri_bid32_pack_u128(sp + c.coeff, c.exp, neg);
            if (sp == c.coeff) return tsuzuri_bid32_pack_u64(0, c.exp, 0);
            if (sp > c.coeff) return tsuzuri_bid32_pack_u128(sp - c.coeff, c.exp, neg);
            return tsuzuri_bid32_pack_u128(c.coeff - sp, c.exp, c.neg);
        }
        int shift = 16 - dp;
        u64 base = prod * tsuzuri_bid_pow10_u64[shift];
        return tsuzuri_bid32_pack_u64(neg == c.neg ? base + 1 : base - 1, exp - shift, neg);
    } else {
        int delta = c.exp - exp;
        int dc = tsuzuri_bid_digits64(c.coeff);
        if (dc + delta <= 36) {
            u128 sc = (u128)c.coeff * tsuzuri_bid_pow10_u128(delta);
            if (c.neg == neg) return tsuzuri_bid32_pack_u128(sc + prod, exp, c.neg);
            if (sc == prod) return tsuzuri_bid32_pack_u64(0, exp, 0);
            if (sc > prod) return tsuzuri_bid32_pack_u128(sc - prod, exp, c.neg);
            return tsuzuri_bid32_pack_u128(prod - sc, exp, neg);
        }
        int shift = 10 - dc;
        u64 base = (u64)c.coeff * tsuzuri_bid_pow10_u64[shift];
        return tsuzuri_bid32_pack_u64(c.neg == neg ? base + 1 : base - 1, c.exp - shift, c.neg);
    }
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_fma(u64 left, u64 right, u64 addend) {
    tsuzuri_bid64_dec a = tsuzuri_bid64_unpack(left), b = tsuzuri_bid64_unpack(right), c = tsuzuri_bid64_unpack(addend);
    int neg = a.neg ^ b.neg;
    if (a.special == 2 || b.special == 2 || c.special == 2) return tsuzuri_bid64_special(2, neg);
    if (a.special || b.special) {
        if ((!a.special && !a.coeff) || (!b.special && !b.coeff)) return tsuzuri_bid64_special(2, neg);
        if (c.special && c.neg != neg) return tsuzuri_bid64_special(2, neg);
        return tsuzuri_bid64_special(1, neg);
    }
    if (c.special) return tsuzuri_bid64_special(1, c.neg);
    u128 prod = (u128)a.coeff * b.coeff;
    int exp = a.exp + b.exp;
    if (!prod && !c.coeff) {
        if (neg != c.neg) neg = 0;
        if (c.exp < exp) exp = c.exp;
        return tsuzuri_bid64_pack_u128(0, exp, neg);
    }
    if (!prod) return tsuzuri_bid64_pack_u128(c.coeff, c.exp, c.neg);
    if (!c.coeff) return tsuzuri_bid64_pack_u128(prod, exp, neg);
    if (exp >= c.exp) {
        int delta = exp - c.exp;
        int dp = tsuzuri_bid_digits128(prod);
        if (dp + delta <= 56) {
            tsuzuri_bid_u192 up = tsuzuri_bid_u192_from128(prod);
            tsuzuri_bid_u192_mul_pow10(&up, delta);
            tsuzuri_bid_u192 uc = tsuzuri_bid_u192_from128(c.coeff);
            if (neg == c.neg) {
                tsuzuri_bid_u192_add(&up, &uc);
                return tsuzuri_bid64_pack_u192(up, c.exp, neg);
            }
            int cmp = tsuzuri_bid_u192_cmp(&up, &uc);
            if (!cmp) return tsuzuri_bid64_pack_u128(0, c.exp, 0);
            if (cmp > 0) {
                tsuzuri_bid_u192_sub(&up, &uc);
                return tsuzuri_bid64_pack_u192(up, c.exp, neg);
            }
            tsuzuri_bid_u192_sub(&uc, &up);
            return tsuzuri_bid64_pack_u192(uc, c.exp, c.neg);
        }
        int shift = 35 - dp;
        u128 base = prod * tsuzuri_bid_pow10_u128(shift);
        return tsuzuri_bid64_pack_u128(neg == c.neg ? base + 1 : base - 1, exp - shift, neg);
    } else {
        int delta = c.exp - exp;
        int dc = tsuzuri_bid_digits64(c.coeff);
        if (dc + delta <= 56) {
            tsuzuri_bid_u192 uc = tsuzuri_bid_u192_from128(c.coeff);
            tsuzuri_bid_u192_mul_pow10(&uc, delta);
            tsuzuri_bid_u192 up = tsuzuri_bid_u192_from128(prod);
            if (c.neg == neg) {
                tsuzuri_bid_u192_add(&uc, &up);
                return tsuzuri_bid64_pack_u192(uc, exp, c.neg);
            }
            int cmp = tsuzuri_bid_u192_cmp(&uc, &up);
            if (!cmp) return tsuzuri_bid64_pack_u128(0, exp, 0);
            if (cmp > 0) {
                tsuzuri_bid_u192_sub(&uc, &up);
                return tsuzuri_bid64_pack_u192(uc, exp, c.neg);
            }
            tsuzuri_bid_u192_sub(&up, &uc);
            return tsuzuri_bid64_pack_u192(up, exp, neg);
        }
        int shift = 19 - dc;
        u64 base = c.coeff * tsuzuri_bid_pow10_u64[shift];
        return tsuzuri_bid64_pack_u128(c.neg == neg ? base + 1 : base - 1, c.exp - shift, c.neg);
    }
}

static u64 tsuzuri_bid_isqrt64(u64 n) {
    u64 lo = 0, hi = 10000000ULL;
    while (hi - lo > 1) {
        u64 mid = lo + ((hi - lo) >> 1);
        if (mid * mid <= n) lo = mid;
        else hi = mid;
    }
    return lo;
}

static u64 tsuzuri_bid_isqrt128_d64(u128 n) {
    /* Result is in [0, 10^16). Binary search takes 54 mul-compare steps (~30 cycles, zero division). */
    u64 lo = 0, hi = 10000000000000000ULL;
    while (hi - lo > 1) {
        u64 mid = lo + ((hi - lo) >> 1);
        if ((u128)mid * mid <= n) lo = mid;
        else hi = mid;
    }
    return lo;
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_unary(u32 raw, int operation) {
    tsuzuri_bid32_dec v = tsuzuri_bid32_unpack(raw);
    if (v.special == 2 || (v.special == 1 && (operation != 0 || !v.neg)) || (!v.special && !v.coeff)) {
        return raw;
    }
    if (operation == 0) {
        if (v.neg) return tsuzuri_bid32_special(2, 0);
        int d = tsuzuri_bid_digits64(v.coeff);
        int exp_sum = (d - 1) + v.exp;
        int quantum = (exp_sum >= 0 ? exp_sum / 2 : (exp_sum - 1) / 2) - 6;
        int scale = v.exp - 2 * quantum;
        u64 num = (u64)v.coeff * tsuzuri_bid_pow10_u64[scale];
        u64 root = tsuzuri_bid_isqrt64(num);
        if (num - root * root > root) ++root;
        return tsuzuri_bid32_pack_u64(root, quantum, 0);
    }
    if (v.exp >= 0) return raw;
    int k = -v.exp;
    if (k > 7) {
        int inc = (operation == 1 && v.neg) || (operation == 2 && !v.neg);
        return tsuzuri_bid32_encode(v.neg, 0, inc ? 1U : 0U);
    }
    u32 denom = (u32)tsuzuri_bid_pow10_u64[k];
    u32 integral = v.coeff / denom, rem = v.coeff % denom;
    if (!rem) return raw;
    int inc = (operation == 1 && v.neg) || (operation == 2 && !v.neg);
    if (operation == 4 || operation == 5) {
        u64 twice = (u64)rem * 2;
        inc = twice > denom || (twice == denom && (operation == 4 || (integral & 1)));
    }
    if (inc) ++integral;
    return tsuzuri_bid32_encode(v.neg, 0, integral);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_unary(u64 raw, int operation) {
    tsuzuri_bid64_dec v = tsuzuri_bid64_unpack(raw);
    if (v.special == 2 || (v.special == 1 && (operation != 0 || !v.neg)) || (!v.special && !v.coeff)) {
        return raw;
    }
    if (operation == 0) {
        if (v.neg) return tsuzuri_bid64_special(2, 0);
        int d = tsuzuri_bid_digits64(v.coeff);
        int exp_sum = (d - 1) + v.exp;
        int quantum = (exp_sum >= 0 ? exp_sum / 2 : (exp_sum - 1) / 2) - 15;
        int scale = v.exp - 2 * quantum;
        u128 num = (u128)v.coeff * tsuzuri_bid_pow10_u128(scale);
        u64 root = tsuzuri_bid_isqrt128_d64(num);
        if (num - (u128)root * root > root) ++root;
        return tsuzuri_bid64_pack_u128(root, quantum, 0);
    }
    if (v.exp >= 0) return raw;
    int k = -v.exp;
    if (k > 16) {
        int inc = (operation == 1 && v.neg) || (operation == 2 && !v.neg);
        return tsuzuri_bid64_encode(v.neg, 0, inc ? 1ULL : 0ULL);
    }
    u64 denom = tsuzuri_bid_pow10_u64[k];
    u64 integral = v.coeff / denom, rem = v.coeff % denom;
    if (!rem) return raw;
    int inc = (operation == 1 && v.neg) || (operation == 2 && !v.neg);
    if (operation == 4 || operation == 5) {
        u128 twice = (u128)rem * 2;
        inc = twice > denom || (twice == denom && (operation == 4 || (integral & 1)));
    }
    if (inc) ++integral;
    return tsuzuri_bid64_encode(v.neg, 0, integral);
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_hash_canonical(u32 raw) {
    tsuzuri_bid32_dec v = tsuzuri_bid32_unpack(raw);
    if (v.special) return tsuzuri_bid32_special(v.special, v.special == 2 ? 0 : v.neg);
    if (!v.coeff) return 101U << 23;
    while (v.exp < 90 && v.coeff % 10 == 0) {
        v.coeff /= 10;
        ++v.exp;
    }
    return tsuzuri_bid32_encode(v.neg, v.exp, v.coeff);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_hash_canonical(u64 raw) {
    tsuzuri_bid64_dec v = tsuzuri_bid64_unpack(raw);
    if (v.special) return tsuzuri_bid64_special(v.special, v.special == 2 ? 0 : v.neg);
    if (!v.coeff) return 398ULL << 53;
    if (v.exp + 8 <= 369 && v.coeff % 100000000ULL == 0) { v.coeff /= 100000000ULL; v.exp += 8; }
    if (v.exp + 4 <= 369 && v.coeff % 10000ULL == 0) { v.coeff /= 10000ULL; v.exp += 4; }
    if (v.exp + 2 <= 369 && v.coeff % 100ULL == 0) { v.coeff /= 100ULL; v.exp += 2; }
    while (v.exp < 369 && v.coeff % 10 == 0) {
        v.coeff /= 10;
        ++v.exp;
    }
    return tsuzuri_bid64_encode(v.neg, v.exp, v.coeff);
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_from_i64(u64 raw, int is_signed) {
    int neg = is_signed && (raw >> 63);
    u64 mag = neg ? -raw : raw;
    return tsuzuri_bid32_pack_u64(mag, 0, neg);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_from_i64(u64 raw, int is_signed) {
    int neg = is_signed && (raw >> 63);
    u64 mag = neg ? -raw : raw;
    return tsuzuri_bid64_pack_u128(mag, 0, neg);
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_from_i128(u64 lo, u64 hi, int is_signed) {
    u128 val = ((u128)hi << 64) | lo;
    int neg = is_signed && (hi >> 63);
    if (neg) val = -val;
    return tsuzuri_bid32_pack_u128(val, 0, neg);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_from_i128(u64 lo, u64 hi, int is_signed) {
    u128 val = ((u128)hi << 64) | lo;
    int neg = is_signed && (hi >> 63);
    if (neg) val = -val;
    return tsuzuri_bid64_pack_u128(val, 0, neg);
}

static u128 tsuzuri_bid_to_uint128(u64 coeff, int exp, int neg, int special, int width, int is_signed) {
    u128 maximum = mask(width - is_signed);
    if (is_signed && neg) maximum += 1;
    if ((!is_signed && neg) || special == 2) return 0;
    if (special) return neg ? -maximum : maximum;
    if (!coeff) return 0;
    u128 result;
    if (exp >= 0) {
        int d = tsuzuri_bid_digits64(coeff);
        if (d + exp > 39) {
            result = maximum;
        } else if (d + exp == 39 && coeff >= 3402823669209384635ULL / tsuzuri_bid_pow10_u64[19 - d]) {
            /* Near 2^128: check with u128 if exp <= 38 else saturate. */
            if (exp > 38) result = maximum;
            else {
                u128 p10 = tsuzuri_bid_pow10_u128(exp);
                u128 lim_div = maximum;
                tsuzuri_bid_div128_u64(&lim_div, coeff);
                result = p10 > lim_div ? maximum : (u128)coeff * p10;
            }
        } else {
            u128 p10 = tsuzuri_bid_pow10_u128(exp);
            u128 prod = (u128)coeff * p10;
            result = prod >= maximum ? maximum : prod;
        }
    } else {
        int drop = -exp;
        if (drop >= 17) result = 0;
        else {
            u64 q = coeff / tsuzuri_bid_pow10_u64[drop];
            result = q >= maximum ? maximum : q;
        }
    }
    return neg ? -result : result;
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid32_to_i64(u32 raw, int width, int is_signed) {
    tsuzuri_bid32_dec v = tsuzuri_bid32_unpack(raw);
    return (u64)tsuzuri_bid_to_uint128(v.coeff, v.exp, v.neg, v.special, width, is_signed);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_to_i64(u64 raw, int width, int is_signed) {
    tsuzuri_bid64_dec v = tsuzuri_bid64_unpack(raw);
    return (u64)tsuzuri_bid_to_uint128(v.coeff, v.exp, v.neg, v.special, width, is_signed);
}

__attribute__((visibility("hidden")))
void tsuzuri_bid32_to_i128(u64 *out_lo, u64 *out_hi, u32 raw, int is_signed) {
    tsuzuri_bid32_dec v = tsuzuri_bid32_unpack(raw);
    u128 res = tsuzuri_bid_to_uint128(v.coeff, v.exp, v.neg, v.special, 128, is_signed);
    *out_lo = (u64)res;
    *out_hi = (u64)(res >> 64);
}

__attribute__((visibility("hidden")))
void tsuzuri_bid64_to_i128(u64 *out_lo, u64 *out_hi, u64 raw, int is_signed) {
    tsuzuri_bid64_dec v = tsuzuri_bid64_unpack(raw);
    u128 res = tsuzuri_bid_to_uint128(v.coeff, v.exp, v.neg, v.special, 128, is_signed);
    *out_lo = (u64)res;
    *out_hi = (u64)(res >> 64);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid32_to_bid64(u32 raw) {
    tsuzuri_bid32_dec v = tsuzuri_bid32_unpack(raw);
    if (v.special) return tsuzuri_bid64_special(v.special, v.neg);
    return tsuzuri_bid64_pack_u128(v.coeff, v.exp, v.neg);
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid64_to_bid32(u64 raw) {
    tsuzuri_bid64_dec v = tsuzuri_bid64_unpack(raw);
    if (v.special) return tsuzuri_bid32_special(v.special, v.neg);
    return tsuzuri_bid32_pack_u64(v.coeff, v.exp, v.neg);
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_to_f32(u32 raw) {
    tsuzuri_bid32_dec v = tsuzuri_bid32_unpack(raw);
    u32 sign = (u32)v.neg << 31;
    if (v.special == 2) return sign | 0x7fc00000U;
    if (v.special == 1) return sign | 0x7f800000U;
    if (!v.coeff) return sign;
    u64 out = 0;
    if (eisel_lemire(v.coeff, v.exp, 23, &out)) return sign | (u32)out;
    unsigned char in_buf[4], out_buf[4];
    store(in_buf, raw, 32);
    tsuzuri_soft_cast(out_buf, in_buf, 4, 1);
    return (u32)load(out_buf, 32);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid32_to_f64(u32 raw) {
    tsuzuri_bid32_dec v = tsuzuri_bid32_unpack(raw);
    u64 sign = (u64)v.neg << 63;
    if (v.special == 2) return sign | 0x7ff8000000000000ULL;
    if (v.special == 1) return sign | 0x7ff0000000000000ULL;
    if (!v.coeff) return sign;
    u64 out = 0;
    if (eisel_lemire(v.coeff, v.exp, 52, &out)) return sign | out;
    unsigned char in_buf[4], out_buf[8];
    store(in_buf, raw, 32);
    tsuzuri_soft_cast(out_buf, in_buf, 4, 2);
    return (u64)load(out_buf, 64);
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid64_to_f32(u64 raw) {
    tsuzuri_bid64_dec v = tsuzuri_bid64_unpack(raw);
    u32 sign = (u32)v.neg << 31;
    if (v.special == 2) return sign | 0x7fc00000U;
    if (v.special == 1) return sign | 0x7f800000U;
    if (!v.coeff) return sign;
    u64 out = 0;
    if (eisel_lemire(v.coeff, v.exp, 23, &out)) return sign | (u32)out;
    unsigned char in_buf[8], out_buf[4];
    store(in_buf, raw, 64);
    tsuzuri_soft_cast(out_buf, in_buf, 5, 1);
    return (u32)load(out_buf, 32);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_to_f64(u64 raw) {
    tsuzuri_bid64_dec v = tsuzuri_bid64_unpack(raw);
    u64 sign = (u64)v.neg << 63;
    if (v.special == 2) return sign | 0x7ff8000000000000ULL;
    if (v.special == 1) return sign | 0x7ff0000000000000ULL;
    if (!v.coeff) return sign;
    u64 out = 0;
    if (eisel_lemire(v.coeff, v.exp, 52, &out)) return sign | out;
    unsigned char in_buf[8], out_buf[8];
    store(in_buf, raw, 64);
    tsuzuri_soft_cast(out_buf, in_buf, 5, 2);
    return (u64)load(out_buf, 64);
}

static const u64 tsuzuri_bid_pow5_small[28] = {
    1ULL, 5ULL, 25ULL, 125ULL, 625ULL, 3125ULL, 15625ULL, 78125ULL,
    390625ULL, 1953125ULL, 9765625ULL, 48828125ULL, 244140625ULL, 1220703125ULL,
    6103515625ULL, 30517578125ULL, 152587890625ULL, 762939453125ULL,
    3814697265625ULL, 19073486328125ULL, 95367431640625ULL, 476837158203125ULL,
    2384185791015625ULL, 11920928955078125ULL, 59604644775390625ULL,
    298023223876953125ULL, 1490116119384765625ULL, 7450580596923828125ULL,
};

static u32 tsuzuri_bid32_pack_dyadic(u128 v, int e, int neg) {
    /* Packs exact value `v * 10^e` (`v > 0, e < 0`) with target preferred quantum `0`, matching `tsuzuri_soft_cast`. */
    int digits = tsuzuri_bid_digits128(v);
    int quantum = digits + e - 7;
    if (quantum < -101) quantum = -101;
    if (quantum > 90) return tsuzuri_bid32_special(1, neg);
    int scale = e - quantum;
    u64 q;
    if (scale >= 0) {
        q = (u64)v * tsuzuri_bid_pow10_u64[scale];
    } else {
        int drop = -scale;
        q = drop > digits ? 0 : (u64)tsuzuri_bid_round_pow10_u128(v, drop);
    }
    if (q >= 10000000ULL) {
        q /= 10;
        if (++quantum > 90) return tsuzuri_bid32_special(1, neg);
    }
    while (quantum < 0 && quantum < 90 && q && q % 10 == 0) {
        q /= 10;
        ++quantum;
    }
    return tsuzuri_bid32_encode(neg, quantum, (u32)q);
}

static u64 tsuzuri_bid64_pack_dyadic(u128 v, int e, int neg) {
    /* Packs exact value `v * 10^e` (`v > 0, e < 0`) with target preferred quantum `0`, matching `tsuzuri_soft_cast`. */
    int digits = tsuzuri_bid_digits128(v);
    int quantum = digits + e - 16;
    if (quantum < -398) quantum = -398;
    if (quantum > 369) return tsuzuri_bid64_special(1, neg);
    int scale = e - quantum;
    u64 q;
    if (scale >= 0) {
        q = (u64)v * tsuzuri_bid_pow10_u64[scale];
    } else {
        int drop = -scale;
        q = drop > digits ? 0 : (u64)tsuzuri_bid_round_pow10_u128(v, drop);
    }
    if (q >= 10000000000000000ULL) {
        q /= 10;
        if (++quantum > 369) return tsuzuri_bid64_special(1, neg);
    }
    while (quantum < 0 && quantum < 369 && q && q % 10 == 0) {
        q /= 10;
        ++quantum;
    }
    return tsuzuri_bid64_encode(neg, quantum, q);
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_from_f32(u32 raw) {
    int neg = (int)(raw >> 31);
    u32 mag = raw & 0x7fffffffU;
    int bexp = (int)(mag >> 23);
    u32 frac = mag & 0x7fffffU;
    if (bexp == 255) return tsuzuri_bid32_special(frac ? 2 : 1, neg);
    if (!mag) return tsuzuri_bid32_encode(neg, 0, 0);
    int e = (bexp ? bexp - 150 : -149);
    u64 m = bexp ? (frac | (1U << 23)) : frac;
    int tz = __builtin_ctz((u32)m);
    m >>= tz;
    e += tz;
    if (e >= 0 && e <= 40) return tsuzuri_bid32_pack_u64(m << e, 0, neg);
    if (e < 0 && -e <= 27) return tsuzuri_bid32_pack_dyadic((u128)m * tsuzuri_bid_pow5_small[-e], e, neg);
    unsigned char in_buf[4], out_buf[4];
    store(in_buf, raw, 32);
    tsuzuri_soft_cast(out_buf, in_buf, 1, 4);
    return (u32)load(out_buf, 32);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_from_f32(u32 raw) {
    int neg = (int)(raw >> 31);
    u32 mag = raw & 0x7fffffffU;
    int bexp = (int)(mag >> 23);
    u32 frac = mag & 0x7fffffU;
    if (bexp == 255) return tsuzuri_bid64_special(frac ? 2 : 1, neg);
    if (!mag) return tsuzuri_bid64_encode(neg, 0, 0);
    int e = (bexp ? bexp - 150 : -149);
    u64 m = bexp ? (frac | (1U << 23)) : frac;
    int tz = __builtin_ctz((u32)m);
    m >>= tz;
    e += tz;
    if (e >= 0 && e <= 103) return tsuzuri_bid64_pack_u128((u128)m << e, 0, neg);
    if (e < 0 && -e <= 27) return tsuzuri_bid64_pack_dyadic((u128)m * tsuzuri_bid_pow5_small[-e], e, neg);
    unsigned char in_buf[4], out_buf[8];
    store(in_buf, raw, 32);
    tsuzuri_soft_cast(out_buf, in_buf, 1, 5);
    return (u64)load(out_buf, 64);
}

__attribute__((visibility("hidden")))
u32 tsuzuri_bid32_from_f64(u64 raw) {
    int neg = (int)(raw >> 63);
    u64 mag = raw & 0x7fffffffffffffffULL;
    int bexp = (int)(mag >> 52);
    u64 frac = mag & ((1ULL << 52) - 1);
    if (bexp == 2047) return tsuzuri_bid32_special(frac ? 2 : 1, neg);
    if (!mag) return tsuzuri_bid32_encode(neg, 0, 0);
    int e = (bexp ? bexp - 1075 : -1074);
    u64 m = bexp ? (frac | (1ULL << 52)) : frac;
    int tz = 63 - tsuzuri_bid_clz64(m & -m);
    m >>= tz;
    e += tz;
    if (e >= 0 && e <= 74) {
        u128 v = (u128)m << e;
        return tsuzuri_bid32_from_i128((u64)v, (u64)(v >> 64), 0) | ((u32)neg << 31);
    }
    if (e < 0 && -e <= 27) return tsuzuri_bid32_pack_dyadic((u128)m * tsuzuri_bid_pow5_small[-e], e, neg);
    unsigned char in_buf[8], out_buf[4];
    store(in_buf, raw, 64);
    tsuzuri_soft_cast(out_buf, in_buf, 2, 4);
    return (u32)load(out_buf, 32);
}

__attribute__((visibility("hidden")))
u64 tsuzuri_bid64_from_f64(u64 raw) {
    int neg = (int)(raw >> 63);
    u64 mag = raw & 0x7fffffffffffffffULL;
    int bexp = (int)(mag >> 52);
    u64 frac = mag & ((1ULL << 52) - 1);
    if (bexp == 2047) return tsuzuri_bid64_special(frac ? 2 : 1, neg);
    if (!mag) return tsuzuri_bid64_encode(neg, 0, 0);
    int e = (bexp ? bexp - 1075 : -1074);
    u64 m = bexp ? (frac | (1ULL << 52)) : frac;
    int tz = 63 - tsuzuri_bid_clz64(m & -m);
    m >>= tz;
    e += tz;
    if (e >= 0 && e <= 74) return tsuzuri_bid64_pack_u128((u128)m << e, 0, neg);
    if (e < 0 && -e <= 27) return tsuzuri_bid64_pack_dyadic((u128)m * tsuzuri_bid_pow5_small[-e], e, neg);
    unsigned char in_buf[8], out_buf[8];
    store(in_buf, raw, 64);
    tsuzuri_soft_cast(out_buf, in_buf, 2, 5);
    return (u64)load(out_buf, 64);
}

static int tsuzuri_bid_digits_reversed(char *digits, u64 coeff) {
    int count = 0;
    while (coeff >= 100) {
        u32 pair = (u32)(coeff % 100);
        coeff /= 100;
        digits[count++] = (char)('0' + pair % 10);
        digits[count++] = (char)('0' + pair / 10);
    }
    if (coeff >= 10) {
        u32 pair = (u32)coeff;
        digits[count++] = (char)('0' + pair % 10);
        digits[count++] = (char)('0' + pair / 10);
    } else {
        digits[count++] = (char)('0' + coeff);
    }
    return count;
}

__attribute__((visibility("hidden")))
int tsuzuri_bid32_format(char *out, u32 raw) {
    tsuzuri_bid32_dec v = tsuzuri_bid32_unpack(raw);
    if (v.special == 2) { out[0] = 'n'; out[1] = 'a'; out[2] = 'n'; return 3; }
    int length = 0;
    if (v.neg) out[length++] = '-';
    if (v.special) {
        out[length] = 'i'; out[length + 1] = 'n'; out[length + 2] = 'f';
        return length + 3;
    }
    if (!v.coeff) { out[length++] = '0'; return length; }
    char digits[16];
    int count = tsuzuri_bid_digits_reversed(digits, v.coeff);
    return layout_decimal(out, length, digits, count, v.exp);
}

__attribute__((visibility("hidden")))
int tsuzuri_bid64_format(char *out, u64 raw) {
    tsuzuri_bid64_dec v = tsuzuri_bid64_unpack(raw);
    if (v.special == 2) { out[0] = 'n'; out[1] = 'a'; out[2] = 'n'; return 3; }
    int length = 0;
    if (v.neg) out[length++] = '-';
    if (v.special) {
        out[length] = 'i'; out[length + 1] = 'n'; out[length + 2] = 'f';
        return length + 3;
    }
    if (!v.coeff) { out[length++] = '0'; return length; }
    char digits[24];
    int count = tsuzuri_bid_digits_reversed(digits, v.coeff);
    return layout_decimal(out, length, digits, count, v.exp);
}

__attribute__((visibility("hidden")))
int tsuzuri_bid32_format_spec(char *out, u32 raw, int flags, int precision) {
    tsuzuri_bid32_dec v = tsuzuri_bid32_unpack(raw);
    int plus = flags & 1, style = (flags >> 4) & 15;
    if (v.special == 2) { out[0] = 'n'; out[1] = 'a'; out[2] = 'n'; return 3; }
    if (v.special) {
        int length = signed_prefix(out, v.neg, plus);
        out[length] = 'i'; out[length + 1] = 'n'; out[length + 2] = 'f';
        return length + 3;
    }
    if (style != 1 && style != 2) {
        int length = v.neg ? 0 : signed_prefix(out, 0, plus);
        return length + tsuzuri_bid32_format(out + length, raw);
    }
    unsigned char buf[4];
    store(buf, raw, 32);
    return tsuzuri_soft_format_spec(out, buf, 4, flags, precision);
}

__attribute__((visibility("hidden")))
int tsuzuri_bid64_format_spec(char *out, u64 raw, int flags, int precision) {
    tsuzuri_bid64_dec v = tsuzuri_bid64_unpack(raw);
    int plus = flags & 1, style = (flags >> 4) & 15;
    if (v.special == 2) { out[0] = 'n'; out[1] = 'a'; out[2] = 'n'; return 3; }
    if (v.special) {
        int length = signed_prefix(out, v.neg, plus);
        out[length] = 'i'; out[length + 1] = 'n'; out[length + 2] = 'f';
        return length + 3;
    }
    if (style != 1 && style != 2) {
        int length = v.neg ? 0 : signed_prefix(out, 0, plus);
        return length + tsuzuri_bid64_format(out + length, raw);
    }
    unsigned char buf[8];
    store(buf, raw, 64);
    return tsuzuri_soft_format_spec(out, buf, 5, flags, precision);
}

/* Fast BID parser for decimal strings without `_` separators: single-pass u64 with sticky digit. */
static int tsuzuri_bid_parse_fast(const char *input, u64 length, int is_64, u64 *out_raw) {
    if (!length || length > 4096) return 0;
    u64 index = 0;
    int neg = input[0] == '-';
    if (neg || input[0] == '+') ++index;
    if (index == length) return 0;
    if (length - index == 3) {
        const char *p = input + index;
        if (p[0] == 'i' && p[1] == 'n' && p[2] == 'f') {
            *out_raw = is_64 ? tsuzuri_bid64_special(1, neg) : tsuzuri_bid32_special(1, neg);
            return 1;
        }
        if (p[0] == 'n' && p[1] == 'a' && p[2] == 'n') {
            *out_raw = is_64 ? tsuzuri_bid64_special(2, 0) : tsuzuri_bid32_special(2, 0);
            return 1;
        }
    }
    u64 w = 0;
    int sig_digits = 0, extra_digits = 0, sticky = 0;
    int fractional = 0, seen = 0, point = 0;
    while (index < length) {
        char c = input[index];
        if (c == '_') return -1;
        if (c == '.' && !point) { point = 1; ++index; continue; }
        if (c < '0' || c > '9') break;
        seen = 1;
        if (point) ++fractional;
        if (w || c != '0') {
            if (sig_digits < 18) {
                w = w * 10 + (u32)(c - '0');
                ++sig_digits;
            } else {
                if (c != '0') sticky = 1;
                ++extra_digits;
            }
        }
        ++index;
    }
    if (!seen) return 0;
    long long exp = 0;
    if (index < length && (input[index] == 'e' || input[index] == 'E')) {
        ++index;
        int esign = index < length && input[index] == '-';
        if (index < length && (esign || input[index] == '+')) ++index;
        int ecount = 0;
        while (index < length) {
            char c = input[index];
            if (c == '_') return -1;
            if (c < '0' || c > '9') break;
            if (exp < 100000) exp = exp * 10 + (c - '0');
            ++ecount;
            ++index;
        }
        if (!ecount) return 0;
        if (esign) exp = -exp;
    }
    if (index != length) return 0;
    exp -= fractional;
    int min_exp = is_64 ? -398 : -101;
    int max_exp = is_64 ? 369 : 90;
    int precision = is_64 ? 16 : 7;
    if (!w) {
        int q = exp < min_exp ? min_exp : exp > max_exp ? max_exp : (int)exp;
        *out_raw = is_64 ? tsuzuri_bid64_encode(neg, q, 0) : tsuzuri_bid32_encode(neg, q, 0);
        return 1;
    }
    int total_sig = sig_digits + extra_digits;
    long long adjusted = (long long)(total_sig - 1) + exp;
    int adj_max = max_exp + precision - 1;
    int adj_min = min_exp - 1;
    if (adjusted > adj_max) return 0;
    if (adjusted < adj_min) {
        *out_raw = is_64 ? tsuzuri_bid64_encode(neg, min_exp, 0) : tsuzuri_bid32_encode(neg, min_exp, 0);
        return 1;
    }
    u64 coeff_in = w;
    int exp_in;
    if (extra_digits > 0) {
        coeff_in = w * 10 + (u64)sticky;
        exp_in = (int)(exp + extra_digits - 1);
    } else {
        exp_in = (int)exp;
    }
    if (is_64) {
        u64 raw = tsuzuri_bid64_pack_u128(coeff_in, exp_in, neg);
        if ((raw & 0x7fffffffffffffffULL) == tsuzuri_bid64_special(1, 0)) return 0;
        *out_raw = raw;
    } else {
        u32 raw = tsuzuri_bid32_pack_u64(coeff_in, exp_in, neg);
        if ((raw & 0x7fffffffU) == tsuzuri_bid32_special(1, 0)) return 0;
        *out_raw = raw;
    }
    return 1;
}

__attribute__((visibility("hidden")))
int tsuzuri_bid32_parse(u32 *out, const char *input, u64 length) {
    u64 raw = 0;
    int r = tsuzuri_bid_parse_fast(input, length, 0, &raw);
    if (r >= 0) {
        if (r) *out = (u32)raw;
        return r;
    }
    unsigned char buf[4];
    if (!tsuzuri_soft_parse(buf, input, length, 4)) return 0;
    *out = (u32)load(buf, 32);
    return 1;
}

__attribute__((visibility("hidden")))
int tsuzuri_bid64_parse(u64 *out, const char *input, u64 length) {
    u64 raw = 0;
    int r = tsuzuri_bid_parse_fast(input, length, 1, &raw);
    if (r >= 0) {
        if (r) *out = raw;
        return r;
    }
    unsigned char buf[8];
    if (!tsuzuri_soft_parse(buf, input, length, 5)) return 0;
    *out = (u64)load(buf, 64);
    return 1;
}

/* =========================================================================
   D15: Exact decimal fixed-point primitives fix64<S> (0..=18) and
   fix128<S> (0..=38). Multiplication and division use double-width
   intermediates (128-bit for fix64, 256-bit u64[4] for fix128) with
   symmetric round-to-nearest ties-to-even, truncation, or exact modes.
   ========================================================================= */

typedef struct { u64 w[4]; } tsuzuri_fix_u256;

static inline tsuzuri_fix_u256 tsuzuri_fix_u256_zero(void) {
    tsuzuri_fix_u256 z = {{0, 0, 0, 0}};
    return z;
}

static inline tsuzuri_fix_u256 tsuzuri_fix_u256_from128(u128 v) {
    tsuzuri_fix_u256 r = {{ (u64)v, (u64)(v >> 64), 0, 0 }};
    return r;
}

static tsuzuri_fix_u256 tsuzuri_fix_u256_mul128(u128 a, u128 b) {
    u64 a0 = (u64)a, a1 = (u64)(a >> 64);
    u64 b0 = (u64)b, b1 = (u64)(b >> 64);
    u128 p00 = (u128)a0 * b0;
    u128 p01 = (u128)a0 * b1;
    u128 p10 = (u128)a1 * b0;
    u128 p11 = (u128)a1 * b1;
    tsuzuri_fix_u256 r;
    r.w[0] = (u64)p00;
    u128 mid = (p00 >> 64) + (u64)p01 + (u64)p10;
    r.w[1] = (u64)mid;
    u128 hi = (mid >> 64) + (p01 >> 64) + (p10 >> 64) + (u64)p11;
    r.w[2] = (u64)hi;
    r.w[3] = (u64)((hi >> 64) + (p11 >> 64));
    return r;
}

static int tsuzuri_fix_u256_mul_u64(tsuzuri_fix_u256 *a, u64 m) {
    u64 carry = 0;
    for (int i = 0; i < 4; ++i) {
        u128 prod = (u128)a->w[i] * m + carry;
        a->w[i] = (u64)prod;
        carry = (u64)(prod >> 64);
    }
    return carry != 0;
}

static int tsuzuri_fix_u256_mul_pow10(tsuzuri_fix_u256 *a, int k) {
    while (k >= 19) {
        if (tsuzuri_fix_u256_mul_u64(a, tsuzuri_bid_pow10_u64[19])) return 1;
        k -= 19;
    }
    if (k > 0 && tsuzuri_fix_u256_mul_u64(a, tsuzuri_bid_pow10_u64[k])) return 1;
    return 0;
}

static void tsuzuri_fix_u256_inc(tsuzuri_fix_u256 *a) {
    for (int i = 0; i < 4; ++i) {
        if (++a->w[i] != 0) break;
    }
}

static u32 tsuzuri_fix_u256_div_u32(tsuzuri_fix_u256 *a, u32 d) {
    u64 rem = 0;
    for (int i = 3; i >= 0; --i) {
        u64 hi = (rem << 32) | (a->w[i] >> 32);
        u64 q_hi = hi / d;
        rem = hi % d;
        u64 lo = (rem << 32) | (u32)a->w[i];
        u64 q_lo = lo / d;
        rem = lo % d;
        a->w[i] = (q_hi << 32) | q_lo;
    }
    return (u32)rem;
}

static int tsuzuri_fix_u256_bits(const tsuzuri_fix_u256 *a) {
    for (int i = 3; i >= 0; --i) {
        if (a->w[i]) return i * 64 + (64 - tsuzuri_bid_clz64(a->w[i]));
    }
    return 0;
}

static int tsuzuri_fix_u256_cmp(const tsuzuri_fix_u256 *a, const tsuzuri_fix_u256 *b) {
    for (int i = 3; i >= 0; --i) {
        if (a->w[i] != b->w[i]) return a->w[i] > b->w[i] ? 1 : -1;
    }
    return 0;
}

static void tsuzuri_fix_u256_shl(tsuzuri_fix_u256 *a, int s) {
    if (s <= 0) return;
    int words = s / 64, bits = s % 64;
    for (int i = 3; i >= 0; --i) {
        u64 v = (i >= words) ? a->w[i - words] : 0;
        if (bits && i > words) v = (v << bits) | (a->w[i - words - 1] >> (64 - bits));
        else if (bits) v <<= bits;
        a->w[i] = v;
    }
}

static void tsuzuri_fix_u256_shr1(tsuzuri_fix_u256 *a) {
    a->w[0] = (a->w[0] >> 1) | (a->w[1] << 63);
    a->w[1] = (a->w[1] >> 1) | (a->w[2] << 63);
    a->w[2] = (a->w[2] >> 1) | (a->w[3] << 63);
    a->w[3] >>= 1;
}

static void tsuzuri_fix_u256_sub(tsuzuri_fix_u256 *a, const tsuzuri_fix_u256 *b) {
    u64 borrow = 0;
    for (int i = 0; i < 4; ++i) {
        u64 bi = b->w[i];
        u64 ai = a->w[i];
        u64 diff = ai - bi - borrow;
        borrow = borrow ? (ai <= bi) : (ai < bi);
        a->w[i] = diff;
    }
}

static tsuzuri_fix_u256 tsuzuri_fix_u256_div128(tsuzuri_fix_u256 *rem, u128 den128) {
    tsuzuri_fix_u256 q = tsuzuri_fix_u256_zero();
    tsuzuri_fix_u256 den = tsuzuri_fix_u256_from128(den128);
    int dist = tsuzuri_fix_u256_bits(rem) - tsuzuri_fix_u256_bits(&den);
    if (dist < 0) return q;
    tsuzuri_fix_u256_shl(&den, dist);
    for (int i = dist; i >= 0; --i) {
        if (tsuzuri_fix_u256_cmp(rem, &den) >= 0) {
            tsuzuri_fix_u256_sub(rem, &den);
            q.w[i / 64] |= 1ULL << (i % 64);
        }
        tsuzuri_fix_u256_shr1(&den);
    }
    return q;
}

/* Divides `v` by `10^drop` (`0 <= drop <= 76`) according to `mode`:
   0 = ties-to-even, 1 = trunc, 2 = exact (returns 2 if remainder != 0). */
static int tsuzuri_fix_u256_div_pow10_sticky(tsuzuri_fix_u256 *v, int drop, int mode, int sticky) {
    if (drop <= 0) return (mode == 2 && sticky) ? 2 : 0;
    while (drop > 9) {
        if (tsuzuri_fix_u256_div_u32(v, 1000000000U) != 0) sticky = 1;
        drop -= 9;
    }
    u32 d = (u32)tsuzuri_bid_pow10_u64[drop];
    u32 rem = tsuzuri_fix_u256_div_u32(v, d);
    if (mode == 2 && (rem != 0 || sticky != 0)) return 2;
    if (mode == 0) {
        u32 half = d >> 1;
        if (rem > half || (rem == half && (sticky || (v->w[0] & 1)))) {
            tsuzuri_fix_u256_inc(v);
        }
    }
    return 0;
}

static int tsuzuri_fix_u256_div_pow10(tsuzuri_fix_u256 *v, int drop, int mode) {
    return tsuzuri_fix_u256_div_pow10_sticky(v, drop, mode, 0);
}

/* mode: 0 = ties-to-even, 1 = trunc, 2 = exact, 3 = saturating ties-to-even.
   status_out: 0 = ok, 1 = overflow, 2 = inexact, 3 = div_zero */
__attribute__((visibility("hidden")))
u64 tsuzuri_fix64_mul_mode(u64 a_raw, u64 b_raw, int scale, int mode, int *status_out) {
    int neg_a = (int)(a_raw >> 63), neg_b = (int)(b_raw >> 63);
    int neg = neg_a ^ neg_b;
    u64 ma = neg_a ? -a_raw : a_raw;
    u64 mb = neg_b ? -b_raw : b_raw;
    u128 prod = (u128)ma * mb;
    u128 q = prod;
    if (scale > 0) {
        u64 d = tsuzuri_bid_pow10_u64[scale];
        u64 rem = tsuzuri_bid_div128_u64(&q, d);
        if (mode == 2 && rem != 0) { *status_out = 2; return 0; }
        if (mode == 0 || mode == 3) {
            u64 half = d >> 1;
            if (rem > half || (rem == half && ((u64)q & 1))) ++q;
        }
    }
    if (!q) { *status_out = 0; return 0; }
    u64 max_mag = (1ULL << 63) - (neg ? 0ULL : 1ULL);
    int ovf = (q >> 64) != 0 || (u64)q > max_mag;
    *status_out = ovf ? 1 : 0;
    u64 lo = (ovf && mode == 3) ? max_mag : (u64)q;
    return neg ? -lo : lo;
}

__attribute__((visibility("hidden")))
u64 tsuzuri_fix64_div_mode(u64 a_raw, u64 b_raw, int scale, int mode, int *status_out) {
    if (!b_raw) { *status_out = 3; return 0; }
    int neg_a = (int)(a_raw >> 63), neg_b = (int)(b_raw >> 63);
    int neg = neg_a ^ neg_b;
    u64 ma = neg_a ? -a_raw : a_raw;
    u64 mb = neg_b ? -b_raw : b_raw;
    u128 num = (u128)ma * tsuzuri_bid_pow10_u64[scale];
    u64 rem = tsuzuri_bid_div128_u64(&num, mb);
    u128 q = num;
    if (mode == 2 && rem != 0) { *status_out = 2; return 0; }
    if (mode == 0) {
        u128 twice = (u128)rem * 2;
        if (twice > mb || (twice == mb && ((u64)q & 1))) ++q;
    }
    if (!q) { *status_out = 0; return 0; }
    u64 max_mag = (1ULL << 63) - (neg ? 0ULL : 1ULL);
    *status_out = ((q >> 64) != 0 || (u64)q > max_mag) ? 1 : 0;
    u64 lo = (u64)q;
    return neg ? -lo : lo;
}

__attribute__((visibility("hidden")))
int tsuzuri_fix128_mul_mode(u64 *out_lo, u64 *out_hi, u64 a_lo, u64 a_hi, u64 b_lo, u64 b_hi, int scale, int mode) {
    u128 a = ((u128)a_hi << 64) | a_lo;
    u128 b = ((u128)b_hi << 64) | b_lo;
    int neg_a = (int)(a_hi >> 63), neg_b = (int)(b_hi >> 63);
    int neg = neg_a ^ neg_b;
    u128 ma = neg_a ? -a : a;
    u128 mb = neg_b ? -b : b;
    tsuzuri_fix_u256 prod = tsuzuri_fix_u256_mul128(ma, mb);
    int round_mode = (mode == 3) ? 0 : mode;
    if (tsuzuri_fix_u256_div_pow10(&prod, scale, round_mode) == 2) {
        *out_lo = 0; *out_hi = 0;
        return 2;
    }
    u128 q = ((u128)prod.w[1] << 64) | prod.w[0];
    if (!prod.w[3] && !prod.w[2] && !q) {
        *out_lo = 0; *out_hi = 0;
        return 0;
    }
    u128 max_mag = ((u128)1 << 127) - (neg ? 0 : 1);
    int ovf = (prod.w[3] | prod.w[2]) != 0 || q > max_mag;
    if (ovf && mode == 3) q = max_mag;
    u128 res = neg ? -q : q;
    *out_lo = (u64)res;
    *out_hi = (u64)(res >> 64);
    return ovf ? 1 : 0;
}

__attribute__((visibility("hidden")))
int tsuzuri_fix128_div_mode(u64 *out_lo, u64 *out_hi, u64 a_lo, u64 a_hi, u64 b_lo, u64 b_hi, int scale, int mode) {
    u128 b = ((u128)b_hi << 64) | b_lo;
    if (!b) { *out_lo = 0; *out_hi = 0; return 3; }
    u128 a = ((u128)a_hi << 64) | a_lo;
    int neg_a = (int)(a_hi >> 63), neg_b = (int)(b_hi >> 63);
    int neg = neg_a ^ neg_b;
    u128 ma = neg_a ? -a : a;
    u128 mb = neg_b ? -b : b;
    tsuzuri_fix_u256 num = tsuzuri_fix_u256_from128(ma);
    tsuzuri_fix_u256_mul_pow10(&num, scale);
    tsuzuri_fix_u256 q_wide = tsuzuri_fix_u256_div128(&num, mb);
    int rem_nz = (num.w[0] | num.w[1] | num.w[2] | num.w[3]) != 0;
    if (mode == 2 && rem_nz) {
        *out_lo = 0; *out_hi = 0;
        return 2;
    }
    if (mode == 0 && rem_nz) {
        tsuzuri_fix_u256 twice = num;
        tsuzuri_fix_u256_shl(&twice, 1);
        tsuzuri_fix_u256 den_wide = tsuzuri_fix_u256_from128(mb);
        int cmp = tsuzuri_fix_u256_cmp(&twice, &den_wide);
        if (cmp > 0 || (cmp == 0 && (q_wide.w[0] & 1))) {
            tsuzuri_fix_u256_inc(&q_wide);
        }
    }
    u128 q = ((u128)q_wide.w[1] << 64) | q_wide.w[0];
    if (!q_wide.w[3] && !q_wide.w[2] && !q) {
        *out_lo = 0; *out_hi = 0;
        return 0;
    }
    u128 max_mag = ((u128)1 << 127) - (neg ? 0 : 1);
    int ovf = (q_wide.w[3] | q_wide.w[2]) != 0 || q > max_mag;
    u128 res = neg ? -q : q;
    *out_lo = (u64)res;
    *out_hi = (u64)(res >> 64);
    return ovf ? 1 : 0;
}

/* Rescales `(in_lo, in_hi)` of `fix<from_bits, from_scale>` to `fix<to_bits, to_scale>`.
   mode: 0 = ties-to-even, 1 = trunc, 2 = exact. saturate != 0 clamps on overflow (`as` cast). */
__attribute__((visibility("hidden")))
int tsuzuri_fix_rescale_mode(u64 *out_lo, u64 *out_hi, u64 in_lo, u64 in_hi,
                        int from_bits, int from_scale, int to_bits, int to_scale,
                        int mode, int saturate) {
    u128 raw = from_bits == 128 ? (((u128)in_hi << 64) | in_lo) : (u128)(long long)in_lo;
    int neg = from_bits == 128 ? (int)(in_hi >> 63) : ((long long)in_lo < 0);
    u128 mag = neg ? -raw : raw;
    u128 max_mag = (to_bits == 128 ? ((u128)1 << 127) : ((u128)1 << 63)) - (neg ? 0 : 1);
    if (!mag) {
        *out_lo = 0; *out_hi = 0;
        return 0;
    }
    tsuzuri_fix_u256 w = tsuzuri_fix_u256_from128(mag);
    int ovf_mul = 0;
    if (to_scale > from_scale) {
        ovf_mul = tsuzuri_fix_u256_mul_pow10(&w, to_scale - from_scale);
    } else if (to_scale < from_scale) {
        if (tsuzuri_fix_u256_div_pow10(&w, from_scale - to_scale, mode) == 2) {
            *out_lo = 0; *out_hi = 0;
            return 2;
        }
    }
    u128 q = ((u128)w.w[1] << 64) | w.w[0];
    if (!ovf_mul && !w.w[3] && !w.w[2] && !q) {
        *out_lo = 0; *out_hi = 0;
        return 0;
    }
    int ovf = ovf_mul || (w.w[3] | w.w[2]) != 0 || q > max_mag;
    if (ovf && saturate) q = max_mag;
    u128 res = neg ? -q : q;
    if (to_bits == 64) res = (u64)res;
    *out_lo = (u64)res;
    *out_hi = (u64)(res >> 64);
    return ovf ? 1 : 0;
}

/* Casts any Integer/Binary/Decimal (`from_kind`) to `fix<to_bits, to_scale>` (ties-to-even, saturating, NaN -> 0). */
__attribute__((visibility("hidden")))
void tsuzuri_fix_from_numeric(u64 *out_lo, u64 *out_hi, const unsigned char *input,
                         int from_kind, int to_bits, int to_scale) {
    tzrt_format src = format(from_kind);
    tzrt_number v = decode(input, src);
    if (v.special == 2) { *out_lo = 0; *out_hi = 0; return; }
    u128 max_mag = (to_bits == 128 ? ((u128)1 << 127) : ((u128)1 << 63)) - (v.negative ? 0 : 1);
    u128 q;
    if (v.special == 1) {
        q = max_mag;
    } else if (!v.coefficient.n) {
        *out_lo = 0; *out_hi = 0;
        return;
    } else {
        tzrt_big num, den;
        rational(&v, src.base, &num, &den);
        tzrt_big scaled = decimal_scaled(&num, &den, to_scale);
        tzrt_big lim = small(max_mag);
        if (compare(&scaled, &lim) >= 0) q = max_mag;
        else q = narrow(&scaled);
    }
    if (!q) { *out_lo = 0; *out_hi = 0; return; }
    u128 res = v.negative ? -q : q;
    if (to_bits == 64) res = (u64)res;
    *out_lo = (u64)res;
    *out_hi = (u64)(res >> 64);
}

/* Casts `fix<from_bits, from_scale>` to any Integer/Binary/Decimal (`to_kind`). */
__attribute__((visibility("hidden")))
void tsuzuri_fix_to_numeric(unsigned char *out, u64 in_lo, u64 in_hi,
                       int from_bits, int from_scale, int to_kind) {
    tzrt_format target = format(to_kind);
    u128 raw = from_bits == 128 ? (((u128)in_hi << 64) | in_lo) : (u128)(long long)in_lo;
    int neg = from_bits == 128 ? (int)(in_hi >> 63) : ((long long)in_lo < 0);
    u128 mag = neg ? -raw : raw;
    if (target.integer) {
        u128 maximum = mask(target.width - target.sign);
        if (target.sign && neg) maximum += 1;
        if (!target.sign && neg) { store(out, 0, target.width); return; }
        tsuzuri_fix_u256 w = tsuzuri_fix_u256_from128(mag);
        tsuzuri_fix_u256_div_pow10(&w, from_scale, 1);
        u128 q = ((u128)w.w[1] << 64) | w.w[0];
        if ((w.w[3] | w.w[2]) != 0 || q > maximum) q = maximum;
        store(out, neg ? -q : q, target.width);
        return;
    }
    tzrt_big num = small(mag), den = small(1);
    if (target.base == 2) {
        power(&den, 10, from_scale);
        store(out, pack(&num, &den, 0, neg, target), target.width);
    } else {
        store(out, pack(&num, &den, -from_scale, neg, target), target.width);
    }
}

/* Formats `fix<bits, scale>` preserving exact trailing decimal places `scale` (e.g. `120` in `fix64<2>` -> `"1.20"`). */
__attribute__((visibility("hidden")))
int tsuzuri_fix_format(char *out, u64 in_lo, u64 in_hi, int bits, int scale) {
    u128 raw = bits == 128 ? (((u128)in_hi << 64) | in_lo) : (u128)(long long)in_lo;
    int neg = bits == 128 ? (int)(in_hi >> 63) : ((long long)in_lo < 0);
    u128 mag = neg ? -raw : raw;
    char digits[48];
    int count = 0;
    while (mag >> 64) {
        u32 pair = divide_u128_small(&mag, 100);
        digits[count++] = (char)('0' + pair % 10);
        digits[count++] = (char)('0' + pair / 10);
    }
    u64 rem64 = (u64)mag;
    count += tsuzuri_bid_digits_reversed(digits + count, rem64);
    int length = 0;
    if (neg) out[length++] = '-';
    if (scale == 0) {
        for (int i = count - 1; i >= 0; --i) out[length++] = digits[i];
        return length;
    }
    if (count > scale) {
        for (int i = count - 1; i >= scale; --i) out[length++] = digits[i];
        out[length++] = '.';
        for (int i = scale - 1; i >= 0; --i) out[length++] = digits[i];
        return length;
    }
    out[length++] = '0';
    out[length++] = '.';
    for (int i = 0; i < scale - count; ++i) out[length++] = '0';
    for (int i = count - 1; i >= 0; --i) out[length++] = digits[i];
    return length;
}

__attribute__((visibility("hidden")))
int tsuzuri_fix_format_spec(char *out, u64 in_lo, u64 in_hi, int bits, int scale, int flags, int precision) {
    int plus = flags & 1, style = (flags >> 4) & 15;
    u128 raw = bits == 128 ? (((u128)in_hi << 64) | in_lo) : (u128)(long long)in_lo;
    int neg = bits == 128 ? (int)(in_hi >> 63) : ((long long)in_lo < 0);
    if (style != 1 && style != 2) {
        int length = neg ? 0 : signed_prefix(out, 0, plus);
        return length + tsuzuri_fix_format(out + length, in_lo, in_hi, bits, scale);
    }
    u128 mag = neg ? -raw : raw;
    tzrt_number v = {0};
    v.coefficient = small(mag);
    v.exponent = -scale;
    v.negative = neg;
    tzrt_format f = {10, 39, -1000, 1000, 0, 0, bits, 0, 1};
    if (style == 1) return format_fixed(out, &v, f, plus, precision);
    return format_exponent(out, &v, f, plus, precision);
}

static inline void tsuzuri_fix_u256_mul10_add(tsuzuri_fix_u256 *a, u64 d) {
    u64 carry = d;
    for (int i = 0; i < 4; ++i) {
        u128 p = (u128)a->w[i] * 10 + carry;
        a->w[i] = (u64)p;
        carry = (u64)(p >> 64);
    }
}

__attribute__((visibility("hidden")))
int tsuzuri_fix_parse(u64 *out_lo, u64 *out_hi, const char *input, u64 length, int bits, int scale) {
    if (!length || length > 4096) return 0;
    u64 idx = 0;
    int neg = input[0] == '-';
    if (neg || input[0] == '+') ++idx;
    if (idx == length) return 0;
    tsuzuri_fix_u256 coeff = tsuzuri_fix_u256_zero();
    int sig_digits = 0, total_digits = 0, frac_exp = 0, sticky = 0;
    while (idx < length && input[idx] >= '0' && input[idx] <= '9') {
        int d = input[idx++] - '0';
        ++total_digits;
        if (sig_digits == 0 && d == 0) continue;
        if (sig_digits < 42) {
            tsuzuri_fix_u256_mul10_add(&coeff, (u64)d);
            ++sig_digits;
        } else {
            ++frac_exp;
            if (d != 0) sticky = 1;
        }
    }
    if (idx < length && input[idx] == '.') {
        ++idx;
        while (idx < length && input[idx] >= '0' && input[idx] <= '9') {
            int d = input[idx++] - '0';
            ++total_digits;
            if (sig_digits == 0 && d == 0) {
                --frac_exp;
                continue;
            }
            if (sig_digits < 42) {
                tsuzuri_fix_u256_mul10_add(&coeff, (u64)d);
                ++sig_digits;
                --frac_exp;
            } else if (d != 0) {
                sticky = 1;
            }
        }
    }
    if (total_digits == 0) return 0;
    long long exp = 0;
    if (idx < length && (input[idx] == 'e' || input[idx] == 'E')) {
        ++idx;
        int esign = idx < length && input[idx] == '-';
        if (idx < length && (esign || input[idx] == '+')) ++idx;
        int edigits = 0;
        while (idx < length && input[idx] >= '0' && input[idx] <= '9') {
            int d = input[idx++] - '0';
            if (exp < 1000000) exp = exp * 10 + d;
            ++edigits;
        }
        if (!edigits) return 0;
        if (esign) exp = -exp;
    }
    if (idx != length) return 0;
    if (sig_digits == 0) {
        *out_lo = 0; *out_hi = 0;
        return 1;
    }
    long long shift = exp + frac_exp + scale;
    if ((long long)(sig_digits - 1) + shift > 39) return 0;
    if ((long long)sig_digits + shift < 0) {
        *out_lo = 0; *out_hi = 0;
        return 1;
    }
    if (shift > 0) {
        if (tsuzuri_fix_u256_mul_pow10(&coeff, (int)shift)) return 0;
    } else if (shift < 0) {
        tsuzuri_fix_u256_div_pow10_sticky(&coeff, (int)(-shift), 0, sticky);
    }
    u128 q = ((u128)coeff.w[1] << 64) | coeff.w[0];
    if (!coeff.w[3] && !coeff.w[2] && !q) {
        *out_lo = 0; *out_hi = 0;
        return 1;
    }
    u128 max_mag = (bits == 128 ? ((u128)1 << 127) : ((u128)1 << 63)) - (neg ? 0 : 1);
    if ((coeff.w[3] | coeff.w[2]) != 0 || q > max_mag) return 0;
    u128 res = neg ? -q : q;
    if (bits == 64) res = (u64)res;
    *out_lo = (u64)res;
    *out_hi = (u64)(res >> 64);
    return 1;
}

/* Rounds `fix<bits, scale>` to an integral multiple of `1.0` (`10^scale`):
   mode: 0 = floor, 1 = ceil, 2 = trunc, 3 = round (ties away from zero), 4 = round_even. */
__attribute__((visibility("hidden")))
void tsuzuri_fix_round_unit(u64 *out_lo, u64 *out_hi, u64 in_lo, u64 in_hi, int bits, int scale, int mode) {
    if (scale <= 0) {
        *out_lo = in_lo;
        *out_hi = in_hi;
        return;
    }
    u128 raw = bits == 128 ? (((u128)in_hi << 64) | in_lo) : (u128)(long long)in_lo;
    int neg = bits == 128 ? (int)(in_hi >> 63) : ((long long)in_lo < 0);
    u128 mag = neg ? -raw : raw;
    if (!mag) {
        *out_lo = 0;
        *out_hi = 0;
        return;
    }
    tsuzuri_fix_u256 q = tsuzuri_fix_u256_from128(mag);
    int sticky = 0, rem_s = scale;
    while (rem_s > 9) {
        if (tsuzuri_fix_u256_div_u32(&q, 1000000000U) != 0) sticky = 1;
        rem_s -= 9;
    }
    u32 d = (u32)tsuzuri_bid_pow10_u64[rem_s];
    u32 rem = tsuzuri_fix_u256_div_u32(&q, d);
    int any_rem = (rem != 0 || sticky != 0);
    int inc = 0;
    if (mode == 0) inc = neg && any_rem;
    else if (mode == 1) inc = !neg && any_rem;
    else if (mode == 3) {
        u32 half = d >> 1;
        inc = rem > half || (rem == half);
    } else if (mode == 4) {
        u32 half = d >> 1;
        inc = rem > half || (rem == half && (sticky || (q.w[0] & 1)));
    }
    if (inc) tsuzuri_fix_u256_inc(&q);
    tsuzuri_fix_u256_mul_pow10(&q, scale);
    u128 res_mag = ((u128)q.w[1] << 64) | q.w[0];
    u128 res = neg ? -res_mag : res_mag;
    if (bits == 64) res = (u64)res;
    *out_lo = (u64)res;
    *out_hi = (u64)(res >> 64);
}

/* =========================================================================
   D16: Fixed-width exact rational primitives r64 ({ i64, i64 }) and
   r128 ({ i128, i128 }). Uses Stein's Binary GCD (zero division loops),
   Knuth's pre-reduced LCM arithmetic, Stern-Brocot / continued-fraction
   best approximation, and canonicalized Hash / Display / Format / Parse.
   Every helper avoids C `u128 / u128` so `numeric.ll` emits zero libcalls.
   ========================================================================= */

static inline int tsuzuri_rat_ctz64(u64 x) {
    return (u32)x ? __builtin_ctz((u32)x) : 32 + __builtin_ctz((u32)(x >> 32));
}

static inline int tsuzuri_rat_ctz128(u128 x) {
    u64 lo = (u64)x;
    return lo ? tsuzuri_rat_ctz64(lo) : 64 + tsuzuri_rat_ctz64((u64)(x >> 64));
}

static u64 tsuzuri_rat_gcd64(u64 u, u64 v) {
    if (!u) return v;
    if (!v) return u;
    int shift = tsuzuri_rat_ctz64(u | v);
    u >>= tsuzuri_rat_ctz64(u);
    do {
        v >>= tsuzuri_rat_ctz64(v);
        if (u > v) { u64 t = u; u = v; v = t; }
        v -= u;
    } while (v);
    return u << shift;
}

static u128 tsuzuri_rat_gcd128(u128 u, u128 v) {
    if (!u) return v;
    if (!v) return u;
    if (!((u | v) >> 64)) return tsuzuri_rat_gcd64((u64)u, (u64)v);
    int shift = tsuzuri_rat_ctz128(u | v);
    u >>= tsuzuri_rat_ctz128(u);
    do {
        v >>= tsuzuri_rat_ctz128(v);
        if (u > v) { u128 t = u; u = v; v = t; }
        v -= u;
    } while (v);
    return u << shift;
}

static u128 tsuzuri_rat_divmod128(u128 num, u128 den, u128 *rem_out) {
    if (!(den >> 64)) {
        u128 q = num;
        u64 r = tsuzuri_bid_div128_u64(&q, (u64)den);
        if (rem_out) *rem_out = r;
        return q;
    }
    tsuzuri_fix_u256 rem = tsuzuri_fix_u256_from128(num);
    tsuzuri_fix_u256 q = tsuzuri_fix_u256_div128(&rem, den);
    if (rem_out) *rem_out = ((u128)rem.w[1] << 64) | rem.w[0];
    return ((u128)q.w[1] << 64) | q.w[0];
}

static void tsuzuri_rat_u256_add(tsuzuri_fix_u256 *a, const tsuzuri_fix_u256 *b) {
    u64 carry = 0;
    for (int i = 0; i < 4; ++i) {
        u128 s = (u128)a->w[i] + b->w[i] + carry;
        a->w[i] = (u64)s;
        carry = (u64)(s >> 64);
    }
}

static tsuzuri_fix_u256 tsuzuri_rat_u256_div256(tsuzuri_fix_u256 *rem, const tsuzuri_fix_u256 *den_in) {
    tsuzuri_fix_u256 q = tsuzuri_fix_u256_zero();
    tsuzuri_fix_u256 den = *den_in;
    int dist = tsuzuri_fix_u256_bits(rem) - tsuzuri_fix_u256_bits(&den);
    if (dist < 0) return q;
    tsuzuri_fix_u256_shl(&den, dist);
    for (int i = dist; i >= 0; --i) {
        if (tsuzuri_fix_u256_cmp(rem, &den) >= 0) {
            tsuzuri_fix_u256_sub(rem, &den);
            q.w[i / 64] |= 1ULL << (i % 64);
        }
        tsuzuri_fix_u256_shr1(&den);
    }
    return q;
}

static u128 tsuzuri_rat_gcd_u256_u128(const tsuzuri_fix_u256 *n, u128 g) {
    if (g <= 1) return 1;
    tsuzuri_fix_u256 rem = *n;
    (void)tsuzuri_fix_u256_div128(&rem, g);
    u128 r = ((u128)rem.w[1] << 64) | rem.w[0];
    return tsuzuri_rat_gcd128(r, g);
}

static int tsuzuri_rat_mul128_fits(u128 a, u128 b, u128 limit, u128 *out) {
    if (!a || !b) { *out = 0; return 1; }
    tsuzuri_fix_u256 p = tsuzuri_fix_u256_mul128(a, b);
    if (p.w[2] | p.w[3]) return 0;
    u128 v = ((u128)p.w[1] << 64) | p.w[0];
    if (v > limit) return 0;
    *out = v;
    return 1;
}

__attribute__((visibility("hidden")))
void tsuzuri_rat64_canonical(u64 *out_n, u64 *out_d, u64 na, u64 da) {
    if (!na) { *out_n = 0; *out_d = 1; return; }
    int neg_n = (int)(na >> 63), neg_d = (int)(da >> 63);
    int neg = neg_n ^ neg_d;
    u64 mn = neg_n ? -na : na;
    u64 md = neg_d ? -da : da;
    u64 g = tsuzuri_rat_gcd64(mn, md);
    if (g > 1) { mn /= g; md /= g; }
    *out_n = neg ? -mn : mn;
    *out_d = md;
}

__attribute__((visibility("hidden")))
void tsuzuri_rat128_canonical(u64 *out_nlo, u64 *out_nhi, u64 *out_dlo, u64 *out_dhi,
                         u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi) {
    u128 na = ((u128)na_hi << 64) | na_lo;
    if (!na) {
        *out_nlo = 0; *out_nhi = 0;
        *out_dlo = 1; *out_dhi = 0;
        return;
    }
    u128 da = ((u128)da_hi << 64) | da_lo;
    int neg_n = (int)(na_hi >> 63), neg_d = (int)(da_hi >> 63);
    int neg = neg_n ^ neg_d;
    u128 mn = neg_n ? -na : na;
    u128 md = neg_d ? -da : da;
    u128 g = tsuzuri_rat_gcd128(mn, md);
    if (g > 1) {
        mn = tsuzuri_rat_divmod128(mn, g, 0);
        md = tsuzuri_rat_divmod128(md, g, 0);
    }
    u128 sn = neg ? -mn : mn;
    *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
    *out_dlo = (u64)md; *out_dhi = (u64)(md >> 64);
}

/* status: 0 = ok, 1 = overflow, 3 = div_zero */
__attribute__((visibility("hidden")))
int tsuzuri_rat64_make(u64 *out_n, u64 *out_d, u64 na, u64 da) {
    if (!da) { *out_n = 0; *out_d = 1; return 3; }
    if (!na) { *out_n = 0; *out_d = 1; return 0; }
    int neg_n = (int)(na >> 63), neg_d = (int)(da >> 63);
    int neg = neg_n ^ neg_d;
    u64 mn = neg_n ? -na : na;
    u64 md = neg_d ? -da : da;
    u64 g = tsuzuri_rat_gcd64(mn, md);
    if (g > 1) { mn /= g; md /= g; }
    u64 max64 = (1ULL << 63) - 1ULL;
    if (mn > max64 || md > max64) { *out_n = 0; *out_d = 1; return 1; }
    *out_n = neg ? -mn : mn;
    *out_d = md;
    return 0;
}

__attribute__((visibility("hidden")))
int tsuzuri_rat128_make(u64 *out_nlo, u64 *out_nhi, u64 *out_dlo, u64 *out_dhi,
                   u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi) {
    u128 da = ((u128)da_hi << 64) | da_lo;
    if (!da) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return 3;
    }
    u128 na = ((u128)na_hi << 64) | na_lo;
    if (!na) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return 0;
    }
    int neg_n = (int)(na_hi >> 63), neg_d = (int)(da_hi >> 63);
    int neg = neg_n ^ neg_d;
    u128 mn = neg_n ? -na : na;
    u128 md = neg_d ? -da : da;
    u128 g = tsuzuri_rat_gcd128(mn, md);
    if (g > 1) {
        mn = tsuzuri_rat_divmod128(mn, g, 0);
        md = tsuzuri_rat_divmod128(md, g, 0);
    }
    u128 max128 = ((u128)1 << 127) - 1;
    if (mn > max128 || md > max128) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return 1;
    }
    u128 sn = neg ? -mn : mn;
    *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
    *out_dlo = (u64)md; *out_dhi = (u64)(md >> 64);
    return 0;
}

static inline u64 tsuzuri_rat64_op_gcd(u64 u, u64 v) {
    if (!u) return v;
    if (!v) return u;
    if (u > v) {
        if ((v >> 32) == 0) {
            u %= v;
            if (!u) return v;
        }
    } else if (v > u) {
        if ((u >> 32) == 0) {
            v %= u;
            if (!v) return u;
        }
    }
    int shift = tsuzuri_rat_ctz64(u | v);
    u >>= tsuzuri_rat_ctz64(u);
    do {
        v >>= tsuzuri_rat_ctz64(v);
        if (u > v) { u64 t = u; u = v; v = t; }
        v -= u;
    } while (v);
    return u << shift;
}

/* op: 0 = add, 1 = sub, 2 = mul, 3 = div, 4 = rem.
   status: 0 = ok, 1 = overflow, 3 = div_zero */
__attribute__((visibility("hidden")))
int tsuzuri_rat64_op(u64 *out_n, u64 *out_d, u64 raw_na, u64 raw_da, u64 raw_nb, u64 raw_db, int op) {
    u64 max64 = (1ULL << 63) - 1ULL;
    u64 can_na, can_da, can_nb, can_db;
    tsuzuri_rat64_canonical(&can_na, &can_da, raw_na, raw_da);
    tsuzuri_rat64_canonical(&can_nb, &can_db, raw_nb, raw_db);
    if ((op == 3 || op == 4) && !can_nb) {
        *out_n = 0; *out_d = 1;
        return 3;
    }
    int neg_a = (int)(can_na >> 63), neg_b = (int)(can_nb >> 63);
    u64 ma = neg_a ? -can_na : can_na;
    u64 mb = neg_b ? -can_nb : can_nb;
    if (op == 2 || op == 3) {
        if (op == 3) {
            u64 tmp = mb;
            mb = can_db;
            can_db = tmp;
        }
        if (!ma || !mb) { *out_n = 0; *out_d = 1; return 0; }
        u64 g1 = tsuzuri_rat64_op_gcd(ma, can_db);
        u64 g2 = tsuzuri_rat64_op_gcd(mb, can_da);
        u128 pn = (u128)(ma / g1) * (mb / g2);
        u128 pd = (u128)(can_da / g2) * (can_db / g1);
        if (pn > max64 || pd > max64) { *out_n = 0; *out_d = 1; return 1; }
        int neg = neg_a ^ neg_b;
        u64 rn = (u64)pn;
        *out_n = neg ? -rn : rn;
        *out_d = (u64)pd;
        return 0;
    }
    if (op == 4) {
        if (!ma) { *out_n = 0; *out_d = 1; return 0; }
        u64 g = tsuzuri_rat64_op_gcd(can_da, can_db);
        u64 ua = can_da / g, ub = can_db / g;
        u128 lhs = (u128)ma * ub;
        u128 rhs = (u128)mb * ua;
        u128 rem = 0;
        (void)tsuzuri_rat_divmod128(lhs, rhs, &rem);
        if (!rem) { *out_n = 0; *out_d = 1; return 0; }
        /* Common denominator is L = ua * can_db = ua * ub * g. Reduce rem against ua, ub, g in turn. */
        u128 tmp = rem;
        u64 ga = tsuzuri_rat64_op_gcd(tsuzuri_bid_div128_u64(&tmp, ua), ua);
        rem = tsuzuri_rat_divmod128(rem, ga, 0);
        ua /= ga;
        tmp = rem;
        u64 gb = tsuzuri_rat64_op_gcd(tsuzuri_bid_div128_u64(&tmp, ub), ub);
        rem = tsuzuri_rat_divmod128(rem, gb, 0);
        ub /= gb;
        tmp = rem;
        u64 gg = tsuzuri_rat64_op_gcd(tsuzuri_bid_div128_u64(&tmp, g), g);
        rem = tsuzuri_rat_divmod128(rem, gg, 0);
        g /= gg;
        u128 den128 = (u128)ua * ub;
        if ((den128 >> 64) != 0) { *out_n = 0; *out_d = 1; return 1; }
        den128 = (u128)(u64)den128 * g;
        if (rem > max64 || den128 > max64) { *out_n = 0; *out_d = 1; return 1; }
        u64 rn = (u64)rem;
        *out_n = neg_a ? -rn : rn;
        *out_d = (u64)den128;
        return 0;
    }
    /* op == 0 (add) or op == 1 (sub) */
    if (op == 1) neg_b ^= 1;
    if (!ma) { *out_n = neg_b ? -mb : mb; *out_d = can_db; return 0; }
    if (!mb) { *out_n = neg_a ? -ma : ma; *out_d = can_da; return 0; }
    u64 g = tsuzuri_rat64_op_gcd(can_da, can_db);
    u64 ua = can_da / g, ub = can_db / g;
    u128 t1 = (u128)ma * ub;
    u128 t2 = (u128)mb * ua;
    u128 mag_n;
    int neg;
    if (neg_a == neg_b) {
        mag_n = t1 + t2;
        neg = neg_a;
    } else if (t1 >= t2) {
        mag_n = t1 - t2;
        neg = neg_a;
    } else {
        mag_n = t2 - t1;
        neg = neg_b;
    }
    if (!mag_n) { *out_n = 0; *out_d = 1; return 0; }
    if (g > 1) {
        u128 tmp = mag_n;
        u64 r = tsuzuri_bid_div128_u64(&tmp, g);
        u64 g2 = tsuzuri_rat64_op_gcd(r, g);
        if (g2 > 1) {
            (void)tsuzuri_bid_div128_u64(&mag_n, g2);
            can_db /= g2;
        }
    }
    u128 den = (u128)ua * can_db;
    if (mag_n > max64 || den > max64) { *out_n = 0; *out_d = 1; return 1; }
    u64 rn = (u64)mag_n;
    *out_n = neg ? -rn : rn;
    *out_d = (u64)den;
    return 0;
}

__attribute__((visibility("hidden")))
int tsuzuri_rat128_op(u64 *out_nlo, u64 *out_nhi, u64 *out_dlo, u64 *out_dhi,
                 u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi,
                 u64 nb_lo, u64 nb_hi, u64 db_lo, u64 db_hi, int op) {
    u128 max128 = ((u128)1 << 127) - 1;
    u64 cna_lo, cna_hi, cda_lo, cda_hi, cnb_lo, cnb_hi, cdb_lo, cdb_hi;
    tsuzuri_rat128_canonical(&cna_lo, &cna_hi, &cda_lo, &cda_hi, na_lo, na_hi, da_lo, da_hi);
    tsuzuri_rat128_canonical(&cnb_lo, &cnb_hi, &cdb_lo, &cdb_hi, nb_lo, nb_hi, db_lo, db_hi);
    u128 can_na = ((u128)cna_hi << 64) | cna_lo;
    u128 can_da = ((u128)cda_hi << 64) | cda_lo;
    u128 can_nb = ((u128)cnb_hi << 64) | cnb_lo;
    u128 can_db = ((u128)cdb_hi << 64) | cdb_lo;
    if ((op == 3 || op == 4) && !can_nb) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return 3;
    }
    int neg_a = (int)(cna_hi >> 63), neg_b = (int)(cnb_hi >> 63);
    u128 ma = neg_a ? -can_na : can_na;
    u128 mb = neg_b ? -can_nb : can_nb;
    if (op == 2 || op == 3) {
        if (op == 3) {
            u128 tmp = mb;
            mb = can_db;
            can_db = tmp;
        }
        if (!ma || !mb) {
            *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
            return 0;
        }
        u128 g1 = tsuzuri_rat_gcd128(ma, can_db);
        u128 g2 = tsuzuri_rat_gcd128(mb, can_da);
        u128 a1 = g1 > 1 ? tsuzuri_rat_divmod128(ma, g1, 0) : ma;
        u128 d2 = g1 > 1 ? tsuzuri_rat_divmod128(can_db, g1, 0) : can_db;
        u128 b1 = g2 > 1 ? tsuzuri_rat_divmod128(mb, g2, 0) : mb;
        u128 d1 = g2 > 1 ? tsuzuri_rat_divmod128(can_da, g2, 0) : can_da;
        u128 pn, pd;
        if (!tsuzuri_rat_mul128_fits(a1, b1, max128, &pn) || !tsuzuri_rat_mul128_fits(d1, d2, max128, &pd)) {
            *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
            return 1;
        }
        u128 sn = (neg_a ^ neg_b) ? -pn : pn;
        *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
        *out_dlo = (u64)pd; *out_dhi = (u64)(pd >> 64);
        return 0;
    }
    if (op == 4) {
        if (!ma) {
            *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
            return 0;
        }
        u128 g = tsuzuri_rat_gcd128(can_da, can_db);
        u128 ua = g > 1 ? tsuzuri_rat_divmod128(can_da, g, 0) : can_da;
        u128 ub = g > 1 ? tsuzuri_rat_divmod128(can_db, g, 0) : can_db;
        tsuzuri_fix_u256 lhs = tsuzuri_fix_u256_mul128(ma, ub);
        tsuzuri_fix_u256 rhs = tsuzuri_fix_u256_mul128(mb, ua);
        (void)tsuzuri_rat_u256_div256(&lhs, &rhs);
        if (!(lhs.w[0] | lhs.w[1] | lhs.w[2] | lhs.w[3])) {
            *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
            return 0;
        }
        u128 ga = tsuzuri_rat_gcd_u256_u128(&lhs, ua);
        if (ga > 1) { lhs = tsuzuri_fix_u256_div128(&lhs, ga); ua = tsuzuri_rat_divmod128(ua, ga, 0); }
        u128 gb = tsuzuri_rat_gcd_u256_u128(&lhs, ub);
        if (gb > 1) { lhs = tsuzuri_fix_u256_div128(&lhs, gb); ub = tsuzuri_rat_divmod128(ub, gb, 0); }
        u128 gg = tsuzuri_rat_gcd_u256_u128(&lhs, g);
        if (gg > 1) { lhs = tsuzuri_fix_u256_div128(&lhs, gg); g = tsuzuri_rat_divmod128(g, gg, 0); }
        if (lhs.w[2] | lhs.w[3]) {
            *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
            return 1;
        }
        u128 rn = ((u128)lhs.w[1] << 64) | lhs.w[0];
        u128 pd_mid, pd;
        if (rn > max128 || !tsuzuri_rat_mul128_fits(ua, ub, max128, &pd_mid) || !tsuzuri_rat_mul128_fits(pd_mid, g, max128, &pd)) {
            *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
            return 1;
        }
        u128 sn = neg_a ? -rn : rn;
        *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
        *out_dlo = (u64)pd; *out_dhi = (u64)(pd >> 64);
        return 0;
    }
    if (op == 1) neg_b ^= 1;
    if (!ma) {
        u128 sn = neg_b ? -mb : mb;
        *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
        *out_dlo = (u64)can_db; *out_dhi = (u64)(can_db >> 64);
        return 0;
    }
    if (!mb) {
        u128 sn = neg_a ? -ma : ma;
        *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
        *out_dlo = (u64)can_da; *out_dhi = (u64)(can_da >> 64);
        return 0;
    }
    u128 g = tsuzuri_rat_gcd128(can_da, can_db);
    u128 ua = g > 1 ? tsuzuri_rat_divmod128(can_da, g, 0) : can_da;
    u128 ub = g > 1 ? tsuzuri_rat_divmod128(can_db, g, 0) : can_db;
    tsuzuri_fix_u256 t1 = tsuzuri_fix_u256_mul128(ma, ub);
    tsuzuri_fix_u256 t2 = tsuzuri_fix_u256_mul128(mb, ua);
    tsuzuri_fix_u256 mag_n;
    int neg;
    if (neg_a == neg_b) {
        mag_n = t1;
        tsuzuri_rat_u256_add(&mag_n, &t2);
        neg = neg_a;
    } else if (tsuzuri_fix_u256_cmp(&t1, &t2) >= 0) {
        mag_n = t1;
        tsuzuri_fix_u256_sub(&mag_n, &t2);
        neg = neg_a;
    } else {
        mag_n = t2;
        tsuzuri_fix_u256_sub(&mag_n, &t1);
        neg = neg_b;
    }
    if (!(mag_n.w[0] | mag_n.w[1] | mag_n.w[2] | mag_n.w[3])) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return 0;
    }
    if (g > 1) {
        u128 g2 = tsuzuri_rat_gcd_u256_u128(&mag_n, g);
        if (g2 > 1) {
            mag_n = tsuzuri_fix_u256_div128(&mag_n, g2);
            can_db = tsuzuri_rat_divmod128(can_db, g2, 0);
        }
    }
    if (mag_n.w[2] | mag_n.w[3]) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return 1;
    }
    u128 rn = ((u128)mag_n.w[1] << 64) | mag_n.w[0];
    u128 pd;
    if (rn > max128 || !tsuzuri_rat_mul128_fits(ua, can_db, max128, &pd)) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return 1;
    }
    u128 sn = neg ? -rn : rn;
    *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
    *out_dlo = (u64)pd; *out_dhi = (u64)(pd >> 64);
    return 0;
}

__attribute__((visibility("hidden")))
int tsuzuri_rat128_cmp(u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi,
                  u64 nb_lo, u64 nb_hi, u64 db_lo, u64 db_hi) {
    u128 na = ((u128)na_hi << 64) | na_lo;
    u128 nb = ((u128)nb_hi << 64) | nb_lo;
    int neg_a = (int)(na_hi >> 63), neg_b = (int)(nb_hi >> 63);
    if (!na && !nb) return 0;
    if (!na) return neg_b ? 1 : -1;
    if (!nb) return neg_a ? -1 : 1;
    if (neg_a != neg_b) return neg_a ? -1 : 1;
    u128 ma = neg_a ? -na : na;
    u128 mb = neg_b ? -nb : nb;
    u128 da = ((u128)da_hi << 64) | da_lo;
    u128 db = ((u128)db_hi << 64) | db_lo;
    tsuzuri_fix_u256 lhs = tsuzuri_fix_u256_mul128(ma, db);
    tsuzuri_fix_u256 rhs = tsuzuri_fix_u256_mul128(mb, da);
    int c = tsuzuri_fix_u256_cmp(&lhs, &rhs);
    return neg_a ? -c : c;
}

__attribute__((visibility("hidden")))
int tsuzuri_rat_powi(u64 *out_nlo, u64 *out_nhi, u64 *out_dlo, u64 *out_dhi,
                u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi, int bits, int exp) {
    u128 max_mag = (bits == 128 ? ((u128)1 << 127) : ((u128)1 << 63)) - 1;
    u64 cn_lo, cn_hi, cd_lo, cd_hi;
    if (bits == 64) {
        u64 cn, cd;
        tsuzuri_rat64_canonical(&cn, &cd, na_lo, da_lo);
        cn_lo = cn; cn_hi = (cn >> 63) ? ~0ULL : 0ULL;
        cd_lo = cd; cd_hi = 0;
    } else {
        tsuzuri_rat128_canonical(&cn_lo, &cn_hi, &cd_lo, &cd_hi, na_lo, na_hi, da_lo, da_hi);
    }
    if (exp == 0) {
        *out_nlo = 1; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return 0;
    }
    u128 cn = ((u128)cn_hi << 64) | cn_lo;
    u128 cd = ((u128)cd_hi << 64) | cd_lo;
    if (!cn) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return exp < 0 ? 3 : 0;
    }
    int neg = (int)(cn_hi >> 63);
    u128 mn = neg ? -cn : cn;
    u128 md = cd;
    u64 uexp;
    if (exp < 0) {
        u128 t = mn; mn = md; md = t;
        uexp = (u64)(-(long long)exp);
    } else {
        uexp = (u64)exp;
    }
    int res_neg = neg && (uexp & 1);
    u128 rn = 1, rd = 1, bn = mn, bd = md;
    u64 e = uexp;
    if (bn > 1 && e >= (u64)bits) { *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0; return 1; }
    if (bd > 1 && e >= (u64)bits) { *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0; return 1; }
    while (e) {
        if (e & 1) {
            if (!tsuzuri_rat_mul128_fits(rn, bn, max_mag, &rn) || !tsuzuri_rat_mul128_fits(rd, bd, max_mag, &rd)) {
                *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
                return 1;
            }
        }
        e >>= 1;
        if (e) {
            if (!tsuzuri_rat_mul128_fits(bn, bn, max_mag, &bn) || !tsuzuri_rat_mul128_fits(bd, bd, max_mag, &bd)) {
                *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
                return 1;
            }
        }
    }
    u128 sn = res_neg ? -rn : rn;
    if (bits == 64) sn = (u64)sn;
    *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
    *out_dlo = (u64)rd; *out_dhi = (u64)(rd >> 64);
    return 0;
}

/* mode: 0 = floor, 1 = ceil, 2 = trunc, 3 = round (ties away from zero), 4 = round_even */
__attribute__((visibility("hidden")))
void tsuzuri_rat_round_unit(u64 *out_lo, u64 *out_hi, u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi, int bits, int mode) {
    u128 na = bits == 128 ? (((u128)na_hi << 64) | na_lo) : (u128)(long long)na_lo;
    int neg = bits == 128 ? (int)(na_hi >> 63) : ((long long)na_lo < 0);
    if (!na) { *out_lo = 0; *out_hi = 0; return; }
    u128 mn = neg ? -na : na;
    u128 md = bits == 128 ? (((u128)da_hi << 64) | da_lo) : da_lo;
    u128 rem = 0;
    u128 q = tsuzuri_rat_divmod128(mn, md, &rem);
    int inc = 0;
    if (rem != 0) {
        if (mode == 0) inc = neg;
        else if (mode == 1) inc = !neg;
        else if (mode == 3 || mode == 4) {
            tsuzuri_fix_u256 twice = tsuzuri_fix_u256_from128(rem);
            tsuzuri_fix_u256_shl(&twice, 1);
            tsuzuri_fix_u256 den_w = tsuzuri_fix_u256_from128(md);
            int c = tsuzuri_fix_u256_cmp(&twice, &den_w);
            if (mode == 3) inc = (c >= 0);
            else inc = (c > 0) || (c == 0 && (q & 1));
        }
    }
    if (inc) ++q;
    u128 sn = neg ? -q : q;
    if (bits == 64) sn = (u64)sn;
    *out_lo = (u64)sn;
    *out_hi = (u64)(sn >> 64);
}

/* Best rational approximation in [0, max_num] with denominator <= max_den (`max_den >= 1`)
   for exact positive `num / den` (`tzrt_big`). Uses exact continued-fraction convergents + semiconvergent. */
static void tsuzuri_rat_approx_big(u128 *out_p, u128 *out_q, const tzrt_big *num_in, const tzrt_big *den_in,
                              u128 max_num, u128 max_den) {
    if (!num_in->n) { *out_p = 0; *out_q = 1; return; }
    tzrt_big lim_num = small(max_num);
    tzrt_big max_prod = multiply(den_in, &lim_num);
    if (compare(num_in, &max_prod) >= 0) {
        *out_p = max_num; *out_q = 1;
        return;
    }
    u128 p0 = 0, q0 = 1, p1 = 1, q1 = 0;
    tzrt_big r0 = *num_in, r1 = *den_in;
    while (r1.n) {
        tzrt_big rem = r0;
        tzrt_big a_big = divide(&rem, &r1);
        /* Check if q0 + a * q1 > max_den or p0 + a * p1 > max_num */
        u128 room_q = q1 ? tsuzuri_rat_divmod128(max_den - q0, q1, 0) : max_den;
        u128 room_p = p1 ? tsuzuri_rat_divmod128(max_num - p0, p1, 0) : max_num;
        u128 k = room_q < room_p ? room_q : room_p;
        tzrt_big k_big = small(k);
        if (compare(&a_big, &k_big) > 0) {
            if (k == 0) {
                if (q1 == 0) { *out_p = 0; *out_q = 1; }
                else { *out_p = p1; *out_q = q1; }
                return;
            }
            u128 p2 = p0 + k * p1;
            u128 q2 = q0 + k * q1;
            if (q1 == 0) {
                /* Compare P/Q against 0/1 vs p2/q2: closer to 0 iff 2 * P * q2 <= Q * p2 */
                tzrt_big q2_b = small(q2), p2_b = small(p2);
                tzrt_big lhs = multiply(num_in, &q2_b);
                shift(&lhs, 1);
                tzrt_big rhs = multiply(den_in, &p2_b);
                if (compare(&lhs, &rhs) <= 0) { *out_p = 0; *out_q = 1; }
                else { *out_p = p2; *out_q = q2; }
                return;
            }
            /* Compare |P*q1 - Q*p1| * q2 vs |P*q2 - Q*p2| * q1 */
            tzrt_big p1_b = small(p1), q1_b = small(q1), p2_b = small(p2), q2_b = small(q2);
            tzrt_big nq1 = multiply(num_in, &q1_b), dp1 = multiply(den_in, &p1_b);
            tzrt_big diff1 = compare(&nq1, &dp1) >= 0 ? nq1 : dp1;
            subtract(&diff1, compare(&nq1, &dp1) >= 0 ? &dp1 : &nq1);
            tzrt_big nq2 = multiply(num_in, &q2_b), dp2 = multiply(den_in, &p2_b);
            tzrt_big diff2 = compare(&nq2, &dp2) >= 0 ? nq2 : dp2;
            subtract(&diff2, compare(&nq2, &dp2) >= 0 ? &dp2 : &nq2);
            tzrt_big err1 = multiply(&diff1, &q2_b);
            tzrt_big err2 = multiply(&diff2, &q1_b);
            if (compare(&err1, &err2) <= 0) { *out_p = p1; *out_q = q1; }
            else { *out_p = p2; *out_q = q2; }
            return;
        }
        u128 a = narrow(&a_big);
        u128 pn = p0 + a * p1;
        u128 qn = q0 + a * q1;
        p0 = p1; q0 = q1;
        p1 = pn; q1 = qn;
        r0 = r1; r1 = rem;
    }
    *out_p = p1;
    *out_q = q1 ? q1 : 1;
}

/* Rational.approximate max_den x. Returns 1 if max_den <= 0, else 0. */
__attribute__((visibility("hidden")))
int tsuzuri_rat_approximate(u64 *out_nlo, u64 *out_nhi, u64 *out_dlo, u64 *out_dhi,
                       u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi,
                       u64 maxd_lo, u64 maxd_hi, int bits) {
    int maxd_neg = bits == 128 ? (int)(maxd_hi >> 63) : ((long long)maxd_lo < 0);
    u128 max_den = bits == 128 ? (((u128)maxd_hi << 64) | maxd_lo) : maxd_lo;
    if (maxd_neg || !max_den) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return 1;
    }
    u128 max_num = (bits == 128 ? ((u128)1 << 127) : ((u128)1 << 63)) - 1;
    u128 na = bits == 128 ? (((u128)na_hi << 64) | na_lo) : (u128)(long long)na_lo;
    if (!na) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return 0;
    }
    int neg = bits == 128 ? (int)(na_hi >> 63) : ((long long)na_lo < 0);
    u128 mn = neg ? -na : na;
    u128 md = bits == 128 ? (((u128)da_hi << 64) | da_lo) : da_lo;
    tzrt_big bn = small(mn), bd = small(md);
    u128 p = 0, q = 1;
    tsuzuri_rat_approx_big(&p, &q, &bn, &bd, max_num, max_den);
    u128 sn = (p && neg) ? -p : p;
    if (bits == 64) sn = (u64)sn;
    *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
    *out_dlo = (u64)q; *out_dhi = (u64)(q >> 64);
    return 0;
}

__attribute__((visibility("hidden")))
void tsuzuri_rat128_to_rat64(u64 *out_n, u64 *out_d, u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi) {
    u64 cna_lo, cna_hi, cda_lo, cda_hi;
    tsuzuri_rat128_canonical(&cna_lo, &cna_hi, &cda_lo, &cda_hi, na_lo, na_hi, da_lo, da_hi);
    u128 cn = ((u128)cna_hi << 64) | cna_lo;
    if (!cn) { *out_n = 0; *out_d = 1; return; }
    int neg = (int)(cna_hi >> 63);
    u128 mn = neg ? -cn : cn;
    u128 md = ((u128)cda_hi << 64) | cda_lo;
    u64 max64 = (1ULL << 63) - 1ULL;
    if (mn <= max64 && md <= max64) {
        u64 rn = (u64)mn;
        *out_n = neg ? -rn : rn;
        *out_d = (u64)md;
        return;
    }
    tzrt_big bn = small(mn), bd = small(md);
    u128 p = 0, q = 1;
    tsuzuri_rat_approx_big(&p, &q, &bn, &bd, max64, max64);
    u64 rn = (u64)p;
    *out_n = (rn && neg) ? -rn : rn;
    *out_d = (u64)q;
}

__attribute__((visibility("hidden")))
void tsuzuri_rat_from_numeric(u64 *out_nlo, u64 *out_nhi, u64 *out_dlo, u64 *out_dhi,
                         const unsigned char *input, int from_kind, int to_bits) {
    tzrt_format src = format(from_kind);
    tzrt_number v = decode(input, src);
    if (v.special == 2 || (!v.special && !v.coefficient.n)) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return;
    }
    u128 max_mag = (to_bits == 128 ? ((u128)1 << 127) : ((u128)1 << 63)) - 1;
    u128 p = 0, q = 1;
    if (v.special == 1) {
        p = max_mag;
        q = 1;
    } else {
        tzrt_big num, den;
        rational(&v, src.base, &num, &den);
        tsuzuri_rat_approx_big(&p, &q, &num, &den, max_mag, max_mag);
    }
    u128 sn = (p && v.negative) ? -p : p;
    if (to_bits == 64) sn = (u64)sn;
    *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
    *out_dlo = (u64)q; *out_dhi = (u64)(q >> 64);
}

__attribute__((visibility("hidden")))
void tsuzuri_rat_to_numeric(unsigned char *out, u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi,
                       int from_bits, int to_kind) {
    tzrt_format target = format(to_kind);
    u128 na = from_bits == 128 ? (((u128)na_hi << 64) | na_lo) : (u128)(long long)na_lo;
    int neg = from_bits == 128 ? (int)(na_hi >> 63) : ((long long)na_lo < 0);
    u128 mn = neg ? -na : na;
    u128 md = from_bits == 128 ? (((u128)da_hi << 64) | da_lo) : da_lo;
    if (target.integer) {
        u128 maximum = mask(target.width - target.sign);
        if (target.sign && neg) maximum += 1;
        if (!target.sign && neg) { store(out, 0, target.width); return; }
        u128 q = tsuzuri_rat_divmod128(mn, md, 0);
        if (q > maximum) q = maximum;
        store(out, neg ? -q : q, target.width);
        return;
    }
    tzrt_big num = small(mn), den = small(md);
    store(out, pack(&num, &den, 0, neg, target), target.width);
}

__attribute__((visibility("hidden")))
void tsuzuri_rat_from_fix(u64 *out_nlo, u64 *out_nhi, u64 *out_dlo, u64 *out_dhi,
                     u64 in_lo, u64 in_hi, int from_bits, int from_scale, int to_bits) {
    u128 raw = from_bits == 128 ? (((u128)in_hi << 64) | in_lo) : (u128)(long long)in_lo;
    if (!raw) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return;
    }
    int neg = from_bits == 128 ? (int)(in_hi >> 63) : ((long long)in_lo < 0);
    u128 mag = neg ? -raw : raw;
    u128 max_mag = (to_bits == 128 ? ((u128)1 << 127) : ((u128)1 << 63)) - 1;
    tzrt_big num = small(mag), den = small(1);
    power(&den, 10, from_scale);
    u128 p = 0, q = 1;
    tsuzuri_rat_approx_big(&p, &q, &num, &den, max_mag, max_mag);
    u128 sn = (p && neg) ? -p : p;
    if (to_bits == 64) sn = (u64)sn;
    *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
    *out_dlo = (u64)q; *out_dhi = (u64)(q >> 64);
}

__attribute__((visibility("hidden")))
void tsuzuri_rat_to_fix(u64 *out_lo, u64 *out_hi, u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi,
                   int from_bits, int to_bits, int to_scale) {
    u128 na = from_bits == 128 ? (((u128)na_hi << 64) | na_lo) : (u128)(long long)na_lo;
    if (!na) { *out_lo = 0; *out_hi = 0; return; }
    int neg = from_bits == 128 ? (int)(na_hi >> 63) : ((long long)na_lo < 0);
    u128 mn = neg ? -na : na;
    u128 md = from_bits == 128 ? (((u128)da_hi << 64) | da_lo) : da_lo;
    u128 max_mag = (to_bits == 128 ? ((u128)1 << 127) : ((u128)1 << 63)) - (neg ? 0 : 1);
    tzrt_big num = small(mn), den = small(md);
    tzrt_big scaled = decimal_scaled(&num, &den, to_scale);
    tzrt_big lim = small(max_mag);
    u128 q = compare(&scaled, &lim) >= 0 ? max_mag : narrow(&scaled);
    if (!q) { *out_lo = 0; *out_hi = 0; return; }
    u128 res = neg ? -q : q;
    if (to_bits == 64) res = (u64)res;
    *out_lo = (u64)res;
    *out_hi = (u64)(res >> 64);
}

static int tsuzuri_rat_write_u128(char *out, u128 mag) {
    char digits[48];
    int count = 0;
    while (mag >> 64) {
        u32 pair = divide_u128_small(&mag, 100);
        digits[count++] = (char)('0' + pair % 10);
        digits[count++] = (char)('0' + pair / 10);
    }
    count += tsuzuri_bid_digits_reversed(digits + count, (u64)mag);
    while (count > 1 && digits[count - 1] == '0') --count;
    for (int i = 0; i < count; ++i) out[i] = digits[count - 1 - i];
    return count;
}

__attribute__((visibility("hidden")))
int tsuzuri_rat_format(char *out, u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi, int bits) {
    u64 cn_lo, cn_hi, cd_lo, cd_hi;
    if (bits == 64) {
        u64 cn, cd;
        tsuzuri_rat64_canonical(&cn, &cd, na_lo, da_lo);
        cn_lo = cn; cn_hi = (cn >> 63) ? ~0ULL : 0ULL;
        cd_lo = cd; cd_hi = 0;
    } else {
        tsuzuri_rat128_canonical(&cn_lo, &cn_hi, &cd_lo, &cd_hi, na_lo, na_hi, da_lo, da_hi);
    }
    u128 cn = ((u128)cn_hi << 64) | cn_lo;
    if (!cn) { out[0] = '0'; return 1; }
    int neg = (int)(cn_hi >> 63);
    u128 mn = neg ? -cn : cn;
    u128 md = ((u128)cd_hi << 64) | cd_lo;
    int len = 0;
    if (neg) out[len++] = '-';
    len += tsuzuri_rat_write_u128(out + len, mn);
    if (md != 1) {
        out[len++] = '/';
        len += tsuzuri_rat_write_u128(out + len, md);
    }
    return len;
}

__attribute__((visibility("hidden")))
int tsuzuri_rat_format_spec(char *out, u64 na_lo, u64 na_hi, u64 da_lo, u64 da_hi, int bits, int flags, int precision) {
    int plus = flags & 1, style = (flags >> 4) & 15;
    u64 cn_lo, cn_hi, cd_lo, cd_hi;
    if (bits == 64) {
        u64 cn, cd;
        tsuzuri_rat64_canonical(&cn, &cd, na_lo, da_lo);
        cn_lo = cn; cn_hi = (cn >> 63) ? ~0ULL : 0ULL;
        cd_lo = cd; cd_hi = 0;
    } else {
        tsuzuri_rat128_canonical(&cn_lo, &cn_hi, &cd_lo, &cd_hi, na_lo, na_hi, da_lo, da_hi);
    }
    u128 cn = ((u128)cn_hi << 64) | cn_lo;
    int neg = (int)(cn_hi >> 63);
    if (style != 1 && style != 2) {
        int len = neg ? 0 : signed_prefix(out, 0, plus);
        return len + tsuzuri_rat_format(out + len, cn_lo, cn_hi, cd_lo, cd_hi, bits);
    }
    int length = signed_prefix(out, neg, plus);
    if (!cn) {
        out[length++] = '0';
        if (precision) {
            out[length++] = '.';
            for (int i = 0; i < precision; ++i) out[length++] = '0';
        }
        if (style == 2) {
            out[length++] = 'e'; out[length++] = '+'; out[length++] = '0'; out[length++] = '0';
        }
        return length;
    }
    u128 mn = neg ? -cn : cn;
    u128 md = ((u128)cd_hi << 64) | cd_lo;
    tzrt_big numerator = small(mn), denominator = small(md);
    if (style == 1) {
        char *digits = out + length;
        tzrt_big scaled = decimal_scaled(&numerator, &denominator, precision);
        int count = big_decimal_text(digits, &scaled);
        if (!precision) return length + count;
        if (count > precision) {
            for (int i = count - 1; i >= count - precision; --i) digits[i + 1] = digits[i];
            digits[count - precision] = '.';
            return length + count + 1;
        }
        int shifted = precision - count + 2;
        for (int i = count - 1; i >= 0; --i) digits[i + shifted] = digits[i];
        digits[0] = '0';
        digits[1] = '.';
        for (int i = 2; i < shifted; ++i) digits[i] = '0';
        return length + precision + 2;
    }
    /* style == 2: scientific exponent notation */
    int significant = precision + 1;
    int exponent = magnitude(&numerator, &denominator, 10);
    tzrt_big scaled = decimal_scaled(&numerator, &denominator, significant - 1 - exponent);
    tzrt_big limit = small(1);
    power(&limit, 10, significant);
    if (compare(&scaled, &limit) >= 0) {
        divide_small(&scaled, 10);
        ++exponent;
    }
    char *digits = out + length;
    big_decimal_text(digits, &scaled);
    if (precision) {
        for (int i = significant - 1; i >= 1; --i) digits[i + 1] = digits[i];
        digits[1] = '.';
        length += 1;
    }
    length += significant;
    out[length++] = 'e';
    if (exponent < 0) { out[length++] = '-'; exponent = -exponent; }
    else out[length++] = '+';
    if (exponent >= 1000) out[length++] = (char)('0' + (exponent / 1000) % 10);
    if (exponent >= 100) out[length++] = (char)('0' + (exponent / 100) % 10);
    out[length++] = (char)('0' + (exponent / 10) % 10);
    out[length++] = (char)('0' + exponent % 10);
    return length;
}

static int tsuzuri_rat_parse_uint(const char *s, u64 len, tzrt_big *out) {
    if (!len) return 0;
    *out = small(0);
    for (u64 i = 0; i < len; ++i) {
        char c = s[i];
        if (c < '0' || c > '9') return 0;
        multiply_small(out, 10);
        u32 d = (u32)(c - '0');
        if (d) {
            tzrt_big db = small(d);
            add(out, &db);
        }
    }
    return 1;
}

static void tsuzuri_rat_reduce_big(tzrt_big *num, tzrt_big *den) {
    tzrt_big a = *num, b = *den;
    while (b.n) {
        tzrt_big r = a;
        (void)divide(&r, &b);
        a = b;
        b = r;
    }
    if (a.n > 1 || (a.n == 1 && a.w[0] > 1)) {
        *num = divide(num, &a);
        *den = divide(den, &a);
    }
}

/* Parses `"p/d"` fraction strings and `"[+-]digits[.digits][e[+-]exp]"` exact decimal strings.
   Rejects values whose reduced numerator or denominator exceeds `2^(bits-1)-1` or `den == 0`. */
__attribute__((visibility("hidden")))
int tsuzuri_rat_parse(u64 *out_nlo, u64 *out_nhi, u64 *out_dlo, u64 *out_dhi,
                 const char *input, u64 length, int bits) {
    if (!length || length > 4096) return 0;
    u128 max_mag = (bits == 128 ? ((u128)1 << 127) : ((u128)1 << 63)) - 1;
    u64 slash = length;
    for (u64 i = 0; i < length; ++i) {
        if (input[i] == '/') {
            if (slash != length) return 0;
            slash = i;
        }
    }
    if (slash < length) {
        u64 ni = 0;
        int neg = input[0] == '-';
        if (neg || input[0] == '+') ++ni;
        if (ni >= slash || slash + 1 >= length) return 0;
        tzrt_big num, den;
        if (!tsuzuri_rat_parse_uint(input + ni, slash - ni, &num)) return 0;
        if (!tsuzuri_rat_parse_uint(input + slash + 1, length - (slash + 1), &den)) return 0;
        if (!den.n) return 0;
        if (!num.n) {
            *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
            return 1;
        }
        tsuzuri_rat_reduce_big(&num, &den);
        tzrt_big lim = small(max_mag);
        if (compare(&num, &lim) > 0 || compare(&den, &lim) > 0) return 0;
        u128 mn = narrow(&num), md = narrow(&den);
        u128 sn = neg ? -mn : mn;
        if (bits == 64) sn = (u64)sn;
        *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
        *out_dlo = (u64)md; *out_dhi = (u64)(md >> 64);
        return 1;
    }
    /* Exact decimal / scientific notation */
    u64 idx = 0;
    int neg = input[0] == '-';
    if (neg || input[0] == '+') ++idx;
    if (idx >= length) return 0;
    tzrt_big num = small(0);
    int total_digits = 0;
    long long frac_digits = 0;
    while (idx < length && input[idx] >= '0' && input[idx] <= '9') {
        u32 d = (u32)(input[idx++] - '0');
        ++total_digits;
        multiply_small(&num, 10);
        if (d) { tzrt_big db = small(d); add(&num, &db); }
    }
    if (idx < length && input[idx] == '.') {
        ++idx;
        while (idx < length && input[idx] >= '0' && input[idx] <= '9') {
            u32 d = (u32)(input[idx++] - '0');
            ++total_digits;
            ++frac_digits;
            multiply_small(&num, 10);
            if (d) { tzrt_big db = small(d); add(&num, &db); }
        }
    }
    if (!total_digits) return 0;
    long long exp = 0;
    if (idx < length && (input[idx] == 'e' || input[idx] == 'E')) {
        ++idx;
        int esign = idx < length && input[idx] == '-';
        if (idx < length && (esign || input[idx] == '+')) ++idx;
        int edigits = 0;
        while (idx < length && input[idx] >= '0' && input[idx] <= '9') {
            if (exp < 100000) exp = exp * 10 + (input[idx] - '0');
            ++edigits;
            ++idx;
        }
        if (!edigits) return 0;
        if (esign) exp = -exp;
    }
    if (idx != length) return 0;
    if (!num.n) {
        *out_nlo = 0; *out_nhi = 0; *out_dlo = 1; *out_dhi = 0;
        return 1;
    }
    long long net = exp - frac_digits;
    if (net > 45 || net < -(total_digits + 38)) return 0;
    tzrt_big den = small(1);
    if (net > 0) power(&num, 10, (int)net);
    else if (net < 0) power(&den, 10, (int)(-net));
    tsuzuri_rat_reduce_big(&num, &den);
    tzrt_big lim = small(max_mag);
    if (compare(&num, &lim) > 0 || compare(&den, &lim) > 0) return 0;
    u128 mn = narrow(&num), md = narrow(&den);
    u128 sn = neg ? -mn : mn;
    if (bits == 64) sn = (u64)sn;
    *out_nlo = (u64)sn; *out_nhi = (u64)(sn >> 64);
    *out_dlo = (u64)md; *out_dhi = (u64)(md >> 64);
    return 1;
}

/* Dedicated fixed-point and exponent format spec entry points so programs
   using only one style do not link shortest (Schubfach tables) or other
   styles (PM25). Placed at the end of numeric.c so existing functions keep
   their LLVM IR attribute/metadata numbering. */
__attribute__((visibility("hidden")))
int tsuzuri_soft_format_fixed(char *out, const unsigned char *input, int kind, int flags, int precision) {
    tzrt_format f = format(kind);
    int plus = flags & 1;
    tzrt_number value = decode(input, f);
    if (value.special == 2) {
        out[0] = 'n'; out[1] = 'a'; out[2] = 'n';
        return 3;
    }
    if (value.special) {
        int length = signed_prefix(out, value.negative, plus);
        out[length++] = 'i'; out[length++] = 'n'; out[length++] = 'f';
        return length;
    }
    return format_fixed(out, &value, f, plus, precision);
}

__attribute__((visibility("hidden")))
int tsuzuri_soft_format_exponent(char *out, const unsigned char *input, int kind, int flags, int precision) {
    tzrt_format f = format(kind);
    int plus = flags & 1;
    tzrt_number value = decode(input, f);
    if (value.special == 2) {
        out[0] = 'n'; out[1] = 'a'; out[2] = 'n';
        return 3;
    }
    if (value.special) {
        int length = signed_prefix(out, value.negative, plus);
        out[length++] = 'i'; out[length++] = 'n'; out[length++] = 'f';
        return length;
    }
    return format_exponent(out, &value, f, plus, precision);
}

/* Converts little-endian base-2^32 limbs w[0..n) into decimal digits at out.
   Used by tsuzuri_soft_format_fixed_small so it needs neither tzrt_big nor u128 division. */
static __attribute__((minsize)) int tsuzuri_format_limbs_decimal(char *out, u32 *w, int n) {
    if (n <= 0) {
        out[0] = '0';
        return 1;
    }
    /* At most ceil(309 / 9) = 35 chunks for finite f64 (< 2^1024). */
    u32 chunks[36];
    int nc = 0;
    while (n > 0) {
        u64 rem = 0;
        for (int i = n - 1; i >= 0; --i) {
            u64 cur = (rem << 32) | w[i];
            w[i] = (u32)(cur / 1000000000U);
            rem = cur % 1000000000U;
        }
        while (n > 0 && w[n - 1] == 0) --n;
        chunks[nc++] = (u32)rem;
    }
    int len = 0;
    u32 top = chunks[--nc];
    char tmp[10];
    int tn = 0;
    do {
        tmp[tn++] = (char)('0' + top % 10U);
        top /= 10U;
    } while (top);
    while (tn > 0) out[len++] = tmp[--tn];
    while (nc > 0) {
        u32 c = chunks[--nc];
        for (int i = 8; i >= 0; --i) {
            out[len + i] = (char)('0' + c % 10U);
            c /= 10U;
        }
        len += 9;
    }
    return len;
}

/* Exact fixed-point formatter for f16/f32/f64 (kind 0..2) with precision 0..22
   (PM25 Phase 2). Uses exact integer (m, e) arithmetic in u128 (and a 33-limb
   fixed buffer for f64 integers with e > 75) with zero lookup tables and zero
   tzrt_big stack frames. */
__attribute__((visibility("hidden"), minsize))
int tsuzuri_soft_format_fixed_small(char *out, const unsigned char *input, int kind, int flags, int precision) {
    int plus = flags & 1;
    int frac_bits, bias, exp_max, width;
    u64 raw = 0;
    if (kind == 0) {
        frac_bits = 10; bias = 15; exp_max = 0x1f; width = 16;
    } else if (kind == 1) {
        frac_bits = 23; bias = 127; exp_max = 0xff; width = 32;
    } else {
        frac_bits = 52; bias = 1023; exp_max = 0x7ff; width = 64;
    }
#if __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
    if (kind == 0) {
        unsigned short r16;
        __builtin_memcpy(&r16, input, sizeof(r16));
        raw = r16;
    } else if (kind == 1) {
        u32 r32;
        __builtin_memcpy(&r32, input, sizeof(r32));
        raw = r32;
    } else {
        __builtin_memcpy(&raw, input, sizeof(raw));
    }
#else
    for (int i = width / 8; i--;) raw = (raw << 8) | input[i];
#endif
    int neg = (int)(raw >> (width - 1));
    int exp_bits = (int)((raw >> frac_bits) & (u64)exp_max);
    u64 frac = raw & ((1ULL << frac_bits) - 1ULL);
    if (exp_bits == exp_max) {
        if (frac) {
            out[0] = 'n'; out[1] = 'a'; out[2] = 'n';
            return 3;
        }
        int length = 0;
        if (neg) out[length++] = '-';
        else if (plus) out[length++] = '+';
        out[length++] = 'i'; out[length++] = 'n'; out[length++] = 'f';
        return length;
    }
    int length = 0;
    if (neg) out[length++] = '-';
    else if (plus) out[length++] = '+';
    char *digits = out + length;
    u64 m;
    int e;
    if (exp_bits) {
        m = frac | (1ULL << frac_bits);
        e = exp_bits - bias - frac_bits;
    } else {
        m = frac;
        e = 1 - bias - frac_bits;
    }
    if (!m) {
        digits[0] = '0';
        length += 1;
        if (precision > 0) {
            digits[1] = '.';
            for (int i = 0; i < precision; ++i) digits[2 + i] = '0';
            length += 1 + precision;
        }
        return length;
    }
    u32 w[33];
    if (e >= 0) {
        int n;
        if (e <= 75 || kind != 2) {
            u128 v = (u128)m << e;
            w[0] = (u32)v;
            w[1] = (u32)(v >> 32);
            w[2] = (u32)(v >> 64);
            w[3] = (u32)(v >> 96);
            n = 4;
        } else {
            int word_shift = e / 32, bit_shift = e % 32;
            for (int i = 0; i < word_shift; ++i) w[i] = 0;
            u128 shifted = (u128)m << bit_shift;
            w[word_shift] = (u32)shifted;
            w[word_shift + 1] = (u32)(shifted >> 32);
            w[word_shift + 2] = (u32)(shifted >> 64);
            n = word_shift + 3;
        }
        while (n > 0 && w[n - 1] == 0) --n;
        length += tsuzuri_format_limbs_decimal(digits, w, n);
        if (precision > 0) {
            out[length++] = '.';
            for (int i = 0; i < precision; ++i) out[length++] = '0';
        }
        return length;
    }
    /* e < 0: |x| = m / 2^k. Since m < 2^53 and precision <= 22, P = m * 10^precision < 2^127. */
    int k = -e;
    u128 q = 0;
    if (k < 128) {
        u128 p = (u128)m;
        for (int i = 0; i < precision; ++i) p = (p << 3) + (p << 1);
        q = p >> k;
        u128 half = (u128)1 << (k - 1);
        u128 r = p & (((u128)1 << k) - 1);
        if (r > half || (r == half && (q & 1))) ++q;
    }
    w[0] = (u32)q;
    w[1] = (u32)(q >> 32);
    w[2] = (u32)(q >> 64);
    w[3] = (u32)(q >> 96);
    int n = 4;
    while (n > 0 && w[n - 1] == 0) --n;
    int count = tsuzuri_format_limbs_decimal(digits, w, n);
    if (!precision) return length + count;
    if (count > precision) {
        for (int i = count - 1; i >= count - precision; --i) digits[i + 1] = digits[i];
        digits[count - precision] = '.';
        return length + count + 1;
    }
    int shifted = precision - count + 2;
    for (int i = count - 1; i >= 0; --i) digits[i + shifted] = digits[i];
    digits[0] = '0';
    digits[1] = '.';
    for (int i = 2; i < shifted; ++i) digits[i] = '0';
    return length + precision + 2;
}






