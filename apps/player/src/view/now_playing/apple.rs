//! The player window owns all MediaPlayer registrations. System blocks may
//! execute off-thread and only capture a bounded sender and the host wake.
use super::*;
use block2::RcBlock;
use objc2::{AnyThread, MainThreadMarker, rc::Retained, runtime::AnyObject};
use objc2_app_kit::NSImage;
use objc2_foundation::{NSData, NSDictionary, NSNumber, NSString};
use objc2_media_player::*;
use plico_desktop::WakeCallback;
use std::{path::Path, ptr::NonNull, sync::mpsc, time::Instant};

#[derive(Default)]
pub(in crate::view) struct Session(Option<Remote>);

struct Remote {
    center: Retained<MPNowPlayingInfoCenter>,
    cover: Option<Retained<MPMediaItemArtwork>>,
    handlers: Vec<(Retained<MPRemoteCommand>, Retained<AnyObject>)>,
    inbox: mpsc::Receiver<Command>,
    last: Option<(Transport, Duration, Instant)>,
}

impl Session {
    pub(in crate::view) fn new_track(&mut self) {
        // Discard queued seeks and the old reply channel with the track.
        self.0 = None;
    }

    pub(super) fn next(&self) -> Option<Command> {
        self.0.as_ref()?.inbox.try_recv().ok()
    }

    pub(super) fn publish(
        &mut self,
        path: &Path,
        state: &Snapshot,
        transport: Transport,
        wake: &WakeCallback,
    ) {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let remote = self
            .0
            .get_or_insert_with(|| Remote::new(main, wake, state.tracks.artwork.as_deref()));
        if let Some((last, position, since)) = remote.last
            && last == transport
        {
            // Control Center runs its own clock. Only correct visible drift.
            let elapsed = if last.playing {
                since.elapsed().as_secs_f64() * last.speed
            } else {
                0.
            };
            if (state.position.as_secs_f64() - position.as_secs_f64() - elapsed).abs() < 0.5 {
                return;
            }
        }
        remote.update(path, state, transport);
        remote.last = Some((transport, state.position, Instant::now()));
    }
}

impl Remote {
    fn new(_: MainThreadMarker, wake: &WakeCallback, png: Option<&[u8]>) -> Self {
        let (tx, inbox) = mpsc::sync_channel(32);
        let mut handlers = Vec::new();
        // SAFETY: MediaPlayer owns both singletons. Each event is valid
        // throughout its block invocation. Match the subclass before reading
        // positionTime. addTarget copies the block and returns a removal token.
        unsafe {
            let commands = MPRemoteCommandCenter::sharedCommandCenter();
            for (command, action) in [
                (commands.playCommand(), Some(Command::Playing(true))),
                (commands.pauseCommand(), Some(Command::Playing(false))),
                (commands.togglePlayPauseCommand(), Some(Command::Toggle)),
                (commands.stopCommand(), Some(Command::Stop)),
                (commands.previousTrackCommand(), Some(Command::Skip(false))),
                (commands.nextTrackCommand(), Some(Command::Skip(true))),
                (commands.changePlaybackPositionCommand().into_super(), None),
            ] {
                let sender = tx.clone();
                let wake = wake.clone();
                let block = RcBlock::new(move |event: NonNull<MPRemoteCommandEvent>| {
                    let action = match action {
                        Some(action) => action,
                        None => {
                            let Some(event) = event
                                .as_ref()
                                .downcast_ref::<MPChangePlaybackPositionCommandEvent>()
                            else {
                                return MPRemoteCommandHandlerStatus::CommandFailed;
                            };
                            Command::Seek(event.positionTime())
                        }
                    };
                    if sender.try_send(action).is_err() {
                        return MPRemoteCommandHandlerStatus::CommandFailed;
                    }
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| wake()));
                    MPRemoteCommandHandlerStatus::Success
                });
                let token = command.addTargetWithHandler(&block);
                handlers.push((command, token));
            }
            Self {
                center: MPNowPlayingInfoCenter::defaultCenter(),
                cover: png.and_then(artwork),
                handlers,
                inbox,
                last: None,
            }
        }
    }

    fn update(&self, path: &Path, state: &Snapshot, transport: Transport) {
        let info = metadata(path, state, transport, self.cover.as_ref());
        // SAFETY: this session is owned by the main player on the UI thread.
        unsafe {
            self.center.setNowPlayingInfo(Some(&info));
            self.center.setPlaybackState(if transport.stopped {
                MPNowPlayingPlaybackState::Stopped
            } else if transport.playing {
                MPNowPlayingPlaybackState::Playing
            } else {
                MPNowPlayingPlaybackState::Paused
            });
            let commands = MPRemoteCommandCenter::sharedCommandCenter();
            commands.playCommand().setEnabled(!transport.playing);
            commands.pauseCommand().setEnabled(transport.playing);
            commands.stopCommand().setEnabled(!transport.stopped);
            commands.togglePlayPauseCommand().setEnabled(true);
            commands
                .previousTrackCommand()
                .setEnabled(transport.previous);
            commands.nextTrackCommand().setEnabled(transport.next);
            commands
                .changePlaybackPositionCommand()
                .setEnabled(transport.seekable);
        }
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        // SAFETY: remove only our tokens. A racing callback can at most
        // enqueue a command on this outgoing session's isolated channel.
        unsafe {
            for (command, token) in &self.handlers {
                command.removeTarget(Some(token));
            }
            self.center.setNowPlayingInfo(None);
            self.center
                .setPlaybackState(MPNowPlayingPlaybackState::Stopped);
        }
    }
}

