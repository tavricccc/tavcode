//! Minimal zero-dependency QR Code generator (Byte mode, ECC Level M, versions 1–10)
//! for pairing QR codes in Settings -> Devices.

pub struct QrMatrix {
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    pub fn get(&self, r: usize, c: usize) -> bool {
        self.modules[r * self.size + c]
    }
}

/// Version metadata for ECC level M: (version, data_codewords, ec_per_block, g1_blocks, g1_data, g2_blocks, g2_data)
const VERSIONS_M: &[(usize, usize, usize, usize, usize, usize, usize)] = &[
    (1, 16, 10, 1, 16, 0, 0),
    (2, 28, 16, 1, 28, 0, 0),
    (3, 44, 26, 1, 44, 0, 0),
    (4, 64, 18, 2, 32, 0, 0),
    (5, 86, 24, 2, 43, 0, 0),
    (6, 108, 16, 4, 27, 0, 0),
    (7, 124, 18, 4, 31, 0, 0),
    (8, 154, 22, 2, 38, 2, 39),
    (9, 182, 22, 3, 36, 2, 37),
    (10, 216, 26, 4, 43, 1, 44),
];

fn alignment_centers(version: usize) -> &'static [usize] {
    match version {
        1 => &[],
        2 => &[6, 18],
        3 => &[6, 22],
        4 => &[6, 26],
        5 => &[6, 30],
        6 => &[6, 34],
        7 => &[6, 22, 38],
        8 => &[6, 24, 42],
        9 => &[6, 26, 46],
        10 => &[6, 28, 50],
        _ => &[],
    }
}

fn gf_mul(mut x: u8, mut y: u8) -> u8 {
    let mut r = 0u8;
    for _ in 0..8 {
        if (y & 1) != 0 {
            r ^= x;
        }
        let hi = (x & 0x80) != 0;
        x <<= 1;
        if hi {
            x ^= 0x1D;
        }
        y >>= 1;
    }
    r
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut g = vec![0u8; degree];
    g[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            g[j] = gf_mul(g[j], root);
            if j + 1 < degree {
                g[j] ^= g[j + 1];
            }
        }
        root = gf_mul(root, 2);
    }
    g
}

fn rs_remainder(data: &[u8], poly: &[u8]) -> Vec<u8> {
    let mut rem = vec![0u8; poly.len()];
    for &b in data {
        let factor = b ^ rem[0];
        rem.rotate_left(1);
        rem[poly.len() - 1] = 0;
        for (r, &g) in rem.iter_mut().zip(poly.iter()) {
            *r ^= gf_mul(g, factor);
        }
    }
    rem
}

