"""Build a data-only PE32+ DLL for offline metadata CLI tests."""

import subprocess
import sys
from pathlib import Path
from struct import pack_into


def write_pe_fixture(directory: Path) -> Path:
    """Write one import and two named data exports, with no entry point or code."""
    file_alignment = 0x200
    section_rva = 0x1000
    pe_offset = 0x80
    optional_header_size = 0xF0
    image = bytearray(2 * file_alignment)

    # DOS header and PE signature/COFF header (AMD64, fixed-base DLL).
    pack_into(
        "<2s13H", image, 0,
        b"MZ", 0, 2, 0, 4, 0, 0xFFFF, 0, 0xB8, 0, 0, 0, 0x40, 0,
    )
    pack_into("<I", image, 0x3C, pe_offset)
    pack_into(
        "<4sHHIIIHH", image, pe_offset,
        b"PE\0\0", 0x8664, 1, 0, 0, 0, optional_header_size, 0x2023,
    )

    optional = pe_offset + 24
    pack_into("<HBBIIIII", image, optional, 0x20B, 0, 0, 0, file_alignment, 0, 0, 0)
    pack_into(
        "<QII6H4I2H4Q2I", image, optional + 24,
        0x180000000, section_rva, file_alignment,  # Image base and alignments
        6, 0, 0, 0, 6, 0,  # OS, image and subsystem versions
        0, 2 * section_rva, file_alignment, 0,  # Image and header sizes
        3, 0x0100,  # Console subsystem, NX compatible
        0x100000, 0x1000, 0x100000, 0x1000, 0, 16,  # Stack, heap, directory count
    )
    directories = optional + 112
    pack_into("<IIII", image, directories, section_rva, 0x70, section_rva + 0x80, 40)
    pack_into("<II", image, directories + 12 * 8, section_rva + 0xC0, 16)  # IAT
    pack_into(
        "<8s6I2HI", image, optional + optional_header_size,
        b".rdata", 0x108, section_rva, file_alignment, file_alignment,
        0, 0, 0, 0, 0x40000040,  # Read-only initialized data
    )

    data = memoryview(image)[file_alignment:]

    def rva(offset: int) -> int:
        return section_rva + offset

    def put(offset: int, value: bytes) -> None:
        data[offset:offset + len(value)] = value

    # Export names are sorted. Their indices into the address table are not.
    pack_into(
        "<IIHH7I", data, 0, 0, 0, 0, 0,
        rva(0x40), 7, 2, 2, rva(0x28), rva(0x30), rva(0x38),
    )
    pack_into("<4I2H", data, 0x28, rva(0x100), rva(0x104), rva(0x50), rva(0x60), 1, 0)
    put(0x40, b"fixture.dll\0")
    put(0x50, b"FixtureAlpha\0")
    put(0x60, b"FixtureBeta\0")
    pack_into("<II", data, 0x100, 1, 2)

    # One import descriptor, plus the zero terminator and two terminated thunk tables.
    pack_into("<5I", data, 0x80, rva(0xB0), 0, 0, rva(0xD0), rva(0xC0))
    pack_into("<Q", data, 0xB0, rva(0xE0))
    pack_into("<Q", data, 0xC0, rva(0xE0))
    put(0xD0, b"KERNEL32.dll\0")
    put(0xE0, b"\0\0GetCurrentProcessId\0")

    path = directory / "fixture.dll"
    path.write_bytes(image)
    return path


def run_tool(script: str, *args: str | Path) -> str:
    """Run a Python metadata tool, never the PE fixture."""
    tool = Path(__file__).resolve().with_name(script)
    return subprocess.check_output([sys.executable, tool, *args], text=True, timeout=15)
