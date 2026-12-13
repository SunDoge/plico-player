//! A single FFmpeg demuxer serves network video and audio on the playback
//! thread. Each decoder has a cursor in a bounded window of compressed
//! packets. Nearby seeks replay from a keyframe without another HTTP range.
use super::*;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

const HISTORY_BYTES: usize = 8 * 1024 * 1024;
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_PACKETS: usize = 4096;

struct Packet(*mut AVPacket);

impl Packet {
    fn get(&self) -> &AVPacket {
        // SAFETY: a slot is created only after allocation succeeds.
        unsafe { &*self.0 }
    }
}

impl Drop for Packet {
    fn drop(&mut self) {
        // SAFETY: the slot owns its header and an FFmpeg buffer reference.
        unsafe { av_packet_free(&mut self.0) }
    }
}

struct Cursor {
    stream: i32,
    next: usize,
}

#[derive(Default)]
struct Window {
    packets: VecDeque<Packet>,
    bytes: usize,
    cursors: Vec<Cursor>,
}

impl Window {
    // Discard history first. Interleaving or a positive audio delay can
    // require more space for unread data, but never overrun the hard cap.
    fn append(&mut self, packet: *mut AVPacket) -> Result<(), String> {
        // SAFETY: the demuxer has just returned this packet.
        let size = unsafe { (*packet).size } as usize;
        let mut slot = None;
        while self.packets.len() >= MAX_PACKETS || size > HISTORY_BYTES.saturating_sub(self.bytes) {
            let Some(first) = self.packets.front() else {
                break;
            };
            if self
                .cursors
                .iter()
                .any(|c| c.next == 0 && c.stream == first.get().stream_index)
            {
                break;
            }
            self.bytes -= first.get().size as usize;
            slot = self.packets.pop_front();
            for cursor in &mut self.cursors {
                cursor.next = cursor.next.saturating_sub(1);
            }
        }
        if self.packets.len() >= MAX_PACKETS || size > MAX_BYTES - self.bytes {
            return Err("Audio and video packets are too far apart to stream".into());
        }
        // SAFETY: reuse the evicted header, moving the compressed buffer
        // out of the scratch packet. Other codec references remain valid.
        unsafe {
            let slot = if let Some(slot) = slot {
                av_packet_unref(slot.0);
                slot
            } else {
                let ptr = av_packet_alloc();
                if ptr.is_null() {
                    return Err("Could not buffer media packet".into());
                }
                Packet(ptr)
            };
            av_packet_move_ref(slot.0, packet);
            self.packets.push_back(slot);
        }
        self.bytes += size;
        Ok(())
    }

    fn rewind(&mut self, video: i32, target: i64) -> bool {
        // A future position beyond our window should use a real seek, not
        // decode the entire file up to that position.
        let mut covered = false;
        for (i, slot) in self.packets.iter().enumerate().rev() {
            let packet = slot.get();
            if packet.stream_index != video || packet.pts == i64::MIN {
                continue;
            }
            covered |= packet.pts.saturating_add(packet.duration) >= target;
            if covered && packet.pts <= target && packet.flags & AV_PKT_FLAG_KEY as i32 != 0 {
                for cursor in &mut self.cursors {
                    // Keep audio pre-roll for codecs with priming. Audio::tick
                    // trims samples before the selected presentation time.
                    cursor.next = if cursor.stream == video {
                        i
                    } else {
                        i.saturating_sub(32)
                    };
                }
                return true;
            }
        }
        false
    }
}

#[derive(Clone)]
pub(crate) struct SharedInput(Rc<Demux>);

struct Demux {
    // The original input owns the format context and interrupt callback.
    owner: Input,
    audio: Vec<i32>,
    window: RefCell<Window>,
}

impl SharedInput {
    pub(crate) fn new(input: Input, tracks: &Tracks) -> Self {
        Self(Rc::new(Demux {
            owner: input,
            audio: tracks.audio.iter().map(|track| track.index).collect(),
            window: RefCell::default(),
        }))
    }

    fn decoder(&self) -> Input {
        let mut decoder = Decoder::empty();
        decoder.shared = Some(self.clone());
        decoder.input = self.0.owner.0.input;
        Input(decoder)
    }

    pub(crate) fn video(&self) -> Result<Decoder, String> {
        self.decoder().video_track(-1)
    }

    pub(crate) fn audio(&self, index: i32) -> Result<Decoder, String> {
        self.decoder().audio_track(index)
    }

    pub(super) fn subscribe(&self, stream: i32) -> Result<(), String> {
        let mut window = self.0.window.borrow_mut();
        if window.cursors.iter().any(|c| c.stream == stream) {
            return Err("Stream already selected".into());
        }
        let next = window.packets.len();
        window.cursors.push(Cursor { stream, next });
        Ok(())
    }

    pub(super) fn remove(&self, stream: i32) {
        self.0
            .window
            .borrow_mut()
            .cursors
            .retain(|c| c.stream != stream);
    }

    pub(super) fn seek(&self, video: i32, target: i64) -> Result<(), String> {
        let mut window = self.0.window.borrow_mut();
        if !window.rewind(video, target) {
            // SAFETY: this decoder owns the only seek cursor. Discard all
            // old packets only after the format has accepted the new seek.
            check(
                self.0
                    .owner
                    .0
                    .seek_stream(video, target, AVSEEK_FLAG_BACKWARD as i32),
            )?;
            window.packets.clear();
            window.bytes = 0;
            for cursor in &mut window.cursors {
                cursor.next = 0;
            }
        }
        Ok(())
    }

    pub(super) fn read(&self, index: i32, packet: *mut AVPacket) -> Result<i32, String> {
        let mut window = self.0.window.borrow_mut();
        let id = window
            .cursors
            .iter()
            .position(|c| c.stream == index)
            .ok_or("Missing stream cursor")?;
        loop {
            while let Some(slot) = window.packets.get(window.cursors[id].next) {
                let src = slot.0;
                window.cursors[id].next += 1;
                if unsafe { (*src).stream_index } == index {
                    // SAFETY: the scratch packet is empty. The decoder can
                    // release its reference without invalidating the cache.
                    return Ok(unsafe { av_packet_ref(packet, src) });
                }
            }
            // SAFETY: both consumers run on this thread. The owner outlives
            // both, and each iteration consumes or unrefs the scratch packet.
            let result = unsafe { self.0.owner.0.read_packet(packet) };
            if result < 0 {
                return Ok(result);
            }
            let stream = unsafe { (*packet).stream_index };
            // Keep alternate audio for switches, but never unrelated video,
            // attachments or subtitles with an independent read cursor.
            let retained =
                window.cursors.iter().any(|c| c.stream == stream) || self.0.audio.contains(&stream);
            let result = if retained {
                window.append(packet)
            } else {
                Ok(())
            };
            unsafe { av_packet_unref(packet) };
            result?;
        }
    }
}

#[cfg(test)]
mod tests;
