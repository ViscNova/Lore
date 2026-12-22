//! Looking for a picture on the screen, for the step that clicks one.
//!
//! The picture is a snip of the player's own screen, kept in the macro itself as the text of a PNG file. A game
//! does not draw a button the same way twice: it glows under the pointer, sparkles, and lets the world show
//! through. So the picture is looked for by its shapes, by how its light and dark parts lie, whatever their
//! colour or brightness: a button is still found lit up, and a flat patch of its colour is not taken for it.

use crate::lang::tr;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// The most a picture can be across or down, in pixels: a button or an icon, not a screenful.
pub const SIDE: usize = 400;
/// How alike a place on screen and the picture have to be, of 1, to be the picture. Sparkles over a button and
/// the world showing through it bring it down to 0.8 or so; another word in the same lettering came to 0.36 at
/// most when this was set.
const SAME: f32 = 0.65;
/// How alike a place has to look from afar to be worth a close look, and how many places get one.
const ROUGH: f32 = 0.3;
const TRIES: usize = 24;

/// How light each pixel is, 0 to 255, row by row from the top.
pub struct Grey {
    width: usize,
    height: usize,
    light: Vec<u8>,
}

impl Grey {
    /// From pixels of four bytes each, with red, green and blue at the places `rgb` gives.
    fn of(width: usize, height: usize, pixels: &[u8], rgb: [usize; 3]) -> Grey {
        let light = |p: &[u8; 4]| ((p[rgb[0]] as u32 * 77 + p[rgb[1]] as u32 * 150 + p[rgb[2]] as u32 * 29) >> 8) as u8;
        Grey { width, height, light: pixels.as_chunks::<4>().0.iter().map(light).collect() }
    }

    /// This picture `by` times smaller each way: each pixel the mean of a square of them.
    fn shrunk(&self, by: usize) -> Grey {
        let (width, height) = (self.width / by, self.height / by);
        let mean = |x: usize, y: usize| {
            let rows = (0..by).map(|row| self.light[(y * by + row) * self.width + x * by..][..by].iter().map(|l| *l as u32).sum::<u32>());
            (rows.sum::<u32>() / (by * by) as u32) as u8
        };
        Grey { width, height, light: (0..height).flat_map(|y| (0..width).map(move |x| mean(x, y))).collect() }
    }

    /// How alike `shape` and what is here at `x`, `y` are: 1 for the same light and dark in the same places, however
    /// bright the whole, 0 for nothing in common or a flat patch.
    fn alike(&self, x: usize, y: usize, shape: &Shape) -> f32 {
        let (mut sum, mut squares, mut both) = (0u64, 0u64, 0u64);
        for row in 0..shape.grey.height {
            let there = &self.light[(y + row) * self.width + x..][..shape.grey.width];
            let mine = &shape.grey.light[row * shape.grey.width..][..shape.grey.width];
            // A row's sums fit in 32 bits, which keeps this loop quick.
            let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
            for (p, q) in there.iter().zip(mine) {
                let (p, q) = (*p as u32, *q as u32);
                a += p;
                b += p * p;
                c += p * q;
            }
            sum += a as u64;
            squares += b as u64;
            both += c as u64;
        }
        let n = (shape.grey.width * shape.grey.height) as f64;
        let spread = n * squares as f64 - (sum as f64).powi(2);
        if spread < n * n * FLAT {
            return 0.0;
        }
        ((n * both as f64 - sum as f64 * shape.sum) / (spread * shape.spread).sqrt()) as f32
    }
}

/// Below this much difference between its light and dark parts (their variance), a patch counts as flat.
const FLAT: f64 = 16.0;

/// A picture's greys with the sums `alike` needs of them.
struct Shape {
    grey: Grey,
    sum: f64,
    /// The pixel count squared times the variance.
    spread: f64,
}

impl Shape {
    fn of(grey: Grey) -> Shape {
        let n = grey.light.len() as f64;
        let sum: f64 = grey.light.iter().map(|l| *l as f64).sum();
        let squares: f64 = grey.light.iter().map(|l| (*l as f64).powi(2)).sum();
        Shape { grey, sum, spread: n * squares - sum * sum }
    }
}

/// The picture a step clicks.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// Red, green, blue and alpha, for drawing it in the window.
    pub rgba: Vec<u8>,
    whole: Shape,
    /// The same `by` times smaller, which is what the whole screen is gone over with.
    small: Shape,
    by: usize,
}

