package main

import (
	"bufio"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"aether.local/provider-plugins/internal/distribution"
)

func TestHostRoutesWithoutCredentials(t *testing.T) {
	host := api{token: "test-token"}
	for path, status := range map[string]int{
		"/healthz": http.StatusOK, "/": http.StatusNotFound,
		"/center/": http.StatusNotFound, "/center/api/catalog": http.StatusNotFound,
		"/v1/catalog": http.StatusUnauthorized, "/v1/plugins": http.StatusUnauthorized,
	} {
		w := httptest.NewRecorder()
		host.ServeHTTP(w, httptest.NewRequest(http.MethodGet, path, nil))
		if w.Code != status {
			t.Errorf("GET %s returned %d, want %d", path, w.Code, status)
		}
	}
}

// The installed test executable uses the same FD, health and HTTP contract as a vendor plugin.
func TestMain(m *testing.M) {
	if os.Getenv("AETHER_PLUGIN_LISTEN_FD") != "3" {
		os.Exit(m.Run())
	}
	dir, _ := os.Getwd()
	version := filepath.Base(dir)
	if version == "broken" {
		os.Exit(2)
	}
	file := os.NewFile(3, "plugin-listener")
	ln, err := net.FileListener(file)
	if err != nil {
		os.Exit(2)
	}
	file.Close()
	release := make(chan struct{}, 1)
	_ = http.Serve(ln, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/healthz" {
			return
		}
		if r.URL.Path == "/test-release" {
			release <- struct{}{}
			return
		}
		w.Header().Set("X-Worker-Version", version)
		if r.Header.Get(tokenHeader) != "" || os.Getenv("AETHER_PROVIDER_PLUGIN_TOKEN") != "" {
			http.Error(w, "host secret forwarded", 500)
			return
		}
		if r.URL.Path != "/v1/proxy/gemini:generate_content" || r.Header.Get("Authorization") != "Bearer account" || r.URL.Query().Get("model") != "model-a" {
			http.Error(w, "bad dispatch", 400)
			return
		}
		if r.URL.Query().Get("stream") == "1" {
			w.Header().Set("Content-Type", "text/event-stream")
			_, _ = io.WriteString(w, "data: first\n\n")
			w.(http.Flusher).Flush()
			select {
			case <-r.Context().Done():
			case <-release:
				_, _ = io.WriteString(w, "data: last\n\n")
			}
			return
		}
		_, _ = io.Copy(w, r.Body)
	}))
	os.Exit(0)
}

type fixture struct {
	m   *manager
	key ed25519.PrivateKey
	url string
}

func setup(t *testing.T) *fixture {
	t.Helper()
	pub, key, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	m, err := newManager(store{t.TempDir(), t.TempDir(), distribution.Trust{Default: pub}})
	if err != nil {
		t.Fatal(err)
	}
	m.github.Transport = handlerTransport(func(w http.ResponseWriter, req *http.Request) {
		if req.URL.Path == "/repos/fawney19/Aether/contents/plugins/catalog" {
			w.Write([]byte("[]"))
			return
		}
		http.NotFound(w, req)
	})
	t.Setenv("AETHER_PROVIDER_PLUGIN_TOKEN", "secret")
	s := httptest.NewServer(api{m, "secret"})
	t.Cleanup(func() {
		s.Close()
		m.mu.Lock()
		for w := range m.children {
			w.kill()
		}
		m.mu.Unlock()
	})
	return &fixture{m, key, s.URL}
}

func (f *fixture) stage(t *testing.T, version string) {
	t.Helper()
	binary, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join(f.m.s.staging, "example", version)
	if err = os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(binary)
	if err != nil {
		t.Fatal(err)
	}
	sum := sha256.Sum256(data)
	raw, _ := json.Marshal(manifest{API: 1, ID: "example", Version: version, Formats: []string{"gemini:generate_content"}, SHA256: hex.EncodeToString(sum[:])})
	for name, contents := range map[string][]byte{
		"plugin": data, "manifest.json": raw, "manifest.sig": []byte(base64.StdEncoding.EncodeToString(ed25519.Sign(f.key, raw))),
	} {
		if err = os.WriteFile(filepath.Join(dir, name), contents, 0600); err != nil {
			t.Fatal(err)
		}
	}
}

