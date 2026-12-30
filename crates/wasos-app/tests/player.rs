#![cfg(all(
    feature = "abi",
    feature = "audio",
    feature = "gpu",
    feature = "blocks",
    feature = "https",
    feature = "nav",
    feature = "shell",
    feature = "cache"
))]

#[path = "player/common.rs"]
mod common;

#[path = "player/progressive_av.rs"]
mod progressive_av;

#[path = "player/video_material.rs"]
mod video_material;

#[cfg(all(feature = "media", feature = "audio", feature = "gpu", unix))]
#[path = "player/mp4_playback.rs"]
mod mp4_playback;

#[cfg(all(feature = "media", feature = "audio", feature = "gpu", unix))]
#[path = "player/audio_and_picker.rs"]
mod audio_and_picker;

#[cfg(all(feature = "media", feature = "audio", feature = "gpu", unix))]
#[path = "player/playlist.rs"]
mod playlist;

#[cfg(all(feature = "media", feature = "audio", feature = "gpu", unix))]
#[path = "player/video_planes_and_4k.rs"]
mod video_planes_and_4k;
