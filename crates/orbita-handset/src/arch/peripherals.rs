//! The MMIO queues carry separate modem, sensor, camera and nearby sessions.
//! Only the named emulated modem accepts actions. The camera remains idle
//! until a foreground view requests a frame.
use super::{
    bus::Port,
    channels::{Bus, Session},
};
use orbita_mobile::{
    Action, Devices, Modem,
    camera::{Capture, Receiver, TIMEOUT_MS},
    ports::Service,
    sensors::Hub,
};

pub struct Peripherals {
    bus: Bus,
    modem: Option<Session>,
    sensors: Option<Session>,
    haptics: (Option<Session>, orbita_mobile::haptics::Hub),
    camera: Option<Session>,
    sharing: Option<Session>,
    pub(super) nearby: orbita_mobile::nearby::Link,
    state: Modem,
    hub: Hub,
    receiver: Receiver,
    now: u64,
    capture: Option<u64>,
    reported: bool,
    previous: Devices,
}

impl Peripherals {
    pub fn new(port: Port) -> Option<Self> {
        let bus = match Bus::bind(port) {
            Ok(bus) => bus,
            Err(e) => {
                log!("ARM64 serial unavailable ({e:?})");
                return None;
            }
        };
        log!("ARM64 serial multiport");
        Some(Self {
            bus,
            modem: None,
            sensors: None,
            haptics: Default::default(),
            camera: None,
            sharing: None,
            nearby: Default::default(),
            state: Modem::new(true),
            hub: Hub::default(),
            receiver: Receiver::default(),
            now: 0,
            capture: None,
            reported: false,
            previous: Devices::default(),
        })
    }

    fn update(&mut self) {
        self.bus.poll();
        let sharing = self.bus.session(Service::Nearby);
        if self.sharing != sharing {
            self.sharing = sharing;
            self.nearby.transport_changed(sharing.is_some());
            log!("ARM64 nearby attached={}", sharing.is_some());
        }
        let modem = self.bus.session(Service::SimulatedModem);
        if self.modem != modem {
            self.modem = modem;
            self.state = Modem::new(true);
            self.reported = false;
            log!("ARM64 modem connected={}", modem.is_some());
        }
        let sensors = self.bus.session(Service::Sensors);
        if self.sensors != sensors {
            self.sensors = sensors;
            self.hub.detach();
            log!("ARM64 sensors connected={}", sensors.is_some());
        }
        let camera = self.bus.session(Service::Camera);
        let motor = self.bus.session(Service::Haptics);
        if self.haptics.0 != motor {
            self.haptics.1.detach();
            self.haptics.0 = motor;
        }
        if self.camera != camera {
            self.camera = camera;
            self.receiver.reset();
            self.capture = None;
            log!("ARM64 camera connected={}", camera.is_some());
        }
    }

    pub fn poll(&mut self, ms: u64, deliver: bool) -> Devices {
        self.now = ms;
        self.update();
        if let Some(port) = self.sharing {
            self.bus.read(port, |bytes| self.nearby.input(bytes));
            self.nearby.poll(ms, |bytes| self.bus.write(port, bytes));
        }
        let mut response = false;
        if let Some(modem) = self.modem {
            self.bus.read(modem, |bytes| {
                response |= !bytes.is_empty();
                self.state.input(ms, bytes);
            });
            self.state.poll(ms, |bytes| self.bus.write(modem, bytes));
        }
        let mut data = self.state.devices();
        if let (Some(port), hub) = &mut self.haptics {
            self.bus.read(*port, |part| hub.input(ms, part));
            hub.poll(ms, |frame| self.bus.write(*port, frame));
            data.vibrator = hub.device(ms);
        }
        if data.vibrator != self.previous.vibrator {
            log!("ARM64 vibrator available={}", data.vibrator.is_some());
        }
        if let Some(sensors) = self.sensors {
            self.bus.read(sensors, |bytes| self.hub.input(ms, bytes));
            let send = |bytes: &[u8]| self.bus.write(sensors, bytes);
            data.sensors = if deliver {
                self.hub.poll(ms, send)
            } else {
                self.hub.service(ms, send)
            };
            data.sensor_stamp = self.hub.stamp();
        }
        if data.sensors.is_some() != self.previous.sensors.is_some() {
            log!("ARM64 sensor samples available={}", data.sensors.is_some());
        }
        #[cfg(feature = "test-android-bootstrap")]
        if let Some(old) = self.previous.sensor_stamp
            && data.sensor_stamp.is_none_or(|new| old.session != new.session)
        {
            log!("ARM64 sensor discontinuity session={} last_ms={} now_ms={}", old.session, old.ms, ms);
        }
        if self
            .capture
            .is_some_and(|t| ms.saturating_sub(t) > TIMEOUT_MS)
        {
            self.receiver.reset();
            self.capture = None;
        }
        if let Some(camera) = self.camera {
            self.bus.read(camera, |bytes| self.receiver.input(bytes));
        }
        if !self.reported && (data.battery.is_some() || data.radio.is_some() || response) {
            self.reported = true;
            log!("ARM64 modem response");
        }
        if data.battery != self.previous.battery {
            log!("ARM64 battery {:?}", data.battery);
        }
        if data.radio != self.previous.radio {
            // Only service and call states go to the diagnostic UART.
            // Never print a subscriber number or the contents of an AT line.
            if let Some(r) = data.radio {
                log!(
                    "ARM64 radio sim={:?} mode={} service={:?} airplane={} call={:?}",
                    r.sim,
                    r.access.label(),
                    r.registration,
                    r.airplane,
                    r.call.map(|c| c.phase)
                );
            } else {
                log!("ARM64 radio removed");
            }
        }
        self.previous = data;
        data
    }

    pub fn camera_frame(&mut self, owner: u64) -> Capture {
        let Some(port) = self.camera else {
            return Capture::Offline;
        };
        self.capture = Some(self.now);
        self.receiver
            .poll(owner, self.now, |bytes| self.bus.write(port, bytes))
    }

    /// Transfer a foreground one-shot or stop to the current actuator.
    pub fn vibrate(
        &mut self,
        ms: u64,
        device: orbita_mobile::haptics::Device,
        action: orbita_mobile::haptics::Action,
    ) -> bool {
        let (Some(port), hub) = &mut self.haptics else { return false };
        hub.submit(ms, device, action, |bytes| self.bus.write(*port, bytes))
    }

    pub fn act(&mut self, ms: u64, action: Action) -> bool {
        let Some(modem) = self.modem else {
            return false;
        };
        if !self.state.submit(ms, action) {
            return false;
        }
        // Issue a user request before spending time rasterizing the scene.
        // A busy port retains its transaction and retries on a later poll.
        self.state.poll(ms, |bytes| self.bus.write(modem, bytes));
        true
    }
}
