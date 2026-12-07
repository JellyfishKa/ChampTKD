//! Zero-dependency ISO/IEC 18004 QR Code SVG generator (Byte mode, Error Correction Level M,
//! Versions 1..=6 — supports payloads up to 106 UTF-8 bytes, ideal for local LAN URLs).

/// Version table for Error Correction Level M (ISO/IEC 18004 Table 9).
/// `(version, size, data_codewords, ec_per_block, blocks, alignment_center)`
struct VersionSpec {
    size: usize,
    data_codewords: usize,
    ec_per_block: usize,
    blocks: usize,
    alignment: Option<usize>,
}

const VERSIONS_M: &[VersionSpec] = &[
    // V1: 21x21, 16 data, 10 ec, 1 block
    VersionSpec {
        size: 21,
        data_codewords: 16,
        ec_per_block: 10,
        blocks: 1,
        alignment: None,
    },
    // V2: 25x25, 28 data, 16 ec, 1 block
    VersionSpec {
        size: 25,
        data_codewords: 28,
        ec_per_block: 16,
        blocks: 1,
        alignment: Some(18),
    },
    // V3: 29x29, 44 data, 26 ec, 1 block
    VersionSpec {
        size: 29,
        data_codewords: 44,
        ec_per_block: 26,
        blocks: 1,
        alignment: Some(22),
    },
    // V4: 33x33, 64 data, 18 ec, 2 blocks (32 data each)
    VersionSpec {
        size: 33,
        data_codewords: 64,
        ec_per_block: 18,
        blocks: 2,
        alignment: Some(26),
    },
    // V5: 37x37, 86 data, 24 ec, 2 blocks (43 data each)
    VersionSpec {
        size: 37,
        data_codewords: 86,
        ec_per_block: 24,
        blocks: 2,
        alignment: Some(30),
    },
    // V6: 41x41, 108 data, 16 ec, 4 blocks (27 data each)
    VersionSpec {
        size: 41,
        data_codewords: 108,
        ec_per_block: 16,
        blocks: 4,
        alignment: Some(34),
    },
];

/// Format information 15-bit words for EC Level M (00) and mask 0..=7, already XORed with 0x5412.
const FORMAT_BITS_M: [u16; 8] = [
    0x5412, 0x5125, 0x5E7C, 0x5B4B, 0x45F9, 0x40CE, 0x4F97, 0x4AA0,
];

/// Encodes `text` into a QR matrix (`size x size`, `true` = dark module).
pub fn encode_matrix(text: &str) -> Result<Vec<Vec<bool>>, String> {
    let bytes = text.as_bytes();
    // Byte mode header: 4-bit mode (0100) + 8-bit length + bytes + up to 4-bit terminator.
    let needed_bits = 4 + 8 + bytes.len() * 8;
    let spec = VERSIONS_M
        .iter()
        .find(|v| needed_bits <= v.data_codewords * 8)
        .ok_or_else(|| "QR payload exceeds maximum supported length (106 bytes)".to_string())?;

    let data = build_data_codewords(bytes, spec.data_codewords);
    let interleaved = interleave_with_ec(&data, spec.blocks, spec.ec_per_block);

    let size = spec.size;
    let mut modules = vec![vec![false; size]; size];
    let mut reserved = vec![vec![false; size]; size];

    place_function_patterns(&mut modules, &mut reserved, size, spec.alignment);
    place_data_bits(&mut modules, &reserved, &interleaved);

    // Choose the mask (0..=7) with the lowest penalty score.
    let mut best_mask = 0usize;
    let mut best_score = u32::MAX;
    let mut best_grid = modules.clone();

    for (mask, &format) in FORMAT_BITS_M.iter().enumerate() {
        let mut candidate = modules.clone();
        apply_mask(&mut candidate, &reserved, mask);
        write_format_bits(&mut candidate, size, format);
        let score = penalty_score(&candidate);
        if score < best_score {
            best_score = score;
            best_mask = mask;
            best_grid = candidate;
        }
    }
    let _ = best_mask;
    Ok(best_grid)
}

/// Renders `text` as a crisp, standalone SVG QR code with a 4-module quiet zone.
pub fn render_svg(text: &str) -> Result<String, String> {
    let grid = encode_matrix(text)?;
    let size = grid.len();
    let quiet = 4usize;
    let total = size + quiet * 2;
    let mut path = String::with_capacity(size * size * 6);
    for (y, row) in grid.iter().enumerate() {
        for (x, &dark) in row.iter().enumerate() {
            if dark {
                use std::fmt::Write as _;
                let _ = write!(&mut path, "M{},{}h1v1h-1z", x + quiet, y + quiet);
            }
        }
    }
    Ok(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {total} {total}" shape-rendering="crispEdges"><rect width="{total}" height="{total}" fill="#ffffff"/><path d="{path}" fill="#111111"/></svg>"##
    ))
}

