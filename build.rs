//! Gives the Windows programs their icon and version details.
fn main() {
    println!("cargo:rerun-if-changed=art/levalune.ico");
    #[cfg(windows)]
    if std::path::Path::new("art/levalune.ico").exists() {
        winresource::WindowsResource::new().set_icon_with_id("art/levalune.ico", "1").set("ProductName", "Levalune").set("FileDescription", "Levalune").set("LegalCopyright", "MIT License").compile().expect("icon and version details");
    }
}
