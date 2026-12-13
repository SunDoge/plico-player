//! Only explicit HTTP(S) inputs get network access. Local media and external
//! subtitles cannot silently turn into network clients via nested playlists.
use super::*;
use std::sync::Arc;
mod activity;
mod subtitle;
pub(crate) use activity::StreamIo;
pub(crate) use subtitle::download_subtitle;

#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub path: &'a CStr,
    pub io: Option<&'a Arc<StreamIo>>,
}

impl<'a> Source<'a> {
    pub(super) fn is_vobsub(self) -> bool {
        self.io.is_none()
            && self
                .path
                .to_bytes()
                .last_chunk::<4>()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(b".idx"))
    }

    pub fn local(path: &'a CStr) -> Self {
        Self { path, io: None }
    }
}

const READ_TIMEOUT_US: &CStr = c"10000000";

// FFmpeg's OpenSSL backend can enable peer verification without
// loading the distro trust bundle. Apply it to nested HLS requests too.
fn network_options() -> impl Iterator<Item = (&'static CStr, &'static CStr)> {
    let common = [(c"tls_verify", c"1"), (c"rw_timeout", READ_TIMEOUT_US)].into_iter();
    #[cfg(target_os = "linux")]
    let common = common.chain({
        static ROOTS: std::sync::OnceLock<Option<std::ffi::CString>> = std::sync::OnceLock::new();
        ROOTS
            .get_or_init(|| {
                let path = std::env::var_os("SSL_CERT_FILE")
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        [
                            "/etc/ssl/certs/ca-certificates.crt",
                            "/etc/pki/tls/certs/ca-bundle.crt",
                            "/etc/ssl/cert.pem",
                            "/etc/ssl/ca-bundle.pem",
                        ]
                        .into_iter()
                        .map(std::path::PathBuf::from)
                        .find(|p| p.is_file())
                    })?;
                std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()
            })
            .as_deref()
            .map(|p| (c"ca_file", p))
    });
    common
}

type Open = unsafe extern "C" fn(
    *mut AVFormatContext,
    *mut *mut AVIOContext,
    *const std::ffi::c_char,
    i32,
    *mut *mut AVDictionary,
) -> i32;

pub(super) struct Network {
    io: Arc<StreamIo>,
    open: Open,
}

unsafe extern "C" fn interrupted(opaque: *mut c_void) -> i32 {
    // SAFETY: Decoder retains this Arc until avformat_close_input returns.
    unsafe { &*opaque.cast::<Network>() }.io.interrupt().into()
}

// FFmpeg 7.1 copies only a subset of options to HLS segments. In particular
// tls_verify is not carried over. Enforce verification and the read timeout
// for every URL, including keys.
unsafe extern "C" fn open_url(
    ctx: *mut AVFormatContext,
    pb: *mut *mut AVIOContext,
    url: *const std::ffi::c_char,
    flags: i32,
    options: *mut *mut AVDictionary,
) -> i32 {
    // SAFETY: FFmpeg passes a live format context and terminated URL. Child
    // contexts inherit the opaque pointer when using the parent's io_open.
    let network = unsafe { &*(*ctx).opaque.cast::<Network>() };
    let raw = unsafe { CStr::from_ptr(url) }.to_bytes();
    let uri = raw
        .strip_prefix(b"crypto+")
        .or_else(|| raw.strip_prefix(b"crypto:"))
        .unwrap_or(raw);
    if !(uri.starts_with(b"http://") || uri.starts_with(b"https://")) {
        return -1;
    }
    let mut temporary = Options::default();
    let opts = if options.is_null() {
        &mut temporary.0
    } else {
        options
    };
    // SAFETY: either FFmpeg or temporary owns the mutable dictionary.
    unsafe {
        for (key, value) in network_options() {
            let result = av_dict_set(opts, key.as_ptr(), value.as_ptr(), 0);
            if result < 0 {
                return result;
            }
        }
        (network.open)(ctx, pb, url, flags, opts)
    }
}

#[derive(Default)]
struct Options(*mut AVDictionary);

impl Options {
    fn set(&mut self, key: &CStr, value: &CStr) -> Result<(), String> {
        // SAFETY: With flags=0 libavutil copies both strings.
        check(unsafe { av_dict_set(&mut self.0, key.as_ptr(), value.as_ptr(), 0) })?;
        Ok(())
    }
}
impl Drop for Options {
    fn drop(&mut self) {
        // SAFETY: Only options not consumed by FFmpeg remain here.
        unsafe { av_dict_free(&mut self.0) }
    }
}

