//! The tray pictures, drawn by `icons/draw.mjs`.

use crate::view::Tray;

macro_rules! sizes {
    ($name:literal) => {
        [
            (
                16,
                include_bytes!(concat!("../icons/tray/", $name, "-16.png")) as &[u8],
            ),
            (
                20,
                include_bytes!(concat!("../icons/tray/", $name, "-20.png")),
            ),
            (
                24,
                include_bytes!(concat!("../icons/tray/", $name, "-24.png")),
            ),
            (
                32,
                include_bytes!(concat!("../icons/tray/", $name, "-32.png")),
            ),
        ]
    };
}

/// The picture for a state, for a light or dark taskbar, big enough for the
/// display scaling. Windows shrinks larger ones itself.
pub fn png(tray: Tray, light: bool, scale: f64) -> &'static [u8] {
    let all = match (tray, light) {
        (Tray::Off, true) => sizes!("off-light"),
        (Tray::Off, false) => sizes!("off-dark"),
        (Tray::Waiting, true) => sizes!("waiting-light"),
        (Tray::Waiting, false) => sizes!("waiting-dark"),
        (Tray::Live, true) => sizes!("live-light"),
        (Tray::Live, false) => sizes!("live-dark"),
        (Tray::Muted, true) => sizes!("muted-light"),
        (Tray::Muted, false) => sizes!("muted-dark"),
    };
    let want = (16.0 * scale).round() as i32;
    all.iter().find(|(s, _)| *s >= want).unwrap_or(&all[3]).1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_is_the_size_windows_wants() {
        for tray in [Tray::Off, Tray::Waiting, Tray::Live, Tray::Muted] {
            for light in [true, false] {
                for (scale, size) in [(1.0, 16), (1.25, 20), (1.5, 24), (1.75, 32), (3.0, 32)] {
                    let image = tauri::image::Image::from_bytes(png(tray, light, scale)).unwrap();
                    assert_eq!((image.width(), image.height()), (size, size));
                }
            }
        }
    }
}
