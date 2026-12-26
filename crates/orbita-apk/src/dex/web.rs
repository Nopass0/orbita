//! A WebView is a request to present one system-controlled surface. The DEX
//! runtime has no network stack, WebView object pointer or file capability.
use super::*;

pub(super) const WEB: &str = "Landroid/webkit/WebView;";
pub(super) const CHROME: &str = "Landroid/webkit/WebChromeClient;";
pub(super) const CALLBACK: &str = "Landroid/webkit/ValueCallback;";
const SETTINGS: &str = "Landroid/webkit/WebSettings;";
const ALERT: &str =
    "(Landroid/webkit/WebView;Ljava/lang/String;Ljava/lang/String;Landroid/webkit/JsResult;)Z";
const CHOOSER: &str = "(Landroid/webkit/WebView;Landroid/webkit/ValueCallback;Landroid/webkit/WebChromeClient$FileChooserParams;)Z";
pub(super) const RESULT: &str = "(IILandroid/content/Intent;)V";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebCall {
    ClientInit,
    GetSettings,
    SetClient,
    JavaScript,
    DomStorage,
    FileAccess,
    AppCache,
    CacheMode,
    OverScroll,
    Load,
    Confirm,
    // Type-check file callbacks without granting access or dispatching them.
    Denied,
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use WebCall::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (WEB, "getSettings", "()Landroid/webkit/WebSettings;") => GetSettings,
        (WEB, "setWebChromeClient", "(Landroid/webkit/WebChromeClient;)V") => SetClient,
        (WEB, "setOverScrollMode", "(I)V") => OverScroll,
        (WEB, "loadUrl", "(Ljava/lang/String;)V") => Load,
        (CHROME, "<init>", "()V") => ClientInit,
        (SETTINGS, "setJavaScriptEnabled", "(Z)V") => JavaScript,
        (SETTINGS, "setDomStorageEnabled", "(Z)V") => DomStorage,
        (SETTINGS, "setAllowFileAccess", "(Z)V") => FileAccess,
        (SETTINGS, "setAppCacheEnabled", "(Z)V") => AppCache,
        (SETTINGS, "setCacheMode", "(I)V") => CacheMode,
        ("Landroid/webkit/JsResult;", "confirm", "()V") => Confirm,
        (ACTIVITY, "startActivityForResult", "(Landroid/content/Intent;I)V")
        | (
            intents::INTENT,
            "createChooser",
            "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;",
        )
        | (intents::INTENT, "setType", "(Ljava/lang/String;)Landroid/content/Intent;")
        | (CALLBACK, "onReceiveValue", "(Ljava/lang/Object;)V") => Denied,
        _ => return None,
    };
    let is_static = name == "createChooser";
    Some(Target {
        call: Call::Web(op),
        argc: p.count + u8::from(!is_static),
        is_static,
        returns: !p.descriptor.ends_with(")V"),
    })
}

// R8 often relocates the client outside the launcher package. Only one
// direct, concrete subclass with these exact methods can be linked.
pub(super) fn client_name(descriptor: &str) -> bool {
    let Some(name) = descriptor
        .strip_prefix('L')
        .and_then(|s| s.strip_suffix(';'))
    else {
        return false;
    };
    !matches!(
        name.split('/').next(),
        Some("android" | "java" | "javax" | "dalvik" | "sun")
    ) && name.split('/').all(callback_name)
}

#[derive(Default)]
pub(super) struct Client {
    pub init: Option<usize>,
    pub alert: Option<usize>,
    pub chooser: Option<usize>,
}
impl Client {
    pub(super) fn declare(
        &mut self,
        name: &str,
        proto: &str,
        owner: &str,
        access: usize,
        index: usize,
    ) -> Result<()> {
        let slot = match (name, proto) {
            ("<init>", "()V") => &mut self.init,
            ("<init>", sig)
                if sig.strip_prefix('(').and_then(|s| s.strip_suffix(")V")) == Some(owner) =>
            {
                &mut self.init
            }
            ("onJsAlert", ALERT) if access & 7 == 1 => &mut self.alert,
            ("onShowFileChooser", CHOOSER) if access & 7 == 1 => &mut self.chooser,
            _ => return Err(Error::Framework),
        };
        if access & 8 != 0 || slot.replace(index).is_some() {
            return Err(Error::Framework);
        }
        Ok(())
    }
}
