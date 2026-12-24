//! Device I/O is owned by one event loop and never performed by a widget.
//! No AT traffic is sent to a UART, a console, or a port with an unknown name.
mod camera;
use orbita_hw::virtio_serial::{Port, Serial, Service};
use orbita_mobile::{Action, Battery, Devices, Modem};

pub(super) struct PlatformDevices {
    serial: Option<Serial>,
    camera: camera::State,
    boot: Option<Battery>,
    sensors: (Option<Port>, orbita_mobile::sensors::Hub),
    attached: Option<(Port, Modem)>,
    previous: Devices,
}

impl PlatformDevices {
    pub(super) fn new(serial: Option<Serial>, boot: Option<Battery>) -> Self {
        Self {
            serial,
            camera: camera::State::default(),
            boot,
            sensors: Default::default(),
            attached: None,
            previous: Devices::default(),
        }
    }

    pub(super) fn poll(&mut self, ms: u64) -> Devices {
        let mut data = Devices::default();
        if let Some(bus) = &mut self.serial {
            bus.poll();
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
            }
        }
        data.battery = data.battery.or(self.boot);
        if self.previous != data {
            if self.previous.sensors.is_some() != data.sensors.is_some() {
                // Never emit locations or motion traces on the kernel console.
                orbita_std::println!("Orbita OS: sensor samples available={}", data.sensors.is_some());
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

    pub(super) fn submit(&mut self, ms: u64, action: Action) -> bool {
        self.attached.as_mut().is_some_and(|(_, m)| m.submit(ms, action))
    }
}
