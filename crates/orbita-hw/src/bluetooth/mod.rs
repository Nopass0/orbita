//! Bluetooth host protocol components. No controller or radio is opened here.
pub mod gatt;

pub mod hci;

#[cfg(any(test, feature = "bluetooth-lab"))]
pub mod lab;
pub mod usb;
