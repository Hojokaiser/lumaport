#!/usr/bin/env python3
"""Lets the Linux program start on older systems. Used by build.sh.

Rust uses a few newer functions of the C library only if they are there (weak symbols), but the
file still names that library version as required. This marks versions that only such functions
need as optional; everything else stays required. Prints the oldest version that works.
"""
import re, struct, sys

path = sys.argv[1]
d = bytearray(open(path, "rb").read())
assert d[:6] == b"\x7fELF\x02\x01", "not a 64-bit ELF file"
shoff, = struct.unpack_from("<Q", d, 40)
shentsize, shnum = struct.unpack_from("<HH", d, 58)
sections = [struct.unpack_from("<IIQQQQIIQQ", d, shoff + i * shentsize) for i in range(shnum)]
by_type = {s[1]: s for s in sections}
symbols, versions, needs = by_type[11], by_type[0x6FFFFFFF], by_type[0x6FFFFFFE]
strings = sections[needs[6]][4]
text = lambda at: d[strings + at:d.index(0, strings + at)].decode()

required = set()  # version numbers that a normal (not weak) symbol needs
for i in range(symbols[5] // 24):
    if d[symbols[4] + i * 24 + 4] >> 4 != 2:
        required.add(struct.unpack_from("<H", d, versions[4] + i * 2)[0] & 0x7FFF)

oldest, at = (0,), needs[4]
while True:
    _, count, _, aux, following = struct.unpack_from("<HHIII", d, at)
    a = at + aux
    for _ in range(count):
        _, flags, other, name, step = struct.unpack_from("<IHHII", d, a)
        version = re.fullmatch(r"GLIBC_([0-9.]+)", text(name))
        # Such as GLIBC_ABI_DT_RELR: something the linker asked for, which older systems refuse.
        assert version or not text(name).startswith("GLIBC_"), "needs " + text(name)
        if version and other not in required:
            struct.pack_into("<H", d, a + 4, flags | 2)  # VER_FLG_WEAK
        elif version:
            oldest = max(oldest, tuple(map(int, version[1].split("."))))
        a += step
    if not following:
        break
    at += following
assert oldest <= (2, 35), "needs glibc " + ".".join(map(str, oldest)) + ", README promises 2.35"
open(path, "wb").write(d)
print("Runs with glibc " + ".".join(map(str, oldest)) + " or newer")