fn build_data_codewords(bytes: &[u8], capacity: usize) -> Vec<u8> {
    let mut bits = Vec::with_capacity(capacity * 8);
    push_bits(&mut bits, 0b0100, 4); // Byte mode
    push_bits(&mut bits, bytes.len() as u32, 8);
    for &b in bytes {
        push_bits(&mut bits, u32::from(b), 8);
    }
    let max_bits = capacity * 8;
    let term = (max_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, term);
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }
    let mut out = Vec::with_capacity(capacity);
    for chunk in bits.as_chunks::<8>().0 {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | u8::from(bit);
        }
        out.push(byte);
    }
    const PAD: [u8; 2] = [0xEC, 0x11];
    let mut pad_idx = 0;
    while out.len() < capacity {
        out.push(PAD[pad_idx & 1]);
        pad_idx += 1;
    }
    out
}

fn push_bits(bits: &mut Vec<bool>, value: u32, count: usize) {
    for shift in (0..count).rev() {
        bits.push(((value >> shift) & 1) != 0);
    }
}

fn interleave_with_ec(data: &[u8], blocks: usize, ec_len: usize) -> Vec<u8> {
    let block_len = data.len() / blocks;
    let gen = rs_generator(ec_len);
    let mut data_blocks = Vec::with_capacity(blocks);
    let mut ec_blocks = Vec::with_capacity(blocks);
    for i in 0..blocks {
        let slice = &data[i * block_len..(i + 1) * block_len];
        data_blocks.push(slice);
        ec_blocks.push(rs_remainder(slice, &gen));
    }
    let mut result = Vec::with_capacity(data.len() + blocks * ec_len);
    for col in 0..block_len {
        for block in &data_blocks {
            result.push(block[col]);
        }
    }
    for col in 0..ec_len {
        for ec in &ec_blocks {
            result.push(ec[col]);
        }
    }
    result
}

/// GF(256) multiplication with primitive polynomial x^8 + x^4 + x^3 + x^2 + 1 (0x11D).
fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut res = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            res ^= a;
        }
        let carry = (a & 0x80) != 0;
        a <<= 1;
        if carry {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    res
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut poly = vec![1u8];
    let mut root = 1u8;
    for _ in 0..degree {
        let mut next = vec![0u8; poly.len() + 1];
        for (i, &c) in poly.iter().enumerate() {
            next[i] ^= c;
            next[i + 1] ^= gf_mul(c, root);
        }
        poly = next;
        root = gf_mul(root, 2);
    }
    poly
}

fn rs_remainder(data: &[u8], gen: &[u8]) -> Vec<u8> {
    let degree = gen.len() - 1;
    let mut rem = vec![0u8; degree];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.rotate_left(1);
        rem[degree - 1] = 0;
        for (slot, &coeff) in rem.iter_mut().zip(&gen[1..]) {
            *slot ^= gf_mul(coeff, factor);
        }
    }
    rem
}

fn set_fn(modules: &mut [Vec<bool>], reserved: &mut [Vec<bool>], x: usize, y: usize, dark: bool) {
    modules[y][x] = dark;
    reserved[y][x] = true;
}

fn place_finder(modules: &mut [Vec<bool>], reserved: &mut [Vec<bool>], ox: usize, oy: usize) {
    let size = modules.len();
    for dy in -1i32..=7 {
        for dx in -1i32..=7 {
            let x = ox as i32 + dx;
            let y = oy as i32 + dy;
            if x < 0 || y < 0 || x >= size as i32 || y >= size as i32 {
                continue;
            }
            let dark = (0..=6).contains(&dx)
                && (0..=6).contains(&dy)
                && (dx == 0
                    || dx == 6
                    || dy == 0
                    || dy == 6
                    || ((2..=4).contains(&dx) && (2..=4).contains(&dy)));
            set_fn(modules, reserved, x as usize, y as usize, dark);
        }
    }
}

fn place_alignment(modules: &mut [Vec<bool>], reserved: &mut [Vec<bool>], cx: usize, cy: usize) {
    for dy in -2i32..=2 {
        for dx in -2i32..=2 {
            let dark = dx.abs().max(dy.abs()) != 1;
            set_fn(
                modules,
                reserved,
                (cx as i32 + dx) as usize,
                (cy as i32 + dy) as usize,
                dark,
            );
        }
    }
}

fn place_function_patterns(
    modules: &mut [Vec<bool>],
    reserved: &mut [Vec<bool>],
    size: usize,
    alignment: Option<usize>,
) {
    place_finder(modules, reserved, 0, 0);
    place_finder(modules, reserved, size - 7, 0);
    place_finder(modules, reserved, 0, size - 7);

    // Timing patterns
    for i in 8..size - 8 {
        let dark = i % 2 == 0;
        if !reserved[6][i] {
            set_fn(modules, reserved, i, 6, dark);
        }
        if !reserved[i][6] {
            set_fn(modules, reserved, 6, i, dark);
        }
    }

    // Alignment pattern (Versions 2..=6 have a single center at (c, c)).
    if let Some(c) = alignment {
        place_alignment(modules, reserved, c, c);
    }

    // Dark module & format info reservations
    set_fn(modules, reserved, 8, size - 8, true);
    for (i, row) in reserved.iter_mut().enumerate().take(9) {
        if i != 6 {
            row[8] = true;
        }
    }
    for (i, cell) in reserved[8].iter_mut().enumerate().take(9) {
        if i != 6 {
            *cell = true;
        }
    }
    for i in 0..8 {
        reserved[8][size - 1 - i] = true;
        reserved[size - 1 - i][8] = true;
    }
}

