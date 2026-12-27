fn main() {
    println!("cargo:rerun-if-changed=VERSION");
    // The sealed credit. Without it the program still builds, but only says that the copy was changed.
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    for file in ["credit.txt", "credit.key"] {
        let from = format!("credit/{file}");
        println!("cargo:rerun-if-changed={from}");
        std::fs::write(out.join(file), std::fs::read(&from).unwrap_or_default()).expect("OUT_DIR can be written");
    }
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        // Half a megabyte smaller; needs glibc 2.36, and the program needs a newer one anyway.
        Ok("linux") => println!("cargo:rustc-link-arg-bins=-Wl,-z,pack-relative-relocs"),
        // Icon and version info in the .exe.
        Ok("windows") => {
            println!("cargo:rerun-if-changed=packaging/windows/lumaport.ico");
            let version = std::fs::read_to_string("VERSION").expect("VERSION is missing");
            let mut res = winresource::WindowsResource::new();
            res.set_icon("packaging/windows/lumaport.ico")
                .set("ProductName", "LumaPort")
                .set("FileDescription", "LumaPort")
                .set("FileVersion", version.trim())
                .set("ProductVersion", version.trim())
                .set("LegalCopyright", "GPL-3.0-only");
            res.compile().expect("Windows resources failed to compile");
        }
        _ => {}
    }
    slint_build::compile("ui/app.slint").expect("Slint UI failed to compile");
}
