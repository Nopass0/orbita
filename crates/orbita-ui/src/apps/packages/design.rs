//! The program catalog is styled through the same per-user v1 registry as
//! native applications. A program cannot supply or alter this markup.
use crate::{
    Color,
    apps::layout::{Document, Order, Style, Surface},
    tokens::Theme,
};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Design {
    pub(super) tabs: Order<3>,
    pub(super) tools: Order<3>,
    pub(super) origin: Order<3>,
    pub(super) certificate_columns: usize,
    pub(super) facts: Order<5>,
    pub(super) review: Order<3>,
    pub(super) text_actions: Order<2>,
    pub(super) message: Order<2>,
    pub(super) compat_facts: Order<4>,
    pub(super) compat_review: Order<2>,
    pub(super) compat_input: Order<3>,
    pub(super) input_width: f32,
    pub(super) input_row: f32,
    pub(super) compat_portable: Order<3>,
    pub(super) portable_width: f32,
    pub(super) compat_output: Order<3>,
    pub(super) compat_dialog: Order<2>,
    pub(super) compat_wizard: Order<3>,
    pub(super) wizard_width: f32,
    pub(super) wizard_height: f32,
    pub(super) wizard_legend: f32,
    pub(super) dialog_width: f32,
    pub(super) dialog_inset: f32,
    pub(super) argument_height: f32,
    pub(super) console_inset: f32,
    surface: Surface,
    sheet: Surface,
    pub(super) radius: f32,
    pub(super) control: f32,
    pub(super) row: f32,
    pub(super) fact: f32,
    pub(super) button: f32,
    pub(super) edit_height: f32,
    pub(super) hold_seconds: f64,
    pub(super) toast_height: f32,
    pub(super) list_row_height: f32,
    pub(super) compact_height: f32,
    pub(super) compact_inset: f32,
    pub(super) compact_gap: f32,
    pub(super) key_height: f32,
    pub(super) key_radius: f32,
    pub(super) column_gap: f32,
    pub(super) icon: f32,
    pub(super) apk_icon: bool,
    pub(super) inset: f32,
    pub(super) gap: f32,
    pub(super) duration: f32,
    pub(super) distance: f32,
}

