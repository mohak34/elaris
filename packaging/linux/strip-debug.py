#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Move debug information out of a freshly bundled Linux prefix into a separate symbols tree.

Run once per bundle, after its RUNPATHs are set and before it is tested, checksummed or packaged. The symbols tree
mirrors the prefix (`bin/elaris.debug`) and indexes each file by build ID (`.build-id/ab/cdef.debug`).
"""

from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import struct
import subprocess
import tempfile
import zlib
from pathlib import Path
from typing import NamedTuple

SHT_NOBITS, SHF_ALLOC = 8, 2
ET_EXEC, ET_DYN = 2, 3


class Image(NamedTuple):
    """What the loader and a debugger see of an ELF file.

    Sections are sorted, and a segment is described by the sections it maps rather than its offset and size. After
    patchelf, objcopy may move segments in the file, reorder the section table and trim padding from a segment's end.
    """

    header: tuple
    segments: list
    sections: list
    debug: bool
    build_id: str
    debug_link: bytes


def read_image(path: Path) -> Image | None:
    """Describe a 64-bit little-endian executable or shared library, or return None for any other file."""
    with path.open("rb") as file:
        header = file.read(64)
        if len(header) < 64 or header[:6] != b"\x7fELF\x02\x01":
            return None
        kind, machine, _, entry, phoff, shoff, _, _, phentsize, phnum, shentsize, shnum, shstrndx = struct.unpack(
            "<HHIQQQIHHHHHH", header[16:])
        if kind not in (ET_EXEC, ET_DYN):
            return None

        def read(offset: int, size: int) -> bytes:
            file.seek(offset)
            data = file.read(size)
            if len(data) != size:
                raise ValueError(f"truncated ELF file: {path}")
            return data

        headers = [struct.unpack("<IIQQQQIIQQ", read(shoff + index * shentsize, 64)) for index in range(shnum)]
        if not headers:
            return Image((kind, machine, entry), [], [], False, "", b"")
        names = read(headers[shstrndx][4], headers[shstrndx][5])
        elf_header = kind, machine, entry
        sections, placed, debug, build_id, debug_link = [], [], False, "", b""
        for name_offset, section_type, flags, address, offset, size, *_ in headers:
            name = names[name_offset:names.index(b"\0", name_offset)].decode()
            if not flags & SHF_ALLOC:
                debug |= name.startswith((".debug_", ".zdebug_"))
                if name == ".gnu_debuglink":
                    debug_link = read(offset, size)
                continue
            data = b"" if section_type == SHT_NOBITS else read(offset, size)
            sections.append((name, section_type, flags, address, size, hashlib.sha256(data).digest()))
            placed.append((name, section_type, address, offset, size))
            if name == ".note.gnu.build-id":
                name_size, description_size = struct.unpack_from("<II", data)
                start = 12 + (name_size + 3 & ~3)
                build_id = data[start:start + description_size].hex()
        segments = []
        for index in range(phnum):
            kind, flags, file_start, start, _, file_size, memory_size, align = struct.unpack(
                "<IIQQQQQQ", read(phoff + index * phentsize, 56))
            mapped = sorted(
                name for name, section_type, address, offset, size in placed
                if size and start <= address and (
                    address + size <= start + memory_size if section_type == SHT_NOBITS
                    else address + size <= start + file_size and address - start == offset - file_start)
            )
            segments.append((kind, flags, start, align, mapped))
        return Image(elf_header, segments, sorted(sections), debug, build_id, debug_link)


def install(prefix: Path, stripped: Path, names: list[Path], staged: Path, symbols: Path) -> None:
    """Put the stripped binaries and then the symbols in place, or on failure put every original file back.

    Originals are moved aside rather than copied, so rolling back restores the same files, hard links included. If one
    cannot be put back, it is kept and the error says where. The symbols come last, in one rename that fails if someone
    else has put files there meanwhile, so nothing at that path ever needs removing.
    """
    originals = Path(tempfile.mkdtemp(prefix=".elaris-originals-", dir=prefix.parent))
    try:
        for name in names:
            (originals / name).parent.mkdir(parents=True, exist_ok=True)
        for name in names:
            os.replace(prefix / name, originals / name)
            os.replace(stripped / name, prefix / name)
        os.rename(staged, symbols)
    except BaseException as error:
        stuck = []
        for name in names:
            try:
                if (originals / name).exists():
                    os.replace(originals / name, prefix / name)
            except OSError:
                stuck.append(str(name))
        if stuck:
            raise OSError(f"{error}; could not restore {', '.join(stuck)}, originals kept in {originals}") from error
        shutil.rmtree(originals, ignore_errors=True)
        raise
    shutil.rmtree(originals, ignore_errors=True)


def strip_prefix(prefix: Path, symbols: Path) -> int:
    """Strip every binary with debug information and return the bytes saved.

    Everything is prepared and checked in scratch directories first, and a failed replacement is rolled back, so a
    failure leaves the prefix as it was. Binaries are replaced rather than rewritten, so a file hard-linked into the
    prefix is never changed through it.
    """
    if symbols.is_relative_to(prefix):
        raise ValueError(f"symbols must be outside the prefix, which is shipped: {symbols}")
    if symbols.exists():
        raise ValueError(f"symbols already exist: {symbols}")
    symbols.parent.mkdir(parents=True, exist_ok=True)
    # Each scratch directory is beside its destination, which may be on another filesystem, so files can be renamed.
    with tempfile.TemporaryDirectory(prefix=".elaris-strip-", dir=prefix.parent) as binaries, \
            tempfile.TemporaryDirectory(prefix=".elaris-symbols-", dir=symbols.parent) as debug_files:
        stripped, staged = Path(binaries, "stripped"), Path(debug_files, "symbols")
        names = []
        for source in sorted(prefix.rglob("*")):
            if source.is_symlink() or not source.is_file():
                continue
            before = read_image(source)
            if before is None or not before.debug:
                continue
            name = source.relative_to(prefix)
            binary, debug = stripped / name, staged / f"{name}.debug"
            binary.parent.mkdir(parents=True, exist_ok=True)
            debug.parent.mkdir(parents=True, exist_ok=True)
            # objcopy keeps a debug link the binary already has, instead of replacing it.
            objcopy = ["objcopy", "--remove-section=.gnu_debuglink"]
            subprocess.run([*objcopy, "--only-keep-debug", source, debug], check=True)
            debug.chmod(0o644)
            subprocess.run([*objcopy, "--strip-debug", f"--add-gnu-debuglink={debug}", source, binary], check=True)
            shutil.copystat(source, binary)
            after, separate = read_image(binary), read_image(debug)
            link_name = os.fsencode(debug.name) + b"\0"
            debug_link = link_name + bytes(-len(link_name) % 4) + struct.pack("<I", zlib.crc32(debug.read_bytes()))
            if after is None or after != before._replace(debug=False, debug_link=debug_link):
                raise ValueError(f"stripping changed more than debug information: {name}")
            if separate is None or not separate.debug or separate.build_id != before.build_id:
                raise ValueError(f"separate symbols do not match: {name}")
            if before.build_id:
                link = staged / ".build-id" / before.build_id[:2] / f"{before.build_id[2:]}.debug"
                link.parent.mkdir(parents=True, exist_ok=True)
                if not link.is_symlink():
                    link.symlink_to(os.path.relpath(debug, link.parent))
            names.append(name)
        if not names:
            raise ValueError(f"no debug information in {prefix}; was it already stripped?")
        saved = sum((prefix / name).stat().st_size - (stripped / name).stat().st_size for name in names)
        install(prefix, stripped, names, staged, symbols)
    return saved


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prefix", type=Path)
    parser.add_argument("symbols", type=Path, help="directory to create for the separate debug files")
    args = parser.parse_args()
    try:
        saved = strip_prefix(args.prefix.resolve(strict=True), args.symbols.resolve())
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{parser.prog}: {error}\n")
    print(f"Moved {saved / 1e6:.0f} MB of debug information from {args.prefix} to {args.symbols}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
