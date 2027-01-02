//! Static PackageManager descriptors. Only immutable public package fields
//! may be read. No reflected object or write into system state is permitted.
use super::*;

pub(super) const INFO: &str = "Landroid/content/pm/PackageInfo;";
pub(super) const APP: &str = "Landroid/content/pm/ApplicationInfo;";
const MANAGER: &str = "Landroid/content/pm/PackageManager;";
const LIST: &str = "Ljava/util/List;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Member {
    Id,
    AppId,
    DataDir,
    SourceDir,
    Version,
    Code,
    Application,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CatalogOp {
    Manager,
    Owner,
    FindPackage,
    // Linked only in a verified Application callback. Never a general lookup.
    OwnPackage,
    FindApplication,
    Installed,
    Archive,
    Size,
    At,
    LoadLabel,
    Label,
    CanInstall,
}

impl CatalogOp {
    pub(crate) fn lookup(self) -> bool {
        matches!(self, Self::FindPackage | Self::FindApplication)
    }
}

pub(super) fn field(owner: &str, name: &str, ty: &str) -> Option<Field> {
    use Member::*;
    Some(Field::Package(match (owner, name, ty) {
        (INFO, "packageName", STRING) => Id,
        (APP, "packageName", STRING) => AppId,
        (APP, "dataDir", STRING) => DataDir,
        (APP, "sourceDir", STRING) => SourceDir,
        (INFO, "versionName", STRING) => Version,
        (INFO, "versionCode", "I") => Code,
        (INFO, "applicationInfo", APP) => Application,
        _ => return None,
    }))
}

pub(super) fn resolve(owner: &str, own: bool, name: &str, p: &Proto) -> Option<Target> {
    use CatalogOp::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (_, "getPackageManager", "()Landroid/content/pm/PackageManager;")
            if context_owner(owner, own) =>
        {
            Manager
        }
        (_, "getApplicationInfo", "()Landroid/content/pm/ApplicationInfo;")
            if context_owner(owner, own) =>
        {
            Owner
        }
        (MANAGER, "getPackageInfo", "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;") => {
            FindPackage
        }
        (
            MANAGER,
            "getApplicationInfo",
            "(Ljava/lang/String;I)Landroid/content/pm/ApplicationInfo;",
        ) => FindApplication,
        (MANAGER, "getInstalledPackages", "(I)Ljava/util/List;") => Installed,
        (
            MANAGER,
            "getPackageArchiveInfo",
            "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
        ) => Archive,
        (MANAGER, "canRequestPackageInstalls", "()Z") => CanInstall,
        (
            MANAGER,
            "getApplicationLabel",
            "(Landroid/content/pm/ApplicationInfo;)Ljava/lang/CharSequence;",
        ) => Label,
        (APP, "loadLabel", "(Landroid/content/pm/PackageManager;)Ljava/lang/CharSequence;") => {
            LoadLabel
        }
        (LIST, "size", "()I") if p.count == 0 => Size,
        (LIST, "get", "(I)Ljava/lang/Object;") if p.count == 1 => At,
        _ => return None,
    };
    Some(Target {
        call: Call::Catalog(op),
        argc: p.count + 1,
        is_static: false,
        returns: true,
    })
}

#[test]
fn package_paths_require_application_info_and_the_exact_string_field() {
    for (name, member) in [
        ("sourceDir", Member::SourceDir),
        ("dataDir", Member::DataDir),
    ] {
        assert_eq!(field(APP, name, STRING), Some(Field::Package(member)));
        for (owner, ty) in [
            (INFO, STRING),
            (MANAGER, STRING),
            (APPLICATION, STRING),
            (APP, "Ljava/io/File;"),
            (APP, "[Ljava/lang/String;"),
            (APP, "I"),
        ] {
            assert_eq!(field(owner, name, ty), None);
        }
    }
    for name in [
        "SourceDir",
        "sourceDir ",
        "publicSourceDir",
        "splitSourceDirs",
    ] {
        assert_eq!(field(APP, name, STRING), None);
    }
}
