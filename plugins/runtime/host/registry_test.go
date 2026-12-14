package main

import (
	"archive/zip"
	"bytes"
	"crypto/ed25519"
	"crypto/rand"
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
	"testing"

	"aether.local/provider-plugins/internal/distribution"
	"aether.local/provider-plugins/internal/distribution/registry"
)

func releaseZip(t *testing.T, m manifest, key ed25519.PrivateKey, body string) []byte {
	t.Helper()
	sum := sha256.Sum256([]byte(body))
	m.SHA256 = hex.EncodeToString(sum[:])
	raw, err := json.Marshal(m)
	if err != nil {
		t.Fatal(err)
	}
	data := map[string][]byte{"manifest.json": raw, "manifest.sig": []byte(base64.StdEncoding.EncodeToString(ed25519.Sign(key, raw))), "plugin": []byte(body)}
	var out bytes.Buffer
	z := zip.NewWriter(&out)
	for _, name := range []string{"manifest.json", "manifest.sig", "plugin"} {
		entry, err := z.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err = entry.Write(data[name]); err != nil {
			t.Fatal(err)
		}
	}
	if err = z.Close(); err != nil {
		t.Fatal(err)
	}
	return out.Bytes()
}

func TestRegistryPublishDiscoveryAndVerifiedInstall(t *testing.T) {
	f := setup(t)
	pub, author, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	pinFile := filepath.Join(t.TempDir(), "trust.json")
	pins, _ := json.Marshal(map[string]string{"example": base64.StdEncoding.EncodeToString(pub)})
	if err = os.WriteFile(pinFile, pins, 0600); err != nil {
		t.Fatal(err)
	}
	defaultKey := base64.StdEncoding.EncodeToString(f.m.s.trust.Default)
	trust, err := distribution.LoadTrust(defaultKey, pinFile)
	if err != nil {
		t.Fatal(err)
	}
	f.m.s.trust = trust
	server := httptest.NewServer(registry.New(t.TempDir(), "publish", trust))
	defer server.Close()
	t.Setenv("AETHER_PLUGIN_REGISTRY_URL", server.URL)
	here := manifest{API: 1, ID: "example", Version: "1.0", Formats: []string{"openai:responses"}, OS: runtime.GOOS, Arch: runtime.GOARCH, Name: "Example relay", Description: "Example release", Introduction: "Capabilities\nSetup", Author: "A"}
	here.Integration = distribution.Integration{Kind: "provider", ProviderType: "codex"}
	publish := func(m manifest, data []byte, token string, status int) {
		t.Helper()
		url := server.URL + "/v1/packages/" + m.ID + "/" + m.Version + "/" + m.OS + "/" + m.Arch
		r, err := http.NewRequest(http.MethodPut, url, bytes.NewReader(data))
		if err != nil {
			t.Fatal(err)
		}
		r.Header.Set("Authorization", "Bearer "+token)
		res, err := http.DefaultClient.Do(r)
		if err != nil {
			t.Fatal(err)
		}
		defer res.Body.Close()
		if res.StatusCode != status {
			body, _ := io.ReadAll(res.Body)
			t.Fatalf("%s: %d expected %d (%s)", url, res.StatusCode, status, body)
		}
	}
	data := releaseZip(t, here, author, "original")
	publish(here, data, "wrong", 401)
	publish(here, releaseZip(t, here, f.key, "wrong author"), "publish", 400)
	publish(here, data, "publish", 201)
	publish(here, data, "publish", 204)
	publish(here, releaseZip(t, here, author, "replacement"), "publish", 409)
	other := here
	other.Arch = "different"
	publish(other, data, "publish", 400)
	publish(other, releaseZip(t, other, author, "other-platform"), "publish", 201)

	response := f.request(t, http.MethodGet, "/v1/catalog", "", "secret", 200)
	var listing distribution.Catalog
	err = json.NewDecoder(response.Body).Decode(&listing)
	response.Body.Close()
	if err != nil || len(listing.Plugins) != 1 || listing.Plugins[0].Name != here.Name || listing.Plugins[0].Introduction != here.Introduction || listing.Plugins[0].Arch != runtime.GOARCH {
		t.Fatalf("catalog: %+v %v", listing, err)
	}
	if listing.Plugins[0].Integration != here.Integration {
		t.Fatalf("catalog provider type = %+v", listing.Plugins[0].Integration)
	}
	const install = `{"id":"example","version":"1.0","source":"registry"}`
	f.request(t, http.MethodPost, "/v1/plugins/install", install, "secret", 204).Body.Close()
	f.request(t, http.MethodPost, "/v1/plugins/install", install, "secret", 204).Body.Close()
	res := f.request(t, http.MethodGet, "/v1/plugins", "", "secret", 200)
	var mine struct {
		Plugins []pluginInfo `json:"plugins"`
	}
	err = json.NewDecoder(res.Body).Decode(&mine)
	res.Body.Close()
	if err != nil || len(mine.Plugins) != 1 || len(mine.Plugins[0].Versions) != 1 {
		t.Fatalf("installed listing: %+v %v", mine, err)
	}
	v := mine.Plugins[0].Versions[0]
	if v.Integration != here.Integration || v.ProviderTypeInferred {
		t.Fatalf("incorrect installed provider type: %+v", v)
	}
	if v.Name != here.Name || v.Description != here.Description || v.Introduction != here.Introduction || v.Author != here.Author {
		t.Fatalf("missing signed display metadata in installed version: %+v", v)
	}
	installed, err := os.ReadFile(filepath.Join(f.m.s.path("example", "1.0"), "plugin"))
	if err != nil || string(installed) != "original" {
		t.Fatalf("wrong installed artifact: %q %v", installed, err)
	}
	f.request(t, http.MethodPost, "/v1/plugins/example/proxy/openai:responses", "", "secret", 503).Body.Close()

	// A different registry cannot use the operator's key to impersonate this author.
	next := here
	next.Version = "2.0"
	for _, bad := range [][]byte{releaseZip(t, next, f.key, "untrusted"), releaseZip(t, other, author, "wrong platform")} {
		altered := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { _, _ = w.Write(bad) }))
		t.Setenv("AETHER_PLUGIN_REGISTRY_URL", altered.URL)
		f.request(t, http.MethodPost, "/v1/plugins/install", `{"id":"example","version":"2.0","source":"registry"}`, "secret", 400).Body.Close()
		altered.Close()
		if _, err = os.Stat(f.m.s.path("example", "2.0")); !os.IsNotExist(err) {
			t.Fatalf("untrusted install published: %v", err)
		}
	}
}

func TestTrustFileMustExistAndBeValid(t *testing.T) {
	pub, _, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "pins.json")
	key := base64.StdEncoding.EncodeToString(pub)
	if _, err = distribution.LoadTrust(key, path); err == nil {
		t.Fatal("accepted missing pins file")
	}
	for _, input := range []string{"not JSON", "null", `{"example":"bad-key"}`} {
		if err = os.WriteFile(path, []byte(input), 0600); err != nil {
			t.Fatal(err)
		}
		if _, err = distribution.LoadTrust(key, path); err == nil {
			t.Fatalf("accepted invalid pins %q", input)
		}
	}
}
