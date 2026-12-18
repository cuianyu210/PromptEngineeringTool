#[cfg(target_arch = "wasm32")]
fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(forge_ui::app::App);
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    println!("Forge UI is a browser application. Build with Trunk for wasm32.");
}
