"""Moves the string table of a Mach-O library to an offset that is a multiple of 8.

The linker of Xcode 27.2 can write the string table at an offset that is not a multiple
of 8. The loader of macOS 27 then refuses the library: `mis-aligned LINKEDIT string
pool`. It occurs for some builds only, because the offset follows a table whose size
changes with the code. Run this after `maturin develop --release` if the module does not
load:

    python tools/align_macho_strings.py .venv/lib/python3.13/site-packages/elench/elench.abi3.so
"""

import pathlib
import struct
import subprocess
import sys

LC_SEGMENT_64, LC_SYMTAB, LC_CODE_SIGNATURE = 0x19, 0x2, 0x1D
PAGE = 0x4000


def load_commands(data):
    magic, _, _, _, count, _, _, _ = struct.unpack_from("<IiiIIIII", data, 0)
    if magic != 0xFEEDFACF:
        raise SystemExit("not a 64-bit little-endian Mach-O file")
    offset = 32
    for _ in range(count):
        command, size = struct.unpack_from("<II", data, offset)
        yield command, offset
        offset += size


def main(path):
    path = pathlib.Path(path)
    # The signature is after the string table. A new one is made at the end.
    subprocess.run(["codesign", "--remove-signature", str(path)], check=True)
    data = bytearray(path.read_bytes())
    commands = dict((command, offset) for command, offset in load_commands(data) if command != LC_SEGMENT_64)
    if LC_CODE_SIGNATURE in commands:
        raise SystemExit("the signature is still in the file")
    symtab = commands[LC_SYMTAB]
    string_offset, string_size = struct.unpack_from("<II", data, symtab + 16)
    padding = -string_offset % 8
    if padding:
        if string_offset + string_size != len(data):
            raise SystemExit("the string table is not at the end of the file")
        data[string_offset:string_offset] = bytes(padding)
        struct.pack_into("<I", data, symtab + 16, string_offset + padding)
        for command, offset in load_commands(data):
            if command == LC_SEGMENT_64 and data[offset + 8 : offset + 24].rstrip(b"\0") == b"__LINKEDIT":
                _, _, file_offset, file_size = struct.unpack_from("<QQQQ", data, offset + 24)
                file_size += padding
                memory_size = -(-file_size // PAGE) * PAGE
                struct.pack_into("<Q", data, offset + 32, memory_size)
                struct.pack_into("<Q", data, offset + 48, file_size)
        path.write_bytes(data)
    subprocess.run(["codesign", "--force", "--sign", "-", str(path)], check=True)
    print(f"{path.name}: string table moved by {padding} bytes")


if __name__ == "__main__":
    main(sys.argv[1])
