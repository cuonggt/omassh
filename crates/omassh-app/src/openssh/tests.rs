use super::*;

#[test]
fn version_keeps_only_the_openssh_identifier() {
    for name in ["OpenSSH_9.8", "OpenSSH_10.5p1", "OpenSSH_for_Windows_9.5p1"] {
        let banner = format!("{name}, additional details\r\n");
        assert_eq!(version(banner.as_bytes()).as_deref(), Some(name));
    }
    for line in [
        "",
        "missing OpenSSH_9.1",
        "Dropbear_9.1",
        "OpenSSH_9.",
        "OpenSSH_9.1p",
        "OpenSSH_1.1\x1b",
    ] {
        assert_eq!(version(line.as_bytes()), None);
    }
}

#[test]
fn only_microsofts_client_looks_for_an_agent_that_nobody_named() {
    let client = |version: &str| Client {
        executable: PathBuf::new(),
        version: version.into(),
        source: Source::Path,
    };
    for (version, expected) in [
        // There is no helper to ask here, and it only notices if it wants one.
        ("OpenSSH_for_Windows_9.5p2", Agent::MissingHelper),
        ("OpenSSH_10.6p2", Agent::NoSocket),
    ] {
        let environment = Environment {
            path: None,
            socket: None,
            fallback: vec![],
        };
        let service = client(version).microsoft();
        assert_eq!(
            future::block_on(environment.agent(None, service)),
            expected,
            "{version}"
        );
    }
}

#[test]
fn an_unsuccessful_listing_is_not_enough_to_call_an_agent_empty() {
    let mut reply = Response {
        code: Some(1),
        stdout: vec![],
        stderr: b"agent refused operation".to_vec(),
    };
    assert_eq!(reply.agent_status(), Agent::Failed);
    reply.stderr = b"The agent has no identities.\r\n".to_vec();
    assert_eq!(reply.agent_status(), Agent::Empty);
    reply.code = Some(2);
    assert_eq!(reply.agent_status(), Agent::Unreachable);
    reply.code = None;
    assert_eq!(reply.agent_status(), Agent::Failed);
}

