package main

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha1"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"
)

func TestCatalogDistinguishesOfficialAndCustomSourceFailures(t *testing.T) {
	for _, tc := range []struct {
		name, status                         string
		dirStatus, blobStatus, releaseStatus int
		empty                                bool
	}{
		{"missing directory", "not_found", 404, 0, 0, false},
		{"rate limited", "unavailable", 403, 0, 0, false},
		{"missing descriptor blob", "unavailable", 200, 404, 0, false},
		{"missing release repository", "partial", 200, 200, 404, false},
		{"empty directory", "ready", 200, 0, 0, true},
		{"no compatible release", "ready", 200, 200, 200, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := setup(t)
			desc := fmt.Sprintf("id='demo'\nrepository='https://github.com/author/demo'\nformats=['openai:responses']\npublic_key='%s'\n", base64.StdEncoding.EncodeToString(f.key.Public().(ed25519.PublicKey)))
			hash := fmt.Sprintf("%x", sha1.Sum([]byte(fmt.Sprintf("blob %d%c%s", len(desc), 0, desc))))
			f.m.github.Transport = handlerTransport(func(w http.ResponseWriter, r *http.Request) {
				switch r.URL.Path {
				case "/repos/fawney19/Aether/contents/plugins/catalog":
					w.WriteHeader(tc.dirStatus)
					if tc.empty {
						fmt.Fprint(w, "[]")
					} else {
						fmt.Fprintf(w, `[{"name":"demo.toml","type":"file","sha":"%s"}]`, hash)
					}
				case "/repos/fawney19/Aether/git/blobs/" + hash:
					w.WriteHeader(tc.blobStatus)
					fmt.Fprint(w, desc)
				case "/repos/author/demo/releases":
					w.WriteHeader(tc.releaseStatus)
					fmt.Fprint(w, "[]")
				default:
					t.Errorf("unexpected request %s", r.URL)
					http.NotFound(w, r)
				}
			})
			registry := httptest.NewServer(http.NotFoundHandler())
			defer registry.Close()
			t.Setenv("AETHER_PLUGIN_REGISTRY_URL", registry.URL)
			c, err := f.m.catalog(context.Background())
			if err != nil || c.OfficialStatus != tc.status || len(c.Plugins) != 0 {
				t.Fatalf("catalog = %+v, error = %v", c, err)
			}
			if len(c.CustomWarnings) != 1 || !strings.HasPrefix(c.CustomWarnings[0], "Registry: ") {
				t.Fatalf("unexpected custom warnings: %v", c.CustomWarnings)
			}
			wantWarnings := 2
			if tc.status == "ready" {
				wantWarnings = 1
			}
			if len(c.Warnings) != wantWarnings {
				t.Fatalf("expected %d legacy warnings, got %v", wantWarnings, c.Warnings)
			}
		})
	}
}

