//! What an image's header says: its type and its size. The server takes an upload for
//! what its bytes are, not for what its sender says, and its size tells whether Claude's
//! API would take it inside a tool's answer.

use crate::ImageType;

/// Claude's API takes no image longer than this on a side once a request holds more
/// than 20, which an agent's history soon does. A larger image is not sent inside a tool's
/// answer: the agent opens it from its file, and its own tools scale it.
pub const MAX_SIDE: u32 = 2000;

/// The IEND chunk, which ends every PNG.
const PNG_END: [u8; 12] = [0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageHeader {
    pub kind: ImageType,
    pub width: u32,
    pub height: u32,
}

impl ImageHeader {
    /// None for anything but a whole PNG, JPEG or WebP image of some size. One cut short
    /// is refused here, not by Claude's API once an agent has it in its history.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        // Whole: the end marker is there. Some writers add data after it.
        let (kind, (width, height), whole) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            // The IHDR chunk comes first.
            (bytes.get(12..16)? == b"IHDR").then_some(())?;
            let whole = bytes.windows(PNG_END.len()).any(|chunk| chunk == PNG_END);
            (ImageType::Png, (be32(bytes, 16)?, be32(bytes, 20)?), whole)
        } else if bytes.starts_with(&[0xff, 0xd8]) {
            let (size, scan) = jpeg_frame(bytes)?;
            // The scan data escapes every FF byte, so FF D9 in it is the end marker.
            let whole = bytes
                .get(scan..)
                .is_some_and(|data| data.windows(2).any(|pair| pair == [0xff, 0xd9]));
            (ImageType::Jpeg, size, whole)
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12)? == b"WEBP" {
            let riff = usize::try_from(le32(bytes, 4)?).ok()?.checked_add(8)?;
            (ImageType::Webp, webp_size(bytes)?, riff <= bytes.len())
        } else {
            return None;
        };
        (whole && width > 0 && height > 0).then_some(Self {
            kind,
            width,
            height,
        })
    }
}

impl ImageType {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }
}

/// The size in the frame header, and where the scan data starts, walking the segments
/// before it.
fn jpeg_frame(bytes: &[u8]) -> Option<((u32, u32), usize)> {
    let mut size = None;
    let mut at = 2;
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        match marker {
            // Fill byte before a marker.
            0xff => {
                at += 1;
                continue;
            }
            // Markers without a length.
            0x01 | 0xd0..=0xd7 => {
                at += 2;
                continue;
            }
            // The end before any scan.
            0xd9 => return None,
            _ => {}
        }
        let next = at + 2 + usize::from(be16(bytes, at + 2)?);
        match marker {
            // Start of scan: none without a frame header first.
            0xda => return Some((size?, next)),
            // SOF0 to SOF15, which C4 (DHT), C8 (JPG) and CC (DAC) share the range with.
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) && size.is_none() => {
                let height = be16(bytes, at + 5)?;
                let width = be16(bytes, at + 7)?;
                size = Some((width.into(), height.into()));
            }
            _ => {}
        }
        at = next;
    }
}