impl Picture {
    /// The picture in a step's text.
    pub fn read(text: &str) -> Result<Picture, String> {
        let png = STANDARD.decode(text).map_err(|_| tr!("the image is not one Lore can read").to_owned())?;
        Picture::decode(&png)
    }

    fn decode(png: &[u8]) -> Result<Picture, String> {
        let image =
            image::load_from_memory_with_format(png, image::ImageFormat::Png).map_err(|_| tr!("the image is not a PNG file Lore can read"))?;
        Picture::of(image.width() as usize, image.height() as usize, image.into_rgba8().into_raw())
    }

    fn of(width: usize, height: usize, rgba: Vec<u8>) -> Result<Picture, String> {
        if width < 4 || height < 4 || width > SIDE || height > SIDE {
            return Err(tr!("the image has to be 4 to {most} pixels each way, and this one is {width} by {height}", most = SIDE, width, height));
        }
        let whole = Shape::of(Grey::of(width, height, &rgba, [0, 1, 2]));
        let n = (width * height) as f64;
        if whole.spread < n * n * FLAT * 4.0 {
            return Err(tr!("the image is too plain to tell from the rest of the screen: snip something with a shape or lettering in it").into());
        }
        // Small enough that going over a whole screen takes a few hundredths of a second, and no smaller, so what
        // is left of it still has a shape.
        let by = ((n / 30.0).powf(0.25).ceil() as usize).clamp(1, (width.min(height) / 6).max(1));
        let small = Shape::of(whole.grey.shrunk(by));
        Ok(Picture { width, height, rgba, whole, small, by })
    }

    /// The middle of where this picture is in `screen`, if it is there.
    pub fn find(&self, screen: &Grey) -> Option<(usize, usize)> {
        self.best(screen).filter(|best| best.0 >= SAME).map(|(_, x, y)| (x, y))
    }

    /// The place in `screen` most like this picture: how alike, and its middle. None if nowhere comes near.
    fn best(&self, screen: &Grey) -> Option<(f32, usize, usize)> {
        if self.width > screen.width || self.height > screen.height {
            return None;
        }
        // From afar first: every place on a screen as much smaller as the small picture is.
        let far = screen.shrunk(self.by);
        let (across, down) = (far.width - self.small.grey.width, far.height - self.small.grey.height);
        let places = (0..=down).flat_map(|y| (0..=across).map(move |x| (x, y)));
        let mut rough: Vec<(f32, usize, usize)> =
            places.map(|(x, y)| (far.alike(x, y, &self.small), x, y)).filter(|place| place.0 >= ROUGH).collect();
        rough.sort_by(|a, b| b.0.total_cmp(&a.0));
        // The likeliest few that are not each other's neighbours get a close look, a pixel at a time around them.
        let mut tried: Vec<(usize, usize)> = Vec::new();
        let mut best: Option<(f32, usize, usize)> = None;
        for (_, x, y) in rough {
            if tried.iter().any(|(tx, ty)| tx.abs_diff(x) <= 2 && ty.abs_diff(y) <= 2) {
                continue;
            }
            tried.push((x, y));
            let near = |at: usize, most: usize| (at * self.by).saturating_sub(self.by)..=(at * self.by + self.by).min(most);
            for close_y in near(y, screen.height - self.height) {
                for close_x in near(x, screen.width - self.width) {
                    let alike = screen.alike(close_x, close_y, &self.whole);
                    if best.is_none_or(|best| alike > best.0) {
                        best = Some((alike, close_x + self.width / 2, close_y + self.height / 2));
                    }
                }
            }
            // The same picture can be on screen twice, one of them fainter: every likely place is looked at, and
            // the best of them taken.
            if tried.len() == TRIES {
                break;
            }
        }
        best
    }
}

/// The text a step keeps for the picture in a PNG file's bytes.
pub fn text(png: &[u8]) -> Result<String, String> {
    Picture::decode(png).map(|_| STANDARD.encode(png))
}

/// The inside of the window in front as it shows now, which is the game's while a macro runs, and where its top
/// left corner is on the screen. Nothing outside the game is taken for the picture. None where Lore cannot see it.
// shortcut: only what is on the main screen, so a game on another screen is never found; take in every screen if players ask.
#[cfg(windows)]
pub fn game() -> Option<(Grey, usize, usize)> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
    }
    let [x, y, wide, tall] = frame()?;
    // The part of it that is on the main screen.
    let (left, top) = (x.max(0), y.max(0));
    let (right, bottom) = unsafe { ((x + wide).min(GetSystemMetrics(0)), (y + tall).min(GetSystemMetrics(1))) };
    let (width, height) = (right - left, bottom - top);
    let bgra = grab(left, top, width, height)?;
    Some((Grey::of(width as usize, height as usize, &bgra, [2, 1, 0]), left as usize, top as usize))
}

