//go:build darwin || linux

// A short-lived loopback server for the opt-in GPUI test. Run only in a
// new private directory. It accepts the freshly generated client key and
// an interactive PTY request. The opt-in password fixture substitutes a
// single random password for the client key and sends it down the test pipe.
package main

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/pem"
	"fmt"
	"io"
	"log"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"time"

	"github.com/creack/pty"
	ssh "github.com/gliderlabs/ssh"
	"github.com/pkg/sftp"
	gossh "golang.org/x/crypto/ssh"
)

func check(err error) {
	if err != nil {
		log.Fatal(err)
	}
}

func shell(s ssh.Session) {
	request, windows, ok := s.Pty()
	if !ok || s.RawCommand() != "" {
		s.Exit(1)
		return
	}
	ctx, cancel := context.WithCancel(s.Context())
	defer cancel()
	cmd := exec.CommandContext(ctx, "/bin/sh", "-i")
	cmd.Env = []string{"TERM=" + request.Term, "HOME=" + os.Getenv("PWD"), "PATH=/usr/bin:/bin:/usr/sbin:/sbin", "PS1=omassh $ ", "LANG=en_US.UTF-8"}
	size := func(w ssh.Window) *pty.Winsize { return &pty.Winsize{Cols: uint16(w.Width), Rows: uint16(w.Height)} }
	tty, err := pty.StartWithSize(cmd, size(request.Window))
	if err != nil {
		s.Exit(1)
		return
	}
	defer tty.Close()
	go func() {
		for {
			select {
			case <-ctx.Done():
				return
			case w, ok := <-windows:
				if !ok {
					return
				}
				_ = pty.Setsize(tty, size(w))
			}
		}
	}()
	go func() { _, _ = io.Copy(tty, s); cancel() }()
	_, _ = io.Copy(s, tty)
	_ = cmd.Wait()
	_ = s.Exit(cmd.ProcessState.ExitCode())
}

// The snippet fixture accepts only the generated client key. Require the
// production non-interactive protocol so an accidental PTY fails the test.
func script(s ssh.Session) {
	if s.RawCommand() == "" {
		shell(s)
		return
	}
	if _, _, ok := s.Pty(); ok || s.RawCommand() != "sh -s" {
		_ = s.Exit(2)
		return
	}
	data, err := io.ReadAll(io.LimitReader(s, (1<<20)+2))
	if err != nil || len(data) > 1<<20+1 || !bytes.HasSuffix(data, []byte("\n")) {
		_ = s.Exit(3)
		return
	}
	cmd := exec.CommandContext(s.Context(), "/bin/sh", "-s")
	cmd.Env = []string{"PATH=/usr/bin:/bin", "HOME=" + os.Getenv("PWD"), "USER=" + s.User()}
	cmd.Stdin = bytes.NewReader(data)
	cmd.Stdout = s
	cmd.Stderr = s.Stderr()
	status := 0
	if err := cmd.Run(); err != nil {
		status = 1
		if cmd.ProcessState != nil {
			status = cmd.ProcessState.ExitCode()
		}
	}
	_ = s.Exit(status)
}

