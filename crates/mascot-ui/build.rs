//! Puts the icon and the name into the program file.
fn main() {
    println!("cargo:rerun-if-changed=assets/mascot.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/mascot.ico")
        .set("ProductName", "Mascot")
        .set("FileDescription", "Mascot")
        .compile()
        .expect("the Windows resource compiler comes with the Visual Studio build tools");
}
