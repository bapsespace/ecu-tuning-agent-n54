//! The checksums inside an MSD80/81 bin. An edited table makes some of them wrong, and the ECU does not accept that.
//!
//! What is known comes from bins: in the factory files of all four software versions every checksum below is right.
//! Numbers are little-endian, addresses in the bin are the ECU's (the lower bits are the place in the file).
//! - A block's header holds a start value, the CRC, the number of ranges and each range's first and last byte.
//!   The CRC is CRC-32 with polynomial 0x04C11DB7, highest bit first, nothing inverted at the end.
//! - A sum of 32-bit words over a part of the map, kept in the map itself, higher half first. Where: fixed per version.
//! - The same kind of sum over parts of the program, lower half first. The program's CRC does not cover it.
//!
//! Left alone: a fourth block at 0xC340. It is about the boot part, and does not match in the factory files as they are.

use crate::{Bin, Error, Result};

const SIZE: usize = 0x20_0000;
const MAP: std::ops::Range<usize> = 0x4_0000..0x8_0000;
const MAP_HEADER: usize = 0x4_0300;
const PROGRAM_HEADER: usize = 0x8_0300;
/// Blocks a tune never changes: only checked. Present when the bin has its boot part.
const BOOT_HEADERS: [usize; 2] = [0x300, 0xC300];
const BOOT_MARK: (usize, &[u8]) = (0x720, b"REGE");
/// First and last address of the summed words.
const SUM_RANGE: usize = 0x4_0418;
const SUM_START: u64 = 0x0123_4567_89AB_CDEF;
/// Where each version keeps the sum.
const SUM_AT: [(&[u8], usize); 4] = [(b"IKM0S", 0x4_8BE6), (b"IJE0S", 0x4_8926), (b"INA0S", 0x4_7D6E), (b"I8A0S", 0x4_2F0E)];
/// The program's sum, its start value, the number of ranges, and the ranges.
const PROGRAM_SUM: usize = 0x8_0500;
/// The version is written in the map and in the program; they must be the same.
const VERSION_AT: [usize; 2] = [0x4_0017, 0x8_062B];

const TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            c = (c << 1) ^ if c >> 31 == 1 { 0x04C1_1DB7 } else { 0 };
            bit += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// A bin whose checksums are right.
#[derive(Debug, Clone)]
pub struct Checked {
    /// The bin.
    pub bin: Bin,
    /// Which checksums were wrong before, in words. Empty: the bin is as it was.
    pub corrected: Vec<&'static str>,
    /// Is the boot part in this bin? If not, its checksums could not be looked at.
    pub has_boot: bool,
}

fn in_map(at: usize) -> bool {
    MAP.contains(&at)
}

fn in_program(at: usize) -> bool {
    (0x2_0000..SIZE).contains(&at) && !in_map(at)
}

fn no<T>(why: impl Into<String>) -> Result<T> {
    Err(Error::Refused(why.into()))
}

fn word(d: &[u8], at: usize) -> Result<u32> {
    match d.get(at..at + 4) {
        Some(b) => Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        None => no("the bin ends too early"),
    }
}

/// The place in the file of an address in the ECU's flash (seen at 0x80000000 and at 0xA0000000).
fn place(address: u32) -> Result<usize> {
    match address >> 28 {
        0x8 | 0xA if (address & 0x0FFF_FFFF) < SIZE as u32 => Ok((address & 0x0FFF_FFFF) as usize),
        _ => no(format!("a checksum names the address {address:08X}, which is not in this bin")),
    }
}

/// The CRC a block should have. All its ranges must lie where `allowed` says and leave out the stored CRC.
fn crc(d: &[u8], header: usize, allowed: impl Fn(usize) -> bool) -> Result<u32> {
    let count = word(d, header + 8)?;
    if !(1..=64).contains(&count) {
        return no(format!("the checksum header at {header:X} is not one this program knows"));
    }
    let mut c = word(d, header)?;
    for i in 0..count as usize {
        let (first, last) = (place(word(d, header + 12 + 8 * i)?)?, place(word(d, header + 16 + 8 * i)?)?);
        if first > last || !allowed(first) || !allowed(last) || (first < header + 8 && last >= header + 4) {
            return no(format!("the checksum header at {header:X} covers {first:X} to {last:X}, which is not what this program knows"));
        }
        for b in &d[first..=last] {
            c = (c << 8) ^ TABLE[((c >> 24) as u8 ^ b) as usize];
        }
    }
    Ok(c)
}

/// Adds the words of the range named at `range` (its end is not included) to `s`. `at` is where the sum is kept.
fn add(d: &[u8], range: usize, at: usize, allowed: impl Fn(usize) -> bool, s: u64) -> Result<u64> {
    let (first, end) = (place(word(d, range)?)?, place(word(d, range + 4)?)?);
    let fits = first < end && allowed(first) && allowed(end) && first % 4 == 0 && end % 4 == 0;
    if !fits || (first < at + 8 && at < end) {
        return no(format!("the range of the sum at {at:X} is not one this program knows"));
    }
    Ok(d[first..end].as_chunks::<4>().0.iter().fold(s, |s, w| s.wrapping_add(u32::from_le_bytes(*w).into())))
}

