// Invert the RB+ R_X output-bit equations into one XOR mask per input
// coordinate bit. The rows are the five element sizes in
// GFX10_SW_64K_R_X_1xaa_RBPLUS_PATINFO entries 40..=44
// (gfx10SwizzlePattern.h and its NIBBLE01/2/3 tables). The MIT notice is
// in lib.rs and NOTICE. Include high coordinate bits: they fold addresses
// of different blocks into different pipe and bank positions.
#[rustfmt::skip]
const X: [[u16; 9]; 5] = [
    [0x0001, 0x0002, 0x0004, 0x0008, 0x0200, 0x0800, 0x1400, 0x4100, 0x8000],
    [0x0002, 0x0004, 0x0008, 0x0080, 0x0200, 0x0800, 0x2400, 0x4100, 0x8000],
    [0x0004, 0x0008, 0x0040, 0x1000, 0x0200, 0x0800, 0x4400, 0x8100, 0x0000],
    [0x0008, 0x0020, 0x0040, 0x2000, 0x0200, 0x0800, 0x8400, 0x4100, 0x0000],
    [0x0010, 0x0040, 0x1000, 0x8000, 0x0200, 0x0800, 0x4400, 0x0100, 0x0000],
];

#[rustfmt::skip]
const Y: [[u16; 9]; 5] = [
    [0x0010, 0x0020, 0x0040, 0x0080, 0x0300, 0x0400, 0x2800, 0x8100, 0x4000],
    [0x0010, 0x0020, 0x0040, 0x1000, 0x0300, 0x0400, 0x8800, 0x4100, 0x0000],
    [0x0010, 0x0020, 0x0080, 0x2000, 0x0300, 0x0400, 0x8800, 0x4100, 0x0000],
    [0x0010, 0x0080, 0x1000, 0x4000, 0x0300, 0x0400, 0x8800, 0x0100, 0x0000],
    [0x0020, 0x0080, 0x2000, 0x4000, 0x0300, 0x0400, 0x8800, 0x0100, 0x0000],
];

const COORD_COUNT: usize = 1 << X[0].len();

const fn expand(masks: [[u16; 9]; 5]) -> [[u16; COORD_COUNT]; 5] {
    let mut tables = [[0; COORD_COUNT]; 5];
    let mut size = 0;
    while size < tables.len() {
        let mut c = 1;
        while c < COORD_COUNT {
            let bit = c.trailing_zeros() as usize;
            tables[size][c] = masks[size][bit] ^ tables[size][c & (c - 1)];
            c += 1;
        }
        size += 1;
    }
    tables
}

static X_TABLES: [[u16; COORD_COUNT]; 5] = expand(X);
static Y_TABLES: [[u16; COORD_COUNT]; 5] = expand(Y);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pattern {
    size: usize,
    surface_xor: u32,
}

impl Pattern {
    pub(super) fn new(element_bytes: u32, pipe_bank_xor: u32) -> Self {
        Self {
            size: element_bytes.trailing_zeros() as usize,
            // 16 pipes, two column bits, two bank bits within a 64 KiB
            // block, and 256-byte pipe interleave.
            surface_xor: (pipe_bank_xor & 0xcf) << 8,
        }
    }

    pub(super) fn row_xor(&self, y: u32, slice: u32) -> u32 {
        // Z0, Z1 and Z2 fold into address bits 11, 10 and 9.
        let slice_xor = (slice.reverse_bits() >> 20) & 0xe00;
        let y = y as usize & (COORD_COUNT - 1);
        u32::from(Y_TABLES[self.size][y]) ^ slice_xor ^ self.surface_xor
    }

    pub(super) fn x_xor(&self, x: u32) -> u32 {
        let x = x as usize & (COORD_COUNT - 1);
        u32::from(X_TABLES[self.size][x])
    }
}
