/*
 * W6.18 build dependency anchor: the generated copy is touched after Cargo
 * rebuilds the Rust ARC sidecar. Its object makes CMake re-archive sdf_arc,
 * whose POST_BUILD step then merges the fresh Rust archive. No ABI symbol.
 */
typedef int sdf_arc_rust_link_anchor_t;
