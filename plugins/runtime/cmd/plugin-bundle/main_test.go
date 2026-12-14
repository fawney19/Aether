package main

import (
	"archive/zip"
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestIndependentAuthorBuildAndPublish(t *testing.T) {
	work := t.TempDir()
	source := filepath.Join(work, "external-project")
	key := filepath.Join(work, "author.seed")
	out := filepath.Join(work, "build.zip")
	t.Setenv("GOPROXY", "off")
	t.Setenv("AETHER_PLUGIN_REGISTRY_PUBLISH_TOKEN", "test-only")
	if err := initProject([]string{"-dir", source, "-id", "my-relay", "-name", "My relay", "-description", "Relay for my service", "-introduction", "Capabilities\nSetup", "-author", "Example team", "-provider-type", "codex", "-formats", "openai:responses"}); err != nil {
		t.Fatal(err)
	}
	if err := keygen(key); err != nil {
		t.Fatal(err)
	}
	if err := build([]string{"-dir", source, "-key", key, "-os", runtime.GOOS, "-arch", runtime.GOARCH, "-out", out}); err != nil {
		t.Fatal(err)
	}
	pkg, err := zip.OpenReader(out)
	if err != nil {
		t.Fatal(err)
	}
	defer pkg.Close()
	if len(pkg.File) != 3 {
		t.Fatalf("expected three root files, got %d", len(pkg.File))
	}
	read := func(name string) []byte {
		t.Helper()
		r, err := pkg.Open(name)
		if err != nil {
			t.Fatal(err)
		}
		defer r.Close()
		b, err := io.ReadAll(r)
		if err != nil {
			t.Fatal(err)
		}
		return b
	}
	manifestData := read("manifest.json")
	var meta manifest
	if err = json.Unmarshal(manifestData, &meta); err != nil {
		t.Fatal(err)
	}
	sum := sha256.Sum256(read("plugin"))
	if meta.Kind != "provider" || meta.ProviderType != "codex" {
		t.Fatalf("incorrect provider integration in signed manifest: %+v", meta.Integration)
	}
	if meta.SHA256 != hex.EncodeToString(sum[:]) || meta.Author != "Example team" || meta.Name != "My relay" || meta.Description != "Relay for my service" || meta.Introduction != "Capabilities\nSetup" || meta.OS != runtime.GOOS || meta.Arch != runtime.GOARCH {
		t.Fatalf("invalid signed metadata: %+v", meta)
	}
	text, err := os.ReadFile(key)
	if err != nil {
		t.Fatal(err)
	}
	seed, err := base64.StdEncoding.DecodeString(strings.TrimSpace(string(text)))
	if err != nil {
		t.Fatal(err)
	}
	sig, err := base64.StdEncoding.DecodeString(string(read("manifest.sig")))
	if err != nil {
		t.Fatal(err)
	}
	if !ed25519.Verify(ed25519.NewKeyFromSeed(seed).Public().(ed25519.PublicKey), manifestData, sig) {
		t.Fatal("invalid signature")
	}
	wantZIP, err := os.ReadFile(out)
	if err != nil {
		t.Fatal(err)
	}
	registry := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPut || r.URL.Path != "/registry/v1/packages/my-relay/1.0.0/"+runtime.GOOS+"/"+runtime.GOARCH || r.Header.Get("Content-Type") != "application/zip" || r.Header.Get("Authorization") != "Bearer test-only" {
			t.Error("incorrect registry request")
		}
		got, err := io.ReadAll(r.Body)
		if err != nil || !bytes.Equal(got, wantZIP) {
			t.Error("modified or incomplete upload")
		}
		w.WriteHeader(http.StatusCreated)
	}))
	defer registry.Close()
	if err = publish([]string{"-registry", registry.URL + "/registry", "-bundle", out}); err != nil {
		t.Fatal(err)
	}
}

func TestInitPreservesExistingDirectory(t *testing.T) {
	dir := t.TempDir()
	if err := initProject([]string{"-id", "demo", "-dir", dir}); err == nil {
		t.Fatal("overwrote an existing project")
	}
}
