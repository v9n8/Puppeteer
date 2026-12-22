//! Text encoding of a previewed file. A file is not always UTF-8: a CSV saved by
//! Excel on a Japanese Windows is Shift_JIS, Notepad's "Unicode" is UTF-16LE
//! with a BOM, an old Latin text is windows-1252. Pick the encoding from the
//! bytes (BOM, then valid UTF-8, then `chardetng`) and decode with
//! `encoding_rs`, so the viewer shows the real text instead of U+FFFD.
//!
//! `detect` / `decode` work on any byte sample, so a later reader (chunked
//! reading, an encoding picker) can reuse them without `read_preview`.

use std::io::Read;
use std::path::Path;

use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8};

/// How many leading bytes the NUL-byte binary check looks at.
const BINARY_SNIFF: usize = 8000;
const BINARY: &str = "Binary file — cannot preview";
const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Encoding picked for a byte sample and the length of its leading BOM (0 if none).
pub(crate) struct Detected {
    pub encoding: &'static Encoding,
    pub bom_len: usize,
}

/// BOM → valid UTF-8 → `chardetng`. `at_eof`: the sample is the whole file
/// (`chardetng`'s `last`). When it is not, an incomplete last UTF-8 sequence
/// still counts as UTF-8: the sample may have been cut mid-character. At the
/// end of the file nothing was cut, so such a tail (`resum` + `E9` in
/// windows-1252) means another encoding.
pub(crate) fn detect(sample: &[u8], at_eof: bool) -> Detected {
    if let Some((encoding, bom_len)) = Encoding::for_bom(sample) {
        return Detected { encoding, bom_len };
    }
    if std::str::from_utf8(sample).map_or_else(|e| !at_eof && e.error_len().is_none(), |_| true) {
        return Detected { encoding: UTF_8, bom_len: 0 };
    }
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(sample, at_eof);
    Detected { encoding: detector.guess(None, true), bom_len: 0 }
}

/// Decode `bytes` (which start at file offset 0 when `det.bom_len > 0`),
/// skipping the BOM. Not `Encoding::decode`: that one sniffs the BOM again and
/// could override the encoding the caller chose. Line endings are kept as is.
pub(crate) fn decode(bytes: &[u8], det: &Detected) -> String {
    det.encoding.decode_without_bom_handling(&bytes[det.bom_len..]).0.into_owned()
}

/// A file's text for the viewer.
pub(crate) struct Preview {
    pub content: String,
    /// True when the file was longer than the cap and got cut off.
    pub truncated: bool,
    /// WHATWG name of the encoding (`UTF-8`, `Shift_JIS`, …).
    pub encoding: &'static str,
    pub bom: bool,
}

/// Read at most `cap` bytes of `path`, refuse binaries, detect and decode.
/// `label` is the path as the caller gave it, for the IO error text.
pub(crate) fn read_preview(path: &Path, label: &str, cap: usize) -> Result<Preview, String> {
    // One byte past the cap tells it was cut, without reading a huge file whole.
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(cap as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("read {label}: {e}"))?;
    let truncated = bytes.len() > cap;
    let slice = &bytes[..bytes.len().min(cap)];
    // Reject binary files (NUL byte heuristic) — the viewer renders text only.
    // UTF-16 text is full of NULs, so its BOM is checked first. `FF FE 00 00`
    // (UTF-32LE, unsupported) also reads as a UTF-16LE BOM: keep it binary.
    let utf16 = matches!(Encoding::for_bom(slice), Some((e, _)) if e == UTF_16LE || e == UTF_16BE)
        && !slice.starts_with(&[0xFF, 0xFE, 0, 0]);
    if !utf16 && slice.iter().take(BINARY_SNIFF).any(|&b| b == 0) {
        return Err(BINARY.to_string());
    }
    let det = detect(slice, !truncated);
    Ok(Preview { content: decode(slice, &det), truncated, encoding: det.encoding.name(), bom: det.bom_len > 0 })
}

