//! Board-facing system services. The native shell owns the RAM volume and
//! executes the same local commands and bounded interpreters as the desktop.
use super::{
    accounts::{Authority, Identity, Record},
    network::{self, Link},
    peripherals::Peripherals,
    storage::Storage,
};
use alloc::{format, string::String, sync::Arc, vec::Vec};
use orbita_net::resolver::FetchDns;
use orbita_ui::system::{
    DirEntry, EthernetInfo, ExecOutput, HttpPost, HttpProgress, ShellPort, SysInfo, SystemPort,
    WallClock,
};

pub struct Services {
    #[cfg(feature = "test-android-bootstrap")]
    pub(super) apk_probe: orbita_apk::storage::ProbeSession,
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
            .ok_or_else(|| String::from(orbita_net::resolver::NO_ADAPTER))
    }

    fn online_dns(&mut self) -> Result<(&mut Link, FetchDns), String> {
        let path = "/etc/resolv.conf";
        let fs = &mut self.local.fs;
        let dns = fs.stat_path(path).ok()
            .filter(|entry| entry.size_bytes <= FetchDns::MAX_FILE_BYTES as u64)
            .and_then(|_| fs.read_file_path(path).ok())
            .map(|bytes| FetchDns::from_resolv_conf(&bytes))
            .unwrap_or_default();
        Ok((self.online()?, dns))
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
    fn vibrate(
        &mut self,
        ms: u64,
        device: orbita_mobile::haptics::Device,
        action: orbita_mobile::haptics::Action,
    ) -> bool {
        self.peripherals.as_mut().is_some_and(|p| p.vibrate(ms, device, action))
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
    fn android_network(&self) -> Option<orbita_apk::Network> {
        match self.net.as_ref()?.stack.default_transport()? {
            orbita_net::InterfaceKind::Ethernet => Some(orbita_apk::Network::Ethernet),
            orbita_net::InterfaceKind::Tunnel => Some(orbita_apk::Network::Vpn),
            orbita_net::InterfaceKind::Loopback => None,
        }
    }
    fn http_resource_slots(&self) -> usize {
        self.net.as_ref().map_or(1, |link| {
            link.stack.fetch_resource_slots()
        })
    }

    fn http_downloading(&self, ticket: u64) -> bool {
        self.net.as_ref().is_some_and(|link| link.stack.fetch_downloading(ticket))
    }

    fn wss_open(
        &mut self, url: &str, document: &str, client: orbita_ui::system::HttpClient,
        protocols: &[String],
    ) -> Result<u64, String> {
        let (link, dns) = self.online_dns()?;
        link.stack.wss_open(url, document, client, protocols, dns).map_err(String::from)
    }

    fn wss_send(&mut self, ticket: u64, message: orbita_ui::system::WebSocketSend<'_>) -> Result<(), String> {
        self.online()?.stack.wss_send(ticket, message).map_err(String::from)
    }

    fn wss_poll(&mut self, ticket: u64) -> Result<Option<orbita_ui::system::WebSocketEvent>, String> {
        self.online()?.stack.wss_poll(ticket).map_err(String::from)
    }

    fn wss_cancel(&mut self, ticket: u64) {
        if let Some(link) = &mut self.net {
            link.stack.wss_cancel(ticket);
        }
    }

    fn http_browser(
        &mut self,
        url: &str,
        client: orbita_ui::system::HttpClient,
        request: orbita_ui::system::HttpRequest<'_>,
    ) -> Result<u64, String> {
        let (link, dns) = self.online_dns()?;
        link.stack
            .fetch_browser(url, client, request, dns)
            .map_err(String::from)
    }

    fn http_start(&mut self, url: &str) -> Result<u64, String> {
        let (link, dns) = self.online_dns()?;
        link.stack
            .fetch_start(url, dns)
            .map_err(String::from)
    }
    fn http_measure(&mut self, url: &str) -> Result<u64, String> {
        let (link, dns) = self.online_dns()?;
        link.stack.fetch_measure(url, dns).map_err(String::from)
    }
    fn http_measure_poll(&mut self, id: u64) -> Result<orbita_ui::system::MeasureProgress, String> {
        self.online()?.stack.fetch_measure_poll(id).map_err(String::from)
    }
    fn http_resource(&mut self, url: &str, doc: &str) -> Result<u64, String> {
        let (link, dns) = self.online_dns()?;
        link.stack
            .fetch_resource(url, doc, dns)
            .map_err(String::from)
    }
    fn http_asset(&mut self, url: &str, doc: &str, group: u64) -> Result<u64, String> {
        let (link, dns) = self.online_dns()?;
        link.stack
            .fetch_asset(url, doc, dns, group)
            .map_err(String::from)
    }
    fn http_close_assets(&mut self, group: u64) {
        if let Some(link) = &mut self.net {
            link.stack.fetch_close_assets(group);
        }
    }
    fn http_anonymous(&mut self, url: &str, doc: &str) -> Result<u64, String> {
        let (link, dns) = self.online_dns()?;
        link.stack
            .fetch_anonymous(url, doc, dns)
            .map_err(String::from)
    }
    fn http_range(
        &mut self,
        url: &str,
        doc: &str,
        range: orbita_ui::system::HttpRange,
        anonymous: bool,
    ) -> Result<u64, String> {
        let (link, dns) = self.online_dns()?;
        link.stack
            .fetch_range(url, doc, dns, range, anonymous)
            .map_err(String::from)
    }
    fn http_post(&mut self, url: &str, doc: &str, body: HttpPost) -> Result<u64, String> {
        let (link, dns) = self.online_dns()?;
        link.stack
            .fetch_post(url, doc, dns, body)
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
    #[cfg(feature = "test-android-bootstrap")]
    fn exec_session(&mut self, cwd: &mut String, line: &str, settings: &mut orbita_ui::shell::Settings) -> ExecOutput {
        if !line.starts_with("apk-prologue ") {
            return self.exec_at(cwd, line);
        }
        let uid = self.local.env.login_uid().unwrap_or(1000);
        if let Some(storage) = &self.storage {
            storage.probe_disk("before");
        }
        let (status, report) = orbita_apk::storage::probe_command_with_zone(
            &mut self.apk_probe, &mut self.local.fs, uid, cwd, line, settings.android_time_zone(),
        );
        if let Some(storage) = &self.storage {
            storage.probe_disk("after");
        }
        self.local.env.set_last_status(status);
        let lines: Vec<String> = report.lines().map(String::from).collect();
        for row in &lines { log!("{row}"); }
        ExecOutput { status, lines, clear: false }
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
    fn write_new(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), String> {
        self.local.write_new(path, bytes)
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
    fn compat_review(&mut self, path: &str) -> Result<orbita_compat::Review, orbita_compat::Error> {
        self.local.compat_review(path)
    }
    fn compat_catalog(&mut self) -> Result<Vec<String>, orbita_compat::Error> {
        self.local.compat_catalog()
    }
    fn compat_apply(&mut self, change: &orbita_compat::Portable) -> Result<(), orbita_compat::Error> {
        self.local.compat_apply(change)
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
    fn android_uptime_ms(&self) -> Option<u64> {
        super::time::android_ns(orbita_apk::native::Clock::Awake).map(|ns| ns / 1_000_000)
    }
    fn android_catalog(&mut self) -> Result<Vec<String>, orbita_apk::Error> {
        self.local.android_catalog()
    }
    fn android_shortcut(&mut self, id: &str, tag: &str) -> Result<orbita_apk::Shortcut, orbita_apk::Error> {
        self.local.android_shortcut(id, tag)
    }
    fn android_preview(&mut self, path: &str) -> Result<orbita_apk::Preview, orbita_apk::Error> {
        #[cfg(feature = "test-android-bootstrap")]
        let lookup = self.android_uptime_ms();
        let result = self.local.android_preview(path);
        #[cfg(feature = "test-android-bootstrap")]
        if let Ok(card) = &result {
            log!("APK input lookup start={:?} end={:?} size={}", lookup, self.android_uptime_ms(), card.size());
        }
        result
    }
    fn android_stream_catalog(&mut self) -> Result<Vec<String>, orbita_apk::Error> {
        self.local.android_stream_catalog()
    }
    fn android_stream_review(
        &mut self, path: &str, preview: &mut orbita_apk::Preview,
    ) -> Result<Option<orbita_apk::storage::StreamReview>, orbita_apk::Error> {
        let result = self.local.android_stream_review(path, preview);
        #[cfg(feature = "test-android-bootstrap")]
        if matches!(&result, Ok(Some(_))) {
            log!("APK input verified ms={:?}", self.android_uptime_ms());
        }
        result
    }
    fn android_stream_apply(
        &mut self, review: &mut orbita_apk::storage::StreamReview,
        action: orbita_apk::storage::StreamAction, started_ms: Option<u64>,
        zone: orbita_apk::TimeZone,
    ) -> Result<Option<orbita_apk::storage::StreamStop>, orbita_apk::Error> {
        let result = self.local.android_stream_apply(review, action, started_ms, zone);
        #[cfg(feature = "test-android-bootstrap")]
        {
            let elapsed = started_ms.zip(self.android_uptime_ms()).and_then(|(a, b)| b.checked_sub(a));
            if matches!(action, orbita_apk::storage::StreamAction::Install)
                && matches!(&result, Ok(None)) && let Some(io) = review.installed_reads()
            {
                log!("APK input linked source_calls={} source_bytes={} page_calls={} page_bytes={} selected={}",
                    io.verification_calls, io.verification_bytes, io.page_calls, io.page_bytes, io.selected_bytes);
            }
            log!("APK stream {action:?} elapsed_ms={elapsed:?} result={result:?}");
        }
        result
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
