fn main() {
    println!("cargo:rerun-if-changed=native/posix.c");
    cc::Build::new()
        .file("native/posix.c")
        .compile("rgrep_posix");
}
