// Puts the icon, the version details and the "run as administrator" request into the app.
fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=app.ico");
    let out = format!("{}/app.o", std::env::var("OUT_DIR").unwrap());
    let ok = std::process::Command::new("x86_64-w64-mingw32-windres").args(["app.rc", "-O", "coff", "-o", &out]).status().is_ok_and(|s| s.success());
    if !ok { panic!("windres could not build app.rc") }
    println!("cargo:rustc-link-arg={out}");
}
