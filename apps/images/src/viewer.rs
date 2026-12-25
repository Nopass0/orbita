//! Image viewport in source pixels. Crop the original on every zoom so
//! repeated actions cannot magnify a previous downsampled frame.
use crate::scale::{self, Region};
use image::{DynamicImage, GenericImageView};
use orbita_sdk::view::media::{MAX_HEIGHT, MAX_PICTURE_WIDTH};

pub(super) const USAGE: &str =
    "images [--zoom 1|2|4|8|16] [--center X% Y%] [--] [file] or images --compact [file]";
pub(super) const ACTIONS: &[&str] = &[
    "images.toggle", "images.in", "images.out", "images.fit",
    "images.left", "images.right", "images.up", "images.down", "images.folder", "images.rotate",
];

pub(super) struct Launch {
    pub path: String,
    zoom: u32,
    center: (u32, u32),
}

impl Launch {
    pub fn parse(mut args: impl Iterator<Item=String>) -> Option<Self> {
        let mut path = None;
        let mut center = (50, 50);
        let mut zoom = 1;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--zoom" => {
                    zoom = args.next()?.parse().ok()?;
                    if !matches!(zoom, 1|2|4|8|16) { return None; }
                }
                "--center" => {
                    let percent = |v: String| -> Option<u32> {
                        let n = v.strip_suffix('%').unwrap_or(&v).parse().ok()?;
                        (n <= 100).then_some(n)
                    };
                    center = (percent(args.next()?)?, percent(args.next()?)?);
                }
                "--" if path.is_none() => {
                    path = Some(args.next()?);
                    if args.next().is_some() { return None; }
                }
                _ if path.is_some() || arg.starts_with('-') => return None,
                _ => path = Some(arg),
            }
        }
        let path = path.unwrap_or_else(|| "/home/user/Alpine.png".into());
        (!path.is_empty()).then_some(Self {path, zoom, center})
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct View {
    pub source: Region,
    pub zoom: u32,
}

impl View {
    fn centered((w,h): (u32,u32), zoom: u32, (cx,cy): (u32,u32)) -> Self {
        let (sw,sh) = (w.div_ceil(zoom), h.div_ceil(zoom));
        // Centers are expressed in half pixels to preserve odd dimensions.
        let x = (cx.saturating_sub(sw) / 2).min(w-sw);
        let y = (cy.saturating_sub(sh) / 2).min(h-sh);
        Self {source: Region{x,y,w:sw,h:sh}, zoom}
    }

    fn change(self, size: (u32,u32), action: &str) -> Self {
        let (w,h) = size;
        let mut rect = self.source;
        let step_x = rect.w.div_ceil(2);
        let step_y = rect.h.div_ceil(2);
        match action {
            "images.left" => rect.x = rect.x.saturating_sub(step_x),
            "images.right" => rect.x = (rect.x + step_x).min(w - rect.w),
            "images.up" => rect.y = rect.y.saturating_sub(step_y),
            "images.down" => rect.y = (rect.y + step_y).min(h - rect.h),
            _ => {
                let scale = match action {
                    "images.toggle" if self.zoom == 1 => 2,
                    "images.toggle" | "images.fit" => 1,
                    "images.in" => (self.zoom * 2).min(16),
                    "images.out" => (self.zoom / 2).max(1),
                    _ => return self,
                };
                let center = (rect.x * 2 + rect.w, rect.y * 2 + rect.h);
                return Self::centered(size, scale, center);
            }
        }
        Self {source:rect, ..self}
    }

    pub fn output(self) -> (u32,u32) {
        let (w,h) = (self.source.w, self.source.h);
        let (mw,mh) = (MAX_PICTURE_WIDTH, MAX_HEIGHT);
        if w <= mw && h <= mh { (w,h) }
        else if w * mh >= h * mw { (mw, ((h * mw + w/2) / w).max(1)) }
        else { (((w * mh + h/2) / h).max(1), mh) }
    }
}

pub(super) struct Photo {
    original: DynamicImage,
    scratch: Vec<u8>,
    pub view: View,
    turns: u8,
}