func (f *fixture) request(t *testing.T, method, path, body, token string, want int) *http.Response {
	t.Helper()
	req, err := http.NewRequest(method, f.url+path, strings.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	req.Header.Set(tokenHeader, token)
	req.Header.Set("Authorization", "Bearer account")
	res, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if res.StatusCode != want {
		d, _ := io.ReadAll(res.Body)
		res.Body.Close()
		t.Fatalf("%s %s = %d, want %d (%s)", method, path, res.StatusCode, want, d)
	}
	return res
}

type duplexResponse struct {
	*httptest.ResponseRecorder
	enabled bool
}

func (w *duplexResponse) EnableFullDuplex() error {
	w.enabled = true
	return nil
}

func TestRelayUsesGatewayDeadlineAndFullDuplex(t *testing.T) {
	if childTransport.ResponseHeaderTimeout != 0 {
		t.Fatal("the host must honor the gateway request context even for slow first headers")
	}
	f := setup(t)
	f.stage(t, "1.0")
	f.request(t, "POST", "/v1/plugins/install", `{"id":"example","version":"1.0"}`, "secret", 204).Body.Close()
	f.request(t, "POST", "/v1/plugins/example/activate", `{"version":"1.0"}`, "secret", 204).Body.Close()
	body := strings.Repeat("x", 2<<20)
	req := httptest.NewRequest("POST", "/v1/plugins/example/proxy/gemini:generate_content?model=model-a", strings.NewReader(body))
	req.Header.Set(tokenHeader, "secret")
	req.Header.Set("Authorization", "Bearer account")
	w := &duplexResponse{ResponseRecorder: httptest.NewRecorder()}
	api{f.m, "secret"}.ServeHTTP(w, req)
	if !w.enabled || w.Code != 200 || w.Body.String() != body || w.Header().Get("X-Aether-Plugin-Version") != "1.0" {
		t.Fatalf("duplex=%t status=%d bytes=%d version=%q", w.enabled, w.Code, w.Body.Len(), w.Header().Get("X-Aether-Plugin-Version"))
	}
}

func TestSignedHotActivationAndDrain(t *testing.T) {
	f := setup(t)
	const base = "/v1/plugins/example"
	const proxy = base + "/proxy/gemini:generate_content?model=model-a"
	set := func(version string) {
		t.Helper()
		f.request(t, "POST", base+"/activate", `{"version":"`+version+`"}`, "secret", 204).Body.Close()
	}
	for _, v := range []string{"1.0", "2.0", "broken"} {
		f.stage(t, v)
		f.request(t, "POST", "/v1/plugins/install", `{"id":"example","version":"`+v+`"}`, "secret", 204).Body.Close()
	}
	f.request(t, "GET", "/v1/plugins", "", "wrong", 401).Body.Close()
	set("1.0")
	conditional, err := http.NewRequest(http.MethodDelete, f.url+base+"/versions/1.0", nil)
	if err != nil {
		t.Fatal(err)
	}
	conditional.Header.Set(tokenHeader, "secret")
	conditional.Header.Set("x-aether-plugin-require-inactive", "true")
	rejected, err := http.DefaultClient.Do(conditional)
	if err != nil {
		t.Fatal(err)
	}
	rejected.Body.Close()
	if rejected.StatusCode != http.StatusConflict {
		t.Fatalf("delete of bound active version: %d", rejected.StatusCode)
	}
	f.request(t, "POST", base+"/activate", `{"version":"broken"}`, "secret", 400).Body.Close()
	f.request(t, "DELETE", base+"/versions/broken", "", "secret", 204).Body.Close()
	f.m.mu.RLock()
	before := f.m.running["example"]
	f.m.mu.RUnlock()
	stream := f.request(t, "POST", proxy+"&stream=1", "", "secret", 200)
	defer stream.Body.Close()
	reader := bufio.NewReader(stream.Body)
	line, err := reader.ReadString('\n')
	if err != nil || line != "data: first\n" {
		t.Fatalf("bad stream %q %v", line, err)
	}
	set("2.0")
	select {
	case <-before.exited:
		t.Fatal("retired plugin exited during request")
	default:
	}
	res := f.request(t, "POST", proxy, "payload", "secret", 200)
	body, err := io.ReadAll(res.Body)
	res.Body.Close()
	if err != nil || string(body) != "payload" || res.Header.Get("X-Worker-Version") != "2.0" {
		t.Fatalf("unexpected reply: %v %q %v", res.Header, body, err)
	}
	f.request(t, "POST", base+"/proxy/openai:chat", "", "secret", 400).Body.Close()
	release, err := http.Get("http://" + before.address + "/test-release")
	if err != nil {
		t.Fatal(err)
	}
	release.Body.Close()
	tail, err := io.ReadAll(reader)
	if err != nil || !strings.Contains(string(tail), "data: last\n\n") {
		t.Fatalf("incomplete prior version stream: %q %v", tail, err)
	}
	stream.Body.Close()
	select {
	case <-before.exited:
	case <-time.After(5 * time.Second):
		t.Fatal("retiring worker did not exit after stream completion")
	}
	set("1.0")
	state, err := f.m.s.readActive()
	if err != nil || state["example"] != "1.0" {
		t.Fatalf("rollback not persisted: %v %v", state, err)
	}
	restarted, err := newManager(f.m.s)
	if err != nil {
		t.Fatal(err)
	}
	restarted.restore(context.Background())
	w, status := restarted.acquire("example", "gemini:generate_content")
	if status != 0 || w.manifest.Version != "1.0" {
		t.Fatal("restore failed")
	}
	w.requests.Done()
	w.kill()
	f.request(t, "DELETE", base+"/versions/1.0", "", "secret", 204).Body.Close()
	f.request(t, "POST", proxy, "", "secret", 503).Body.Close()
	f.request(t, "DELETE", base+"/versions/2.0", "", "secret", 204).Body.Close()
	res = f.request(t, "GET", "/v1/plugins", "", "secret", 200)
	defer res.Body.Close()
	body, _ = io.ReadAll(res.Body)
	if strings.TrimSpace(string(body)) != `{"plugins":[]}` {
		t.Fatalf("unexpected list: %s", body)
	}
}

func TestRefusesTamperedBundles(t *testing.T) {
	f := setup(t)
	f.stage(t, "v1")
	dir := filepath.Join(f.m.s.staging, "example", "v1")
	if err := os.WriteFile(filepath.Join(dir, "plugin"), []byte("tampered"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := f.m.s.install("example", "v1"); err == nil {
		t.Fatal("accepted wrong binary digest")
	}
	if err := os.WriteFile(filepath.Join(dir, "manifest.sig"), []byte("invalid"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := f.m.s.install("example", "v1"); err == nil {
		t.Fatal("accepted invalid signature")
	}
	if err := f.m.s.install("..", "v1"); err == nil {
		t.Fatal("accepted invalid id")
	}
	list, err := f.m.s.list(nil)
	if err != nil || len(list) != 0 {
		t.Fatalf("partly installed bundles: %+v %v", list, err)
	}
}

func TestUninstallPluginRemovesAllVersionsWhileDraining(t *testing.T) {
	f := setup(t)
	const plugin = "/v1/plugins/example"
	for _, v := range []string{"v1", "v2"} {
		f.stage(t, v)
		f.request(t, "POST", "/v1/plugins/install", `{"id":"example","version":"`+v+`"}`, "secret", 204).Body.Close()
	}
	f.request(t, "POST", plugin+"/activate", `{"version":"v1"}`, "secret", 204).Body.Close()
	f.request(t, "DELETE", plugin, "", "wrong", 401).Body.Close()
	f.request(t, "DELETE", "/v1/plugins/_invalid", "", "secret", 400).Body.Close()
	active, status := f.m.acquire("example", "gemini:generate_content")
	if status != 0 {
		t.Fatal("could not acquire active worker")
	}
	f.request(t, "DELETE", plugin, "", "secret", 204).Body.Close()
	f.request(t, "DELETE", plugin, "", "secret", 404).Body.Close()
	f.request(t, "POST", plugin+"/proxy/gemini:generate_content", "", "secret", 503).Body.Close()
	versions, err := f.m.s.list(nil)
	if err != nil || len(versions) != 0 {
		t.Fatalf("installed plugins after removal: %v %v", versions, err)
	}
	desired, err := f.m.s.readActive()
	if err != nil || len(desired) != 0 {
		t.Fatalf("persisted activations after removal: %v %v", desired, err)
	}
	// Reinstallation uses a fresh directory while the old worker is serving.
	f.request(t, "POST", "/v1/plugins/install", `{"id":"example","version":"v2"}`, "secret", 204).Body.Close()
	select {
	case <-active.exited:
		t.Fatal("worker exited before its in-flight request finished")
	default:
	}
	active.requests.Done()
	select {
	case <-active.exited:
	case <-time.After(5 * time.Second):
		t.Fatal("uninstalled worker did not exit")
	}
}

func TestUninstallRollbackAndRecovery(t *testing.T) {
	f := setup(t)
	const id = "example"
	f.stage(t, "v1")
	if err := f.m.s.install(id, "v1"); err != nil {
		t.Fatal(err)
	}
	// Force a persistence failure after detaching the bundle directory.
	f.m.desired[id] = "v1"
	activePath := filepath.Join(f.m.s.dir, "active.json")
	if err := os.Mkdir(activePath, 0700); err != nil {
		t.Fatal(err)
	}
	if err := f.m.uninstall(id); err == nil {
		t.Fatal("uninstall succeeded despite persistence failure")
	}
	if _, err := os.Stat(f.m.s.path(id, "v1")); err != nil || f.m.desired[id] != "v1" {
		t.Fatal("failed uninstall changed installed version or desired activation")
	}
	if err := os.Remove(activePath); err != nil {
		t.Fatal(err)
	}
	if err := f.m.s.saveActive(f.m.desired); err != nil {
		t.Fatal(err)
	}
	// Simulate termination between detaching all bundles and saving active.json.
	pending, err := os.MkdirTemp(f.m.s.root(), ".uninstall-example.")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(f.m.s.path(id, ""), filepath.Join(pending, id)); err != nil {
		t.Fatal(err)
	}
	restarted, err := newManager(f.m.s)
	if err != nil || len(restarted.desired) != 0 {
		t.Fatalf("interrupted uninstall was not recovered: %v", err)
	}
	if _, err := os.Stat(pending); !os.IsNotExist(err) {
		t.Fatalf("detached bundles survived recovery: %v", err)
	}
}
