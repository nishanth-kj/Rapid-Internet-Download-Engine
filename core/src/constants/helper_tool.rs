/// Programs RIDE uses when they are there, and can download itself (Help › Plugins).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HelperTool {
    YtDlp,
    Ffmpeg,
    SevenZip,
    Deno,
}

impl HelperTool {
    pub const ALL: [HelperTool; 4] = [HelperTool::YtDlp, HelperTool::Ffmpeg, HelperTool::SevenZip, HelperTool::Deno];

    pub fn name(self) -> &'static str {
        match self {
            HelperTool::YtDlp => "yt-dlp",
            HelperTool::Ffmpeg => "FFmpeg",
            HelperTool::SevenZip => "7-Zip",
            HelperTool::Deno => "Deno",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            HelperTool::YtDlp => "Videos from YouTube and other video sites",
            HelperTool::Ffmpeg => "Joins picture and sound, converts to MP3",
            HelperTool::SevenZip => "Opens .rar, .7z and other archives",
            HelperTool::Deno => "Helps yt-dlp find every quality on YouTube",
        }
    }
}
