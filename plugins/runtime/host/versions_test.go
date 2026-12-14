package main

import (
	"context"
	"crypto/ed25519"
	"crypto/sha1"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"net/http"
	"runtime"
	"slices"
	"sync/atomic"
	"testing"
	"time"
)

func TestOfficialVersionsCarryIndependentFormats(t *testing.T) {
	for _, updated := range []bool{false, true} {
		t.Run(fmt.Sprint("descriptor_updated_", updated), func(t *testing.T) {
			f := setup(t)
			sign := f.key
			formats := "'openai:responses'"
			if updated {
				formats += ",'claude:messages'"
			}
			desc := fmt.Sprintf("id='demo'\nkind='provider'\nprovider_type='custom'\nrepository='https://github.com/author/demo'\npublic_key='%s'\nformats=[%s]\n", base64.StdEncoding.EncodeToString(sign.Public().(ed25519.PublicKey)), formats)
			sha := fmt.Sprintf("%x", sha1.Sum([]byte(fmt.Sprintf("blob %d%c%s", len(desc), 0, desc))))
			m := manifest{API: 1, Version: "1.0.0", ID: "demo", OS: runtime.GOOS, Arch: runtime.GOARCH, Formats: []string{"openai:responses"}}
			m.Kind = "provider"
			m.ProviderType = "custom"
			a := releaseZip(t, m, sign, "demo-1")
			m.Version = "2.0.0"
			m.Formats = append(m.Formats, "claude:messages")
			b := releaseZip(t, m, sign, "demo-2")
			f.m.github.Transport = handlerTransport(func(w http.ResponseWriter, r *http.Request) {
				switch r.URL.Path {
				case "/repos/fawney19/Aether/contents/plugins/catalog":
					fmt.Fprintf(w, "[{\"name\":\"demo.toml\",\"type\":\"file\",\"sha\":%q}]", sha)
				case "/repos/fawney19/Aether/git/blobs/" + sha:
					fmt.Fprint(w, desc)
				case "/repos/author/demo/releases":
					fn := "demo-" + runtime.GOOS + "-" + runtime.GOARCH + ".zip"
					fmt.Fprintf(w, "[{\"tag_name\":\"v1.0.0\",\"assets\":[{\"name\":%q,\"id\":1}]},{\"tag_name\":\"v2.0.0\",\"assets\":[{\"name\":%q,\"id\":2}]}]", fn, fn)
				case "/repos/author/demo/releases/assets/1":
					w.Write(a)
				case "/repos/author/demo/releases/assets/2":
					w.Write(b)
				default:
					t.Errorf("unrecognized repo endpoint: %s", r.URL.Path)
					http.NotFound(w, r)
				}
			})
			c, err := f.m.catalog(context.Background())
			if err != nil || len(c.Plugins) != 2 {
				t.Fatalf("catalog: %v %v", c, err)
			}
			for _, entry := range c.Plugins {
				if entry.MetadataVerified || len(entry.Formats) > 0 {
					t.Fatal("legacy asset should not inherit the current descriptor's formats")
				}
				body := fmt.Sprintf("{\"id\":\"demo\",\"version\":%q,\"source\":\"official\"}", entry.Version)
				f.request(t, "POST", "/v1/plugins/install", body, "secret", 204).Body.Close()
				res := f.request(t, "GET", "/v1/plugins/demo/capabilities?version="+entry.Version, "", "secret", 200)
				var response struct{ Plugins []pluginInfo }
				if err := json.NewDecoder(res.Body).Decode(&response); err != nil {
					t.Fatal(err)
				}
				res.Body.Close()
				if len(response.Plugins) != 1 || len(response.Plugins[0].Versions) != 1 {
					t.Fatal("wrong capability set")
				}
				want := []string{"openai:responses"}
				if entry.Version == "2.0.0" {
					want = append(want, "claude:messages")
				}
				if !slices.Equal(response.Plugins[0].Versions[0].Formats, want) {
					t.Fatalf("wrong formats: %+v", response)
				}
			}
		})
	}
}