func TestOfficialDiscoveryInstallAndRestore(t *testing.T) {
	f := setup(t)
	const id = "demo"
	const root = "https://github.com/author/demo"
	key, signer, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	publicKey := base64.StdEncoding.EncodeToString(key)
	descriptor := fmt.Sprintf("id='demo'\nkind='provider'\nprovider_type='custom'\nname='Reviewed metadata'\nintroduction='''Capabilities\nSetup'''\nrepository='%s'\npublic_key='%s'\nformats=['gemini:generate_content','openai:responses']\n", root, publicKey)
	hash := sha1.Sum([]byte(fmt.Sprintf("blob %d%c%s", len(descriptor), 0, descriptor)))
	sha := hex.EncodeToString(hash[:])
	var denied, tampered, blobMismatch, publishedUpdate bool
	var blobReads int
	program, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	binary, err := os.ReadFile(program)
	if err != nil {
		t.Fatal(err)
	}
	m := manifest{API: 1, Version: "1", ID: id, OS: runtime.GOOS, Arch: runtime.GOARCH, Formats: []string{"gemini:generate_content", "openai:responses"}}
	signed := releaseZip(t, m, signer, string(binary))
	wrongType := m
	wrongType.ProviderType = "codex"
	mismatched := releaseZip(t, wrongType, signer, "correct signer, incorrect integration")
	bad := releaseZip(t, m, f.key, "unreviewed")
	m.Version = "2"
	update := releaseZip(t, m, signer, string(binary))
	f.m.github.Transport = handlerTransport(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/repos/fawney19/Aether/contents/plugins/catalog":
			if r.URL.Query().Get("ref") != "main" {
				t.Error("missing trusted branch")
			}
			if denied {
				w.WriteHeader(403)
				return
			}
			json.NewEncoder(w).Encode([]any{map[string]string{"name": "demo.toml", "sha": sha, "type": "file"}})
		case "/repos/fawney19/Aether/git/blobs/" + sha:
			blobReads++
			if blobMismatch {
				fmt.Fprint(w, descriptor+"# changed")
				return
			}
			fmt.Fprint(w, descriptor)
		case "/repos/author/demo/releases":
			name := id + "-" + runtime.GOOS + "-" + runtime.GOARCH + ".zip"
			releases := []any{map[string]any{"tag_name": "v1", "published_at": "2025-01-01T00:00:00Z", "assets": []any{map[string]any{"name": name, "id": 1}}}}
			if publishedUpdate {
				releases = append(releases, map[string]any{"tag_name": "v2", "published_at": "2025-02-01T00:00:00Z", "assets": []any{map[string]any{"name": name, "id": 2}}})
			}
			json.NewEncoder(w).Encode(releases)
		case "/repos/author/demo/releases/assets/2":
			w.Write(update)
		case "/repos/author/demo/releases/assets/1":
			if tampered {
				w.Write(bad)
			} else {
				w.Write(signed)
			}
		case "/repos/author/demo/contents/aether-plugin.toml":
			fmt.Fprint(w, descriptor)
		default:
			http.NotFound(w, r)
		}
	})
	const custom = "registry"
	registry := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.URL.Path == "/v1/catalog":
			json.NewEncoder(w).Encode(map[string]any{"plugins": []any{map[string]any{"id": id, "version": "1", "os": runtime.GOOS, "arch": runtime.GOARCH, "source": "official", "repository": root}}})
		case strings.HasPrefix(r.URL.Path, "/v1/packages/"):
			w.Write(bad)
		default:
			http.NotFound(w, r)
		}
	}))
	defer registry.Close()
	t.Setenv("AETHER_PLUGIN_REGISTRY_URL", registry.URL)
	catalog := func() catalogResponse {
		res := f.request(t, "GET", "/v1/catalog", "", "secret", 200)
		defer res.Body.Close()
		var c catalogResponse
		if err := json.NewDecoder(res.Body).Decode(&c); err != nil {
			t.Fatal(err)
		}
		return c
	}
	install := func(source string, code int) {
		f.request(t, "POST", "/v1/plugins/install", fmt.Sprintf(`{"id":"demo","version":"1","source":"%s"}`, source), "secret", code).Body.Close()
	}
	// The registry's self-reported provenance is ignored even if it serves the
	// same ID/version as a reviewed descriptor.
	denied = true
	c := catalog()
	if len(c.Warnings) == 0 || len(c.Plugins) != 1 || c.Plugins[0].Source == "official" {
		t.Fatalf("untrusted source: %+v", c)
	}
	install("official", 400)
	install(custom, 204)
	initial, _ := f.m.s.list(nil)
	if initial[0].Versions[0].Source != "" {
		t.Fatal("custom version marked official")
	}
	if v := initial[0].Versions[0]; v.Kind != "provider" || v.ProviderType != "custom" || !v.ProviderTypeInferred {
		t.Fatalf("legacy installed version: %+v", v)
	}
	denied = false
	f.m.official.next = time.Time{}
	c = catalog()
	if len(c.Plugins) != 2 || c.Plugins[0].Source != "official" || c.Plugins[0].Repository != root || c.Plugins[0].Name != "Reviewed metadata" || c.Plugins[0].Introduction != "Capabilities\nSetup" {
		t.Fatalf("missing curated entry: %+v", c)
	}
	install("official", 400) // incumbent version signed by a different key
	if _, err := os.Stat(filepath.Join(f.m.s.path(id, "1"), receiptFile)); !os.IsNotExist(err) {
		t.Fatal("receipt attached to conflicting version")
	}
	f.request(t, "DELETE", "/v1/plugins/demo", "", "secret", 204).Body.Close()
	tampered = true
	install("official", 400)
	tampered = false
	signed, mismatched = mismatched, signed
	install("official", 400)
	signed = mismatched
	install("official", 204)
	install("official", 204)
	if blobReads != 1 {
		t.Fatalf("expected descriptor cache hit, got %d reads", blobReads)
	}
	// The official install works without registering a custom repository.
	repos, err := readRepositories(f.m.s.dir)
	if err != nil || len(repos) != 0 {
		t.Fatal("unexpected custom registration")
	}
	restored, err := newManager(f.m.s)
	if err != nil {
		t.Fatal(err)
	}
	list, err := restored.s.list(nil)
	if err != nil || list[0].Versions[0].Source != "official" || list[0].Versions[0].Repository != root {
		t.Fatalf("lost provenance after restart: %+v %v", list, err)
	}
	f.request(t, "POST", "/v1/plugins/demo/activate", `{"version":"1"}`, "secret", 204).Body.Close()
	publishedUpdate = true
	c = catalog()
	if len(c.Plugins) != 3 || c.Plugins[0].Version != "2" || c.Plugins[0].Source != "official" || !c.Plugins[0].Latest || blobReads != 1 {
		t.Fatalf("update discovery after one descriptor review: %+v, %d descriptor fetches", c, blobReads)
	}
	f.request(t, "POST", "/v1/plugins/install", `{"id":"demo","version":"2","source":"official"}`, "secret", 204).Body.Close()
	assertActive := func(expected string) {
		t.Helper()
		res := f.request(t, "POST", "/v1/plugins/demo/proxy/gemini:generate_content?model=model-a", "hello", "secret", 200)
		defer res.Body.Close()
		if got := res.Header.Get("X-Worker-Version"); got != expected {
			t.Fatalf("proxy served %q, want %q", got, expected)
		}
	}
	assertActive("1")
	f.request(t, "POST", "/v1/plugins/demo/activate", `{"version":"2"}`, "secret", 204).Body.Close()
	assertActive("2")
	f.request(t, "POST", "/v1/plugins/demo/activate", `{"version":"1"}`, "secret", 204).Body.Close()
	assertActive("1")
	install(custom, 400)
	f.request(t, "DELETE", "/v1/plugins/demo", "", "secret", 204).Body.Close()
	// The author can use the same descriptor for a custom registration.
	t.Setenv("AETHER_PLUGIN_REGISTRY_URL", "")
	f.request(t, "POST", "/v1/repositories", `{"url":"https://github.com/author/demo"}`, "secret", 201).Body.Close()
	c = catalog()
	var customIntroduction string
	for _, entry := range c.Plugins {
		if entry.Source == "github" {
			customIntroduction = entry.Introduction
		}
	}
	if customIntroduction != "Capabilities\nSetup" {
		t.Fatalf("missing custom introduction: %q", customIntroduction)
	}
	install("github", 204)
	list, err = f.m.s.list(nil)
	if err != nil || list[0].Versions[0].Source != "" {
		t.Fatal("custom release auto-promoted")
	}
	install("official", 204)
	list, err = f.m.s.list(nil)
	if err != nil || list[0].Versions[0].Source != "official" {
		t.Fatal("identical verified package promotion failed")
	}
	// A different body cannot satisfy an immutable Git blob digest.
	blobMismatch = true
	f.m.official.next = time.Time{}
	f.m.official.blobs = nil
	c = catalog()
	if len(c.Warnings) == 0 || len(c.Plugins) != 2 || c.Plugins[0].Source != "github" || c.Plugins[1].Source != "github" {
		t.Fatalf("tampered official index accepted: %+v", c)
	}
}

