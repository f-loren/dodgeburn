fn main() {
    // Le prove cercano gli elementi per tipo e nome: servono le informazioni di debug (solo in debug).
    let debug = std::env::var("PROFILE").is_ok_and(|p| p == "debug");
    let config = slint_build::CompilerConfiguration::new().with_debug_info(debug);
    slint_build::compile_with_config("ui/finestra.slint", config).unwrap();
}
