package main

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	bolt "go.etcd.io/bbolt"
)

func TestReadingAnOlderFileNeverCreatesNewBucketsOrCopiesUnknownFields(t *testing.T) {
	path := filepath.Join(t.TempDir(), "omassh.db")
	db, err := bolt.Open(path, 0600, nil)
	if err != nil {
		t.Fatal(err)
	}
	err = db.Update(func(tx *bolt.Tx) error {
		if _, err := tx.CreateBucket([]byte("groups")); err != nil {
			return err
		}
		b, err := tx.CreateBucket([]byte("hosts"))
		if err != nil {
			return err
		}
		return b.Put([]byte("old"), []byte(`{"id":"old","name":"development","addr":"localhost","password":"must stay behind"}`))
	})
	if err != nil {
		t.Fatal(err)
	}
	if err = db.Close(); err != nil {
		t.Fatal(err)
	}
	before, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	s, err := read(path)
	if err != nil {
		t.Fatal(err)
	}
	out, err := json.Marshal(s)
	if err != nil || len(s.Hosts) != 1 || s.Credentials == nil || bytes.Contains(out, []byte("must stay behind")) {
		t.Fatal("unexpected fields in snapshot")
	}
	after, err := os.ReadFile(path)
	if err != nil || !bytes.Equal(before, after) {
		t.Fatal("read changed the CLI database")
	}
}

func TestMissingAndBrokenFilesAreLeftAlone(t *testing.T) {
	path := filepath.Join(t.TempDir(), "missing.db")
	if _, err := read(path); err == nil {
		t.Fatal("accepted a missing file")
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatal("created a database")
	}
	if err := os.WriteFile(path, []byte("broken"), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := read(path); err == nil {
		t.Fatal("accepted a malformed file")
	}
	if data, err := os.ReadFile(path); err != nil || string(data) != "broken" {
		t.Fatal("changed a malformed file")
	}
}
