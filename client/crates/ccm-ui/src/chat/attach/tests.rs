//! Pasted and dropped images: sniffed, capped, encoded and named.

use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

#[test]
fn the_first_bytes_say_what_an_image_is() {
    assert_eq!(media_type(PNG), Some("image/png"));
    assert_eq!(media_type(b"\xff\xd8\xff\xe0JFIF"), Some("image/jpeg"));
    assert_eq!(media_type(b"GIF89a.."), Some("image/gif"));
    assert_eq!(media_type(b"GIF87a.."), Some("image/gif"));
    assert_eq!(media_type(b"RIFF\x10\0\0\0WEBPVP8 "), Some("image/webp"));
    assert_eq!(media_type(b"RIFF\x10\0\0\0WAVEfmt "), None, "a RIFF that is no WebP");
    assert_eq!(media_type(b"<svg xmlns"), None);
    assert_eq!(media_type(b""), None);
}

#[test]
fn an_image_goes_out_as_base64_under_the_cap() {
    let Ok(image) = attachment(PNG) else { panic!("a PNG attaches") };
    assert_eq!(image.media_type, "image/png");
    assert_eq!(STANDARD.decode(&image.base64).ok().as_deref(), Some(PNG));
    assert_eq!(attachment(b"plain text"), Err(Refused::NotImage));
    let mut big = PNG.to_vec();
    big.resize(MAX_BYTES + 1, 0);
    assert_eq!(attachment(&big), Err(Refused::TooLarge));
    big.truncate(MAX_BYTES);
    assert!(attachment(&big).is_ok(), "exactly the cap attaches");
}

#[test]
fn files_chips_and_refusals_are_named() {
    assert!(is_image_path(Path::new("/tmp/Shot.PNG")));
    assert!(is_image_path(Path::new("a.webp")));
    assert!(!is_image_path(Path::new("notes.txt")));
    assert!(!is_image_path(Path::new("png")));
    assert_eq!(chip_label(Some("shot.png"), 0, 245_760), "shot.png · 240 KB");
    assert_eq!(chip_label(None, 1, 1_258_291), "Image 2 · 1.2 MB");
    assert_eq!(size_label(512), "512 B");
    assert_eq!(size_label(2 * 1024 * 1024), "2 MB");
    assert_eq!(size_label(1024 * 1024 - 1), "1 MB", "never 1024 KB");
    assert_eq!(size_label(1024 * 1024 - 600), "1023 KB");
    assert_eq!(refusal_line(Refused::TooLarge, Some("huge.png")), "huge.png wasn't attached: it is larger than 20 MB.");
    assert_eq!(refusal_line(Refused::NotImage, None), "That image wasn't attached: only PNG, JPEG, GIF and WebP images can be.");
}

#[test]
fn a_returned_images_size_is_read_off_its_base64() {
    for n in 0..8 {
        let bytes = vec![7u8; n];
        assert_eq!(decoded_len(&STANDARD.encode(&bytes)), n, "{n} bytes");
    }
}
