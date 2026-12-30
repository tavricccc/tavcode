//! Embeds simulator entitlements. Without them the simulator refuses keychain
//! access; on a device the sideloading tool's signature provides them.

use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=app/Simulator.entitlements");
    let simulator = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios")
        && env::var("CARGO_CFG_TARGET_ABI").as_deref() == Ok("sim");
    if !simulator {
        return;
    }
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("set by Cargo"));
    let xml = manifest.join("app/Simulator.entitlements");
    let der = PathBuf::from(env::var_os("OUT_DIR").expect("set by Cargo")).join("entitlements.der");
    let status = Command::new("xcrun")
        .args(["derq", "query", "-f", "xml", "--raw", "-i"])
        .arg(&xml)
        .arg("-o")
        .arg(&der)
        .status()
        .expect("xcrun is required to build for iOS");
    assert!(status.success(), "derq could not encode the entitlements");
    for (section, file) in [("__entitlements", &xml), ("__ents_der", &der)] {
        println!(
            "cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,{section},{}",
            file.display()
        );
    }
}
