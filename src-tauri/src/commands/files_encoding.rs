//! Text encoding of a previewed file. A file is not always UTF-8: a CSV saved by
//! Excel on a Japanese Windows is Shift_JIS, Notepad's "Unicode" is UTF-16LE
//! with a BOM, an old Latin text is windows-1252. Pick the encoding from the
//! bytes (BOM, then valid UTF-8, then `chardetng`) and decode with
//! `encoding_rs`, so the viewer shows the real text instead of U+FFFD.
//!
//! `detect` / `decode` work on any byte sample, so the large-file reader
//! (`files_range.rs`) reuses them without `read_preview`. The viewer's picker
//! can force one of [`CHOOSABLE`] instead of the detected encoding.

use std::io::Read;
use std::path::Path;

use encoding_rs::{
    Encoding, BIG5, EUC_JP, EUC_KR, GB18030, GBK, ISO_2022_JP, SHIFT_JIS, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1252,
};

/// How many leading bytes the NUL-byte binary check looks at.
const BINARY_SNIFF: usize = 8000;
pub(crate) const BINARY: &str = "Binary file — cannot preview";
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

/// Encodings the viewer's picker offers, in its order (FE list: src/lib/viewerEncoding.ts).
pub(crate) const CHOOSABLE: [&Encoding; 11] =
    [UTF_8, UTF_16LE, UTF_16BE, SHIFT_JIS, EUC_JP, ISO_2022_JP, GBK, GB18030, BIG5, EUC_KR, WINDOWS_1252];

/// The encoding the user picked: `None` = detect. A label `encoding_rs` does
/// not know, or one the picker does not offer (`x-user-defined`), is refused.
pub(crate) fn choosable(label: Option<&str>) -> Result<Option<&'static Encoding>, String> {
    let Some(label) = label else { return Ok(None) };
    Encoding::for_label(label.as_bytes())
        .filter(|e| CHOOSABLE.contains(e))
        .map(Some)
        .ok_or_else(|| format!("Unsupported encoding: {label}"))
}

/// Length of `enc`'s own BOM at the start of `sample` (UTF-8 3, UTF-16 2), else
/// 0: a chosen encoding never skips another encoding's BOM.
pub(crate) fn bom_len_for(enc: &'static Encoding, sample: &[u8]) -> usize {
    match Encoding::for_bom(sample) {
        Some((e, len)) if e == enc => len,
        _ => 0,
    }
}

/// NUL byte heuristic — the viewer renders text only. UTF-16 text is full of
/// NULs, so its BOM is checked first. `FF FE 00 00` (UTF-32LE, unsupported)
/// also reads as a UTF-16LE BOM: keep it binary.
pub(crate) fn is_binary(sample: &[u8]) -> bool {
    let utf16 = matches!(Encoding::for_bom(sample), Some((e, _)) if e == UTF_16LE || e == UTF_16BE)
        && !sample.starts_with(&[0xFF, 0xFE, 0, 0]);
    !utf16 && sample.iter().take(BINARY_SNIFF).any(|&b| b == 0)
}

/// A file's text for the viewer.
pub(crate) struct Preview {
    pub content: String,
    /// True when the file was longer than the cap and got cut off.
    pub truncated: bool,
    /// WHATWG name of the encoding it was decoded with (`UTF-8`, `Shift_JIS`, …).
    pub encoding: &'static str,
    /// What detection picked; differs from `encoding` when one was forced.
    pub detected: &'static str,
    pub bom: bool,
    /// The whole file's length, so the viewer can tell a large file from a huge one.
    pub size: u64,
}