impl Decoder {
    // SAFETY: the caller owns this demuxer's cursor and an empty packet.
    pub(super) unsafe fn read_packet(&self, packet: *mut AVPacket) -> i32 {
        let _operation = self.network.as_ref().map(|n| n.io.begin());
        let result = unsafe { av_read_frame(self.input, packet) };
        // Some demuxers turn a short HTTP read into EOF. The AVIO layer
        // retains the actual transport error. Don't advance the playlist.
        if result == PLAYER_EOF
            && self.network.is_some()
            && let Some(pb) = unsafe { (*self.input).pb.as_ref() }
            && pb.error < 0
        {
            return pb.error;
        }
        result
    }

    pub(super) fn seek_stream(&self, index: i32, timestamp: i64, flags: i32) -> i32 {
        let _operation = self.network.as_ref().map(|n| n.io.begin());
        // SAFETY: the decoder or shared owner owns an open format context.
        unsafe { av_seek_frame(self.input, index, timestamp, flags) }
    }

    pub(super) fn open_source(&mut self, source: Source<'_>) -> Result<(), String> {
        self.open_input(source, None)
    }

    pub(super) fn vobsub(source: Source<'_>) -> Result<Self, String> {
        if !source.is_vobsub()
            || !super::captions::local_path(source.path).is_some_and(crate::ffmpeg::vobsub_pair)
        {
            return Err("VobSub requires matching .idx and .sub files".into());
        }
        let mut stream = Self::empty();
        stream.open_input(source, Some(c"vobsub,mpeg"))?;
        Ok(stream)
    }

    pub(super) fn text_subtitle(source: Source<'_>) -> Result<Self, String> {
        let mut stream = Self::empty();
        stream.open_input(source, Some(c"srt,ass,webvtt"))?;
        Ok(stream)
    }

    pub(super) fn auxiliary_input(source: Source<'_>) -> Result<Self, String> {
        let mut stream = Self::empty();
        // A preview or subtitle scan reads one finite resource, never a manifest or live input.
        stream.open_input(source, Some(c"matroska,webm,mov,mp4,m4a,3gp,3g2,mj2"))?;
        Ok(stream)
    }

    fn open_input(&mut self, source: Source<'_>, formats: Option<&CStr>) -> Result<(), String> {
        self.open_header(source, formats)?;
        // SAFETY: open_header returned an owned, open input.
        unsafe { check(avformat_find_stream_info(self.input, null_mut()))? };
        Ok(())
    }

    pub(super) fn font_attachments(path: &CStr) -> Result<Self, String> {
        // Matroska exposes attachments in its header. Skip codec probing and
        // never move the playback demuxer's read cursor for a sidecar.
        let mut stream = Self::empty();
        stream.open_header(Source::local(path), Some(c"matroska,webm"))?;
        Ok(stream)
    }

    fn open_header(&mut self, source: Source<'_>, formats: Option<&CStr>) -> Result<(), String> {
        let mut options = Options::default();
        if let Some(formats) = formats {
            options.set(c"format_whitelist", formats)?;
        }
        let _operation = source.io.map(|io| io.begin());
        if let Some(io) = source.io {
            let protocols = if source.path.to_bytes().starts_with(b"https://") {
                c"https,tls,tcp,httpproxy,crypto"
            } else {
                c"http,https,tls,tcp,httpproxy,crypto"
            };
            options.set(c"protocol_whitelist", protocols)?;
            options.set(c"rw_timeout", READ_TIMEOUT_US)?;
            if source
                .path
                .to_str()
                .ok()
                .and_then(|s| url::Url::parse(s).ok())
                .is_some_and(|url| {
                    url.scheme() == "https"
                        && url.domain().is_some_and(|host| {
                            host.ends_with(".bilivideo.com") || host.ends_with(".bilivideo.cn")
                        })
                })
            {
                // Never forward cookies, arbitrary extractor headers or page queries.
                options.set(c"referer", c"https://www.bilibili.com/")?;
                options.set(c"user_agent", c"PlicoPlayer/0.1")?;
            }
            // SAFETY: Format context is exclusively owned here. FFmpeg frees
            // it and nulls the pointer on failure. The callback holds no lock.
            unsafe {
                self.input = avformat_alloc_context();
                let ctx = self.input.as_mut().ok_or("Cannot allocate media context")?;
                let network = Arc::new(Network {
                    io: io.clone(),
                    open: ctx.io_open.ok_or("No FFmpeg network handler")?,
                });
                ctx.opaque = Arc::as_ptr(&network).cast_mut().cast();
                self.network = Some(network);
                ctx.io_open = Some(open_url);
                ctx.interrupt_callback = AVIOInterruptCB {
                    callback: Some(interrupted),
                    opaque: ctx.opaque,
                };
            }
        } else {
            options.set(c"protocol_whitelist", c"file")?;
        }
        // SAFETY: The path is live through open, and the stream owns the
        // resulting input even when probing fails.
        unsafe {
            check(avformat_open_input(
                &mut self.input,
                source.path.as_ptr(),
                null(),
                &mut options.0,
            ))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
