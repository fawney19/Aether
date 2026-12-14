package main

import (
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestInstalledPagesOmitLongIntroductions(t *testing.T) {
	f := setup(t)
	program := []byte("sample") // list endpoint never starts this fixture
	for i := 1; i <= 64; i++ {
		ver := fmt.Sprint(i)
		path := filepath.Join(f.m.s.staging, "demo", ver)
		if err := os.MkdirAll(path, 0700); err != nil {
			t.Fatal(err)
		}
		m := manifest{API: 1, ID: "demo", Version: ver, Formats: []string{"openai:responses"}, Description: "Test relay", Introduction: strings.Repeat("a", 16*1024), SHA256: fmt.Sprintf("%x", sha256.Sum256(program))}
		m.Kind = "provider"
		m.ProviderType = "custom"
		body, err := json.Marshal(m)
		if err != nil {
			t.Fatal(err)
		}
		for name, data := range map[string][]byte{"manifest.json": body, "manifest.sig": []byte(base64.StdEncoding.EncodeToString(ed25519.Sign(f.key, body))), "plugin": program} {
			if err := os.WriteFile(filepath.Join(path, name), data, 0600); err != nil {
				t.Fatal(err)
			}
		}
		if err := f.m.s.install("demo", ver); err != nil {
			t.Fatal(err)
		}
	}
	res := f.request(t, "GET", "/v1/plugins?summary=true&limit=20&offset=20", "", "secret", 200)
	defer res.Body.Close()
	data, err := io.ReadAll(res.Body)
	if err != nil || len(data) >= 32*1024 || strings.Contains(string(data), "introduction") {
		t.Fatalf("unbounded summary: %d bytes, %v", len(data), err)
	}
	var page struct {
		Plugins []pluginInfo
		Total   int
	}
	if err := json.Unmarshal(data, &page); err != nil || len(page.Plugins) != 1 || len(page.Plugins[0].Versions) != 20 || page.Total != 64 {
		t.Fatalf("page %+v (%v)", page, err)
	}
	detail := f.request(t, "GET", "/v1/plugins/demo/versions/4", "", "secret", 200)
	defer detail.Body.Close()
	var v versionInfo
	if err := json.NewDecoder(detail.Body).Decode(&v); err != nil || len(v.Introduction) != 16*1024 || !v.MetadataVerified {
		t.Fatalf("detail missing (%v)", err)
	}
}
