//! File operations are executed by the Explorer worker. Only accepted
//! single-component names are joined to a path owned by the window.
use super::{AppCx, DirEntry, ExplorerApp, Notice, Status, Tags, join_path, parent_path};
use alloc::{format, string::String, vec::Vec};
use orbita_sdk::view::workspace::{files, split};

fn valid_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains('/') && !name.chars().any(char::is_control)
}

fn listing(path: &str, response: &str) -> Option<(Vec<DirEntry>, Tags)> {
    let mut entries = Vec::new();
    let mut index = String::new();
    for row in response.lines() {
        let mut fields = row.splitn(3, '\t');
        let bits: u8 = fields.next()?.parse().ok()?;
        let size = fields.next()?.parse().ok()?;
        let name = fields.next()?;
        if bits > 7 || !valid_name(name) { return None; }
        if bits & 2 != 0 { index.push_str(&format!("work\t{}\n", join_path(path, name))); }
        if bits & 4 != 0 { index.push_str(&format!("archive\t{}\n", join_path(path, name))); }
        entries.push(DirEntry { is_dir: bits & 1 != 0, name: String::from(name), size });
    }
    Some((entries, Tags::decode(index.as_bytes())))
}

impl ExplorerApp {
    pub(crate) fn post_move(&mut self, plan: &orbita_sdk::view::workspace::transfer::Move) -> Option<bool> {
        self.remote.as_mut().map(|r| r.post(plan.request()))
    }

    pub(crate) fn refresh_move(&mut self, plan: &orbita_sdk::view::workspace::transfer::Move,
        moved: bool, sys: &mut dyn crate::system::SystemPort) {
        let relocated = moved.then(|| plan.relocated(&self.path)).flatten();
        if moved {
            for path in self.back.iter_mut().chain(&mut self.forward) {
                if let Some(new) = plan.relocated(path) { *path = new; }
            }
        }
        if let Some(new) = relocated {
            self.path = new;
        } else if self.path == plan.target() {
            if moved { self.select_after_refresh = plan.names().first().cloned(); }
        } else if self.path != plan.source() { return; }
        self.reload(sys);
    }

    pub(super) fn list_operation(&self) -> &'static str {
        match self.tag {
            Some(super::Tag::Work) => "list-work",
            Some(super::Tag::Archive) => "list-archive",
            None => "list",
        }
    }

    pub(super) fn send_operation(&mut self, op: &str, path: &str, cx: &mut AppCx) {
        if !self.remote.as_mut().is_some_and(|r| r.post(format!("{op}\n{path}"))) {
            cx.notify(Notice::new("Проводник", "Очередь занята", Status::Warning));
        }
    }

    pub(super) fn apply_reply(&mut self, cx: &mut AppCx, request: &str, response: &str) {
        let (op, path) = split(request);
        let (kind, data) = split(response);
        if op == "move" {
            if let Some(plan) = orbita_sdk::view::workspace::transfer::Move::parse(path) {
                let status = ["moved", "untagged", "partial", "conflict"].into_iter()
                    .find(|s| *s == response).unwrap_or("failed");
                cx.requests.push(super::Request::Moved(plan, status));
            }
            return;
        }
        if op == "thumbnail" {
            let Some(i) = self.reading else { return };
            let Some(entry) = self.entries.get(i) else { return };
            if join_path(&self.path, &entry.name) != path { return; }
            self.reading = None;
            let bitmap = (kind == "rgb").then(|| files::pixels(data)).flatten().and_then(|rgb| {
                use crate::gfx::bitmap::{BitmapWallpaper, crc32};
                let image = BitmapWallpaper::from_rgb24(files::WIDTH as u64, files::HEIGHT as u64, &rgb)?;
                Some((crc32(&rgb) as usize, alloc::sync::Arc::new(image)))
            });
            self.thumbnails[i] = super::Thumbnail::Cached(bitmap);
            return;
        }
        if op == "open" {
            if kind != "viewer" || data != files::viewer(path) { return; }
            let path = String::from(path);
            use super::{Request, AppKind};
            match data {
                "images" => cx.requests.push(Request::OpenImage(path)),
                "video" => super::launch_video(path, cx.requests),
                "editor" => cx.requests.push(Request::Open(AppKind::Editor, Some(path))),
                _ => {}
            }
            return;
        }
        if matches!(op, "list" | "list-work" | "list-archive" | "visit") {
            if op != "visit" && (path != self.path || op != self.list_operation()) { return; }
            let result = (kind == "entries").then(|| listing(path, data)).flatten();
            let error = if kind == "error" { data } else { "invalid folder listing" };
            if op == "visit" && !self.finish_visit(path, result.is_none().then_some(error), cx) {
                return;
            }
            match result {
                Some((entries, tags)) => {
                    self.tags = tags;
                    self.apply_listing(cx.sys, Ok(entries));
                }
                None => self.apply_listing(cx.sys, Err(String::from(error))),
            }
            return;
        }
        match (op, kind) {
            ("file" | "folder", "created") if valid_name(data) && self.path == path => {
                self.select_after_refresh = Some(String::from(data));
            }
            ("delete", "deleted") if parent_path(path) == self.path => {
                cx.notify(Notice::new("Удалено", path, Status::Success));
            }
            ("work" | "archive", "refresh") if parent_path(path) == self.path => {}
            (_, "error") => {
                cx.notify(Notice::new("Проводник", data, Status::Danger));
                return;
            }
            _ => return,
        }
        self.reload(cx.sys);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn untrusted_worker_cannot_escape_the_visible_folder() {
        for body in ["0\t3\t../a", "0\t0\t..", "0\t0\t/a", "2\t0\ta\tb", "8\t1\ta"] {
            assert!(listing("/user", body).is_none());
        }
        let (files, tags) = listing("/user", "7\t0\tПапка\n0\t42\tmovie.MJPEG\n").unwrap();
        assert!(tags.has(super::super::Tag::Work, "/user/Папка"));
        assert!(tags.has(super::super::Tag::Archive, "/user/Папка"));
        assert!(files[0].is_dir);
        assert!(super::super::video_path(&files[1].name));
        assert!(!super::super::video_path("movie.avi.txt"));
        assert_eq!(files[1].size, 42);
    }
}
