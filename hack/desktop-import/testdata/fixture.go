// Produce a scratch database through the same writer used by the Go CLI.
package main

import (
	"github.com/cuonggt/omassh/internal/store"
	"os"
)

func main() {
	if len(os.Args) != 2 {
		panic("Specify a new database path")
	}
	f, err := os.OpenFile(os.Args[1], os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		panic(err)
	}
	f.Close()
	db, err := store.Open(os.Args[1])
	if err != nil {
		panic(err)
	}
	defer db.Close()
	err = db.PutAll(
		[]store.Group{
			{ID: "prod", Name: "Production", CredentialID: "key"},
			{ID: "east", Name: "US East", ParentID: "prod", ProxyJump: "edge-01"},
			{ID: "test", Name: "Staging", CredentialID: "agent"},
		},
		[]store.Host{
			{ID: "web", Name: "web-01", Addr: "10.0.1.11", Port: 2222, GroupID: "east", Tags: []string{"api", "nginx"}},
			{ID: "db", Name: "db-01", Addr: "10.0.1.12", GroupID: "east", User: "postgres"},
			{ID: "edge", Name: "edge-01", Addr: "192.0.2.18", User: "ops"},
			{ID: "lab", Name: "lab", Addr: "2001:db8::2", CredentialID: "abc123"},
			{ID: "test", Name: "web-stage", Addr: "192.0.2.23", GroupID: "test"},
		},
		[]store.Forward{
			{ID: "local", HostID: "db", Kind: store.ForwardLocal, ListenPort: 15432, Dest: "db.internal", DestPort: 5432},
			{ID: "remote", HostID: "test", Kind: store.ForwardRemote, ListenPort: 8000, Dest: "::1", DestPort: 8080},
			{ID: "dynamic", HostID: "edge", Kind: store.ForwardDynamic, Listen: "::1", ListenPort: 1080},
		},
		[]store.Credential{
			{ID: "abc123", Name: "Lab login", Kind: store.CredentialPassword, User: "alex"},
			{ID: "agent", Name: "Development", Kind: store.CredentialAgent, User: "dev"},
			{ID: "key", Name: "Prod deploy", Kind: store.CredentialKey, User: "deploy", Identity: "~/.ssh/omassh_fixture_key"},
		},
		[]store.Snippet{{ID: "secret", Name: "Only in Go", Script: "private snippet body"}},
	)
	if err != nil {
		panic(err)
	}
}