func main() {
	dir, err := os.Getwd()
	check(err)
	info, err := os.Stat(dir)
	check(err)
	entries, err := os.ReadDir(dir)
	check(err)
	if info.Mode().Perm()&0077 != 0 || len(entries) != 0 {
		log.Fatal("use a new private directory")
	}
	_, host, err := ed25519.GenerateKey(rand.Reader)
	check(err)
	signer, err := gossh.NewSignerFromKey(host)
	check(err)
	pub, client, err := ed25519.GenerateKey(rand.Reader)
	check(err)
	allow, err := gossh.NewPublicKey(pub)
	check(err)
	block, err := gossh.MarshalPrivateKey(client, "loopback")
	check(err)
	check(os.WriteFile("test-key", pem.EncodeToMemory(block), 0600))
	listener, err := net.Listen("tcp4", "127.0.0.1:0")
	check(err)
	port := listener.Addr().(*net.TCPAddr).Port
	pinned := fmt.Sprintf("[127.0.0.1]:%d %s", port, gossh.MarshalAuthorizedKey(signer.PublicKey()))
	check(os.WriteFile("known_hosts", []byte(pinned), 0600))
	config := fmt.Sprintf("Host *\n UserKnownHostsFile %q\n GlobalKnownHostsFile /dev/null\n StrictHostKeyChecking yes\n UpdateHostKeys no\n BatchMode yes\n IdentityAgent none\n", filepath.Join(dir, "known_hosts"))
	server := ssh.Server{
		Handler:          shell,
		MaxTimeout:       3 * time.Minute,
		PublicKeyHandler: func(c ssh.Context, k ssh.PublicKey) bool { return c.User() == "tester" && ssh.KeysEqual(k, allow) },
	}
	if len(os.Args) == 2 && os.Args[1] == "--snippets" {
		server.Handler = script
		server.PublicKeyHandler = func(c ssh.Context, k ssh.PublicKey) bool {
			switch c.User() {
			case "tester", "worker", "slow", "failed":
				return ssh.KeysEqual(k, allow)
			}
			return false
		}
	}
	if len(os.Args) == 2 && os.Args[1] == "--sftp" {
		// Shared between connections but completely isolated from the host FS.
		storage := sftp.InMemHandler()
		server.SubsystemHandlers = map[string]ssh.SubsystemHandler{
			"sftp": func(session ssh.Session) {
				handler := sftp.NewRequestServer(session, storage)
				defer handler.Close()
				_ = handler.Serve()
			},
		}
	}
	if len(os.Args) == 2 && os.Args[1] == "--password" {
		var token [20]byte
		_, err = rand.Read(token[:])
		check(err)
		password := fmt.Sprintf("%x", token)
		server.PublicKeyHandler = nil
		server.PasswordHandler = func(c ssh.Context, p string) bool { return c.User() == "tester" && p == password }
		fmt.Println(password)
	}
	// The jump probe may forward only to this same disposable listener.
	if len(os.Args) == 2 && (os.Args[1] == "--jump" || os.Args[1] == "--tunnels") {
		server.ChannelHandlers = map[string]ssh.ChannelHandler{
			"session":      ssh.DefaultSessionHandler,
			"direct-tcpip": ssh.DirectTCPIPHandler,
		}
		server.LocalPortForwardingCallback = func(_ ssh.Context, host string, p uint32) bool {
			return host == "127.0.0.1" && p == uint32(port)
		}
		config += fmt.Sprintf(" IdentityFile %q\n IdentitiesOnly yes\n", filepath.Join(dir, "test-key"))
		config += "Host fixture-jump\n HostName 127.0.0.1\n"
		config += fmt.Sprintf("Host fixture-destination\n HostName 127.0.0.1\n Port %d\n ProxyJump tester@fixture-jump:%d\n", port, port)
	}
	if len(os.Args) == 2 && os.Args[1] == "--tunnels" {
		reverse := &ssh.ForwardedTCPHandler{}
		server.RequestHandlers = map[string]ssh.RequestHandler{
			"tcpip-forward":        reverse.HandleSSHRequest,
			"cancel-tcpip-forward": reverse.HandleSSHRequest,
		}
		server.ReversePortForwardingCallback = func(_ ssh.Context, host string, p uint32) bool {
			return host == "127.0.0.1" && p >= 1024 && p != uint32(port)
		}
	}
	check(os.WriteFile("ssh_config", []byte(config), 0600))
	server.AddHostKey(signer)
	go func() { _, _ = io.Copy(io.Discard, os.Stdin); _ = server.Close() }()
	time.AfterFunc(3*time.Minute, func() { _ = server.Close() })
	fmt.Println(port)
	_ = server.Serve(listener)
}
