fn main() {
    // Without Node the workspace still has to build and test: stand in for
    // the panel until `npm run build` has made the real one.
    let page = std::path::Path::new("../dist/index.html");
    if !page.exists() {
        std::fs::create_dir_all("../dist").expect("make the dist folder");
        std::fs::write(
            page,
            "<!doctype html><p>The panel is not built: run npm run build in apps/desktop.",
        )
        .expect("write the stand-in page");
    }
    println!("cargo:rerun-if-changed=../dist");
    tauri_build::build();
}
