//! Files that can be played while they are downloaded.

/// The media type of a video or audio file, by the end of its name.
pub fn media_type(name: &str) -> Option<&'static str> {
    let end = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match end.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "mpg" | "mpeg" => "video/mpeg",
        "ts" | "m2ts" => "video/mp2t",
        "ogv" => "video/ogg",
        "3gp" => "video/3gpp",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "wma" => "audio/x-ms-wma",
        _ => return None,
    })
}

/// Whether browsers usually play a file of this type.
pub fn is_for_browsers(media_type: &str) -> bool {
    media_type.starts_with("audio/") && media_type != "audio/x-ms-wma"
        || matches!(media_type, "video/mp4" | "video/webm" | "video/ogg")
}
