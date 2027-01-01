//! Makes the account of a server, for the tests: account <address> <email> <token or code> <name>.
//! The password comes as a line on the standard input.

#[cfg(not(target_family = "wasm"))]
fn main() -> Result<(), String> {
    use notes_sync::client::Door;
    use notes_sync::handshake::May;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [address, email, key, name] = args.as_slice() else { return Err("four words, please".into()) };
    let mut password = String::new();
    std::io::stdin().read_line(&mut password).map_err(|error| error.to_string())?;
    let may = if key.starts_with("notes_") { May::Device(key) } else { May::Code(key) };
    let luggage = serde_json::json!({ "name": name }).to_string();
    let door = Door::new(address)?;
    door.set_account(may, email, password.trim_end(), luggage.as_bytes()).map_err(|fail| fail.to_string())
}

#[cfg(target_family = "wasm")]
fn main() {}
