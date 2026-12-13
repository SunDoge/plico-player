use super::*;

pub(crate) type OutputId = Option<Arc<cpal::DeviceId>>;

pub(crate) type Devices = Vec<(Arc<cpal::DeviceId>, String)>;

pub(crate) fn output_devices() -> Result<Devices, String> {
    let host = cpal::default_host();
    let mut devices = Devices::new();
    for device in host.output_devices().map_err(|e| e.to_string())? {
        let Ok(id) = device.id() else { continue };
        if devices.iter().any(|(key, _)| **key == id) {
            continue;
        }
        // Keep physical devices even when currently the system default:
        // pinning a CoreAudio UID must survive a change of default route.
        // ALSA advertises a default alias, processing plug-ins and a discard sink.
        #[cfg(target_os = "linux")]
        if matches!(
            id.id(),
            "default"
                | "null"
                | "lavrate"
                | "samplerate"
                | "speexrate"
                | "speex"
                | "upmix"
                | "vdownmix"
        ) || id.id().starts_with("usbstream:")
        {
            continue;
        }
        let name = device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_else(|_| id.to_string());
        devices.push((Arc::new(id), name));
    }
    #[cfg(target_os = "linux")]
    remove_alsa_aliases(&mut devices);
    Ok(devices)
}

// ALSA may list raw, mixer and surround aliases for one physical port.
// Only hide an alias if this card also offers a matching plughw endpoint.
#[cfg(target_os = "linux")]
fn remove_alsa_aliases(devices: &mut Devices) {
    fn card(pcm: &str) -> Option<(&str, &str)> {
        let (kind, args) = pcm.split_once(":CARD=")?;
        Some((kind, args.split(',').next()?))
    }
    // CPAL may also report the same PCM with a numeric ALSA card index.
    let mut cards = std::collections::HashMap::new();
    let ids: std::collections::HashSet<_> = devices.iter().map(|(key, _)| key.clone()).collect();
    devices.retain(|(key, _)| {
        let Some((kind, number)) = card(key.id()) else {
            return true;
        };
        let Ok(index) = number.parse::<u32>() else {
            return true;
        };
        let name = cards.entry(index).or_insert_with(|| {
            std::fs::read_to_string(format!("/proc/asound/card{index}/id")).ok()
        });
        let Some(name) = name else { return true };
        let canonical = key.id().replacen(
            &format!("{kind}:CARD={number}"),
            &format!("{kind}:CARD={}", name.trim()),
            1,
        );
        !ids.contains(&cpal::DeviceId::new(key.host(), canonical))
    });
    let ports: Vec<_> = devices
        .iter()
        .filter_map(|(key, label)| {
            let ("plughw", id) = card(key.id())? else {
                return None;
            };
            Some((id.to_owned(), label.clone()))
        })
        .collect();
    devices.retain(|(key, label)| {
        let Some((kind, id)) = card(key.id()) else {
            return true;
        };
        let alias = matches!(kind, "hw" | "hdmi" | "dmix" | "front" | "sysdefault")
            || kind.starts_with("surround");
        !alias || !ports.iter().any(|(card, port)| card == id && port == label)
    });
}

pub(super) struct Endpoint {
    pub stream: cpal::Stream,
    pub failed: mpsc::Receiver<cpal::Error>,
    pub queue: Arc<Mutex<Queue>>,
    pub rate: u32,
}

impl Endpoint {
    pub(super) fn open(id: &OutputId, preferred: Option<u32>) -> Result<Self, String> {
        let mut startup = crate::startup::Startup::new();
        let host = cpal::default_host();
        let device = match id {
            Some(id) => host
                .device_by_id(id)
                .ok_or("Selected audio device is unavailable")?,
            None => host
                .default_output_device()
                .ok_or("No audio output device")?,
        };
        startup.mark("audio_device");
        let mut config = device.default_output_config().map_err(|e| e.to_string())?;
        if let Some(rate) = preferred.filter(|r| *r != config.sample_rate())
            && let Ok(ranges) = device.supported_output_configs()
            && let Some(compatible) = ranges
                .filter(|range| {
                    range.channels() == config.channels()
                        && range.sample_format() == config.sample_format()
                })
                .find_map(|range| range.try_with_sample_rate(rate))
        {
            config = compatible;
        }
        startup.mark("audio_config");
        let rate = config.sample_rate();
        let queue = Arc::new(Mutex::new(Queue::new(rate)));
        let (stream, failed) = Self::start_output(&device, config, &queue)?;
        startup.mark("audio_stream");
        Ok(Self {
            stream,
            failed,
            queue,
            rate,
        })
    }

