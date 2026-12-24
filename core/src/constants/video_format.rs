use crate::define_code_value_enum;

define_code_value_enum! {
    /// What video-site downloads are saved as (Options › Advanced).
    #[derive(Default)]
    pub enum VideoFormat(i32, &'static str) {
        #[default]
        Mp4(0, "MP4 video"),
        Mkv(1, "MKV video"),
        Webm(2, "WebM video"),
        AudioM4a(3, "Audio only (M4A)"),
        AudioMp3(4, "Audio only (MP3)"),
        AudioOpus(5, "Audio only (Opus)"),
    }
}

impl VideoFormat {
    /// File extension of the finished file.
    pub fn ext(&self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::Webm => "webm",
            Self::AudioM4a => "m4a",
            Self::AudioMp3 => "mp3",
            Self::AudioOpus => "opus",
        }
    }

    /// Only the sound is kept.
    pub fn is_audio(&self) -> bool {
        matches!(self, Self::AudioM4a | Self::AudioMp3 | Self::AudioOpus)
    }
}

/// The highest resolution to take, in lines; 0 = the best there is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VideoQuality(pub u32);

impl VideoQuality {
    const STEPS: [u32; 10] = [0, 4320, 2160, 1440, 1080, 720, 480, 360, 240, 144];

    /// The ones worth offering for a video whose best is `best` lines (0 = unknown).
    pub fn up_to(best: u32) -> Vec<Self> {
        Self::STEPS.into_iter().filter(|h| best == 0 || *h <= best).map(Self).collect()
    }
}

impl std::fmt::Display for VideoQuality {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            0 => f.write_str("Best quality"),
            4320 => f.write_str("4320p (8K)"),
            2160 => f.write_str("2160p (4K)"),
            h => write!(f, "{h}p"),
        }
    }
}

/// How one video is saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VideoChoice {
    pub format: VideoFormat,
    pub quality: VideoQuality,
}
