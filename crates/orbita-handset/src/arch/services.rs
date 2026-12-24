//! Board-facing system services. The native shell owns the RAM volume and
//! executes the same local commands and bounded interpreters as the desktop.
use super::{
    accounts::{Authority, Identity, Record},
    network::{self, Link},
    peripherals::Peripherals,
    storage::Storage,
};
use alloc::{format, string::String, sync::Arc, vec::Vec};
use orbita_ui::system::{
    DirEntry, EthernetInfo, ExecOutput, HttpPost, HttpProgress, ShellPort, SysInfo, SystemPort,
    WallClock,
};

pub struct Services {
    pub local: ShellPort,
    pub(super) credentials: super::accounts::Queue,
    pub storage: Option<Storage>,
    pub net: Option<Link>,
    pub peripherals: Option<Peripherals>,
}

impl Services {
    fn pump(&mut self, ms: u64, deliver: bool) -> orbita_mobile::Devices {
        if let Some(d) = &mut self.storage {
            d.step(&mut self.local.fs);
        }
        if let Some(n) = &mut self.net {
            n.tick(ms);
        }
        self.peripherals
            .as_mut()
            .map(|m| m.poll(ms, deliver))
            .unwrap_or_default()
    }

    fn online(&mut self) -> Result<&mut Link, String> {
        self.net
            .as_mut()
            .ok_or_else(|| String::from("VirtIO network unavailable"))
    }
}

impl SystemPort for Services {
    fn account_store(&mut self, _: Authority) -> Record {
        self.storage
            .as_mut()
            .map_or(Record::Unavailable, Storage::read_accounts)
    }
    fn account_commit(&mut self, _: Authority, bytes: &[u8]) -> bool {
        self.storage
            .as_mut()
            .is_some_and(|d| d.write_accounts(bytes))
    }
    fn account_identity(&mut self, _: Authority, change: Identity<'_>) -> bool {
        self.bind_account(change)
    }
    fn account_job(
        &mut self,
        task: orbita_ui::shell::accounts::Task,
    ) -> orbita_ui::system::ThumbnailRequest<orbita_ui::shell::accounts::Answer> {
        self.credentials.submit(task)
    }
    fn account_request(&mut self) -> Option<String> {
        self.local.env.take_account_request()
    }
    fn random_bytes(&self, bytes: &mut [u8]) -> bool {
        network::entropy(bytes).is_ok()
    }
    fn service_io(&mut self, ms: u64) {
        self.pump(ms, false);
    }
    fn nearby(&mut self) -> Option<&mut orbita_mobile::nearby::Link> {
        self.peripherals.as_mut().map(|board| &mut board.nearby)
    }
    fn store_nearby_copy(&mut self, name: &str, bytes: &[u8]) -> Result<String, String> {
        self.local.store_nearby_copy(name, bytes)
    }
    fn devices(&mut self, ms: u64) -> orbita_mobile::Devices {
        // Start queued password work only after the pending frame was
        // presented. A raster or idle callback must remain nonblocking.
        self.credentials.step();
        self.pump(ms, true)
    }
    fn camera_frame(&mut self, owner: u64) -> orbita_mobile::camera::Capture {
        self.peripherals
            .as_mut()
            .map_or(orbita_mobile::camera::Capture::Offline, |p| {
                p.camera_frame(owner)
            })
    }
    fn mobile_action(&mut self, ms: u64, a: orbita_mobile::Action) -> bool {
        self.peripherals.as_mut().is_some_and(|m| m.act(ms, a))
    }
    fn clock(&self) -> Option<WallClock> {
        self.local.clock()
    }
    fn info(&self) -> SysInfo {
        self.local.info()
    }
    fn network(&self) -> String {
        self.net
            .as_ref()
            .and_then(Link::iface)
            .map(|i| format!("VirtIO · {}", i.summary()))
            .unwrap_or_else(|| self.local.network())
    }
    fn ethernet(&self) -> Option<EthernetInfo> {
        self.net.as_ref().and_then(Link::info)
    }
    fn wired_link(&self) -> bool {
        self.net
            .as_ref()
            .and_then(Link::iface)
            .is_some_and(|i| i.up)
    }
    fn http_browser(
        &mut self,
        url: &str,
        client: orbita_ui::system::HttpClient,
        request: orbita_ui::system::HttpRequest<'_>,
    ) -> Result<u64, String> {
        self.online()?
            .stack
            .fetch_browser(url, client, request, None)
            .map_err(String::from)
    }

