//! Static PackageManager descriptors. Only immutable public package fields
//! may be read. No reflected object or write into system state is permitted.
use super::*;

pub(super) const INFO: &str = "Landroid/content/pm/PackageInfo;";
const APP: &str = "Landroid/content/pm/ApplicationInfo;";
const MANAGER: &str = "Landroid/content/pm/PackageManager;";
const LIST: &str = "Ljava/util/List;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Member {
    Id,
    AppId,
    Version,
    Code,
    Application,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CatalogOp {
    Manager,
    Installed,
    Archive,
    Size,
    At,
    LoadLabel,
    Label,
    CanInstall,
}

pub(super) fn field(owner: &str, name: &str, ty: &str) -> Option<Field> {
    use Member::*;
    Some(Field::Package(match (owner, name, ty) {
        (INFO, "packageName", STRING) => Id,
        (APP, "packageName", STRING) => AppId,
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
            if own || matches!(owner, ACTIVITY | CONTEXT) =>
        {
            Manager
        }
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
        (LIST, "size", "()I") => Size,
        (LIST, "get", "(I)Ljava/lang/Object;") => At,
        _ => return None,
    };
    Some(Target {
        call: Call::Catalog(op),
        argc: p.count + 1,
        is_static: false,
        returns: true,
    })
}
