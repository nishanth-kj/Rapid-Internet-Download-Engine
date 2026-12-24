//! File categories by extension (Compressed, Documents, Music, …). Used by the engine
//! (per-category folders) and the UI (sidebar, icons).

use serde::{Deserialize, Serialize};

/// File type groups shown under "All Downloads", decided from the file extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileCategory {
    Compressed,
    Documents,
    Music,
    Programs,
    Video,
    Images,
    Other,
}

impl FileCategory {
    pub const ALL: [FileCategory; 7] = [
        FileCategory::Compressed,
        FileCategory::Documents,
        FileCategory::Music,
        FileCategory::Programs,
        FileCategory::Video,
        FileCategory::Images,
        FileCategory::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FileCategory::Compressed => "Compressed",
            FileCategory::Documents => "Documents",
            FileCategory::Music => "Music",
            FileCategory::Programs => "Programs",
            FileCategory::Video => "Video",
            FileCategory::Images => "Images",
            FileCategory::Other => "Other",
        }
    }

    pub fn from_filename(name: &str) -> Self {
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "cab" | "lz" | "lzma" => {
                FileCategory::Compressed
            }
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "rtf" | "txt"
            | "csv" | "epub" | "md" | "chm" => FileCategory::Documents,
            "mp3" | "wav" | "flac" | "aac" | "ogg" | "oga" | "m4a" | "wma" | "opus" | "aiff" | "aif" | "aifc"
            | "m4b" | "m4r" | "mka" | "mp2" | "mpga" | "weba" | "amr" | "ape" | "alac" | "ac3" | "eac3" | "dts" | "wv" | "tta" | "caf" | "mid" | "midi" | "spx" | "au" => FileCategory::Music,
            "exe" | "msi" | "msix" | "appx" | "apk" | "dmg" | "pkg" | "deb" | "rpm" | "appimage" | "bat" | "iso"
            | "img" => FileCategory::Programs,
            "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "mpg" | "mpeg" | "ts" | "3gp" | "3g2" | "mts"
            | "m2ts" | "vob" | "ogv" | "ogm" | "f4v" | "rm" | "rmvb" | "asf" | "divx" | "mxf" | "mpe" | "m2v" => {
                FileCategory::Video
            }
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "tif" | "tiff" | "heic" | "avif" | "ico"
            | "heif" | "jxl" | "jfif" | "jpe" | "apng" | "jp2" | "tga" | "psd" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf" => {
                FileCategory::Images
            }
            _ => FileCategory::Other,
        }
    }
}

impl std::fmt::Display for FileCategory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// File extension for a picture, sound or video type ("image/jpeg; q=1" -> "jpg").
pub fn media_extension(content_type: &str) -> Option<&'static str> {
    let kind = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    Some(match kind.as_str() {
        "image/jpeg" | "image/jpg" | "image/pjpeg" => "jpg",
        "image/png" => "png",
        "image/apng" => "apng",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/avif" => "avif",
        "image/heic" => "heic",
        "image/heif" => "heif",
        "image/jxl" => "jxl",
        "image/bmp" | "image/x-ms-bmp" => "bmp",
        "image/tiff" => "tiff",
        "image/svg+xml" => "svg",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => "m4a",
        "audio/aac" | "audio/aacp" => "aac",
        "audio/ogg" => "ogg",
        "audio/opus" => "opus",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/webm" => "weba",
        "audio/amr" => "amr",
        "audio/midi" | "audio/x-midi" => "mid",
        "video/mp4" | "video/x-m4v" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        "video/x-matroska" => "mkv",
        "video/ogg" => "ogv",
        "video/mpeg" => "mpg",
        "video/mp2t" => "ts",
        "video/x-msvideo" => "avi",
        "video/x-flv" => "flv",
        "video/3gpp" => "3gp",
        "video/x-ms-wmv" => "wmv",
        _ => return None,
    })
}