impl Photo {
    pub fn new(original: DynamicImage, launch: &Launch) -> Option<Self> {
        let (w,h) = original.dimensions();
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) { return None; }
        let (x,y) = launch.center;
        let view = View::centered((w,h), launch.zoom, ((w*x + 25)/50, (h*y + 25)/50));
        Some(Self {original, scratch:Vec::new(), view, turns: 0})
    }

    pub fn dimensions(&self) -> (u32,u32) {
        let (w,h) = self.original.dimensions();
        if self.turns & 1 == 0 { (w,h) } else { (h,w) }
    }

    // Commit a change only after the desktop accepts the complete surface.
    pub fn update(&mut self, action: Option<&str>, present: impl FnOnce(&[u8],u32,u32)->bool) -> bool {
        let mut turns = self.turns;
        let next = if action == Some("images.rotate") {
            let old = self.view.source;
            turns = (turns + 1) & 3;
            View {
                source: Region {
                    x: self.dimensions().1 - old.y - old.h,
                    y: old.x, w: old.h, h: old.w,
                },
                ..self.view
            }
        } else if let Some(command) = action {
            let view = self.view.change(self.dimensions(), command);
            if view == self.view { return true; }
            view
        } else { self.view };
        let (w,h) = next.output();
        let pixels = if turns == 0 {
            scale::rgb(&self.original, next.source, (w,h), &mut self.scratch)
        } else {
            scale::oriented(&self.original, next.source, (w,h), &mut self.scratch, turns)
        };
        let Some(pixels) = pixels else {
            return false;
        };
        if !present(pixels, w, h) { return false; }
        self.view = next;
        self.turns = turns;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_survives_four_quarter_turns_and_aborted_submissions() {
        let image = image::RgbImage::from_fn(3, 2, |x,y| image::Rgb([(1+x+3*y) as u8,0,0]));
        let mut photo = Photo::new(DynamicImage::ImageRgb8(image), &parse(&[]).unwrap()).unwrap();
        assert!(!photo.update(Some("images.rotate"), |_,_,_| false));
        assert_eq!(photo.dimensions(), (3,2));
        for expected in [[4,1,5,2,6,3], [6,5,4,3,2,1], [3,6,2,5,1,4], [1,2,3,4,5,6]] {
            assert!(photo.update(Some("images.rotate"), |p,_,_| {
                p.chunks_exact(3).map(|c| c[0]).eq(expected)
            }));
        }
        assert_eq!(photo.dimensions(), (3,2));
    }

    fn parse(args: &[&str]) -> Option<Launch> {
        Launch::parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn launch_validates_zoom_paths_and_normalized_coordinates() {
        let opts = parse(&["--zoom","4","--center","100%","0","/home/user/Моё фото.jpg"]).unwrap();
        assert_eq!(opts.path, "/home/user/Моё фото.jpg");
        let image = Photo::new(DynamicImage::new_luma8(1280,720), &opts).unwrap();
        assert_eq!(image.view.source, Region{x:960, y:0, w:320, h:180});
        assert_eq!(parse(&["--","--photo.jpg"]).unwrap().path, "--photo.jpg");
        for invalid in [&["--zoom","0"][..],&["--zoom","3"],&["--zoom","32"],
                        &["--center","5"], &["--center","101","0"], &["--unknown"],
                        &["--"], &["a","b"], &[""]] {
            assert!(parse(invalid).is_none());
        }
    }

    #[test]
    fn odd_crops_pan_to_the_edges_and_reset_to_the_original_extent() {
        let size = (8191, 117);
        let mut v = View::centered(size, 1, size);
        let fitted = v;
        assert_eq!(v.output(), (1280, 18));
        for _ in 0..20 {
            v = v.change(size, "images.in").change(size, "images.right").change(size, "images.down");
        }
        assert_eq!(v.zoom, 16);
        assert_eq!(v.source, Region{x:7679,y:109,w:512,h:8});
        for _ in 0..40 {
            v = v.change(size,"images.left").change(size,"images.up");
        }
        assert_eq!((v.source.x,v.source.y), (0,0));
        assert_eq!(v.change(size,"images.fit"), fitted);
        assert_eq!(v.change(size,"images.toggle"), fitted);
        assert_eq!(fitted.change(size,"images.out"), fitted);
    }

    #[test]
    fn zoom_resamples_the_original_and_a_rejected_surface_keeps_the_last_view() {
        let input = image::RgbImage::from_fn(2560,1440, |x,_| image::Rgb([(x%2*255) as u8;3]));
        let mut photo = Photo::new(input.into(), &parse(&[]).unwrap()).unwrap();
        assert!(photo.update(None, |rgb,w,h| (w,h) == (1280,720) && rgb.iter().all(|&v|v==128)));
        let before = photo.view;
        assert!(!photo.update(Some("images.in"), |_,_,_|false));
        assert_eq!(photo.view, before);
        assert!(photo.update(Some("images.toggle"), |rgb,w,h| {
            (w,h) == (1280,720) && rgb[..6] == [0,0,0,255,255,255]
        }));
        assert_eq!(photo.view.zoom, 2);
        assert!(photo.update(Some("images.fit"), |rgb,_,_|rgb.iter().all(|&v|v==128)));
        assert_eq!(photo.view, before);
        assert!(photo.update(Some("images.fit"), |_,_,_|panic!("redundant upload")));
    }
}
