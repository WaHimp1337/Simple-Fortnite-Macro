use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=assets/moonrock_smoke.png");

    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }

    let source = image::open("assets/moonrock_smoke.png")
        .expect("failed to open application icon")
        .resize_exact(256, 256, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    let icon_path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("moonrock.ico");
    let mut icon_file = fs::File::create(&icon_path).expect("failed to create application icon");
    source
        .write_to(&mut icon_file, image::ImageFormat::Ico)
        .expect("failed to encode application icon");

    let mut resource = winres::WindowsResource::new();
    resource.set_icon(icon_path.to_str().expect("invalid icon path"));
    resource.set("ProductName", "Moonrock Fortnite Macros");
    resource.set("FileDescription", "Moonrock Fortnite Macros");
    resource
        .compile()
        .expect("failed to embed Windows application icon");
}

