fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let icon = "../../apps/desktop/build/icon.ico";
        println!("cargo:rerun-if-changed={icon}");
        // GPUI loads the window icon from resource id 1.
        winresource::WindowsResource::new()
            .set_icon_with_id(icon, "1")
            .set("ProductName", "tavcode")
            .set("FileDescription", "tavcode")
            .compile()
            .expect("Failed to embed the Windows icon");
    }
}
