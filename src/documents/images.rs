use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::{folders, is_only_in_cloud, open_address, Opened, NOT_HERE};
use crate::html::{self, Visitor};
use crate::json::Object;
use crate::keys;
use crate::work::failed;
use crate::work_page::{Refusal, KEY_STAYS};

const MAX_BYTES: u64 = 10 << 20;
const START_BYTES: u64 = 4096;
const SVG: &str = "image/svg+xml";
const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox; frame-ancestors 'none'";

static SVG_START: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)^\s*(?:<\?xml(?:(?!\?>).)*\?>\s*)?(?:<!--(?:(?!-->).)*-->\s*|<!DOCTYPE svg[^>\[]*>\s*)*<svg(?=[\s>])[^>]*").expect("the start of an SVG compiles")
});
static SVG_SIZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\s(width|height|viewBox)\s*=\s*["']([^"'%]*)["']"#).expect("the size of an SVG compiles"));

type Size = (u32, u32);

struct Image {
    kind: &'static str,
    size: Option<Size>,
}

pub(super) fn is_image(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg"].iter().any(|end| name.ends_with(end))
}

/// The browser believes the kind that senpai names, so the name of the file has
/// no say in it.
fn look(file: &mut File) -> Option<Image> {
    let mut start = Vec::new();
    file.by_ref().take(START_BYTES).read_to_end(&mut start).ok()?;
    let image = |kind, size: Option<Size>| Some(Image { kind, size: size.filter(|(width, height)| *width > 0 && *height > 0) });
    match start.as_slice() {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => image("image/png", size_of_png(&start)),
        [0xff, 0xd8, 0xff, ..] => image("image/jpeg", size_of_jpeg(file)),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => image("image/gif", little(&start, 6, 2).zip(little(&start, 8, 2))),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => image("image/webp", size_of_webp(&start)),
        _ => {
            let text = String::from_utf8_lossy(&start);
            let tag = SVG_START.find(text.trim_start_matches('\u{feff}')).ok().flatten()?;
            image(SVG, size_of_svg(tag.as_str()))
        }
    }
}

fn little(bytes: &[u8], at: usize, count: usize) -> Option<u32> {
    Some(bytes.get(at..at + count)?.iter().rev().fold(0, |number, &byte| number << 8 | u32::from(byte)))
}

fn big(bytes: &[u8], at: usize, count: usize) -> Option<u32> {
    Some(bytes.get(at..at + count)?.iter().fold(0, |number, &byte| number << 8 | u32::from(byte)))
}

fn size_of_png(start: &[u8]) -> Option<Size> {
    big(start, 16, 4).zip(big(start, 20, 4))
}

