//! Reviewed non-interactive SSH connections for Files and Snippets.
use omassh_core::vault;
use omassh_terminal::askpass::{Channel, Password};

use std::{
    ffi::OsString,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{io::AsyncReadExt, time::timeout};

#[derive(Clone, PartialEq, Eq)]
pub struct Launch {
    pub client: PathBuf,
    pub args: Vec<OsString>,
    pub saved: Option<vault::Reference>,
    pub login: String,
}

pub fn command(launch: &Launch) -> Command {
    let mut cmd = Command::new(&launch.client);
    cmd.env("LC_ALL", "C")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

pub async fn password_channel(launch: &Launch) -> Result<Option<Channel>, String> {
    let Some(reference) = &launch.saved else {
        return Ok(None);
    };
    // Resolve config only after an explicit confirmation. A proxy must
    // never see an askpass channel intended for the final destination.
    let mut cmd = command(launch);
    cmd.arg("-G")
        .args(&launch.args)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let mut probe = tokio::process::Command::from(cmd);
    let check = async {
        let mut child = probe.kill_on_drop(true).spawn()?;
        let mut data = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .take(65537)
            .read_to_end(&mut data)
            .await?;
        Ok::<_, std::io::Error>((child.wait().await?, data))
    };
    let message = "Cannot verify the OpenSSH route.";
    let (status, data) = timeout(Duration::from_secs(5), check)
        .await
        .map_err(|_| message)?
        .map_err(|_| message)?;
    if !status.success() || data.len() > 65536 {
        return Err(message.into());
    }
    crate::connect::direct_login(std::str::from_utf8(&data).map_err(|_| message)?)?;
    let reference = reference.clone();
    let password = Password {
        helper: std::env::current_exe().map_err(|_| "Cannot locate the password helper.")?,
        login: launch.login.clone(),
        value: tokio::task::spawn_blocking(move || vault::read(&reference))
            .await
            .map_err(|_| "Cannot access the saved credential.")??,
    };
    Channel::open(password)
        .map(Some)
        .map_err(|_| "Cannot start the one-use password helper.".into())
}

impl crate::Shell {
    pub fn unattended_launch(
        &self,
        host: crate::Id,
        plan: &crate::connect::Plan,
    ) -> Result<Launch, &'static str> {
        let addr = self.ws.catalog.hosts[&host].addr.trim_matches(['[', ']']);
        Ok(Launch {
            client: self.client()?.to_owned(),
            args: plan.args.clone(),
            saved: plan.saved.clone(),
            login: format!("{}@{addr}", plan.connection.user),
        })
    }
}
