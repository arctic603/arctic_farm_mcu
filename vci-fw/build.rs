// 链接脚本搜索路径。
//
// cortex-m-rt 的 link.x 里会 `INCLUDE memory.x`，
// 而 memory.x 放在本 crate 根目录，所以要把它加进链接搜索路径。
// 少了这一句，链接期会报 "cannot find -Tmemory.x" 之类的问题。

use std::env;
use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    println!("cargo:rustc-link-search={}", dir.display());
    println!("cargo:rerun-if-changed=memory.x");
}