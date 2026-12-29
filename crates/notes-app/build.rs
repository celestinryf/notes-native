fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=../../packaging/icon.ico");
    windows_resource();
}

#[cfg(windows)]
fn windows_resource() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("../../packaging/icon.ico");
    resource.set("ProductName", "Notes Native");
    resource.set("FileDescription", "Notes Native");
    resource.set("InternalName", "notes");
    resource.set("OriginalFilename", "notes.exe");
    if let Err(err) = resource.compile_for("notes") {
        panic!("the Windows resource for the icon and version did not compile: {err}");
    }
}

#[cfg(not(windows))]
fn windows_resource() {}
