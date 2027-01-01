//! Signs, installs, places the pairing file and manages certificates.
use crate::ui;
use idevice::remote_pairing::{
    RemotePairingClient, RpPairingFile, RpPairingSocket, connect_tls_psk_tunnel_native,
};
use idevice::{
    RsdService, afc::opcode::AfcFopenMode, house_arrest::HouseArrestClient,
    installation_proxy::InstallationProxyClient, lockdown::LockdownClient, rsd::RsdHandshake,
    tcp::{adapter::Adapter, handle::AdapterHandle},
};
use isideload::{
    anisette::remote_v3::RemoteV3AnisetteProvider,
    auth::apple_account::{AppleAccount, TwoFactorCallbackParams, TwoFactorCallbackResponse},
    dev::{certificates::CertificatesApi, developer_session::DeveloperSession, devices::DevicesApi},
    sideload::{sideloader::Sideloader, SideloaderBuilder, builder::MaxCertsBehavior, install::install_app_rsd},
    util::{callbacks::{ExtensionsBehaviorCallbackBox, MaxCertsCallbackBox}, fs_storage::FsStorage},
};
use std::{error::Error, io::Write, os::unix::fs::OpenOptionsExt, path::PathBuf};
use tokio::net::TcpStream;

pub type Signer = Sideloader<MaxCertsCallbackBox, ExtensionsBehaviorCallbackBox>;
pub const DEVICE: &str = "10.7.0.1";
// SideStore's own servers, from its official list. Tried in order.
const ANISETTE: [&str; 4] = [
    "ani.sidestore.io",
    "new.ani.sidestore.io",
    "ani.sidestore.app",
    "ani.sidestore.zip",
];

async fn connect(pairing: &str) -> Result<(AdapterHandle, RsdHandshake), Box<dyn Error>> {
    ui::step("Connecting to the device...");
    let mut file = RpPairingFile::read_from_file(pairing).await?;
    let stream = TcpStream::connect((DEVICE, 49152)).await?;
    let mut rpc = RemotePairingClient::new(RpPairingSocket::new(stream), "mypair");
    rpc.connect(&mut file, async || "000000".to_string()).await?;
    let port = rpc.create_tcp_listener().await?;
    let stream = TcpStream::connect((DEVICE, port)).await?;
    let tunnel = connect_tls_psk_tunnel_native(stream, rpc.encryption_key()).await?;
    let client = tunnel.info.client_address.parse()?;
    let server = tunnel.info.server_address.parse()?;
    let rsd_port = tunnel.info.server_rsd_port;
    let mut handle = Adapter::new(Box::new(tunnel.into_inner()), client, server).to_async_handle();
    let mut rsd = RsdHandshake::new(handle.connect(rsd_port).await?).await?;

    Ok((handle, rsd))
}