fn artwork(png: &[u8]) -> Option<Retained<MPMediaItemArtwork>> {
    let data = NSData::with_bytes(png);
    let size = NSImage::initWithData(NSImage::alloc(), &data)?.size();
    // Requests may arrive on different threads. Keep immutable bytes in
    // the copied block and give each request its own autoreleased image.
    let handler = RcBlock::new(move |_| {
        let image = NSImage::initWithData(NSImage::alloc(), &data)
            .unwrap_or_else(|| NSImage::initWithSize(NSImage::alloc(), size));
        NonNull::new(Retained::autorelease_ptr(image)).unwrap()
    });
    // SAFETY: the block always returns a live +0 NSImage. MediaPlayer
    // copies the block and can still request artwork after a track switch.
    unsafe {
        Some(MPMediaItemArtwork::initWithBoundsSize_requestHandler(
            MPMediaItemArtwork::alloc(),
            size,
            &handler,
        ))
    }
}

fn metadata(
    path: &Path,
    state: &Snapshot,
    transport: Transport,
    cover: Option<&Retained<MPMediaItemArtwork>>,
) -> Retained<NSDictionary<NSString, AnyObject>> {
    let title = crate::media::system_title(path, state.tracks.title.as_deref());
    let mut keys = Vec::new();
    let mut values: Vec<Retained<AnyObject>> = Vec::new();
    let mut put = |key, value| {
        keys.push(key);
        values.push(value);
    };
    // SAFETY: these framework constants are available on the minimum
    // supported macOS. Keys and their values follow the MediaPlayer schema.
    unsafe {
        if let Some(image) = cover {
            put(MPMediaItemPropertyArtwork, image.clone().into());
        }
        for (key, text) in [
            (MPMediaItemPropertyTitle, Some(title.as_str())),
            (MPMediaItemPropertyArtist, state.tracks.artist.as_deref()),
            (MPMediaItemPropertyAlbumTitle, state.tracks.album.as_deref()),
        ] {
            if let Some(text) = text {
                put(key, NSString::from_str(text).into());
            }
        }
        let media = if state.tracks.has_video {
            MPNowPlayingInfoMediaType::Video
        } else {
            MPNowPlayingInfoMediaType::Audio
        };
        put(
            MPNowPlayingInfoPropertyMediaType,
            NSNumber::numberWithUnsignedInteger(media.0).into(),
        );
        if let Some(duration) = transport.duration {
            put(
                MPMediaItemPropertyPlaybackDuration,
                NSNumber::numberWithDouble(duration.as_secs_f64()).into(),
            );
        }
        put(
            MPNowPlayingInfoPropertyElapsedPlaybackTime,
            NSNumber::numberWithDouble(state.position.as_secs_f64()).into(),
        );
        let rate = if transport.playing {
            transport.speed
        } else {
            0.
        };
        put(
            MPNowPlayingInfoPropertyPlaybackRate,
            NSNumber::numberWithDouble(rate).into(),
        );
        put(
            MPNowPlayingInfoPropertyDefaultPlaybackRate,
            NSNumber::numberWithDouble(1.).into(),
        );
        NSDictionary::from_retained_objects(&keys, &values)
    }
}

#[test]
fn system_dictionary_reports_time_and_rate_without_signed_links() {
    let mut state = Snapshot {
        state: State::Playing,
        position: Duration::from_millis(1250),
        duration: Some(Duration::from_secs(60)),
        ..Default::default()
    };
    let path = Path::new("https://example.test/movie.mp4?token=private");
    let transport = Transport::new(&state, &playlist::Playlist::default(), Speed::DOUBLE).unwrap();
    let playing = metadata(path, &state, transport, None);
    state.state = State::Paused;
    let paused = metadata(
        path,
        &state,
        Transport::new(&state, &playlist::Playlist::default(), Speed::DOUBLE).unwrap(),
        None,
    );
    let number = |dict: &NSDictionary<NSString, AnyObject>, key: &NSString| {
        dict.objectForKey(key)
            .unwrap()
            .downcast_ref::<NSNumber>()
            .unwrap()
            .doubleValue()
    };
    // SAFETY: keys are exported constants of the linked MediaPlayer framework.
    unsafe {
        let title = playing.objectForKey(MPMediaItemPropertyTitle).unwrap();
        assert_eq!(
            title.downcast_ref::<NSString>().unwrap().to_string(),
            "movie.mp4"
        );
        assert_eq!(
            number(&playing, MPNowPlayingInfoPropertyElapsedPlaybackTime),
            1.25
        );
        assert_eq!(number(&playing, MPMediaItemPropertyPlaybackDuration), 60.);
        assert_eq!(number(&playing, MPNowPlayingInfoPropertyPlaybackRate), 2.);
        assert_eq!(number(&paused, MPNowPlayingInfoPropertyPlaybackRate), 0.);
    }
}

#[test]
fn artwork_survives_release_of_the_source_bytes() {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 3, 2);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[255; 24]).unwrap();
    writer.finish().unwrap();
    let cover = artwork(&bytes).unwrap();
    drop(bytes);
    // SAFETY: request the original bounds through the framework-owned block.
    unsafe {
        let size = cover.bounds().size;
        assert_eq!((size.width, size.height), (3., 2.));
        assert_eq!(cover.imageWithSize(size).unwrap().size(), size);
    }
}
