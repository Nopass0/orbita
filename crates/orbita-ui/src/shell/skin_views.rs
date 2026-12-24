//! The single registry of bundled app themes. All paths are compile-time
//! literals. Only the user drafts, never a system template, are written back.
use super::{
    AppKind, Desktop, SystemPort,
    skin::{DIR, Files},
};
use crate::apps::{self, ShellDesign};
use alloc::string::String;

macro_rules! app_views {
    ($( $name:ident => ($kind:ident, $schema:ty) ),+ $(,)?) => {
        $(
            mod $name {
                use super::*;
                pub(super) const PAIR: Files<$schema> = Files {
                    dir: DIR,
                    layout: concat!("/home/user/Interface/", stringify!($name), ".html"),
                    style: concat!("/home/user/Interface/", stringify!($name), ".css"),
                    applied: concat!("/home/user/Interface/.", stringify!($name), "-v1"),
                    html: include_str!(concat!("../../../../assets/apps/", stringify!($name), "/v1/layout.html")),
                    css: include_str!(concat!("../../../../assets/apps/", stringify!($name), "/v1/style.css")),
                    parse: <$schema>::parse,
                };
            }
        )+

        /// Original layout files for bundled applications on the system volume.
        pub const APP_RESOURCES: &[(&str, &str)] = &[$(
            (concat!("/system/ui/apps/", stringify!($name), "/v1/layout.html"), $name::PAIR.html),
            (concat!("/system/ui/apps/", stringify!($name), "/v1/style.css"), $name::PAIR.css),
        )+];

        pub(crate) const EDITABLE: &[AppKind] = &[AppKind::Settings, $( AppKind::$kind, )+];

        pub(crate) struct Views {
            $( pub(crate) $name: $schema, )+
        }

        impl Default for Views {
            fn default() -> Self {
                Self {
                    $( $name: <$schema>::parse($name::PAIR.html, $name::PAIR.css).expect(stringify!($name)), )+
                }
            }
        }

        impl Views {
            pub(super) fn restore(&mut self, sys: &mut dyn SystemPort) {
                $(
                    if let Some(view) = $name::PAIR.load(sys) {
                        self.$name = view;
                    }
                )+
            }

            pub(crate) fn command(input: &str) -> Option<apps::Request> {
                let (app, op) = input.split_once(' ')?;
                let kind = match app {
                    $( stringify!($name) => AppKind::$kind, )+
                    _ => return None,
                };
                let action = match op {
                    "edit" => ShellDesign::Edit,
                    "reset" => ShellDesign::Reset,
                    "reload" => ShellDesign::Reload,
                    _ => return None,
                };
                Some(apps::Request::AppDesign(kind, action))
            }
        }

        impl Desktop {
            pub(super) fn reload_app_file(&mut self, path: &str) {
                $(
                    if path == $name::PAIR.layout || path == $name::PAIR.style {
                        self.app_design(AppKind::$kind, ShellDesign::Reload);
                        return;
                    }
                )+
            }

            pub(super) fn app_design(&mut self, kind: AppKind, action: ShellDesign) {
                let result: Result<(), String> = match kind {
                    $( AppKind::$kind => {
                        let pair = &$name::PAIR;
                        if action == ShellDesign::Edit {
                            pair.export(self.sys.as_mut()).map(|()| {
                                self.open(AppKind::Editor, Some(pair.layout));
                                self.open(AppKind::Editor, Some(pair.style));
                            })
                        } else {
                            pair.apply(self.sys.as_mut(), action == ShellDesign::Reset)
                                .map(|design| { self.ui.views.$name = design; })
                        }
                    }, )+
                    _ => return,
                };
                self.report_design(kind.title_in(self.settings.language), action, result);
            }
        }
    };
}

app_views! {
    files => (Files, apps::explorer::design::Design),
    packages => (Packages, apps::packages::design::Design),
    calculator => (Calculator, apps::calculator::design::Design),
    editor => (Editor, apps::editor::design::Design),
    terminal => (Terminal, apps::terminal::design::Design),
    browser => (Browser, apps::browser::design::Design),
    video => (Video, apps::video::design::Design),
    photos => (Photos, apps::photos::design::Design),
    phone => (Phone, apps::phone::design::Design),
    monitor => (Monitor, apps::monitor::design::Design),
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;

    #[test]
    fn changing_files_design_does_not_change_location_or_a_sibling_profile() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        let id = d.open(AppKind::Files, Some("/home/user/Документы"));
        let settings = d.ui.settings_design;
        let original = d.ui.views.files;
        d.app_design(AppKind::Files, ShellDesign::Edit);
        let pair = &files::PAIR;
        let css = pair.css.replace("212px", "234px");
        d.sys.write_file(pair.style, css.as_bytes()).unwrap();
        d.reload_app_file(pair.style);
        let updated = d.ui.views.files;
        assert_ne!(original, updated);
        assert_eq!(d.ui.settings_design, settings);
        let opened = d.windows.iter().find(|win| win.id == id).unwrap();
        assert_eq!(
            opened.app.session_arg().as_deref(),
            Some("/home/user/Документы")
        );
        d.sys.write_file(pair.style, b"invalid").unwrap();
        d.reload_app_file(pair.style);
        assert_eq!(d.ui.views.files, updated);
        assert_eq!(pair.load(d.sys.as_mut()), Some(updated));
        d.app_design(AppKind::Files, ShellDesign::Reset);
        assert_eq!(d.ui.views.files, original);
        assert_eq!(d.sys.read_file(pair.style).unwrap(), b"invalid");
    }
}
