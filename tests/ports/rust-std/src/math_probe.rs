//! Verify that Rust std math binds to the native C SDK implementations.
pub(crate) fn verify() {
    unsafe extern "C" {
        fn sin(value: f64) -> f64;
        fn exp(value: f64) -> f64;
        fn acos(value: f64) -> f64;
        fn acosh(value: f64) -> f64;
        fn pow(base: f64, power: f64) -> f64;
    }
    let value = 0.7_f64;
    // std calls these same C symbols, so the bit patterns must agree exactly.
    assert_eq!(value.sin().to_bits(), unsafe { sin(value) }.to_bits());
    assert_eq!(value.exp().to_bits(), unsafe { exp(value) }.to_bits());
    assert_eq!(value.acos().to_bits(), unsafe { acos(value) }.to_bits());
    assert_eq!(1.5_f64.acosh().to_bits(), unsafe { acosh(1.5) }.to_bits());
    assert_eq!(2.0_f64.powf(10.0).to_bits(), unsafe { pow(2.0, 10.0) }.to_bits());

    assert!((0.25_f64.sqrt() - 0.5).abs() < f64::EPSILON);
    assert!((0.5_f64.atanh() - 0.5493061443340548).abs() < 1e-12);
    assert!((1e-9_f64.exp_m1() - 1.0000000005000002e-9).abs() < 1e-18);
    assert!((1e-9_f64.ln_1p() - 9.999999995000000e-10).abs() < 1e-18);
    assert!((8.0_f64.cbrt() - 2.0).abs() < 1e-15);
    assert!((27.0_f64.cbrt() - 3.0).abs() < 1e-15);
    assert!((0.5_f32.acos() - 1.0471976).abs() < 1e-6);
    assert!((0.5_f32.asin() - 0.5235988).abs() < 1e-6);
    assert!((2.0_f32.acosh() - 1.316958).abs() < 1e-6);
    println!("upstream std: native x87 math bindings and extended functions passed");
}
