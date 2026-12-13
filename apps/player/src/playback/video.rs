use std::{ffi::CStr, time::Duration};

use crate::native::{Video, VideoFrame};

use super::Picture;

pub(super) enum Decoder {
    Buffered(Video),
    #[cfg(target_os = "linux")]
    Vulkan(crate::gpu::RemoteVideo),
}

impl Decoder {
    pub(super) fn open(
        path: &CStr,
        probed: Option<crate::ffmpeg::Input>,
        index: i32,
        context: crate::native::RenderContext,
        #[cfg(target_os = "macos")] hardware_decode: bool,
        #[cfg(target_os = "linux")] remote: Option<crate::gpu::RemoteVideo>,
    ) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        if let Some(mut remote) = remote {
            match remote.open(path.to_owned(), index) {
                Ok(()) => return Ok(Self::Vulkan(remote)),
                Err(crate::gpu::RequestError::Closed) => return Err("Playback cancelled".into()),
                Err(crate::gpu::RequestError::Decoder(error)) => {
                    eprintln!("Plico Player: using software decode for this file ({error})")
                }
            }
        }
        #[cfg(target_os = "macos")]
        if hardware_decode {
            return Video::prefer_videotoolbox(path, index, context).map(Self::Buffered);
        }
        if let Some(input) = probed {
            return Ok(Self::Buffered(Video::from_decoder(
                input.video_track(index)?,
                context,
            )));
        }
        Video::track(path, index, context).map(Self::Buffered)
    }

    pub(super) fn seek(&mut self, at: Duration) -> Result<(), String> {
        match self {
            Self::Buffered(video) => video.seek(at),
            #[cfg(target_os = "linux")]
            Self::Vulkan(remote) => remote.seek(at),
        }
    }

    pub(super) fn holds_at(&mut self, frame: VideoFrame, target: Duration) -> Result<bool, String> {
        if target < frame.ends_at() {
            return Ok(true);
        }
        if frame.following().is_some() {
            return Ok(false);
        }
        match self {
            Self::Buffered(video) => video.holds_at(frame, target),
            #[cfg(target_os = "linux")]
            Self::Vulkan(remote) => remote.holds_at(frame, target),
        }
    }

    pub(super) fn previous(&mut self, at: Duration) -> Result<Option<VideoFrame>, String> {
        match self {
            Self::Buffered(video) => video.previous(at),
            #[cfg(target_os = "linux")]
            Self::Vulkan(remote) => remote.previous(at),
        }
    }

    pub(super) fn next(&mut self) -> Result<Option<VideoFrame>, String> {
        match self {
            Self::Buffered(video) => video.next(),
            #[cfg(target_os = "linux")]
            Self::Vulkan(remote) => remote.next(),
        }
    }

    pub(super) fn render(
        &mut self,
        frame: &VideoFrame,
        geometry: super::VideoSettings,
    ) -> Result<Picture, String> {
        match self {
            Self::Buffered(video) => video.render(frame, geometry).map(Picture::Bitmap),
            #[cfg(target_os = "linux")]
            Self::Vulkan(remote) => remote
                .render(frame.transform(geometry), geometry)
                .map(Picture::External),
        }
    }
}
