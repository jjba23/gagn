// bibelot -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
//
// SPDX-License-Identifier: MIT

fn main() {
    // Guile is a C library with no stable Rust crate that tracks this project's
    // ABI.  pkg-config supplies the include and linker flags; the declarations
    // in src/guile/sys.rs are the small, reviewed boundary we maintain.  One
    // runtime is linked: it reads both (bibelot config) and (bibelot theme).
    pkg_config::Config::new()
        .atleast_version("3.0")
        .probe("guile-3.0")
        .expect("bibelot needs GNU Guile 3.0 development files (guile-3.0.pc)");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=BIBELOT_SCHEME_DIR");
    // The Scheme modules are read at run time, not compiled in, but a build
    // that re-stages them should not be a surprise in a package recipe.
    println!("cargo:rerun-if-changed=scheme");
}
