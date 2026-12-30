//! Images on the system pasteboard. GPUI already handles text.

use std::{fs, path::Path};

use objc2_foundation::{NSData, NSDataReadingOptions, NSString, NSURL};
use objc2_ui_kit::{UIImagePNGRepresentation, UIPasteboard};
use objc2_uniform_type_identifiers::{UTType, UTTypeImage};

use crate::{
    Error, Result,
    files::{LocalFile, temporary_path},
};

/// Kept in their original encoding; anything else is converted to PNG.
const FORMATS: [&str; 5] = [
    "public.png",
    "public.jpeg",
    "public.heic",
    "com.compuserve.gif",
    "org.webmproject.webp",
];

/// Safe to poll: checking does not trigger the paste permission prompt.
pub fn has_image() -> bool {
    unsafe { UIPasteboard::generalPasteboard().hasImages() }
}

/// Saves the copied image to a temporary file. iOS may ask the user first
/// unless this follows a system paste command.
pub fn read_image() -> Result<Option<LocalFile>> {
    let pasteboard = UIPasteboard::generalPasteboard();
    if !has_image() {
        return Ok(None);
    }
    for format in FORMATS {
        let format = NSString::from_str(format);
        if let Some(data) = pasteboard.dataForPasteboardType(&format) {
            let extension = UTType::typeWithIdentifier(&format)
                .and_then(|kind| kind.preferredFilenameExtension())
                .map_or_else(|| "png".to_owned(), |extension| extension.to_string());
            return save(&data, &extension).map(Some);
        }
    }
    // SAFETY: the pasteboard returns an immutable image.
    let image = unsafe { pasteboard.image() };
    image
        .and_then(|image| UIImagePNGRepresentation(&image))
        .map(|data| save(&data, "png"))
        .transpose()
}

pub fn write_image(path: &Path) -> Result<()> {
    let kind = path
        .extension()
        .and_then(|extension| extension.to_str())
        .and_then(|extension| UTType::typeWithFilenameExtension(&NSString::from_str(extension)))
        .filter(|kind| kind.conformsToType(unsafe { UTTypeImage }))
        .ok_or_else(|| Error::System("not an image file".into()))?;
    let url = NSURL::from_file_path(path).ok_or_else(|| Error::System("invalid path".into()))?;
    let data = NSData::dataWithContentsOfURL_options_error(
        &url,
        NSDataReadingOptions::DataReadingMappedIfSafe,
    )
    .map_err(|error| Error::from(&*error))?;
    UIPasteboard::generalPasteboard().setData_forPasteboardType(&data, &kind.identifier());
    Ok(())
}

fn save(data: &NSData, extension: &str) -> Result<LocalFile> {
    let path = temporary_path(&format!("image.{extension}"))?;
    fs::write(&path, data.to_vec())?;
    Ok(LocalFile::from_path(path)?)
}
