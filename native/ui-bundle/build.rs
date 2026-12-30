use std::fmt::Write;
use std::path::Path;

/// Embeds `bundle/`, the fallback every app carries.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=bundle");
    let root = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("bundle");
    let mut files = Vec::new();
    collect(&root, "", &mut files);
    files.sort();
    let mut table = String::from("static EMBEDDED: &[(&str, &[u8])] = &[\n");
    for name in &files {
        let path = root.join(name);
        writeln!(table, "    ({name:?}, include_bytes!({:?})),", path.to_str().unwrap()).unwrap();
    }
    table.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("embedded.rs");
    std::fs::write(out, table).unwrap();
}

fn collect(dir: &Path, prefix: &str, files: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let name = format!("{prefix}{}", entry.file_name().to_str().unwrap());
        if entry.path().is_dir() {
            collect(&entry.path(), &format!("{name}/"), files);
        } else if !name.rsplit('/').next().unwrap().starts_with('.') {
            files.push(name);
        }
    }
}
