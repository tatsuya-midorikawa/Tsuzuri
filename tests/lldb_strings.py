"""PM03: how scripts/lldb/tsuzuri_lldb.py reads a `string` of either form, without a live LLDB session.

A `string` is UTF-16 (the length word is the count) or Latin-1 (bit 62 of the word is set, the low bits
count the bytes; `TSUZURI_STRINGS=compact`), and no word has bit 63 set. The formatter reads values
through LLDB's `SBValue` and `SBProcess`; stand-ins for the few members it calls let it run here.
tests/debugger.mjs runs this first and then reads the same strings in real sessions.

    python3 tests/lldb_strings.py
"""
import os
import struct
import sys
import types

lldb = types.ModuleType("lldb")


class SBError:
    def __init__(self, fail=False):
        self._fail = fail

    def Fail(self):
        return self._fail


lldb.SBError = SBError
lldb.LLDB_INVALID_ADDRESS = (1 << 64) - 1
sys.modules["lldb"] = lldb
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "scripts", "lldb"))
import tsuzuri_lldb as formatter  # noqa: E402

LATIN1 = 1 << 62
INLINE = 1 << 61


class Ok:
    def Fail(self):
        return False


class Type:
    def GetCanonicalType(self):
        return self

    def IsPointerType(self):
        return False


class Member:
    def __init__(self, number):
        self.number = number

    def IsValid(self):
        return True

    def GetError(self):
        return Ok()

    def GetValueAsSigned(self):
        return self.number - (1 << 64) if self.number >= 1 << 63 else self.number

    def GetValueAsUnsigned(self, default=0):
        return self.number


class Process:
    def __init__(self, memory):
        self.memory = memory

    def ReadMemory(self, address, size, error):
        return self.memory[address : address + size]


class RawData:
    def __init__(self, payload, fail=False):
        self.payload = payload
        self.fail = fail

    def ReadRawData(self, error, offset, size):
        if self.fail:
            error._fail = True
            return None
        return self.payload[offset : offset + size]


class Value:
    def __init__(self, word, memory, raw=None, load_address=0, raw_fail=False):
        self.members = {"data": Member(0), "length": Member(word)}
        self.process = Process(memory)
        self.raw = RawData(memory if raw is None else raw, fail=raw_fail)
        self.load_address = load_address

    def GetNonSyntheticValue(self):
        return self

    def GetType(self):
        return Type()

    def IsValid(self):
        return True

    def GetError(self):
        return Ok()

    def GetChildMemberWithName(self, name):
        return self.members[name]

    def GetProcess(self):
        return self.process

    def GetData(self):
        return self.raw

    def GetLoadAddress(self):
        return self.load_address


def summary(word, memory, **kwargs):
    return formatter.string_summary(Value(word, memory, **kwargs), {})


def inline_latin1(units, **kwargs):
    word = INLINE | LATIN1 | (len(units) << 56)
    return summary(word, bytes(units), **kwargs)


def inline_utf16(units, **kwargs):
    word = INLINE | (len(units) << 56)
    return summary(word, b"".join(struct.pack("<H", unit) for unit in units), **kwargs)


def latin1(units):
    return summary(len(units) | LATIN1, bytes(units))


def utf16(units):
    return summary(len(units), b"".join(struct.pack("<H", unit) for unit in units))


cases = [
    ([0x61, 0x62, 0x63], '"abc"'),
    ([0x63, 0x61, 0x66, 0xE9], '"caf\u00e9"'),
    ([0x0A, 0x22, 0xFF, 0x5C, 0x00, 0x09], '"\\n\\"\u00ff\\\\\\0\\t"'),
    ([0x80, 0x9F], '"\\u{80}\\u{9f}"'),
]
for units, expected in cases:
    assert latin1(units) == expected, (units, latin1(units), expected)
    assert utf16(units) == expected, (units, utf16(units), expected)
assert utf16([0x3042, 0x3044]) == '"\u3042\u3044"'
assert utf16([0xD83D, 0xDE00]) == '"\U0001F600"'
assert utf16([0xD800]) == '"\\u{d800}"'

# A long string is cut at the text limit, in either form.
long_units = [0x61 + index % 26 for index in range(formatter.TEXT_LIMIT + 5)]
assert latin1(long_units) == utf16(long_units)
assert latin1(long_units).endswith('"...') or latin1(long_units).endswith('..."'), latin1(long_units)

# The empty string has the word 0. The niche of Maybe<string> (-1), a word with bit 63, and a length
# that no string can have are unreadable, not a count.
assert summary(0, b"") == '""'
assert summary((1 << 64) - 1, b"") == "<invalid length -1>"
assert summary(1 << 63, b"").startswith("<invalid length")
assert summary(LATIN1 | (1 << 40), b"").startswith("<invalid length")

# PM16: inline SSO strings (bit 61) at boundary lengths 1/15 (Latin-1) and 1/7 (UTF-16), invalid
# inline lengths (0 and >7 for UTF-16), and load-address fallback when GetData().ReadRawData fails.
assert inline_latin1([0x41]) == '"A"'
l1_15 = [0x61 + i for i in range(14)] + [0xE9]
assert inline_latin1(l1_15) == '"abcdefghijklmn\u00e9"'
assert inline_utf16([0x3042]) == '"\u3042"'
u16_7 = [0x3042 + 2 * i for i in range(7)]
assert inline_utf16(u16_7) == '"\u3042\u3044\u3046\u3048\u304a\u304c\u304e"'
assert summary(INLINE | LATIN1 | (0 << 56), b"") == "<invalid inline length 0>"
assert summary(INLINE | (0 << 56), b"") == "<invalid inline length 0>"
assert summary(INLINE | (8 << 56), b"\x00" * 16) == "<invalid inline length 8>"
assert summary(INLINE | (15 << 56), b"\x00" * 16) == "<invalid inline length 15>"
# ReadRawData failure falls back to GetLoadAddress() + process.ReadMemory(...).
fallback_mem = b"\x00" * 16 + bytes(l1_15)
assert summary(INLINE | LATIN1 | (15 << 56), fallback_mem, raw=b"", raw_fail=True, load_address=16) == '"abcdefghijklmn\u00e9"'
fallback_u16 = b"\x00" * 8 + b"".join(struct.pack("<H", u) for u in u16_7)
assert summary(INLINE | (7 << 56), fallback_u16, raw=b"", raw_fail=True, load_address=8) == '"\u3042\u3044\u3046\u3048\u304a\u304c\u304e"'
assert summary(INLINE | LATIN1 | (1 << 56), b"A", raw=b"", raw_fail=True, load_address=lldb.LLDB_INVALID_ADDRESS) == "<unreadable>"
print(f"lldb string formatter: {2 * len(cases) + 3} heap readings, 4 inline SSO boundaries, fallback and 7 invalid words")
