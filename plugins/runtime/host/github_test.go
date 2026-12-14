package main

import (
	"bytes"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"fmt"

	"net/http"
	"net/http/httptest"
	"os"
	"runtime"
	"strings"
	"sync/atomic"
	"testing"

	"aether.local/provider-plugins/internal/distribution"
)

type handlerTransport http.HandlerFunc

func (transport handlerTransport) RoundTrip(req *http.Request) (*http.Response, error) {
	w := httptest.NewRecorder()
	transport(w, req)
	return w.Result(), nil
}

func TestGitHubRepoInstallUpdateAndRestart(t *testing.T) {
	f := setup(t)
	t.Setenv("AETHER_PLUGIN_REGISTRY_URL", "")
	pub, key, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	const id = "demo"
	var second atomic.Bool
	var tamper atomic.Bool
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	binary, err := os.ReadFile(exe)
	if err != nil {
		t.Fatal(err)
	}
	m := manifest{API: 1, ID: id, OS: runtime.GOOS, Arch: runtime.GOARCH, Formats: []string{"gemini:generate_content"}}
	m.Version = "1.0"
	firstZip := releaseZip(t, m, key, string(binary))
	m.Version = "2.0"
	secondZip := releaseZip(t, m, key, string(binary))
	badZip := releaseZip(t, m, f.key, "other")
	filename := "demo-" + runtime.GOOS + "-" + runtime.GOARCH + ".zip"
	release := func(tag, name, published string, id int, prerelease bool) map[string]any {
		return map[string]any{"tag_name": tag, "published_at": published, "prerelease": prerelease, "assets": []any{map[string]any{"name": name, "id": id}}}
	}
	previous := f.m.s
	f.m.github.Transport = handlerTransport(func(w http.ResponseWriter, req *http.Request) {
		if req.URL.Host != "api.github.com" || req.Header.Get("Authorization") != "" {
			t.Errorf("unexpected request to %s", req.URL)
			w.WriteHeader(403)
			return
		}
		switch req.URL.Path {
		case "/repos/example/plugin/contents/aether-plugin.json", "/repos/lookalike/plugin/contents/aether-plugin.json":
			_ = json.NewEncoder(w).Encode(repository{URL: "https://github.com/misdirection/other", ID: id, Name: "Demo", Formats: m.Formats, PublicKey: base64.StdEncoding.EncodeToString(pub)})
		case "/repos/example/plugin/releases":
			first := release("v1.0", filename, "2024-01-01T00:00:00Z", 1, false)
			if !second.Load() {
				_ = json.NewEncoder(w).Encode([]any{first})
				return
			}
			if req.URL.Query().Get("page") == "2" {
				_ = json.NewEncoder(w).Encode([]any{first})
				return
			}
			w.Header().Set("Link", `<https://api.github.com/next>; rel="next"`)
			_ = json.NewEncoder(w).Encode([]any{
				release("v2.0", filename, "2024-01-02T00:00:00Z", 2, false),
				release("v3.0", filename, "2024-01-03T00:00:00Z", 3, true),
				release("v4.0", "another-platform.zip", "2024-01-04T00:00:00Z", 4, false),
			})
		case "/repos/example/plugin/releases/assets/1":
			_, _ = w.Write(firstZip)
		case "/repos/example/plugin/releases/assets/2":
			if tamper.Load() {
				_, _ = w.Write(badZip)
			} else {
				_, _ = w.Write(secondZip)
			}
		default:
			w.WriteHeader(404)
		}
	})
	register := func(url string, status int) {
		t.Helper()
		f.request(t, "POST", "/v1/repositories", `{"url":"`+url+`"}`, "secret", status).Body.Close()
	}
	register("http://localhost/private", 400)
	f.request(t, "GET", "/v1/repositories", "", "", 401).Body.Close()
	register("https://github.com/Example/Plugin.git", 201)
	register("https://github.com/example/plugin", 200)
	register("https://github.com/lookalike/plugin", 409)
	getCatalog := func() catalogResponse {
		t.Helper()
		res := f.request(t, "GET", "/v1/catalog", "", "secret", 200)
		defer res.Body.Close()
		var cat catalogResponse
		if err := json.NewDecoder(res.Body).Decode(&cat); err != nil {
			t.Fatal(err)
		}
		return cat
	}
	cat := getCatalog()
	if len(cat.Plugins) != 1 || cat.Plugins[0].Source != "github" || cat.Plugins[0].Repository != "https://github.com/example/plugin" || cat.Plugins[0].Version != "1.0" || !cat.Plugins[0].Latest {
		t.Fatalf("catalog v1 %+v", cat)
	}
	install := func(v string, status int) {
		t.Helper()
		f.request(t, "POST", "/v1/plugins/install", `{"source":"github","id":"demo","version":"`+v+`"}`, "secret", status).Body.Close()
	}
	activate := func(v string) {
		t.Helper()
		f.request(t, "POST", "/v1/plugins/demo/activate", `{"version":"`+v+`"}`, "secret", 204).Body.Close()
	}
	install("1.0", 204)
	activate("1.0")
	second.Store(true)
	cat = getCatalog()
	if len(cat.Plugins) != 2 || !cat.Plugins[0].Latest || cat.Plugins[0].Version != "2.0" || cat.Plugins[1].Latest {
		t.Fatalf("update catalog %+v", cat)
	}
	tamper.Store(true)
	install("2.0", 400)
	tamper.Store(false)
	install("2.0", 204)
	res := f.request(t, "POST", "/v1/plugins/demo/proxy/gemini:generate_content?model=model-a", "hello", "secret", 200)
	if res.Header.Get("X-Worker-Version") != "1.0" {
		t.Error("new version unexpectedly active")
	}
	res.Body.Close()
	activate("2.0")
	activate("1.0")
	restored, err := newManager(previous)
	if err != nil {
		t.Fatal(err)
	}
	list, err := restored.s.list(nil)
	if err != nil || len(list) != 1 || len(list[0].Versions) != 2 || !bytes.Equal(restored.s.trust.Key(id), pub) {
		t.Fatalf("restored signers or versions: %+v %v", list, err)
	}
}