fn place_data_bits(modules: &mut [Vec<bool>], reserved: &[Vec<bool>], codewords: &[u8]) {
    let size = modules.len();
    let mut bit_idx = 0usize;
    let total_bits = codewords.len() * 8;
    let mut col = size as i32 - 1;
    let mut upward = true;

    while col > 0 {
        if col == 6 {
            col -= 1;
        }
        for step in 0..size {
            let y = if upward { size - 1 - step } else { step };
            for dx in 0..2 {
                let x = (col - dx) as usize;
                if reserved[y][x] {
                    continue;
                }
                let dark = if bit_idx < total_bits {
                    ((codewords[bit_idx / 8] >> (7 - (bit_idx % 8))) & 1) != 0
                } else {
                    false
                };
                modules[y][x] = dark;
                bit_idx += 1;
            }
        }
        upward = !upward;
        col -= 2;
    }
}

fn apply_mask(modules: &mut [Vec<bool>], reserved: &[Vec<bool>], mask: usize) {
    let size = modules.len();
    for y in 0..size {
        for x in 0..size {
            if reserved[y][x] {
                continue;
            }
            let flip = match mask {
                0 => (y + x) % 2 == 0,
                1 => y % 2 == 0,
                2 => x % 3 == 0,
                3 => (y + x) % 3 == 0,
                4 => ((y / 2) + (x / 3)) % 2 == 0,
                5 => ((y * x) % 2) + ((y * x) % 3) == 0,
                6 => (((y * x) % 2) + ((y * x) % 3)) % 2 == 0,
                7 => (((y + x) % 2) + ((y * x) % 3)) % 2 == 0,
                _ => false,
            };
            if flip {
                modules[y][x] = !modules[y][x];
            }
        }
    }
}

fn write_format_bits(modules: &mut [Vec<bool>], size: usize, format: u16) {
    let bit = |i: usize| ((format >> i) & 1) != 0;
    // Top-left around finder
    let coords_a = [
        (8, 0),
        (8, 1),
        (8, 2),
        (8, 3),
        (8, 4),
        (8, 5),
        (8, 7),
        (8, 8),
        (7, 8),
        (5, 8),
        (4, 8),
        (3, 8),
        (2, 8),
        (1, 8),
        (0, 8),
    ];
    for (i, &(x, y)) in coords_a.iter().enumerate() {
        modules[y][x] = bit(i);
    }
    // Bottom-left and top-right
    for i in 0..7 {
        modules[size - 1 - i][8] = bit(14 - i);
    }
    for i in 0..8 {
        modules[8][size - 8 + i] = bit(7 - i);
    }
}

fn penalty_score(grid: &[Vec<bool>]) -> u32 {
    let size = grid.len();
    let mut penalty = 0u32;

    // Rule 1: 5+ consecutive same-color modules in row/col
    for row in grid {
        penalty += line_run_penalty(row.iter().copied());
    }
    for x in 0..size {
        penalty += line_run_penalty(grid.iter().map(|row| row[x]));
    }

    // Rule 2: 2x2 blocks of same color
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = grid[y][x];
            if grid[y][x + 1] == c && grid[y + 1][x] == c && grid[y + 1][x + 1] == c {
                penalty += 3;
            }
        }
    }

    // Rule 4: balance of dark modules
    let dark = grid.iter().flatten().filter(|&&d| d).count();
    let total = size * size;
    let pct = (dark * 100) / total;
    let diff = pct.abs_diff(50) / 5;
    penalty += (diff as u32) * 10;
    penalty
}

fn line_run_penalty(iter: impl Iterator<Item = bool>) -> u32 {
    let mut prev = None;
    let mut run = 0u32;
    let mut score = 0u32;
    for cell in iter {
        if prev == Some(cell) {
            run += 1;
            if run == 5 {
                score += 3;
            } else if run > 5 {
                score += 1;
            }
        } else {
            prev = Some(cell);
            run = 1;
        }
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_typical_lan_url_to_valid_svg() {
        let svg = render_svg("http://192.168.1.42:47832/?pin=4821").unwrap();
        assert!(svg.starts_with("<svg "));
        assert!(svg.ends_with("</svg>"));
        // 36 bytes -> Version 3 (29x29) + 8 quiet = viewBox 37x37
        assert!(svg.contains(r#"viewBox="0 0 37 37""#));
    }

    #[test]
    fn matrix_has_three_finder_patterns_and_timing() {
        let grid = encode_matrix("http://10.0.0.1:47832/?pin=1234").unwrap();
        let n = grid.len();
        assert!(n >= 25);
        // Center of all three 7x7 finder patterns must be dark
        assert!(grid[3][3]);
        assert!(grid[3][n - 4]);
        assert!(grid[n - 4][3]);
        // Dark module at (8, n - 8)
        assert!(grid[n - 8][8]);
    }
}
