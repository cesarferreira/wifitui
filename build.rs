//! Embeds an `Info.plist` into the macOS binary.
//!
//! CoreLocation refuses to attribute a permission request to a plain
//! command-line tool: without a bundle identifier and a usage description there
//! is nothing to show the user in the prompt, so macOS silently answers
//! "not determined" and the terminal never appears in the Location Services
//! list. Linking the plist into a `__TEXT,__info_plist` section gives the
//! executable that identity without turning it into an .app bundle.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let plist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("macos/Info.plist");
    println!("cargo:rerun-if-changed=macos/Info.plist");
    println!(
        "cargo:rustc-link-arg=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        plist.display()
    );
}
