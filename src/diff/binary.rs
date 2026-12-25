//! Metadata for binary files shown as a note instead of a textual diff.
//!
//! Reads only the file header (a few dozen bytes) and reports the format,
//! pixel dimensions when the header carries them, and the file size.

use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Human description for the file at `path`, or `None` when it cannot be read.
pub fn describe(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut header = [0u8; 65_536];
    let read = File::open(path)
        .ok()?
        .take(header.len() as u64)
        .read(&mut header)
        .ok()?;
    let header = &header[..read];
    Some(describe_bytes(header, meta.len()))
}

/// Same description from an already-read header and total byte size.
pub fn describe_bytes(header: &[u8], size: u64) -> String {
    let (kind, dimensions) = detect(header);
    let mut parts = vec![kind.to_owned()];
    if let Some((width, height)) = dimensions {
        parts.push(format!("{width}×{height}"));
    }
    if size > 0 {
        parts.push(format_size(size));
    }
    format!("{} — binary, no textual diff", parts.join(" · "))
}

fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < KB * KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{:.1} MB", value / (KB * KB))
    }
}

fn detect(header: &[u8]) -> (&'static str, Option<(u32, u32)>) {
    if header.starts_with(b"\x89PNG\r\n\x1a\n") {
        let dims = (header.len() >= 24).then_some((
            u32::from_be_bytes([header[16], header[17], header[18], header[19]]),
            u32::from_be_bytes([header[20], header[21], header[22], header[23]]),
        ));
        return ("PNG image", dims);
    }
    if header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a") {
        let dims = (header.len() >= 10).then_some((
            u32::from(u16::from_le_bytes([header[6], header[7]])),
            u32::from(u16::from_le_bytes([header[8], header[9]])),
        ));
        return ("GIF image", dims);
    }
    if header.starts_with(b"\xff\xd8") {
        return ("JPEG image", jpeg_dimensions(header));
    }
    if header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"WEBP" {
        let dims = webp_dimensions(header);
        return ("WebP image", dims);
    }
    if header.starts_with(b"BM") && header.len() >= 26 {
        let width = i32::from_le_bytes([header[18], header[19], header[20], header[21]]);
        let height = i32::from_le_bytes([header[22], header[23], header[24], header[25]]);
        if width > 0 && height != 0 {
            return ("BMP image", Some((width as u32, height.unsigned_abs())));
        }
        return ("BMP image", None);
    }
    // Common non-image binaries still deserve a useful name.
    if header.starts_with(b"%PDF-") {
        return ("PDF document", None);
    }
    if header.starts_with(b"PK\x03\x04") || header.starts_with(b"PK\x05\x06") {
        return ("ZIP archive", None);
    }
    if header.starts_with(b"\x7fELF") {
        return ("ELF binary", None);
    }
    if header.starts_with(b"\x1f\x8b") {
        return ("gzip archive", None);
    }
    ("binary file", None)
}

fn jpeg_dimensions(header: &[u8]) -> Option<(u32, u32)> {
    let mut index = 2;
    while index + 9 <= header.len() {
        if header[index] != 0xff {
            index += 1;
            continue;
        }
        let marker = header[index + 1];
        index += 2;
        if marker == 0xd8 || marker == 0xd9 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        if index + 2 > header.len() {
            return None;
        }
        let length = usize::from(u16::from_be_bytes([header[index], header[index + 1]]));
        if length < 2 || index + length > header.len() {
            return None;
        }
        let is_sof = matches!(
            marker,
            0xc0 | 0xc1 | 0xc2 | 0xc3 | 0xc5 | 0xc6 | 0xc7 | 0xc9 | 0xca | 0xcb | 0xcd | 0xce | 0xcf
        );
        if is_sof {
            if length < 7 {
                return None;
            }
            let height = u32::from(u16::from_be_bytes([header[index + 3], header[index + 4]]));
            let width = u32::from(u16::from_be_bytes([header[index + 5], header[index + 6]]));
            return (width > 0 && height > 0).then_some((width, height));
        }
        index += length;
    }
    None
}

fn webp_dimensions(header: &[u8]) -> Option<(u32, u32)> {
    if header.len() < 30 {
        return None;
    }
    match &header[12..16] {
        b"VP8X" => {
            let width = 1
                + u32::from(header[24])
                + (u32::from(header[25]) << 8)
                + (u32::from(header[26]) << 16);
            let height = 1
                + u32::from(header[27])
                + (u32::from(header[28]) << 8)
                + (u32::from(header[29]) << 16);
            Some((width, height))
        }
        b"VP8 " if header.len() >= 30 => {
            let width = u32::from(u16::from_le_bytes([header[26], header[27]]) & 0x3fff);
            let height = u32::from(u16::from_le_bytes([header[28], header[29]]) & 0x3fff);
            (width > 0 && height > 0).then_some((width, height))
        }
        b"VP8L" if header.len() >= 25 => {
            let bits = u32::from_le_bytes([header[21], header[22], header[23], header[24]]);
            let width = (bits & 0x3fff) + 1;
            let height = ((bits >> 14) & 0x3fff) + 1;
            Some((width, height))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_header_reports_dimensions_and_size() {
        let mut png = vec![0u8; 33];
        png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        png[16..20].copy_from_slice(&640u32.to_be_bytes());
        png[20..24].copy_from_slice(&480u32.to_be_bytes());
        assert_eq!(
            describe_bytes(&png, 2048),
            "PNG image · 640×480 · 2.0 KB — binary, no textual diff"
        );
    }

    #[test]
    fn gif_bmp_and_unknown_headers_are_named() {
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&16u16.to_le_bytes());
        gif.extend_from_slice(&32u16.to_le_bytes());
        gif.extend_from_slice(&[0u8; 8]);
        assert!(describe_bytes(&gif, 512).starts_with("GIF image · 16×32 · 512 B"));

        let mut bmp = vec![0u8; 26];
        bmp[..2].copy_from_slice(b"BM");
        bmp[18..22].copy_from_slice(&100i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&(-50i32).to_le_bytes());
        assert!(describe_bytes(&bmp, 4096).starts_with("BMP image · 100×50 · 4.0 KB"));

        assert_eq!(
            describe_bytes(b"not an image", 7),
            "binary file · 7 B — binary, no textual diff"
        );
    }

    #[test]
    fn jpeg_sof_segment_is_parsed() {
        let mut jpeg = vec![0xff, 0xd8];
        jpeg.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08, 0x01, 0xe0, 0x02, 0x80]);
        jpeg.extend_from_slice(&[0u8; 20]);
        assert!(describe_bytes(&jpeg, 1024).starts_with("JPEG image · 640×480"));
    }
}
