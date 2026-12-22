fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Show Folder Size");
        res.set(
            "FileDescription",
            "Fast Windows Explorer-style folder size viewer",
        );
        res.set("InternalName", "show_folder_size");
        res.set("OriginalFilename", "show_folder_size.exe");
        if let Err(err) = res.compile() {
            panic!("Failed to compile Windows resources: {err}");
        }
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
