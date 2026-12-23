use omassh_core::ssh_config::{Alias, Route, read};
use std::{fs, path::Path};

/// Writes each file below `dir`, then reads the one called `config`. The home
/// folder is `dir` as well.
fn load(dir: &Path, files: &[(&str, &str)]) -> Result<Vec<Alias>, &'static str> {
    for (name, text) in files {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        // ssh refuses an included file that anyone else could change.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
    read(&dir.join("config"), Some(dir))
}

const SSH: &str = if cfg!(windows) {
    r"C:\Windows\System32\OpenSSH\ssh.exe"
} else {
    "/usr/bin/ssh"
};

fn names(found: &[Alias]) -> Vec<&str> {
    found.iter().map(|a| a.name.as_str()).collect()
}

fn found(text: &str) -> Vec<Alias> {
    load(tempfile::tempdir().unwrap().path(), &[("config", text)]).unwrap()
}

#[test]
fn every_plain_name_is_a_machine_and_a_pattern_is_only_settings() {
    let hosts = found(
        "Host web1 web2 # web3\n  HostName %h.internal\n  User deploy\n\
         Host db-* !db-old ? 10.0.*\n  User postgres\n\
         Match host bastion\n  User root\n\
         Host web1\n  Port 2222\n\
         Host behind\n  HostName 2001:db8::1\n  Port 2200\n  ProxyJump ops@edge:2222\n\
         Host *\n  User admin\n",
    );
    assert_eq!(names(&hosts), ["web1", "web2", "behind"]);
    assert_eq!(hosts[0].destination(), "deploy@web1.internal:2222");
    assert_eq!(hosts[1].destination(), "deploy@web2.internal");
    assert_eq!(hosts[2].destination(), "admin@[2001:db8::1]:2200");
    assert_eq!(hosts[2].route, Route::Jump("ops@edge:2222".into()));
}

#[test]
fn each_name_leads_where_ssh_says_it_does() {
    use std::{collections::HashMap, process::Command};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let folder = dir.to_str().unwrap();
    let config = [
        "Include ",
        folder,
        "/team/*.conf\n",
        r#"
HOST = "quoted" tabbed # not-a-host
	hostname="10.0.0.3"
  uSeR = bob
  Port=2203 # trailing
Host first
  HostName 10.0.0.1
  HostName 10.0.0.2
  Port 22
  Port 2222
Host by-address
  HostName 10.0.0.5
Match host 10.0.0.5
  User from-the-address
Match originalhost BY-ADDRESS
  Port 2205
Match host=shared
  User from-one-word
Match !host by-address,shared originalhost other
  User from-everyone-else
Match host "sha*,!shared-2"
  Port 2300
Match exec "false"
  User only-sometimes
Match user nobody-at-all
  Port 9
Host shared shared-2 other
  HostName %h.internal
Host percent
  HostName %%x.%h
Host Mixed
  HostName 10.0.0.7
Host bastion
  ProxyJump none
Host direct
  ProxyCommand none
Host program
  ProxyCommand nc "%h" %p
Host jumps
  ProxyJump ops@edge:2222 # the far side
Host outer
  Include "#,
        folder,
        "/only-for-outer\nHost * !first !mixed\n  ProxyJump bastion\n",
    ]
    .concat()
    // Editors on Windows leave these, and ssh ignores them.
    .replace("bob\n", "bob\r\n");
    let hosts = load(
        dir,
        &[
            ("config", config.as_str()),
            ("team/a.conf", "Port 2999\nHost team\n  HostName 10.2.0.1\n"),
            ("team/b.conf", "Host tabbed\n  User from-a-file\n"),
            ("team/.hidden.conf", "Host hidden\n"),
            ("only-for-outer", "User inside\nHost inner\n  User x\n"),
        ],
    )
    .unwrap();
    assert_eq!(
        names(&hosts),
        [
            "team",
            "tabbed",
            "quoted",
            "first",
            "by-address",
            "shared",
            "shared-2",
            "other",
            "percent",
            "Mixed",
            "bastion",
            "direct",
            "program",
            "jumps",
            "outer",
        ]
    );
    let ask = |name: &str| -> HashMap<String, String> {
        let out = Command::new(SSH)
            .arg("-F")
            .arg(dir.join("config"))
            .args(["-G", name])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(key, value)| (key.into(), value.into()))
            .collect()
    };
    let me = &ask("named-nowhere")["user"];
    for host in &hosts {
        let ssh = ask(&host.name);
        let route = match (ssh.get("proxyjump"), ssh.get("proxycommand")) {
            (Some(jump), _) => Route::Jump(jump.clone()),
            (_, Some(_)) => Route::Command,
            _ => Route::Direct,
        };
        let user = if host.user.is_empty() { me } else { &host.user };
        assert_eq!(
            (
                host.host.to_lowercase(),
                host.port.unwrap_or(22).to_string(),
                user,
                &host.route,
            ),
            (
                ssh["hostname"].clone(),
                ssh["port"].clone(),
                &ssh["user"],
                &route,
            ),
            "{}",
            host.name
        );
    }
}

#[test]
fn included_files_are_found_from_the_config_folder_and_the_home_folder() {
    let temp = tempfile::tempdir().unwrap();
    // Microsoft's ssh takes either slash after the `~`.
    let tools = if cfg!(windows) { r"~\tools" } else { "~/tools" };
    let config =
        format!("Include parts/* nowhere\ninclude {tools}/ssh_config \"with space\"\nHost last\n");
    let hosts = load(
        temp.path(),
        &[
            ("config", config.as_str()),
            ("parts/20-home", "Host home\n"),
            ("parts/10-work", "Host work\nInclude parts/deeper/more\n"),
            ("parts/.draft", "Host draft\n"),
            ("parts/deeper/more", "Host more\nInclude ~/tools/*.d/x\n"),
            ("tools/ssh_config", "Host tool\n"),
            ("tools/a.d/x", "Host deepest\n"),
            ("with space", "Host spaced\n"),
        ],
    )
    .unwrap();
    // `more` is included from below `Host work`, so ssh reads it for work alone.
    assert_eq!(names(&hosts), ["work", "home", "tool", "spaced", "last"]);
}

#[test]
fn a_config_that_cannot_be_read_says_what_to_do() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let error = |files: &[(&str, &str)]| load(dir, files).unwrap_err();
    assert!(error(&[]).contains("No SSH config"));
    assert!(error(&[("config", "Include config\nHost web\n")]).contains("Include lines"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("loop", dir.join("loop")).unwrap();
        assert!(error(&[("config", "Include loop\n")]).contains("includes"));
    }
    fs::remove_file(dir.join("config")).unwrap();
    fs::create_dir(dir.join("config")).unwrap();
    assert!(error(&[]).contains("permissions"));
}

#[test]
fn a_line_ssh_would_refuse_adds_no_machine() {
    let hosts = found("Host \"open\n  User a\nHost\nHost \"\" fine\n  Port 0\n  Port x\n");
    assert_eq!(names(&hosts), ["fine"]);
    assert_eq!(hosts[0].destination(), "fine");
}