/// The program's sum, as it is stored.
fn program_sum(d: &[u8]) -> Result<[u8; 8]> {
    // unlike the sum, the start value has its higher half first
    let start = u64::from(word(d, PROGRAM_SUM + 8)?) << 32 | u64::from(word(d, PROGRAM_SUM + 12)?);
    let count = word(d, PROGRAM_SUM + 16)?;
    if start != SUM_START || !(1..=16).contains(&count) {
        return no("the sum in the program is not kept as this program knows it");
    }
    let mut s = start;
    for i in 0..count as usize {
        s = add(d, PROGRAM_SUM + 20 + 8 * i, PROGRAM_SUM, in_program, s)?;
    }
    Ok(s.to_le_bytes())
}

/// The map's sum, as it is stored.
fn map_sum(d: &[u8], at: usize) -> Result<[u8; 8]> {
    let s = add(d, SUM_RANGE, at, in_map, SUM_START)?;
    let mut out = [0; 8];
    out[..4].copy_from_slice(&((s >> 32) as u32).to_le_bytes());
    out[4..].copy_from_slice(&(s as u32).to_le_bytes());
    Ok(out)
}

/// Corrects the checksums of the map and the program. Refuses a bin it does not know in every detail, rather than guess.
/// It says nothing about whether the tune is good, and does not look for signatures.
pub fn fix_checksums(bin: &Bin) -> Result<Checked> {
    let mut d = bin.bytes().to_vec();
    if d.len() != SIZE {
        return no("only full 2 MB bins are known");
    }
    let version = |at: usize| &d[at..at + 5];
    let Some((_, sum_at)) = SUM_AT.iter().find(|(v, _)| VERSION_AT.iter().all(|at| version(*at) == *v)) else {
        return no("the map and the program are not both of one known software version (IKM0S, IJE0S, INA0S, I8A0S)");
    };
    let has_boot = d[BOOT_MARK.0..].starts_with(BOOT_MARK.1);
    if has_boot {
        for header in BOOT_HEADERS {
            if crc(&d, header, |_| true)? != word(&d, header + 4)? {
                return no("a checksum of the boot part is wrong. No tune changes that part, so the bin may be damaged; don't flash it");
            }
        }
    }
    let mut corrected = Vec::new();
    // the map's sum lies in the map, so the sums come before the CRCs
    for (name, at, new) in [
        ("the sum in the map", *sum_at, map_sum(&d, *sum_at)?),
        ("the sum in the program", PROGRAM_SUM, program_sum(&d)?),
    ] {
        if d[at..at + 8] != new {
            d[at..at + 8].copy_from_slice(&new);
            corrected.push(name);
        }
    }
    for (name, header, allowed) in
        [("the map", MAP_HEADER, in_map as fn(usize) -> bool), ("the program", PROGRAM_HEADER, in_program)]
    {
        let (old, new) = (word(&d, header + 4)?, crc(&d, header, allowed)?);
        if old == u32::MAX {
            return no(format!("the checksum of {name} is switched off in this bin"));
        }
        if old != new {
            d[header + 4..header + 8].copy_from_slice(&new.to_le_bytes());
            corrected.push(name);
        }
    }
    Ok(Checked { bin: Bin::from_bytes(d), corrected, has_boot })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(d: &mut [u8], at: usize, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            d[at + 4 * i..at + 4 * i + 4].copy_from_slice(&w.to_le_bytes());
        }
    }

    /// A made-up bin with the headers of a real one, before its checksums are set.
    fn raw(version: &[u8; 5]) -> Vec<u8> {
        let mut d: Vec<u8> = (0..SIZE).map(|i| (i * 7 + (i >> 8)) as u8).collect();
        for at in VERSION_AT {
            d[at..at + 5].copy_from_slice(version);
        }
        d[0x720..0x724].copy_from_slice(b"REGE");
        put(&mut d, 0x300, &[u32::MAX, 0, 1, 0x8000_0800, 0x8000_0FFF]);
        put(&mut d, 0xC300, &[0, 0, 1, 0x8000_C400, 0x8000_CFFF]);
        put(&mut d, MAP_HEADER, &[u32::MAX, 0, 1, 0xA004_0700, 0xA007_E6FF]);
        put(&mut d, SUM_RANGE, &[0xA004_4000, 0xA004_4100]);
        put(&mut d, PROGRAM_SUM, &[0, 0, 0x0123_4567, 0x89AB_CDEF, 2, 0x8008_08E8, 0x8008_08EC, 0x8008_8000, 0x8008_9000]);
        put(&mut d, PROGRAM_HEADER, &[0, 0, 2, 0x8002_0000, 0x8003_FFFF, 0x8008_0800, 0x801F_E5E7]);
        for h in BOOT_HEADERS {
            let c = crc(&d, h, |_| true).unwrap();
            put(&mut d, h + 4, &[c]);
        }
        d
    }

    fn fix(d: &[u8]) -> Result<Checked> {
        fix_checksums(&Bin::from_bytes(d.to_vec()))
    }

    #[test]
    fn the_crc_is_the_known_one() {
        // the published check value of CRC-32/MPEG-2, which is this CRC with the start value FFFFFFFF
        let mut d = vec![0; 0x40];
        put(&mut d, 0, &[u32::MAX, 0, 1, 0x8000_0020, 0x8000_0028]);
        d[0x20..0x29].copy_from_slice(b"123456789");
        assert_eq!(crc(&d, 0, |_| true).unwrap(), 0x0376_E6E7);
    }

    #[test]
    fn corrects_what_an_edit_makes_wrong_and_nothing_else() {
        for (version, sum_at) in SUM_AT {
            let good = fix(&raw(version.try_into().unwrap())).unwrap();
            assert_eq!(good.corrected, ["the sum in the map", "the sum in the program", "the map", "the program"]);
            let good = good.bin.bytes().to_vec();
            assert!(fix(&good).unwrap().corrected.is_empty(), "right stays right");
            for (edit, corrected) in [
                (0x5_0000, &["the map"][..]),
                (0x4_4010, &["the sum in the map", "the map"]),
                (0x9_0000, &["the program"]),
                (0x8_8004, &["the sum in the program", "the program"]),
                (0x8_08E8, &["the sum in the program", "the program"]),
                (0x7_F000, &[]),
            ] {
                let mut d = good.clone();
                d[edit] ^= 0x55;
                let done = fix(&d).unwrap();
                assert_eq!(done.corrected, corrected, "{edit:X}");
                let fields = [
                    MAP_HEADER + 4..MAP_HEADER + 8,
                    PROGRAM_HEADER + 4..PROGRAM_HEADER + 8,
                    sum_at..sum_at + 8,
                    PROGRAM_SUM..PROGRAM_SUM + 8,
                ];
                let changed = (0..SIZE).filter(|i| done.bin.bytes()[*i] != d[*i]);
                assert!(changed.into_iter().all(|i| fields.iter().any(|f| f.contains(&i))));
                assert!(fix(done.bin.bytes()).unwrap().corrected.is_empty());
            }
        }
    }

    #[test]
    fn a_bin_without_its_boot_part() {
        let mut d = raw(b"IJE0S");
        d[..0x2_0000].fill(0);
        let done = fix(&d).unwrap();
        assert!(!done.has_boot && done.corrected.len() == 4);
        assert!(fix(&raw(b"IJE0S")).unwrap().has_boot);
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        let bad = |change: &dyn Fn(&mut Vec<u8>), why: &str| {
            let mut d = raw(b"IKM0S");
            change(&mut d);
            let said = fix(&d).unwrap_err().to_string();
            assert!(said.contains(why), "{said}");
        };
        bad(&|d| d.truncate(0x10_0000), "2 MB");
        bad(&|d| d.clear(), "2 MB");
        bad(&|d| d[VERSION_AT[0]] = b'X', "version");
        bad(&|d| d[VERSION_AT[1]..VERSION_AT[1] + 5].copy_from_slice(b"INA0S"), "version");
        bad(&|d| d[0x900] ^= 1, "boot part");
        bad(&|d| put(d, MAP_HEADER + 8, &[0]), "header");
        bad(&|d| put(d, MAP_HEADER + 8, &[u32::MAX]), "header");
        bad(&|d| put(d, MAP_HEADER + 4, &[u32::MAX]), "switched off");
        bad(&|d| put(d, MAP_HEADER + 12, &[0xA004_0300]), "covers"); // over its own CRC
        bad(&|d| put(d, MAP_HEADER + 16, &[0xA008_0000]), "covers"); // into the program
        bad(&|d| put(d, MAP_HEADER + 16, &[0xA004_0000]), "covers"); // backwards
        bad(&|d| put(d, MAP_HEADER + 16, &[0xA0FF_FFFF]), "not in this bin");
        bad(&|d| put(d, MAP_HEADER + 16, &[0xD000_0000]), "not in this bin");
        bad(&|d| put(d, PROGRAM_HEADER + 12, &[0x8000_0000]), "covers"); // into the boot part
        bad(&|d| put(d, SUM_RANGE, &[0xA5A5_A5A5, 0xA5A5_A5A5]), "not in this bin");
        bad(&|d| put(d, SUM_RANGE, &[0xA004_8000, 0xA004_9000]), "range of the sum"); // over itself
        bad(&|d| put(d, SUM_RANGE, &[0xA004_4002]), "range of the sum");
        bad(&|d| put(d, PROGRAM_SUM + 8, &[1]), "sum in the program");
        bad(&|d| put(d, PROGRAM_SUM + 16, &[0]), "sum in the program");
        bad(&|d| put(d, PROGRAM_SUM + 16, &[u32::MAX]), "sum in the program");
        bad(&|d| put(d, PROGRAM_SUM + 20, &[0x8008_0400, 0x8008_0600]), "range of the sum"); // over itself
        bad(&|d| put(d, PROGRAM_SUM + 20, &[0x8005_0000, 0x8005_0100]), "range of the sum"); // in the map
    }
}
