fn main() {
    println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libpulse.so.0");
}
