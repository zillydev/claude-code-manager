//! Images pasted or dropped into the box: what each is by its first bytes, base64 for the CLI's wire, and the chip
//! naming it above the box. Both CLIs take PNG, JPEG, GIF and WebP.

use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ccm_domain::backend::chat::ImageAttachment;

/// The largest image attached: the cap the transcript reads an image file under (`crates/core` `image_file::MAX_IMAGE_BYTES`).
pub const MAX_BYTES: usize = 20 * 1024 * 1024;

/// The extensions read as images, for a drop and the open panel.
pub const EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    NotImage,
    TooLarge,
}

/// The image type `bytes` start with.
pub fn media_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// `bytes` as the CLI is sent them.
pub fn attachment(bytes: &[u8]) -> Result<ImageAttachment, Refused> {
    if bytes.len() > MAX_BYTES {
        return Err(Refused::TooLarge);
    }
    let media_type = media_type(bytes).ok_or(Refused::NotImage)?;
    Ok(ImageAttachment { media_type: media_type.into(), base64: STANDARD.encode(bytes) })
}

/// How many bytes `base64` decodes to, read off its length and padding: a returned image's size for its chip.
pub fn decoded_len(base64: &str) -> usize {
    let pad = base64.bytes().rev().take_while(|&b| b == b'=').count();
    (base64.len() / 4 * 3).saturating_sub(pad)
}

/// Whether a dropped or pasted file is worth reading as an image, by its extension.
pub fn is_image_path(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The line under the box when an image is not attached.
pub fn refusal_line(why: Refused, name: Option<&str>) -> String {
    let that = name.map_or_else(|| "That image".to_string(), |n| n.to_string());
    match why {
        Refused::NotImage => format!("{that} wasn't attached: only PNG, JPEG, GIF and WebP images can be."),
        Refused::TooLarge => format!("{that} wasn't attached: it is larger than {}.", size_label(MAX_BYTES)),
    }
}

/// An image's chip: its file's name, else `Image N` (`index` from 0), and its size.
pub fn chip_label(name: Option<&str>, index: usize, bytes: usize) -> String {
    let name = name.map_or_else(|| format!("Image {}", index + 1), str::to_string);
    format!("{name} · {}", size_label(bytes))
}

pub const REMOVE_TOOLTIP: &str = "Remove image";

/// `512 B`, `240 KB`, `1.2 MB`.
pub fn size_label(bytes: usize) -> String {
    const KIB: usize = 1024;
    const MIB: usize = KIB * KIB;
    let kib = (bytes + KIB / 2) / KIB;
    match bytes {
        0..KIB => format!("{bytes} B"),
        _ if kib < KIB => format!("{kib} KB"),
        _ => {
            let tenths = (bytes * 10 + MIB / 2) / MIB;
            if tenths.is_multiple_of(10) { format!("{} MB", tenths / 10) } else { format!("{}.{} MB", tenths / 10, tenths % 10) }
        }
    }
}

#[cfg(test)]
mod tests;
