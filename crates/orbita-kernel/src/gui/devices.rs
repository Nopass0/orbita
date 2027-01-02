//! Device I/O is owned by one event loop and never performed by a widget.
//! No AT traffic is sent to a UART, a console, or a port with an unknown name.
mod camera;
#[cfg(feature = "test-kit")]
pub(super) mod bluetooth;
use orbita_hw::virtio_serial::{Port, Serial, Service};
use orbita_mobile::{Action, Battery, Devices, Modem};

pub(super) struct PlatformDevices {
    serial: Option<Serial>,
    camera: camera::State,
    #[cfg(feature = "test-kit")]
    bluetooth: bluetooth::Lab,
    sharing: Option<Port>,
    link: orbita_mobile::nearby::Link,
    boot: Option<Battery>,
    sensors: (Option<Port>, orbita_mobile::sensors::Hub),
    haptics: (Option<Port>, orbita_mobile::haptics::Hub),
    attached: Option<(Port, Modem)>,
    previous: Devices,
}

impl PlatformDevices {
    pub(super) fn new(serial: Option<Serial>, boot: Option<Battery>) -> Self {
        Self {
            serial,
            camera: camera::State::default(),
            #[cfg(feature = "test-kit")]
            bluetooth: bluetooth::Lab::default(),
            sharing: None,
            link: Default::default(),
            boot,
            sensors: Default::default(),
            haptics: Default::default(),
            attached: None,
            previous: Devices::default(),
        }
    }

    #[cfg(feature = "test-kit")]
    pub(super) fn lab_mouse(&self) -> bluetooth::Pointer {
        self.bluetooth.pointer.clone()
    }

    #[cfg(feature = "test-kit")]
    pub(super) fn bluetooth(&self) -> orbita_ui::system::bluetooth::Summary {
        use orbita_hw::bluetooth::{lab::Status, usb::State};
        use orbita_ui::system::bluetooth::{Controller, Mouse, Summary};
        Summary {
            usb: crate::usb::bluetooth().map(|(count, state)| match state {
                _ if count > 1 => Controller::Multiple(count),
                State::Idle => Controller::Available,
                State::Queued | State::Reading => Controller::Reading,
                State::Complete { le, .. } => Controller::Complete { le },
                State::Failed(_) => Controller::Failed,
            }),
            virtual_mouse: self.bluetooth.last.map(|status| match status {
                Status::Starting => Mouse::Starting,
                Status::Scanning => Mouse::Scanning,
                Status::Connecting => Mouse::Connecting,
                Status::Discovering => Mouse::Discovering,
                Status::Ready => Mouse::Ready,
                Status::Closed => Mouse::Closed,
            }),
        }
    }

    pub(super) fn nearby(&mut self) -> Option<&mut orbita_mobile::nearby::Link> {
        self.serial.as_ref()?;
        Some(&mut self.link)
    }

    /// Keep the named file stream moving even when the UI presents only
    /// idle clock frames. Never consume pending modem or camera payload.
    pub(super) fn service_link(&mut self, ms: u64) {
        let Some(bus) = &mut self.serial else { return; };
        bus.poll();
        #[cfg(feature = "test-kit")]
        self.bluetooth.poll(bus, ms);
        let (attached, hub) = &mut self.haptics;
        let motor = bus.port(Service::Haptics);
        if *attached != motor {
            hub.detach();
            *attached = motor;
        }
        if let Some(port) = motor {
            bus.read(port, |part| hub.input(ms, part));
            hub.poll(ms, |frame| bus.try_send(port, frame));
        }
        let sharing = bus.port(Service::Nearby);
        if self.sharing != sharing {
            self.sharing = sharing;
            self.link.transport_changed(sharing.is_some());
            orbita_std::println!("Orbita OS: nearby attached={}", sharing.is_some());
        }
        if let Some(port) = sharing {
            bus.read(port, |bytes| self.link.input(bytes));
            self.link.poll(ms, |bytes| bus.try_send(port, bytes));
        }
    }

