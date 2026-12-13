use std::{ffi::CStr, time::Duration};

use crate::native::{Video, VideoFrame};

use super::Picture;

pub(super) enum Decoder {
    Software(Video),
    #[cfg(target_os = "linux")]
    Vulkan(crate::gpu::RemoteVideo),
}

impl Decoder {
    pub(super) fn open(
        path: &CStr,
        index: i32,
        context: crate::native::RenderContext,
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
        Video::track(path, index, context).map(Self::Software)
    }

    pub(super) fn seek(&mut self, at: Duration) -> Result<(), String> {
        match self {
            Self::Software(video) => video.seek(at),
            #[cfg(target_os = "linux")]
            Self::Vulkan(remote) => remote.seek(at),
        }
    }

    pub(super) fn previous(&mut self, at: Duration) -> Result<Option<VideoFrame>, String> {
        match self {
            Self::Software(video) => video.previous(at),
            #[cfg(target_os = "linux")]
            Self::Vulkan(remote) => remote.previous(at),
        }
    }

    pub(super) fn next(&mut self) -> Result<Option<VideoFrame>, String> {
        match self {
            Self::Software(video) => video.next(),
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
            Self::Software(video) => video.render(frame, geometry).map(Picture::Bitmap),
            #[cfg(target_os = "linux")]
            Self::Vulkan(remote) => remote
                .render(frame.transform(geometry), geometry)
                .map(Picture::External),
        }
    }
}