pub fn encode_qr(text: &str) -> Option<QrMatrix> {
    let bytes = text.as_bytes();
    let &(ver, data_cw, ec_per_blk, g1_blk, g1_data, g2_blk, g2_data) =
        VERSIONS_M.iter().find(|&&(v, cap, ..)| {
            let count_bits = if v <= 9 { 8 } else { 16 };
            let needed_bits = 4 + count_bits + bytes.len() * 8;
            needed_bits.div_ceil(8) <= cap
        })?;

    // Build bit stream: Byte mode (0100), length, bytes, terminator, pad
    let mut bits: Vec<bool> = Vec::with_capacity(data_cw * 8);
    let push_bits = |bits: &mut Vec<bool>, val: u32, len: usize| {
        for i in (0..len).rev() {
            bits.push(((val >> i) & 1) != 0);
        }
    };
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, bytes.len() as u32, if ver <= 9 { 8 } else { 16 });
    for &b in bytes {
        push_bits(&mut bits, b as u32, 8);
    }
    let cap_bits = data_cw * 8;
    let term = (cap_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, term);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut codewords = Vec::with_capacity(data_cw);
    for chunk in bits.chunks_exact(8) {
        let mut b = 0u8;
        for &bit in chunk {
            b = (b << 1) | u8::from(bit);
        }
        codewords.push(b);
    }
    let pad = [0xECu8, 0x11u8];
    let mut pi = 0;
    while codewords.len() < data_cw {
        codewords.push(pad[pi & 1]);
        pi += 1;
    }

    // Split into blocks and compute Reed-Solomon ECC
    let poly = rs_generator(ec_per_blk);
    let mut data_blocks: Vec<&[u8]> = Vec::new();
    let mut ec_blocks: Vec<Vec<u8>> = Vec::new();
    let mut off = 0;
    for _ in 0..g1_blk {
        let slice = &codewords[off..off + g1_data];
        off += g1_data;
        ec_blocks.push(rs_remainder(slice, &poly));
        data_blocks.push(slice);
    }
    for _ in 0..g2_blk {
        let slice = &codewords[off..off + g2_data];
        off += g2_data;
        ec_blocks.push(rs_remainder(slice, &poly));
        data_blocks.push(slice);
    }

    // Interleave
    let max_data = g1_data.max(g2_data);
    let mut final_bytes = Vec::new();
    for i in 0..max_data {
        for blk in &data_blocks {
            if i < blk.len() {
                final_bytes.push(blk[i]);
            }
        }
    }
    for i in 0..ec_per_blk {
        for ec in &ec_blocks {
            final_bytes.push(ec[i]);
        }
    }

    // Setup matrix
    let size = ver * 4 + 17;
    let mut mods = vec![false; size * size];
    let mut func = vec![false; size * size];
    let set_fn = |mods: &mut [bool], func: &mut [bool], r: isize, c: isize, dark: bool| {
        if r >= 0 && c >= 0 && (r as usize) < size && (c as usize) < size {
            let idx = r as usize * size + c as usize;
            mods[idx] = dark;
            func[idx] = true;
        }
    };

    // Finder patterns + separators
    for &(fr, fc) in &[(0isize, 0isize), (0, size as isize - 7), (size as isize - 7, 0)] {
        for dr in -1..=7 {
            for dc in -1..=7 {
                let dark = (0..=6).contains(&dr)
                    && (0..=6).contains(&dc)
                    && (dr == 0
                        || dr == 6
                        || dc == 0
                        || dc == 6
                        || ((2..=4).contains(&dr) && (2..=4).contains(&dc)));
                set_fn(&mut mods, &mut func, fr + dr, fc + dc, dark);
            }
        }
    }

    // Timing patterns
    for i in 8..(size - 8) {
        let dark = i % 2 == 0;
        set_fn(&mut mods, &mut func, 6, i as isize, dark);
        set_fn(&mut mods, &mut func, i as isize, 6, dark);
    }

    // Alignment patterns
    let centers = alignment_centers(ver);
    for &ar in centers {
        for &ac in centers {
            if func[ar * size + ac] {
                continue;
            }
            for dr in -2..=2isize {
                for dc in -2..=2isize {
                    let dark = dr.abs().max(dc.abs()) != 1;
                    set_fn(&mut mods, &mut func, ar as isize + dr, ac as isize + dc, dark);
                }
            }
        }
    }

    // Reserve format areas + dark module
    for i in 0..9 {
        if i != 6 {
            set_fn(&mut mods, &mut func, 8, i, false);
            set_fn(&mut mods, &mut func, i, 8, false);
        }
    }
    for i in 0..8 {
        set_fn(&mut mods, &mut func, 8, size as isize - 1 - i, false);
        set_fn(&mut mods, &mut func, size as isize - 1 - i, 8, false);
    }
    set_fn(&mut mods, &mut func, size as isize - 8, 8, true);

    // Version info for v >= 7
    if ver >= 7 {
        let mut rem = ver as u32;
        for _ in 0..12 {
            rem = (rem << 1) ^ ((rem >> 11) * 0x1F25);
        }
        let vbits = ((ver as u32) << 12) | rem;
        for i in 0..18 {
            let dark = ((vbits >> i) & 1) != 0;
            let a = (size - 11 + i % 3) as isize;
            let b = (i / 3) as isize;
            set_fn(&mut mods, &mut func, a, b, dark);
            set_fn(&mut mods, &mut func, b, a, dark);
        }
    }

    // Place data bits in zigzag
    let mut bit_idx = 0usize;
    let total_bits = final_bytes.len() * 8;
    let mut col = size as isize - 1;
    let mut upward = true;
    while col >= 1 {
        if col == 6 {
            col -= 1;
        }
        for step in 0..size {
            let r = if upward { size - 1 - step } else { step };
            for dx in 0..2 {
                let c = (col - dx) as usize;
                let idx = r * size + c;
                if !func[idx] {
                    let dark = if bit_idx < total_bits {
                        ((final_bytes[bit_idx >> 3] >> (7 - (bit_idx & 7))) & 1) != 0
                    } else {
                        false
                    };
                    bit_idx += 1;
                    // Apply mask 0: (r + c) % 2 == 0
                    mods[idx] = dark ^ ((r + c) % 2 == 0);
                }
            }
        }
        upward = !upward;
        col -= 2;
    }

    // Write format bits for ECC M (00) + mask 0 (000) -> data = 0b00000
    let data: u32 = 0b00_000;
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ ((rem >> 9) * 0x537);
    }
    let fmt = ((data << 10) | rem) ^ 0x5412;
    for i in 0..=5 {
        let dark = ((fmt >> i) & 1) != 0;
        mods[8 * size + i] = dark;
        mods[(size - 1 - i) * size + 8] = dark;
    }
    let d6 = ((fmt >> 6) & 1) != 0;
    mods[8 * size + 7] = d6;
    mods[(size - 7) * size + 8] = d6;
    let d7 = ((fmt >> 7) & 1) != 0;
    mods[8 * size + 8] = d7;
    mods[8 * size + (size - 8)] = d7;
    let d8 = ((fmt >> 8) & 1) != 0;
    mods[7 * size + 8] = d8;
    mods[8 * size + (size - 7)] = d8;
    for i in 9..15 {
        let dark = ((fmt >> i) & 1) != 0;
        mods[(14 - i) * size + 8] = dark;
        mods[8 * size + (size - 15 + i)] = dark;
    }

    Some(QrMatrix { size, modules: mods })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_pairing_url() {
        let qr = encode_qr("https://example.com/#host=https%3A%2F%2Fexample.com&pair=ABCD-1234").unwrap();
        assert!(qr.size >= 25);
        // Top-left finder corners are dark
        assert!(qr.get(0, 0));
        assert!(qr.get(0, 6));
        assert!(qr.get(6, 0));
        assert!(qr.get(3, 3));
        assert!(!qr.get(1, 1));
    }
}
