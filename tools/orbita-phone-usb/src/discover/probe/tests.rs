use super::*;
use crate::discover::{mock::Mock, scan};

fn facts(k: &'static str, v: &str) -> Facts {
    Facts(BTreeMap::from([(k, v.to_string())]))
}

#[test]
fn products_report_their_family_without_authorizing_a_board() {
    for (raw, expected) in [
        ("SM8550", "Qualcomm Snapdragon"),
        ("msm8996", "Qualcomm Snapdragon"),
        ("MT6765", "MediaTek"),
        ("exynos8895", "Samsung Exynos"),
        ("s5e9945", "Samsung Exynos"),
        ("gs201", "Google Tensor"),
        ("kirin970", "HiSilicon Kirin"),
        ("ums512", "Unisoc / Spreadtrum"),
        ("rk3399", "Rockchip"),
        ("tegra3", "NVIDIA Tegra"),
        ("Intel", "Intel x86"),
    ] {
        assert_eq!(facts("ro.soc.model", raw).family(), Some(expected));
    }
    for raw in ["mt", "smilodon", "scope", "unknown", "Hilda", "Intellegent"] {
        assert_eq!(facts("ro.soc.model", raw).family(), None);
    }
    assert_eq!(facts("ro.product.model", "SM-G950").family(), None);
}

#[test]
fn abi_preference_and_legacy_fallback() {
    for (v, s) in [
        ("arm64-v8a,armeabi-v7a", "Android ARM64"),
        ("armeabi-v7a", "Android ARM 32"),
        ("x86_64,x86", "Android x86-64"),
        ("x86", "Android x86"),
        ("riscv64", "Android RISC-V 64"),
    ] {
        assert_eq!(facts("ro.product.cpu.abilist", v).architecture(), Some(s));
        assert_eq!(facts("ro.product.cpu.abi", v).architecture(), Some(s));
    }
    assert_eq!(facts("ro.product.cpu.abi", "unknown").architecture(), None);
}

#[test]
fn only_exact_single_getvar_in_success_output_is_accepted() {
    for (ok, out, err, answer) in [
        (
            true,
            "",
            "(bootloader) product: x\r\nFinished. Total time: 0.003s\r\n",
            Some("x"),
        ),
        (true, "product: ABC\r\n", "", Some("ABC")),
        (true, "product: x", "product: x", None),
        (true, "product-name: y", "", None),
        (false, "", "product: x\nFAILED", None),
        (true, "product: xx\u{1b}", "", None),
        (true, "product: \u{202e}abc", "", None),
        (true, "product: REDACTED123", "", None),
    ] {
        assert_eq!(
            variable(
                &Response {
                    ok,
                    stdout: out.into(),
                    stderr: err.into()
                },
                "product",
                "REDACTED123"
            ),
            answer
        );
    }
    assert!(value("first\nsecond", "test").is_none());
}

#[test]
fn sizes_and_probe_fields_are_bounded() {
    for (v, expected) in [
        ("123", Some(123)),
        ("0X1000", Some(4096)),
        ("0x", None),
        ("-123", None),
        ("18446744073709551616", None),
    ] {
        assert_eq!(facts("max-download-size", v).max_download(), expected);
    }
    let m = Mock::Loader;
    let f = read(&m, &scan(&m).devices[0]).unwrap();
    assert_eq!(f.max_download(), Some(64 * 1024 * 1024));
    assert!(f.get("serialno").is_none());
    assert!(
        ANDROID
            .iter()
            .all(|(k, _)| k.starts_with("ro.") && !k.contains("serial"))
    );
    assert!(LOADER.iter().all(|(k, _)| *k != "all" && *k != "serialno"));
}
