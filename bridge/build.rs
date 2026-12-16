//! Windows-ресурсы для clod-bridge.exe: VERSIONINFO + manifest + иконка.
//!
//! Без них exe — «голый» strip-нутый бинарь, слушающий сокет: сильнейшая
//! статическая эвристика Defender/SmartScreen (портрет малвари). Заполненные
//! метаданные издателя и asInvoker-манифест заметно снижают скоринг.

fn main() {
    static_vcruntime();
    vpn_fallback_cfg();
    // Целевая ОС, а не ОС сборки: #[cfg] в build.rs смотрит на хост.
    // Для macOS ресурсы не нужны (метаданные несёт Info.plist бандла).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set(
            "FileDescription",
            "Clod Bridge — local AI proxy bridge (Clod Helper)",
        );
        res.set("ProductName", "Clod Helper Bridge");
        res.set("CompanyName", "iimperium");
        res.set("LegalCopyright", "© iimperium");
        res.set("OriginalFilename", "clod-bridge.exe");
        res.set("InternalName", "clod-bridge");
        res.set_icon("../src-tauri/icons/icon.ico");
        res.set_manifest(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
    </application>
  </compatibility>
</assembly>"#,
        );
        res.compile()
            .expect("winresource: не удалось вкомпилировать ресурсы");
    }
}

/// Запасной путь к прокси через VPN (vpn_route): на каких системах он есть.
/// Одно место на всё: и работу моста (vpn_route::supported), и его тесты.
/// Выключить на Mac - оставить здесь только "windows".
fn vpn_fallback_cfg() {
    println!("cargo:rustc-check-cfg=cfg(vpn_fallback)");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if matches!(os.as_str(), "windows" | "macos") {
        println!("cargo:rustc-cfg=vpn_fallback");
    }
}

/// Windows: среда выполнения Visual C++ (vcruntime) - внутрь exe, как у самой
/// программы (tauri-build делает то же). Иначе мост требует VCRUNTIME140.dll,
/// а её нет на чистой Windows без пакета Visual C++: мост не запускается вовсе
/// («система не обнаружила VCRUNTIME140.dll»). UCRT остаётся системной - она
/// есть в каждой Windows 10 и 11.
fn static_vcruntime() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }
    for lib in [
        "libvcruntimed.lib",
        "vcruntime.lib",
        "vcruntimed.lib",
        "libcmtd.lib",
        "msvcrt.lib",
        "msvcrtd.lib",
        "libucrt.lib",
        "libucrtd.lib",
    ] {
        println!("cargo:rustc-link-arg=/NODEFAULTLIB:{lib}");
    }
    for lib in ["libcmt.lib", "libvcruntime.lib", "ucrt.lib"] {
        println!("cargo:rustc-link-arg=/DEFAULTLIB:{lib}");
    }
}
