//! Pairs an iOS 27 iPhone with itself from Open Minis and saves the pairing file.
mod install;
mod ui;

use idevice::remote_pairing::{PairableHost, PairableHostInfo, RpPairingFile, RpPairingSocket};
use std::{error::Error, time::Duration};
use tokio::{net::TcpListener, process::Command};

const NAME: &str = "mypair";
const SERVICE: &str = "_remotepairing-pairable-host._tcp";

async fn run(cmd: &str, args: &[&str]) -> Result<String, Box<dyn Error>> {
    let out = Command::new(cmd).args(args).output().await?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        return Err(format!("{cmd} failed: {text}{}", String::from_utf8_lossy(&out.stderr)).into());
    }
    Ok(text)
}

async fn notify(body: &str) {
    ui::log(body);
    let args = ["schedule", "--title", NAME, "--body", body, "--after", "1"];
    if let Err(e) = run("apple-notification", &args).await {
        eprintln!("(no notification: {e})");
    }
}

/// 10 minutes of silent 8 kHz 8-bit mono WAV, so iOS keeps Minis running.
fn silence() -> Vec<u8> {
    let n: u32 = 8000 * 600;
    let mut w = Vec::new();
    w.extend(b"RIFF");
    w.extend((36 + n).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend([1, 0, 1, 0]);
    w.extend(8000u32.to_le_bytes());
    w.extend(8000u32.to_le_bytes());
    w.extend([1, 0, 8, 0]);
    w.extend(b"data");
    w.extend(n.to_le_bytes());
    w.resize(w.len() + n as usize, 128);
    w
}

const PAIRING: &str = "rp_pairing_file.plist";
const SS: &str = "https://github.com/SideStore/SideStore/releases";
const LC: &str = "https://github.com/LiveContainer/LiveContainer/releases";

async fn ensure_paired() -> Result<(), Box<dyn Error>> {
    if !std::path::Path::new(PAIRING).exists() {
        ui::button("Turn on Wi-Fi and LocalDevVPN, then start pairing.").await;
        ui::step("Pairing with this device...");
        pair(PAIRING.into()).await?;
        ui::button("Paired. Close the audio player, then continue.").await;
    }
    Ok(())
}

async fn export_pairing() -> Result<(), Box<dyn Error>> {
    ensure_paired().await?;
    let folders: Vec<String> = std::fs::read_dir("/var/minis/mounts")
        .map(|dir| dir.filter_map(|e| e.ok()).filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    if folders.is_empty() {
        return Err("Mount a folder in Open Minis first, then try again".into());
    }
    let mut options: Vec<&str> = folders.iter().map(String::as_str).collect();
    options.push("Cancel");
    let pick = ui::choose("Export the pairing file to which folder? Keep it private.", &options).await;
    if folders.contains(&pick) {
        std::fs::copy(PAIRING, format!("/var/minis/mounts/{pick}/{PAIRING}"))?;
        ui::log(format!("Saved {PAIRING} to {pick}"));
        ui::button(&format!("Exported to {pick} as {PAIRING}")).await;
    }
    Ok(())
}

async fn install_file(session: &mut Option<install::Signer>) -> Result<(), Box<dyn Error>> {
    let path = ui::file("Pick an IPA from your files").await;
    if path.is_empty() {
        return Ok(());
    }
    let result = match ensure_paired().await {
        Ok(()) => install::install(session, PAIRING, path.clone().into()).await,
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_file(path);
    result
}

async fn install_menu(session: &mut Option<install::Signer>) -> Result<(), Box<dyn Error>> {
    let apps = [
        ("SideStore (stable)", format!("{SS}/latest/download/SideStore.ipa")),
        ("SideStore (nightly)", format!("{SS}/download/nightly/SideStore.ipa")),
        ("LiveContainer + SideStore (stable)", format!("{LC}/latest/download/LiveContainer+SideStore.ipa")),
        ("LiveContainer + SideStore (nightly)", format!("{LC}/download/nightly/LiveContainer+SideStore.ipa")),
    ];
    let mut names: Vec<&str> = apps.iter().map(|a| a.0).collect();
    names.push("Back");
    let pick = ui::choose("What should be installed?", &names).await;
    let Some((name, url)) = apps.iter().find(|a| a.0 == pick) else {
        return Ok(());
    };
    ensure_paired().await?;
    ui::step(format!("Downloading {name}..."));
    run("wget", &["-q", "-O", "app.ipa", url]).await?;
    install::install(session, PAIRING, "app.ipa".into()).await
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let url = ui::start().await?;
    println!("Open {url}");
    if let Err(e) = run("minis-open", &[&url]).await {
        println!("Could not open the page automatically: {e}");
    }
    // Keep the LocalDevVPN status dot current.
    tokio::spawn(async {
        loop {
            let connect = tokio::net::TcpStream::connect((install::DEVICE, 49152));
            ui::vpn(matches!(tokio::time::timeout(Duration::from_secs(2), connect).await, Ok(Ok(_))));
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
    let mut session = None;
    if install::saved().is_some() {
        match install::sign_in().await {
            Ok(signer) => {
                session = Some(signer);
                ui::done();
            }
            Err(e) => ui::fail(e.to_string()),
        }
    }
    loop {
        let account = if session.is_some() { "Sign out" } else { "Sign in" };
        let pick = ui::choose("What would you like to do?", &[
            "Install an app", "Install IPA from Files", "Place pairing file", "Manage certificates",
            "Export pairing file", "Anisette server", "Pair again", account, "Quit",
        ]).await;
        ui::clear();
        let result = match pick.as_str() {
            "Install an app" => install_menu(&mut session).await,
            "Install IPA from Files" => install_file(&mut session).await,
            "Place pairing file" => match ensure_paired().await {
                Ok(()) => match install::place_pairing(PAIRING).await {
                    Ok(0) => Err("SideStore or LiveContainer is not installed".into()),
                    other => other.map(|_| ()),
                },
                Err(e) => Err(e),
            },
            "Manage certificates" => install::certificates(&mut session).await,
            "Pair again" => {
                let _ = std::fs::remove_file(PAIRING);
                ensure_paired().await
            }
            "Export pairing file" => export_pairing().await,
            "Anisette server" => install::anisette_setting().await,
            "Sign in" => install::sign_in().await.map(|signer| session = Some(signer)),
            "Sign out" => {
                session = None;
                install::forget();
                ui::account(None);
                Ok(())
            }
            "Quit" => return Ok(()),
            _ => Ok(()),
        };
        match result {
            Ok(()) => ui::done(),
            Err(e) => ui::fail(e.to_string()),
        }
    }
}

async fn pair(out: String) -> Result<(), Box<dyn Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port().to_string();

    let mut file = RpPairingFile::generate(NAME);
    let info = PairableHostInfo::generate(NAME, "Mac17,7");
    let id = file.identifier.clone();
    let txt: Vec<String> = info
        .mdns_txt_records(&id)
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();

    // iOS blocks multicast from the shell, so Minis advertises and forwards to us.
    let mut args = vec!["advertise", SERVICE, id.as_str(), port.as_str()];
    args.extend(txt.iter().map(String::as_str));
    run("minis-bonjour", &args).await?;

    let wav = std::env::current_dir()?.join("silence.wav");
    std::fs::write(&wav, silence())?;
    if let Err(e) = run("apple-player", &["play", &wav.to_string_lossy()]).await {
        eprintln!("Keep-alive audio failed, pairing may drop: {e}");
    }

    ui::log(format!("Open Settings > Privacy & Security > Developer Mode, then tap 'Pair with {NAME}'."));
    ui::log("Leave the audio player open.");

    let result = tokio::time::timeout(Duration::from_secs(540), async {
        let (stream, _) = listener.accept().await?;
        let mut host = PairableHost::new(RpPairingSocket::new_device(stream), info);
        host.accept(&mut file, |pin| async move {
            ui::code(pin.to_string());
            let title = format!("Pairing code: {pin}");
            ui::log(title.as_str());
            let args = ["schedule", "--title", title.as_str(), "--body", "Enter this code in Settings.", "--after", "1"];
            if let Err(e) = run("apple-notification", &args).await {
                ui::log(format!("No notification: {e}"));
            }
        })
        .await?;
        file.write_to_file(&out).await?;
        Ok::<_, Box<dyn Error>>(())
    })
    .await;

    ui::code("");
    // Only this program's advertisement is meant to be open.
    let _ = run("minis-bonjour", &["stop", "--all"]).await;
    let _ = std::fs::remove_file(&wav);
    result.map_err(|_| "timed out waiting for pairing")??;
    notify(&format!("Paired. Saved {out}. Return to Minis.")).await;
    Ok(())
}