    pub(super) fn poll(&mut self, ms: u64) -> Devices {
        self.service_link(ms);
        let mut data = Devices::default();
        if let Some(bus) = &mut self.serial {
            self.camera.poll(bus, ms);
            let current = bus
                .port(Service::SimulatedModem)
                .or_else(|| bus.port(Service::Modem));
            if self.attached.as_ref().map(|v| v.0) != current {
                self.attached =
                    current.map(|port| (port, Modem::new(port.service() == Service::SimulatedModem)));
                orbita_std::println!("Orbita OS: device port {:?}", current.map(Port::service));
            }
            if let Some((port, modem)) = &mut self.attached {
                bus.read(*port, |data| modem.input(ms, data));
                modem.poll(ms, |data| bus.try_send(*port, data));
                data = modem.devices();
            }
            let (attached, hub) = &mut self.sensors;
            let sensor_port = bus.port(Service::Sensors);
            if sensor_port != *attached {
                hub.detach();
                *attached = sensor_port;
                orbita_std::println!("Orbita OS: sensor port connected={}", attached.is_some());
            }
            if let Some(port) = sensor_port {
                bus.read(port, |part| hub.input(ms, part));
                data.sensors = hub.poll(ms, |frame| bus.try_send(port, frame));
                data.sensor_stamp = hub.stamp();
            }
        }
        data.battery = data.battery.or(self.boot);
        data.vibrator = self.haptics.1.device(ms);
        if self.previous != data {
            if self.previous.vibrator != data.vibrator {
                orbita_std::println!("Orbita OS: vibrator available={}", data.vibrator.is_some());
            }
            if self.previous.sensors.is_some() != data.sensors.is_some() {
                // Never emit locations or motion traces on the kernel console.
                orbita_std::println!("Orbita OS: sensor samples available={}", data.sensors.is_some());
            }
            #[cfg(feature = "test-android-bootstrap")]
            if let Some(old) = self.previous.sensor_stamp
                && data.sensor_stamp.is_none_or(|new| old.session != new.session)
            {
                orbita_std::println!(
                    "Orbita OS: sensor discontinuity session={} last_ms={} now_ms={}",
                    old.session, old.ms, ms
                );
            }
            if self.previous.battery != data.battery {
                orbita_std::println!("Orbita OS: battery {:?}", data.battery);
            }
            if self.previous.radio != data.radio {
                if let Some(r) = data.radio {
                    orbita_std::println!(
                        "Orbita OS: radio sim={:?} mode={} service={:?} airplane={} call={:?}",
                        r.sim,
                        r.access.label(),
                        r.registration,
                        r.airplane,
                        r.call.map(|c| c.phase)
                    );
                } else {
                    orbita_std::println!("Orbita OS: radio removed");
                }
            }
            self.previous = data;
        }
        data
    }

    pub(super) fn vibrate(
        &mut self,
        ms: u64,
        device: orbita_mobile::haptics::Device,
        action: orbita_mobile::haptics::Action,
    ) -> bool {
        let (Some(bus), (Some(port), hub)) = (&mut self.serial, &mut self.haptics) else {
            return false;
        };
        hub.submit(ms, device, action, |bytes| bus.try_send(*port, bytes))
    }

    pub(super) fn submit(&mut self, ms: u64, action: Action) -> bool {
        self.attached.as_mut().is_some_and(|(_, m)| m.submit(ms, action))
    }
}

/// Keep packet processing independent of painting. GUI time on x86 starts
/// at the first frame, while the outer loop reads an absolute TSC clock.
#[derive(Default)]
pub(super) struct LinkClock {
    origin: f64,
    next_io: f64,
    next_progress: f64,
    revision: u64,
    pub(super) dirty: bool,
}

impl LinkClock {
    pub(super) fn service(&mut self, desktop: &mut orbita_ui::Desktop, now: f64) {
        if now < self.next_io { return; }
        self.next_io = now + 0.002;
        desktop.sys.service_io(((now - self.origin) * 1000.) as u64);
        if now >= self.next_progress {
            self.next_progress = now + 0.060;
            self.dirty |= desktop.sys.nearby().is_some_and(|link| link.revision() != self.revision);
        }
    }

    pub(super) fn presented(&mut self, desktop: &mut orbita_ui::Desktop, frame_time: f64) {
        self.origin = frame_time - desktop.stats.uptime;
        self.revision = desktop.sys.nearby().map_or(0, |link| link.revision());
        self.dirty = false;
    }
}
