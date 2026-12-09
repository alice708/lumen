//! Desktop entry point. Reads an optional `.env` file, which is handy for testing. See `src/env.rs`.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    match dotenvy::dotenv() {
        Ok(path) => eprintln!("lumen: loaded {}", path.display()),
        // No .env file is fine (and normal on Android).
        Err(e) if e.not_found() => {}
        // A .env that exists but cannot be parsed must not be ignored silently.
        Err(e) => {
            return Err(format!(
                "could not read .env: {e} (values containing spaces need double quotes)"
            )
            .into())
        }
    }
    lumen::run()
}
