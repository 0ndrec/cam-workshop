//! Embed the application icon and version information into the Windows executable.

fn main() {
    const ICON: &str = "../../assets/icon.ico";
    println!("cargo:rerun-if-changed={ICON}");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon(ICON)
            .set("ProductName", "CAM-workshop")
            .set(
                "FileDescription",
                "CAM-workshop - CAM project index and search",
            )
            .set("CompanyName", "CAM-workshop");
        res.compile()
            .expect("failed to compile Windows resources (is the Windows SDK installed?)");
    }
}