fn home() -> Result<PathBuf, Box<dyn Error>> {
    let dir = PathBuf::from(std::env::var("HOME")?).join(".mypair");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// The saved email and password, if the user chose to keep them.
pub fn saved() -> Option<(String, String)> {
    serde_json::from_slice(&std::fs::read(home().ok()?.join("account.json")).ok()?).ok()
}

pub fn forget() {
    if let Ok(dir) = home() {
        let _ = std::fs::remove_file(dir.join("account.json"));
    }
}

fn save(email: &str, password: &str) -> Result<(), Box<dyn Error>> {
    forget();
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(home()?.join("account.json"))?;
    file.write_all(&serde_json::to_vec(&(email, password))?)?;
    Ok(())
}

pub async fn anisette_setting() -> Result<(), Box<dyn Error>> {
    let path = home()?.join("anisette");
    let current = std::fs::read_to_string(&path).unwrap_or_else(|_| "Automatic".into());
    let mut options = vec!["Automatic"];
    options.extend(ANISETTE);
    options.extend(["Custom", "Back"]);
    let mut pick = ui::choose(&format!("Anisette server. Now: {current}"), &options).await;
    if pick == "Back" || pick.is_empty() {
        return Ok(());
    }
    if pick == "Automatic" {
        let _ = std::fs::remove_file(path);
        return Ok(());
    }
    if pick == "Custom" {
        pick = ui::ask("Server address, such as ani.example.com").await;
    }
    let host = pick.trim().trim_start_matches("https://").trim_end_matches('/');
    if !host.starts_with(|c: char| c.is_ascii_alphanumeric()) || host.contains("://") || host.contains(char::is_whitespace) {
        return Err("Enter an https server address".into());
    }
    std::fs::write(path, host)?;
    ui::log(format!("{host} will be used at the next sign-in."));
    Ok(())
}

fn servers() -> Vec<String> {
    match home().and_then(|d| Ok(std::fs::read_to_string(d.join("anisette"))?)) {
        Ok(host) => vec![host],
        Err(_) => ANISETTE.iter().map(|s| s.to_string()).collect(),
    }
}

pub async fn sign_in() -> Result<Signer, Box<dyn Error>> {
    let stored = saved();
    let (email, password) = match stored.clone() {
        Some(login) => login,
        None => (
            ui::ask("Apple ID email").await.trim().to_lowercase(),
            ui::secret("Apple ID password").await,
        ),
    };
    let two_factor = async |p: TwoFactorCallbackParams| {
        if p.unknown {
            ui::log("That method failed. Enter d to send a code to your devices.");
        }
        let code = ui::ask("2FA code (or d to send it to your devices)").await;
        Ok(if code == "d" {
            TwoFactorCallbackResponse::SendToDevices
        } else {
            TwoFactorCallbackResponse::SubmitCode(code)
        })
    };
    let home = home()?;
    let mut signed_in = None;
    let mut last_error = String::new();
    for server in servers() {
        ui::step(format!("Signing in using {server}..."));
        let anisette = RemoteV3AnisetteProvider::default_provider()
            .map_err(|e| e.to_string())?
            .set_url(&format!("https://{server}"))
            .set_storage(Box::new(FsStorage::new(home.join(server.replace(['/', ':'], "_")))));
        let result = AppleAccount::builder(&email)
            .anisette_provider(anisette)
            .login(&password, two_factor)
            .await;
        match result {
            Ok(account) => {
                signed_in = Some(account);
                break;
            }
            Err(e) => {
                last_error = e.to_string();
                // Only a server problem is worth trying elsewhere. A wrong
                // password must not be retried, or Apple may lock the account.
                if !last_error.contains("Failed to get anisette data") {
                    // Never replay a saved password that may be wrong.
                    forget();
                    return Err(last_error.into());
                }
                ui::log(format!("{server} is unavailable."));
            }
        }
    }
    let mut account = signed_in.ok_or(last_error)?;

    let session = DeveloperSession::from_account(&mut account)
        .await
        .map_err(|e| e.to_string())?;
    if stored.is_none() {
        let keep = ui::choose("Stay signed in? This stores your password unencrypted on this device.", &["Save password", "Don't save"]).await;
        if keep == "Save password" {
            if let Err(e) = save(&email, &password) {
                ui::log(format!("Could not save sign-in: {e}"));
            }
        }
    }
    ui::account(Some(email.clone()));
    Ok(SideloaderBuilder::<MaxCertsCallbackBox, ExtensionsBehaviorCallbackBox>::new(session, email.clone())
        .storage(Box::new(FsStorage::new(home)))
        .machine_name("mypair".to_string())
        .max_certs_behavior(MaxCertsBehavior::Error)
        .build())
}

pub async fn install(session: &mut Option<Signer>, pairing: &str, ipa: PathBuf) -> Result<(), Box<dyn Error>> {
    let (mut handle, mut rsd) = connect(pairing).await?;
    let mut lockdown = LockdownClient::connect_rsd(&mut handle, &mut rsd).await?;
    let udid = lockdown.get_value(Some("UniqueDeviceID"), None).await?;
    let udid = udid.as_string().ok_or("no UDID")?.to_string();

    if session.is_none() {
        *session = Some(sign_in().await?);
    }
    let signer = session.as_mut().ok_or("not signed in")?;
    ui::step("Signing...");
    let team = signer.get_team().await.map_err(|e| e.to_string())?;
    signer
        .get_dev_session()
        .ensure_device_registered(&team, "iPhone", &udid, None)
        .await
        .map_err(|e| e.to_string())?;
    let (app, _) = signer
        .sign_app(ipa, Some(team), None::<fn(f32) -> std::future::Ready<()>>, None, Some(&udid))
        .await
        .map_err(|e| e.to_string())?;

    // The tunnel can drop while signing, so open a new one.
    let (mut handle, mut rsd) = connect(pairing).await?;
    ui::step("Installing...");
    install_app_rsd(&mut handle, &mut rsd, &app, ui::progress)
        .await
        .map_err(|e| e.to_string())?;
    if let Err(e) = place_pairing(pairing).await {
        return Err(format!("App installed, but the pairing file was not placed: {e}. Use Place pairing file.").into());
    }
    ui::log("Done. Trust your account in Settings > General > VPN & Device Management.");
    Ok(())
}

/// Writes the pairing file into every installed SideStore or LiveContainer.
pub async fn place_pairing(pairing: &str) -> Result<usize, Box<dyn Error>> {
    let (mut handle, mut rsd) = connect(pairing).await?;
    ui::step("Placing the pairing file...");
    let bytes = std::fs::read(pairing)?;
    let mut proxy = InstallationProxyClient::connect_rsd(&mut handle, &mut rsd).await?;
    let apps = proxy.get_apps(Some("User"), None).await?;
    let mut placed = 0;
    for id in apps.keys() {
        let dir = if id.starts_with("com.SideStore.SideStore") {
            "/Documents"
        } else if id.starts_with("com.kdt.livecontainer") {
            "/Documents/SideStore/Documents"
        } else {
            continue;
        };
        let arrest = HouseArrestClient::connect_rsd(&mut handle, &mut rsd).await?;
        let mut afc = arrest.vend_documents(id.clone()).await?;
        afc.mk_dir(dir).await?;
        for name in ["ALTPairingFile.mobiledevicepairing", "PairingFile_RemoteRP.plist"] {
            let mut file = afc.open(format!("{dir}/{name}"), AfcFopenMode::Wr).await?;
            file.write_entire(&bytes).await?;
            file.close().await?;
        }
        ui::log(format!("Pairing file placed in {id}"));
        placed += 1;
    }
    Ok(placed)
}

pub async fn certificates(session: &mut Option<Signer>) -> Result<(), Box<dyn Error>> {
    if session.is_none() {
        *session = Some(sign_in().await?);
    }
    let signer = session.as_mut().ok_or("not signed in")?;
    let team = signer.get_team().await.map_err(|e| e.to_string())?;
    loop {
        ui::step("Loading certificates...");
        let certs = signer
            .get_dev_session()
            .list_ios_certs(&team)
            .await
            .map_err(|e| e.to_string())?;
        ui::done();
        let labels: Vec<String> = certs
            .iter()
            .enumerate()
            .map(|(i, c)| format!(
                "{}. {} ({})",
                i + 1,
                c.name.as_deref().unwrap_or("Certificate"),
                c.machine_name.as_deref().unwrap_or("unknown device"),
            ))
            .collect();
        let mut options: Vec<&str> = labels.iter().map(String::as_str).collect();
        options.push("Back");
        let pick = ui::choose("Tap a certificate to revoke it", &options).await;
        let Some(i) = labels.iter().position(|l| *l == pick) else {
            return Ok(());
        };
        let serial = certs[i].serial_number.clone().ok_or("no serial number")?;
        let warning = format!("Revoke {pick}? Apps signed with it may stop opening.");
        if ui::choose(&warning, &["Cancel", "Revoke"]).await == "Revoke" {
            signer
                .get_dev_session()
                .revoke_development_cert(&team, &serial, None)
                .await
                .map_err(|e| e.to_string())?;
            ui::log("Certificate revoked.");
        }
    }
}
