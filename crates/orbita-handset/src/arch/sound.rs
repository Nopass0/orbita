//! VirtIO Sound on the QEMU virt MMIO bus. No capture channels are
//! configured. Control commands run once during probe. During playback
//! each pump only checks completed tokens and posts non-blocking transfers.
use super::bus::{Memory, Port};
use orbita_handset::pcm::{BYTES, DEPTH, Fault, Queue, Reception, Sink};
use orbita_ui::{
    Desktop,
    shell::{Settings, sound::Audio},
};
use virtio_drivers::{
    Error,
    device::sound::{PcmFeatures, PcmFormat, PcmFormats, PcmRate, PcmRates, VirtIOSound},
    transport::Transport,
};

struct Device {
    card: VirtIOSound<Memory, Port>,
    stream: u32,
}

impl Device {
    fn connect(mut port: Port) -> Result<Self, Error> {
        // Bound host-supplied counts before the upstream driver creates
        // vectors or reads a list of structures into its one-page response.
        // The board has coherent identity DMA and no IOMMU domain.
        let jacks: u32 = port.read_config_space(0)?;
        let streams: u32 = port.read_config_space(4)?;
        let maps: u32 = port.read_config_space(8)?;
        if jacks > 32
            || maps > 32
            || !(1..=32).contains(&streams)
            || port.read_device_features() & (1 << 33) != 0
        {
            return Err(Error::Unsupported);
        }
        let mut card = VirtIOSound::<Memory, _>::new(port)?;
        if (card.streams(), card.jacks(), card.chmaps()) != (streams, jacks, maps) {
            return Err(Error::IoError);
        }
        card.enable_interrupts(false);
        for stream in card.output_streams()? {
            if !card.channel_range_supported(stream)?.contains(&2)
                || !card.formats_supported(stream)?.contains(PcmFormats::S16)
                || !card.rates_supported(stream)?.contains(PcmRates::RATE_48000)
            {
                continue;
            }
            card.pcm_set_params(
                stream,
                (BYTES * DEPTH) as u32,
                BYTES as u32,
                PcmFeatures::empty(),
                2,
                PcmFormat::S16,
                PcmRate::Rate48000,
            )?;
            card.pcm_prepare(stream)?;
            card.pcm_start(stream)?;
            log!("ARM64 VirtIO Sound PCM 48000 Hz stereo stream={stream} periods={DEPTH}");
            return Ok(Self { card, stream });
        }
        Err(Error::Unsupported)
    }
}

impl Sink for Device {
    fn reclaim(&mut self, token: u16) -> Result<Reception, Fault> {
        match self.card.pcm_xfer_ok(token) {
            Ok(()) => Ok(Reception::Done),
            Err(Error::NotReady) => Ok(Reception::Pending),
            Err(Error::WrongToken) => Ok(Reception::Other),
            Err(_) => Err(Fault::Device),
        }
    }
    fn submit(&mut self, frames: &[u8; BYTES]) -> Result<u16, Fault> {
        self.card
            .pcm_xfer_nb(self.stream, frames)
            .map_err(|_| Fault::Device)
    }
}

#[derive(Default)]
pub struct Output {
    device: Option<Device>,
    queue: Queue,
    next: u64,
    acknowledged: bool,
}

impl Output {
    pub fn attached(&self) -> bool {
        self.device.is_some()
    }

    pub fn attach(&mut self, port: Port) {
        match Device::connect(port) {
            Ok(device) => self.device = Some(device),
            Err(e) => log!("ARM64 VirtIO Sound unavailable ({e:?})"),
        }
    }

    pub fn apply(&self, desktop: &mut Desktop) {
        desktop.settings.mixer.set_virtio_sound(self.attached());
    }

    pub fn poll(&mut self, settings: &mut Settings, audio: &mut Audio, now_ms: u64) {
        settings.mixer.set_virtio_sound(self.attached());
        let Some(device) = self.device.as_mut() else {
            return;
        };
        if now_ms < self.next {
            return;
        }
        self.next = now_ms.saturating_add(4);
        let active = audio.prepare(settings);
        if !active && self.queue.pending() == 0 {
            return;
        }
        let _ = device.card.ack_interrupt();
        match self.queue.pump(now_ms, device, |samples| {
            active && audio.render(settings, samples)
        }) {
            Ok(n) if n != 0 && !self.acknowledged => {
                self.acknowledged = true;
                log!("ARM64 VirtIO Sound acknowledged");
            }
            Ok(_) => {}
            Err(e) => {
                // Dropping the MMIO transport resets the device before its
                // descriptors and driver-owned buffers are released.
                log!("ARM64 VirtIO Sound disabled ({e:?})");
                self.device = None;
                settings.mixer.set_virtio_sound(false);
                *audio = Default::default();
            }
        }
    }
}