/// Write editor text to `path` as UTF-8, keeping a UTF-8 BOM the file already
/// starts with: `read_preview` leaves the BOM out of the text, and BOM-reliant
/// readers (Excel's "CSV UTF-8", PowerShell) misread the file without it.
pub(crate) fn write_text(path: &Path, content: &str) -> std::io::Result<()> {
    let mut head = [0u8; 3];
    // A file shorter than 3 bytes (or unreadable) has no BOM to keep; the write reports any real error.
    let had_bom = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && head == UTF8_BOM;
    if had_bom && !content.starts_with('\u{FEFF}') {
        return std::fs::write(path, [&UTF8_BOM[..], content.as_bytes()].concat());
    }
    std::fs::write(path, content)
}

#[cfg(test)]
mod tests {
    use super::super::{read_within, write_within, FileContent, MAX_FILE_BYTES};
    use super::*;
    use encoding_rs::{EUC_JP, SHIFT_JIS, WINDOWS_1252};

    const JA_CSV: &str = "名前,住所,電話番号\n山田太郎,東京都千代田区丸の内一丁目,03-1234-5678\n\
        佐藤花子,大阪府大阪市北区梅田二丁目,06-9876-5432\nスズキイチロウ,北海道札幌市中央区,011-222-3333\n\
        たなかじろう,福岡県福岡市博多区,092-444-5555\n";