impl Design {
    pub(crate) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut h = Document::read(html)?;
        let mut c = Style::read(css)?;
        let design = Self {
            tabs: h.nav("packages-tabs", sdk::PACKAGES_TABS, &["orbita", "android"])?,
            tools: h.nav("packages-tools", sdk::PACKAGES_TOOLS, &["refresh"])?,
            origin: h.nav_or_default(
                "android-origin",
                sdk::ANDROID_ORIGIN,
                &sdk::ANDROID_ORIGIN,
            )?,
            certificate_columns: if c.has("--android-certificate-columns") {
                c.count("--android-certificate-columns", 8, 64)?
            } else {
                32
            },
            facts: h.nav("android-facts", sdk::ANDROID_FACTS, &["dex", "permissions"])?,
            review: h.nav("android-review", sdk::ANDROID_REVIEW, &sdk::ANDROID_REVIEW)?,
            text_actions: h.nav_or_default(
                "android-text",
                sdk::ANDROID_TEXT,
                &sdk::ANDROID_TEXT,
            )?,
            message: h.nav_or_default(
                "android-message",
                sdk::ANDROID_MESSAGE,
                &sdk::ANDROID_MESSAGE,
            )?,
            compat_facts: h.nav_or_default("compat-facts", sdk::COMPAT_FACTS, &["format"])?,
            compat_review: h.nav_or_default(
                "compat-review",
                sdk::COMPAT_REVIEW,
                &sdk::COMPAT_REVIEW,
            )?,
            compat_input: h.nav_or_default(
                "compat-input",
                sdk::COMPAT_INPUT,
                &["reset", "cancel"],
            )?,
            input_width: if c.has("--input-action-width") {
                c.px("--input-action-width", 112, 180)?
            } else {
                138.
            },
            input_row: if c.has("--input-row-height") {
                c.px("--input-row-height", 58, 86)?
            } else {
                64.
            },
            compat_portable: h.nav_or_default(
                "compat-portable",
                sdk::COMPAT_PORTABLE,
                &sdk::COMPAT_PORTABLE,
            )?,
            portable_width: if c.has("--portable-action-width") {
                c.px("--portable-action-width", 128, 200)?
            } else {
                158.
            },
            compat_output: h.nav_or_default("compat-output", sdk::COMPAT_OUTPUT, &["done"])?,
            compat_wizard: h.nav_or_default(
                "compat-wizard",
                sdk::COMPAT_WIZARD,
                &sdk::COMPAT_WIZARD,
            )?,
            compat_dialog: h.nav_or_default(
                "compat-dialog",
                sdk::COMPAT_DIALOG,
                &sdk::COMPAT_DIALOG,
            )?,
            wizard_width: if c.has("--wizard-width") {
                c.px("--wizard-width", 320, 720)?
            } else {
                544.
            },
            wizard_height: if c.has("--wizard-preview-height") {
                c.px("--wizard-preview-height", 100, 320)?
            } else {
                172.
            },
            wizard_legend: if c.has("--wizard-legend-width") {
                c.px("--wizard-legend-width", 108, 200)?
            } else {
                142.
            },
            dialog_width: if c.has("--dialog-width") {
                c.px("--dialog-width", 320, 640)?
            } else {
                456.
            },
            dialog_inset: if c.has("--dialog-inset") {
                c.px("--dialog-inset", 12, 32)?
            } else {
                22.
            },
            argument_height: if c.has("--argument-height") {
                c.px("--argument-height", 44, 60)?
            } else {
                46.
            },
            console_inset: if c.has("--console-inset") {
                c.px("--console-inset", 8, 24)?
            } else {
                16.
            },
            surface: c.surface()?,
            sheet: c.pair("--sheet-dark", "--sheet-light")?,
            radius: c.px("--card-radius", 8, 32)?,
            control: c.px("--control-height", 44, 60)?,
            row: c.px("--entry-height", 52, 86)?,
            fact: c.px("--fact-height", 31, 50)?,
            button: c.px("--button-height", 44, 72)?,
            edit_height: if c.has("--android-edit-height") {
                c.px("--android-edit-height", 44, 72)?
            } else {
                50.
            },
            hold_seconds: if c.has("--android-hold-ms") {
                c.count("--android-hold-ms", 360, 900)? as f64 / 1000.
            } else {
                0.5
            },
            list_row_height: if c.has("--android-list-row-height") {
                c.px("--android-list-row-height", 44, 72)?
            } else {
                50.
            },
            toast_height: if c.has("--android-toast-height") {
                c.px("--android-toast-height", 52, 72)?
            } else {
                58.
            },
            compact_height: if c.has("--android-compact-height") {
                c.px("--android-compact-height", 44, 60)?
            } else {
                44.
            },
            compact_inset: if c.has("--android-compact-inset") {
                c.px("--android-compact-inset", 4, 18)?
            } else {
                8.
            },
            compact_gap: if c.has("--android-compact-gap") {
                c.px("--android-compact-gap", 2, 10)?
            } else {
                4.
            },
            key_height: if c.has("--android-key-height") {
                c.px("--android-key-height", 44, 72)?
            } else {
                54.
            },
            key_radius: if c.has("--android-key-radius") {
                c.px("--android-key-radius", 6, 36)?
            } else {
                17.
            },
            column_gap: if c.has("--android-column-gap") {
                c.px("--android-column-gap", 3, 16)?
            } else {
                8.
            },
            icon: c.px("--icon-size", 32, 60)?,
            apk_icon: !c.has("--android-apk-icon") || c.count("--android-apk-icon", 0, 1)? == 1,
            inset: c.px("--content-inset", 8, 26)?,
            gap: c.px("--row-gap", 4, 18)?,
            duration: c.count("--transition-ms", 100, 500)? as f32 / 1000.,
            distance: c.px("--transition-distance", 0, 32)?,
        };
        h.end()?;
        c.end()?;
        Ok(design)
    }

    pub(super) fn surface(self, t: Theme) -> Color {
        self.surface.color(t)
    }
    pub(super) fn sheet(self, t: Theme) -> Color {
        self.sheet.color(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = include_str!("../../../../../assets/apps/packages/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/packages/v1/style.css");
    #[test]
    fn compat_design_requires_a_decision_and_supports_existing_v1_layouts() {
        let design = Design::parse(HTML, CSS).unwrap();
        assert!(design.tabs.contains(2));
        assert!(design.compat_output.contains(2));
        assert!(sdk::allows("compat-output", "edit"));
        let legacy = Design::parse(
            &HTML.replace("<button data-action=\"edit\"></button>", ""),
            &CSS.replace("--argument-height: 46px;", ""),
        )
        .unwrap();
        assert!(!legacy.compat_output.contains(2));
        assert_eq!(legacy.argument_height, 46.);
        assert!(
            Design::parse(
                HTML,
                &CSS.replace("--argument-height: 46px;", "--argument-height: 3px;")
            )
            .is_err()
        );
        assert!(sdk::allows("compat-review", "run"));
        assert!(!sdk::allows("compat-review", "auto"));
        assert!(Design::parse(&HTML.replace("action=\"run\"", "action=\"auto\""), CSS).is_err());
        assert!(
            Design::parse(
                &HTML.replace("<button data-action=\"back\"></button>", ""),
                CSS
            )
            .is_err()
        );
        let prior = HTML
            .split_once("<nav id=\"compat-facts\">")
            .unwrap()
            .0
            .replace("<button data-action=\"console\"></button>", "")
            + "</main>";
        let prior = Design::parse(&prior, CSS).unwrap();
        assert!(!prior.tabs.contains(2));
        assert_eq!(prior.compat_review.iter().count(), 2);
    }

    #[test]
    fn choosing_input_is_optional_and_never_starts_the_program() {
        let (prefix, rest) = HTML.split_once("<nav id=\"compat-input\">").unwrap();
        let (items, tail) = rest.split_once("</nav>").unwrap();
        assert!(sdk::allows("compat-input", "choose"));
        for action in ["run", "install", "copy", "approve", "path"] {
            assert!(!sdk::allows("compat-input", action));
        }
        let edit = |from: &str, to: &str| HTML.replace(items, &items.replace(from, to));
        for action in ["reset", "cancel"] {
            let html = edit(
                &alloc::format!("<button data-action=\"{action}\"></button>"),
                "",
            );
            assert!(Design::parse(&html, CSS).is_err());
        }
        let hidden =
            Design::parse(&edit("<button data-action=\"choose\"></button>", ""), CSS).unwrap();
        assert!(!hidden.compat_input.contains(0));
        let css = CSS
            .replace("--input-action-width: 138px;", "")
            .replace("--input-row-height: 64px;", "");
        let fallback = Design::parse(&(String::from(prefix) + tail), &css).unwrap();
        assert_eq!((fallback.input_width, fallback.input_row), (138., 64.));
        assert!(fallback.compat_input.contains(0));
        assert!(
            Design::parse(
                HTML,
                &CSS.replace(
                    "--input-action-width: 138px;",
                    "--input-action-width: 900px;"
                )
            )
            .is_err()
        );
        assert!(
            Design::parse(
                HTML,
                &CSS.replace("--input-row-height: 64px;", "--input-row-height: 3px;")
            )
            .is_err()
        );
    }

    #[test]
    fn portable_confirmation_is_required_and_cannot_execute_a_program() {
        let (prefix, rest) = HTML.split_once("<nav id=\"compat-portable\">").unwrap();
        let (controls, tail) = rest.split_once("</nav>").unwrap();
        for action in ["cancel", "confirm", "manage"] {
            assert!(sdk::allows("compat-portable", action));
            let missing = controls.replace(
                &alloc::format!("<button data-action=\"{action}\"></button>"),
                "",
            );
            assert!(Design::parse(&HTML.replace(controls, &missing), CSS).is_err());
        }
        for action in ["run", "install", "delete", "auto"] {
            assert!(!sdk::allows("compat-portable", action));
        }
        assert!(!sdk::allows("compat-review", "confirm"));
        let fallback = Design::parse(
            &(String::from(prefix) + tail),
            &CSS.replace("--portable-action-width: 158px;", ""),
        )
        .unwrap();
        assert_eq!(fallback.portable_width, 158.);
        assert_eq!(fallback.compat_portable.iter().count(), 3);
        assert!(Design::parse(HTML, &CSS.replace("158px", "80px")).is_err());
    }

    #[test]
    fn resource_dialog_actions_and_dimensions_are_scoped_and_backwards_compatible() {
        for action in ["next", "cancel", "back"] {
            assert!(sdk::allows("compat-wizard", action));
        }
        for action in ["run", "accept", "copy", "install", "submit"] {
            assert!(!sdk::allows("compat-wizard", action));
        }
        assert!(!sdk::allows("compat-dialog", "next"));
        assert!(!sdk::allows("compat-review", "next"));
        let (prefix, rest) = HTML.split_once("<nav id=\"compat-wizard\">").unwrap();
        let (nav, tail) = rest.split_once("</nav>").unwrap();
        let old_css = CSS
            .replace("--wizard-width: 544px;", "")
            .replace("--wizard-preview-height: 172px;", "")
            .replace("--wizard-legend-width: 142px;", "");
        let fallback = Design::parse(&(String::from(prefix) + tail), &old_css).unwrap();
        assert_eq!(fallback.wizard_width, 544.);
        assert_eq!(fallback.compat_wizard.iter().count(), 3);
        let button = "<button data-action=\"next\"></button>";
        let missing = nav.replace(button, "");
        assert!(Design::parse(&HTML.replace(nav, &missing), CSS).is_err());
        let moved = HTML.replace(nav, &(String::from(button) + &missing));
        let active = Design::parse(&moved, CSS).unwrap();
        assert_eq!(active.compat_wizard.iter().next(), Some(2));
        assert!(
            Design::parse(
                HTML,
                &CSS.replace("--wizard-width: 544px;", "--wizard-width: 12px;")
            )
            .is_err()
        );
    }

    #[test]
    fn win32_dialog_keeps_actions_explicit_with_reordered_or_legacy_resources() {
        assert!(sdk::allows("compat-dialog", "accept"));
        assert!(sdk::allows("compat-dialog", "cancel"));
        assert!(!sdk::allows("compat-dialog", "run"));
        let (before, dialog) = HTML.split_once("<nav id=\"compat-dialog\">").unwrap();
        let old_html = String::from(before) + "</main>";
        let width = "--dialog-width: 456px;";
        let inset = "--dialog-inset: 22px;";
        let old_css = CSS.replace(width, "").replace(inset, "");
        let old = Design::parse(&old_html, &old_css).unwrap();
        assert_eq!(old.compat_dialog.iter().count(), 2);
        assert_eq!((old.dialog_width, old.dialog_inset), (456., 22.));
        let cancel = "<button data-action=\"cancel\"></button>";
        let accept = "<button data-action=\"accept\"></button>";
        for missing in [accept, cancel] {
            let missing = HTML.replace(dialog, &dialog.replace(missing, ""));
            assert!(Design::parse(&missing, CSS).is_err());
        }
        let swapped = dialog
            .replace(cancel, "")
            .replace(accept, &alloc::format!("{accept}{cancel}"));
        let style = CSS.replace(width, "--dialog-width: 592px;");
        let moved = Design::parse(&HTML.replace(dialog, &swapped), &style).unwrap();
        assert_eq!(moved.compat_dialog.iter().next(), Some(1));
        assert_eq!(moved.dialog_width, 592.);
        assert!(Design::parse(HTML, &CSS.replace(width, "--dialog-width: 641px;")).is_err());
        assert!(Design::parse(HTML, &CSS.replace(inset, "--dialog-inset: 0px;")).is_err());
    }

    #[test]
    fn android_origin_is_customizable_but_cannot_omit_the_certificate() {
        let default = Design::parse(HTML, CSS).unwrap();
        assert!(sdk::allows("android-origin", "certificate"));
        assert!(!sdk::allows("android-origin", "confirm"));
        let label = "<button data-action=\"certificate\"></button>";
        assert!(Design::parse(&HTML.replace(label, ""), CSS).is_err());
        let source = "<button data-action=\"file\"></button>";
        let moved = HTML
            .replace(label, "")
            .replace(source, &alloc::format!("{label}{source}"));
        let width = "--android-certificate-columns: 32;";
        let custom = Design::parse(
            &moved,
            &CSS.replace(width, "--android-certificate-columns: 16;"),
        )
        .unwrap();
        assert_eq!(custom.origin.iter().next(), Some(2));
        assert_eq!(custom.certificate_columns, 16);
        let (before, tail) = HTML.split_once("<nav id=\"android-origin\">").unwrap();
        let prior = String::from(before) + tail.split_once("</nav>").unwrap().1;
        let old = Design::parse(&prior, &CSS.replace(width, "")).unwrap();
        assert_eq!(old.origin, default.origin);
        assert_eq!(old.certificate_columns, 32);
        for bad in ["7", "65"] {
            assert!(Design::parse(HTML, &CSS.replace(width, &width.replace("32", bad))).is_err());
        }
    }

    #[test]
    fn android_design_keeps_approval_and_isolation_in_rust() {
        assert!(Design::parse(HTML, CSS).is_ok());
        assert!(sdk::allows("android-text", "submit"));
        assert!(!sdk::allows("android-text", "clipboard"));
        for action in ["submit", "cancel"] {
            let button = alloc::format!("<button data-action=\"{action}\"></button>");
            assert!(Design::parse(&HTML.replace(&button, ""), CSS).is_err());
        }
        assert!(sdk::allows("android-message", "scope"));
        assert!(!sdk::allows("android-message", "paste"));
        assert!(
            Design::parse(
                &HTML.replace("<button data-action=\"scope\"></button>", ""),
                CSS
            )
            .is_err()
        );
        let old =
            String::from(HTML.split_once("<nav id=\"android-message\">").unwrap().0) + "</main>";
        assert_eq!(Design::parse(&old, CSS).unwrap().message.iter().count(), 2);
        let height = "--android-edit-height: 50px;";
        for key in [
            "--android-hold-ms: 500;",
            "--android-toast-height: 58px;",
            "--android-list-row-height: 50px;",
        ] {
            let invalid = CSS.replace(key, &key.replace(['5', '8'], "0"));
            assert!(Design::parse(HTML, &invalid).is_err());
        }
        let legacy = CSS
            .lines()
            .filter(|line| !line.contains("--android-"))
            .collect::<alloc::vec::Vec<_>>()
            .join("\n");
        let parsed = Design::parse(HTML, &legacy).unwrap();
        assert_eq!(parsed.list_row_height, 50.);
        assert!(parsed.apk_icon);
        let preview = "--android-apk-icon: 1;";
        let hidden = CSS.replace(preview, "--android-apk-icon: 0;");
        assert!(!Design::parse(HTML, &hidden).unwrap().apk_icon);
        assert!(Design::parse(HTML, &CSS.replace(preview, "--android-apk-icon: 2;")).is_err());
        assert_eq!((parsed.hold_seconds, parsed.toast_height), (0.5, 58.));
        assert_eq!(
            (
                parsed.compact_height,
                parsed.compact_inset,
                parsed.compact_gap
            ),
            (44., 8., 4.)
        );
        assert!(
            Design::parse(
                HTML,
                &CSS.replace(
                    "--android-compact-height: 44px;",
                    "--android-compact-height: 1px;"
                )
            )
            .is_err()
        );
        assert_eq!(
            Design::parse(HTML, &CSS.replace(height, ""))
                .unwrap()
                .edit_height,
            50.
        );
        assert!(Design::parse(HTML, &CSS.replace(height, "--android-edit-height: 2px;")).is_err());
        for word in ["autorun", "grant", "usb", "root", "delete"] {
            assert!(Design::parse(&HTML.replace("confirm", word), CSS).is_err());
            assert!(!sdk::allows("android-review", word));
        }
        assert!(Design::parse(HTML, &CSS.replace("240;", "1;")).is_err());
        assert!(
            Design::parse(
                &HTML.replace("<button data-action=\"permissions\"></button>", ""),
                CSS
            )
            .is_err()
        );
    }
}