    fn start_output(
        device: &cpal::Device,
        config: cpal::SupportedStreamConfig,
        queue: &Arc<Mutex<Queue>>,
    ) -> Result<(cpal::Stream, mpsc::Receiver<cpal::Error>), String> {
        if config.sample_rate() != queue.lock().unwrap().rate {
            return Err("Output device sample rate changed".into());
        }
        let (tx, failed) = mpsc::sync_channel(1);
        let open = match config.sample_format() {
            SampleFormat::F32 => stream::<f32>,
            SampleFormat::I16 => stream::<i16>,
            SampleFormat::I32 => stream::<i32>,
            SampleFormat::U16 => stream::<u16>,
            SampleFormat::F64 => stream::<f64>,
            SampleFormat::I24 => stream::<cpal::I24>,
            format => return Err(format!("Unsupported audio format {format}")),
        };
        let output = open(device, config.into(), queue.clone(), tx)?;
        output.play().map_err(|e| e.to_string())?;
        Ok((output, failed))
    }
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    queue: Arc<Mutex<Queue>>,
    failed: mpsc::SyncSender<cpal::Error>,
) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], info| {
                data.fill(T::EQUILIBRIUM);
                // Never wait on decoding, IO or the producer on the audio thread.
                if let Ok(mut queue) = queue.try_lock() {
                    let stamp = info.timestamp();
                    let latency = stamp.playback.duration_since(stamp.callback);
                    queue.output(data, channels, Instant::now() + latency);
                }
            },
            move |error| {
                if !matches!(
                    error.kind(),
                    cpal::ErrorKind::DeviceChanged
                        | cpal::ErrorKind::Xrun
                        | cpal::ErrorKind::RealtimeDenied
                ) {
                    let _ = failed.try_send(error);
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

impl Audio {
    pub(crate) fn disconnected(&self) -> bool {
        self.output.is_none()
    }

    pub(crate) fn switch_output(
        &mut self,
        id: OutputId,
        settings: Equalizer,
        position: Duration,
        delay: i32,
        prepare_seek: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let rate = self.queue.lock().unwrap().rate;
        let next = Endpoint::open(&id, Some(rate))?;
        if next.rate != rate {
            prepare_seek()?;
            self.change_rate(next.queue.clone(), settings, position, delay)?;
        }
        self.commit_output(next, id);
        Ok(())
    }

    pub(super) fn change_rate(
        &mut self,
        queue: Arc<Mutex<Queue>>,
        settings: Equalizer,
        position: Duration,
        delay: i32,
    ) -> Result<(), String> {
        let old_queue = std::mem::replace(&mut self.queue, queue);
        if let Err(error) = self.retime(position, self.speed, delay, None) {
            self.queue = old_queue;
            return Err(error);
        }
        let mut old = old_queue.lock().unwrap();
        old.playing = false;
        self.set_gain(old.gain);
        self.queue.lock().unwrap().mixer = std::mem::take(&mut old.mixer);
        self.equalizer = equalizer::Processor::new(self.queue.lock().unwrap().rate);
        self.equalizer.set(settings);
        self.equalizer.reset();
        Ok(())
    }

    fn commit_output(&mut self, next: Endpoint, id: OutputId) {
        if !Arc::ptr_eq(&self.queue, &next.queue) {
            // Each callback owns a different queue. Transfer the unread PCM
            // and clock as one unit, leaving the old callback silent.
            let mut old = self.queue.lock().unwrap();
            let mut new = next.queue.lock().unwrap();
            std::mem::swap(&mut *old, &mut *new);
            // Presentation timestamps refer to the old device's output buffer.
            new.anchors.clear();
        }
        self.queue = next.queue;
        self.output = Some(next.stream);
        self.failed = next.failed;
        self.device = id;
        self.pending_failure = None;
        self.last_restart = None;
    }

    pub(super) fn recover(&mut self, error: cpal::Error) -> Result<(), String> {
        drop(self.output.take());
        if self
            .last_restart
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return Err(format!("Audio device stopped: {error}"));
        }
        // Never silently redirect an explicit headphone choice to speakers.
        let rate = self.queue.lock().unwrap().rate;
        let next = Endpoint::open(&self.device, Some(rate))?;
        if next.rate != rate {
            return Err("Output sample rate changed. Select an audio output again.".into());
        }
        self.commit_output(next, self.device.clone());
        self.last_restart = Some(Instant::now());
        Ok(())
    }
}