func TestSignedDetailsMatchArchiveAndDownloadDoesNotBlockReads(t *testing.T) {
	f := setup(t)
	signingKey := f.key
	desc := fmt.Sprintf("id='demo'\nrepository='https://github.com/author/demo'\npublic_key='%s'\n", base64.StdEncoding.EncodeToString(signingKey.Public().(ed25519.PublicKey)))
	sha := fmt.Sprintf("%x", sha1.Sum([]byte(fmt.Sprintf("blob %d%c%s", len(desc), 0, desc))))
	m := manifest{API: 1, Version: "1", ID: "demo", OS: runtime.GOOS, Arch: runtime.GOARCH, Formats: []string{"gemini:generate_content"}, Introduction: "This version only"}
	m.SHA256 = fmt.Sprintf("%x", sha256.Sum256([]byte("demo")))
	raw, err := json.Marshal(m)
	if err != nil {
		t.Fatal(err)
	}
	signed := releaseZip(t, m, signingKey, "demo")
	other := releaseZip(t, m, signingKey, "different")
	var mismatch atomic.Bool
	var badSignature atomic.Bool
	paused := make(chan struct{}, 1)
	proceed := make(chan struct{})
	f.m.github.Transport = handlerTransport(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/repos/fawney19/Aether/contents/plugins/catalog":
			fmt.Fprintf(w, "[{\"name\":\"demo.toml\",\"type\":\"file\",\"sha\":%q}]", sha)
		case "/repos/fawney19/Aether/git/blobs/" + sha:
			fmt.Fprint(w, desc)
		case "/repos/author/demo/releases":
			name := "demo-" + runtime.GOOS + "-" + runtime.GOARCH
			fmt.Fprintf(w, "[{\"tag_name\":\"v1\",\"assets\":[{\"name\":%q,\"id\":1},{\"name\":%q,\"id\":2}]}]", name+".zip", name+".manifest.json")
		case "/repos/author/demo/releases/assets/2":
			sig := ed25519.Sign(signingKey, raw)
			if badSignature.Load() {
				sig[0] ^= 1
			}
			json.NewEncoder(w).Encode(map[string][]byte{"manifest": raw, "signature": sig})
		case "/repos/author/demo/releases/assets/1":
			if mismatch.Load() {
				w.Write(other)
				return
			}
			paused <- struct{}{}
			select {
			case <-proceed:
			case <-time.After(5 * time.Second):
				t.Error("download held management lock")
			}
			w.Write(signed)
		default:
			http.NotFound(w, r)
		}
	})
	const details = "/v1/plugins/demo/versions/1?source=official"
	badSignature.Store(true)
	f.request(t, "GET", details, "", "secret", 502).Body.Close()
	badSignature.Store(false)
	res := f.request(t, "GET", details, "", "secret", 200)
	var value catalogEntry
	if err := json.NewDecoder(res.Body).Decode(&value); err != nil || !value.MetadataVerified || value.Introduction != m.Introduction || !slices.Equal(value.Formats, m.Formats) {
		t.Fatalf("wrong signed detail: %+v, %v", value, err)
	}
	res.Body.Close()
	const body = `{"id":"demo","version":"1","source":"official"}`
	mismatch.Store(true)
	f.request(t, "POST", "/v1/plugins/install", body, "secret", 400).Body.Close()
	mismatch.Store(false)
	done := make(chan error, 1)
	go func() { done <- f.m.installGithub(context.Background(), "demo", "1", true) }()
	select {
	case <-paused:
	case <-time.After(5 * time.Second):
		t.Fatal("download did not start")
	}
	f.request(t, "GET", "/v1/plugins?summary=true", "", "secret", 200).Body.Close()
	close(proceed)
	if err := <-done; err != nil {
		t.Fatal(err)
	}
}