/// Read at most `cap` bytes of `path`, refuse binaries, detect and decode —
/// with `forced` instead of the detected encoding when the user picked one.
/// `label` is the path as the caller gave it, for the IO error text.
pub(crate) fn read_preview(
    path: &Path,
    label: &str,
    cap: usize,
    forced: Option<&'static Encoding>,
) -> Result<Preview, String> {
    // One byte past the cap tells it was cut, without reading a huge file whole.
    let mut bytes = Vec::new();
    let size = std::fs::File::open(path)
        .and_then(|f| {
            let size = f.metadata()?.len();
            f.take(cap as u64 + 1).read_to_end(&mut bytes)?;
            Ok(size)
        })
        .map_err(|e| format!("read {label}: {e}"))?;
    let truncated = bytes.len() > cap;
    let slice = &bytes[..bytes.len().min(cap)];
    // A UTF-16 file without a BOM is full of NULs: picking UTF-16 says it is text.
    let forced_utf16 = matches!(forced, Some(e) if e == UTF_16LE || e == UTF_16BE);
    if !forced_utf16 && is_binary(slice) {
        return Err(BINARY.to_string());
    }
    let det = detect(slice, !truncated);
    let detected = det.encoding.name();
    let used = match forced {
        Some(encoding) => Detected { encoding, bom_len: bom_len_for(encoding, slice) },
        None => det,
    };
    Ok(Preview {
        content: decode(slice, &used),
        truncated,
        encoding: used.encoding.name(),
        detected,
        bom: used.bom_len > 0,
        size,
    })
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
    use super::super::{read_within, write_confined, FileContent, MAX_FILE_BYTES};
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
        let res = read_within(dir.to_str().unwrap(), "f.txt");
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
        let res = write_confined(dir.to_str().unwrap(), "f.csv", content);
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

    /// Write `bytes` and read them back with the picker's `encoding`.
    fn read_forced(bytes: &[u8], encoding: &str) -> Result<FileContent, String> {
        let dir = std::env::temp_dir().join(format!("puppeteer-enc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("f.txt"), bytes).unwrap();
        let res = super::super::read_as(dir.to_str().unwrap(), "f.txt", Some(encoding));
        let _ = std::fs::remove_dir_all(&dir);
        res
    }

    #[test]
    fn forced_encoding_overrides_detection() {
        let bytes = legacy(SHIFT_JIS, JA_CSV);
        let as_utf8 = read_forced(&bytes, "UTF-8").unwrap();
        assert_eq!((as_utf8.encoding.as_str(), as_utf8.detected.as_str()), ("UTF-8", "Shift_JIS"));
        assert!(as_utf8.content.contains('\u{FFFD}'));
        let back = read_forced(&bytes, "shift_jis").unwrap();
        assert_eq!((back.encoding.as_str(), back.content.as_str()), ("Shift_JIS", JA_CSV));
        // Auto reports the same encoding as both.
        let auto = read_bytes(&bytes).unwrap();
        assert_eq!((auto.encoding.as_str(), auto.detected.as_str()), ("Shift_JIS", "Shift_JIS"));
    }

    #[test]
    fn forced_utf16_without_bom_is_text() {
        let text = "no BOM here\n";
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(read_bytes(&bytes).unwrap_err(), BINARY);
        let res = read_forced(&bytes, "UTF-16LE").unwrap();
        assert_eq!((res.content.as_str(), res.bom), (text, false));
    }

    #[test]
    fn forced_encoding_skips_only_its_own_bom() {
        let le = utf16le_bom("hi");
        assert_eq!(read_forced(&le, "UTF-16LE").unwrap().content, "hi");
        // windows-1252 keeps the UTF-16 BOM bytes as text: they are not its BOM.
        let res = read_forced(&le, "windows-1252").unwrap();
        assert_eq!((res.bom, res.content.chars().next()), (false, Some('ÿ')));
        let utf8 = [&UTF8_BOM[..], b"x"].concat();
        assert_eq!(read_forced(&utf8, "UTF-8").unwrap().content, "x");
        assert_eq!(bom_len_for(UTF_16BE, &le), 0);
    }

    #[test]
    fn unknown_or_unlisted_encoding_is_refused() {
        for label in ["utf-7", "replacement", "x-user-defined", "nope"] {
            let err = read_forced(b"abc", label).unwrap_err();
            assert_eq!(err, format!("Unsupported encoding: {label}"));
        }
        assert_eq!(choosable(None).unwrap(), None);
        assert_eq!(choosable(Some("sjis")).unwrap(), Some(SHIFT_JIS));
    }

    #[test]
    fn size_is_the_file_length() {
        assert_eq!(read_bytes(b"12345").unwrap().size, 5);
        let big = vec![b'a'; MAX_FILE_BYTES + 77];
        let res = read_bytes(&big).unwrap();
        assert_eq!((res.size, res.truncated), (big.len() as u64, true));
    }

    #[test]
    fn choosable_list_matches_the_frontend() {
        let fe = include_str!("../../../src/lib/viewerEncoding.ts");
        for enc in CHOOSABLE {
            assert!(fe.contains(&format!("'{}'", enc.name())), "{} missing in viewerEncoding.ts", enc.name());
        }
    }
}
