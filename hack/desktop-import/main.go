// Command desktop-import is a one-way bridge from the CLI's bbolt file.
// Never use store.Open here. It creates missing buckets even on an old store.
package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"os"
	"time"
	"unicode/utf8"

	"github.com/cuonggt/omassh/internal/store"
	bolt "go.etcd.io/bbolt"
)

// Only export fields the desktop understands. In particular, never include
// snippet bodies, unknown JSON fields, or values from the keychain.
type snapshot struct {
	Version     int                `json:"version"`
	Hosts       []store.Host       `json:"hosts"`
	Groups      []store.Group      `json:"groups"`
	Credentials []store.Credential `json:"credentials"`
	Tunnels     []store.Forward    `json:"tunnels"`
	Forwards    int                `json:"forwards"`
	Snippets    int                `json:"snippets"`
	History     int                `json:"history"`
}

var invalid = errors.New("invalid Omassh database")

func records[T any](bucket *bolt.Bucket, id func(T) string) ([]T, error) {
	out := []T{}
	if bucket == nil {
		return out, nil
	}
	err := bucket.ForEach(func(k, v []byte) error {
		var item T
		if !utf8.Valid(v) || json.Unmarshal(v, &item) != nil || len(k) == 0 || !bytes.Equal(k, []byte(id(item))) {
			return invalid
		}
		out = append(out, item)
		return nil
	})
	return out, err
}

func read(path string) (snapshot, error) {
	var s snapshot
	info, err := os.Stat(path)
	if err != nil || !info.Mode().IsRegular() || info.Size() == 0 {
		return s, invalid
	}
	db, err := bolt.Open(path, 0, &bolt.Options{ReadOnly: true, Timeout: 2 * time.Second})
	if err != nil {
		return s, err
	}
	defer db.Close()
	err = db.View(func(tx *bolt.Tx) error {
		hosts, groups := tx.Bucket([]byte("hosts")), tx.Bucket([]byte("groups"))
		if hosts == nil || groups == nil {
			return invalid
		}
		s.Version = 1
		var err error
		s.Hosts, err = records(hosts, func(h store.Host) string { return h.ID })
		if err != nil {
			return err
		}
		s.Groups, err = records(groups, func(g store.Group) string { return g.ID })
		if err != nil {
			return err
		}
		s.Credentials, err = records(tx.Bucket([]byte("credentials")), func(c store.Credential) string { return c.ID })
		if err != nil {
			return err
		}
		s.Tunnels, err = records(tx.Bucket([]byte("forwards")), func(f store.Forward) string { return f.ID })
		if err != nil {
			return err
		}
		for name, count := range map[string]*int{"stats": &s.History, "forwards": &s.Forwards, "snippets": &s.Snippets} {
			if b := tx.Bucket([]byte(name)); b != nil {
				*count = b.Stats().KeyN
			}
		}
		return nil
	})
	return s, err
}

func main() {
	if len(os.Args) != 2 {
		os.Exit(2)
	}
	// A damaged page tree or a stalled mount must not strand a preview.
	deadline := time.AfterFunc(20*time.Second, func() { os.Exit(4) })
	defer deadline.Stop()
	s, err := read(os.Args[1])
	if errors.Is(err, bolt.ErrTimeout) {
		os.Exit(3)
	}
	if err != nil || json.NewEncoder(os.Stdout).Encode(s) != nil {
		os.Exit(1)
	}
}
