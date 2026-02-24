use std::{
    env::{self},
    fs,
    path::PathBuf,
    process::{exit, Command, Stdio},
};

use toml::Value;

struct Config {
    user: String,
    host: String,
    host_local: String,
    remote_path: String,
    deploy_path: String,
    target: String,
    binary_name: String,
    process_name: String,
}

struct Flags {
    local: bool,
    install_wheels: bool,
    sync_wheels: bool,
    rsync: bool,
    run: bool,
    no_ai: bool,
}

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
        eprintln!("[HEX] Subcommands: deploy, remoterun, run, uploadai, installai");
        eprintln!("[HEX] Global flags: -l/--local, -r/--run/--restart, --install-wheels, --sync-wheels, --rsync, --no-ai");
        exit(1);
    }

    match args[1].as_str() {
        "deploy" => deploy(&args),
        "remoterun" => remoterun(&args),
        "run" => remoterun(&args),
        "uploadai" => upload_ai(&args),
        "installai" => install_ai(&args),
        _ => {
            eprintln!("[HEX] Unknown subcommand: {}", args[1]);
            exit(1);
        }
    }
}

fn load_config() -> Config {
    let config_path = PathBuf::from("Hexapod.toml");
    let config_content = fs::read_to_string(&config_path)
        .expect("Failed to read Hexapod.toml");

    let config: Value = toml::from_str(&config_content)
        .expect("Failed to parse Hexapod.toml");

    let user = config.get("user")
        .and_then(|v| v.as_str())
        .expect("Missing 'user' in Hexapod.toml")
        .to_string();

    let host = config.get("host")
        .and_then(|v| v.as_str())
        .expect("Missing 'host' in Hexapod.toml")
        .to_string();

    let host_local = config.get("host_local")
        .and_then(|v| v.as_str())
        .unwrap_or("hexapod.local")
        .to_string();

    let remote_path = config.get("remote_path")
        .and_then(|v| v.as_str())
        .expect("Missing 'remote_path' in Hexapod.toml");

    let remote_path = ensure_trailing_slash(remote_path);

    let deploy_path = config.get("deploy_path")
        .and_then(|v| v.as_str())
        .map(ensure_trailing_slash)
        .unwrap_or_else(|| format!("{}deploy/", remote_path));

    let target = config.get("target")
        .and_then(|v| v.as_str())
        .unwrap_or("aarch64-unknown-linux-gnu")
        .to_string();

    let binary_name = config.get("binary_name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(detect_binary_name);

    let process_name = config.get("process_name")
        .and_then(|v| v.as_str())
        .unwrap_or("hexapod-code")
        .to_string();

    Config {
        user,
        host,
        host_local,
        remote_path,
        deploy_path,
        target,
        binary_name,
        process_name,
    }
}

fn remoterun(args: &Vec<String>) {
    let config = load_config();
    let mut flags = parse_flags(args);
    flags.run = true;

    let pi_host = select_host(&config, &flags);

    build_binary(&config.target);

    println!("Stopping running process on Raspberry Pi (if present)...");
    stop_remote_process(&config.user, &pi_host, &config.process_name);

    println!("Removing existing binary on Raspberry Pi (if present)...");
    remove_remote_binary(&config.user, &pi_host, &config.remote_path, &config.binary_name);

    println!("Sending binary to Raspberry Pi...");
    copy_binary(&config, &pi_host, &config.remote_path);

    if !flags.no_ai {
        let _ = upload_ai_module(
            &config,
            &pi_host,
            &config.remote_path,
            flags.sync_wheels,
            flags.install_wheels,
            flags.rsync,
        );
    }

    println!("Running binary on Raspberry Pi...");
    run_remote_binary(&config.user, &pi_host, &config.remote_path, &config.binary_name);
}

fn deploy(args: &Vec<String>) {
    let config = load_config();
    let flags = parse_flags(args);
    let pi_host = select_host(&config, &flags);

    build_binary(&config.target);

    println!("Deploying binary to Raspberry Pi...");
    ensure_remote_dir(&config.user, &pi_host, &config.deploy_path);
    copy_binary(&config, &pi_host, &config.deploy_path);

    if !flags.no_ai {
        let _ = upload_ai_module(
            &config,
            &pi_host,
            &config.deploy_path,
            flags.sync_wheels,
            flags.install_wheels,
            flags.rsync,
        );
    }

    println!("Deploy complete. Binary is in {}", config.deploy_path);
}

fn upload_ai(args: &Vec<String>) {
    let config = load_config();
    let flags = parse_flags(args);
    let pi_host = select_host(&config, &flags);

    let ai_synced = upload_ai_module(
        &config,
        &pi_host,
        &config.remote_path,
        flags.sync_wheels,
        flags.install_wheels,
        flags.rsync,
    );

    if ai_synced {
        println!("AI module synced.");
    }

    if flags.run {
        println!("Restarting Hexapod Service...");
        stop_remote_process(&config.user, &pi_host, &config.process_name);
        println!("Starting binary...");
        let _ = Command::new("ssh")
            .args(&[
                &format!("{}@{}", config.user, pi_host),
                &format!(
                    "chmod +x {}{} && sudo -E {}{}",
                    config.remote_path, config.binary_name, config.remote_path, config.binary_name
                ),
            ])
            .status();
    }
}

fn install_ai(args: &Vec<String>) {
    let config = load_config();
    let flags = parse_flags(args);
    let pi_host = select_host(&config, &flags);

    let wheels_dir = PathBuf::from("wheels");
    println!("Installing AI dependencies on {}...", pi_host);
    let _ = sync_and_install_wheels(
        &wheels_dir,
        &config.user,
        &pi_host,
        &config.remote_path,
        true,
        true,
        flags.rsync,
    );
}

fn sync_and_install_wheels(
    wheels_dir: &PathBuf,
    pi_user: &str,
    pi_host: &str,
    base_path: &str,
    should_sync: bool,
    should_install: bool,
    use_rsync: bool,
) -> bool {
    if !should_sync && !should_install {
        println!("Skipping wheel sync (use --sync-wheels or --install-wheels).");
        return true;
    }

    if wheels_dir.exists() {
        println!("Syncing offline wheels...");
        let wheels_mkdir_status = Command::new("ssh")
            .args(&[
                &format!("{}@{}", pi_user, pi_host),
                &format!("mkdir -p {}wheels", base_path),
            ])
            .status()
            .expect("Failed to run ssh for wheels mkdir");

        if !wheels_mkdir_status.success() {
            eprintln!("Warning: Failed to create wheels dir on remote");
        }

        if use_rsync {
            let rsync_ok = rsync_dir(
                wheels_dir,
                pi_user,
                pi_host,
                &format!("{}wheels/", base_path),
                true,
            );
            if !rsync_ok {
                eprintln!("Warning: Failed to rsync wheels");
                return false;
            }
        } else {
            let wheels_source_arg = format!("{}{}", wheels_dir.display(), "/.");
            let wheels_scp_status = Command::new("scp")
                .args(&[
                    "-r",
                    &wheels_source_arg,
                    &format!("{}@{}:{}wheels/", pi_user, pi_host, base_path),
                ])
                .status()
                .expect("Failed to run scp for wheels");

            if !wheels_scp_status.success() {
                eprintln!("Warning: Failed to scp wheels");
                return false;
            }
        }

        if should_install {
            println!("Installing dependencies from offline wheels...");
            let _ = Command::new("ssh")
                .args(&[
                    &format!("{}@{}", pi_user, pi_host),
                    "sudo pip3 uninstall -y --break-system-packages requests urllib3 charset-normalizer",
                ])
                .status();

            let install_status = Command::new("ssh")
                .args(&[
                    &format!("{}@{}", pi_user, pi_host),
                    &format!(
                        "cd {}ai && sudo -H pip3 install --break-system-packages --force-reinstall --no-index --find-links ../wheels fastapi uvicorn starlette typing_extensions pydantic annotated-doc anyio idna sniffio click colorama requests urllib3 charset_normalizer certifi openai distro tqdm networkx numpy",
                        base_path
                    ),
                ])
                .status()
                .expect("Failed to run ssh for pip install");

            if !install_status.success() {
                eprintln!("Warning: Failed to install dependencies from wheels");
                return false;
            }
        } else {
            println!("Skipping wheel install (use --install-wheels to install).");
        }

        true
    } else {
        if should_install {
            eprintln!("Wheels directory not found; cannot install dependencies.");
        } else {
            eprintln!("Wheels directory not found; skipping offline install.");
        }
        false
    }
}

fn parse_flags(args: &Vec<String>) -> Flags {
    let mut flags = Flags {
        local: false,
        install_wheels: false,
        sync_wheels: false,
        rsync: false,
        run: false,
        no_ai: false,
    };

    for arg in args.iter().skip(2) {
        match arg.as_str() {
            "-l" | "--local" => flags.local = true,
            "-r" | "--run" | "--restart" => flags.run = true,
            "--install-wheels" => flags.install_wheels = true,
            "--sync-wheels" => flags.sync_wheels = true,
            "--rsync" => flags.rsync = true,
            "--no-ai" => flags.no_ai = true,
            _ => {}
        }
    }

    if flags.install_wheels {
        flags.sync_wheels = true;
    }

    flags
}

fn select_host(config: &Config, flags: &Flags) -> String {
    if flags.local {
        config.host_local.clone()
    } else {
        config.host.clone()
    }
}

fn ensure_trailing_slash(path: &str) -> String {
    if path.ends_with('/') {
        path.to_string()
    } else {
        format!("{}/", path)
    }
}

fn detect_binary_name() -> String {
    let cargo_toml_content = fs::read_to_string("Cargo.toml")
        .expect("Failed to read Cargo.toml");

    cargo_toml_content
        .lines()
        .find(|line| line.trim_start().starts_with("name"))
        .and_then(|line| line.split('=').nth(1))
        .map(|s| s.trim().trim_matches('"').to_string())
        .unwrap_or_else(|| "hexapod".to_string())
}

fn build_binary(target: &str) {
    println!("Building binary for target '{}'...", target);
    let status = Command::new("cargo")
        .args(&["make", "pibuildrelease"])
        .status()
        .expect("Failed to run cargo build");

    if !status.success() {
        eprintln!("Cargo build failed!");
        exit(1);
    }
}

fn stop_remote_process(user: &str, host: &str, process_name: &str) {
    let _ = Command::new("ssh")
        .args(&[
            &format!("{}@{}", user, host),
            &format!("sudo pkill {}; sudo pkill -f 'python3 main.py'", process_name),
        ])
        .status();
}

fn remove_remote_binary(user: &str, host: &str, remote_path: &str, binary_name: &str) {
    let _ = Command::new("ssh")
        .args(&[
            &format!("{}@{}", user, host),
            &format!("rm -f {}{}", remote_path, binary_name),
        ])
        .status();
}

fn ensure_remote_dir(user: &str, host: &str, remote_path: &str) {
    let _ = Command::new("ssh")
        .args(&[&format!("{}@{}", user, host), &format!("mkdir -p {}", remote_path)])
        .status();
}

fn copy_binary(config: &Config, host: &str, remote_path: &str) {
    let local_binary = format!("target/{}/release/{}", config.target, config.binary_name);
    let status = Command::new("scp")
        .args(&[
            &local_binary,
            &format!("{}@{}:{}{}", config.user, host, remote_path, config.binary_name),
        ])
        .status()
        .expect("Failed to run scp");

    if !status.success() {
        eprintln!("Failed to copy binary!");
        exit(1);
    }
}

fn run_remote_binary(user: &str, host: &str, remote_path: &str, binary_name: &str) {
    println!("*********************************");
    let mut child = Command::new("ssh")
        .args(&[
            &format!("{}@{}", user, host),
            &format!("chmod +x {}{} && sudo -E {}{}", remote_path, binary_name, remote_path, binary_name),
        ])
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

fn upload_ai_module(
    config: &Config,
    host: &str,
    base_path: &str,
    should_sync_wheels: bool,
    should_install_wheels: bool,
    use_rsync: bool,
) -> bool {
    let ai_source_dir = PathBuf::from("ai");
    if !ai_source_dir.exists() {
        eprintln!("AI source directory not found at {:?}", ai_source_dir);
        return false;
    }

    let wheels_dir = PathBuf::from("wheels");
    println!("Deploying AI module to {}...", host);
    println!("Syncing AI module...");

    remove_pycache_dirs(&ai_source_dir);

    if use_rsync {
        let _ = Command::new("ssh")
            .args(&[
                &format!("{}@{}", config.user, host),
                &format!("mkdir -p {}ai", base_path),
            ])
            .status();

        let rsync_ok = rsync_dir(
            &ai_source_dir,
            &config.user,
            host,
            &format!("{}ai/", base_path),
            false,
        );
        if !rsync_ok {
            eprintln!("Failed to rsync files");
            return false;
        }
    } else {
        let clean_status = Command::new("ssh")
            .args(&[
                &format!("{}@{}", config.user, host),
                &format!("sudo rm -rf {}ai; mkdir -p {}ai", base_path, base_path),
            ])
            .status()
            .expect("Failed to run ssh for cleanup");

        if !clean_status.success() {
            eprintln!("Failed to clean remote dir");
            return false;
        }

        let ai_source_arg = format!("{}{}", ai_source_dir.display(), "/.");
        let scp_status = Command::new("scp")
            .args(&[
                "-r",
                &ai_source_arg,
                &format!("{}@{}:{}ai/", config.user, host, base_path),
            ])
            .status()
            .expect("Failed to run scp");

        if !scp_status.success() {
            eprintln!("Failed to scp files");
            return false;
        }
    }

    let _ = sync_and_install_wheels(
        &wheels_dir,
        &config.user,
        host,
        base_path,
        should_sync_wheels,
        should_install_wheels,
        use_rsync,
    );

    true
}

fn rsync_dir(
    source_dir: &PathBuf,
    user: &str,
    host: &str,
    remote_path: &str,
    delete: bool,
) -> bool {
    let mut args: Vec<String> = vec![
        "-az".to_string(),
        "--exclude".to_string(),
        "__pycache__".to_string(),
        "--exclude".to_string(),
        "*.pyc".to_string(),
    ];

    if delete {
        args.push("--delete".to_string());
    }

    args.push(format!("{}{}", source_dir.display(), "/"));
    args.push(format!("{}@{}:{}", user, host, remote_path));

    let status = Command::new("rsync")
        .args(&args)
        .status();

    match status {
        Ok(status) => status.success(),
        Err(_) => {
            eprintln!("rsync not available; install rsync or remove --rsync");
            false
        }
    }
}

fn remove_pycache_dirs(path: &PathBuf) {
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let entry_path = entry.path();
            if entry_path.is_dir() {
                if let Some(name) = entry_path.file_name().and_then(|n| n.to_str()) {
                    if name == "__pycache__" {
                        let _ = fs::remove_dir_all(&entry_path);
                        continue;
                    }
                }
                remove_pycache_dirs(&entry_path);
            }
        }
    }
}