/// What is on the screen in the rectangle from `left`, `top` that is `width` by `height`, as blue, green, red and
/// a spare byte for each pixel, row by row from the top. None if it is empty or Windows will not hand it over.
#[cfg(windows)]
pub fn grab(left: i32, top: i32, width: i32, height: i32) -> Option<Vec<u8>> {
    #[repr(C)]
    struct Header {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bits: u16,
        rest: [u32; 6],
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDC(window: isize) -> isize;
        fn ReleaseDC(window: isize, dc: isize) -> i32;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(dc: isize) -> isize;
        fn CreateCompatibleBitmap(dc: isize, width: i32, height: i32) -> isize;
        fn SelectObject(dc: isize, object: isize) -> isize;
        fn BitBlt(to: isize, x: i32, y: i32, width: i32, height: i32, from: isize, from_x: i32, from_y: i32, how: u32) -> i32;
        fn GetDIBits(dc: isize, bitmap: isize, start: u32, lines: u32, bits: *mut u8, header: *mut Header, usage: u32) -> i32;
        fn DeleteObject(object: isize) -> i32;
        fn DeleteDC(dc: isize) -> i32;
    }
    const COPY: u32 = 0x00CC_0020;
    if width <= 0 || height <= 0 {
        return None;
    }
    unsafe {
        let shown = GetDC(0);
        let (copy, bitmap) = (CreateCompatibleDC(shown), CreateCompatibleBitmap(shown, width, height));
        let before = SelectObject(copy, bitmap);
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        // A height below zero asks for the rows from the top down.
        let mut header = Header { size: 40, width, height: -height, planes: 1, bits: 32, rest: [0; 6] };
        let copied = BitBlt(copy, 0, 0, width, height, shown, left, top, COPY) != 0;
        SelectObject(copy, before);
        let read = copied && GetDIBits(copy, bitmap, 0, height as u32, bgra.as_mut_ptr(), &mut header, 0) == height;
        DeleteObject(bitmap);
        DeleteDC(copy);
        ReleaseDC(0, shown);
        read.then_some(bgra)
    }
}

#[cfg(not(windows))]
pub fn grab(_left: i32, _top: i32, _width: i32, _height: i32) -> Option<Vec<u8>> {
    None
}

#[cfg(not(windows))]
pub fn game() -> Option<(Grey, usize, usize)> {
    None
}

/// Where the inside of `window` is on the screen: its left, top, width and height. None if it has none.
#[cfg(windows)]
pub fn inside(window: isize) -> Option<[i32; 4]> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetClientRect(window: isize, rect: *mut [i32; 4]) -> i32;
        fn ClientToScreen(window: isize, point: *mut [i32; 2]) -> i32;
    }
    let (mut inside, mut corner) = ([0; 4], [0; 2]);
    let known = window != 0 && unsafe { GetClientRect(window, &mut inside) != 0 && ClientToScreen(window, &mut corner) != 0 };
    (known && inside[2] > 0 && inside[3] > 0).then_some([corner[0], corner[1], inside[2], inside[3]])
}

