#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use luauxtx::package::{launch, launcher};
    #[used]
    static SLOT: launcher::Slot = launcher::template(launcher::TARGET, false);
    match launch(&SLOT) {
        Ok(false) => luauxtx::cli_main(),
        Ok(true) => (),
        Err(error) => {
            eprintln!("luauxtx: {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
