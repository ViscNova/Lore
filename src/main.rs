//! Lore: macros for Roblox Rivals. With no arguments it opens the window.
//!
//! `lore open <file.lore>` (or just the file, as when one is dragged onto the exe) opens the window and adds the
//! macros in the file; with a window already open, that window takes the file and this copy exits. Whenever the
//! window is started this way or with no arguments, `filetype::register` runs on a thread of its own so `.lore`
//! files open with this copy. A copy pointed at other data with `LORE_DATA` (a test copy) leaves that alone.
//!
//! `lore icon <png> [size]` writes the app icon, which the macOS packaging uses. `lore shot <png> [page] [seconds]
//! [x,y]` opens the window, saves a picture of it and exits; it is how the interface gets looked at during
//! development. With `x,y>x,y` in place of `x,y` the pointer drags from the first place to the second before the
//! picture, and with `!` after that it lets go there (a click, when both places are the same).

// In a release build there is no console window behind the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod changelog;
mod discord;
mod engine;
mod filetype;
mod grinder;
mod gui;
mod instance;
mod lang;
mod liquid;
mod logo;
mod look;
mod macros;
mod settings;
mod tray;
mod widgets;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => window(None)?,
        ["--version" | "-V"] => println!("lore {}", env!("CARGO_PKG_VERSION")),
        ["changelog"] => print!("{}", changelog::printed()),
        ["open", file] => window(Some(file))?,
        [file] if file.to_lowercase().ends_with(".lore") => window(Some(file))?,
        ["icon", path] | ["icon", path, _] => {
            let size = args.get(2).map_or(Ok(1024), |s| s.parse())?;
            image::save_buffer(path, &logo::icon(size), size, size, image::ColorType::Rgba8)?;
        }
        ["shot", path, ..] => {
            let seconds = args.get(3).map_or(Ok(3.5), |s| s.parse())?;
            // "x,y": where the pointer is in the picture. "x,y>x,y" drags from the first to the second and holds on
            // there; with "!" after it, it lets go there before the picture.
            let place = |at: &str| at.split_once(',').and_then(|(x, y)| Some(eframe::egui::pos2(x.parse().ok()?, y.parse().ok()?)));
            let path_of = args.get(4).map(|way| way.trim_end_matches('!').split_once('>').unwrap_or((way, "")));
            let hover = path_of.and_then(|(from, _)| place(from));
            let drag = path_of.and_then(|(_, to)| place(to)).map(|to| (to, args[4].ends_with('!')));
            let page = args.get(2).cloned().unwrap_or_default();
            gui::run(Some(gui::Shot { path: path.into(), page, seconds, hover, drag, held: false }), None)?;
        }
        _ => {
            eprintln!("usage: lore [--version | changelog | open <file.lore> | icon <png> [size]]");
            std::process::exit(2);
        }
    }
    Ok(())
}

/// Opens the window, or hands `file` to the one already open.
fn window(file: Option<&str>) -> eframe::Result {
    // Made absolute, because a window that is already open works from its own folder.
    let file = file.map(|file| std::path::absolute(file).unwrap_or_else(|_| file.into()));
    // On its own thread, as on Mac and Linux it runs system tools; it is waited for before this copy exits.
    let registering = std::env::var_os("LORE_DATA").is_none().then(|| {
        std::thread::spawn(|| {
            if let Err(why) = filetype::register() {
                eprintln!("could not register .lore files: {why}");
            }
        })
    });
    let ran = gui::run(None, file);
    if let Some(registering) = registering {
        let _ = registering.join();
    }
    ran
}