#[test]
fn the_search_ignores_relative_and_duplicate_directories_and_puts_fallbacks_last() {
    let bin = env::temp_dir().join("program files");
    let other = bin.join("other");
    let path =
        env::join_paths([Path::new(""), Path::new("."), Path::new("bin"), &bin, &bin]).unwrap();
    let environment = Environment {
        path: Some(path),
        socket: None,
        fallback: vec![bin.clone(), other.clone()],
    };
    assert_eq!(
        environment.directories(),
        vec![(bin, Source::Path), (other, Source::Fallback)]
    );
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{fs, time::Instant};

    // Keep the runner's PATH, agent and SSH home out of every test, even
    // when the suite runs in parallel with a real desktop session.
    fn tools() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("omassh ssh ")
            .tempdir()
            .unwrap()
    }

    // A shell writes the file, never this process. Another test starting a
    // program at that moment would pass the open file on to it, and Linux
    // refuses to run a file that is still open for writing.
    fn tool(dir: &Path, name: &str, script: &str) {
        let write = r#"rm -f "$0" && printf '#!/bin/sh\n%s\n' "$1" > "$0" && chmod 700 "$0""#;
        let done = std::process::Command::new("/bin/sh")
            .args(["-c", write])
            .arg(dir.join(name))
            .arg(script)
            .status()
            .unwrap();
        assert!(done.success());
    }

    fn launch(path: &[&Path]) -> Environment {
        Environment {
            path: Some(env::join_paths(path).unwrap()),
            socket: Some("/test socket".into()),
            fallback: vec![],
        }
    }

    #[test]
    fn the_first_valid_client_uses_its_own_helper_and_only_the_helper_sees_the_agent() {
        let bad = tools();
        let good = tools();
        let last = tools();
        tool(bad.path(), SSH, "echo OpenSSH_8.0; exit 1");
        tool(bad.path(), ADD, "exit 2");
        tool(
            good.path(),
            SSH,
            r#"
            [ "$#" = 1 ] && [ "$1" = -V ] && [ -z "$SSH_AUTH_SOCK" ] || exit 1
            echo 'OpenSSH_10.5p1, other details' >&2
        "#,
        );
        tool(
            good.path(),
            ADD,
            r#"
            [ "$#" = 1 ] && [ "$1" = -l ] && [ "$SSH_AUTH_SOCK" = "/test socket" ] || exit 2
            [ "$SSH_ASKPASS_REQUIRE" = never ] && [ "$LC_ALL" = C ] || exit 1
            echo 'private-comment'
        "#,
        );
        tool(last.path(), SSH, "echo OpenSSH_9.0");
        let env = launch(&[bad.path(), good.path(), last.path()]);
        let report = future::block_on(env.inspect(TIMEOUT));
        assert_eq!(report.agent, Agent::Available);
        assert!(report.socket_set);
        assert_eq!(report.helper, Some(good.path().join(ADD)));
        assert_eq!(
            report.client,
            Ok(Client {
                executable: good.path().join(SSH),
                version: "OpenSSH_10.5p1".into(),
                source: Source::Path
            })
        );
        let debug = format!("{report:?}");
        assert!(!debug.contains("private-comment") && !debug.contains("/test socket"));
    }

    #[test]
    fn a_fallback_works_without_path_and_an_unset_socket_skips_the_helper() {
        let dir = tools();
        tool(dir.path(), SSH, "echo OpenSSH_9.1");
        tool(dir.path(), ADD, r#": > "$0.called""#);
        for path in [None, Some(OsString::new())] {
            let env = Environment {
                path: path.clone(),
                socket: None,
                fallback: vec![dir.path().into()],
            };
            let report = future::block_on(env.inspect(TIMEOUT));
            assert_eq!(report.path, path);
            assert_eq!(report.client.unwrap().source, Source::Fallback);
            assert!(!report.socket_set);
            assert_eq!(report.agent, Agent::NoSocket);
            assert!(!dir.path().join("ssh-add.called").exists());
        }
    }

    #[test]
    fn a_missing_client_and_an_unrecognized_banner_have_distinct_results() {
        let dir = tools();
        let check = || future::block_on(launch(&[dir.path()]).inspect(TIMEOUT));
        fs::write(dir.path().join(SSH), "not executable").unwrap();
        let report = check();
        assert_eq!(report.client, Err(Problem::Missing));
        assert_eq!(report.agent, Agent::MissingHelper);
        tool(dir.path(), SSH, "echo something-else");
        tool(
            dir.path(),
            ADD,
            "echo 'The agent has no identities.'; exit 1",
        );
        let report = check();
        assert_eq!(report.client, Err(Problem::Invalid));
        assert_eq!(report.agent, Agent::Empty);
    }

    #[test]
    fn a_separate_helper_can_report_a_stale_socket_without_hiding_the_client() {
        let client = tools();
        let helper = tools();
        tool(client.path(), SSH, "echo OpenSSH_9.1");
        tool(helper.path(), ADD, "exit 2");
        let report = future::block_on(launch(&[client.path(), helper.path()]).inspect(TIMEOUT));
        assert!(report.client.is_ok());
        assert_eq!(report.agent, Agent::Unreachable);
    }

    #[test]
    fn neither_a_stalled_client_nor_a_stalled_agent_can_hold_up_the_report() {
        let dir = tools();
        for tool_name in [SSH, ADD] {
            tool(dir.path(), tool_name, "exec /bin/sleep 10");
        }
        let start = Instant::now();
        let report = future::block_on(launch(&[dir.path()]).inspect(Duration::from_millis(100)));
        assert_eq!(report.client, Err(Problem::Timeout));
        assert_eq!(report.agent, Agent::Timeout);
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn a_noisy_wrapper_cannot_fill_a_pipe_or_leave_an_unbounded_report() {
        let dir = tools();
        tool(
            dir.path(),
            SSH,
            "printf '%200000s' x >&2; printf '%200000s' y",
        );
        let result = future::block_on(run(probe_command(&dir.path().join(SSH), "-V"))).unwrap();
        assert_eq!(result.code, Some(0));
        assert_eq!((result.stdout.len(), result.stderr.len()), (128, 128));
    }

    #[test]
    #[ignore = "requires OpenSSH in /usr/bin and a private Unix socket"]
    fn a_disposable_agent_reports_empty_then_loaded_then_unreachable() {
        // Keep the Unix socket path short, even on macOS with a long TMPDIR.
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let socket = dir.path().join("agent.sock");
        let key = dir.path().join("test-key");
        let mut agent = Command::new("/usr/bin/ssh-agent")
            .args(["-D", "-a"])
            .arg(&socket)
            .env_remove("SSH_AUTH_SOCK")
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let start = Instant::now();
        while !socket.exists() {
            assert!(agent.try_status().unwrap().is_none() && start.elapsed() < TIMEOUT);
            std::thread::sleep(Duration::from_millis(10));
        }
        let check = || {
            let env = Environment {
                path: Some("/usr/bin:/bin:/usr/sbin:/sbin".into()),
                socket: Some(socket.clone().into_os_string()),
                fallback: vec![],
            };
            future::block_on(env.inspect(TIMEOUT))
        };
        let report = check();
        assert_eq!(report.client.unwrap().executable, Path::new("/usr/bin/ssh"));
        assert_eq!(report.agent, Agent::Empty);

        // Only the private agent above ever receives this disposable key.
        for cmd in [
            std::process::Command::new("/usr/bin/ssh-keygen")
                .args(["-q", "-t", "ed25519", "-C", "test", "-N", "", "-f"])
                .arg(&key),
            std::process::Command::new(report.helper.unwrap()).arg(&key),
        ] {
            let result = cmd
                .env("SSH_AUTH_SOCK", &socket)
                .env("SSH_ASKPASS_REQUIRE", "never")
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(result.status.success());
        }
        fs::remove_file(&key).unwrap();
        assert_eq!(check().agent, Agent::Available);
        agent.kill().unwrap();
        future::block_on(agent.status()).unwrap();
        assert_eq!(check().agent, Agent::Unreachable);
    }
}
