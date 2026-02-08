use std::{
    env::{self},
    fs,
    path::PathBuf,
    process::{exit, Command, Stdio},
};

use toml::Value;

fn main() {
    // Collect args
    let mut args: Vec<String> = env::args().collect();
    //[KIT] Args: ["/home/adam/.cargo/bin/cargo-hexapod-devkit", "hexapod-devkit", "remoterun", "-l"]
    println!("{}", format!("[KIT] Args: {:?}", args));

    // If called as a cargo subcommand, remove "hexapod-devkit" from args
    if args.len() > 1 && args[0].ends_with("cargo-hexapod-devkit") {
        args.remove(1);
    }

    if args.len() < 2 {
        eprintln!("[HEX] Usage: cargo hexapod-devkit <subcommand>");
        exit(1);
    }

    match args[1].as_str() {
        "remoterun" => remoterun(&args),
        _ => {
            eprintln!("[HEX] Unknown subcommand: {}", args[1]);
            exit(1);
        }
    }
}

fn remoterun(args: &Vec<String>) {
    // Load Hexapod.toml
    let config_path = PathBuf::from("Hexapod.toml");
    let config_content = fs::read_to_string(&config_path)
        .expect("Failed to read Hexapod.toml");

    let config: Value = toml::from_str(&config_content)
        .expect("Failed to parse Hexapod.toml");

    let builder = config.get("builder")
        .and_then(|v| v.as_str())
        .unwrap_or("cargo");

    let pi_user = config.get("user")
        .and_then(|v| v.as_str())
        .expect("Missing 'user' in Hexapod.toml");

    let pi_host = config.get("host")
        .and_then(|v| v.as_str())
        .expect("Missing 'host' in Hexapod.toml");

    let pi_hostlocal = config.get("host_local")
        .and_then(|v| v.as_str())
        .unwrap_or("hexapod.local");

    let pi_path = config.get("remote_path")
        .and_then(|v| v.as_str())
        .expect("Missing 'remote_path' in Hexapod.toml");

    let target = config.get("target")
        .and_then(|v| v.as_str())
        .unwrap_or("aarch64-unknown-linux-gnu");

    // Detect binary name from Cargo.toml
    let cargo_toml_content = fs::read_to_string("Cargo.toml")
        .expect("Failed to read Cargo.toml");

    let binary_name = cargo_toml_content
        .lines()
        .find(|line| line.trim_start().starts_with("name"))
        .and_then(|line| line.split('=').nth(1))
        .map(|s| s.trim().trim_matches('"').to_string())
        .unwrap_or_else(|| "hexapod".to_string());

    let process_name = config.get("process_name")
        .and_then(|v| v.as_str())
        .unwrap_or(&binary_name);

    // 1. Build the binary
    println!("Building binary for target '{}'...", target);
    let status = Command::new("cargo")
        .args(&["make", "pibuildrelease"])
        .status()
        .expect("Failed to run cargo build");

    if !status.success() {
        eprintln!("Cargo build failed!");
        exit(1);
    }

    // If option --local is provided, use local hostname
    let pi_host = if args.len() > 2 && (args[2] == "--local" || args[2] == "-l") {
        pi_hostlocal
    } else {
        pi_host
    };

    // 2. Stop running process and remove existing binary on Raspberry Pi
    println!("Stopping running process on Raspberry Pi (if present)...");
    let _ = Command::new("ssh")
        .args(&[&format!("{}@{}", pi_user, pi_host), &format!("sudo pkill {}", process_name)])
        .status();

    println!("Removing existing binary on Raspberry Pi (if present)...");
    let _ = Command::new("ssh")
        .args(&[&format!("{}@{}", pi_user, pi_host), &format!("rm -f {}{}", pi_path, binary_name)])
        .status();

    // 3. Copy binary to Raspberry Pi
    let local_binary = format!("target/{}/release/{}", target, binary_name);
    println!("Sending binary to Raspberry Pi...");
    let status = Command::new("scp")
        .args(&[&local_binary, &format!("{}@{}:{}{}", pi_user, pi_host, pi_path, binary_name)])
        .status()
        .expect("Failed to run scp");

    if !status.success() {
        eprintln!("Failed to copy binary!");
        exit(1);
    }

    // 4. SSH into Pi and run binary with live output
    println!("Running binary on Raspberry Pi...");
    println!("*********************************");
    let mut child = Command::new("ssh")
        .args(&[&format!("{}@{}", pi_user, pi_host), &format!("chmod +x {} && sudo -E {}{}", pi_path, pi_path, binary_name)])
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("Failed to SSH into Raspberry Pi");

    let ecode = child.wait().expect("Failed to wait on ssh process");
    if !ecode.success() {
        eprintln!("Remote execution failed!");
        exit(1);
    }
    println!("*********************************");
    println!("Done!");
}
