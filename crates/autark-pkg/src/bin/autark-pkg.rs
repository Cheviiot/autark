//! Administrative helper for building and signing Autark package indexes.
//!
//! User-facing package commands live in the `autark` CLI (`autark pkg ...`);
//! this binary is used by repository maintainers and CI:
//!
//!   autark-pkg sign-index --input payload.json --output stable.json \
//!       --key-id autark-2026 --key-file key.b64

use std::fs;
use std::process::ExitCode;

use autark_pkg::index::{IndexFile, IndexPayload, parse_signing_key};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("autark-pkg: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("sign-index") => sign_index(&args[1..]),
        Some("verify-index") => verify_index(&args[1..]),
        Some("-h") | Some("--help") | None => {
            eprintln!("usage: autark-pkg sign-index --input payload.json --output stable.json --key-id ID --key-file FILE");
            eprintln!("       autark-pkg verify-index --input stable.json [--trust-key-id ID --trust-key B64]");
            Ok(())
        }
        Some(other) => Err(format!("unknown command {other:?}")),
    }
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn sign_index(args: &[String]) -> Result<(), String> {
    let input = arg_value(args, "--input").ok_or("missing --input")?;
    let output = arg_value(args, "--output").ok_or("missing --output")?;
    let key_id = arg_value(args, "--key-id").ok_or("missing --key-id")?;
    let key_file = arg_value(args, "--key-file").ok_or("missing --key-file")?;
    let payload_text = fs::read_to_string(&input).map_err(|e| format!("{input}: {e}"))?;
    let payload: IndexPayload = serde_json::from_str(&payload_text).map_err(|e| format!("{input}: {e}"))?;
    let key_text = fs::read_to_string(&key_file).map_err(|e| format!("{key_file}: {e}"))?;
    let key = parse_signing_key(&key_text).map_err(|e| e.to_string())?;
    let signed = IndexFile::sign(payload, &key_id, &key).map_err(|e| e.to_string())?;
    let json = signed.to_json_pretty().map_err(|e| e.to_string())?;
    fs::write(&output, json).map_err(|e| format!("{output}: {e}"))?;
    println!("signed {output} with key {key_id}");
    Ok(())
}

fn verify_index(args: &[String]) -> Result<(), String> {
    let input = arg_value(args, "--input").ok_or("missing --input")?;
    let mut trust = autark_pkg::TrustStore::default();
    if let (Some(id), Some(key)) = (arg_value(args, "--trust-key-id"), arg_value(args, "--trust-key")) {
        trust.add_public_key(&id, &key).map_err(|e| e.to_string())?;
    }
    let bytes = fs::read(&input).map_err(|e| format!("{input}: {e}"))?;
    let index = IndexFile::parse_and_verify(&bytes, &trust).map_err(|e| e.to_string())?;
    println!(
        "verified {} packages from {} {} (key {})",
        index.payload.packages.len(),
        index.payload.repository,
        index.payload.channel,
        index.key_id
    );
    Ok(())
}
