//! Renders assets/logo.svg into every icon the project needs:
//!   assets/icons/png/icon-<size>.png   (16 → 1024)
//!   assets/icons/macremote.ico         (Windows: exe + window icon)
//!   assets/icons/AppIcon.iconset/      (macOS: `iconutil -c icns` turns it into AppIcon.icns)
//!
//! Usage (from the repository root): cargo run --release --manifest-path tools/make-icons/Cargo.toml

use std::fs;
use std::path::Path;

use resvg::{tiny_skia, usvg};

const PNG_SIZES: [u32; 10] = [16, 24, 32, 48, 64, 128, 256, 512, 1024, 2048];
const ICO_SIZES: [u32; 7] = [16, 20, 24, 32, 48, 64, 256];

fn render(tree: &usvg::Tree, size: u32) -> tiny_skia::Pixmap {
    let mut pixmap = tiny_skia::Pixmap::new(size, size).expect("pixmap");
    let scale = size as f32 / tree.size().width();
    resvg::render(tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    pixmap
}

/// tiny-skia stores premultiplied alpha; icons want straight RGBA.
fn straight_rgba(p: &tiny_skia::Pixmap) -> Vec<u8> {
    p.pixels()
        .iter()
        .flat_map(|c| {
            let c = c.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

fn main() {
    let root = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let root = Path::new(&root);
    let svg = fs::read(root.join("assets/logo.svg")).expect("assets/logo.svg (run from the repository root)");
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default(), &Default::default()).expect("parse svg");

    let out = root.join("assets/icons");
    let png_dir = out.join("png");
    let iconset = out.join("AppIcon.iconset");
    fs::create_dir_all(&png_dir).unwrap();
    fs::create_dir_all(&iconset).unwrap();

    for size in PNG_SIZES {
        render(&tree, size).save_png(png_dir.join(format!("icon-{size}.png"))).unwrap();
    }

    let mut ico = ico::IconDir::new(ico::ResourceType::Icon);
    for size in ICO_SIZES {
        let img = ico::IconImage::from_rgba_data(size, size, straight_rgba(&render(&tree, size)));
        ico.add_entry(ico::IconDirEntry::encode(&img).unwrap());
    }
    ico.write(fs::File::create(out.join("macremote.ico")).unwrap()).unwrap();

    for (name, size) in [
        ("icon_16x16", 16), ("icon_16x16@2x", 32),
        ("icon_32x32", 32), ("icon_32x32@2x", 64),
        ("icon_128x128", 128), ("icon_128x128@2x", 256),
        ("icon_256x256", 256), ("icon_256x256@2x", 512),
        ("icon_512x512", 512), ("icon_512x512@2x", 1024),
    ] {
        render(&tree, size).save_png(iconset.join(format!("{name}.png"))).unwrap();
    }
    println!("icons written to {}", out.display());
}