fn size_of_webp(start: &[u8]) -> Option<Size> {
    match start.get(12..16)? {
        b"VP8 " => Some((little(start, 26, 2)? & 0x3fff, little(start, 28, 2)? & 0x3fff)),
        b"VP8L" => little(start, 21, 4).map(|bits| ((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1)),
        b"VP8X" => Some((little(start, 24, 3)? + 1, little(start, 27, 3)? + 1)),
        _ => None,
    }
}

/// A camera writes its preview and its colors before the size.
fn size_of_jpeg(file: &mut File) -> Option<Size> {
    const MAX_PARTS: usize = 200;
    file.seek(SeekFrom::Start(2)).ok()?;
    for _ in 0..MAX_PARTS {
        let mut head = [0; 9];
        file.read_exact(&mut head).ok()?;
        let [0xff, mark, ..] = head else { return None };
        if matches!(mark, 0xc0..=0xcf) && !matches!(mark, 0xc4 | 0xc8 | 0xcc) {
            return big(&head, 7, 2).zip(big(&head, 5, 2));
        }
        file.seek(SeekFrom::Current(i64::from(big(&head, 2, 2)?) + 2 - head.len() as i64)).ok()?;
    }
    None
}

fn size_of_svg(tag: &str) -> Option<Size> {
    let named = |wanted: &str| {
        let found = SVG_SIZE.captures_iter(tag).flatten().find(|found| found.get(1).is_some_and(|name| name.as_str() == wanted));
        found.and_then(|found| Some(found.get(2)?.as_str().to_string()))
    };
    let number = |text: &str| text.trim().trim_end_matches("px").parse::<f32>().ok().filter(|number| (1.0..=100_000.0).contains(number)).map(|number| number.round() as u32);
    let sides = named("width").and_then(|text| number(&text)).zip(named("height").and_then(|text| number(&text)));
    sides.or_else(|| {
        let view = named("viewBox")?;
        let view: Vec<&str> = view.split([' ', ',']).filter(|part| !part.is_empty()).collect();
        number(view.get(2)?).zip(number(view.get(3)?))
    })
}

pub(super) fn about(mut opened: Opened) -> Object {
    let about = Object::new().with("path", opened.path.to_string_lossy().as_ref()).with("isImage", true);
    if opened.about.len() > MAX_BYTES {
        return about.with("isLarge", true);
    }
    // The first read of a file that is only in iCloud downloads all of it.
    let size = if is_only_in_cloud(&opened.about) { None } else { look(&mut opened.file).and_then(|image| image.size) };
    match size {
        Some((width, height)) => about.with("width", width).with("height", height),
        None => about,
    }
}

struct Body {
    bytes: Box<dyn Read>,
    length: u64,
    kind: &'static str,
}

fn open(parts: &[&str], visitor: Visitor) -> Result<Body, Refusal> {
    let Opened { mut file, about, path, .. } = open_address(&folders::read(), parts, is_image)?;
    let kind = look(&mut file).ok_or_else(|| (404, NOT_HERE.to_string()))?.kind;
    let length = about.len();
    if length > MAX_BYTES {
        return Err((413, "This image is larger than 10 MB, so it does not open here.".into()));
    }
    let unread = |e: io::Error| (500, failed("read", &path, &e));
    file.rewind().map_err(unread)?;
    if visitor == Visitor::Computer || kind != SVG {
        // The length goes out first, and the file can become shorter after it.
        return Ok(Body { bytes: Box::new(file.chain(io::repeat(0)).take(length)), length, kind });
    }
    let mut text = Vec::with_capacity(length as usize + 1);
    file.take(MAX_BYTES).read_to_end(&mut text).map_err(unread)?;
    if keys::has_key(&String::from_utf8_lossy(&text)) {
        return Err((403, KEY_STAYS.into()));
    }
    Ok(Body { length: text.len() as u64, bytes: Box::new(io::Cursor::new(text)), kind })
}

pub(crate) fn serve(request: tiny_http::Request, parts: &[&str], visitor: Visitor) {
    match open(parts, visitor) {
        Ok(Body { bytes, length, kind }) => html::respond_from(request, 200, bytes, length as usize, kind, POLICY),
        Err((status, error)) => html::fail(request, status, &error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os;
    use std::fs;

    fn look_at(bytes: &[u8]) -> Option<(&'static str, Option<Size>)> {
        let path = std::env::temp_dir().join(format!("senpai-image-{}", os::uuid4_hex()));
        fs::write(&path, bytes).unwrap();
        let image = look(&mut File::open(&path).unwrap());
        fs::remove_file(path).unwrap();
        image.map(|image| (image.kind, image.size))
    }

    #[test]
    fn the_content_names_the_kind_and_the_size() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x02\x80\0\0\x01\xe0";
        assert_eq!(look_at(png), Some(("image/png", Some((640, 480)))));
        assert_eq!(look_at(b"GIF89a\x40\x01\xc8\0"), Some(("image/gif", Some((320, 200)))));
        let mut jpeg = b"\xff\xd8\xff\xe1\x27\x10".to_vec();
        jpeg.extend(vec![0; 9998]);
        jpeg.extend(b"\xff\xc4\0\x08\0\0\0\0\0\0\xff\xc2\0\x11\x08\x01\xe0\x02\x80\x03");
        assert_eq!(look_at(&jpeg), Some(("image/jpeg", Some((640, 480)))));
        assert_eq!(look_at(b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x7f\x02\0\xdf\x01\0"), Some(("image/webp", Some((640, 480)))));
        assert_eq!(look_at(b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0\0\0\x9d\x01\x2a\x80\x02\xe0\x01"), Some(("image/webp", Some((640, 480)))));
        assert_eq!(look_at(b"RIFF\0\0\0\0WEBPVP8L\0\0\0\0\x2f\x7f\xc2\x77\0"), Some(("image/webp", Some((640, 480)))));
        assert_eq!(look_at(&png[..12]), Some(("image/png", None)), "a file that ends early has no size");
        assert_eq!(look_at(b"\xff\xd8\xff\xe1\0\0"), Some(("image/jpeg", None)));
    }

    #[test]
    fn an_svg_starts_as_one() {
        for (text, size) in [
            ("<svg width=\"640\" height='480px'></svg>", Some((640, 480))),
            ("\u{feff}<?xml version=\"1.0\"?>\n<!-- cups -->\n<!DOCTYPE svg PUBLIC \"a\" \"b\">\n<svg viewBox=\"0 0 64.2,48\">", Some((64, 48))),
            ("<svg width=\"100%\" height=\"100%\" viewBox=\"0 0 64 48\">", Some((64, 48))),
            ("<svg>", None),
        ] {
            assert_eq!(look_at(text.as_bytes()), Some((SVG, size)), "{text}");
        }
        for text in ["", "<svgx>", "<html><svg>", "# Cups\n<svg>", "<!DOCTYPE html><svg>", "<!DOCTYPE svg [<!ENTITY a \"b\">]><svg>", "<script>"] {
            assert_eq!(look_at(text.as_bytes()), None, "{text}");
        }
    }

    #[test]
    fn comments_without_an_svg_are_not_tried_in_every_order() {
        let comments = "<!---->".repeat(500);
        assert!(!SVG_START.is_match(&comments).expect("the search ends before the limit of the engine"));
        assert!(SVG_START.is_match(&format!("{comments}<svg>")).unwrap());
    }
}
