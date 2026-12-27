fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");
    // 把应用图标以资源 ID 1 嵌入可执行文件：GPUI 的 Windows 平台层会
    // 通过 LoadImageW(module, MAKEINTRESOURCE(1)) 取它作为窗口 / 任务栏图标。
    #[cfg(target_os = "windows")]
    embed_resource::compile("app.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