    fn http_start(&mut self, url: &str) -> Result<u64, String> {
        self.online()?
            .stack
            .fetch_start(url, None)
            .map_err(String::from)
    }
    fn http_resource(&mut self, url: &str, doc: &str) -> Result<u64, String> {
        self.online()?
            .stack
            .fetch_resource(url, doc, None)
            .map_err(String::from)
    }
    fn http_asset(&mut self, url: &str, doc: &str, group: u64) -> Result<u64, String> {
        self.online()?
            .stack
            .fetch_asset(url, doc, None, group)
            .map_err(String::from)
    }
    fn http_close_assets(&mut self, group: u64) {
        if let Some(link) = &mut self.net {
            link.stack.fetch_close_assets(group);
        }
    }
    fn http_anonymous(&mut self, url: &str, doc: &str) -> Result<u64, String> {
        self.online()?
            .stack
            .fetch_anonymous(url, doc, None)
            .map_err(String::from)
    }
    fn http_range(
        &mut self,
        url: &str,
        doc: &str,
        range: orbita_ui::system::HttpRange,
        anonymous: bool,
    ) -> Result<u64, String> {
        self.online()?
            .stack
            .fetch_range(url, doc, None, range, anonymous)
            .map_err(String::from)
    }
    fn http_post(&mut self, url: &str, doc: &str, body: HttpPost) -> Result<u64, String> {
        self.online()?
            .stack
            .fetch_post(url, doc, None, body)
            .map_err(String::from)
    }
    fn http_poll(&mut self, id: u64) -> Result<HttpProgress, String> {
        self.online()?.progress(id)
    }
    fn http_cancel(&mut self, id: u64) {
        if let Some(link) = &mut self.net {
            link.stack.fetch_cancel(id);
        }
    }

    fn exec(&mut self, s: &str) -> ExecOutput {
        self.local.exec(s)
    }
    fn exec_at(&mut self, cwd: &mut String, s: &str) -> ExecOutput {
        self.local.exec_at(cwd, s)
    }
    fn cwd(&self) -> String {
        self.local.cwd()
    }
    fn ui_action(&mut self) -> Option<(String, Vec<String>)> {
        self.local.ui_action()
    }
    fn fs_revision(&self) -> Option<u64> {
        self.local.fs_revision()
    }
    fn file_stamp(&self, path: &str) -> Option<(u64, u64)> {
        self.local.file_stamp(path)
    }
    fn file_snapshot(&self, path: &str) -> Option<orbita_ui::system::FileSnapshot> {
        self.local.file_snapshot(path)
    }
    fn share_snapshot(&self, path: &str) -> Option<orbita_ui::system::FileSnapshot> {
        self.local.share_snapshot(path)
    }
    fn copy_file_chunk(
        &self,
        path: &str,
        snapshot: orbita_ui::system::FileSnapshot,
        dest: &mut Vec<u8>,
        maximum: usize,
    ) -> bool {
        self.local.copy_file_chunk(path, snapshot, dest, maximum)
    }
    fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, String> {
        self.local.list_dir(path)
    }
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
        self.local.read_file(path)
    }
    fn read_optional(&mut self, path: &str, limit: usize) -> Result<Option<Vec<u8>>, String> {
        self.local.read_optional(path, limit)
    }
    fn read_limited(&mut self, path: &str, limit: usize) -> Option<Vec<u8>> {
        self.local.read_limited(path, limit)
    }
    fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.local.write_file(path, bytes)
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        self.local.remove(path)
    }
    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        self.local.mkdir(path)
    }
    fn disk_usage(&mut self) -> (u64, u64) {
        self.local.disk_usage()
    }
    fn java_snapshot(
        &mut self,
        format: orbita_jvm::Format,
        path: &str,
    ) -> Result<orbita_jvm::Task, orbita_jvm::Error> {
        self.local.java_snapshot(format, path)
    }
    fn java_task(
        &mut self,
        cwd: &str,
        line: &str,
    ) -> Option<Result<orbita_jvm::Task, orbita_jvm::Error>> {
        self.local.java_task(cwd, line)
    }
    fn compat_snapshot(&mut self, path: &str) -> Result<orbita_compat::Task, orbita_compat::Error> {
        self.local.compat_snapshot(path)
    }
    fn compat_task(
        &mut self,
        cwd: &str,
        line: &str,
    ) -> Option<Result<orbita_compat::Invocation, orbita_compat::Error>> {
        self.local.compat_task(cwd, line)
    }
    fn compat_save(
        &mut self,
        target: orbita_compat::Destination,
        text: &str,
    ) -> Result<(), orbita_compat::Error> {
        self.local.compat_save(target, text)
    }
    fn program_status(&mut self, status: u32) {
        self.local.program_status(status)
    }
    fn android_catalog(&mut self) -> Result<Vec<String>, orbita_apk::Error> {
        self.local.android_catalog()
    }
    fn android_shortcut(&mut self, id: &str, tag: &str) -> Result<orbita_apk::Shortcut, orbita_apk::Error> {
        self.local.android_shortcut(id, tag)
    }
    fn android_metadata(&mut self, path: &str) -> Result<(orbita_apk::Info, usize), orbita_apk::Error> {
        self.local.android_metadata(path)
    }
    fn android_snapshot(&mut self, path: &str) -> Result<Arc<Vec<u8>>, orbita_apk::Error> {
        self.local.android_snapshot(path)
    }
    fn android_apply(
        &mut self,
        op: orbita_apk::Operation,
        p: &orbita_apk::Package,
    ) -> Result<(), orbita_apk::Error> {
        self.local.android_apply(op, p)
    }
    fn android_preferences(
        &mut self,
        package: &orbita_apk::Package,
    ) -> Result<orbita_apk::Preferences, orbita_apk::Error> {
        self.local.android_preferences(package)
    }
    fn android_save(&mut self, activity: &mut orbita_apk::Activity) -> Result<(), orbita_apk::Error> {
        self.local.android_save(activity)
    }
}
