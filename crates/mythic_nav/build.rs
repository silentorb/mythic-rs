//! Compiles upstream recastnavigation (Recast, Detour, DetourCrowd) from `RECAST_ROOT`
//! plus `shim/nav_shim.cpp`. The sources are cloned into the toolchain images (mythic-rs's own
//! docker/mythic-rs, and each game's); this script never downloads anything.

use std::path::{Path, PathBuf};

const MODULES: [&str; 3] = ["Recast", "Detour", "DetourCrowd"];

fn main() {
	println!("cargo:rerun-if-env-changed=RECAST_ROOT");
	println!("cargo:rerun-if-changed=shim/nav_shim.cpp");
	println!("cargo:rerun-if-changed=shim/nav_shim.h");

	let root = match std::env::var_os("RECAST_ROOT") {
		Some(root) => PathBuf::from(root),
		None => fail("RECAST_ROOT is not set"),
	};
	for module in MODULES {
		if !root.join(module).join("Source").is_dir() {
			fail(&format!("{} has no {module}/Source", root.display()));
		}
	}

	let mut build = cc::Build::new();
	build.cpp(true).std("c++17").warnings(false).include("shim");
	for module in MODULES {
		build.include(root.join(module).join("Include"));
		for source in cpp_files(&root.join(module).join("Source")) {
			build.file(source);
		}
	}
	build.file("shim/nav_shim.cpp");
	build.compile("mythic_recast");
}

fn cpp_files(dir: &Path) -> Vec<PathBuf> {
	let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
		.unwrap_or_else(|e| fail(&format!("cannot read {}: {e}", dir.display())))
		.filter_map(|entry| entry.ok().map(|e| e.path()))
		.filter(|path| path.extension().is_some_and(|ext| ext == "cpp"))
		.collect();
	files.sort();
	files
}

fn fail(reason: &str) -> ! {
	panic!(
		"mythic_nav: {reason}. recastnavigation sources come from the toolchain images \
		 (mythic-rs, marloth-godot, marloth-godot-windows); build inside one or rebuild it (in \
		 silentorb-workbench: `scripts/compose rebuild <service>`)."
	);
}
