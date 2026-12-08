fn main() -> Result<(), Box<dyn std::error::Error>> {
    match dotenvy::dotenv() {
        Ok(path) => eprintln!("lumen: loaded {}", path.display()),
        // No .env file is fine (and normal on Android).
        Err(e) if e.not_found() => {}
        // A .env that exists but cannot be parsed must not be ignored silently.
        Err(e) => return Err(format!("could not read .env: {e} (values containing spaces need double quotes)").into()),
    }
    eprintln!("user={:?} password_length={}", std::env::var("TAPO_USERNAME"), std::env::var("TAPO_PASSWORD").map(|p| p.len()).unwrap_or(0));
    lumen::run()
}