    /// Write `bytes` to a fresh project dir and read it back like the viewer does.
    fn read_bytes(bytes: &[u8]) -> Result<FileContent, String> {
        let dir = std::env::temp_dir().join(format!("puppeteer-enc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("f.txt"), bytes).unwrap();
        let res = read_within(dir.to_str().unwrap(), "f.txt", None);
        let _ = std::fs::remove_dir_all(&dir);
        res
    }

    fn legacy(enc: &'static Encoding, text: &str) -> Vec<u8> {
        let (bytes, _, had_errors) = enc.encode(text);
        assert!(!had_errors, "{} cannot encode the sample", enc.name());
        bytes.into_owned()
    }

    // `UTF_16LE.encode` outputs UTF-8 (WHATWG output-encoding rule), so build these by hand.
    fn utf16le_bom(text: &str) -> Vec<u8> {
        [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect()
    }

    fn utf16be_bom(text: &str) -> Vec<u8> {
        [0xFE, 0xFF].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect()
    }

    fn assert_read(bytes: &[u8], text: &str, encoding: &str, bom: bool) {
        let res = read_bytes(bytes).expect("text file should be readable");
        assert_eq!((res.encoding.as_str(), res.bom, res.truncated), (encoding, bom, false));
        assert_eq!(res.content, text);
    }

    #[test]
    fn utf8_with_and_without_bom() {
        let text = "héllo 日本\n";
        assert_read(text.as_bytes(), text, "UTF-8", false);
        let with_bom = [&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat();
        assert_read(&with_bom, text, "UTF-8", true);
    }

    #[test]
    fn utf16_with_bom_is_text_not_binary() {
        let text = "plain ASCII and 日本語\n";
        let le = utf16le_bom(text);
        assert!(le.contains(&0), "the sample must hold NUL bytes");
        assert_read(&le, text, "UTF-16LE", true);
        assert_read(&utf16be_bom(text), text, "UTF-16BE", true);
    }

    #[test]
    fn utf16le_keeps_crlf() {
        let text = "line1\r\nline2\r\n";
        assert_read(&utf16le_bom(text), text, "UTF-16LE", true);
    }

    #[test]
    fn japanese_legacy_encodings() {
        assert_read(&legacy(SHIFT_JIS, JA_CSV), JA_CSV, "Shift_JIS", false);
        assert_read(&legacy(EUC_JP, JA_CSV), JA_CSV, "EUC-JP", false);
    }

    /// cp932 extensions (`①` = `87 40`, `㈱`) as Excel on Windows writes them, with CRLF.
    #[test]
    fn shift_jis_cp932_extensions_keep_crlf() {
        let text = "①番 ㈱テスト,東京都港区\r\n②番 ㈲サンプル,大阪府堺市\r\n③番 株式会社見本,名古屋市中区\r\n\
            ④番 有限会社試験,横浜市西区\r\n";
        let bytes = legacy(SHIFT_JIS, text);
        assert!(bytes.windows(2).any(|w| w == [0x87, 0x40]), "① must be the cp932 code 87 40");
        let res = read_bytes(&bytes).unwrap();
        assert_eq!((res.encoding.as_str(), res.content.as_str()), ("Shift_JIS", text));
        assert_eq!(res.content.matches("\r\n").count(), text.matches("\r\n").count());
    }

    #[test]
    fn windows_1252_latin_text() {
        let text = "Le café coûte 3 € à la gare, très cher.\nEl niño español comió piñata en mañana.\n\
            Où est la crème brûlée ? Señor, ¿qué pasó?\nPrix spécial : 12 € pour l'été.\n";
        assert!(legacy(WINDOWS_1252, text).contains(&0x80), "€ must be byte 80");
        assert_read(&legacy(WINDOWS_1252, text), text, "windows-1252", false);
    }

    #[test]
    fn a_nul_byte_without_a_utf16_bom_is_binary() {
        let png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52];
        assert_eq!(read_bytes(&png).unwrap_err(), BINARY);
        assert_eq!(read_bytes(&[0xEF, 0xBB, 0xBF, b'a', 0, b'b']).unwrap_err(), BINARY);
        // UTF-32LE BOM: `for_bom` calls it UTF-16LE, but it is not supported text.
        assert_eq!(read_bytes(&[0xFF, 0xFE, 0, 0, b'a', 0, 0, 0]).unwrap_err(), BINARY);
    }

    /// A complete file whose last bytes look like a cut UTF-8 sequence is not UTF-8.
    #[test]
    fn a_whole_file_ending_in_a_partial_utf8_sequence_is_not_utf8() {
        let resume = [b'r', b'e', b's', b'u', b'm', 0xE9];
        assert_ne!(detect(&resume, true).encoding, UTF_8);
        assert_ne!(read_bytes(&resume).unwrap().encoding, "UTF-8");
    }

    /// Save `content` over a file holding `before` through the editor's write path.
    fn save_over(before: &[u8], content: &str) -> Vec<u8> {
        let dir = std::env::temp_dir().join(format!("puppeteer-enc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("f.csv"), before).unwrap();
        let res = write_within(dir.to_str().unwrap(), "f.csv", content, None);
        let after = std::fs::read(dir.join("f.csv"));
        let _ = std::fs::remove_dir_all(&dir);
        res.unwrap();
        after.unwrap()
    }

    #[test]
    fn saving_keeps_a_utf8_bom() {
        let before = [&UTF8_BOM[..], "名前,値\r\n".as_bytes()].concat();
        assert_eq!(save_over(&before, "名前,新\r\n"), [&UTF8_BOM[..], "名前,新\r\n".as_bytes()].concat());
        // Text that already carries U+FEFF is not given a second BOM.
        assert_eq!(save_over(&before, "\u{FEFF}x"), [&UTF8_BOM[..], &b"x"[..]].concat());
    }

    #[test]
    fn saving_does_not_add_a_bom() {
        assert_eq!(save_over("名前,値\n".as_bytes(), "名前,新\n"), "名前,新\n".as_bytes());
    }

    /// `日` straddles the 2 MiB cut: still UTF-8, same text as the old lossy decode.
    #[test]
    fn utf8_cut_mid_character_stays_utf8() {
        let bytes = [vec![b'a'; MAX_FILE_BYTES - 1], "日本語".as_bytes().to_vec()].concat();
        let res = read_bytes(&bytes).unwrap();
        assert_eq!((res.encoding.as_str(), res.bom, res.truncated), ("UTF-8", false, true));
        assert_eq!(res.content, String::from_utf8_lossy(&bytes[..MAX_FILE_BYTES]));
    }

    #[test]
    fn detect_and_decode_on_a_sample() {
        assert_eq!(detect(&[0xE6, 0x97], false).encoding, UTF_8);
        let det = detect(&[0xEF, 0xBB, 0xBF, b'h', b'i'], true);
        assert_eq!((det.encoding, det.bom_len), (UTF_8, 3));
        assert_eq!(decode(&[0xEF, 0xBB, 0xBF, b'h', b'i'], &det), "hi");
    }
}
