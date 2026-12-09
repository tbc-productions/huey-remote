fn main() {
    // The icons are embedded at build time (the Windows exe resource and the
    // default window/tray icon), so a change to any of them must trigger a rebuild.
    println!("cargo:rerun-if-changed=icons");
    println!("cargo:rerun-if-changed=tauri.conf.json");
    println!("cargo:rerun-if-changed=../ui");
    tauri_build::build()
}