func TestCustomTomlMustMatchRequestedRepository(t *testing.T) {
	f := setup(t)
	var jsonReads int
	f.m.github.Transport = handlerTransport(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasSuffix(r.URL.Path, ".toml") {
			fmt.Fprintf(w, "id='demo'\nrepository='https://github.com/other/repo'\npublic_key='%s'\nformats=['openai:chat']\n", base64.StdEncoding.EncodeToString(f.m.s.trust.Default))
		} else {
			jsonReads++
			w.WriteHeader(404)
		}
	})
	res := f.request(t, "POST", "/v1/repositories", `{"url":"https://github.com/one/repo"}`, "secret", 400)
	defer res.Body.Close()
	var buf bytes.Buffer
	buf.ReadFrom(res.Body)
	if !strings.Contains(buf.String(), "does not match") || jsonReads != 0 {
		t.Fatalf("%s, %d legacy requests", buf.String(), jsonReads)
	}
}

func TestSourceDescriptorAndWorkerContract(t *testing.T) {
	public, _, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	base := fmt.Sprintf("id='demo'\nkind='provider'\nrepository='https://github.com/example/demo'\npublic_key='%s'\n", base64.StdEncoding.EncodeToString(public))
	for _, tc := range []struct {
		name, config string
		valid        bool
	}{
		{"source only", "provider_type='custom'", true},
		{"Codex without pinned formats", "provider_type='codex'\n[auth]\nprofile='codex_oauth'\n[capabilities]\nstream=true", true},
		{"API key without pinned formats", "provider_type='custom'\n[auth]\nprofile='api_key'\n[capabilities]\nstream=true\nwebsocket=false\nquota_query=false\nmodel_discovery=false", true},
		{"legacy declaration", "provider_type='codex'\nformats=['openai:responses']", true},
		{"incompatible profile", "provider_type='codex'\n[auth]\nprofile='api_key'", false},
		{"no streaming", "provider_type='custom'\n[capabilities]\nstream=false", false},
		{"unavailable operation", "provider_type='custom'\n[capabilities]\nstream=true\nmodel_discovery=true", false},
		{"unknown nested field", "provider_type='custom'\n[auth]\nprofile='api_key'\nother='unknown'", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			_, err := decodeDescriptor([]byte(base + tc.config))
			if (err == nil) != tc.valid {
				t.Fatalf("valid = %v, got %v", tc.valid, err)
			}
		})
	}
}
