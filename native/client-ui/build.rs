use std::fmt::Write;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icons");
    write_icon_table();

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

/// Lists assets/icons by name, so adding an icon only means adding its file.
fn write_icon_table() {
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/icons");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("assets/icons is missing")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "svg"))
        .collect();
    files.sort_by_key(|p| p.file_name().unwrap().to_owned());
    let mut table = String::from("static ICONS: &[(&str, &[u8])] = &[\n");
    for f in &files {
        let name = f.file_name().unwrap().to_str().unwrap();
        writeln!(table, "    ({name:?}, include_bytes!({:?})),", f.to_str().unwrap()).unwrap();
    }
    table.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("icon_table.rs");
    std::fs::write(out, table).unwrap();
}