/// Where the inside of the window in front is on the screen, which is the game's while a macro runs. None where
/// Lore cannot tell windows apart.
pub fn frame() -> Option<[i32; 4]> {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetForegroundWindow() -> isize;
        }
        inside(unsafe { GetForegroundWindow() })
    }
    #[cfg(not(windows))]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen of light and dark blocks a few pixels across, as lettering and buttons are; the same every run.
    fn blocks(width: usize, height: usize, mut seed: u32) -> Vec<u8> {
        let mut next = |below: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % below
        };
        let mut light = vec![40u8; width * height];
        for _ in 0..width * height / 24 {
            let (x, y, w, h, shade) = (next(width), next(height), 3 + next(10), 3 + next(10), next(256) as u8);
            for row in y..(y + h).min(height) {
                light[row * width + x..row * width + (x + w).min(width)].fill(shade);
            }
        }
        light
    }

    fn screen_of(width: usize, light: Vec<u8>) -> Grey {
        Grey { width, height: light.len() / width, light }
    }

    /// The piece of `screen` at `x`, `y`, as a picture snipped from it.
    fn cut(screen: &Grey, x: usize, y: usize, width: usize, height: usize) -> Result<Picture, String> {
        let rows = (y..y + height).flat_map(|row| &screen.light[row * screen.width + x..][..width]);
        Picture::of(width, height, rows.flat_map(|l| [*l, *l, *l, 255]).collect())
    }

    #[test]
    fn a_picture_is_found_where_it_is_and_nowhere_else() {
        let mut screen = screen_of(480, blocks(480, 300, 7));
        // Wherever it lies against the smaller screen it is first looked for on.
        for (x, y, width, height) in [(251, 149, 137, 50), (3, 0, 111, 67), (232, 227, 248, 73), (400, 250, 60, 24), (77, 31, 12, 9)] {
            let button = cut(&screen, x, y, width, height).unwrap();
            assert_eq!(button.find(&screen), Some((x + width / 2, y + height / 2)), "{width} by {height} at {x}, {y}");
        }
        let button = cut(&screen, 251, 149, 137, 50).unwrap();
        // Lit up, as under the pointer, and with sparkles over it, it is still the same button.
        for row in 149..199 {
            for l in &mut screen.light[row * 480 + 251..][..137] {
                *l = (*l as f32 * 0.7) as u8 + 60;
            }
        }
        (0..300).for_each(|n| screen.light[(149 + n * 7 % 50) * 480 + 251 + n * 31 % 137] = 255);
        assert_eq!(button.find(&screen), Some((251 + 68, 149 + 25)));
        // The same button again, fainter, further down: the clearer one is the one found.
        for row in 0..50 {
            for col in 0..137 {
                screen.light[(240 + row) * 480 + 20 + col] =
                    screen.light[(149 + row) * 480 + 251 + col] / 2 + if (row + col) % 3 == 0 { 90 } else { 30 };
            }
        }
        assert_eq!(button.find(&screen), Some((251 + 68, 149 + 25)));
        // Other blocks are not it, and neither is a flat patch.
        assert_eq!(button.find(&screen_of(480, blocks(480, 300, 99))), None);
        assert_eq!(button.find(&screen_of(480, vec![40; 480 * 300])), None);
        assert_eq!(button.find(&screen_of(100, vec![40; 100 * 40])), None);
    }

    #[test]
    fn a_step_keeps_a_png_and_only_a_small_one_with_a_shape() {
        let png = |side: u32, flat: bool| {
            let shade = |x: u32, y: u32| if flat || (x / 2 + y / 2).is_multiple_of(2) { [10, 20, 30, 255] } else { [250, 240, 230, 255] };
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_fn(side, side, |x, y| image::Rgba(shade(x, y))).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
            bytes.into_inner()
        };
        let kept = Picture::read(&text(&png(8, false)).unwrap()).unwrap();
        assert_eq!((kept.width, kept.height, &kept.rgba[..4], kept.whole.grey.light[0]), (8, 8, &[10, 20, 30, 255][..], 18));
        assert!(text(&png(SIDE as u32 + 1, false)).is_err_and(|why| why.contains("pixels")));
        assert!(text(&png(8, true)).is_err_and(|why| why.contains("too plain")));
        assert!(text(b"not a picture").is_err());
        assert!(Picture::read("not base64!").is_err());
    }

    #[test]
    #[ignore = "reads the screen"]
    fn the_window_in_front_is_read_and_a_piece_of_it_found() {
        let (screen, left, top) = game().unwrap();
        assert!(screen.width >= 300 && screen.light.iter().any(|l| *l != 0), "the window came back black");
        // The first piece of it with a shape to it, and that piece somewhere else on a screen that is not this one.
        let spots = (0..screen.height - 67).step_by(40).flat_map(|y| (0..screen.width - 111).step_by(40).map(move |x| (x, y)));
        let (x, y, piece) = spots.filter_map(|(x, y)| Some((x, y, cut(&screen, x, y, 111, 67).ok()?))).next().expect("a screen with nothing on it");
        let started = std::time::Instant::now();
        assert!(piece.find(&screen).is_some(), "the piece at {x}, {y}");
        let found = started.elapsed();
        assert_eq!(piece.find(&screen_of(1920, blocks(1920, 1080, 5))), None);
        println!("{} by {} at {left}, {top}: found in {found:?}, not found in {:?}", screen.width, screen.height, started.elapsed() - found);
        // With LORE_SNIPS a folder of PNG files: how alike the likeliest place in the window is to each, of 1.
        for file in std::env::var("LORE_SNIPS").iter().flat_map(std::fs::read_dir).flatten().flatten() {
            let best = std::fs::read(file.path()).ok().and_then(|png| Picture::decode(&png).ok()).map(|snip| snip.best(&screen));
            println!("{}: {best:.2?}", file.path().display());
        }
    }
}