/// The size from the first chunk: lossy, lossless, or the extended format's canvas.
fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    match bytes.get(12..16)? {
        b"VP8 " => {
            (bytes.get(23..26)? == [0x9d, 0x01, 0x2a]).then_some(())?;
            let width = u32::from(le16(bytes, 26)? & 0x3fff);
            let height = u32::from(le16(bytes, 28)? & 0x3fff);
            Some((width, height))
        }
        b"VP8L" => {
            (*bytes.get(20)? == 0x2f).then_some(())?;
            let bits = u32::from_le_bytes(bytes.get(21..25)?.try_into().ok()?);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8X" => Some((le24(bytes, 24)? + 1, le24(bytes, 27)? + 1)),
        _ => None,
    }
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn le16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn le24(bytes: &[u8], at: usize) -> Option<u32> {
    let [a, b, c] = bytes.get(at..at + 3)?.try_into().ok()?;
    Some(u32::from_le_bytes([a, b, c, 0]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(kind: ImageType, width: u32, height: u32) -> Option<ImageHeader> {
        Some(ImageHeader {
            kind,
            width,
            height,
        })
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend(b"pixels");
        bytes.extend(PNG_END);
        bytes
    }

    #[test]
    fn a_whole_png() {
        let bytes = png(1280, 12_000);
        assert_eq!(
            ImageHeader::read(&bytes),
            header(ImageType::Png, 1280, 12_000)
        );
        assert_eq!(ImageHeader::read(&bytes[..22]), None);
        assert_eq!(
            ImageHeader::read(&bytes[..bytes.len() - 1]),
            None,
            "cut short"
        );
        assert_eq!(ImageHeader::read(&png(0, 10)), None, "no width");
        let trailed = [bytes.as_slice(), b"trailer"].concat();
        assert!(ImageHeader::read(&trailed).is_some());
    }

    #[test]
    fn a_jpeg_past_other_segments() {
        // SOI, APP0, a fill byte, SOF2 of 800x600, a table holding FF D9, SOS, scan data,
        // EOI, padding.
        let mut bytes = vec![
            0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xff, 0xc2, 0, 8, 8,
        ];
        bytes.extend(600u16.to_be_bytes());
        bytes.extend(800u16.to_be_bytes());
        bytes.extend([
            0, 0xff, 0xc4, 0, 4, 0xff, 0xd9, 0xff, 0xda, 0, 2, 0x12, 0x34,
        ]);
        bytes.extend([0xff, 0xd9, 0, 0]);
        assert_eq!(ImageHeader::read(&bytes), header(ImageType::Jpeg, 800, 600));
        assert_eq!(ImageHeader::read(&bytes[..30]), None, "cut short");
        assert_eq!(ImageHeader::read(&bytes[..20]), None, "cut in the tables");
        let trailed = [bytes.as_slice(), b"MPF trailer"].concat();
        assert!(ImageHeader::read(&trailed).is_some());
        assert_eq!(ImageHeader::read(&bytes[..17]), None);
        let no_frame = [0xff, 0xd8, 0xff, 0xc4, 0, 2, 0xff, 0xda];
        assert_eq!(ImageHeader::read(&no_frame), None);
    }

    #[test]
    fn webp_in_all_three_forms() {
        let riff = |chunk: &[u8], rest: &[u8]| {
            let mut bytes = [b"RIFF\0\0\0\0WEBP".as_slice(), chunk, b"\0\0\0\0", rest].concat();
            let size = u32::try_from(bytes.len() - 8).unwrap();
            bytes[4..8].copy_from_slice(&size.to_le_bytes());
            bytes
        };
        let lossy = riff(
            b"VP8 ",
            &[0, 0, 0, 0x9d, 0x01, 0x2a, 0x20, 0x03, 0x58, 0x02],
        );
        assert_eq!(ImageHeader::read(&lossy), header(ImageType::Webp, 800, 600));
        let bits: u32 = 799 | (599 << 14);
        let lossless = riff(b"VP8L", &[[0x2f].as_slice(), &bits.to_le_bytes()].concat());
        assert_eq!(
            ImageHeader::read(&lossless),
            header(ImageType::Webp, 800, 600)
        );
        let extended = riff(b"VP8X", &[0, 0, 0, 0, 0x1f, 0x03, 0, 0x57, 0x02, 0]);
        assert_eq!(
            ImageHeader::read(&extended),
            header(ImageType::Webp, 800, 600)
        );
        assert_eq!(ImageHeader::read(&extended[..29]), None, "cut short");
        assert_eq!(ImageHeader::read(&riff(b"VP8 ", &[0; 3])), None);
    }

    #[test]
    fn anything_else_is_no_image() {
        assert_eq!(ImageHeader::read(b"<svg onload=alert(1)>"), None);
        assert_eq!(ImageHeader::read(b""), None);
    }
}
