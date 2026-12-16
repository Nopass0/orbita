//! Network service loop for the explicit firmware-framebuffer-free test profile.

use orbita_hw::E1000;
use orbita_net::NetworkStack;
use orbita_std::println;

/// Keep the discovered NIC and `stack` running without a framebuffer.
///
/// The owner keeps both arguments alive at their original addresses. The
/// shared boot path configured any explicit static role before reaching us.
/// This loop does not expose the desktop's built-in TCP echo fixtures and
/// does not yet implement a serial shell or launch a native TCP service.
pub(crate) fn run(stack: &mut NetworkStack, nic: &mut Option<E1000>) -> ! {
    println!("Orbita OS: headless runtime ready (no framebuffer)");
    let mut started = false;
    loop {
        if let Some(nic) = nic.as_mut() {
            if !started {
                let _ = stack.dhcp_start();
                started = true;
            }
            nic.drain_rx_with(|frame| {
                let _ = stack.receive(frame);
            });
            stack.tcp_pump();
            while let Some(frame) = stack.take_tx_frame() {
                nic.send(&frame);
            }
        }
        core::hint::spin_loop();
    }
}