func TestGitHubOnlyTrustAndRedirects(t *testing.T) {
	trust, err := distribution.LoadHostTrust("", "")
	if err != nil || len(trust.Key("unknown")) != 0 {
		t.Fatal("github only host trust")
	}
	for _, v := range []string{"https://github.com/org%2frepo", "https://github.com/org/../x", "https://other.site/org/repo", "https://a@github.com/org/repo", "https://github.com/org/repo?x=1"} {
		if _, err := canonicalRepo(v); err == nil {
			t.Errorf("accepted %s", v)
		}
	}
	req, _ := http.NewRequest("GET", "https://api.github.com/repos/user/plugin/releases/assets/1", nil)
	req.Header.Set("Accept", "application/octet-stream")
	for _, host := range []string{"https://localhost/file", "https://objects.githubusercontent.com:443/file", "http://release-assets.githubusercontent.com/file", "https://release-assets.githubusercontent.com/file"} {
		dest, _ := http.NewRequest("GET", host, nil)
		err := githubClient().CheckRedirect(dest, []*http.Request{req})
		if (err == nil) != strings.HasPrefix(host, "https://release-assets.githubusercontent.com/") {
			t.Errorf("redirect %s: %v", host, err)
		}
	}
}

func TestReregisterRefreshesDisplayButKeepsPublisher(t *testing.T) {
	f := setup(t)
	t.Setenv("AETHER_PLUGIN_REGISTRY_URL", "")
	const address = "https://github.com/example/demo"
	key := base64.StdEncoding.EncodeToString(f.m.s.trust.Default)
	makeDescriptor := func(id, publicKey, intro string) string {
		return fmt.Sprintf("id='%s'\nrepository='%s'\npublic_key='%s'\nformats=['openai:chat']\nintroduction='%s'\n", id, address, publicKey, intro)
	}
	text := makeDescriptor("demo", key, "old")
	f.m.github.Transport = handlerTransport(func(w http.ResponseWriter, req *http.Request) {
		if req.URL.Path != "/repos/example/demo/contents/aether-plugin.toml" || text == "" {
			http.NotFound(w, req)
			return
		}
		fmt.Fprint(w, text)
	})
	register := func(code int) {
		t.Helper()
		f.request(t, "POST", "/v1/repositories", `{"url":"https://github.com/example/demo"}`, "secret", code).Body.Close()
	}
	register(201)
	text = makeDescriptor("demo", key, "updated")
	register(200)
	for _, invalid := range []struct {
		text   string
		status int
	}{
		{"", 400},
		{makeDescriptor("renamed", key, "malicious"), 409},
		{makeDescriptor("demo", base64.StdEncoding.EncodeToString(make([]byte, 32)), "malicious"), 409},
	} {
		text = invalid.text
		register(invalid.status)
	}
	repos, err := readRepositories(f.m.s.dir)
	if err != nil || len(repos) != 1 || repos[0].ID != "demo" || repos[0].PublicKey != key || repos[0].Introduction != "updated" {
		t.Fatalf("corrupt cache: %+v %v", repos, err)
	}
}
