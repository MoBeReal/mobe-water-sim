//! On Windows, gives mobe-water-sim.exe its icon in File Explorer. If that isn't possible (for
//! example, because a Windows SDK tool is missing), the build carries on without it.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    add_icon();
}

#[cfg(windows)]
fn add_icon() {
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico").set("ProductName", "MoBe Water Sim").set("FileDescription", "MoBe Water Sim");
    if let Err(e) = res.compile() {
        println!("cargo:warning=Couldn't add the icon to the .exe ({e}); it will have the default icon.");
    }
}

#[cfg(not(windows))]
fn add_icon() {}
