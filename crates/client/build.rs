fn main() {
    println!("cargo:rerun-if-env-changed=FINANCE_SERVER_URL");
    println!("cargo:rerun-if-changed=assets/app-icon.ico");
    // 由 packaging/build-macos.sh 设置。通用程序含两份代码，字体内嵌就会装两遍。
    println!("cargo:rerun-if-env-changed=FINANCE_BUNDLED_FONTS");
    println!("cargo:rustc-check-cfg=cfg(bundled_fonts)");
    if std::env::var_os("FINANCE_BUNDLED_FONTS").is_some() { println!("cargo:rustc-cfg=bundled_fonts"); }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=mac_auth.m");
        println!("cargo:rustc-link-lib=framework=LocalAuthentication");
        println!("cargo:rustc-link-lib=framework=Foundation");
        cc::Build::new().file("mac_auth.m").flag("-fobjc-arc").flag("-fblocks").compile("mac_auth");
    }
    // 按目标平台判断，从 Linux 交叉编译时也会写入图标。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/app-icon.ico").set("ProductName", "EdUHK Robotics Finance").set("FileDescription", "EdUHK Robotics Finance");
        r.compile().unwrap();
    }
}
