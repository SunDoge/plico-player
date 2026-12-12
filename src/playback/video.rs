use std::{ffi::CStr, time::Duration};

use crate::native::{Video, VideoFrame};

use super::Picture;

pub(super) enum Decoder {
    Software(Video),
    #[cfg(target_os = "linux")]
    Vulkan {
        remote: crate::gpu::RemoteVideo,
        duration: Option<Duration>,
        seekable: bool,
    },
}

impl Decoder {
    pub(super) fn open(
        path: &CStr,
        #[cfg(target_os = "linux")] remote: Option<crate::gpu::RemoteVideo>,
    ) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        if let Some(mut remote) = remote {
            match remote.open(path.to_owned()) {
                Ok((duration, seekable)) => {
                    return Ok(Self::Vulkan {
                        remote,
                        duration,
                        seekable,
                    });
                }
                Err(error) => {
                    eprintln!("Plico Player: using software decode for this file ({error})")
                }
            }
        }
        Video::open(path).map(Self::Software)
    }

    pub(super) fn info(&self) -> (Option<Duration>, bool) {
        match self {
            Self::Software(video) => (video.duration(), video.seekable()),
            #[cfg(target_os = "linux")]
            Self::Vulkan {
                duration, seekable, ..
            } => (*duration, *seekable),
        }
    }

    pub(super) fn seek(&mut self, at: Duration) -> Result<(), String> {
        match self {
            Self::Software(video) => video.seek(at),
            #[cfg(target_os = "linux")]
            Self::Vulkan { remote, .. } => remote.seek(at),
        }
    }

    pub(super) fn next(&mut self) -> Result<Option<VideoFrame>, String> {
        match self {
            Self::Software(video) => video.next(),
            #[cfg(target_os = "linux")]
            Self::Vulkan { remote, .. } => remote.next(),
        }
    }

    pub(super) fn render(&mut self, frame: &VideoFrame) -> Result<Picture, String> {
        match self {
            Self::Software(video) => video.render(frame).map(Picture::Bitmap),
            #[cfg(target_os = "linux")]
            Self::Vulkan { remote, .. } => {
                remote.render(frame.output_size()).map(Picture::External)
            }
        }
    }
}
